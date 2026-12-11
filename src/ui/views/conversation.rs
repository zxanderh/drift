//! The open conversation: a header, the messages as bubbles (others' on the left
//! with their picture, the user's own on the right), and the composer. In a channel
//! a post links to its thread. Right-clicking a message reacts, replies or copies.

use crate::model::event::{Event, What};
use crate::model::{Directory, Kind, Message, Picture, markdown, text, time};
use crate::ui::pictures::Pictures;
use crate::ui::style::icons::{self, Icon};
use crate::ui::style::{colors, metrics, typography as ty};
use crate::ui::views::emoji_picker;
use crate::ui::widgets;
use crate::ui::workspace::{Side, Workspace};
use eframe::egui::{self, Align, CornerRadius, Frame, Layout, Margin, Rect, RichText, Sense, Stroke, Ui, pos2, vec2};
use std::collections::HashMap;

/// The box's height with one line of text, and its tallest (more text scrolls in it).
const BOX_LOW: f32 = 56.0;
const BOX_HIGH: f32 = 260.0;
/// Room above and below the text inside the box.
const TEXT_PAD: f32 = 14.0;
/// Room above the box, and below it (for the formatting hint).
const ABOVE: f32 = 8.0;
const BELOW: f32 = 22.0;
/// The "replying to" / "editing" line above the composer.
const BANNER: f32 = 44.0;
/// The height of the row of files waiting to go: a card (46) and the gap above it.
const CHIPS: f32 = 52.0;
/// How wide a waiting file's name gets before it's cut.
const CHIP_NAME: f32 = 260.0;
/// The reactions offered on right-click.
const QUICK_REACTIONS: [(&str, &str); 6] =
    [("like", "👍"), ("heart", "❤"), ("laugh", "😆"), ("surprised", "😮"), ("sad", "😢"), ("praying", "🙏")];

/// What a click on a message asks for.
pub enum Action {
    OpenThread(String),
    React {
        message: String,
        key: String,
    },
    Quote(Message),
    Edit(Message),
    Delete(String),
    /// Bring a message into view and mark it (a reply's quote was clicked).
    Show(String),
    /// Show older messages too.
    Earlier,
    /// Mark the conversation unread from this message on.
    UnreadFrom(String),
    /// See a picture big.
    View(crate::ui::workspace::Viewing),
    /// Pick a conversation to forward the message to.
    Forward(Message),
    /// Pin the message in the conversation (true), or unpin it.
    Pin(Message, bool),
    /// Reply in a one-on-one chat with whoever wrote it, quoting it.
    ReplyPrivately(Message),
    /// Save a file shared in a message.
    Download(crate::model::File),
    /// Copy or save a picture in a message.
    Picture(widgets::PictureAction, String),
    /// Remind the user of a message then; None to not.
    Remind(Message, Option<i64>),
    /// Pick when to be reminded of a message.
    RemindAt(Message),
    /// Show someone's card (their id and name), where they were clicked.
    Profile(String, String, egui::Pos2),
}

/// Do what a click on a message asked for; `reply` when it came from the thread.
pub fn apply(ui: &Ui, ws: &mut Workspace, action: Action, reply: bool) {
    match action {
        Action::OpenThread(root) => {
            ws.thread = Some(root);
            ws.reply_draft.clear();
        }
        Action::React { message, key } => {
            ws.used_emoji(&key);
            ws.react(ui.ctx(), &message, &key);
        }
        Action::Quote(message) => {
            ws.quote(message, reply);
            focus_composer(ui, reply);
        }
        Action::Edit(message) => {
            ws.edit(&message, reply);
            focus_composer(ui, reply);
        }
        Action::Delete(id) => ws.delete(ui.ctx(), &id),
        Action::Show(id) => {
            ws.focus = Some(id);
            ws.focus_scrolled = false;
        }
        Action::View(viewing) => ws.viewing = Some(viewing),
        Action::UnreadFrom(message) => ws.unread_from(ui.ctx(), &message),
        Action::Forward(message) => ws.switcher = Some(super::switcher::Switcher::forwarding(message)),
        Action::Pin(message, pinned) => ws.pin_message(ui.ctx(), &message, pinned),
        Action::ReplyPrivately(message) => {
            ws.reply_privately(message);
            focus_composer(ui, false);
        }
        Action::Picture(what, url) => ws.picture(ui.ctx(), &url, what),
        Action::Remind(message, at) => ws.remind(&message, at),
        Action::RemindAt(message) => ws.custom_reminder = Some(super::remind::Custom::new(message)),
        Action::Profile(id, name, at) => super::profile::open(ui.ctx(), ws, &id, &name, at),
        Action::Download(file) => {
            let downloads = crate::ui::workspace::downloads_folder();
            let mut dialog = rfd::FileDialog::new().set_title("Download").set_file_name(&file.name);
            if let Some(dir) = downloads {
                dialog = dialog.set_directory(dir);
            }
            if let Some(to) = dialog.save_file() {
                ws.download(ui.ctx(), &file, to);
            }
        }
        Action::Earlier => {
            ws.newest += crate::ui::workspace::NEWEST;
            ws.earlier_from = ws.list_height.as_ref().map(|(_, h)| *h);
        }
    }
}

fn composer_id(reply: bool) -> egui::Id {
    egui::Id::unique(if reply { "reply-composer" } else { "composer" })
}

fn focus_composer(ui: &Ui, reply: bool) {
    ui.memory_mut(|m| m.request_focus(composer_id(reply)));
}

/// The composer's height: its box grows with the text typed, and it's taller with a
/// "replying to" or "editing" line, or pictures, on top.
pub fn composer_height(ws: &Workspace, reply: bool) -> f32 {
    let banner = ws.quoting.as_ref().is_some_and(|(r, _)| *r == reply) || ws.editing.as_ref().is_some_and(|(r, _)| *r == reply);
    let pictures = ws.attachments.iter().any(|(r, _)| *r == reply);
    ABOVE + box_height(ws, reply) + BELOW + if banner { BANNER } else { 0.0 } + if pictures { CHIPS } else { 0.0 }
}

/// The box's height for the text typed (as tall as it was last drawn).
fn box_height(ws: &Workspace, reply: bool) -> f32 {
    (ws.composer_text[usize::from(reply)] + 2.0 * TEXT_PAD).clamp(BOX_LOW, BOX_HIGH)
}

pub fn show(ui: &mut Ui, ws: &mut Workspace) {
    let p = colors();
    let full = ui.max_rect();
    let header = Rect::from_min_size(full.min, vec2(full.width(), metrics::HEADER));

    let Some(id) = ws.open.clone() else {
        empty(ui, ws.directory.is_some());
        return;
    };
    let directory = ws.directory.clone().unwrap_or_default();
    let conversation = directory.conversation(&id).cloned();
    let kind = conversation.as_ref().map(|c| c.kind);
    let is_channel = kind == Some(Kind::Channel) || directory.channel(&id).is_some();
    let can_write = kind != Some(Kind::Feed);

    head(ui, ws, header, &directory, &id);
    ui.painter().hline(full.x_range(), header.bottom() - 0.5, Stroke::new(1.0, p.line));
    // The latest pinned message in a strip under the header.
    let mut top = header.bottom();
    if !ws.pinned.is_empty() {
        let strip = Rect::from_min_size(pos2(full.left(), top), vec2(full.width(), PIN_STRIP));
        pin_strip(ui, ws, strip);
        top = strip.bottom();
    }

    let bottom = if can_write { full.bottom() - composer_height(ws, false) } else { full.bottom() };
    let body = Rect::from_min_max(pos2(full.left(), top), pos2(full.right(), bottom));
    let mut page = ui.new_child(egui::UiBuilder::new().max_rect(body).layout(Layout::top_down(Align::Min)));
    let mut action = None;
    match ws.messages.clone() {
        None => {
            page.add_space(40.0);
            page.vertical_centered(|ui| ui.spinner());
        }
        Some(messages) => {
            // Drawn the first time: laid out once unseen, so the list opens at its newest
            // messages rather than showing its oldest for a frame.
            if ws.drawn.as_deref() != Some(id.as_str()) {
                ws.drawn = Some(id.clone());
                ui.ctx().request_discard("a conversation's first layout");
            }
            // Finding: the matches are marked in the text (the list panel lists them).
            let query = ws.find.as_deref().map(str::trim).filter(|q| !q.is_empty()).map(str::to_string);
            widgets::set_highlight(query.clone());
            let me = ws.me_id.clone();
            let open_thread = ws.thread.clone();
            let focus = ws.focus.clone();
            let read_by = ws.read_by.clone();
            let members = conversation.as_ref().map(|c| c.members.clone()).unwrap_or_default();
            let names = ws.names();
            let authors = ws.authors();
            let private = ws.private_chats();
            let reminders = ws.reminders_here();
            let custom_emoji = ws.custom_emoji.clone();
            let recent_emoji = ws.recent_emoji.clone().unwrap_or_default();
            let pins: Vec<String> = ws.pinned.iter().map(|m| m.id.clone()).collect();
            let can_pin = ws.can_pin();
            let mut view = View {
                me: &me,
                read_by: &read_by,
                channel: is_channel,
                meeting: kind == Some(Kind::Meeting),
                open: open_thread.as_deref(),
                focus: focus.as_deref(),
                scrolled: ws.focus_scrolled,
                newest: ws.newest,
                conversation: &id,
                top_at: None,
                custom_emoji: &custom_emoji,
                recent_emoji: &recent_emoji,
                new_after: ws.new_after,
                new_scrolled: ws.new_scrolled || ws.focus.is_some(),
                members: &members,
                names: &names,
                authors: &authors,
                private: &private,
                reminders: &reminders,
                compact: ws.options.compact,
                pins: can_pin.then_some(pins.as_slice()),
            };
            let mut area = egui::ScrollArea::vertical().id_salt(("messages", &id)).stick_to_bottom(true).auto_shrink([false, false]);
            if let Some(y) = ws.scroll_to.take() {
                // Not pulled back to the bottom while it was there.
                area = area.vertical_scroll_offset(y).stick_to_bottom(false);
            }
            let scrolled = area.show(&mut page, |ui| {
                Frame::new().inner_margin(Margin::symmetric(metrics::PAGE_PAD as i8, 10)).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    if messages.is_empty() {
                        ui.add_space(30.0);
                        ui.vertical_centered(|ui| ui.label(RichText::new("No messages yet. Say hello.").font(ty::body()).color(p.faint)));
                    } else {
                        action = list(ui, &mut ws.pictures, &messages, &mut view);
                    }
                });
            });
            // The list grew or shrank (a picture came, "Seen" moved): this frame was drawn
            // at the old scroll position, so it's laid out again at the new one rather
            // than shown a frame off.
            let height = scrolled.content_size.y;
            // Earlier messages came in above: stay on what was in view.
            if let Some(before) = ws.earlier_from.filter(|before| *before != height) {
                ws.earlier_from = None;
                ws.scroll_to = Some(scrolled.state.clamped_offset().y + height - before);
            }
            if ws.list_height.as_ref().is_some_and(|(of, h)| *of == id && *h != height) {
                ui.ctx().request_discard("the message list changed height");
            }
            ws.list_height = Some((id.clone(), height));
            // Scrolled up: the day of the message on top, floating over the list.
            let offset = scrolled.state.clamped_offset().y;
            let from_bottom = height - scrolled.inner_rect.height() - offset;
            if (offset - ws.scrolled_at.0).abs() > 0.5 && from_bottom > 40.0 {
                ws.scrolled_at.1 = Some(std::time::Instant::now());
            }
            ws.scrolled_at.0 = offset;
            if let (Some(at), Some(since)) = (view.top_at, ws.scrolled_at.1) {
                floating_day(ui, scrolled.inner_rect, at, since.elapsed().as_secs_f32());
            }
            // At the bottom, everything's seen; scrolled up, a button back down (with
            // how many came in meanwhile).
            let newest = messages.last().map(|m| m.id.clone());
            if from_bottom <= 40.0 || ws.seen_down_to.as_ref().is_none_or(|(c, _)| *c != id) {
                ws.seen_down_to = newest.map(|m| (id.clone(), m));
            } else if from_bottom > 300.0 || newest.as_ref() != ws.seen_down_to.as_ref().map(|(_, m)| m) {
                let seen = ws.seen_down_to.as_ref().map(|(_, m)| m.clone()).unwrap_or_default();
                let after = messages.iter().position(|m| m.id == seen).map_or(0, |at| at + 1);
                let new = messages[after..].iter().filter(|m| m.author.id != me && m.root.is_none()).count();
                if jump_down(ui, scrolled.inner_rect, new) {
                    ws.scroll_to = Some(height);
                }
            }
            // The focused message is in the main list unless it's a reply (then the thread scrolls).
            if ws.thread.is_none() || !is_channel {
                ws.focus_scrolled |= view.scrolled;
            }
            ws.new_scrolled |= view.new_scrolled;
        }
    }
    if let Some(action) = action {
        apply(ui, ws, action, false);
    }
    notice(ui, ws, body);
    if ws.pins_open && !ws.pinned.is_empty() {
        pins(ui, ws, body);
    }
    if can_write {
        let rect = Rect::from_min_max(pos2(full.left(), bottom), full.max);
        let name = conversation.as_ref().map_or(String::new(), |c| c.title.clone());
        let hint = if is_channel { format!("Message #{name}") } else { format!("Message {name}") };
        composer(ui, ws, rect, &hint, false);
    }
}

