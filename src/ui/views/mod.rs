//! One file per part of the window: the top bar, the list, the conversation, the
//! thread beside it, and the sign-in page. Panels float on the canvas.

mod call;
pub mod conversation;
pub mod emoji_picker;
pub mod list;
pub mod profile;
mod rail;
pub mod remind;
pub mod settings;
mod shortcuts;
pub mod sign_in;
mod splash;
pub mod switcher;
mod tabs;
pub mod thread;
pub mod topbar;

use super::app::Request;
use super::style::{colors, metrics};
use super::updates::Updates;
use super::workspace::{Section, Side, Workspace};
use crate::settings::{Look, Sidebar};
use eframe::egui::{self, CornerRadius, Frame, Rect, ViewportCommand, pos2, vec2};

/// The signed-in window: the top bar, then the list, the conversation, and the
/// thread when one is open, as panels on the canvas.
pub fn workspace(ui: &mut egui::Ui, ws: &mut Workspace, look: Look, updates: &Updates) -> Option<Request> {
    let p = colors();
    let mut request = None;
    if ui.input_mut(|i| i.consume_shortcut(&egui::KeyboardShortcut::new(egui::Modifiers::COMMAND, egui::Key::R))) {
        super::text_transform::reload(ui.ctx());
        ws.refresh();
    }
    // ⌘1–⌘4: the tabs, in the top bar's order (those shown). One turned off while
    // it was open gives way to Chats.
    let tabs = ws.tabs();
    if !tabs.contains(&ws.section) {
        ws.section = Section::Chats;
    }
    for (key, section) in [egui::Key::Num1, egui::Key::Num2, egui::Key::Num3, egui::Key::Num4].into_iter().zip(tabs) {
        if ui.input_mut(|i| i.consume_shortcut(&egui::KeyboardShortcut::new(egui::Modifiers::COMMAND, key))) {
            ws.section = section;
            ws.filter.clear();
        }
    }
    // ⌘+ and ⌘−: everything bigger or smaller; ⌘0: the usual size.
    let cmd = |key| egui::KeyboardShortcut::new(egui::Modifiers::COMMAND, key);
    let resize = ui.input_mut(|i| {
        if i.consume_shortcut(&cmd(egui::Key::Plus)) || i.consume_shortcut(&cmd(egui::Key::Equals)) {
            Some(look.resized(1))
        } else if i.consume_shortcut(&cmd(egui::Key::Minus)) {
            Some(look.resized(-1))
        } else if i.consume_shortcut(&cmd(egui::Key::Num0)) {
            Some(Look { text_size: 100, ..look })
        } else {
            None
        }
    });
    if let Some(to) = resize.filter(|to| *to != look) {
        request = Some(Request::Look(to));
    }
    // ⌥↑ and ⌥↓: the conversation above or below, newest first; with ⇧, the
    // nearest one with something unread. ⌘⇧U: the open one back to unread.
    let alt = |shift: bool, key| {
        let modifiers = if shift { egui::Modifiers::ALT | egui::Modifiers::SHIFT } else { egui::Modifiers::ALT };
        egui::KeyboardShortcut::new(modifiers, key)
    };
    let step = ui.input_mut(|i| {
        [(false, egui::Key::ArrowUp, -1), (false, egui::Key::ArrowDown, 1), (true, egui::Key::ArrowUp, -1), (true, egui::Key::ArrowDown, 1)]
            .into_iter()
            .find(|(shift, key, _)| i.consume_shortcut(&alt(*shift, *key)))
            .map(|(shift, _, by)| (by, shift))
    });
    if let Some((by, unread)) = step
        && let Some(id) = ws.neighbour(by, unread)
    {
        ws.section = super::workspace::Section::Chats;
        ws.open(&id);
    }
    let unread = egui::KeyboardShortcut::new(egui::Modifiers::COMMAND | egui::Modifiers::SHIFT, egui::Key::U);
    if ui.input_mut(|i| i.consume_shortcut(&unread))
        && let Some(id) = ws.open.clone()
    {
        ws.set_read(ui.ctx(), &id, false);
    }
    // ⌘W closes the open tab; ⌃Tab and ⌃⇧Tab go to the next and the one before.
    if ws.chat_tabs.len() > 1 {
        let ctrl = |shift: bool| {
            let modifiers = if shift { egui::Modifiers::CTRL | egui::Modifiers::SHIFT } else { egui::Modifiers::CTRL };
            egui::KeyboardShortcut::new(modifiers, egui::Key::Tab)
        };
        if ui.input_mut(|i| i.consume_shortcut(&egui::KeyboardShortcut::new(egui::Modifiers::COMMAND, egui::Key::W)))
            && let Some(id) = ws.open.clone()
        {
            ws.close_tab(&id);
        }
        if ui.input_mut(|i| i.consume_shortcut(&ctrl(true))) {
            ws.step_tab(-1);
        } else if ui.input_mut(|i| i.consume_shortcut(&ctrl(false))) {
            ws.step_tab(1);
        }
    }
    // ⌘[ and ⌘] (or ⌥): back and forward through the conversations opened, by where
    // the keys are (š and đ on a Croatian keyboard); the mouse's back and forward too.
    let step = ui.input_mut(|i| {
        let mut to = None;
        i.events.retain(|e| match e {
            egui::Event::Key { key, physical_key, pressed, modifiers, .. }
                if modifiers.alt != modifiers.command && !modifiers.ctrl && !modifiers.shift =>
            {
                match physical_key.unwrap_or(*key) {
                    egui::Key::OpenBracket => {
                        to = to.or(pressed.then_some(false));
                        false
                    }
                    egui::Key::CloseBracket => {
                        to = to.or(pressed.then_some(true));
                        false
                    }
                    _ => true,
                }
            }
            _ => true,
        });
        // The character ⌥ makes of the key doesn't go into the composer.
        if to.is_some() {
            i.events.retain(|e| !matches!(e, egui::Event::Text(_)));
        }
        to.or_else(|| {
            i.events.iter().find_map(|e| match e {
                egui::Event::PointerButton { button: egui::PointerButton::Extra1, pressed: true, .. } => Some(false),
                egui::Event::PointerButton { button: egui::PointerButton::Extra2, pressed: true, .. } => Some(true),
                _ => None,
            })
        })
    });
    if let Some(forward) = step {
        crate::log_debug!("going {}", if forward { "forward" } else { "back" });
        ws.go(forward);
    }
    // ⌘\\: the list as a rail and back; ⌘⇧\\: hidden and back. By where the key is
    // (ž on a Croatian keyboard).
    let side = ui.input_mut(|i| {
        let mut asked = None;
        i.events.retain(|e| match e {
            egui::Event::Key { key, physical_key, pressed, modifiers, .. }
                if modifiers.command && !modifiers.alt && physical_key.unwrap_or(*key) == egui::Key::Backslash =>
            {
                if *pressed {
                    asked = asked.or(Some(modifiers.shift));
                }
                false
            }
            _ => true,
        });
        asked
    });
    if let Some(hide) = side {
        ws.set_sidebar(next_sidebar(ws.sidebar, hide));
    }
    // ⌘/: the keyboard shortcuts.
    if ui.input_mut(|i| i.consume_shortcut(&shortcuts::opener())) {
        ws.shortcuts = !ws.shortcuts;
    }
    // ⌘T: the quick switcher, to jump to a conversation or a place.
    if ui.input_mut(|i| i.consume_shortcut(&egui::KeyboardShortcut::new(egui::Modifiers::COMMAND, egui::Key::T))) {
        ws.switcher = if ws.switcher.is_some() { None } else { Some(switcher::Switcher::default()) };
    }
    // Files dropped on the window go with the next message (in the thread if one is open).
    let dropped = ui.input(|i| i.raw.dropped_files.clone());
    if ws.open.is_some() {
        for file in dropped {
            let name = file.path().file_name().map_or_else(|| "file".into(), |n| n.to_string_lossy().into_owned());
            match file.bytes() {
                Ok(bytes) => ws.attach(ws.thread.is_some(), &name, bytes),
                Err(e) => ws.error = Some(format!("{name}: {e}")),
            }
        }
    }
    egui::CentralPanel::default().frame(Frame::new().fill(p.canvas)).show(ui, |ui| {
        let full = ui.max_rect();
        let bar = Rect::from_min_size(full.min, vec2(full.width(), metrics::TOP_BAR));
        if let Some(asked) = topbar::show(&mut child(ui, bar), ws, updates) {
            request = Some(asked);
        }

        let gap = metrics::GAP;
        let body = Rect::from_min_max(pos2(full.left() + gap, bar.bottom()), pos2(full.right() - gap, full.bottom() - gap));
        // Narrow (a small window, or big text): the list gives way first, then the
        // thread lies over the conversation instead of beside it.
        let list_width = ws.list_width.clamp(metrics::LIST_NARROWEST, (body.width() * 0.5).max(metrics::LIST_NARROWEST));
        // The rail and hidden list are for chats: another tab, a search, or a panel in
        // the list (a new chat, what's found), shows it whole meanwhile.
        let sidebar =
            if ws.section == Section::Chats && ws.side == Side::List && ws.filter.trim().is_empty() { ws.sidebar } else { Sidebar::Full };
        let list = match sidebar {
            Sidebar::Full => Rect::from_min_size(body.min, vec2(list_width, body.height())),
            Sidebar::Rail => Rect::from_min_size(body.min, vec2(metrics::RAIL, body.height())),
            Sidebar::Hidden => Rect::from_min_size(body.min - vec2(gap, 0.0), vec2(0.0, body.height())),
        };

        let mut main = Rect::from_min_max(pos2(list.right() + gap, body.top()), body.max);
        let thread = Rect::from_min_max(pos2(body.right() - metrics::THREAD_WIDTH.min(main.width()), body.top()), body.max);
        let beside = thread.left() - gap - main.left() >= metrics::MAIN_NARROWEST;
        if ws.thread.is_some() && beside {
            main.max.x = thread.left() - gap;
            thread::show(&mut panel(ui, thread), ws);
        }
        match sidebar {
            Sidebar::Full => list::show(&mut panel(ui, list), ws),
            Sidebar::Rail => rail::show(&mut panel(ui, list), ws),
            Sidebar::Hidden => {}
        }
        // Two or more conversations in tabs: their strip over the conversation.
        if ws.chat_tabs.len() > 1 {
            let strip = Rect::from_min_size(main.min, vec2(main.width(), tabs::HEIGHT));
            tabs::show(ui, ws, strip);
            main.min.y = strip.bottom();
        }
        conversation::show(&mut panel(ui, main), ws);
        if ws.thread.is_some() && !beside {
            thread::show(&mut panel(ui, thread), ws);
        }
        // The gap beside the list widens or narrows it when dragged (a double click
        // puts it back); dragged far enough, it becomes the rail, or the rail the list.
        // Added last, over the panels' edges, so it gets the pointer there.
        if sidebar == Sidebar::Hidden {
            if let Some(id) = ws.toasts.show(ui.ctx(), main) {
                ws.side = super::workspace::Side::List;
                ws.open(&id);
            }
            return;
        }
        let snap = body.left() + metrics::LIST_NARROWEST * 0.6;
        let handle = Rect::from_min_max(pos2(list.right() - 3.0, body.top()), pos2(list.right() + gap + 3.0, body.bottom()));
        let drag = ui.interact(handle, ui.scope_id().with("list-width"), egui::Sense::click_and_drag());
        let drag = drag.on_hover_cursor(egui::CursorIcon::ResizeHorizontal);
        let pointer = drag.interact_pointer_pos().map(|at| at.x);
        if drag.dragged() && sidebar == Sidebar::Full {
            if pointer.is_some_and(|x| x < snap) && ws.section == Section::Chats && ws.side == Side::List {
                ws.set_sidebar(Sidebar::Rail);
            } else {
                ws.list_width = (list_width + drag.drag_delta().x).clamp(metrics::LIST_NARROWEST, metrics::LIST_WIDEST);
            }
        } else if drag.dragged() && pointer.is_some_and(|x| x > snap) {
            ws.sidebar = Sidebar::Full;
        }
        if drag.double_clicked() {
            if sidebar == Sidebar::Full {
                ws.list_width = metrics::LIST_WIDTH;
            } else {
                ws.sidebar = Sidebar::Full;
            }
        }
        if drag.hovered() || drag.dragged() {
            let x = list.right() + gap / 2.0;
            ui.painter().vline(x, body.y_range().shrink(24.0), egui::Stroke::new(2.0, p.accent_fill.gamma_multiply(0.7)));
        }
        if let Some(id) = ws.toasts.show(ui.ctx(), main) {
            ws.side = super::workspace::Side::List;
            ws.open(&id);
        }
    });
    switcher::show(ui.ctx(), ws);
    shortcuts::show(ui.ctx(), &mut ws.shortcuts, ws.options.enter_sends);
    if let Some(asked) = settings::show(ui.ctx(), ws, look, updates) {
        request = Some(asked);
    }
    remind::show(ui.ctx(), ws);
    profile::show(ui.ctx(), ws);
    emoji_picker::edit_reactions(ui.ctx(), ws);
    call::show(ui.ctx(), ws);
    start_up(ui.ctx(), ws);
    if let Some(viewing) = ws.viewing.clone() {
        let now = crate::model::time::now_ms();
        let when = format!("{} {}", crate::model::time::day(viewing.at, now), crate::model::time::clock(viewing.at));
        let full = crate::teams::full_size(&viewing.url);
        let asked = super::widgets::lightbox(ui.ctx(), &mut ws.pictures, &viewing.url, &full, &viewing.from, &when);
        match asked {
            Some(super::widgets::Lightbox::Picture(action)) => ws.picture(ui.ctx(), &full, action),
            Some(super::widgets::Lightbox::ShowMessage) => {
                ws.focus = Some(viewing.message.clone());
                ws.focus_scrolled = false;
                ws.viewing = None;
            }
            Some(super::widgets::Lightbox::Close) => ws.viewing = None,
            None => {}
        }
    }
    request
}

