//! Local JSON or YAML regex rules for the displayed copy of a message's styled text.

use crate::model::text::{Inline, Span, Tooltip};
use eframe::egui::{
    Context,
    cache::{ComputerMut, FrameCache},
};
use regex::{Captures, Regex};
use serde::{Deserialize, Deserializer, de::Error};
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::sync::Arc;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Rule {
    #[serde(deserialize_with = "pattern")]
    pattern: Regex,
    text: Option<String>,
    url: Option<String>,
    #[serde(default, deserialize_with = "tooltip_template")]
    tooltip: Option<Arc<str>>,
    #[serde(rename = "tooltipContext")]
    tooltip_context: Option<String>,
    bold: Option<bool>,
    italic: Option<bool>,
    underline: Option<bool>,
    #[serde(alias = "strike")]
    strikethrough: Option<bool>,
    code: Option<bool>,
    #[serde(default, deserialize_with = "color")]
    color: Option<[u8; 3]>,
}

fn pattern<'de, D: Deserializer<'de>>(d: D) -> Result<Regex, D::Error> {
    Regex::new(&String::deserialize(d)?).map_err(D::Error::custom)
}

fn tooltip_template<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Arc<str>>, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Template {
        Text(String),
        Lines(Vec<String>),
    }

    Ok(Option::<Template>::deserialize(d)?.map(|template| match template {
        Template::Text(text) => text.into(),
        Template::Lines(lines) => lines.join("\n").into(),
    }))
}

fn color<'de, D: Deserializer<'de>>(d: D) -> Result<Option<[u8; 3]>, D::Error> {
    Option::<String>::deserialize(d)?
        .map(|text| {
            let hex = text.strip_prefix('#').filter(|hex| hex.len() == 6 && hex.bytes().all(|b| b.is_ascii_hexdigit()));
            let value = hex.and_then(|hex| u32::from_str_radix(hex, 16).ok()).ok_or_else(|| D::Error::custom("color must be #RRGGBB"))?;
            let [_, red, green, blue] = value.to_be_bytes();
            Ok([red, green, blue])
        })
        .transpose()
}

fn load() -> Option<Vec<Rule>> {
    let Some(dir) = crate::settings::dir() else { return Some(Vec::new()) };
    load_from(&dir)
}

fn load_from(dir: &std::path::Path) -> Option<Vec<Rule>> {
    for (name, yaml) in [("text-transform.json", false), ("text-transform.yaml", true), ("text-transform.yml", true)] {
        let bytes = match std::fs::read(dir.join(name)) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => {
                log_warn!("{name}: {e}");
                return None;
            }
        };
        let values: Vec<serde_json::Value> = if yaml {
            serde_saphyr::from_slice(&bytes).map_err(|e| e.to_string())
        } else {
            serde_json::from_slice(&bytes).map_err(|e| e.to_string())
        }
        .inspect_err(|e| log_warn!("{name}: {e}"))
        .ok()?;
        return Some(
            values
                .into_iter()
                .enumerate()
                .filter_map(|(i, value)| match serde_json::from_value(value) {
                    Ok(rule) => Some(rule),
                    Err(e) => {
                        log_warn!("{name} rule {}: {e}", i + 1);
                        None
                    }
                })
                .collect(),
        );
    }
    Some(Vec::new())
}

thread_local! {
    static RULES: RefCell<Vec<Rule>> = RefCell::new(load().unwrap_or_default());
}

#[derive(Default)]
struct Transform;

impl ComputerMut<&[Inline], Option<Arc<[Inline]>>> for Transform {
    fn compute(&mut self, runs: &[Inline]) -> Option<Arc<[Inline]>> {
        RULES.with_borrow(|rules| transform(runs, rules).map(Arc::from))
    }
}

type DisplayCache = FrameCache<Option<Arc<[Inline]>>, Transform>;

/// Refresh the rules and discard cached results calculated with the old rules.
pub fn reload(ctx: &Context) {
    if let Some(rules) = load() {
        RULES.set(rules);
        ctx.memory_mut(|memory| *memory.caches.cache::<DisplayCache>() = DisplayCache::default());
        super::tooltip::clear(ctx);
    }
}

/// Reuse the decorated runs during measurement and painting, and across redraws.
pub fn display(ctx: &Context, runs: &[Inline]) -> Option<Arc<[Inline]>> {
    if runs.is_empty() || RULES.with_borrow(Vec::is_empty) {
        return None;
    }
    ctx.memory_mut(|memory| memory.caches.cache::<DisplayCache>().get(runs).clone())
}

struct Edit<'a> {
    end: usize,
    rule: &'a Rule,
    text: Option<String>,
    url: Option<String>,
    tooltip: Option<Arc<Tooltip>>,
}