/// The header: the conversation's picture or mark, its name, where it belongs, and
/// actions in small squares.
fn head(ui: &mut Ui, ws: &mut Workspace, rect: Rect, directory: &Directory, id: &str) {
    let p = colors();
    let conversation = directory.conversation(id);
    let inner = rect.shrink2(vec2(metrics::PAGE_PAD, 0.0));
    let pic = Rect::from_min_size(pos2(inner.left(), rect.center().y - 18.0), vec2(36.0, 36.0));
    match conversation.map(|c| c.kind) {
        Some(Kind::Chat) => {
            let c = conversation.expect("a chat");
            let picture = c.picture.as_ref().and_then(|pic| ws.pictures.get(pic));
            let mut child = ui.new_child(egui::UiBuilder::new().max_rect(pic));
            widgets::avatar(&mut child, &c.id, &c.title, 36.0, picture);
            if let Some(presence) = ws.presence_of(c) {
                widgets::presence_dot(ui.painter(), pic.right_bottom() - vec2(4.0, 4.0), 5.0, presence, p.panel);
                ui.interact(pic, ui.scope_id().with("head-presence"), Sense::hover()).on_hover_text(presence.label());
            }
        }
        kind => {
            ui.painter().rect_filled(pic, CornerRadius::same(11), p.surface);
            let icon = match kind {
                Some(Kind::Meeting) => Icon::Calendar,
                Some(Kind::Feed) => Icon::Bell,
                _ => Icon::Hash,
            };
            icons::paint(ui.painter(), Rect::from_center_size(pic.center(), vec2(17.0, 17.0)), icon, p.dim);
        }
    }
    let sub = if let Some((team, _)) = directory.channel(id) {
        team.name.clone()
    } else {
        match conversation.map(|c| c.kind) {
            Some(Kind::Meeting) => "Meeting chat".into(),
            Some(Kind::Feed) => "Mentions and replies".into(),
            _ => String::new(),
        }
    };
    let text = Rect::from_min_max(pos2(pic.right() + 12.0, rect.top()), pos2(inner.right() - 130.0, rect.bottom()));
    let mut t = ui.new_child(egui::UiBuilder::new().max_rect(text).layout(Layout::top_down(Align::Min)));
    t.add_space(if sub.is_empty() { 22.0 } else { 13.0 });
    t.spacing_mut().item_spacing.y = 1.0;
    let name = conversation.map_or("", |c| c.title.as_str());
    t.add(egui::Label::new(RichText::new(name).font(ty::title()).color(p.text)).truncate().selectable(false));
    // In a one-on-one chat, their picture and name open their card.
    let other = conversation.filter(|c| c.kind == Kind::Chat).and_then(|c| match c.members.as_slice() {
        [one] => Some(one.clone()),
        _ => None,
    });
    if let Some(person) = other {
        let who = pic.union(t.min_rect());
        let r = ui.interact(who, ui.scope_id().with("head-person"), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
        if r.clicked() {
            super::profile::open(ui.ctx(), ws, &person.id, &person.name, pic.left_bottom());
        }
    }
    if !sub.is_empty() {
        t.label(RichText::new(sub).font(ty::small()).color(p.faint));
    }

    let mut x = inner.right();
    let join = conversation.and_then(|c| c.join_url.clone());
    let mut square = |ui: &mut Ui, icon: Icon, hint: &str| {
        x -= 34.0;
        let r = Rect::from_min_size(pos2(x, rect.center().y - 17.0), vec2(34.0, 34.0));
        x -= 8.0;
        let response = ui.interact(r, ui.scope_id().with(("head", hint)), Sense::click()).on_hover_text(hint);
        ui.painter().rect_filled(r, CornerRadius::same(10), if response.hovered() { p.hover } else { p.surface });
        icons::paint(ui.painter(), Rect::from_center_size(r.center(), vec2(16.0, 16.0)), icon, p.dim);
        response
    };
    if let Some(url) = &join
        && square(ui, Icon::Video, "Join the meeting in Teams").clicked()
    {
        ui.ctx().open_url(egui::OpenUrl::new_tab(crate::teams::web_join(url)));
    }
    if square(ui, Icon::Members, "People here").clicked() {
        ws.side = if ws.side == Side::People { Side::List } else { Side::People };
    }
    let find_keys = ui.ctx().format_shortcut(&egui::KeyboardShortcut::new(egui::Modifiers::COMMAND, egui::Key::F));
    if square(ui, Icon::Search, &format!("Find in this conversation ({find_keys})")).clicked()
        || ui.input_mut(|i| i.consume_shortcut(&egui::KeyboardShortcut::new(egui::Modifiers::COMMAND, egui::Key::F)))
    {
        if ws.find.is_some() {
            ws.stop_find();
        } else {
            ws.start_find();
            ui.memory_mut(|m| m.request_focus(find_id()));
        }
    }
    // The find field, left of the buttons, while finding: what's typed, which match
    // is shown of how many, and ↑ ↓ to go between them (also Shift+Enter / Enter).
    if ws.find.is_some() {
        let field = Rect::from_min_size(pos2(x - 300.0, rect.center().y - 17.0), vec2(300.0, 34.0));
        ui.painter().rect(field, CornerRadius::same(10), p.surface, Stroke::new(1.5, p.accent_fill), egui::StrokeKind::Inside);
        icons::paint(
            ui.painter(),
            Rect::from_min_size(pos2(field.left() + 10.0, field.center().y - 7.5), vec2(15.0, 15.0)),
            Icon::Search,
            p.accent,
        );
        let count = ws.found().len();
        let typed = ws.find.as_deref().is_some_and(|q| !q.trim().is_empty());
        // ↑ ↓ on the right, the count left of them.
        let mut step = 0i32;
        for (k, icon, tip) in [(0, Icon::ChevronDown, "Older match (Enter)"), (1, Icon::ChevronUp, "Newer match (Shift+Enter)")] {
            let r = Rect::from_center_size(pos2(field.right() - 16.0 - 26.0 * k as f32, field.center().y), vec2(24.0, 24.0));
            let b = ui.interact(r, ui.scope_id().with(("find-step", k)), Sense::click()).on_hover_text(tip);
            if b.hovered() && count > 0 {
                ui.painter().rect_filled(r, CornerRadius::same(6), p.hover);
            }
            icons::paint(ui.painter(), Rect::from_center_size(r.center(), vec2(13.0, 13.0)), icon, if count > 0 { p.dim } else { p.faint });
            if b.clicked() && count > 0 {
                step = if k == 0 { 1 } else { -1 };
            }
        }
        if typed {
            let label = if count == 0 { "No matches".to_string() } else { format!("{} of {count}", ws.find_index + 1) };
            let color = if count == 0 { p.danger } else { p.faint };
            ui.painter().text(pos2(field.right() - 62.0, field.center().y), egui::Align2::RIGHT_CENTER, label, ty::meta(), color);
        }
        let line = ui.painter().layout_no_wrap("Ag".into(), ty::small(), p.text).size().y;
        let text = Rect::from_min_max(
            pos2(field.left() + 32.0, field.center().y - line / 2.0),
            pos2(field.right() - 130.0, field.center().y + line / 2.0),
        );
        let mut c = ui.new_child(egui::UiBuilder::new().max_rect(text));
        let query = ws.find.get_or_insert_default();
        let response = c.add(
            egui::TextEdit::singleline(query)
                .id(find_id())
                .hint_text(RichText::new("Find in this conversation").font(ty::small()).color(p.faint))
                .font(ty::small())
                .frame(Frame::NONE)
                .margin(Margin::ZERO)
                .desired_width(f32::INFINITY),
        );
        if response.changed() {
            ws.show_found(0);
        }
        if response.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
            step = if ui.input(|i| i.modifiers.shift) { -1 } else { 1 };
            response.request_focus();
        }
        if step != 0 && count > 0 {
            ws.show_found((ws.find_index as i64 + i64::from(step)).rem_euclid(count as i64) as usize);
        }
        if response.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Escape)) {
            ws.stop_find();
        }
    }
}

/// The pinned strip's height.
const PIN_STRIP: f32 = 46.0;
/// How much of a pinned message its hover shows, in characters.
const PIN_HOVER: usize = 400;

