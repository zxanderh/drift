//! Teams' whole set of emoji, and the organisation's own, with a search field on
//! top: for the composer, and for reacting to a message with any emoji.

use crate::model::emoji::{self, Emoji};
use crate::model::{CustomEmoji, Picture};
use crate::ui::pictures::Pictures;
use crate::ui::style::{colors, typography as ty};
use crate::ui::{widgets, workspace::Workspace};
use eframe::egui::{self, CornerRadius, Rect, RichText, Sense, Ui, vec2};

const CELL: f32 = 36.0;
const COLUMNS: usize = 9;
const HEIGHT: f32 = 320.0;
/// Search results shown at most (the best come first).
const MOST_FOUND: usize = 180;
/// Emoji kept as recently used.
pub const RECENT: usize = 18;

/// The picker's state while it's open: what's typed in its search field.
#[derive(Clone, Default)]
pub struct Picker {
    pub query: String,
}

/// An emoji picked: its key (for reactions), and the text it puts in a message
/// (the character, or `:name:` of an organisation's own).
pub struct Pick {
    pub key: String,
    pub text: String,
}

/// One cell of the grid.
#[derive(Clone, Copy)]
pub(super) struct Item<'a> {
    key: &'a str,
    /// The character, for Teams' own (drawn until the picture is in).
    ch: Option<&'a str>,
    pub(super) name: &'a str,
}

impl<'a> Item<'a> {
    fn of(e: &'static Emoji) -> Item<'a> {
        Item { key: e.key, ch: Some(e.ch), name: e.name }
    }

    fn custom(e: &'a CustomEmoji) -> Item<'a> {
        Item { key: &e.key, ch: None, name: &e.name }
    }

    pub(super) fn reaction(key: &'a str, custom: &'a [CustomEmoji]) -> Item<'a> {
        if let Some(emoji) = custom.iter().find(|e| e.key == key) {
            return Item::custom(emoji);
        }
        let item = emoji::by_key(key);
        let ch = emoji::DEFAULT_REACTIONS.iter().find(|(k, _)| *k == key).map(|(_, ch)| *ch).or_else(|| item.map(|e| e.ch));
        Item { key, ch, name: item.map_or_else(|| key.split(';').next().unwrap_or(key), |e| e.name) }
    }

    pub(super) fn button(self, pictures: &mut Pictures, side: f32) -> egui::Button<'a> {
        match pictures.get(&Picture::Emoji(self.key.to_owned())) {
            Some(texture) => egui::Button::image(egui::Image::new((texture, vec2(side, side)))),
            None => egui::Button::new(RichText::new(self.ch.unwrap_or("·")).size(side * 0.8)),
        }
    }

    pub(super) fn paint(self, ui: &Ui, pictures: &mut Pictures, center: egui::Pos2, side: f32) {
        match pictures.get(&Picture::Emoji(self.key.to_owned())) {
            Some(texture) => egui::Image::new((texture, vec2(side, side))).paint_at(ui, Rect::from_center_size(center, vec2(side, side))),
            None => {
                ui.painter().text(
                    center,
                    egui::Align2::CENTER_CENTER,
                    self.ch.unwrap_or("·"),
                    egui::FontId::proportional(side * 0.8),
                    colors().text,
                );
            }
        }
    }

    fn pick(self) -> Pick {
        Pick { key: self.key.to_string(), text: self.ch.map_or_else(|| format!(":{}:", self.name), str::to_string) }
    }
}