/// The list's next look: ⌘\\ goes between the list and the rail, ⌘⇧\\ (`hide`)
/// between hidden and as it was.
pub fn next_sidebar(now: Sidebar, hide: bool) -> Sidebar {
    match (now, hide) {
        (Sidebar::Hidden, _) => Sidebar::Full,
        (_, true) => Sidebar::Hidden,
        (Sidebar::Full, false) => Sidebar::Rail,
        (Sidebar::Rail, false) => Sidebar::Full,
    }
}

/// The longest the start-up screen waits, whatever is still missing.
const START_UP_LONGEST: f32 = 15.0;
/// The shortest it shows (no flash when everything is in at once), and its fade.
const START_UP_SHORTEST: f32 = 0.6;
const START_UP_FADE: f32 = 0.35;

/// The start-up screen, over the workspace until the list, the open conversation
/// and the user's picture are in (or something failed), then fading out.
fn start_up(ctx: &egui::Context, ws: &mut Workspace) {
    // DRIFT_DEMO_SPLASH: the start-up screen, staying.
    if std::env::var_os("DRIFT_DEMO_SPLASH").is_some() {
        splash::show(ctx, "Loading your chats…", 1.0);
        return;
    }
    let ready_at = match ws.ready_at {
        Some(at) => at,
        None => {
            let waiting = waiting_for(ws);
            let elapsed = ws.started.elapsed().as_secs_f32();
            let done = waiting.is_none() && elapsed >= START_UP_SHORTEST;
            if !done && ws.error.is_none() && elapsed < START_UP_LONGEST {
                splash::show(ctx, waiting.unwrap_or("Almost there…"), 1.0);
                return;
            }
            let now = std::time::Instant::now();
            ws.ready_at = Some(now);
            now
        }
    };
    let fading = ready_at.elapsed().as_secs_f32() / START_UP_FADE;
    if fading < 1.0 {
        splash::show(ctx, "Almost there…", 1.0 - fading);
    }
}