/// The latest pinned message, one line of it: clicked, it's shown where it is in the
/// conversation (or, further back than what's loaded, in the list of pins). With more
/// than one, a button for the list of them all.
fn pin_strip(ui: &mut Ui, ws: &mut Workspace, rect: Rect) {
    let p = colors();
    let Some(m) = ws.pinned.first().cloned() else { return };
    let count = ws.pinned.len();
    let inner = rect.shrink2(vec2(metrics::PAGE_PAD, 0.0));
    // The list's button on the right, the message filling the rest.
    let all = (count > 1).then(|| {
        let label = format!("{count} pinned");
        let galley = ui.painter().layout_no_wrap(label, ty::small_strong(), p.dim);
        let size = vec2(galley.size().x + 34.0, 28.0);
        (Rect::from_min_size(pos2(inner.right() - size.x, rect.center().y - size.y / 2.0), size), galley)
    });
    let right = all.as_ref().map_or(inner.right(), |(r, _)| r.left() - 10.0);
    let area = Rect::from_min_max(pos2(inner.left(), rect.top() + 4.0), pos2(right, rect.bottom() - 4.0));
    let said = text::flatten(&m.body);
    let response = ui.interact(area, ui.scope_id().with("pin-strip"), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
    widgets::control(ui, &response, egui::Role::Button, &format!("Pinned message from {}: {said}", m.author.name));
    let response = response.on_hover_ui(|ui| {
        ui.set_max_width(420.0);
        ui.label(RichText::new(&m.author.name).font(ty::small_strong()).color(p.text));
        // A long one (a whole table, say) is for the list of pins.
        let mut short: String = said.chars().take(PIN_HOVER).collect();
        if short.len() < said.len() {
            short.push('…');
        }
        ui.label(RichText::new(short).font(ty::small()).color(p.text));
        ui.label(RichText::new(format!("{} · click to show it", ago(m.at))).font(ty::meta()).color(p.faint));
    });
    ui.painter().rect_filled(rect, CornerRadius::ZERO, p.panel);
    if response.hovered() {
        ui.painter().rect_filled(area.expand2(vec2(6.0, 0.0)), CornerRadius::same(8), p.hover);
    }
    // An accent bar, the pin, then who and what.
    let bar = Rect::from_min_size(pos2(area.left(), area.top() + 5.0), vec2(3.0, area.height() - 10.0));
    ui.painter().rect_filled(bar, CornerRadius::same(2), p.accent);
    icons::paint(ui.painter(), Rect::from_center_size(pos2(bar.right() + 16.0, area.center().y), vec2(16.0, 16.0)), Icon::Pin, p.accent);
    let text_rect = Rect::from_min_max(pos2(bar.right() + 32.0, area.top()), pos2(area.right() - 4.0, area.bottom()));
    let mut t = ui.new_child(egui::UiBuilder::new().max_rect(text_rect).layout(Layout::top_down(Align::Min)));
    t.add_space(3.0);
    t.spacing_mut().item_spacing.y = 0.0;
    let who = if count > 1 { format!("Pinned · {}", m.author.name) } else { format!("Pinned message · {}", m.author.name) };
    t.add(egui::Label::new(RichText::new(who).font(ty::meta()).color(p.accent)).truncate().selectable(false));
    t.add(egui::Label::new(RichText::new(said).font(ty::small()).color(p.text)).truncate().selectable(false));
    if response.clicked() && !ws.show_pinned(&m.id) {
        ws.show_further_back(ui.ctx(), &m.id, m.at);
    }
    unpin_menu(ws, &response, &m);
    if let Some((r, galley)) = all {
        let b = ui.interact(r, ui.scope_id().with("pins-all"), Sense::click()).on_hover_text("All pinned messages");
        widgets::control(ui, &b, egui::Role::Button, "All pinned messages");
        let fill = if b.hovered() || ws.pins_open { p.hover } else { p.surface };
        ui.painter().rect_filled(r, CornerRadius::same(8), fill);
        let chevron = if ws.pins_open { Icon::ChevronUp } else { Icon::ChevronDown };
        ui.painter().galley(pos2(r.left() + 10.0, r.center().y - galley.size().y / 2.0), galley, p.dim);
        icons::paint(ui.painter(), Rect::from_center_size(pos2(r.right() - 13.0, r.center().y), vec2(13.0, 13.0)), chevron, p.dim);
        if b.clicked() {
            ws.pins_open = !ws.pins_open;
        }
    }
    ui.painter().hline(rect.x_range(), rect.bottom() - 0.5, Stroke::new(1.0, p.line));
}

/// A pinned message's right-click menu: unpinning it, where that can be done.
fn unpin_menu(ws: &mut Workspace, response: &egui::Response, m: &Message) {
    if !ws.can_pin() {
        return;
    }
    response.context_menu(|ui| {
        if ui.button("Unpin").clicked() {
            ws.pin_message(ui.ctx(), m, false);
            ui.close();
        }
    });
}

/// Every pinned message, the latest pinned first, over the top of the conversation:
/// who, when, and all of what they said. One that's loaded is shown where it is when
/// clicked. Esc or a click outside closes it.
fn pins(ui: &mut Ui, ws: &mut Workspace, body: Rect) {
    let p = colors();
    let width = (body.width() - 2.0 * metrics::PAGE_PAD).clamp(200.0, 640.0);
    let at = pos2(body.right() - metrics::PAGE_PAD - width, body.top() + 6.0);
    let pinned = ws.pinned.clone();
    let authors = ws.authors();
    let loaded: Vec<bool> = pinned.iter().map(|m| ws.messages.iter().flatten().any(|l| l.id == m.id)).collect();
    let mut show = None;
    let mut back = None;
    let fetching = ws.fetching_back();
    let mut close = false;
    let area = egui::Area::new(egui::Id::unique("pins")).order(egui::Order::Foreground).fixed_pos(at).show(ui.ctx(), |ui| {
        Frame::new()
            .fill(p.panel)
            .stroke(Stroke::new(1.0, p.border))
            .corner_radius(CornerRadius::same(12))
            .shadow(egui::Shadow { offset: [0, 6], blur: 18, spread: 0, color: egui::Color32::from_black_alpha(50) })
            .inner_margin(Margin::same(8))
            .show(ui, |ui| {
                ui.set_width(width - 16.0);
                ui.horizontal(|ui| {
                    ui.add_space(6.0);
                    ui.label(RichText::new(format!("Pinned messages ({})", pinned.len())).font(ty::small_strong()).color(p.text));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if widgets::icon_button(ui, Icon::Close, "Close").clicked() {
                            close = true;
                        }
                    });
                });
                egui::ScrollArea::vertical().max_height((body.height() - 80.0).clamp(120.0, 420.0)).show(ui, |ui| {
                    for (i, m) in pinned.iter().enumerate() {
                        // The hover fill goes behind the item, drawn once it's laid out.
                        let behind = ui.painter().add(egui::Shape::Noop);
                        let item = Frame::new().inner_margin(Margin::symmetric(8, 6)).corner_radius(CornerRadius::same(8)).show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.horizontal(|ui| {
                                ui.label(RichText::new(&m.author.name).font(ty::small_strong()).color(p.text));
                                ui.label(RichText::new(ago(m.at)).font(ty::meta()).color(p.faint));
                            });
                            widgets::blocks(ui, &mut ws.pictures, &m.body, &authors);
                            if !loaded[i] {
                                let said = if fetching {
                                    "Loading earlier messages…"
                                } else if ws.not_back.as_deref() == Some(m.id.as_str()) {
                                    "Not in the history drift can reach"
                                } else {
                                    "Further back · click to load and show it"
                                };
                                ui.label(RichText::new(said).font(ty::meta()).color(p.faint));
                            }
                        });
                        let r = item.response.rect;
                        {
                            let b = ui
                                .interact(r, ui.scope_id().with(("pin", &m.id)), Sense::click())
                                .on_hover_cursor(egui::CursorIcon::PointingHand);
                            widgets::control(ui, &b, egui::Role::Button, &format!("Show the message from {}", m.author.name));
                            if b.hovered() {
                                ui.painter().set(behind, egui::Shape::rect_filled(r, CornerRadius::same(8), p.hover));
                            }
                            if b.clicked() && loaded[i] {
                                show = Some(m.id.clone());
                            } else if b.clicked() {
                                back = Some((m.id.clone(), m.at));
                            }
                            unpin_menu(ws, &b, m);
                        }
                        if i + 1 < pinned.len() {
                            ui.painter().hline(
                                r.x_range().shrink(8.0),
                                r.bottom() + ui.spacing().item_spacing.y / 2.0,
                                Stroke::new(1.0, p.line),
                            );
                        }
                    }
                });
            });
    });
    // The strip's own button toggles it: a click there isn't one outside.
    let on_strip = ui.ctx().pointer_interact_pos().is_some_and(|pos| pos.y < body.top() && pos.y > body.top() - PIN_STRIP);
    if close || ui.input(|i| i.key_pressed(egui::Key::Escape)) || (area.response.clicked_elsewhere() && !on_strip) {
        ws.pins_open = false;
    }
    if let Some(id) = show {
        ws.show_pinned(&id);
    }
    if let Some((id, at)) = back {
        ws.show_further_back(ui.ctx(), &id, at);
    }
}

/// What a notice's button does.
enum NoticeAction {
    Retry(bool),
    Undo,
    Reconnect,
    Dismiss,
}

/// One notice over the top of the conversation, the most pressing first: a message
/// that couldn't be sent, a delete that can still be undone, Teams out of reach, an error.
fn notice(ui: &mut Ui, ws: &mut Workspace, body: Rect) {
    let p = colors();
    let open = ws.open.clone().unwrap_or_default();
    let (text, danger, button) = if let Some((_, reply, why)) = ws.unsent.as_ref().filter(|(c, ..)| *c == open) {
        (format!("Your message wasn't sent. {why}"), true, Some(("Retry", NoticeAction::Retry(*reply))))
    } else if ws.pending_delete.as_ref().is_some_and(|d| d.is_in(&open)) {
        ("Message deleted".to_string(), false, Some(("Undo", NoticeAction::Undo)))
    } else if ws.offline {
        ("Can't reach Teams. Trying again…".to_string(), true, Some(("Retry now", NoticeAction::Reconnect)))
    } else if let Some(error) = &ws.error {
        (error.clone(), true, None)
    } else {
        return;
    };
    let width = (body.width() - 40.0).min(560.0);
    let area = Rect::from_center_size(pos2(body.center().x, body.top() + 30.0), vec2(width, 38.0));
    let mut action = None;
    egui::Area::new(egui::Id::unique("notice")).order(egui::Order::Foreground).fixed_pos(area.min).show(ui.ctx(), |ui| {
        Frame::new()
            .fill(p.panel)
            .stroke(Stroke::new(1.0, if danger { p.danger.gamma_multiply(0.6) } else { p.border }))
            .corner_radius(CornerRadius::same(12))
            .shadow(egui::Shadow { offset: [0, 4], blur: 14, spread: 0, color: egui::Color32::from_black_alpha(40) })
            .inner_margin(Margin { left: 14, right: 6, top: 6, bottom: 6 })
            .show(ui, |ui| {
                ui.set_width(width - 20.0);
                ui.horizontal(|ui| {
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if widgets::icon_button(ui, Icon::Close, "Dismiss").clicked() {
                            action = Some(NoticeAction::Dismiss);
                        }
                        if let Some((label, act)) = button {
                            let label = RichText::new(label).font(ty::small_strong()).color(p.accent);
                            if ui.add(egui::Button::new(label).frame(false)).on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                                action = Some(act);
                            }
                        }
                        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                            let color = if danger { p.danger } else { p.text };
                            ui.add(egui::Label::new(RichText::new(text).font(ty::small()).color(color)).truncate());
                        });
                    });
                });
            });
    });
    match action {
        Some(NoticeAction::Retry(reply)) => ws.send(ui.ctx(), reply),
        Some(NoticeAction::Undo) => ws.undo_delete(),
        Some(NoticeAction::Reconnect) => ws.refresh(),
        Some(NoticeAction::Dismiss) => {
            // The most pressing one goes; a delete is kept (it just stops being undoable).
            if ws.unsent.as_ref().is_some_and(|(c, ..)| *c == open) {
                ws.unsent = None;
            } else if ws.pending_delete.as_ref().is_some_and(|d| d.is_in(&open)) {
                ws.commit_delete(ui.ctx());
            } else if ws.offline {
                ws.offline = false;
            } else {
                ws.error = None;
            }
        }
        None => {}
    }
}

fn find_id() -> egui::Id {
    egui::Id::unique("find")
}

fn empty(ui: &mut Ui, loaded: bool) {
    let p = colors();
    ui.vertical_centered(|ui| {
        ui.add_space(ui.available_height() / 2.0 - 30.0);
        let text = if loaded { "Pick a chat or a channel." } else { "Loading…" };
        ui.label(RichText::new(text).font(ty::body()).color(p.faint));
    });
}

/// A day, as a pill in the middle.
pub fn day_pill(ui: &mut Ui, at: i64) {
    let p = colors();
    ui.add_space(10.0);
    let label = time::day(at, time::now_ms());
    let galley = ui.painter().layout_no_wrap(label, ty::pill(), p.faint);
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 26.0), Sense::hover());
    let pill = Rect::from_center_size(rect.center(), vec2(galley.size().x + 24.0, 24.0));
    ui.painter().rect_filled(pill, CornerRadius::same(12), p.surface);
    ui.painter().galley(pill.center() - galley.size() / 2.0, galley, p.faint);
    ui.add_space(4.0);
}

/// A round button at the bottom of the list, back to the newest message; with
/// how many new ones are below, when there are. True when clicked.
fn jump_down(ui: &mut Ui, list: Rect, new: usize) -> bool {
    let p = colors();
    let label = match new {
        0 => "↓".to_string(),
        1 => "↓  1 new message".to_string(),
        n => format!("↓  {n} new messages"),
    };
    let galley = ui.painter().layout_no_wrap(label, ty::small_strong(), if new > 0 { p.on_accent } else { p.text });
    let size = vec2((galley.size().x + 28.0).max(36.0), 34.0);
    let rect = Rect::from_center_size(pos2(list.center().x, list.bottom() - 30.0), size);
    let response = ui.interact(rect, ui.scope_id().with("jump-down"), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
    widgets::control(ui, &response, egui::Role::Button, "Go to the newest message");
    let (fill, stroke) = if new > 0 { (p.accent_fill, Stroke::NONE) } else { (p.panel, Stroke::new(1.0, p.border)) };
    let painter = ui.painter().with_clip_rect(list);
    painter.rect(rect, CornerRadius::same(17), fill, stroke, egui::StrokeKind::Inside);
    painter.galley(rect.center() - galley.size() / 2.0, galley, p.text);
    response.clicked()
}

/// How long the floating day stays after scrolling stops, and its fade.
const FLOATING_DAY_STAYS: f32 = 1.2;
const FLOATING_DAY_FADE: f32 = 0.3;

/// The day of the message on top of the list, in a pill floating at the top while
/// the user scrolls through older messages.
fn floating_day(ui: &Ui, list: Rect, at: i64, since: f32) {
    let alpha = 1.0 - ((since - FLOATING_DAY_STAYS) / FLOATING_DAY_FADE).clamp(0.0, 1.0);
    if alpha <= 0.0 {
        return;
    }
    ui.ctx().request_repaint();
    let p = colors();
    let galley = ui.painter().layout_no_wrap(time::day(at, time::now_ms()), ty::pill(), p.dim.gamma_multiply(alpha));
    let pill = Rect::from_center_size(pos2(list.center().x, list.top() + 22.0), vec2(galley.size().x + 24.0, 24.0));
    let painter = ui.painter().with_clip_rect(list);
    painter.rect(
        pill,
        CornerRadius::same(12),
        p.panel.gamma_multiply(alpha),
        Stroke::new(1.0, p.border.gamma_multiply(alpha)),
        egui::StrokeKind::Inside,
    );
    painter.galley(pill.center() - galley.size() / 2.0, galley, p.dim.gamma_multiply(alpha));
}

/// The messages: in a channel its posts (replies are in their threads), in a chat
/// all of them; grouped by author into runs of bubbles.
/// How a list of messages is shown: whose they are, whether it's a channel, the post
/// whose thread is open, and a message to bring into view and mark.
pub struct View<'a> {
    pub me: &'a str,
    /// In a chat, up to which message each other member has read (for "Seen").
    pub read_by: &'a [(String, i64)],
    pub channel: bool,
    /// A meeting's chat (it's "named", as the meeting).
    pub meeting: bool,
    pub open: Option<&'a str>,
    pub focus: Option<&'a str>,
    /// Set once the focused message has been scrolled to.
    pub scrolled: bool,
    /// How many of the newest messages are shown (the rest behind "Show earlier").
    pub newest: usize,
    /// The conversation's id (for links to its messages).
    pub conversation: &'a str,
    /// When the message at the top of the visible part was sent (set by [`list`]).
    pub top_at: Option<i64>,
    /// For reacting with any emoji: the organisation's, and those picked lately.
    pub custom_emoji: &'a [crate::model::CustomEmoji],
    pub recent_emoji: &'a [String],
    /// The last message read before the conversation was opened (by id): a "New
    /// messages" line goes above the first one after it from someone else.
    pub new_after: Option<i64>,
    /// Set once the list has been scrolled to that line (or there's none to scroll to).
    pub new_scrolled: bool,
    /// Who's in the chat, for the names of those who've read a message.
    pub members: &'a [crate::model::Mention],
    /// Names by id, for who reacted.
    pub names: &'a HashMap<String, String>,
    /// Names by id, for who wrote a quoted message.
    pub authors: &'a HashMap<String, String>,
    /// The user's one-on-one chats, by who they're with (for replying privately).
    pub private: &'a HashMap<String, String>,
    /// When the user is to be reminded of a message, by its id.
    pub reminders: &'a HashMap<String, i64>,
    /// Smaller bubbles (the user's setting).
    pub compact: bool,
    /// The ids of the messages pinned, where messages can be pinned.
    pub pins: Option<&'a [String]>,
}