impl Edit<'_> {
    fn span(&self, original: &Span) -> Span {
        Span {
            bold: self.rule.bold.unwrap_or(original.bold),
            italic: self.rule.italic.unwrap_or(original.italic),
            underline: self.rule.underline.unwrap_or(original.underline),
            strike: self.rule.strikethrough.unwrap_or(original.strike),
            code: self.rule.code.unwrap_or(original.code),
            color: self.rule.color.or(original.color),
            link: self.url.clone().or_else(|| original.link.clone()),
            tooltip: self.tooltip.clone().or_else(|| original.tooltip.clone()),
            ..original.clone()
        }
    }
}

fn expand(template: &Option<String>, captures: &Captures<'_>) -> Option<String> {
    template.as_ref().map(|template| {
        let mut result = String::new();
        captures.expand(template, &mut result);
        result
    })
}

fn transform(runs: &[Inline], rules: &[Rule]) -> Option<Vec<Inline>> {
    // Match the original text across formatting boundaries. Byte offsets from the
    // regex map back to the runs so a style-only rule keeps each run's formatting.
    let mut text = String::new();
    let ends: Vec<usize> = runs
        .iter()
        .map(|run| {
            text.push_str(&run.text);
            text.len()
        })
        .collect();
    let index = |offset| ends.partition_point(|&end| end <= offset);
    let mut edits: BTreeMap<usize, Edit<'_>> = BTreeMap::new();
    for rule in rules {
        for captures in rule.pattern.captures_iter(&text) {
            let matched = captures.get(0).expect("the whole regex match");
            let (start, end) = (matched.start(), matched.end());
            if matched.is_empty() || edits.range(..end).next_back().is_some_and(|(_, edit)| edit.end > start) {
                continue;
            }
            if runs[index(start)..=index(end - 1)].iter().any(|r| r.span.link.is_some() || r.span.mention || r.span.emoji.is_some()) {
                continue;
            }
            let url = if let Some(expanded) = expand(&rule.url, &captures) {
                let Ok(url) = url::Url::parse(&expanded) else { continue };
                if url.scheme() != "https" || !url.has_host() || !url.username().is_empty() || url.password().is_some() {
                    continue;
                }
                Some(url.into())
            } else {
                None
            };
            let tooltip = rule.tooltip.as_ref().map(|template| {
                let arguments: Vec<_> = captures.iter().map(|matched| matched.map_or("", |m| m.as_str()).to_owned()).collect();
                let named = rule
                    .pattern
                    .capture_names()
                    .zip(&arguments)
                    .filter_map(|(name, value)| Some((name?.to_owned(), value.clone())))
                    .collect();
                Arc::new(Tooltip { template: template.clone(), context: rule.tooltip_context.clone(), captures: arguments, named })
            });
            edits.insert(start, Edit { end, rule, text: expand(&rule.text, &captures), url, tooltip });
        }
    }
    if edits.is_empty() {
        return None;
    }

    let mut output = Vec::new();
    let append = |output: &mut Vec<Inline>, mut start, end, edit: Option<&Edit<'_>>| {
        while start < end {
            let i = index(start);
            let stop = ends[i].min(end);
            let span = edit.map_or_else(|| runs[i].span.clone(), |edit| edit.span(&runs[i].span));
            output.push(Inline { text: text[start..stop].to_string(), span });
            start = stop;
        }
    };
    let mut offset = 0;
    for (start, edit) in edits {
        append(&mut output, offset, start, None);
        match edit.text.as_deref() {
            Some(replacement) if replacement != &text[start..edit.end] => {
                if !replacement.is_empty() {
                    output.push(Inline { text: replacement.to_string(), span: edit.span(&runs[index(start)].span) });
                }
            }
            _ => append(&mut output, start, edit.end, Some(&edit)),
        }
        offset = edit.end;
    }
    append(&mut output, offset, text.len(), None);
    Some(output)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::text::{self, Block};

    fn runs(html: &str) -> Vec<Inline> {
        let mut blocks = text::from_html(html);
        let Block::Text(runs) = blocks.remove(0) else { panic!("expected a paragraph") };
        runs
    }

    #[test]
    fn replaces_each_match_and_expands_templates() {
        let rules: Vec<Rule> = serde_json::from_str(
            r##"[
            {"pattern":"(?<id>DENT-[0-9]+)","text":"Ticket $id", "url":"https://tickets.example.com/$id",
             "tooltip":"Open $0","bold":true,"italic":true,"underline":true,"strikethrough":true,"code":true,"color":"#23B5AF"}
        ]"##,
        )
        .unwrap();
        let original = runs("<p>Check DENT-42 and DENT-81.</p>");
        let shown = transform(&original, &rules).unwrap();
        assert_eq!(shown.iter().map(|r| r.text.as_str()).collect::<String>(), "Check Ticket DENT-42 and Ticket DENT-81.");
        let span = &shown[1].span;
        assert_eq!(span.link.as_deref(), Some("https://tickets.example.com/DENT-42"));
        let tooltip = span.tooltip.as_deref().unwrap();
        assert_eq!(&*tooltip.template, "Open $0");
        assert_eq!(tooltip.captures, ["DENT-42", "DENT-42"]);
        assert_eq!(span.color, Some([35, 181, 175]));
        assert!(span.bold && span.italic && span.underline && span.strike && span.code);
        assert_eq!(original[0].text, "Check DENT-42 and DENT-81.");
        assert_eq!(original[0].span, Span::default());
    }

    #[test]
    fn matches_across_styles_and_preserves_unspecified_styles() {
        let rules: Vec<Rule> = serde_json::from_str(r#"[{"pattern":"réf-42","italic":true,"tooltip":"A reference"}]"#).unwrap();
        let shown = transform(&runs("<p>Déjà réf-<b>42</b> finished</p>"), &rules).unwrap();
        let [prefix, label, number, suffix] = shown.as_slice() else { panic!("expected four runs: {shown:?}") };
        assert_eq!((&*prefix.text, &*label.text, &*number.text, &*suffix.text), ("Déjà ", "réf-", "42", " finished"));
        assert!(!label.span.bold && number.span.bold);
        assert!(label.span.italic && number.span.italic);
        assert_eq!(&*number.span.tooltip.as_ref().unwrap().template, "A reference");
        assert!(!suffix.span.italic);
    }

    #[test]
    fn preserves_existing_links_and_applies_first_non_overlapping_rule() {
        let rules: Vec<Rule> = serde_json::from_str(
            r#"[
            {"pattern":"1234","url":"javascript:ignored"},
            {"pattern":"23","text":"A"},
            {"pattern":"1234|A","text":"BAD"},
            {"pattern":"end","text":""},
            {"pattern":"$","text":"BAD"}
        ]"#,
        )
        .unwrap();
        let shown = transform(&runs(r#"<p>1234 <a href="https://example.com">1234</a> end</p>"#), &rules).unwrap();
        assert_eq!(shown.iter().map(|r| r.text.as_str()).collect::<String>(), "1A4 1234 ");
        assert_eq!(shown.iter().find(|r| r.text == "1234").unwrap().span.link.as_deref(), Some("https://example.com"));
    }

    #[test]
    fn invalid_patterns_and_colors_are_reported() {
        assert!(serde_json::from_str::<Rule>(r#"{"pattern":"("}"#).is_err());
        assert!(serde_json::from_str::<Rule>(r##"{"pattern":"ok", "color":"#wrong"}"##).is_err());
    }

    #[test]
    fn reads_multiline_tooltips_and_a_context_command() {
        let rules: Vec<Rule> = serde_json::from_str(
            r#"[{"pattern":"(?<id>DENT-[0-9]+)","tooltip":["**$id**","","${status}"],"tooltipContext":"lookup \"$1\""}]"#,
        )
        .unwrap();
        let shown = transform(&runs("DENT-42"), &rules).unwrap();
        let tooltip = shown[0].span.tooltip.as_deref().unwrap();
        assert_eq!(&*tooltip.template, "**$id**\n\n${status}");
        assert_eq!(tooltip.context.as_deref(), Some("lookup \"$1\""));
        assert_eq!(tooltip.named, [("id".to_owned(), "DENT-42".to_owned())]);
    }

    #[test]
    fn loads_yaml_blocks_and_prefers_existing_json() {
        let dir = std::env::temp_dir().join(format!("drift-transform-{:016x}", fastrand::u64(..)));
        std::fs::create_dir(&dir).unwrap();
        std::fs::write(
            dir.join("text-transform.yaml"),
            r#"
- pattern: '\b(DENT-[0-9]+)\b'
  tooltipContext: |-
    set -e
    printf '%s' "$1"
  tooltip:
    - '**$1**'
    - 'Status: ${status}'
"#,
        )
        .unwrap();
        let yaml = load_from(&dir).unwrap();
        let json_path = dir.join("text-transform.json");
        std::fs::write(&json_path, "[]").unwrap();
        let json = load_from(&dir).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();

        assert!(json.is_empty());
        assert!(yaml[0].pattern.is_match("DENT-123"));
        assert_eq!(yaml[0].tooltip_context.as_deref(), Some("set -e\nprintf '%s' \"$1\""));
        assert_eq!(yaml[0].tooltip.as_deref(), Some("**$1**\nStatus: ${status}"));
    }
}