/// The picker; returns the emoji clicked (or the first one found when Enter is
/// pressed in the search field). `recent` are keys, the latest first. Menus can
/// focus the search immediately without taking focus away from other dialog controls.
pub fn show(
    ui: &mut Ui,
    pictures: &mut Pictures,
    picker: &mut Picker,
    salt: &str,
    custom: &[CustomEmoji],
    recent: &[String],
    focus_search: bool,
) -> Option<Pick> {
    let p = colors();
    let width = CELL * COLUMNS as f32;
    ui.set_width(width);
    let field = egui::TextEdit::singleline(&mut picker.query)
        .id(egui::Id::unique(("emoji-search", salt)))
        .hint_text("Search emoji")
        .font(ty::small())
        .desired_width(width)
        .margin(egui::Margin::symmetric(8, 6));
    let response = ui.add(field);
    if focus_search && !response.has_focus() && !response.lost_focus() {
        response.request_focus();
    }
    let enter = response.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
    ui.add_space(6.0);

    let mut picked = None;
    // Leave room for the hotbar editor's controls on short windows.
    let height = (ui.ctx().content_rect().height() - 258.0).clamp(CELL, HEIGHT);
    egui::ScrollArea::vertical().id_salt(("emoji-grid", salt)).max_height(height).auto_shrink([false, true]).show(ui, |ui| {
        ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
        let query = picker.query.trim().to_lowercase();
        if query.is_empty() {
            let recent: Vec<Item> = recent
                .iter()
                .filter_map(|key| custom.iter().find(|e| e.key == *key).map(Item::custom).or_else(|| emoji::by_key(key).map(Item::of)))
                .collect();
            let mut sections: Vec<(&str, Vec<Item>)> = Vec::new();
            sections.push(("Recent", recent));
            sections.push(("Your organization", custom.iter().map(Item::custom).collect()));
            let catalog = emoji::catalog();
            for (i, title) in catalog.categories.iter().enumerate() {
                sections.push((title, catalog.emoji.iter().filter(|e| e.category == i).map(Item::of).collect()));
            }
            let mut first = true;
            for (title, items) in sections.into_iter().filter(|(_, items)| !items.is_empty()) {
                ui.add_space(if first { 2.0 } else { 8.0 });
                first = false;
                ui.label(RichText::new(title.to_uppercase()).font(ty::section()).color(p.faint));
                ui.add_space(4.0);
                if let Some(item) = grid(ui, pictures, &items) {
                    picked = Some(item.pick());
                }
            }
        } else {
            // The organisation's first: they're few, and what's searched for is often one.
            let mut found: Vec<Item> = custom
                .iter()
                .filter(|e| e.name.to_lowercase().contains(&query) || e.keywords.iter().any(|k| k.contains(&query)))
                .map(Item::custom)
                .collect();
            found.extend(emoji::search(&query).into_iter().map(Item::of));
            found.truncate(MOST_FOUND);
            if enter {
                picked = found.first().map(|i| i.pick());
            }
            if found.is_empty() {
                ui.add_space(16.0);
                ui.vertical_centered(|ui| ui.label(RichText::new("No emoji found").font(ty::small()).color(p.faint)));
                ui.add_space(16.0);
            } else if let Some(item) = grid(ui, pictures, &found) {
                picked = Some(item.pick());
            }
        }
    });
    picked
}

/// Emoji in rows; only the ones on screen are fetched.
fn grid<'a>(ui: &mut Ui, pictures: &mut Pictures, items: &[Item<'a>]) -> Option<Item<'a>> {
    let p = colors();
    let mut picked = None;
    for row in items.chunks(COLUMNS) {
        let (line, _) = ui.allocate_exact_size(vec2(CELL * COLUMNS as f32, CELL), Sense::hover());
        if !ui.is_rect_visible(line) {
            continue;
        }
        for (i, item) in row.iter().enumerate() {
            let cell = Rect::from_min_size(line.min + vec2(CELL * i as f32, 0.0), vec2(CELL, CELL));
            let response = ui
                .interact(cell, ui.scope_id().with(("emoji", item.key)), Sense::click())
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .on_hover_text(match item.ch {
                    Some(_) => item.name.to_string(),
                    None => format!(":{}:", item.name),
                });
            if response.hovered() {
                ui.painter().rect_filled(cell.shrink(1.0), CornerRadius::same(8), p.hover);
            }
            item.paint(ui, pictures, cell.center(), 26.0);
            if response.clicked() {
                picked = Some(*item);
            }
        }
    }
    picked
}