/// Who has read a message of the user's (by name) and who hasn't yet, in a chat
/// where the service says how far each member has read.
fn readers(m: &Message, view: &View) -> Option<(Vec<String>, Vec<String>)> {
    let id = m.id.parse::<i64>().ok()?;
    if view.read_by.is_empty() || view.me.is_empty() || m.author.id != view.me {
        return None;
    }
    let name = |who: &str| view.members.iter().find(|p| p.id == who).map_or_else(|| "Someone".to_string(), |p| p.name.clone());
    let (read, unread): (Vec<_>, Vec<_>) = view.read_by.iter().partition(|(_, up_to)| *up_to >= id);
    let names = |list: Vec<&(String, i64)>| {
        let mut n: Vec<String> = list.into_iter().map(|(who, _)| name(who)).collect();
        n.sort();
        n
    };
    Some((names(read), names(unread)))
}

/// The names of who has read a message, and who hasn't, as lines for a tooltip.
fn readers_text(read: &[String], unread: &[String]) -> String {
    let mut lines = Vec::new();
    if !read.is_empty() {
        lines.push(format!("Seen by {}", read.join(", ")));
    }
    if !unread.is_empty() {
        lines.push(format!("Not yet {}", unread.join(", ")));
    }
    lines.join("\n")
}

/// Whether `focus` is one of the replies to `m`.
fn thread_has(replies: &HashMap<&str, Vec<&Message>>, m: &Message, focus: &str) -> bool {
    replies.get(m.id.as_str()).is_some_and(|r| r.iter().any(|reply| reply.id == focus))
}

pub fn list(ui: &mut Ui, pictures: &mut Pictures, messages: &[Message], view: &mut View) -> Option<Action> {
    let channel = view.channel;
    let ids: std::collections::HashSet<&str> = messages.iter().map(|m| m.id.as_str()).collect();
    let mut replies: HashMap<&str, Vec<&Message>> = HashMap::new();
    let mut shown = Vec::new();
    for m in messages {
        match m.root.as_deref().filter(|r| channel && ids.contains(r)) {
            Some(root) => replies.entry(root).or_default().push(m),
            None => shown.push(m),
        }
    }
    // "Seen" goes under the user's newest message.
    let newest_mine = shown.iter().rev().find(|m| m.event.is_none() && !view.me.is_empty() && m.author.id == view.me).map(|m| m.id.clone());
    let mut action = None;
    // Only the newest are laid out (fewer pictures loading above them, and a short list
    // to scroll), back far enough to include a message to bring into view.
    let mut start = shown.len().saturating_sub(view.newest);
    if let Some(at) = view.focus.and_then(|f| shown.iter().position(|m| m.id == f || thread_has(&replies, m, f))) {
        start = start.min(at);
    }
    let first_new = view.new_after.and_then(|after| {
        shown.iter().position(|m| m.id.parse::<i64>().is_ok_and(|id| id > after) && (view.me.is_empty() || m.author.id != view.me))
    });
    if let Some(at) = first_new {
        start = start.min(at);
    }
    if start > 0 {
        ui.vertical_centered(|ui| {
            let label = RichText::new("Show earlier messages").font(ty::small_strong()).color(colors().accent);
            if ui.add(egui::Button::new(label).frame(false)).on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                action = Some(Action::Earlier);
            }
        });
        ui.add_space(6.0);
    }
    let shown = &shown[start..];
    for (i, m) in shown.iter().enumerate() {
        let prev = i.checked_sub(1).map(|j| shown[j]);
        let next = shown.get(i + 1).copied();
        let thread = replies.get(m.id.as_str()).map(Vec::as_slice).unwrap_or(&[]);
        let new_day = prev.is_none_or(|prev| time::day_number(prev.at) != time::day_number(m.at));
        if ui.cursor().top() <= ui.clip_rect().top() + 40.0 {
            view.top_at = Some(m.at);
        }
        if new_day {
            day_pill(ui, m.at);
        }
        if first_new == Some(start + i) {
            let line = new_messages(ui);
            if !view.new_scrolled {
                ui.scroll_to_rect(line, Some(Align::Min));
                view.new_scrolled = true;
            }
        }
        if let Some(event) = &m.event {
            event_line(ui, event, view);
            continue;
        }
        let prev_thread = prev.is_some_and(|prev| replies.contains_key(prev.id.as_str()));
        let first = new_day || prev_thread || !prev.is_some_and(|prev| continues(prev, m));
        let last = !thread.is_empty() || !next.is_some_and(|n| continues(m, n) && time::day_number(n.at) == time::day_number(m.at));
        let threaded = channel.then_some(thread);
        if let Some(a) = bubble(ui, pictures, m, view, first, last, threaded) {
            action = Some(a);
        }
        if m.sending {
            sending(ui);
        } else if newest_mine.as_deref() == Some(m.id.as_str()) && !view.read_by.is_empty() {
            seen(ui, m, view);
        }
    }
    action
}

/// A line with "New messages" above the first unread one.
fn new_messages(ui: &mut Ui) -> Rect {
    let p = colors();
    ui.add_space(8.0);
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 18.0), Sense::hover());
    let galley = ui.painter().layout_no_wrap("New messages".into(), ty::meta(), p.accent);
    let label = Rect::from_center_size(rect.center(), galley.size() + vec2(16.0, 0.0));
    let stroke = Stroke::new(1.0, p.accent.gamma_multiply(0.6));
    ui.painter().hline(rect.left()..=label.left(), rect.center().y, stroke);
    ui.painter().hline(label.right()..=rect.right(), rect.center().y, stroke);
    ui.painter().galley(label.center() - galley.size() / 2.0, galley, p.accent);
    ui.add_space(2.0);
    // Some room above it when it's scrolled to the top.
    rect.expand2(vec2(0.0, 40.0))
}

fn continues(prev: &Message, m: &Message) -> bool {
    prev.event.is_none() && m.event.is_none() && prev.author.id == m.author.id && m.at - prev.at < metrics::GROUP_GAP
}

/// Something that happened to the conversation (someone added, a new name), as a
/// quiet line between the messages, as Teams shows it.
fn event_line(ui: &mut Ui, event: &Event, view: &View) {
    let p = colors();
    let told = event.told(
        view.authors,
        view.me,
        if view.channel {
            "team"
        } else if view.meeting {
            "meeting"
        } else {
            "chat"
        },
    );
    ui.add_space(10.0);
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        ui.add_space(6.0);
        let icon = match event.what {
            What::MeetingStarted | What::MeetingEnded(_) => Icon::Video,
            _ => Icon::Members,
        };
        widgets::icon(ui, icon, 15.0, p.faint);
        ui.label(RichText::new(told).font(ty::small()).color(p.dim));
    });
    ui.add_space(6.0);
}

/// The id of a message's "More actions" menu.
fn more_menu_id(conversation: &str, message: &str) -> egui::Id {
    egui::Id::unique(("message-more", conversation, message))
}

/// The bar over a message while the pointer's on it: quick reactions, quote, and a
/// menu of the rest. It stays while its menu is open.
fn hover_bar(ui: &mut Ui, pictures: &mut Pictures, m: &Message, mine: bool, thread: bool, view: &View, bubble: Rect) -> Option<Action> {
    let conversation = view.conversation;
    const CELL: f32 = 32.0;
    let p = colors();
    let more_id = more_menu_id(conversation, &m.id);
    let emoji_id = egui::Id::unique(("message-emoji", conversation, &m.id));
    let menu_open = egui::Popup::is_id_open(ui.ctx(), more_id) || egui::Popup::is_id_open(ui.ctx(), emoji_id);
    let cells = QUICK_REACTIONS.len() + 3;
    let size = vec2(CELL * cells as f32 + 8.0, CELL + 6.0);
    let x = if mine { bubble.left() + 8.0 } else { (bubble.right() - size.x - 8.0).max(bubble.left() + 8.0) };
    // Inside the list, whatever the bubble's width (a short one of the user's sits at
    // the right edge, and the bar would run past it).
    let room = ui.clip_rect().shrink(6.0);
    let x = x.min(room.right() - size.x).max(room.left());
    let bar = Rect::from_min_size(pos2(x, bubble.top() - size.y + 10.0), size);
    // One bar at a time: a bar reaches over the bubble above, and the pointer on it
    // is on both. The bar shown last frame keeps it.
    let shown_id = egui::Id::unique("hover-bar");
    let frame = ui.ctx().cumulative_frame_nr();
    let shown: Option<(String, Rect)> = ui
        .ctx()
        .data(|d| d.get_temp::<(String, Rect, u64)>(shown_id))
        .filter(|(_, _, at)| frame.saturating_sub(*at) <= 1)
        .map(|(id, r, _)| (id, r));
    let pointer = ui.ctx().pointer_hover_pos();
    let on_other_bar = shown.as_ref().is_some_and(|(id, r)| *id != m.id && pointer.is_some_and(|at| r.contains(at)));
    let on_own_bar = shown.as_ref().is_some_and(|(id, _)| *id == m.id) && pointer.is_some_and(|at| bar.contains(at));
    // DRIFT_DEMO_HOVER=<message>: the bar shown over that message, as if pointed at.
    let over = !on_other_bar && (pointer.is_some_and(|at| bubble.contains(at)) || on_own_bar)
        || std::env::var("DRIFT_DEMO_HOVER").is_ok_and(|id| id == m.id);
    if !(over || menu_open) || ui.is_sizing_pass() {
        return None;
    }
    ui.ctx().data_mut(|d| d.insert_temp(shown_id, (m.id.clone(), bar, frame)));
    ui.painter().add(
        egui::Shadow { offset: [0, 3], blur: 10, spread: 0, color: egui::Color32::from_black_alpha(30) }
            .as_shape(bar, CornerRadius::same(10)),
    );
    ui.painter().rect(bar, CornerRadius::same(10), p.panel, Stroke::new(1.0, p.border), egui::StrokeKind::Inside);
    let mut action = None;
    let cell = |i: usize| Rect::from_min_size(pos2(bar.left() + 4.0 + CELL * i as f32, bar.top() + 3.0), vec2(CELL, CELL));
    for (i, (key, emoji)) in QUICK_REACTIONS.iter().enumerate() {
        let rect = cell(i);
        let response = ui.interact(rect, ui.scope_id().with(("react", &m.id, i)), Sense::click()).on_hover_text(*key);
        widgets::control(ui, &response, egui::Role::Button, &format!("React with {key}"));
        if response.hovered() {
            ui.painter().rect_filled(rect.shrink(1.0), CornerRadius::same(8), p.hover);
        }
        match pictures.get(&Picture::Emoji(key.to_string())) {
            Some(texture) => {
                egui::Image::new((texture, vec2(20.0, 20.0))).paint_at(ui, Rect::from_center_size(rect.center(), vec2(20.0, 20.0)));
            }
            None => {
                ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, *emoji, egui::FontId::proportional(16.0), p.text);
            }
        }
        if response.clicked() {
            action = Some(Action::React { message: m.id.clone(), key: key.to_string() });
        }
    }
    // Any other emoji, from the whole set.
    let rect = cell(QUICK_REACTIONS.len());
    let others = ui.interact(rect, ui.scope_id().with(("emoji", &m.id)), Sense::click()).on_hover_text("More reactions");
    widgets::control(ui, &others, egui::Role::Button, "More reactions");
    if others.hovered() || egui::Popup::is_id_open(ui.ctx(), emoji_id) {
        ui.painter().rect_filled(rect.shrink(1.0), CornerRadius::same(8), p.hover);
    }
    icons::paint(ui.painter(), Rect::from_center_size(rect.center(), vec2(18.0, 18.0)), Icon::Smile, p.dim);
    egui::Popup::menu(&others).id(emoji_id).close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside).show(|ui| {
        let state = egui::Id::unique(("message-emoji-query", &m.id));
        let mut picker = ui.ctx().data_mut(|d| d.get_temp::<emoji_picker::Picker>(state)).unwrap_or_default();
        let picked = emoji_picker::show(ui, pictures, &mut picker, &m.id, view.custom_emoji, view.recent_emoji);
        ui.ctx().data_mut(|d| d.insert_temp(state, picker));
        if let Some(e) = picked {
            action = Some(Action::React { message: m.id.clone(), key: e.key.to_string() });
            ui.ctx().data_mut(|d| d.remove::<emoji_picker::Picker>(state));
            ui.close();
        }
    });
    // Quote: reply with this message quoted.
    let rect = cell(QUICK_REACTIONS.len() + 1);
    let quote = ui.interact(rect, ui.scope_id().with(("quote", &m.id)), Sense::click()).on_hover_text("Reply with quote");
    widgets::control(ui, &quote, egui::Role::Button, "Reply with quote");
    if quote.hovered() {
        ui.painter().rect_filled(rect.shrink(1.0), CornerRadius::same(8), p.hover);
    }
    ui.painter().text(rect.center() + vec2(0.0, 5.0), egui::Align2::CENTER_CENTER, "\u{201C}", egui::FontId::new(26.0, ty::bold()), p.dim);
    if quote.clicked() {
        action = Some(Action::Quote(m.clone()));
    }
    // More: the rest of the message's menu.
    let rect = cell(QUICK_REACTIONS.len() + 2);
    let more = ui.interact(rect, ui.scope_id().with(("more", &m.id)), Sense::click()).on_hover_text("More actions");
    widgets::control(ui, &more, egui::Role::Button, "More actions");
    if more.hovered() || menu_open {
        ui.painter().rect_filled(rect.shrink(1.0), CornerRadius::same(8), p.hover);
    }
    for dx in [-6.0, 0.0, 6.0] {
        ui.painter().circle_filled(rect.center() + vec2(dx, 0.0), 1.8, p.dim);
    }
    egui::Popup::menu(&more).id(more_id).show(|ui| {
        ui.set_min_width(200.0);
        message_menu(ui, m, mine, thread, view, &mut action);
    });
    action
}

