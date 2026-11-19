//! Render tooltips from local rules. Only the config supplies shell source.

use super::load::Load;
use super::{style::colors, widgets};
use crate::model::text::Tooltip;
use eframe::egui::{
    self,
    cache::{ComputerMut, FrameCache},
};
use regex::Regex;
use serde_json::{Map, Value};
use std::borrow::Cow;
use std::io::Read;
use std::process::{Command, Stdio};
use std::sync::{Arc, LazyLock, Mutex, mpsc};
use std::time::{Duration, Instant};

const TIMEOUT: Duration = Duration::from_secs(5);
const MAX_OUTPUT: usize = 64 * 1024;
static TOKEN: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?s)\$\{\{(.*?)\}\}|\$\$|\$\{([^{}]*)\}|\$([A-Za-z0-9_]+)").expect("tooltip syntax"));

#[derive(Default)]
struct Hover;

#[derive(Default)]
enum State {
    #[default]
    New,
    Loading(Load<String, String>),
    Ready(Result<String, String>),
}

impl ComputerMut<&Tooltip, Arc<Mutex<State>>> for Hover {
    fn compute(&mut self, _: &Tooltip) -> Arc<Mutex<State>> {
        Arc::default()
    }
}

type Cache = FrameCache<Arc<Mutex<State>>, Hover>;

pub fn clear(ctx: &egui::Context) {
    ctx.memory_mut(|memory| *memory.caches.cache::<Cache>() = Cache::default());
}

pub fn show(ui: &mut egui::Ui, tooltip: &Arc<Tooltip>, url: Option<&str>) {
    ui.set_max_width(420.0);
    let entry = ui.ctx().memory_mut(|memory| memory.caches.cache::<Cache>().get(tooltip.as_ref()).clone());
    let mut state = entry.lock().unwrap_or_else(|e| e.into_inner());
    if matches!(*state, State::New) {
        let dynamic = tooltip.context.is_some() || TOKEN.captures_iter(&tooltip.template).any(|token| token.get(1).is_some());
        *state = if dynamic {
            let tooltip = tooltip.clone();
            State::Loading(Load::start(ui.ctx(), move || expand(&tooltip)))
        } else {
            State::Ready(expand(tooltip))
        };
    }
    if let State::Loading(load) = &mut *state {
        if let Some(result) = load.take() {
            *state = State::Ready(result);
        } else if !load.is_running() {
            *state = State::Ready(Err("Tooltip command stopped".into()));
        }
    }
    match &*state {
        State::Ready(Ok(text)) => {
            ui.label(widgets::markdown_job(text, false));
        }
        State::Ready(Err(error)) => {
            ui.label(egui::RichText::new(error).color(colors().dim));
        }
        _ => {
            ui.spinner();
        }
    }
    if let Some(url) = url {
        ui.label(egui::RichText::new(url).color(colors().dim));
    }
}

fn expand(tooltip: &Tooltip) -> Result<String, String> {
    let deadline = Instant::now() + TIMEOUT;
    let mut context = Map::new();
    if let Some(script) = &tooltip.context {
        let output = run(script, tooltip, &context, deadline)?;
        context = serde_json::from_slice(&output).map_err(|_| "tooltipContext must output a JSON object".to_string())?;
    }

    let mut text = String::new();
    let mut end = 0;
    for token in TOKEN.captures_iter(&tooltip.template) {
        let whole = token.get(0).expect("the whole template token");
        text.push_str(&tooltip.template[end..whole.start()]);
        if let Some(script) = token.get(1) {
            let output = run(script.as_str(), tooltip, &context, deadline)?;
            text.push_str(String::from_utf8_lossy(&output).trim_end_matches(['\n', '\r']));
        } else if let Some(name) = token.get(2).or_else(|| token.get(3)) {
            let name = name.as_str();
            let capture = name
                .parse::<usize>()
                .ok()
                .and_then(|i| tooltip.captures.get(i))
                .or_else(|| tooltip.named.iter().find(|(key, _)| key == name).map(|(_, value)| value));
            if let Some(value) = capture {
                text.push_str(value);
            } else if let Some(value) = context.get(name) {
                text.push_str(&json_text(value));
            }
        } else {
            text.push('$');
        }
        if text.len() > MAX_OUTPUT {
            return Err("Tooltip text exceeds 64 KiB".into());
        }
        end = whole.end();
    }
    text.push_str(&tooltip.template[end..]);
    if text.len() > MAX_OUTPUT { Err("Tooltip text exceeds 64 KiB".into()) } else { Ok(text) }
}