const HOTBAR_SLOTS: usize = emoji::DEFAULT_REACTIONS.len();

pub struct ReactionEditor {
    keys: Vec<String>,
    picker: Picker,
    slot: usize,
}

impl ReactionEditor {
    pub fn new(keys: Vec<String>) -> Self {
        let slot = if keys.len() < HOTBAR_SLOTS { keys.len() } else { 0 };
        Self { keys, picker: Picker::default(), slot }
    }

    fn choose(&mut self, key: String) {
        match (self.slot < self.keys.len(), self.keys.iter().position(|k| *k == key)) {
            (true, Some(existing)) => self.keys.swap(self.slot, existing),
            (true, None) => self.keys[self.slot] = key,
            (false, Some(existing)) => self.slot = existing,
            (false, None) => self.keys.push(key),
        }
    }
}

pub fn edit_reactions(ctx: &egui::Context, ws: &mut Workspace) {
    let Some(editor) = &mut ws.reaction_editor else { return };
    let p = colors();
    let frame = egui::Frame::new().fill(p.panel).corner_radius(CornerRadius::same(16)).inner_margin(egui::Margin::same(22));
    let response = egui::Modal::new(egui::Id::unique("reaction-hotbar-editor")).frame(frame).show(ctx, |ui| {
        ui.label(RichText::new("Customize reaction hotbar").font(ty::title()).color(p.text));
        ui.label(RichText::new("Select a slot, then pick an emoji.").font(ty::small()).color(p.dim));
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            for slot in 0..(editor.keys.len() + 1).min(HOTBAR_SLOTS) {
                let (button, label) = match editor.keys.get(slot) {
                    Some(key) => {
                        let item = Item::reaction(key, &ws.custom_emoji);
                        (item.button(&mut ws.pictures, 24.0), format!("Slot {} · {}", slot + 1, item.name))
                    }
                    None => (egui::Button::new("+"), "Add a reaction".into()),
                };
                let response = ui.add(button.min_size(vec2(CELL, CELL)).selected(editor.slot == slot)).on_hover_text(&label);
                widgets::control(ui, &response, egui::Role::Button, &label);
                if response.clicked() {
                    editor.slot = slot;
                }
            }
        });
        ui.add_space(8.0);
        if let Some(picked) = show(
            ui,
            &mut ws.pictures,
            &mut editor.picker,
            "reaction-hotbar-editor",
            &ws.custom_emoji,
            ws.recent_emoji.as_deref().unwrap_or_default(),
            false,
        ) {
            editor.choose(picked.key);
        }
        ui.separator();
        ui.horizontal(|ui| {
            if ui.add_enabled(editor.slot < editor.keys.len(), egui::Button::new("Remove")).clicked() {
                editor.keys.remove(editor.slot);
            }
            if ui.button("Reset").on_hover_text("Restore default reactions").clicked() {
                editor.keys = emoji::default_reactions();
                editor.slot = 0;
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let save = ui.button("Done").clicked();
                let cancel = ui.button("Cancel").clicked();
                (save, cancel)
            })
            .inner
        })
        .inner
    });
    let (save, cancel) = response.inner;
    if save {
        ws.reaction_hotbar = std::mem::take(&mut editor.keys);
    }
    if save || cancel || response.should_close() {
        ws.reaction_editor = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn choosing_a_reaction_can_swap_replace_or_append() {
        let mut editor = ReactionEditor::new(vec!["like".into(), "heart".into()]);
        editor.choose("fire".into());
        assert_eq!(editor.keys, ["like", "heart", "fire"]);
        editor.slot = 0;
        editor.choose("fire".into());
        assert_eq!(editor.keys, ["fire", "heart", "like"]);
        editor.choose("star".into());
        assert_eq!(editor.keys, ["star", "heart", "like"]);
    }
}