/// "Remind me": when to be reminded of a message, or for one already set, when it
/// is and a way to cancel it.
fn remind_menu(ui: &mut Ui, m: &Message, view: &View, action: &mut Option<Action>) {
    if m.sending {
        return;
    }
    let now = time::now_ms();
    let set = view.reminders.get(&m.id).copied();
    ui.menu_button("Remind me", |ui| {
        if let Some(at) = set {
            ui.label(RichText::new(format!("Reminder set for {}", time::ahead(at, now))).font(ty::small()).color(colors().faint));
            if ui.button("Cancel reminder").clicked() {
                *action = Some(Action::Remind(m.clone(), None));
                ui.close();
            }
            ui.separator();
        }
        let minutes = |n: i64| now + n * 60_000;
        let choices = [
            ("In 20 minutes".to_string(), minutes(20)),
            ("In 1 hour".to_string(), minutes(60)),
            ("In 3 hours".to_string(), minutes(180)),
            (format!("Tomorrow at {}", time::clock(time::tomorrow_at(now, 9))), time::tomorrow_at(now, 9)),
            (format!("Next week ({})", time::ahead(time::next_monday_at(now, 9), now)), time::next_monday_at(now, 9)),
        ];
        for (label, at) in choices {
            if ui.button(label).clicked() {
                *action = Some(Action::Remind(m.clone(), Some(at)));
                ui.close();
            }
        }
        ui.separator();
        if ui.button("Custom…").clicked() {
            *action = Some(Action::RemindAt(m.clone()));
            ui.close();
        }
    });
}

/// A message's menu, after its quick reactions: replying, copying, reading, and for
/// the user's own, editing and deleting.
fn message_menu(ui: &mut Ui, m: &Message, mine: bool, thread: bool, view: &View, action: &mut Option<Action>) {
    let p = colors();
    let conversation = view.conversation;
    if ui.button("Reply with quote").clicked() {
        *action = Some(Action::Quote(m.clone()));
        ui.close();
    }
    if thread && ui.button("Reply in thread").clicked() {
        *action = Some(Action::OpenThread(m.id.clone()));
        ui.close();
    }
    if !mine
        && let Some(chat) = view.private.get(&m.author.id)
        && chat != conversation
        && ui.button("Reply privately").clicked()
    {
        *action = Some(Action::ReplyPrivately(m.clone()));
        ui.close();
    }
    if ui.button("Forward…").clicked() {
        *action = Some(Action::Forward(m.clone()));
        ui.close();
    }
    remind_menu(ui, m, view, action);
    if let Some(pins) = view.pins {
        let pinned = pins.contains(&m.id);
        if ui.button(if pinned { "Unpin" } else { "Pin" }).clicked() {
            *action = Some(Action::Pin(m.clone(), !pinned));
            ui.close();
        }
    }
    ui.separator();
    if ui.button("Copy text").clicked() {
        ui.ctx().copy_text(text::flatten(&m.body));
        ui.close();
    }
    if ui.button("Copy link").clicked() {
        let link = format!("https://teams.microsoft.com/l/message/{}/{}", crate::teams::encode(conversation), crate::teams::encode(&m.id));
        ui.ctx().copy_text(link);
        ui.close();
    }
    if let Some(url) = m.card.as_ref().and_then(|c| c.link.clone())
        && ui.button("Open link").clicked()
    {
        ui.ctx().open_url(egui::OpenUrl::new_tab(url));
        ui.close();
    }
    if !mine && ui.button("Mark as unread from here").clicked() {
        *action = Some(Action::UnreadFrom(m.id.clone()));
        ui.close();
    }
    // Who has read it (the user's own, in a chat).
    if let Some((read, unread)) = readers(m, view) {
        ui.separator();
        let title = format!("READ BY {} OF {}", read.len(), read.len() + unread.len());
        ui.add_space(4.0);
        ui.label(RichText::new(title).font(ty::section()).color(p.faint));
        ui.add_space(2.0);
        for (names, seen) in [(&read, true), (&unread, false)] {
            for name in names {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    let (icon, color) = if seen { (Icon::Seen, p.accent) } else { (Icon::Check, p.faint) };
                    widgets::icon(ui, icon, 14.0, color);
                    ui.label(RichText::new(name).font(ty::small()).color(if seen { p.text } else { p.faint }));
                });
            }
        }
        ui.add_space(2.0);
    }
    if mine {
        ui.separator();
        if ui.button("Edit").clicked() {
            *action = Some(Action::Edit(m.clone()));
            ui.close();
        }
        if ui.button(RichText::new("Delete").color(p.danger)).clicked() {
            *action = Some(Action::Delete(m.id.clone()));
            ui.close();
        }
    }
}

/// One message as a bubble. `first` shows who and when inside it; `last` puts the
/// picture beside it and leaves a gap after. Right-click opens its menu.
#[allow(clippy::too_many_arguments)]
pub fn bubble(
    ui: &mut Ui,
    pictures: &mut Pictures,
    m: &Message,
    view: &mut View,
    first: bool,
    last: bool,
    thread: Option<&[&Message]>,
) -> Option<Action> {
    let me = view.me;
    // On its way: a little faded until Teams has it (just this one).
    let opacity = ui.opacity();
    if m.sending {
        ui.multiply_opacity(0.6);
    }
    let open = view.open == Some(m.id.as_str());
    let focused = view.focus == Some(m.id.as_str());
    let p = colors();
    let mine = !me.is_empty() && m.author.id == me;
    let avatar = metrics::AVATAR;
    let indent = if mine { 0.0 } else { avatar + 10.0 };
    let max = (ui.available_width() - indent - 40.0).clamp(160.0, metrics::BUBBLE_MAX);
    let (fill, radius) = if mine {
        (p.mine, CornerRadius { nw: 16, ne: 16, sw: 16, se: if last { 4 } else { 16 } })
    } else {
        (if open { p.selected } else { p.surface }, CornerRadius { nw: 16, ne: 16, sw: if last { 4 } else { 16 }, se: 16 })
    };
    // Only a few emoji: big, without the bubble, as Teams shows them.
    let jumbo = m.card.is_none() && m.files.is_empty() && text::only_emoji(&m.body);
    let fill = if jumbo { egui::Color32::TRANSPARENT } else { fill };
    let mut action = None;
    ui.add_space(if first { 8.0 } else { 3.0 });
    let mut clicked = None;
    let mut clicked_profile: Option<egui::Pos2> = None;
    // What goes inside the bubble: who and when (on the first), the text, a card.
    let mut content = |ui: &mut Ui| {
        ui.spacing_mut().item_spacing.y = 4.0;
        if first {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                if !mine {
                    let name = ui
                        .add(egui::Label::new(RichText::new(&m.author.name).font(ty::author()).color(p.text)).sense(Sense::click()))
                        .on_hover_cursor(egui::CursorIcon::PointingHand);
                    if name.clicked() {
                        clicked_profile = Some(name.rect.left_bottom());
                    }
                }
                let mut stamp = time::clock(m.at);
                if m.edited {
                    stamp.push_str(" · edited");
                }
                ui.label(RichText::new(stamp).font(ty::meta()).color(p.faint));
            });
        }
        widgets::set_jumbo(jumbo);
        if !m.body.is_empty()
            && let Some(click) = widgets::blocks(ui, pictures, &m.body, view.authors)
        {
            clicked = Some(click);
        }
        widgets::set_jumbo(false);
        if let Some(card) = &m.card {
            widgets::card(ui, card);
        }
        for file in &m.files {
            if widgets::file(ui, file) {
                clicked = Some(widgets::Clicked::Download(file.clone()));
            }
        }
        if let Some(at) = view.reminders.get(&m.id) {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                widgets::icon(ui, Icon::Bell, 12.0, p.accent);
                let when = format!("Reminder · {}", time::ahead(*at, time::now_ms()));
                ui.label(RichText::new(when).font(ty::meta()).color(p.accent));
            });
        }
    };
    // Measure it first (an invisible pass), so the bubble is as wide as its text.
    const PAD_X: f32 = 14.0;
    let probe_rect = Rect::from_min_size(ui.cursor().min, vec2(max - 2.0 * PAD_X, f32::INFINITY));
    let mut probe =
        ui.new_child(egui::UiBuilder::new().max_rect(probe_rect).layout(Layout::top_down(Align::Min)).sizing_pass().invisible());
    content(&mut probe);
    let width = (probe.min_rect().width() + 2.0 * PAD_X).min(max);
    let pad_y: i8 = if view.compact { 6 } else { 10 };
    let height = probe.min_rect().height() + 2.0 * f32::from(pad_y);
    // The bubble's own click area (right-click menu) goes in first, under its text:
    // links and cards inside are added after it and so take their clicks.
    let left = if mine { ui.max_rect().right() - width } else { ui.max_rect().left() + indent };
    let area = Rect::from_min_size(pos2(left, ui.cursor().top()), vec2(width, height));
    let response = ui.interact(area, ui.next_auto_id().with(("bubble", &m.id)), Sense::click());
    // From the keyboard (Tab reaches each message): read out who, when and what; R
    // replies with a quote, E edits and Delete deletes one of the user's, Shift+F10
    // opens its menu.
    let said = format!("{}, {}: {}", if mine { "You" } else { m.author.name.as_str() }, time::clock(m.at), text::flatten(&m.body));
    widgets::control(ui, &response, egui::Role::ListItem, &said);
    if response.gained_focus() {
        response.scroll_to_me(Some(Align::Center));
    }
    if response.has_focus() {
        let key = |k| ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, k));
        if key(egui::Key::R) {
            action = Some(Action::Quote(m.clone()));
        } else if mine && key(egui::Key::E) {
            action = Some(Action::Edit(m.clone()));
        } else if mine && (key(egui::Key::Delete) || key(egui::Key::Backspace)) {
            action = Some(Action::Delete(m.id.clone()));
        } else if ui.input_mut(|i| i.consume_key(egui::Modifiers::SHIFT, egui::Key::F10)) {
            // The hover bar's menu (the bar shows while it's open).
            egui::Popup::open_id(ui.ctx(), more_menu_id(view.conversation, &m.id));
        }
    }

    let layout = if mine { Layout::right_to_left(Align::Min) } else { Layout::left_to_right(Align::Min) };
    let row = ui.with_layout(layout, |ui| {
        if !mine {
            ui.add_space(indent - ui.spacing().item_spacing.x);
        }
        ui.allocate_ui_with_layout(vec2(width, 0.0), Layout::top_down(Align::Min), |ui| {
            Frame::new()
                .fill(if focused { p.selected } else { fill })
                .stroke(if focused { Stroke::new(1.5, p.accent) } else { Stroke::NONE })
                .corner_radius(radius)
                .inner_margin(Margin::symmetric(PAD_X as i8, pad_y))
                .show(ui, |ui| {
                    ui.set_width(width - 2.0 * PAD_X);
                    content(ui);
                })
                .response
        })
        .inner
    });
    let frame = row.inner;
    match clicked.take() {
        Some(widgets::Clicked::Quote(id)) => action = Some(Action::Show(id)),
        Some(widgets::Clicked::Image(url)) => {
            let (from, at, message) = (m.author.name.clone(), m.at, m.id.clone());
            action = Some(Action::View(crate::ui::workspace::Viewing { url, from, at, message }));
        }
        Some(widgets::Clicked::Download(file)) => action = Some(Action::Download(file)),
        Some(widgets::Clicked::Picture(what, url)) => action = Some(Action::Picture(what, url)),
        None => {}
    }
    if focused && !view.scrolled {
        response.scroll_to_me(Some(Align::Center));
        view.scrolled = true;
    }
    // The author's picture beside the last bubble of a run, level with its bottom.
    if !mine && last {
        let at = Rect::from_min_size(pos2(frame.rect.left() - indent, frame.rect.bottom() - avatar), vec2(avatar, avatar));
        let picture = pictures.get(&Picture::Person { id: m.author.id.clone(), name: m.author.name.clone() });
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(at));
        widgets::avatar(&mut child, &m.author.id, &m.author.name, avatar, picture);
        let r = ui
            .interact(at, ui.scope_id().with(("author-picture", &m.id, thread.is_some())), Sense::click())
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        if r.clicked() {
            clicked_profile = Some(at.right_top());
        }
    }
    if let Some(at) = clicked_profile.take() {
        action = Some(Action::Profile(m.author.id.clone(), m.author.name.clone(), at));
    }
    response.context_menu(|ui| {
        ui.set_min_width(220.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            for (key, emoji) in QUICK_REACTIONS {
                let button = match pictures.get(&Picture::Emoji(key.to_string())) {
                    Some(texture) => {
                        egui::Button::image(egui::Image::new((texture, vec2(24.0, 24.0)))).frame(false).min_size(vec2(34.0, 34.0))
                    }
                    None => egui::Button::new(RichText::new(emoji).size(18.0)).frame(false).min_size(vec2(34.0, 34.0)),
                };
                if ui.add(button).on_hover_text(key).clicked() {
                    action = Some(Action::React { message: m.id.clone(), key: key.to_string() });
                    ui.close();
                }
            }
        });
        ui.separator();
        message_menu(ui, m, mine, thread.is_some(), view, &mut action);
    });
    // Over a message: a bar on its top edge with quick reactions, quote and more.
    if let Some(a) = hover_bar(ui, pictures, m, mine, thread.is_some(), view, frame.rect) {
        action = Some(a);
    }

    // Reactions hang off the bubble's bottom edge; the thread link sits right under it.
    if !m.reactions.is_empty() {
        ui.add_space(-ui.spacing().item_spacing.y - 7.0);
        let inset = 12.0;
        if mine {
            ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
                ui.add_space(inset);
                if let Some(key) = widgets::reactions(ui, pictures, &m.reactions, true, view.names) {
                    action = Some(Action::React { message: m.id.clone(), key });
                }
            });
        } else {
            ui.horizontal(|ui| {
                ui.add_space(indent + inset - ui.spacing().item_spacing.x);
                if let Some(key) = widgets::reactions(ui, pictures, &m.reactions, false, view.names) {
                    action = Some(Action::React { message: m.id.clone(), key });
                }
            });
        }
    }
    if let Some(thread) = thread.filter(|t| !t.is_empty()) {
        ui.horizontal(|ui| {
            ui.add_space(indent - ui.spacing().item_spacing.x);
            if thread_link(ui, pictures, thread) {
                action = Some(Action::OpenThread(m.id.clone()));
            }
        });
    }
    if last {
        ui.add_space(6.0);
    }
    ui.set_opacity(opacity);
    action
}