/// What the start-up screen is still waiting for, as it says it; None once
/// everything is in.
fn waiting_for(ws: &mut Workspace) -> Option<&'static str> {
    if ws.me_id.is_empty() {
        return Some("Signing you in…");
    }
    if ws.directory.is_none() {
        return Some("Loading your chats…");
    }
    if ws.open.is_some() && ws.messages.is_none() {
        return Some("Opening your conversation…");
    }
    let me = crate::model::Picture::Person { id: ws.me_id.clone(), name: ws.me.clone() };
    if ws.pictures.get(&me).is_none() && ws.pictures.loading(&me) {
        return Some("Loading your profile…");
    }
    None
}

/// A child Ui filling `rect`.
fn child(ui: &mut egui::Ui, rect: Rect) -> egui::Ui {
    ui.new_child(egui::UiBuilder::new().max_rect(rect))
}

/// A floating panel: a rounded plate in the panel colour, and a Ui clipped to it.
fn panel(ui: &mut egui::Ui, rect: Rect) -> egui::Ui {
    let p = colors();
    ui.painter().rect_filled(rect, CornerRadius::same(metrics::PANEL_RADIUS), p.panel);
    let mut inner = child(ui, rect);
    inner.set_clip_rect(rect);
    inner
}

/// Make `rect` drag the window (the title bar is hidden on macOS).
pub fn drag_area(ui: &egui::Ui, rect: egui::Rect, id: &str) {
    let response = ui.interact(rect, ui.scope_id().with(id), egui::Sense::click_and_drag());
    if response.drag_started() {
        ui.ctx().send_viewport_cmd(ViewportCommand::StartDrag);
    }
    if response.double_clicked() {
        let maximized = ui.ctx().input(|i| i.viewport().maximized.unwrap_or(false));
        ui.ctx().send_viewport_cmd(ViewportCommand::Maximized(!maximized));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_list_goes_to_the_rail_and_hides() {
        assert_eq!(next_sidebar(Sidebar::Full, false), Sidebar::Rail);
        assert_eq!(next_sidebar(Sidebar::Rail, false), Sidebar::Full);
        assert_eq!(next_sidebar(Sidebar::Full, true), Sidebar::Hidden);
        assert_eq!(next_sidebar(Sidebar::Rail, true), Sidebar::Hidden);
        // Out of hidden, either key brings the list back.
        assert_eq!(next_sidebar(Sidebar::Hidden, false), Sidebar::Full);
        assert_eq!(next_sidebar(Sidebar::Hidden, true), Sidebar::Full);
    }
}