fn json_text(value: &Value) -> Cow<'_, str> {
    match value {
        Value::String(text) => Cow::Borrowed(text),
        Value::Null => Cow::Borrowed(""),
        value => Cow::Owned(value.to_string()),
    }
}

fn run(script: &str, tooltip: &Tooltip, context: &Map<String, Value>, deadline: Instant) -> Result<Vec<u8>, String> {
    let timeout = "Tooltip commands timed out";
    if Instant::now() >= deadline {
        return Err(timeout.into());
    }
    let mut command = Command::new("bash");
    // Bash receives the whole match as $0 and captures as $1, $2, …, all as data.
    command.args(["--noprofile", "--norc", "-c", script]).args(&tooltip.captures).env_remove("BASH_ENV");
    let shell_name = |name: &str| name.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_');
    for (name, value) in &tooltip.named {
        if shell_name(name) {
            command.env(format!("DRIFT_CAPTURE_{name}"), value);
        }
    }
    for (name, value) in context {
        if shell_name(name) {
            command.env(format!("DRIFT_CONTEXT_{name}"), &*json_text(value));
        }
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x08000000); // CREATE_NO_WINDOW
    }
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("Could not start Bash: {e}"))?;
    let stdout = child.stdout.take().expect("piped tooltip command output");
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut bytes = Vec::new();
        let result = stdout.take((MAX_OUTPUT + 1) as u64).read_to_end(&mut bytes).map(|_| bytes);
        let _ = tx.send(result);
    });
    let result = (|| -> Result<_, String> {
        let bytes = rx
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
            .map_err(|_| timeout.to_string())?
            .map_err(|e| format!("Could not read tooltip command output: {e}"))?;
        if bytes.len() > MAX_OUTPUT {
            return Err("Tooltip command output exceeds 64 KiB".into());
        }
        loop {
            if let Some(status) = child.try_wait().map_err(|e| e.to_string())? {
                return Ok((status, bytes));
            }
            if Instant::now() >= deadline {
                return Err(timeout.into());
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    })();
    if result.is_err() {
        #[cfg(unix)]
        if let Ok(pid) = i32::try_from(child.id()) {
            // Terminate the command's children too, as they may still hold its output pipe.
            unsafe { libc::kill(-pid, libc::SIGKILL) };
        }
        let _ = child.kill();
        let _ = child.wait();
    }
    let (status, bytes) = result?;
    if status.success() { Ok(bytes) } else { Err(format!("Tooltip command failed ({status})")) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preserves_lines_and_expands_capture_variables_and_literal_dollars() {
        let tooltip = Tooltip {
            template: "**$0**\n\n*${name}*. $0.\n$${{ literal }}".into(),
            context: None,
            captures: vec!["DENT-42".into()],
            named: vec![("name".into(), "Open".into())],
        };
        assert_eq!(expand(&tooltip).unwrap(), "**DENT-42**\n\n*Open*. DENT-42.\n${{ literal }}");
    }

    #[cfg(unix)]
    #[test]
    fn interpolates_json_and_command_output_without_evaluating_capture_text() {
        let tooltip = Tooltip {
            template: r#"${status}: ${{ printf '%s %s' "$DRIFT_CONTEXT_count" "$1" }}"#.into(),
            context: Some(r#"printf '%s' '{"status":"Open","count":2}'"#.into()),
            captures: vec!["DENT-42".into(), "$(printf changed)".into()],
            named: Vec::new(),
        };
        assert_eq!(expand(&tooltip).unwrap(), "Open: 2 $(printf changed)");
    }
}