/// Under the user's newest message in a chat: Sent, or Seen (by how many, in a group).
/// "Sending…" under a message on its way.
fn sending(ui: &mut Ui) {
    let p = colors();
    ui.add_space(-2.0);
    ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
        ui.add_space(4.0);
        ui.label(RichText::new("Sending…").font(ty::meta()).color(p.faint));
    });
}

fn seen(ui: &mut Ui, m: &Message, view: &View) {
    let p = colors();
    let Some((read, unread)) = readers(m, view) else { return };
    let (readers, total) = (read.len(), read.len() + unread.len());
    let (icon, label, color) = match (readers, total) {
        (0, _) => (Icon::Check, "Sent".to_string(), p.faint),
        (_, 1) => (Icon::Seen, "Seen".to_string(), p.accent),
        (r, t) if r == t => (Icon::Seen, "Seen by everyone".to_string(), p.accent),
        (r, t) => (Icon::Seen, format!("Seen by {r} of {t}"), p.accent),
    };
    ui.add_space(-2.0);
    let row = ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
        ui.add_space(4.0);
        ui.spacing_mut().item_spacing.x = 4.0;
        let label = ui.label(RichText::new(label).font(ty::meta()).color(color));
        let icon = widgets::icon(ui, icon, 14.0, color);
        label.rect.union(icon.rect)
    });
    // Who, on hover.
    if total > 1 {
        ui.interact(row.inner, ui.scope_id().with(("seen", &m.id)), Sense::hover()).on_hover_text(readers_text(&read, &unread));
    }
}

/// "3 replies · Last reply 12 min ago" with the repliers' pictures; true when clicked.
fn thread_link(ui: &mut Ui, pictures: &mut Pictures, thread: &[&Message]) -> bool {
    let p = colors();
    ui.add_space(4.0);
    let response = ui
        .horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            let mut seen: Vec<&str> = Vec::new();
            for m in thread {
                if seen.len() < 3 && !seen.contains(&m.author.id.as_str()) {
                    seen.push(&m.author.id);
                    let picture = pictures.get(&Picture::Person { id: m.author.id.clone(), name: m.author.name.clone() });
                    let r = widgets::avatar(ui, &m.author.id, &m.author.name, 20.0, picture);
                    ui.painter().circle_stroke(r.rect.center(), 10.5, Stroke::new(2.0, p.panel));
                    ui.add_space(-5.0);
                }
            }
            ui.add_space(13.0);
            let n = thread.len();
            let label = if n == 1 { "1 reply".to_string() } else { format!("{n} replies") };
            ui.label(RichText::new(label).font(ty::small_strong()).color(p.accent));
            ui.add_space(8.0);
            if let Some(last) = thread.last() {
                ui.label(RichText::new(format!("Last reply {}", ago(last.at))).font(ty::meta()).color(p.faint));
            }
        })
        .response
        .interact(Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    response.clicked()
}

/// "12 min ago", "3 h ago", or the day.
fn ago(at: i64) -> String {
    let now = time::now_ms();
    let minutes = (now - at) / 60_000;
    match minutes {
        ..1 => "just now".into(),
        1..60 => format!("{minutes} min ago"),
        60..1440 => format!("{} h ago", minutes / 60),
        _ => time::day(at, now),
    }
}

/// Typed text laid out with its Markdown shown: bold, italic, struck, code and quotes
/// as they'll be sent, the marks faint.
fn typed(text: &str) -> egui::text::LayoutJob {
    let p = colors();
    let looks = crate::model::markdown::looks(text);
    let mut job = egui::text::LayoutJob::default();
    let mut start = 0;
    while start < text.len() {
        let look = looks[start];
        let mut end = start + 1;
        while end < text.len() && (looks[end] == look || !text.is_char_boundary(end)) {
            end += 1;
        }
        let font = if look.code {
            ty::code()
        } else if look.bold {
            ty::body_strong()
        } else {
            ty::body()
        };
        let color = if look.mark {
            p.faint
        } else if look.quote {
            p.dim
        } else {
            p.text
        };
        let mut format = egui::TextFormat::simple(font, color);
        format.italics = look.italic || look.quote;
        if look.strike {
            format.strikethrough = Stroke::new(1.0, color);
        }
        if look.code && !look.mark {
            format.background = p.code;
        }
        job.append(&text[start..end], 0.0, format);
        start = end;
    }
    job
}

/// The composer: the text, a few tools and the send button in one rounded box, with
/// a "replying to" or "editing" line above when there's one. Enter sends, Shift+Enter
/// breaks the line, ↑ in an empty box edits the last message, Esc cancels, `@` offers
/// people to mention. `reply` is the thread's composer.
/// How far past its glyph an emoji's picture may reach, in the composer.
const EMOJI_SPILL: f32 = 6.0;

/// Emoji in what's typed, drawn as Teams' pictures over their plain glyphs (a text
/// box can't draw colour fonts). One whose picture isn't in yet keeps its glyph.
fn emoji_over_text(ui: &Ui, pictures: &mut Pictures, output: &egui::text_edit::TextEditOutput, behind: egui::Color32) {
    let galley = &output.galley;
    // The pictures are a little wider than the glyphs they cover: one at the end of a
    // line isn't cut off (the text wraps short of the edge to leave them the room).
    let mut painter = ui.painter().clone();
    painter.set_clip_rect(output.text_clip_rect.expand2(vec2(EMOJI_SPILL, 0.0)));
    // By the rows as laid out: a cursor at a wrap is at the end of the row before,
    // and an emoji that starts a row got its picture there.
    // An emoji reaches to the next character on its row (over a variation selector
    // after it, say), or keeps its own width at the row's end.
    let glyphs = galley.rows.iter().flat_map(|row| {
        // What only modifies an emoji (a variation selector, say) is laid out as a
        // glyph of no width carrying the emoji's own character: not one more emoji.
        row.glyphs.iter().enumerate().filter(|(_, g)| g.advance_width > 0.0).map(move |(i, g)| {
            let next = row.glyphs[i + 1..].iter().find(|n| n.advance_width > 0.0).map(|n| n.pos.x);
            (g, next, row.pos)
        })
    });
    for (g, next, row) in glyphs {
        let Some(key) = crate::model::emoji::key_of(g.chr) else { continue };
        let mut glyph = g.logical_rect();
        glyph.max.x = next.unwrap_or(glyph.max.x).max(glyph.max.x);
        let glyph = glyph.translate(row.to_vec2() + output.galley_pos.to_vec2());
        let Some(texture) = pictures.get(&Picture::Emoji(key.to_string())) else { continue };
        painter.rect_filled(glyph, CornerRadius::ZERO, behind);
        let side = glyph.height().min(glyph.width() + 4.0) * 0.95;
        let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
        painter.image(texture, Rect::from_center_size(glyph.center(), vec2(side, side)), uv, egui::Color32::WHITE);
    }
}

/// When the draft ends with an emoticon and a space or new line, the emoticon becomes
/// its emoji (not in `code`); whether it did.
fn emoticon_typed(draft: &mut String) -> bool {
    let Some(end) = draft.chars().last().filter(|c| *c == ' ' || *c == '\n') else { return false };
    let body = &draft[..draft.len() - end.len_utf8()];
    let start = body.rfind([' ', '\n']).map_or(0, |i| i + 1);
    let Some(ch) = crate::model::emoji::emoticon(&body[start..]) else { return false };
    if body[..start].matches('`').count() % 2 == 1 {
        return false;
    }
    draft.replace_range(start..body.len(), ch);
    true
}

/// A file's size, as people read it.
fn size_text(bytes: usize) -> String {
    match bytes {
        0..1_000 => format!("{bytes} B"),
        1_000..1_000_000 => format!("{:.0} KB", bytes as f64 / 1e3),
        _ => format!("{:.1} MB", bytes as f64 / 1e6),
    }
}

/// What's pasted into the composer: text keeps the links it had (from the clipboard's
/// HTML), and a picture (a screenshot, say) is attached.
fn paste(ui: &mut Ui, ws: &mut Workspace, reply: bool) {
    let mut pictures = Vec::new();
    ui.input_mut(|i| {
        i.events.retain_mut(|event| match event {
            egui::Event::Paste(text) => {
                if let Some(html) = arboard::Clipboard::new().ok().and_then(|mut c| c.get().html().ok()) {
                    *text = markdown::with_pasted_links(text, &html);
                }
                true
            }
            egui::Event::PasteImage(image) => {
                pictures.push(image.clone());
                false
            }
            _ => true,
        })
    });
    for image in pictures {
        match encode_png(&image) {
            Some(bytes) => ws.attach(reply, "Pasted picture.png", bytes),
            None => ws.error = Some("Couldn't paste the picture".into()),
        }
    }
}

fn encode_png(image: &egui::ColorImage) -> Option<Vec<u8>> {
    let mut bytes = Vec::new();
    let mut encoder = png::Encoder::new(&mut bytes, image.size[0] as u32, image.size[1] as u32);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let rgba: Vec<u8> = image.pixels.iter().flat_map(|c| c.to_srgba_unmultiplied()).collect();
    encoder.write_header().ok()?.write_image_data(&rgba).ok()?;
    Some(bytes)
}

pub fn composer(ui: &mut Ui, ws: &mut Workspace, rect: Rect, hint: &str, reply: bool) {
    let p = colors();
    let mut rect = rect;
    // The line above: what's quoted, or that a message is being edited.
    let quoted = ws.quoting.as_ref().filter(|(r, _)| *r == reply).map(|(_, m)| m.clone());
    let editing = ws.editing.as_ref().is_some_and(|(r, _)| *r == reply);
    if quoted.is_some() || editing {
        let line = Rect::from_min_max(
            pos2(rect.left() + metrics::PAGE_PAD, rect.top() + 6.0),
            pos2(rect.right() - metrics::PAGE_PAD, rect.top() + BANNER),
        );
        ui.painter().rect_filled(line, CornerRadius::same(12), p.accent_fill.gamma_multiply(0.13));
        let bar = Rect::from_min_size(line.min, vec2(3.0, line.height()));
        ui.painter().rect_filled(bar, CornerRadius { nw: 12, sw: 12, ne: 0, se: 0 }, p.accent);
        let mut b =
            ui.new_child(egui::UiBuilder::new().max_rect(line.shrink2(vec2(14.0, 0.0))).layout(Layout::left_to_right(Align::Center)));
        let mut job = egui::text::LayoutJob::default();
        match &quoted {
            Some(m) => {
                job.append("Replying to ", 0.0, egui::TextFormat::simple(ty::small(), p.dim));
                job.append(&m.author.name, 0.0, egui::TextFormat::simple(ty::small_strong(), p.accent));
                job.append(&format!("  {}", text::flatten(&m.body)), 0.0, egui::TextFormat::simple(ty::small(), p.faint));
            }
            None => {
                job.append("Editing your message", 0.0, egui::TextFormat::simple(ty::small_strong(), p.accent));
                job.append("  Esc to cancel", 0.0, egui::TextFormat::simple(ty::small(), p.faint));
            }
        }
        b.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if widgets::icon_button(ui, Icon::Close, "Cancel (Esc)").clicked() {
                ws.cancel_compose(reply);
            }
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                ui.add(egui::Label::new(job).truncate().selectable(false));
            });
        });
        rect.min.y += BANNER;
    }

    // Pictures waiting to go, as chips with their name, size and ×.
    if ws.attachments.iter().any(|(r, _)| *r == reply) {
        let line = Rect::from_min_max(
            pos2(rect.left() + metrics::PAGE_PAD, rect.top() + 6.0),
            pos2(rect.right() - metrics::PAGE_PAD, rect.top() + CHIPS),
        );
        // Each as a card like a file in a message: its kind's tile, name and size, ×.
        let mut row = ui.new_child(egui::UiBuilder::new().max_rect(line).layout(Layout::left_to_right(Align::Min)));
        row.spacing_mut().item_spacing.x = 8.0;
        let mut remove = None;
        for (i, (r, a)) in ws.attachments.iter().enumerate() {
            if *r != reply {
                continue;
            }
            Frame::new()
                .fill(p.surface)
                .corner_radius(CornerRadius::same(12))
                .inner_margin(Margin { left: 8, right: 6, top: 8, bottom: 8 })
                .show(&mut row, |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 10.0;
                        let (icon, about) = match a.picture {
                            Some((_, (w, h))) => (Icon::Image, format!("{w}×{h}")),
                            None => (Icon::File, size_text(a.bytes.len())),
                        };
                        let (tile, _) = ui.allocate_exact_size(vec2(30.0, 30.0), Sense::hover());
                        ui.painter().rect_filled(tile, CornerRadius::same(8), p.selected);
                        icons::paint(ui.painter(), Rect::from_center_size(tile.center(), vec2(16.0, 16.0)), icon, p.accent);
                        ui.vertical(|ui| {
                            ui.set_max_width(CHIP_NAME);
                            ui.spacing_mut().item_spacing.y = 1.0;
                            ui.add(
                                egui::Label::new(RichText::new(&a.name).font(ty::small_strong()).color(p.text))
                                    .truncate()
                                    .selectable(false),
                            );
                            ui.add(egui::Label::new(RichText::new(about).font(ty::meta()).color(p.faint)).selectable(false));
                        });
                        if widgets::icon_button(ui, Icon::Close, "Remove").clicked() {
                            remove = Some(i);
                        }
                    });
                });
        }
        if let Some(i) = remove {
            ws.attachments.remove(i);
        }
        rect.min.y += CHIPS;
    }

    let inner = Rect::from_min_max(
        pos2(rect.left() + metrics::PAGE_PAD, rect.bottom() - BELOW - box_height(ws, reply)),
        pos2(rect.right() - metrics::PAGE_PAD, rect.bottom() - BELOW),
    );
    ui.painter().rect_filled(inner, CornerRadius::same(16), p.surface);
    let sending = ws.sending();
    // The send button and the tools sit at the bottom of the box as it grows.
    let send_rect = Rect::from_min_size(pos2(inner.right() - 8.0 - 40.0, inner.bottom() - 8.0 - 40.0), vec2(40.0, 40.0));
    let tools_w = 3.0 * 32.0;
    // The text, centred while it's one line, then filling the box less its padding.
    let text_h = ws.composer_text[usize::from(reply)];
    let text_top = (inner.center().y - text_h / 2.0).max(inner.top() + TEXT_PAD);
    // Clear of the tools by more than an emoji's picture spills past its glyph.
    let text_rect =
        Rect::from_min_max(pos2(inner.left() + 16.0, text_top), pos2(send_rect.left() - tools_w - 18.0, inner.bottom() - TEXT_PAD));

    // Keys the box shouldn't see: ↑ to edit, Esc to cancel, Tab/Enter to pick a person.
    let id = composer_id(reply);
    let focused = ui.memory(|m| m.has_focus(id));
    let typed_to = cursor_at(ui, id, ws.draft(reply));
    let people = mention_matches(ws, reply, typed_to);
    let emoji_found = emoji_matches(ws, reply, typed_to);
    let mut pick = None;
    let mut pick_emoji = None;
    if focused {
        let empty = ws.draft(reply).trim().is_empty();
        if empty
            && !people.as_ref().is_some_and(|p| !p.is_empty())
            && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowUp))
        {
            ws.edit_last(reply);
        }
        if ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
            ws.cancel_compose(reply);
        }
        paste(ui, ws, reply);
        // A list of people or emoji is up: ↑ ↓ go through it, Tab or Enter picks.
        let shown = people.as_ref().map_or(0, Vec::len).max(emoji_found.as_ref().map_or(0, Vec::len));
        if shown > 0 {
            let (up, down, take) = ui.input_mut(|i| {
                (
                    i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowUp),
                    i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowDown),
                    i.consume_key(egui::Modifiers::NONE, egui::Key::Tab) || i.consume_key(egui::Modifiers::NONE, egui::Key::Enter),
                )
            });
            if down {
                ws.suggestion = (ws.suggestion + 1) % shown;
            }
            if up {
                ws.suggestion = (ws.suggestion + shown - 1) % shown;
            }
            ws.suggestion = ws.suggestion.min(shown - 1);
            if take {
                pick = people.as_ref().and_then(|p| p.get(ws.suggestion)).cloned();
                pick_emoji = emoji_found.as_ref().and_then(|e| e.get(ws.suggestion)).cloned();
            }
        } else {
            ws.suggestion = 0;
        }
    }

    let mut t = ui.new_child(egui::UiBuilder::new().max_rect(text_rect).layout(Layout::top_down(Align::Min)));
    // The Markdown shows as it will be sent while it's typed.
    let mut layouter = |ui: &Ui, text: &dyn egui::TextBuffer, wrap: f32| {
        let mut job = typed(text.as_str());
        job.wrap.max_width = wrap - EMOJI_SPILL;
        ui.fonts_mut(|f| f.layout_job(job))
    };
    let enter_sends = ws.options.enter_sends;
    let edit = egui::TextEdit::multiline(ws.draft_mut(reply))
        .id(id)
        .hint_text(RichText::new(hint).color(p.faint))
        .font(ty::body())
        .frame(Frame::NONE)
        .margin(Margin::ZERO)
        .desired_rows(1)
        .desired_width(f32::INFINITY)
        // The other Enter breaks the line: Shift+Enter when Enter sends, Enter itself when ⌘Enter does.
        .return_key(Some(egui::KeyboardShortcut::new(
            if enter_sends { egui::Modifiers::SHIFT } else { egui::Modifiers::NONE },
            egui::Key::Enter,
        )))
        .layouter(&mut layouter);
    // Taller than the box can grow: it scrolls, keeping the end (where one types) in view.
    // Its bar shows only then (not for the frame a new line takes to grow the box).
    let tallest = BOX_HIGH - 2.0 * TEXT_PAD;
    let bar = if text_h >= tallest {
        egui::scroll_area::ScrollBarVisibility::VisibleWhenNeeded
    } else {
        egui::scroll_area::ScrollBarVisibility::AlwaysHidden
    };
    // No fade at its edges: it darkened the line being typed for the frame a new line
    // takes to grow the box.
    t.spacing_mut().scroll.fade.strength = 0.0;
    let output = egui::ScrollArea::vertical()
        .id_salt(("composer-scroll", reply))
        .scroll_bar_visibility(bar)
        .max_height(tallest)
        .stick_to_bottom(true)
        .show(&mut t, |ui| edit.show(ui))
        .inner;
    emoji_over_text(&t, &mut ws.pictures, &output, p.surface);
    let response = output.response.response;
    if response.changed() {
        // An emoticon just finished (a space or a new line after it) turns into its emoji.
        if ws.options.emoticons && emoticon_typed(ws.draft_mut(reply)) {
            set_cursor_to_end(ui, id, ws.draft(reply));
        }
        // What's typed changed: the suggestions start over at the first.
        ws.suggestion = 0;
        if !reply {
            ws.typed();
        }
    }
    // The lists follow what was just typed, not what was there before the key: else
    // they'd show only on the next frame, which nothing asks for until the next event.
    let (people, emoji_found) = if response.changed() {
        ui.ctx().request_repaint();
        let typed_to = cursor_at(ui, id, ws.draft(reply));
        (mention_matches(ws, reply, typed_to), emoji_matches(ws, reply, typed_to))
    } else {
        (people, emoji_found)
    };
    let text_height = response.rect.height().round();
    if text_height != ws.composer_text[usize::from(reply)] {
        ws.composer_text[usize::from(reply)] = text_height;
        ui.ctx().request_discard("the composer changed height");
    }
    // The box stays ready to type into: it takes the keys whenever nothing else has them.
    if !reply && ws.find.is_none() && ws.switcher.is_none() && ui.memory(|m| m.focused().is_none()) {
        response.request_focus();
    }
    let enter = response.has_focus()
        && t.input(|i| {
            i.key_pressed(egui::Key::Enter) && if enter_sends { !i.modifiers.shift } else { i.modifiers.command && !i.modifiers.shift }
        });
    let has_text = !ws.draft(reply).trim().is_empty() || ws.attachments.iter().any(|(r, _)| *r == reply);

    // People to mention, above the box, while an @word is being typed.
    if let Some(people) = people.filter(|p| !p.is_empty())
        && response.has_focus()
    {
        let row_h = 34.0;
        let h = row_h * people.len() as f32 + 12.0;
        let popup = Rect::from_min_size(pos2(inner.left(), inner.top() - h - 6.0), vec2(280.0, h));
        egui::Area::new(egui::Id::unique(if reply { "mentions-reply" } else { "mentions" }))
            .order(egui::Order::Foreground)
            .fixed_pos(popup.min)
            .show(ui.ctx(), |ui| {
                Frame::new()
                    .fill(p.panel)
                    .stroke(Stroke::new(1.0, p.line))
                    .corner_radius(CornerRadius::same(12))
                    .inner_margin(Margin::same(6))
                    .show(ui, |ui| {
                        ui.set_width(popup.width() - 12.0);
                        ui.spacing_mut().item_spacing.y = 0.0;
                        for (i, person) in people.iter().enumerate() {
                            let (r, click) = ui.allocate_exact_size(vec2(ui.available_width(), row_h), Sense::click());
                            if i == ws.suggestion || click.hovered() {
                                ui.painter().rect_filled(r, CornerRadius::same(8), p.hover);
                            }
                            let picture =
                                ws.pictures.get(&crate::model::Picture::Person { id: person.id.clone(), name: person.name.clone() });
                            let mut c = ui.new_child(
                                egui::UiBuilder::new().max_rect(r.shrink2(vec2(8.0, 0.0))).layout(Layout::left_to_right(Align::Center)),
                            );
                            widgets::avatar(&mut c, &person.id, &person.name, 24.0, picture);
                            c.add_space(4.0);
                            c.label(RichText::new(&person.name).font(ty::small_strong()).color(p.text));
                            if click.clicked() {
                                pick = Some(person.clone());
                            }
                        }
                    });
            });
    }
    // Why emoji suggestions show or don't, logged when that changes (counts and flags only).
    {
        thread_local! {
            static SUGGESTING: std::cell::Cell<(usize, bool, bool)> = const { std::cell::Cell::new((0, false, false)) };
        }
        let now = (emoji_found.as_ref().map_or(0, Vec::len), response.has_focus(), ui.input(|i| i.viewport().focused.unwrap_or(true)));
        if now.0 > 0 && SUGGESTING.with(|s| s.replace(now)) != now {
            log_debug!("emoji suggestions: {} found, composer focused={}, window focused={}", now.0, now.1, now.2);
        } else if now.0 == 0 {
            SUGGESTING.with(|s| s.set(now));
        }
    }
    // Emoji to put in, above the box, while a :name is being typed.
    if let Some(found) = emoji_found.filter(|e| !e.is_empty())
        && response.has_focus()
    {
        let row_h = 34.0;
        let h = row_h * found.len() as f32 + 12.0;
        let popup = Rect::from_min_size(pos2(inner.left(), inner.top() - h - 6.0), vec2(280.0, h));
        egui::Area::new(egui::Id::unique(if reply { "emoji-reply" } else { "emoji" }))
            .order(egui::Order::Foreground)
            .fixed_pos(popup.min)
            .show(ui.ctx(), |ui| {
                Frame::new()
                    .fill(p.panel)
                    .stroke(Stroke::new(1.0, p.line))
                    .corner_radius(CornerRadius::same(12))
                    .inner_margin(Margin::same(6))
                    .show(ui, |ui| {
                        ui.set_width(popup.width() - 12.0);
                        ui.spacing_mut().item_spacing.y = 0.0;
                        for (i, e) in found.iter().enumerate() {
                            let (r, click) = ui.allocate_exact_size(vec2(ui.available_width(), row_h), Sense::click());
                            if i == ws.suggestion || click.hovered() {
                                ui.painter().rect_filled(r, CornerRadius::same(8), p.hover);
                            }
                            let face = Rect::from_center_size(pos2(r.left() + 20.0, r.center().y), vec2(22.0, 22.0));
                            match ws.pictures.get(&Picture::Emoji(e.key.clone())) {
                                Some(texture) => egui::Image::new((texture, face.size())).paint_at(ui, face),
                                None => {
                                    let shown = e.ch.unwrap_or("·");
                                    ui.painter().text(
                                        face.center(),
                                        egui::Align2::CENTER_CENTER,
                                        shown,
                                        egui::FontId::proportional(18.0),
                                        p.text,
                                    );
                                }
                            }
                            let name = egui::pos2(face.right() + 10.0, r.center().y);
                            ui.painter().text(name, egui::Align2::LEFT_CENTER, &e.label, ty::small_strong(), p.text);
                            if click.clicked() {
                                pick_emoji = Some(e.clone());
                            }
                        }
                    });
            });
    }
    let picked = pick.is_some() || pick_emoji.is_some();
    if let Some(e) = pick_emoji {
        ws.used_emoji(&e.key);
        let to = cursor_at(ui, id, ws.draft(reply));
        let after = put_in(ws.draft_mut(reply), to, ':', &e.text);
        set_cursor(ui, id, after);
        response.request_focus();
    }
    if let Some(person) = pick {
        let to = cursor_at(ui, id, ws.draft(reply));
        let after = put_in(ws.draft_mut(reply), to, '@', &format!("@{}", person.name));
        set_cursor(ui, id, after);
        response.request_focus();
    }

    let tools =
        Rect::from_min_max(pos2(send_rect.left() - tools_w - 6.0, send_rect.top()), pos2(send_rect.left() - 6.0, send_rect.bottom()));
    let mut row = ui.new_child(egui::UiBuilder::new().max_rect(tools).layout(Layout::left_to_right(Align::Center)));
    row.spacing_mut().item_spacing.x = 2.0;
    if widgets::icon_button(&mut row, Icon::Clip, "Attach files (or drop them on the window)").clicked()
        && let Some(files) = rfd::FileDialog::new().set_title("Attach files").pick_files()
    {
        for file in files {
            let name = file.file_name().map_or_else(|| "file".into(), |n| n.to_string_lossy().into_owned());
            match std::fs::read(&file) {
                Ok(bytes) => ws.attach(reply, &name, bytes),
                Err(e) => ws.error = Some(format!("{name}: {e}")),
            }
        }
        response.request_focus();
    }
    let smile = widgets::icon_button(&mut row, Icon::Smile, "Emoji");
    let mut emoji = None;
    let mut picker =
        egui::Popup::menu(&smile).align(egui::RectAlign::TOP_END).gap(10.0).close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside);
    // DRIFT_DEMO_EMOJI: the picker open. (Only then: setting it replaces the click that opens it.)
    if std::env::var_os("DRIFT_DEMO_EMOJI").is_some() && !reply {
        picker = picker.open_memory(egui::SetOpenCommand::Bool(true));
    }
    picker.show(|ui| {
        let recent = ws.recent_emoji.clone().unwrap_or_default();
        let salt = if reply { "reply" } else { "composer" };
        if let Some(e) = emoji_picker::show(ui, &mut ws.pictures, &mut ws.emoji_picker, salt, &ws.custom_emoji, &recent) {
            emoji = Some(e);
            ws.emoji_picker.query.clear();
            ui.close();
        }
    });
    if let Some(picked) = emoji {
        ws.used_emoji(&picked.key);
        // An organisation's emoji goes as :name:, with room around it.
        let draft = ws.draft_mut(reply);
        if picked.text.starts_with(':') && !draft.is_empty() && !draft.ends_with(' ') {
            draft.push(' ');
        }
        draft.push_str(&picked.text);
        set_cursor_to_end(ui, id, ws.draft(reply));
        response.request_focus();
    }
    if widgets::icon_button(&mut row, Icon::At, "Mention someone").clicked() {
        let draft = ws.draft_mut(reply);
        if !draft.is_empty() && !draft.ends_with(' ') {
            draft.push(' ');
        }
        draft.push('@');
        set_cursor_to_end(ui, id, ws.draft(reply));
        response.request_focus();
    }
    // Under the box: who's typing (in the conversation, not its thread), else the Markdown it takes.
    let below = pos2(inner.left() + 16.0, inner.bottom() + BELOW / 2.0 + 1.0);
    if let Some(typing) = (!reply).then(|| ws.typing(ui.ctx())).flatten() {
        ui.painter().text(below, egui::Align2::LEFT_CENTER, typing, ty::meta(), p.dim);
    } else if ws.options.markdown_hints && (response.has_focus() || has_text) {
        let tip = "**bold**  *italic*  ~~strike~~  `code`  > quote  - list";
        ui.painter().text(below, egui::Align2::LEFT_CENTER, tip, ty::meta(), p.faint);
    }
    let click = ui.interact(send_rect, ui.scope_id().with(("send", reply)), Sense::click());
    widgets::control(ui, &click, egui::Role::Button, if editing { "Save the edit" } else { "Send" });
    let fill = if has_text && !sending { p.accent_fill } else { p.border };
    ui.painter().rect_filled(send_rect, CornerRadius::same(12), fill);
    let icon = if editing { Icon::Check } else { Icon::Send };
    icons::paint(ui.painter(), Rect::from_center_size(send_rect.center(), vec2(17.0, 17.0)), icon, p.on_accent);
    if (click.clicked() || (enter && !picked)) && has_text && !sending {
        ws.send(ui.ctx(), reply);
        response.request_focus();
    }
}

/// The people whose names start like the `@word` at the end of the draft; None
/// when the draft doesn't end in one.
fn mention_matches(ws: &Workspace, reply: bool, to: usize) -> Option<Vec<crate::model::markdown::Mention>> {
    let draft = typed_before(ws.draft(reply), to);
    let at = draft.rfind('@')?;
    if draft[..at].chars().last().is_some_and(|c| !c.is_whitespace()) {
        return None;
    }
    let typed = &draft[at + 1..];
    if typed.contains('\n') || typed.chars().count() > 30 || typed.contains("  ") {
        return None;
    }
    let typed = typed.to_lowercase();
    let people: Vec<_> = ws
        .people()
        .into_iter()
        .filter(|p| p.name.to_lowercase().starts_with(&typed) || p.name.to_lowercase().split_whitespace().any(|w| w.starts_with(&typed)))
        .take(6)
        .collect();
    Some(people)
}

/// An emoji offered while `:name` is typed: its key, the text it puts in (the
/// character, or `:name:` of the organisation's own), and how it's listed.
#[derive(Clone)]
struct Suggestion {
    key: String,
    text: String,
    label: String,
    ch: Option<&'static str>,
}

/// Emoji for the `:word` at the end of the draft (two letters at least, after a
/// space or at the start, so times like 10:30 aren't taken for one).
fn emoji_matches(ws: &Workspace, reply: bool, to: usize) -> Option<Vec<Suggestion>> {
    let draft = typed_before(ws.draft(reply), to);
    let at = draft.rfind(':')?;
    if draft[..at].chars().last().is_some_and(|c| !c.is_whitespace()) {
        return None;
    }
    let typed = &draft[at + 1..];
    let length = typed.chars().count();
    if !(2..=30).contains(&length) || !typed.chars().all(|c| c.is_alphanumeric() || matches!(c, '_' | '-' | '+')) {
        return None;
    }
    let typed = typed.to_lowercase();
    // The organisation's first: they're what can't be typed any other way.
    let mut found: Vec<Suggestion> = ws
        .custom_emoji
        .iter()
        .filter(|e| e.name.to_lowercase().contains(&typed) || e.keywords.iter().any(|k| k.starts_with(&typed)))
        .map(|e| Suggestion { key: e.key.clone(), text: format!(":{}:", e.name), label: format!(":{}:", e.name), ch: None })
        .collect();
    found.extend(crate::model::emoji::search(&typed).into_iter().map(|e| Suggestion {
        key: e.key.to_string(),
        text: e.ch.to_string(),
        label: e.name.to_string(),
        ch: Some(e.ch),
    }));
    found.truncate(6);
    Some(found)
}

/// Swap the `@word` at the end of the draft for `@Full Name `.
/// The draft up to the cursor (a byte offset), where a `@name` or `:name` being
/// typed ends.
fn typed_before(draft: &str, to: usize) -> &str {
    draft.get(..to).unwrap_or(draft)
}

/// Where the cursor is in the composer: a byte offset into `text` (its end when
/// it isn't known).
fn cursor_at(ui: &Ui, id: egui::Id, text: &str) -> usize {
    let chars = egui::TextEdit::load_state(ui.ctx(), id).and_then(|s| s.cursor.char_range()).map(|r| r.primary.index);
    chars.map_or(text.len(), |n| text.char_indices().nth(n.into()).map_or(text.len(), |(at, _)| at))
}

/// Swap the `@word` or `:word` typed just before `to` (a byte offset) for `with`
/// and a space (none before a space or punctuation already there), leaving what
/// follows as it is; the cursor goes after it, and a space there (in characters).
fn put_in(draft: &mut String, to: usize, starts: char, with: &str) -> usize {
    let to = if draft.is_char_boundary(to) { to.min(draft.len()) } else { draft.len() };
    let from = draft[..to].rfind(starts).unwrap_or(to);
    let rest = draft[to..].to_string();
    let next = rest.chars().next();
    let space = if next.is_some_and(|c| c.is_whitespace() || c.is_ascii_punctuation()) { "" } else { " " };
    draft.truncate(from);
    draft.push_str(with);
    draft.push_str(space);
    let after = draft.chars().count() + usize::from(next.is_some_and(char::is_whitespace));
    draft.push_str(&rest);
    after
}

fn set_cursor(ui: &Ui, id: egui::Id, chars: usize) {
    if let Some(mut state) = egui::TextEdit::load_state(ui.ctx(), id) {
        state.cursor.set_char_range(Some(egui::text::CCursorRange::one(egui::text::CCursor::new(chars))));
        state.store(ui.ctx(), id);
    }
}

fn set_cursor_to_end(ui: &Ui, id: egui::Id, text: &str) {
    if let Some(mut state) = egui::TextEdit::load_state(ui.ctx(), id) {
        let end = egui::text::CCursor::new(text.chars().count());
        state.cursor.set_char_range(Some(egui::text::CCursorRange::one(end)));
        state.store(ui.ctx(), id);
    }
}

#[cfg(test)]
mod tests {
    use super::{emoticon_typed, put_in};

    #[test]
    fn suggestions_go_in_where_they_were_typed() {
        // In the middle: what follows stays (punctuation right after).
        let mut draft = "thanks @Mar: please check".to_string();
        let to = "thanks @Mar".len();
        let after = put_in(&mut draft, to, '@', "@Mario Bošnjak");
        assert_eq!(draft, "thanks @Mario Bošnjak: please check");
        assert_eq!(after, "thanks @Mario Bošnjak".chars().count());
        let mut draft = "ask @ma about it".to_string();
        let to = "ask @ma".len();
        put_in(&mut draft, to, '@', "@Mario Bošnjak");
        assert_eq!(draft, "ask @Mario Bošnjak about it");
        // Followed by a space already: none added, the cursor past it.
        let mut draft = "hi @bo and more".to_string();
        let after = put_in(&mut draft, "hi @bo".len(), '@', "@Boris Bezenšek");
        assert_eq!(draft, "hi @Boris Bezenšek and more");
        assert_eq!(after, "hi @Boris Bezenšek ".chars().count());
        // At the end, as before.
        let mut draft = "nice :thu".to_string();
        let to = draft.len();
        put_in(&mut draft, to, ':', "👍");
        assert_eq!(draft, "nice 👍 ");
    }

    #[test]
    fn emoticons_turn_into_emoji_as_typed() {
        let mut draft = "nice :) ".to_string();
        assert!(emoticon_typed(&mut draft));
        assert_eq!(draft, "nice 🙂 ");
        let mut code = "`x :) ".to_string();
        assert!(!emoticon_typed(&mut code));
        let mut half = "nice :)".to_string();
        assert!(!emoticon_typed(&mut half));
    }
}
