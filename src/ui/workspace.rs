//! The signed-in state: the tab picked, what the list shows, the open
//! conversation and thread, and keeping them fresh.

use super::load::Load;
use super::pictures::Pictures;
use super::widgets::PictureAction;
use crate::backend::{Backend, Error, Push};
use crate::model::markdown::{self, Mention};
use crate::model::{
    Availability, Conversation, ConversationId, Directory, Follow, Kind, Meeting, Message, Person, Picture, Presence, Preview, ReadTarget,
    SearchHit, Status, text,
};
use eframe::egui;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender};
use std::time::{Duration, Instant};

/// How often the sidebar is fetched again.
const DIRECTORY_EVERY: Duration = Duration::from_secs(10);
/// How often the sidebar and the open conversation are fetched again while the
/// service pushes changes (in case a push goes missing).
const PUSHED_EVERY: Duration = Duration::from_secs(60);
/// How often the open conversation is fetched again.
const MESSAGES_EVERY: Duration = Duration::from_secs(20);
/// How often the open conversation is fetched again while drift is in front.
const MESSAGES_FRONT_EVERY: Duration = Duration::from_secs(5);
/// How many of a conversation's newest messages are shown at first, and how many
/// more each "Show earlier" adds.
pub const NEWEST: usize = 40;
/// How often the open conversation's pinned messages are fetched again.
const PINNED_EVERY: Duration = Duration::from_secs(60);
/// How often the calendar is fetched again.
const CALENDAR_EVERY: Duration = Duration::from_secs(5 * 60);
/// How often the user's status is fetched again (it changes in other clients too).
const STATUS_EVERY: Duration = Duration::from_secs(60);
/// How often the presence of the people in one-to-one chats is fetched again.
const PRESENCE_EVERY: Duration = Duration::from_secs(60);
/// How often drift tells the presence service the user is (or isn't) at the computer.
const ACTIVITY_EVERY: Duration = Duration::from_secs(120);
/// Idle this long (s), the user shows as away.
const IDLE_AFTER: f64 = 5.0 * 60.0;
/// Searching messages starts once typing has paused this long.
const SEARCH_PAUSE: Duration = Duration::from_millis(500);

pub struct Workspace {
    pub backend: Arc<dyn Backend>,
    pub section: Section,
    pub chip: Chip,
    /// The calendar from yesterday to two weeks on; None until loaded.
    pub meetings: Option<Vec<Meeting>>,
    /// Meetings already reminded of (by id).
    reminded: HashSet<String>,
    meetings_load: Load<Vec<Meeting>, Error>,
    meetings_at: Option<Instant>,
    /// When the workspace opened, and when everything the start-up screen waits for
    /// was in (it fades out from then).
    pub started: Instant,
    pub ready_at: Option<Instant>,
    /// How the people in one-to-one chats show, by id.
    pub presence: HashMap<String, Presence>,
    presence_load: Load<Vec<(String, Presence)>, Error>,
    presence_at: Option<Instant>,
    /// The user's status (None until it's in).
    pub status: Option<Status>,
    status_load: Load<Status, Error>,
    /// The organisation's own emoji, once in (asked for once, after the list).
    pub custom_emoji: Vec<crate::model::CustomEmoji>,
    custom_emoji_load: Option<Load<Vec<crate::model::CustomEmoji>, Error>>,
    status_at: Option<Instant>,
    /// Setting the user's status, while it's under way.
    status_set: Load<(), Error>,
    /// Telling the presence service whether the user is active: the last report,
    /// what it said, and the report under way.
    reported_at: Option<Instant>,
    active: bool,
    activity_report: Load<(), Error>,
    /// Activity's items (mentions, replies, reactions) from all its feeds, newest last;
    /// None until loaded. Also each feed's newest item, including hidden posts.
    pub activity: Option<Vec<ActivityItem>>,
    activity_newest: HashMap<String, ReadTarget>,
    activity_load: Load<Vec<(String, Vec<Message>)>, Error>,
    activity_at: Option<Instant>,
    /// The post whose thread is open beside the conversation.
    pub thread: Option<String>,
    /// A message to show and mark (opened from Activity), until it has been scrolled to.
    pub focus: Option<String>,
    pub focus_scrolled: bool,
    /// The open conversation had unread messages: the last one read before (by id),
    /// for the "New messages" line, and whether the list has been scrolled to it.
    pub new_after: Option<i64>,
    pub new_scrolled: bool,
    /// Whether `new_after` has been taken from the list (it may come after the open).
    new_checked: bool,
    /// The reply being typed in the open thread.
    pub reply_draft: String,
    /// A message quoted in the reply being written (true: in the thread's composer).
    pub quoting: Option<(bool, Message)>,
    /// One of the user's messages being edited (true: in the thread's composer).
    pub editing: Option<(bool, String)>,
    /// What was in the composer before an edit took it, back when the edit ends.
    before_edit: Option<(bool, String)>,
    /// Pictures to send with the next message (true: in the thread's composer).
    pub attachments: Vec<(bool, Attachment)>,
    pub me: String,
    /// The signed-in user's id (for their picture).
    pub me_id: String,
    pub pictures: Pictures,
    /// What the sidebar lists; None until the first load.
    pub directory: Option<Directory>,
    /// The list, with the user's name and id (read off the UI thread: they wait on the sign-in).
    directory_load: Load<(Directory, String, String), Error>,
    directory_at: Option<Instant>,
    pub open: Option<ConversationId>,
    /// The conversations open in tabs, in their order (the open one among them).
    pub chat_tabs: Vec<ConversationId>,
    /// What a plain click last put in the open tab, and what was there before: a
    /// double click on it then gives it a tab of its own and puts that back.
    tab_replaced: Option<(ConversationId, ConversationId)>,
    /// The conversations open before, the latest last, and those gone back from.
    back: Vec<ConversationId>,
    forward: Vec<ConversationId>,
    /// Going back or forward (what's left isn't remembered as a step).
    stepping: bool,
    /// The open conversation's messages, oldest first; None while they load.
    pub messages: Option<Vec<Message>>,
    /// In a chat, up to which message each other member has read.
    pub read_by: Vec<(String, i64)>,
    read_load: Load<(ConversationId, Vec<(String, i64)>), Error>,
    read_at: Option<Instant>,
    messages_load: Load<(ConversationId, Vec<Message>), Error>,
    /// The open conversation's pinned messages, the latest pinned first (as last
    /// fetched for each conversation, shown at once when it's opened again).
    pub pinned: Vec<Message>,
    pinned_cache: HashMap<String, Vec<Message>>,
    pinned_load: Load<(ConversationId, Vec<Message>), Error>,
    pinned_at: Option<Instant>,
    /// Whether the list of the open conversation's pinned messages is showing.
    pub pins_open: bool,
    /// The open conversation's messages from before its newest page, fetched to show
    /// one further back (kept in its list as the newest are fetched again).
    older: Vec<Message>,
    /// Fetching back to a message (its id), to show it once it's in.
    older_load: Load<(ConversationId, String, Vec<Message>), Error>,
    /// A pinned message going back didn't find (from before the user joined, or
    /// further back than is fetched).
    pub not_back: Option<String>,
    /// Conversations' messages as last fetched, shown at once when one is opened
    /// (and fetched again behind); the newest few are fetched ahead.
    cache: HashMap<String, Vec<Message>>,
    prefetch: Vec<String>,
    prefetch_load: Load<(ConversationId, Vec<Message>), Error>,
    /// Messages sent from here, shown until Teams lists them (by conversation).
    sent_here: Vec<(String, Message)>,
    messages_at: Option<Instant>,
    /// The last failure, shown until the next success.
    pub error: Option<String>,
    /// Finding in the open conversation: what's typed (None while not finding).
    pub find: Option<String>,
    /// Which of the found messages is shown (0 = the newest).
    pub find_index: usize,
    pub side: Side,
    /// What the search field holds: it narrows the list, and finds messages.
    pub filter: String,
    /// Messages found for a query, and the query.
    pub hits: Option<(String, Vec<SearchHit>)>,
    hits_load: Load<(String, Vec<SearchHit>), Error>,
    /// The query last seen, and when it last changed (searching waits for a pause).
    typed: (String, Instant),
    /// Sidebar sections folded away, by key.
    pub folded: HashSet<String>,
    /// Whether the saved folds are in.
    pub folded_loaded: bool,
    /// The newest message request seen (Unix ms): a newer one marks the section.
    pub requests_seen: i64,
    /// The message being typed in the open conversation.
    pub draft: String,
    /// Messages left half-written in other conversations, by conversation: back in
    /// the composer when the conversation is opened again.
    pub drafts: HashMap<String, String>,
    /// The saved drafts have been put in (once, at start).
    pub drafts_loaded: bool,
    sending: Load<(), Error>,
    /// Writes in the background (reactions, read marks); true asks to fetch the
    /// messages again after.
    chores: Vec<(Chore, Load<bool, Error>)>,
    /// Files being saved: where to.
    downloads: Vec<(std::path::PathBuf, Load<(), Error>)>,
    /// A picture being fetched, to copy or save.
    picture_job: Option<(super::widgets::PictureAction, Load<Vec<u8>, Error>)>,
    /// The message being sent, and one that couldn't be (with why), in its conversation.
    outbox: Option<Outbox>,
    pub unsent: Option<(String, bool, String)>,
    pub pending_delete: Option<PendingDelete>,
    /// Teams couldn't be reached the last time it was asked.
    pub offline: bool,
    /// The person or emoji picked with the arrows in the composer's suggestions.
    pub suggestion: usize,
    /// How wide the list is (dragged by the user, kept in the settings).
    pub list_width: f32,
    /// The list in full, as a rail of pictures, or hidden.
    pub sidebar: crate::settings::Sidebar,
    /// Someone calling (answered on another device, or called back from here).
    pub ringing: Option<Ringing>,
    /// The caller's sign-in address, for calling them back: the call's id with it.
    address_load: Load<(String, Option<String>), Error>,
    /// When the ring last sounded.
    rang_at: Option<Instant>,
    /// The keyboard shortcuts' sheet is open.
    pub shortcuts: bool,
    /// Settings open, on this page.
    pub settings: Option<super::views::settings::Page>,
    /// When the others were last told the user is typing (and where).
    typing_sent: Option<(String, Instant)>,
    /// Who's typing where (by conversation: their id and name, and when they last said so).
    typing: HashMap<String, Vec<(String, String, Instant)>>,
    /// The conversation and message last marked read, so it's marked once.
    marked: Option<(String, i64)>,
    read_updates: HashMap<ConversationId, ReadUpdate>,
    /// Show a notification for each new message (the user's setting).
    pub notifications: bool,
    /// How drift behaves, as set in Settings.
    pub options: crate::settings::Options,
    /// Notifications paused until then (Unix ms), from the user's menu.
    pub paused_until: Option<i64>,
    chat_notifications: crate::notify::ChatNotifications,
    /// The newest message seen in each conversation (notifications are for newer ones).
    seen: HashMap<String, i64>,
    seen_once: bool,
    /// Conversations whose notification was clicked.
    clicked: (Sender<String>, Receiver<String>),
    /// Reminders the user set on messages (None until the saved ones are in).
    pub reminders: Option<crate::reminders::Reminders>,
    /// A reminder being set for a time the user picks, while its dialog is open.
    pub custom_reminder: Option<super::views::remind::Custom>,
    /// Someone's card, open over the window.
    pub card: Option<super::views::profile::Card>,
    /// Profiles loaded, by id, with when (shown at once when a card opens again).
    pub profiles: HashMap<String, (Instant, crate::model::Profile)>,
    /// Reminders whose notification was clicked.
    reminder_clicked: (Sender<crate::reminders::Reminder>, Receiver<crate::reminders::Reminder>),
    /// How many of the open conversation's newest messages are shown.
    pub newest: usize,
    /// The list's height when earlier messages were asked for (to stay in place once they're in).
    pub earlier_from: Option<f32>,
    /// A scroll position for the message list's next drawing.
    pub scroll_to: Option<f32>,
    /// The message list's scroll position last frame, and when the user last scrolled
    /// it away from the newest (the day of what's on top shows meanwhile).
    pub scrolled_at: (f32, Option<std::time::Instant>),
    /// The newest message seen at the bottom of the open conversation (with its id),
    /// to count what came in below while scrolled up.
    pub seen_down_to: Option<(String, String)>,
    /// The composer's emoji picker (its search).
    pub emoji_picker: crate::ui::views::emoji_picker::Picker,
    /// While Activity is shown: up to which item each feed had been read when it was
    /// opened (newer ones stay marked new while it's looked at, though they're read by then).
    pub activity_new_after: Option<HashMap<String, i64>>,
    /// The quick switcher (⌘T), while it's open.
    pub switcher: Option<super::views::switcher::Switcher>,
    /// Conversations opened, the latest first.
    pub recent: Vec<ConversationId>,
    /// Conversations hidden in drift, with when (None until the saved ones are in).
    pub hidden: Option<HashMap<String, i64>>,
    /// Conversations muted in drift (None until the saved ones are in).
    pub muted_here: Option<HashSet<String>>,
    /// Channels followed in drift: every new post notifies (None until the saved ones are in).
    pub following: Option<HashSet<String>>,
    /// Emoji picked lately (keys, the latest first; None until the saved ones are in).
    pub recent_emoji: Option<Vec<String>>,
    /// The height of the text in the composer and in the thread's (as last drawn).
    pub composer_text: [f32; 2],
    /// The picture shown over the window.
    pub viewing: Option<Viewing>,
    /// A chat being started (the New chat panel).
    pub new_chat: NewChat,
    /// Chats started here the service doesn't list yet: kept in the list till it does.
    started_here: Vec<Conversation>,
    /// The conversation last drawn (its first drawing is laid out once unseen, so it
    /// opens at its newest messages without a flash of its oldest).
    pub drawn: Option<ConversationId>,
    /// The message list's height last drawn, and whose (a change redraws the frame).
    pub list_height: Option<(ConversationId, f32)>,
    /// Changes the service pushes.
    pushes: Receiver<Push>,
    /// Whether the service is pushing changes (then polling slows down).
    live: bool,
    /// The unread count last put on the Dock icon.
    badge: Option<usize>,
    /// New messages shown in the corner while drift is in front.
    pub toasts: super::toasts::Toasts,
}

/// A chat being started: who it's to, who that address turned out to be, and the
/// chat on its way.
#[derive(Default)]
pub struct NewChat {
    /// What's typed: a name, or an address.
    pub to: String,
    /// The address looked up last, and who has it.
    pub found: Option<(String, Vec<Person>)>,
    finding: Load<(String, Vec<Person>), Error>,
    starting: Load<(Person, String), Error>,
    pub failed: Option<String>,
}

impl NewChat {
    pub fn finding(&self) -> bool {
        self.finding.is_running()
    }

    pub fn starting(&self) -> bool {
        self.starting.is_running()
    }
}

/// A picture shown over the window: where it is, and the message it's in.
#[derive(Clone, Debug)]
pub struct Viewing {
    pub url: String,
    /// Who sent it.
    pub from: String,
    /// When it was sent (ms).
    pub at: i64,
    /// The message it's in, by its id.
    pub message: String,
}

/// Work done behind the UI, and what its failing means for the user.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Chore {
    Delete,
    Forward,
    React,
    Pin,
    PinMessage,
}

/// An Activity item's id is local to its feed. The source chat or channel
/// has its own, independent read position.
#[derive(Clone)]
pub struct ActivityItem {
    feed: String,
    pub message: Message,
}

impl ActivityItem {
    fn position(&self) -> Option<(&str, i64)> {
        Some((&self.feed, self.message.id.parse().ok()?))
    }
}

#[derive(Clone, Copy)]
struct ReadPosition {
    up_to: i64,
    at: i64,
}

impl ReadPosition {
    fn apply(self, conversation: &mut Conversation) {
        conversation.read_up_to = Some(self.up_to);
        conversation.read_at = Some(self.at);
        if let Some(last) = &conversation.last_message {
            conversation.unread = last.id > self.up_to;
        }
    }
}

/// Keep the last confirmed position across directory loads. A newer request can
/// be queued while one is in flight, so a write cannot finish out of order.
#[derive(Default)]
struct ReadUpdate {
    confirmed: Option<ReadPosition>,
    queued: Option<(ReadPosition, ReadTarget)>,
    writing: Option<(ReadPosition, Load<(), Error>)>,
}

impl ReadUpdate {
    fn position(&self) -> Option<ReadPosition> {
        self.queued
            .as_ref()
            .map(|(position, _)| *position)
            .or_else(|| self.writing.as_ref().map(|(position, _)| *position))
            .or(self.confirmed)
    }

    fn observe(&mut self, conversation: &Conversation) {
        if let Some((up_to, at)) = conversation.read_up_to.zip(conversation.read_at)
            && self.confirmed.is_none_or(|previous| at > previous.at)
        {
            self.confirmed = Some(ReadPosition { up_to, at });
        }
    }

    fn start(&mut self, ctx: &egui::Context, backend: &Arc<dyn Backend>, id: &str) {
        if self.writing.is_none()
            && let Some((position, target)) = self.queued.take()
        {
            let (backend, id) = (backend.clone(), id.to_owned());
            self.writing = Some((position, Load::start(ctx, move || backend.mark_read(&id, &target, position.at))));
        }
    }
}

/// A message on its way: all of it, to put back in the composer if it fails.
#[derive(Clone)]
struct Outbox {
    conversation: String,
    reply: bool,
    text: String,
    attachments: Vec<Attachment>,
    quoting: Option<Message>,
    editing: Option<String>,
}

/// A message deleted on screen, sent to the service once its Undo has run out.
pub struct PendingDelete {
    conversation: String,
    message: Message,
    at: Instant,
}

impl PendingDelete {
    pub fn is_in(&self, conversation: &str) -> bool {
        self.conversation == conversation
    }
}

/// A call ringing: its id, who's calling (id, name, and sign-in address once looked
/// up), whether it's a group call, and since when.
#[derive(Clone)]
pub struct Ringing {
    pub id: String,
    pub from: String,
    pub name: String,
    pub address: Option<String>,
    pub group: bool,
    pub since: Instant,
}

/// How long a deleted message can be brought back.
const UNDO_FOR: Duration = Duration::from_secs(5);

/// A file waiting in a composer to go with the next message: a picture (shown in
/// the message) or any other file (shared as a file).
#[derive(Clone)]
pub struct Attachment {
    pub name: String,
    pub bytes: Arc<Vec<u8>>,
    /// A picture's MIME type and size; None for any other file.
    pub picture: Option<(&'static str, (u32, u32))>,
}

/// The biggest file sent (Teams' own limit is far above; this keeps it in memory).
const BIGGEST_FILE: usize = 250 << 20;

/// The tab picked in the top bar: what the list shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Section {
    Activity,
    Chats,
    Teams,
    Meetings,
}

/// What the list panel shows: the list, what's found in the open conversation, or
/// the people in it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    List,
    Found,
    People,
    /// Starting a chat with someone.
    NewChat,
}

/// The chip picked above the list of chats.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Chip {
    All,
    Unread,
    People,
    Meetings,
}

/// What the workspace needs the app to do.
pub enum Outcome {
    /// The service no longer takes the sign-in.
    SignedOut,
}

impl Workspace {
    pub fn new(ctx: &egui::Context, backend: Arc<dyn Backend>, open: Option<ConversationId>) -> Workspace {
        let (push, pushes) = std::sync::mpsc::channel();
        let repaint = ctx.clone();
        backend.clone().listen(Box::new(move |change| {
            if push.send(change).is_ok() {
                repaint.request_repaint();
            }
        }));
        Workspace {
            me: backend.me(),
            me_id: backend.me_id(),
            pictures: Pictures::new(ctx, backend.clone()),
            backend,
            section: Section::Chats,
            chip: Chip::All,
            meetings: None,
            reminded: HashSet::new(),
            meetings_load: Load::Idle,
            meetings_at: None,
            presence: HashMap::new(),
            presence_load: Load::Idle,
            presence_at: None,
            started: Instant::now(),
            ready_at: None,
            status: None,
            status_load: Load::Idle,
            custom_emoji: Vec::new(),
            custom_emoji_load: None,
            recent_emoji: None,
            status_at: None,
            status_set: Load::Idle,
            reported_at: None,
            active: false,
            activity_report: Load::Idle,
            activity: None,
            activity_newest: HashMap::new(),
            activity_load: Load::Idle,
            activity_at: None,
            thread: None,
            focus: None,
            focus_scrolled: false,
            new_after: None,
            new_scrolled: false,
            new_checked: false,
            reply_draft: String::new(),
            quoting: None,
            editing: None,
            before_edit: None,
            attachments: Vec::new(),
            directory: None,
            directory_load: Load::Idle,
            directory_at: None,
            chat_tabs: open.iter().cloned().collect(),
            tab_replaced: None,
            back: Vec::new(),
            forward: Vec::new(),
            stepping: false,
            open,
            messages: None,
            read_by: Vec::new(),
            read_load: Load::Idle,
            read_at: None,
            messages_load: Load::Idle,
            pinned: Vec::new(),
            pinned_cache: HashMap::new(),
            pinned_load: Load::Idle,
            pinned_at: None,
            pins_open: false,
            older: Vec::new(),
            older_load: Load::Idle,
            not_back: None,
            cache: HashMap::new(),
            prefetch: Vec::new(),
            prefetch_load: Load::Idle,
            sent_here: Vec::new(),
            messages_at: None,
            error: None,
            find: None,
            find_index: 0,
            side: Side::List,
            filter: String::new(),
            hits: None,
            hits_load: Load::Idle,
            typed: (String::new(), Instant::now()),
            // Meeting chats pile up; they start folded.
            folded: HashSet::from(["meetings".to_string(), "hidden".to_string()]),
            folded_loaded: false,
            requests_seen: 0,
            draft: String::new(),
            drafts: HashMap::new(),
            drafts_loaded: false,
            sending: Load::Idle,
            chores: Vec::new(),
            downloads: Vec::new(),
            picture_job: None,
            outbox: None,
            unsent: None,
            pending_delete: None,
            offline: false,
            shortcuts: false,
            settings: None,
            ringing: None,
            address_load: Load::Idle,
            rang_at: None,
            list_width: crate::ui::style::metrics::LIST_WIDTH,
            sidebar: crate::settings::Sidebar::Full,
            suggestion: 0,
            typing: HashMap::new(),
            typing_sent: None,
            marked: None,
            read_updates: HashMap::new(),
            notifications: true,
            options: Default::default(),
            paused_until: None,
            chat_notifications: Default::default(),
            seen: HashMap::new(),
            seen_once: false,
            clicked: std::sync::mpsc::channel(),
            reminders: None,
            custom_reminder: None,
            card: None,
            profiles: HashMap::new(),
            reminder_clicked: std::sync::mpsc::channel(),
            newest: NEWEST,
            earlier_from: None,
            seen_down_to: None,
            scrolled_at: (0.0, None),
            emoji_picker: Default::default(),
            scroll_to: None,
            activity_new_after: None,
            switcher: None,
            recent: Vec::new(),
            muted_here: None,
            following: None,
            hidden: None,
            composer_text: [20.0; 2],
            viewing: None,
            new_chat: NewChat::default(),
            started_here: Vec::new(),
            drawn: None,
            list_height: None,
            pushes,
            live: false,
            badge: None,
            toasts: Default::default(),
        }
    }

    /// Whether a send is in flight (the composer shows it).
    pub fn sending(&self) -> bool {
        self.sending.is_running()
    }

    /// Send the draft to the open conversation, or the reply to the open thread (or
    /// save the edit being made); it's cleared and the view refreshes. The draft is
    /// Markdown; `@Name` of someone picked becomes a mention; a quote goes on top.
    pub fn send(&mut self, ctx: &egui::Context, reply: bool) {
        let Some(open) = self.open.clone() else { return };
        let to = if reply {
            let Some(root) = self.thread.clone() else { return };
            format!("{open};messageid={root}")
        } else {
            open.clone()
        };
        let text = crate::model::emoji::emoticons(self.draft(reply).trim());
        let pictures: Vec<Attachment> = self.attachments.iter().filter(|(r, _)| *r == reply).map(|(_, a)| a.clone()).collect();
        if (text.is_empty() && pictures.is_empty()) || self.sending.is_running() {
            return;
        }
        self.attachments.retain(|(r, _)| *r != reply);
        let mut message =
            if text.is_empty() { markdown::Outgoing::default() } else { markdown::to_html_with(&text, &self.people(), &self.custom_emoji) };
        let quoting = self.quoting.take_if(|(r, _)| *r == reply).map(|(_, m)| m);
        if let Some(quoted) = &quoting {
            message.html = quote_html(quoted) + &message.html;
        }
        let editing = self.editing.take_if(|(r, _)| *r == reply).map(|(_, id)| id);
        if editing.is_some() {
            self.end_edit(reply);
        } else {
            self.draft_mut(reply).clear();
        }
        // Shown at once, as Teams does: a new message at the bottom, an edit in place.
        let body = text::from_html(&message.html);
        match &editing {
            Some(id) => {
                if let Some(m) = self.messages.iter_mut().flatten().find(|m| m.id == *id) {
                    m.body = body;
                    m.edited = true;
                }
            }
            None => {
                let now = crate::model::time::now_ms();
                let shown = Message {
                    id: format!("sending-{now}"),
                    client_id: None,
                    root: reply.then(|| self.thread.clone()).flatten(),
                    author: crate::model::Author { id: self.me_id.clone(), name: self.me.clone() },
                    at: now,
                    body,
                    card: None,
                    files: Vec::new(),
                    edited: false,
                    reactions: Vec::new(),
                    source: None,
                    sending: true,
                    event: None,
                };
                if let Some(messages) = self.messages.as_mut() {
                    messages.push(shown.clone());
                }
                self.sent_here.push((open.clone(), shown));
            }
        }
        // Kept until it's sent: a failure puts it all back.
        self.unsent = None;
        self.outbox = Some(Outbox {
            conversation: open.clone(),
            reply,
            text: text.clone(),
            attachments: pictures.clone(),
            quoting,
            editing: editing.clone(),
        });
        let backend = self.backend.clone();
        let place = self.file_place(&open);
        self.sending = Load::start(ctx, move || {
            // Files go up first; the message then shows pictures under its text and the
            // other files as files.
            for file in &pictures {
                let Some((mime, (w, h))) = file.picture else {
                    let place = place.as_ref().ok_or_else(|| Error::Service("files can't be sent here".into()))?;
                    message.files.push(backend.upload_file(place, &file.name, &file.bytes)?);
                    continue;
                };
                let url = backend.upload_image(&to, &file.name, &file.bytes, mime)?;
                let scale = (300.0 / w.max(1) as f32).min(1.0);
                message.html.push_str(&format!(
                    "<p><img itemscope=\"\" itemtype=\"http://schema.skype.com/AMSImage\" src=\"{url}\" width=\"{}\" height=\"{}\"></p>",
                    (w as f32 * scale).round(),
                    (h as f32 * scale).round()
                ));
            }
            match editing {
                // An edit of a reply in a thread still lives in the channel's conversation.
                Some(id) => backend.edit(&open, &id, &message),
                None => backend.send(&to, &message),
            }
        });
    }

    /// Add a file to the composer (the thread's when `reply`): a picture shows in the
    /// message, anything else goes as a file.
    pub fn attach(&mut self, reply: bool, name: &str, bytes: Vec<u8>) {
        if bytes.len() > BIGGEST_FILE {
            self.error = Some(format!("{name} is too big to send from drift (the most is {} MB)", BIGGEST_FILE >> 20));
            return;
        }
        let picture = super::pictures::image_info(&bytes).map(|(w, h, mime)| (mime, (w, h)));
        self.attachments.push((reply, Attachment { name: name.to_string(), bytes: Arc::new(bytes), picture }));
    }

    /// Where a file sent in `conversation` goes: a channel's folder, or the user's
    /// OneDrive shared with the chat's members.
    fn file_place(&self, conversation: &str) -> Option<crate::backend::FilePlace> {
        let d = self.directory.as_ref()?;
        if let Some((team, channel)) = d.channel(conversation) {
            let Some(Picture::Team { group, .. }) = &team.picture else { return None };
            return Some(crate::backend::FilePlace::Channel { group: group.clone(), channel: channel.id.clone() });
        }
        let c = d.conversation(conversation)?;
        Some(crate::backend::FilePlace::Chat { members: c.members.iter().map(|m| m.id.clone()).collect() })
    }

    pub fn draft(&self, reply: bool) -> &String {
        if reply { &self.reply_draft } else { &self.draft }
    }

    pub fn draft_mut(&mut self, reply: bool) -> &mut String {
        if reply { &mut self.reply_draft } else { &mut self.draft }
    }

    /// Quote a message in the reply being written (in the thread when `reply`).
    pub fn quote(&mut self, message: Message, reply: bool) {
        self.editing = None;
        self.quoting = Some((reply, message));
    }

    /// Where `id` goes among the tabs: its own tab if it has one; otherwise a new
    /// tab after the open one when `new`, or in the open one's place.
    fn place_in_tab(&mut self, id: &str, new: bool) {
        if self.chat_tabs.iter().any(|t| t == id) {
            return;
        }
        let here = self.open.as_ref().and_then(|o| self.chat_tabs.iter().position(|t| t == o));
        match here {
            Some(i) if !new => {
                let before = std::mem::replace(&mut self.chat_tabs[i], id.to_string());
                self.tab_replaced = Some((id.to_string(), before));
            }
            Some(i) => self.chat_tabs.insert(i + 1, id.to_string()),
            None => self.chat_tabs.push(id.to_string()),
        }
    }

    /// Open `id` in a tab of its own (⌘-click, a double click). Just opened in the
    /// open tab by a click, what that tab had comes back beside it.
    pub fn open_in_tab(&mut self, id: &str) {
        if let Some((replaced_by, before)) = self.tab_replaced.take()
            && replaced_by == id
            && !self.chat_tabs.contains(&before)
            && let Some(i) = self.chat_tabs.iter().position(|t| t == id)
        {
            self.chat_tabs.insert(i, before);
        }
        self.place_in_tab(id, true);
        self.open(id);
    }

    /// Close a tab; the one beside it opens if it was the open one. The last tab
    /// stays.
    pub fn close_tab(&mut self, id: &str) {
        if self.chat_tabs.len() <= 1 {
            return;
        }
        let Some(i) = self.chat_tabs.iter().position(|t| t == id) else { return };
        self.chat_tabs.remove(i);
        self.tab_replaced = None;
        if self.open.as_deref() == Some(id) {
            let next = self.chat_tabs[i.min(self.chat_tabs.len() - 1)].clone();
            self.open(&next);
        }
    }

    /// The tab `by` away from the open one, round the ends.
    pub fn step_tab(&mut self, by: isize) {
        let n = self.chat_tabs.len() as isize;
        let Some(i) = self.open.as_ref().and_then(|o| self.chat_tabs.iter().position(|t| t == o)) else { return };
        if n > 1 {
            let next = self.chat_tabs[(i as isize + by).rem_euclid(n) as usize].clone();
            self.open(&next);
        }
    }

    /// Back to the conversation open before (`forward` false), or forward again.
    pub fn go(&mut self, forward: bool) {
        let Some(here) = self.open.clone() else { return };
        let (from, to) = if forward { (&mut self.forward, &mut self.back) } else { (&mut self.back, &mut self.forward) };
        let Some(id) = from.pop() else { return };
        to.push(here);
        self.stepping = true;
        self.open(&id);
        self.stepping = false;
    }

    /// Show the New chat panel, empty.
    /// Show the list as `look`. The rail and the hidden list are for chats, so they
    /// go to Chats (out of a panel in the list, like a new chat).
    pub fn set_sidebar(&mut self, look: crate::settings::Sidebar) {
        self.sidebar = look;
        if look != crate::settings::Sidebar::Full {
            self.section = Section::Chats;
            self.side = Side::List;
        }
    }

    pub fn new_chat(&mut self) {
        self.new_chat = NewChat::default();
        self.side = Side::NewChat;
    }

    /// Look up who has the address typed in the New chat panel.
    pub fn find_person(&mut self, ctx: &egui::Context) {
        let address = self.new_chat.to.trim().to_string();
        if address.is_empty() || self.new_chat.found.as_ref().is_some_and(|(a, _)| *a == address) {
            return;
        }
        self.new_chat.failed = None;
        let backend = self.backend.clone();
        self.new_chat.finding = Load::start(ctx, move || backend.find_person(&address).map(|people| (address, people)));
    }

    /// Open the one-on-one chat with `person`, starting it if there's none yet.
    pub fn chat_with(&mut self, ctx: &egui::Context, person: Person) {
        if let Some(chat) = self.private_chat(&person.id) {
            self.open(&chat);
            return;
        }
        self.new_chat.failed = None;
        let backend = self.backend.clone();
        self.new_chat.starting = Load::start(ctx, move || backend.start_chat(&person.id).map(|chat| (person, chat)));
    }

    /// Who's typed in the New chat panel among the people the user chats with.
    pub fn people_like(&self, typed: &str) -> Vec<Mention> {
        let typed = typed.trim().to_lowercase();
        let mut people = self.people();
        for c in self.directory.iter().flat_map(|d| &d.conversations) {
            for m in &c.members {
                if m.id.starts_with("8:") && m.id != self.me_id && !m.name.is_empty() && !people.iter().any(|p| p.id == m.id) {
                    people.push(m.clone());
                }
            }
        }
        people.retain(|p| typed.is_empty() || p.name.to_lowercase().contains(&typed));
        people.sort_by_key(|p| (!p.name.to_lowercase().starts_with(&typed), p.name.to_lowercase()));
        people.truncate(8);
        people
    }

    /// The lookups and chats started from the New chat panel, once they're done.
    fn new_chat_done(&mut self) {
        if let Some(done) = self.new_chat.finding.take() {
            match done {
                Ok(found) => self.new_chat.found = Some(found),
                Err(e) => self.new_chat.failed = Some(format!("Couldn't look them up. {e}")),
            }
        }
        if let Some(done) = self.new_chat.starting.take() {
            match done {
                Ok((person, chat)) => {
                    let c = Conversation {
                        id: chat.clone(),
                        kind: Kind::Chat,
                        title: person.name.clone(),
                        last: None,
                        last_message: None,
                        unread: false,
                        read_up_to: None,
                        read_at: None,
                        pinned: false,
                        muted: false,
                        join_url: None,
                        picture: Some(Picture::Person { id: person.id.clone(), name: person.name.clone() }),
                        members: vec![Mention { id: person.id.clone(), name: person.name.clone() }],
                        request: false,
                    };
                    self.started_here.retain(|s| s.id != chat);
                    self.started_here.push(c);
                    if let Some(d) = self.directory.as_mut() {
                        keep_started(d, &self.started_here);
                    }
                    self.open(&chat);
                    self.directory_at = None;
                }
                Err(e) => self.new_chat.failed = Some(format!("Couldn't start the chat. {e}")),
            }
        }
    }

    /// The user's one-on-one chats, by who they're with.
    pub fn private_chats(&self) -> HashMap<String, String> {
        let Some(directory) = self.directory.as_ref() else { return HashMap::new() };
        directory.conversations.iter().filter_map(|c| Some((person(c)?.to_string(), c.id.clone()))).collect()
    }

    /// The user's one-on-one chat with `person`, if there is one.
    pub fn private_chat(&self, with: &str) -> Option<String> {
        self.directory.as_ref()?.conversations.iter().find(|c| person(c) == Some(with)).map(|c| c.id.clone())
    }

    /// Reply to a message in a one-on-one chat with whoever wrote it, quoting it.
    pub fn reply_privately(&mut self, message: Message) {
        let Some(chat) = self.private_chat(&message.author.id) else { return };
        self.open(&chat);
        self.quote(message, false);
    }

    /// Remind the user of a message of the open conversation then; None to not.
    pub fn remind(&mut self, message: &Message, at: Option<i64>) {
        let Some(conversation) = self.open.clone() else { return };
        let reminders = self.reminders.get_or_insert_default();
        let Some(at) = at else {
            reminders.cancel(&message.id);
            return;
        };
        let c = self.directory.as_ref().and_then(|d| d.conversation(&conversation));
        let one_to_one = c.is_some_and(|c| c.kind == Kind::Chat && c.members.len() <= 1);
        let mut text: String = text::said(&message.body).chars().take(160).collect();
        if text.trim().is_empty() {
            text = message.card.as_ref().map(|c| c.title.clone()).filter(|t| !t.is_empty()).unwrap_or_else(|| "A message".into());
        }
        reminders.set(crate::reminders::Reminder {
            at,
            conversation,
            message: message.id.clone(),
            root: message.root.clone(),
            author: message.author.name.clone(),
            place: c.filter(|_| !one_to_one).map(|c| c.title.clone()),
            text,
        });
    }

    /// When each message of the open conversation is to be reminded of, by its id.
    pub fn reminders_here(&self) -> HashMap<String, i64> {
        match (&self.reminders, &self.open) {
            (Some(r), Some(open)) => r.of(open),
            _ => HashMap::new(),
        }
    }

    /// A notification for each reminder that came due (whether or not notifications
    /// are on: the user asked for it); clicking it shows the message.
    fn remind_messages(&mut self, ctx: &egui::Context) {
        let Some(reminders) = &mut self.reminders else { return };
        let now = crate::model::time::now_ms();
        let due = reminders.due(now);
        if let Some(at) = reminders.next() {
            ctx.request_repaint_after(Duration::from_millis((at - now).clamp(0, 3_600_000) as u64));
        }
        for r in due {
            let title = format!("Reminder: {}", r.author);
            let body = self.told(r.text.clone(), r.root.is_some());
            let (tx, ctx) = (self.reminder_clicked.0.clone(), ctx.clone());
            let (place, reminder) = (r.place.clone(), r);
            crate::notify::show(&title, place.as_deref(), &body, move || {
                let _ = tx.send(reminder);
                ctx.request_repaint();
            });
        }
    }

    /// Copy a picture in a message to the clipboard, or save it where the user picks
    /// (once it's fetched: its kind decides the name's ending).
    pub fn picture(&mut self, ctx: &egui::Context, url: &str, what: PictureAction) {
        let (backend, picture) = (self.backend.clone(), crate::model::Picture::Image(url.to_string()));
        self.picture_job = Some((what, Load::start(ctx, move || backend.picture(&picture))));
    }

    /// Save a file shared in a message to `to`; shown in the file manager when done.
    pub fn download(&mut self, ctx: &egui::Context, file: &crate::model::File, to: std::path::PathBuf) {
        let (backend, url, path) = (self.backend.clone(), file.url.clone(), to.clone());
        self.downloads.push((to, Load::start(ctx, move || backend.download(&url, &path))));
    }

    /// Edit one of the user's messages in the composer (the thread's when `reply`).
    pub fn edit(&mut self, message: &Message, reply: bool) {
        self.quoting = None;
        // What's being written waits for the edit to end (kept from before the first one).
        if !self.editing.as_ref().is_some_and(|(r, _)| *r == reply) {
            self.before_edit = Some((reply, std::mem::take(self.draft_mut(reply))));
        }
        self.editing = Some((reply, message.id.clone()));
        *self.draft_mut(reply) = text::to_markdown(&message.body);
    }

    /// The composer gets back what was in it before the edit.
    fn end_edit(&mut self, reply: bool) {
        let before = self.before_edit.take_if(|(r, _)| *r == reply).map(|(_, text)| text).unwrap_or_default();
        *self.draft_mut(reply) = before;
    }

    /// ↑ in an empty composer: edit the user's last message there. False if there's none.
    pub fn edit_last(&mut self, reply: bool) -> bool {
        let me = self.me_id.clone();
        let thread = self.thread.clone();
        let last = self.messages.as_ref().and_then(|messages| {
            messages
                .iter()
                .rev()
                .find(|m| {
                    let here =
                        if reply { m.root == thread || Some(&m.id) == thread.as_ref() } else { m.root.is_none() || self.thread.is_none() };
                    here && m.author.id == me
                })
                .cloned()
        });
        match last {
            Some(m) => {
                self.edit(&m, reply);
                true
            }
            None => false,
        }
    }

    /// Stop editing or quoting (Esc).
    pub fn cancel_compose(&mut self, reply: bool) {
        if self.editing.as_ref().is_some_and(|(r, _)| *r == reply) {
            self.editing = None;
            self.end_edit(reply);
        }
        if self.quoting.as_ref().is_some_and(|(r, _)| *r == reply) {
            self.quoting = None;
        }
    }

    /// Delete one of the user's messages: gone from the screen at once, from Teams once
    /// its Undo has run out (a delete still waiting goes right away).
    pub fn delete(&mut self, ctx: &egui::Context, message: &str) {
        let Some(open) = self.open.clone() else { return };
        if let Some(pending) = self.pending_delete.take() {
            self.send_delete(ctx, pending);
        }
        let Some(messages) = self.messages.as_mut() else { return };
        let Some(at) = messages.iter().position(|m| m.id == message) else { return };
        let message = messages.remove(at);
        self.pending_delete = Some(PendingDelete { conversation: open, message, at: Instant::now() });
    }

    /// Bring back the message deleted last, while its Undo lasts.
    pub fn undo_delete(&mut self) {
        let Some(pending) = self.pending_delete.take() else { return };
        if self.open.as_deref() == Some(pending.conversation.as_str())
            && let Some(messages) = self.messages.as_mut()
        {
            let key = |m: &Message| (m.at, m.id.parse::<i64>().unwrap_or(0));
            let at = messages.partition_point(|m| key(m) < key(&pending.message));
            messages.insert(at, pending.message);
        }
    }

    /// Delete the message waiting for its Undo now.
    pub fn commit_delete(&mut self, ctx: &egui::Context) {
        if let Some(pending) = self.pending_delete.take() {
            self.send_delete(ctx, pending);
        }
    }

    fn send_delete(&mut self, ctx: &egui::Context, pending: PendingDelete) {
        let (backend, conversation, id) = (self.backend.clone(), pending.conversation, pending.message.id);
        self.chores.push((Chore::Delete, Load::start(ctx, move || backend.delete(&conversation, &id).map(|()| true))));
    }

    /// Put a message that couldn't be sent back where it was written (or, if another
    /// conversation is open, among the drafts), and say so.
    fn put_back(&mut self, outbox: Outbox, why: String) {
        let here = self.open.as_deref() == Some(outbox.conversation.as_str());
        let reply = outbox.reply;
        // An edit that failed takes the composer again; what's there waits as before.
        if here && outbox.editing.is_some() && self.editing.is_none() {
            self.before_edit = Some((reply, std::mem::take(self.draft_mut(reply))));
        }
        if here && self.draft(reply).trim().is_empty() {
            *self.draft_mut(reply) = outbox.text;
            self.attachments.extend(outbox.attachments.into_iter().map(|a| (reply, a)));
            if let Some(m) = outbox.quoting {
                self.quoting = Some((reply, m));
            }
            if let Some(id) = outbox.editing {
                self.editing = Some((reply, id));
            }
        } else if !outbox.text.trim().is_empty() {
            let draft = self.drafts.entry(outbox.conversation.clone()).or_default();
            if !draft.is_empty() {
                draft.push_str("\n\n");
            }
            draft.push_str(&outbox.text);
        }
        self.unsent = Some((outbox.conversation, reply, why));
    }

    /// Names by id of everyone the user is seen with (for who reacted): the people of
    /// the open conversation and of the chats, the user as "You".
    pub fn names(&self) -> HashMap<String, String> {
        let mut names: HashMap<String, String> = self.people().into_iter().map(|p| (p.id, p.name)).collect();
        if let Some(c) = self.open.as_deref().and_then(|o| self.directory.as_ref()?.conversation(o)) {
            names.extend(c.members.iter().map(|m| (m.id.clone(), m.name.clone())));
        }
        if !self.me_id.is_empty() {
            names.insert(self.me_id.clone(), "You".into());
        }
        names
    }

    /// Names by id of whoever may have written a quoted message: as `names`, plus the
    /// authors of the loaded messages, and the user by name rather than "You".
    pub fn authors(&self) -> HashMap<String, String> {
        let mut names = self.names();
        for m in self.messages.iter().flatten() {
            if !m.author.name.trim().is_empty() {
                names.entry(m.author.id.clone()).or_insert_with(|| m.author.name.clone());
            }
        }
        if !self.me_id.is_empty() && !self.me.trim().is_empty() {
            names.insert(self.me_id.clone(), self.me.clone());
        }
        names
    }

    /// The people who can be mentioned: those the user chats with, and everyone who
    /// wrote in the open conversation.
    pub fn people(&self) -> Vec<Mention> {
        let mut people: Vec<Mention> = Vec::new();
        let mut add = |id: &str, name: &str| {
            if !id.is_empty() && !name.is_empty() && id != self.me_id && id.starts_with("8:") && !people.iter().any(|p| p.id == id) {
                people.push(Mention { id: id.to_string(), name: name.to_string() });
            }
        };
        for m in self.messages.iter().flatten().rev() {
            add(&m.author.id, &m.author.name);
        }
        for c in self.directory.iter().flat_map(|d| &d.conversations) {
            if let Some(Picture::Person { id, name }) = &c.picture {
                add(id, name);
            }
        }
        people
    }

    /// React to a message (or take the reaction back): shown at once, sent behind.
    pub fn react(&mut self, ctx: &egui::Context, message: &str, key: &str) {
        let Some(open) = self.open.clone() else { return };
        let Some(m) = self.messages.as_mut().and_then(|ms| ms.iter_mut().find(|m| m.id == message)) else { return };
        let add = !m.reactions.iter().any(|r| r.key == key && r.mine);
        let me = self.me_id.clone();
        match m.reactions.iter_mut().find(|r| r.key == key) {
            Some(r) => {
                r.mine = add;
                r.count = if add { r.count + 1 } else { r.count.saturating_sub(1) };
                r.who.retain(|w| *w != me);
                if add {
                    r.who.push(me);
                }
            }
            None if add => m.reactions.push(crate::model::Reaction { key: key.to_string(), count: 1, mine: true, who: vec![me] }),
            None => {}
        }
        m.reactions.retain(|r| r.count > 0);
        let (backend, message, key) = (self.backend.clone(), message.to_string(), key.to_string());
        self.chores.push((Chore::React, Load::start(ctx, move || backend.react(&open, &message, &key, add).map(|()| true))));
    }

    /// Whether the user wrote a conversation's newest message (by id when the service
    /// says who, else by name); unknown authors count as the user's (no notification).
    fn is_mine(&self, last: &Preview) -> bool {
        if !last.author_id.is_empty() && !self.me_id.is_empty() {
            last.author_id == self.me_id
        } else {
            last.author.is_empty() || last.author == self.me
        }
    }

    /// The tabs in the top bar, in order: Chats and those not turned off.
    pub fn tabs(&self) -> Vec<Section> {
        let o = &self.options;
        [(Section::Activity, o.activity_tab), (Section::Chats, true), (Section::Teams, o.teams_tab), (Section::Meetings, o.calendar_tab)]
            .into_iter()
            .filter(|(_, on)| *on)
            .map(|(s, _)| s)
            .collect()
    }

    /// Whether notifications are on and not paused.
    pub fn may_notify(&self) -> bool {
        self.notifications && !self.paused_until.is_some_and(|until| crate::model::time::now_ms() < until)
    }

    /// What a system notification says of a message: its text, or only that there's
    /// one when the user keeps the text out of notifications.
    fn told(&self, text: String, channel: bool) -> String {
        if self.options.notification_text { text } else { if channel { "New post" } else { "New message" }.into() }
    }

    /// The count on the Dock icon: conversations with something unread that notify,
    /// chats and meeting chats, and channels followed (in Teams or in drift). Not
    /// muted ones, nor channels with the Teams tab hidden.
    fn badge_count(&self, d: &Directory) -> usize {
        d.conversations
            .iter()
            .filter(|c| c.unread && !c.muted && !c.request)
            .filter(|c| match c.kind {
                Kind::Chat | Kind::Meeting => true,
                Kind::Channel => self.options.teams_tab && (self.is_following(&c.id) || d.follow(&c.id) != Follow::Nothing),
                _ => false,
            })
            .count()
    }

    /// Notifications for messages newer than the last ones seen: in chats and meeting
    /// chats (not the user's own, not muted ones, not the one on screen while drift is
    /// in front), in channels followed in drift every post, and in other channels only
    /// what Activity shows (mentions, replies). The first list only sets what's been seen.
    fn notify_new(&mut self, ctx: &egui::Context, directory: &Directory) {
        let focused = ctx.input(|i| i.viewport().focused.unwrap_or(true));
        let mut new: Vec<&Conversation> = Vec::new();
        for c in &directory.conversations {
            let Some(last) = &c.last else { continue };
            let before = self.seen.insert(c.id.clone(), last.at);
            let newer = before.is_none_or(|at| last.at > at);
            let on_screen = focused && self.open.as_deref() == Some(c.id.as_str());
            // A message request (someone unknown, often spam) never notifies.
            let fresh = self.seen_once && newer && !c.muted && !c.request && !on_screen;
            // Followed in drift: everything; in Teams: as set there. Teams' own Activity
            // items for these come late or not at all, so the channel itself is watched.
            let follow = if self.is_following(&c.id) { Follow::Everything } else { directory.follow(&c.id) };
            let wanted = match c.kind {
                Kind::Chat | Kind::Meeting => fresh && !self.is_mine(last),
                Kind::Channel => self.options.channel_posts && follow.covers(last) && fresh && !self.is_mine(last),
                _ => false,
            };
            if wanted {
                new.push(c);
            } else if self.seen_once && newer && !self.is_mine(last) && c.kind != Kind::Feed {
                // Something new from someone else that won't notify, and why (ids only).
                log_debug!(
                    "notify: not for {} ({:?}): muted={} on_screen={} following={follow:?} channel_posts={}",
                    c.id,
                    c.kind,
                    c.muted,
                    on_screen,
                    self.options.channel_posts
                );
            }
        }
        self.seen_once = true;
        if new.is_empty() {
            return;
        }
        if !self.may_notify() {
            log_debug!("notify: {} new, but notifications are off or paused", new.len());
            return;
        }
        log_debug!(
            "notify: {} ({})",
            new.iter().map(|c| c.id.as_str()).collect::<Vec<_>>().join(", "),
            if focused { "toast" } else { "system" }
        );
        // On Linux each tray entry follows its own conversation's read position.
        #[cfg(not(all(unix, not(target_os = "macos"))))]
        if new.len() > 3 && !focused {
            let tx = self.clicked.0.clone();
            let first = new[0].id.clone();
            let ctx = ctx.clone();
            crate::notify::show(
                &format!("{} new messages", new.len()),
                None,
                &new.iter().map(|c| c.title.as_str()).collect::<Vec<_>>().join(", "),
                move || {
                    let _ = tx.send(first);
                    ctx.request_repaint();
                },
            );
            return;
        }
        if focused && self.options.sound {
            crate::notify::chime();
        }
        for c in new {
            let Some(last) = &c.last else { continue };
            let one_to_one = c.kind == Kind::Chat && c.members.len() <= 1;
            let place = (!one_to_one).then_some(c.title.as_str());
            let mut body: String = last.text.chars().take(160).collect();
            // A bot's card comes without text in the list.
            if body.trim().is_empty() {
                body = if c.kind == Kind::Channel { "New post" } else { "New message" }.into();
            }
            // In front: a toast in the corner; otherwise the system's notification.
            if focused {
                self.toasts.push(&last.author, place, &body, &c.id);
                continue;
            }
            let body = self.told(body, c.kind == Kind::Channel);
            let (tx, id, ctx) = (self.clicked.0.clone(), c.id.clone(), ctx.clone());
            let message = c.last_message.as_ref().map(|target| (c.id.as_str(), target.id));
            #[cfg(all(unix, not(target_os = "macos")))]
            if message.is_some_and(|(_, id)| c.read_up_to.is_some_and(|read| id <= read)) {
                continue;
            }
            self.chat_notifications.show(message, &last.author, place, &body, move || {
                let _ = tx.send(id);
                ctx.request_repaint();
            });
        }
    }

    /// The conversation `by` places from the open one among chats, meeting chats and
    /// channels, newest first (with `unread`, only those with something unread);
    /// the first one when none is open.
    pub fn neighbour(&self, by: i32, unread: bool) -> Option<String> {
        let d = self.directory.as_ref()?;
        let mut all: Vec<&Conversation> = d
            .conversations
            .iter()
            .filter(|c| c.kind != Kind::Feed && c.last.is_some() && !c.request && !self.is_hidden(c))
            .filter(|c| !unread || (c.unread && !c.muted) || self.open.as_deref() == Some(c.id.as_str()))
            .collect();
        all.sort_by_key(|c| std::cmp::Reverse(c.last.as_ref().map_or(0, |l| l.at)));
        let at = self.open.as_deref().and_then(|open| all.iter().position(|c| c.id == open));
        let to = match at {
            Some(at) => usize::try_from(at as i32 + by).ok()?,
            None => 0,
        };
        all.get(to).filter(|c| Some(c.id.as_str()) != self.open.as_deref()).map(|c| c.id.clone())
    }

    /// A notification a minute before each meeting the user hasn't declined, once;
    /// clicking it joins (or opens the meeting's chat). One that started a little
    /// while ago (drift was just opened) is reminded of too.
    fn remind_meetings(&mut self, ctx: &egui::Context) {
        let Some(meetings) = &self.meetings else { return };
        let now = crate::model::time::now_ms();
        let (due, next) = reminders(meetings, now, &self.reminded);
        let due: Vec<Meeting> = due.into_iter().cloned().collect();
        if let Some(at) = next {
            ctx.request_repaint_after(Duration::from_millis((at - now).clamp(0, 3_600_000) as u64));
        }
        for m in due {
            self.reminded.insert(reminder_key(&m));
            if !self.may_notify() {
                continue;
            }
            let minutes = (m.start - now) / 60_000;
            let when = match minutes {
                1.. => format!("Starts in {minutes} min"),
                0 if m.start >= now => "Starts in less than a minute".to_string(),
                _ if now - m.start < 60_000 => "Starting now".to_string(),
                _ => format!("Started {} min ago", (now - m.start) / 60_000),
            };
            let body = if m.join_url.is_some() { format!("{when}. Click to join.") } else { when };
            let (join, chat, tx, ctx2) = (m.join_url.clone(), m.chat.clone(), self.clicked.0.clone(), ctx.clone());
            crate::notify::show(&m.subject, Some("Meeting"), &body, move || {
                match (join, chat) {
                    (Some(url), _) => ctx2.open_url(egui::OpenUrl::new_tab(url)),
                    (None, Some(chat)) => {
                        let _ = tx.send(chat);
                    }
                    (None, None) => {}
                }
                ctx2.request_repaint();
            });
        }
    }

    /// The online meeting going on now (or about to start), else the next one today.
    pub fn next_meeting(&self) -> Option<&Meeting> {
        let now = crate::model::time::now_ms();
        let today = crate::model::time::day_number(now);
        let online = || self.meetings.iter().flatten().filter(|m| !m.cancelled && m.join_url.is_some());
        let live = online().filter(|m| m.start - 5 * 60_000 <= now && now < m.end).min_by_key(|m| m.start);
        live.or_else(|| online().filter(|m| m.start > now && crate::model::time::day_number(m.start) == today).min_by_key(|m| m.start))
    }

    /// Open the message an activity item is about: its conversation, its thread if it's
    /// a reply, and the message itself marked.
    pub fn open_message(&mut self, conversation: &str, message: Option<String>, root: Option<String>) {
        self.open(conversation);
        self.thread = root;
        self.focus = message;
        self.focus_scrolled = false;
    }

    /// Show a pinned message where it is in the conversation, marked (and its thread,
    /// if it's a reply); false if it's further back than what's loaded.
    pub fn show_pinned(&mut self, id: &str) -> bool {
        let Some(messages) = &self.messages else { return false };
        let Some(at) = messages.iter().position(|m| m.id == id) else { return false };
        let m = &messages[at];
        if m.root.is_some() {
            self.thread = m.root.clone();
        }
        // Laid out from it down, and a few before it.
        self.newest = self.newest.max(messages.len() - at + NEWEST / 4);
        self.focus = Some(id.to_string());
        self.focus_scrolled = false;
        self.pins_open = false;
        true
    }

    /// Fetch the open conversation back to a message pinned further back than its
    /// newest page, then show it.
    pub fn show_further_back(&mut self, ctx: &egui::Context, id: &str, at: i64) {
        self.pins_open = true;
        self.fetch_back_to(ctx, id, at);
    }

    /// Fetch the open conversation back to message `id` (sent at `at`), then show it.
    fn fetch_back_to(&mut self, ctx: &egui::Context, id: &str, at: i64) {
        let Some(conversation) = self.open.clone() else { return };
        if self.older_load.is_running() {
            return;
        }
        let (backend, target) = (self.backend.clone(), id.to_string());
        self.older_load = Load::start(ctx, move || backend.messages_until(&conversation, at).map(|m| (conversation, target, m)));
    }

    /// The message to show isn't among those fetched: fetched back to (once). A
    /// message's id is when it was sent.
    fn reach_focus(&mut self, ctx: &egui::Context) {
        let Some(focus) = self.focus.clone() else { return };
        let Some(messages) = &self.messages else { return };
        if messages.iter().any(|m| m.id == focus) || self.not_back.as_deref() == Some(focus.as_str()) {
            return;
        }
        if let Ok(at) = focus.parse::<i64>() {
            self.fetch_back_to(ctx, &focus, at);
        }
    }

    /// Follow a link to a conversation or a message in Teams here, rather than in a
    /// browser (which would only offer to open Teams' own app).
    pub fn follow_link(&mut self, ctx: &egui::Context, link: crate::teams::InApp) {
        self.open_message(&link.conversation, link.message, link.root);
        self.reach_focus(ctx);
    }

    /// Whether messages further back are being fetched.
    pub fn fetching_back(&self) -> bool {
        self.older_load.is_running()
    }

    /// The messages fetched further back go in before the newest: only those from
    /// before them (one deleted since among the newest isn't brought back).
    fn with_older(&self, messages: &mut Vec<Message>) {
        if self.older.is_empty() {
            return;
        }
        let have: std::collections::HashSet<&str> = messages.iter().map(|m| m.id.as_str()).collect();
        let from = messages.first().map_or(i64::MAX, |m| m.at);
        let older: Vec<Message> = self.older.iter().filter(|m| m.at < from && !have.contains(m.id.as_str())).cloned().collect();
        if older.is_empty() {
            return;
        }
        messages.extend(older);
        messages.sort_by_key(|m| (m.at, m.id.parse::<i64>().unwrap_or(0)));
    }

    /// The open conversation's messages that match what's being found, newest first.
    pub fn found(&self) -> Vec<Message> {
        let Some(query) = self.find.as_deref().map(str::trim).filter(|q| !q.is_empty()).map(str::to_lowercase) else { return Vec::new() };
        self.messages
            .iter()
            .flatten()
            .rev()
            .filter(|m| text::flatten(&m.body).to_lowercase().contains(&query) || m.author.name.to_lowercase().contains(&query))
            .cloned()
            .collect()
    }

    /// Start finding in the open conversation; the list panel shows what's found.
    pub fn start_find(&mut self) {
        self.find = Some(String::new());
        self.find_index = 0;
        self.side = Side::Found;
    }

    pub fn stop_find(&mut self) {
        self.find = None;
        self.focus = None;
        if self.side == Side::Found {
            self.side = Side::List;
        }
    }

    /// Show the found message `index` (wrapping around): marked and scrolled to.
    pub fn show_found(&mut self, index: usize) {
        let found = self.found();
        if found.is_empty() {
            self.focus = None;
            return;
        }
        self.find_index = index % found.len();
        let m = &found[self.find_index];
        // A reply in a channel shows in its thread.
        if m.root.is_some() && self.thread.as_ref() != m.root.as_ref() {
            self.thread = m.root.clone();
        }
        self.focus = Some(m.id.clone());
        self.focus_scrolled = false;
    }

    /// Search messages for what's in the search field now.
    pub fn search(&mut self, ctx: &egui::Context) {
        let query = self.filter.trim().to_string();
        if query.is_empty() {
            self.hits = None;
            return;
        }
        let backend = self.backend.clone();
        self.hits_load = Load::start(ctx, move || backend.search(&query).map(|hits| (query, hits)));
    }

    /// Whether messages can be pinned in the open conversation: a chat's can.
    pub fn can_pin(&self) -> bool {
        let Some(id) = self.open.as_deref() else { return false };
        let directory = self.directory.as_ref();
        id.starts_with("19:")
            && directory.and_then(|d| d.conversation(id)).is_some_and(|c| matches!(c.kind, Kind::Chat | Kind::Meeting))
            && directory.is_none_or(|d| d.channel(id).is_none())
    }

    /// Pin a message in the open conversation, or unpin it: shown at once, sent behind.
    pub fn pin_message(&mut self, ctx: &egui::Context, message: &Message, pinned: bool) {
        let Some(id) = self.open.clone() else { return };
        self.pinned.retain(|m| m.id != message.id);
        if pinned {
            self.pinned.insert(0, message.clone());
        }
        self.pinned_cache.insert(id.clone(), self.pinned.clone());
        if self.pinned.len() < 2 {
            self.pins_open = false;
        }
        // What was being fetched is from before; fetched again once the service has it.
        self.pinned_load = Load::Idle;
        self.pinned_at = Some(Instant::now());
        let (backend, message) = (self.backend.clone(), message.id.clone());
        self.chores.push((Chore::PinMessage, Load::start(ctx, move || backend.pin_message(&id, &message, pinned).map(|()| false))));
    }

    /// Pin or unpin a conversation: shown at once, sent behind.
    pub fn set_pinned(&mut self, ctx: &egui::Context, id: &str, pinned: bool) {
        if let Some(c) = self.directory.as_mut().and_then(|d| d.conversations.iter_mut().find(|c| c.id == id)) {
            c.pinned = pinned;
        }
        let (backend, id) = (self.backend.clone(), id.to_string());
        self.chores.push((Chore::Pin, Load::start(ctx, move || backend.pin(&id, pinned).map(|()| false))));
    }

    /// Mark a conversation read, or unread from its newest message on.
    pub fn set_read(&mut self, ctx: &egui::Context, id: &str, read: bool) {
        let from_list = self.directory.as_ref().and_then(|d| d.conversation(id)).and_then(|c| c.last_message.clone());
        let in_view = (self.open.as_deref() == Some(id)).then(|| self.newest_listed()).flatten();
        let Some(last) = from_list.into_iter().chain(in_view.iter().cloned()).max_by_key(|target| (target.id, target.client_id.is_some()))
        else {
            return;
        };
        if read {
            self.set_read_position(ctx, id, last);
        } else {
            if self.open.as_deref() == Some(id) {
                self.marked = Some((id.to_owned(), last.id));
            }
            self.set_read_position(ctx, id, ReadTarget { id: last.id.saturating_sub(1).max(0), client_id: None });
        }
    }

    /// Set the user's status (`None`: by activity again). It shows set right away.
    pub fn set_status(&mut self, ctx: &egui::Context, to: Option<Availability>) {
        if let Some(status) = self.status.as_mut() {
            *status = Status { shown: to.unwrap_or(status.shown), set: to };
        }
        let backend = self.backend.clone();
        self.status_load = Load::Idle;
        self.status_set = Load::start(ctx, move || backend.set_status(to));
    }

    /// How the person a one-to-one chat is with shows (the user, for their notes).
    pub fn presence_of(&self, c: &Conversation) -> Option<Presence> {
        if let Some(Picture::Person { id, .. }) = &c.picture
            && *id == self.me_id
            && c.members.is_empty()
        {
            return self.status.map(|s| Presence { availability: s.shown, out_of_office: false });
        }
        person(c).and_then(|id| self.presence.get(id)).copied()
    }

    /// An emoji was picked: it goes first among the recent ones.
    pub fn used_emoji(&mut self, key: &str) {
        let recent = self.recent_emoji.get_or_insert_with(Vec::new);
        recent.retain(|k| k != key);
        recent.insert(0, key.to_string());
        recent.truncate(crate::ui::views::emoji_picker::RECENT);
    }

    /// Mark the open conversation unread from `message` on.
    pub fn unread_from(&mut self, ctx: &egui::Context, message: &str) {
        let (Some(id), Ok(message)) = (self.open.clone(), message.parse::<i64>()) else { return };
        // Not marked read again until something new comes.
        self.marked = self.newest_listed().map(|target| (id.clone(), target.id));
        self.set_read_position(ctx, &id, ReadTarget { id: message.saturating_sub(1).max(0), client_id: None });
    }

    /// Whether a conversation is hidden: hidden in drift, and nothing newer since.
    pub fn is_hidden(&self, c: &Conversation) -> bool {
        self.hidden.as_ref().and_then(|h| h.get(&c.id)).is_some_and(|at| c.last.as_ref().is_none_or(|l| l.at <= *at))
    }

    /// Hide a conversation from the list (until something new comes), or show it again.
    pub fn set_hidden(&mut self, id: &str, hidden: bool) {
        let set = self.hidden.get_or_insert_default();
        if hidden {
            set.insert(id.to_string(), crate::model::time::now_ms());
            if self.open.as_deref() == Some(id) {
                self.keep_draft();
                self.open = None;
                self.messages = None;
            }
        } else {
            set.remove(id);
        }
    }

    /// Mute a conversation in drift (no notifications, not counted unread), or unmute it.
    pub fn set_muted(&mut self, id: &str, muted: bool) {
        let set = self.muted_here.get_or_insert_default();
        if muted {
            set.insert(id.to_string());
        } else {
            set.remove(id);
        }
        if let Some(c) = self.directory.as_mut().and_then(|d| d.conversations.iter_mut().find(|c| c.id == id)) {
            c.muted = muted;
        }
    }

    /// Follow a channel in drift (a notification for every new post), or stop.
    pub fn set_following(&mut self, id: &str, on: bool) {
        let set = self.following.get_or_insert_default();
        if on {
            set.insert(id.to_string());
        } else {
            set.remove(id);
        }
    }

    pub fn is_following(&self, id: &str) -> bool {
        self.following.as_ref().is_some_and(|f| f.contains(id))
    }

    /// The read target for the open conversation's newest message Teams has (one still on its
    /// way has only a made-up id, which Teams can't be told was read).
    fn newest_listed(&self) -> Option<ReadTarget> {
        self.messages.as_ref()?.iter().rev().find_map(Message::read_target)
    }

    /// Mark the open conversation read up to its newest message, once per message;
    /// only while drift is in front, so what comes in while the user is elsewhere
    /// stays unread (on the Dock icon too) until they come back to it.
    fn mark_read(&mut self, ctx: &egui::Context) {
        if !ctx.input(|i| i.viewport().focused.unwrap_or(true)) {
            return;
        }
        let (Some(open), Some(target)) = (self.open.clone(), self.newest_listed()) else { return };
        let Some(directory) = self.directory.as_ref() else { return };
        if self.marked.as_ref().is_some_and(|(id, last)| *id == open && target.id <= *last)
            || directory.conversation(&open).and_then(|c| c.read_up_to).is_some_and(|read| read >= target.id)
        {
            return;
        }
        self.marked = Some((open.clone(), target.id));
        self.set_read_position(ctx, &open, target);
    }

    fn set_read_position(&mut self, ctx: &egui::Context, id: &str, target: ReadTarget) {
        let conversation = self.directory.as_mut().and_then(|d| d.conversations.iter_mut().find(|c| c.id == id));
        let update = self.read_updates.entry(id.to_owned()).or_insert_with(|| {
            let mut update = ReadUpdate::default();
            if let Some(c) = conversation.as_deref() {
                update.observe(c);
            }
            update
        });
        let now = crate::model::time::now_ms();
        let at = update.position().map_or(now, |previous| now.max(previous.at.saturating_add(1)));
        let position = ReadPosition { up_to: target.id, at };
        if let Some(c) = conversation {
            position.apply(c);
        }
        self.chat_notifications.read_up_to(id, position.up_to);
        update.queued = Some((position, target));
        update.start(ctx, &self.backend, id);
    }

    fn collect_read_updates(&mut self, ctx: &egui::Context) -> Option<Outcome> {
        for (id, update) in &mut self.read_updates {
            let Some((position, load)) = &mut update.writing else { continue };
            let result = match load.take() {
                Some(result) => result,
                None if load.is_running() => continue,
                None => Err(Error::Network("Read update stopped".into())),
            };
            let position = *position;
            update.writing = None;
            match result {
                Ok(()) if update.confirmed.is_none_or(|confirmed| position.at >= confirmed.at) => {
                    update.confirmed = Some(position);
                }
                Ok(()) => {}
                Err(Error::SignedOut) => return Some(Outcome::SignedOut),
                Err(e) => {
                    log_warn!("MarkRead: {e}");
                    if self.marked.as_ref().is_some_and(|(marked, last)| marked == id && *last == position.up_to) {
                        self.marked = None;
                        self.messages_at = None;
                    }
                }
            }
            self.directory_at = None;
            if let Some(position) = update.position()
                && let Some(c) = self.directory.as_mut().and_then(|d| d.conversations.iter_mut().find(|c| c.id == *id))
            {
                position.apply(c);
            }
            update.start(ctx, &self.backend, id);
        }
        None
    }

    fn reconcile_read_positions(&mut self, directory: &mut Directory) {
        for c in &mut directory.conversations {
            if let Some(update) = self.read_updates.get_mut(&c.id) {
                update.observe(c);
                if let Some(position) = update.position() {
                    position.apply(c);
                }
            }
            if let Some(up_to) = c.read_up_to {
                self.chat_notifications.read_up_to(&c.id, up_to);
            }
        }
    }

    /// Collect finished loads and start the ones that are due.
    pub fn tick(&mut self, ctx: &egui::Context) -> Option<Outcome> {
        self.pictures.begin_frame();
        if let Some(result) = self.sending.take() {
            let outbox = self.outbox.take();
            match result {
                Ok(()) => {
                    self.error = None;
                    self.messages_at = None; // show the sent message right away
                    self.read_at = None;
                }
                Err(Error::SignedOut) => return Some(Outcome::SignedOut),
                Err(e) => {
                    log_warn!("sending: {e}");
                    if let Some(outbox) = outbox {
                        // The one shown as on its way goes; the text is back in the composer.
                        if let Some(at) = self.sent_here.iter().rposition(|(c, _)| *c == outbox.conversation) {
                            let (_, gone) = self.sent_here.remove(at);
                            if let Some(messages) = self.messages.as_mut() {
                                messages.retain(|m| m.id != gone.id);
                            }
                        }
                        self.put_back(outbox, e.to_string());
                    }
                }
            }
        }
        // A deleted message whose Undo ran out goes to the service.
        if let Some(pending) = self.pending_delete.take_if(|p| p.at.elapsed() >= UNDO_FOR) {
            self.send_delete(ctx, pending);
        } else if self.pending_delete.is_some() {
            ctx.request_repaint_after(Duration::from_millis(250));
        }
        // The service pushed changes: fetch what they touch now.
        while let Ok(push) = self.pushes.try_recv() {
            match push {
                Push::Live(live) => self.live = live,
                Push::Message { conversation, message } => self.pushed(&conversation, *message),
                Push::Call { id, from, name, group } => self.called(ctx, id, &from, name, group),
                Push::Typing { conversation, id, name, typing } => {
                    let who = self.typing.entry(conversation).or_default();
                    who.retain(|(i, ..)| *i != id);
                    if typing && id != self.me_id && !name.is_empty() {
                        who.push((id, name, Instant::now()));
                    }
                }
                Push::Everything => {
                    self.directory_at = None;
                    self.messages_at = None;
                    self.activity_at = None;
                }
                Push::Conversation(id) => {
                    // A message in: whoever was typing it is done.
                    self.typing.remove(&id);
                    self.directory_at = None;
                    if self.open.as_deref() == Some(id.as_str()) {
                        self.messages_at = None;
                        self.read_at = None;
                    }
                    if self.directory.as_ref().is_some_and(|d| d.is_activity_feed(&id)) {
                        self.activity_at = None;
                    }
                }
            }
        }
        // A notification was clicked: open its conversation (or Activity), in front.
        while let Ok(id) = self.clicked.1.try_recv() {
            let feed = self.directory.as_ref().and_then(|d| d.conversation(&id)).is_some_and(|c| c.kind == Kind::Feed);
            self.section = if feed { Section::Activity } else { Section::Chats };
            if !feed {
                self.open(&id);
            }
            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
            ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
            ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
        }
        while let Ok(r) = self.reminder_clicked.1.try_recv() {
            self.section = Section::Chats;
            self.open_message(&r.conversation, Some(r.message), r.root);
            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
            ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
            ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
        }
        if let Some(outcome) = self.collect_read_updates(ctx) {
            return Some(outcome);
        }
        let mut refetch = false;
        let mut failed = Vec::new();
        for (chore, load) in &mut self.chores {
            match load.take() {
                Some(Ok(again)) => refetch |= again,
                Some(Err(Error::SignedOut)) => return Some(Outcome::SignedOut),
                Some(Err(e)) => failed.push((*chore, e)),
                None => {}
            }
        }
        self.chores.retain(|(_, load)| load.is_running());
        for (to, load) in &mut self.downloads {
            match load.take() {
                Some(Ok(())) => reveal(to),
                Some(Err(e)) => {
                    let name = to.file_name().map_or_else(String::new, |n| n.to_string_lossy().into_owned());
                    self.error = Some(format!("Couldn't download {name}. {e}"));
                }
                None => {}
            }
        }
        self.downloads.retain(|(_, load)| load.is_running());
        self.new_chat_done();
        if let Some((what, load)) = &mut self.picture_job
            && let Some(done) = load.take()
        {
            let what = *what;
            self.picture_job = None;
            match done.and_then(|bytes| picture_done(what, &bytes)) {
                Ok(()) => {}
                Err(e) => {
                    self.error = Some(format!("Couldn't {} the picture. {e}", if what == PictureAction::Copy { "copy" } else { "save" }))
                }
            }
        }
        for (chore, e) in failed {
            log_warn!("{chore:?}: {e}");
            // What's on screen goes back to what the service has.
            refetch = true;
            match chore {
                Chore::Delete => self.error = Some(format!("Couldn't delete the message. {e}")),
                Chore::Forward => self.error = Some(format!("Couldn't forward the message. {e}")),
                Chore::React => self.error = Some(format!("Couldn't add the reaction. {e}")),
                Chore::Pin => {
                    self.error = Some(format!("Couldn't pin or unpin it. {e}"));
                    self.directory_at = None;
                }
                Chore::PinMessage => {
                    self.error = Some(format!("Couldn't pin or unpin the message. {e}"));
                    self.pinned_at = None;
                }
            }
        }
        if refetch {
            self.messages_at = None;
        }
        if let Some(result) = self.directory_load.take() {
            match result {
                Ok((mut directory, me, me_id)) => {
                    self.reconcile_read_positions(&mut directory);
                    // Muted in drift counts as muted.
                    for c in &mut directory.conversations {
                        c.muted |= self.muted_here.as_ref().is_some_and(|m| m.contains(&c.id));
                    }
                    if self.me.is_empty() {
                        (self.me, self.me_id) = (me, me_id);
                    }
                    self.notify_new(ctx, &directory);
                    // Something newer in the open conversation than what's on screen: fetch it now.
                    let newest = self.messages.as_ref().and_then(|m| m.last()).map(|m| m.at);
                    if let Some(open) = self.open.as_deref()
                        && let Some(last) = directory.conversation(open).and_then(|c| c.last.as_ref())
                        && newest.is_some_and(|at| last.at > at)
                    {
                        self.messages_at = None;
                    }
                    self.started_here.retain(|s| directory.conversation(&s.id).is_none());
                    keep_started(&mut directory, &self.started_here);
                    self.directory = Some(directory);
                    self.queue_prefetch();
                    self.check_new();
                    self.error = None;
                    self.offline = false;
                }
                Err(Error::SignedOut) => return Some(Outcome::SignedOut),
                Err(e) => self.failed(e),
            }
        }
        // Search and the calendar have tokens of their own, which a tenant may refuse:
        // that's not the sign-in failing (the chat service would say so).
        if let Some(result) = self.hits_load.take() {
            match result {
                Ok(hits) => self.hits = Some(hits),
                Err(Error::SignedOut) => self.error = Some("Search isn't available for this account".into()),
                Err(e) => self.failed(e),
            }
        }
        // Search messages once typing pauses.
        let query = self.filter.trim().to_string();
        if query != self.typed.0 {
            self.typed = (query.clone(), Instant::now());
        }
        if query.chars().count() >= 2
            && self.typed.1.elapsed() >= SEARCH_PAUSE
            && self.hits.as_ref().is_none_or(|(q, _)| *q != query)
            && !self.hits_load.is_running()
        {
            self.search(ctx);
        } else if query.chars().count() >= 2 && self.typed.1.elapsed() < SEARCH_PAUSE {
            ctx.request_repaint_after(SEARCH_PAUSE);
        }
        if let Some(result) = self.meetings_load.take() {
            match result {
                Ok(meetings) => self.meetings = Some(meetings),
                Err(e) => log_warn!("calendar: {e}"),
            }
        }
        self.remind_meetings(ctx);
        self.remind_messages(ctx);
        self.ring(ctx);
        if let Some(result) = self.activity_load.take() {
            match result {
                Ok(feeds) => {
                    let new = self.took_activity(feeds);
                    self.notify_activity(ctx, &new);
                }
                Err(Error::SignedOut) => return Some(Outcome::SignedOut),
                Err(e) => self.failed(e),
            }
        }
        self.read_activity(ctx);
        if let Some(result) = self.status_set.take() {
            match result {
                Ok(()) => {}
                Err(Error::SignedOut) => return Some(Outcome::SignedOut),
                Err(e) => {
                    log_warn!("setting the status: {e}");
                    self.error = Some(format!("Couldn't set your status. {e}"));
                }
            }
            // What the service makes of it (by activity: what it works out).
            self.status_at = None;
        }
        match self.activity_report.take() {
            // Shown as offline until the service counts this endpoint (at start-up,
            // the status is often fetched before the first report is in).
            Some(Ok(())) if self.status.is_some_and(|s| s.shown == Availability::Offline) => self.status_at = None,
            Some(Err(e)) => log_debug!("reporting activity: {e}"),
            _ => {}
        }
        if let Some(result) = self.presence_load.take() {
            match result {
                Ok(people) => self.presence.extend(people),
                Err(e) => log_debug!("presence: {e}"),
            }
        }
        if let Some(result) = self.custom_emoji_load.as_mut().and_then(Load::take) {
            match result {
                Ok(found) => self.custom_emoji = found,
                Err(e) => log_debug!("custom emoji: {e}"),
            }
        }
        if let Some(result) = self.address_load.take() {
            match result {
                Ok((call, address)) => {
                    if let Some(ringing) = self.ringing.as_mut().filter(|r| r.id == call) {
                        ringing.address = address;
                    }
                }
                Err(e) => log_debug!("the caller's address: {e}"),
            }
        }
        if let Some(result) = self.status_load.take() {
            match result {
                Ok(status) => self.status = Some(status),
                Err(e) => log_debug!("status: {e}"),
            }
        }
        if let Some(result) = self.pinned_load.take() {
            match result {
                Ok((id, pinned)) => {
                    if Some(&id) == self.open.as_ref() {
                        self.pinned = pinned.clone();
                    }
                    self.pinned_cache.insert(id, pinned);
                }
                Err(e) => log_debug!("pinned messages: {e}"),
            }
        }
        if let Some(result) = self.read_load.take() {
            match result {
                Ok((id, positions)) if Some(&id) == self.open.as_ref() => {
                    let me = self.me_id.clone();
                    self.read_by = positions.into_iter().filter(|(who, _)| *who != me).collect();
                }
                Ok(_) => {}
                Err(e) => log_debug!("read positions: {e}"),
            }
        }
        if let Some(result) = self.messages_load.take() {
            match result {
                Ok((id, messages)) if Some(&id) == self.open.as_ref() => {
                    // A message to show that's a reply: its thread opens too.
                    if self.thread.is_none()
                        && let Some(root) =
                            self.focus.as_ref().and_then(|f| messages.iter().find(|m| &m.id == f)).and_then(|m| m.root.clone())
                    {
                        self.thread = Some(root);
                    }
                    let mut messages = messages;
                    // One deleted on screen stays deleted while its Undo lasts.
                    if let Some(p) = self.pending_delete.as_ref().filter(|p| p.conversation == id) {
                        messages.retain(|m| m.id != p.message.id);
                    }
                    self.cache_messages(&id, &messages);
                    self.with_sent_here(&id, &mut messages);
                    self.with_older(&mut messages);
                    self.messages = Some(messages);
                    self.mark_read(ctx);
                    self.reach_focus(ctx);
                    // Finding while the messages came in: show the newest match.
                    if self.side == Side::Found && self.focus.is_none() && self.find.as_deref().is_some_and(|q| !q.trim().is_empty()) {
                        self.show_found(0);
                    }
                }
                Ok((id, messages)) => self.cache_messages(&id, &messages),
                Err(Error::SignedOut) => return Some(Outcome::SignedOut),
                Err(e) => self.failed(e),
            }
        }
        if let Some(result) = self.older_load.take() {
            match result {
                Ok((id, target, older)) if Some(&id) == self.open.as_ref() => {
                    self.older = older;
                    if let Some(mut messages) = self.messages.take() {
                        self.with_older(&mut messages);
                        self.messages = Some(messages);
                    }
                    if !self.show_pinned(&target) {
                        log_debug!("a pinned message wasn't found going back");
                        self.not_back = Some(target);
                    }
                }
                Ok(_) => {}
                Err(Error::SignedOut) => return Some(Outcome::SignedOut),
                Err(e) => self.failed(e),
            }
        }
        if let Some(result) = self.prefetch_load.take() {
            match result {
                Ok((id, messages)) => self.cache_messages(&id, &messages),
                Err(e) => log_debug!("fetching ahead: {e}"),
            }
        }

        let due = |at: Option<Instant>, every| at.is_none_or(|at: Instant| at.elapsed() >= every);
        let focused = ctx.input(|i| i.viewport().focused.unwrap_or(true));
        // Back in front: what came in meanwhile in the open conversation is read now.
        if focused {
            self.mark_read(ctx);
        }
        let (directory_every, messages_every) = match (self.live, focused) {
            (true, _) => (PUSHED_EVERY, PUSHED_EVERY),
            (false, true) => (DIRECTORY_EVERY, MESSAGES_FRONT_EVERY),
            (false, false) => (DIRECTORY_EVERY, MESSAGES_EVERY),
        };
        if !self.directory_load.is_running() && due(self.directory_at, directory_every) {
            self.directory_at = Some(Instant::now());
            let backend = self.backend.clone();
            self.directory_load = Load::start(ctx, move || backend.directory().map(|d| (d, backend.me(), backend.me_id())));
        }
        if let Some(id) = self.open.clone()
            && !self.messages_load.is_running()
            && due(self.messages_at, messages_every)
        {
            self.messages_at = Some(Instant::now());
            let backend = self.backend.clone();
            self.messages_load = Load::start(ctx, move || backend.messages(&id).map(|m| (id, m)));
        }
        if let Some(id) = self.open.clone()
            && !self.pinned_load.is_running()
            && due(self.pinned_at, PINNED_EVERY)
        {
            self.pinned_at = Some(Instant::now());
            let backend = self.backend.clone();
            self.pinned_load = Load::start(ctx, move || backend.pinned(&id).map(|m| (id, m)));
        }
        // The newest conversations fetched ahead, one at a time, behind everything else.
        if !self.prefetch_load.is_running()
            && !self.messages_load.is_running()
            && let Some(id) = self.prefetch.pop()
        {
            let backend = self.backend.clone();
            self.prefetch_load = Load::start(ctx, move || backend.messages(&id).map(|m| (id, m)));
        }
        if !self.meetings_load.is_running() && due(self.meetings_at, CALENDAR_EVERY) {
            self.meetings_at = Some(Instant::now());
            let backend = self.backend.clone();
            let now = crate::model::time::now_ms();
            self.meetings_load = Load::start(ctx, move || backend.calendar(now - 86_400_000, now + 15 * 86_400_000));
        }
        // Reported on a schedule, and right away when the user comes back or goes idle.
        let active = crate::idle::seconds().is_none_or(|idle| idle < IDLE_AFTER);
        if !self.activity_report.is_running() && (active != self.active || due(self.reported_at, ACTIVITY_EVERY)) {
            let came_back = active && !self.active;
            self.reported_at = Some(Instant::now());
            self.active = active;
            let backend = self.backend.clone();
            self.activity_report = Load::start(ctx, move || backend.report_activity(active));
            if came_back {
                self.status_at = None;
            }
        }
        if !self.presence_load.is_running()
            && due(self.presence_at, PRESENCE_EVERY)
            && let Some(directory) = self.directory.as_ref()
        {
            self.presence_at = Some(Instant::now());
            let people: Vec<String> = directory.conversations.iter().filter_map(|c| person(c).map(str::to_string)).collect();
            let backend = self.backend.clone();
            self.presence_load = Load::start(ctx, move || backend.presence(&people));
        }
        if self.custom_emoji_load.is_none() && self.directory.is_some() {
            let backend = self.backend.clone();
            self.custom_emoji_load = Some(Load::start(ctx, move || backend.custom_emoji()));
        }
        if !self.status_load.is_running() && !self.status_set.is_running() && due(self.status_at, STATUS_EVERY) {
            self.status_at = Some(Instant::now());
            let backend = self.backend.clone();
            self.status_load = Load::start(ctx, move || backend.status());
        }
        // Who has read how far, in a chat (for "Seen").
        if let Some(id) = self.open.clone()
            && self.directory.as_ref().and_then(|d| d.conversation(&id)).is_some_and(|c| matches!(c.kind, Kind::Chat | Kind::Meeting))
            && !self.read_load.is_running()
            && due(self.read_at, MESSAGES_EVERY)
        {
            self.read_at = Some(Instant::now());
            let backend = self.backend.clone();
            self.read_load = Load::start(ctx, move || backend.read_by(&id).map(|r| (id, r)));
        }
        // The feed is fetched whatever's shown: its unread count is on the Activity tab.
        if !self.activity_load.is_running()
            && due(self.activity_at, if self.live { PUSHED_EVERY } else { MESSAGES_EVERY })
            && let Some(feeds) = self.directory.as_ref().map(|d| d.activity_feeds().iter().map(|c| c.id.clone()).collect::<Vec<_>>())
            && !feeds.is_empty()
        {
            self.activity_at = Some(Instant::now());
            let backend = self.backend.clone();
            self.activity_load =
                Load::start(ctx, move || feeds.into_iter().map(|feed| backend.messages(&feed).map(|items| (feed, items))).collect());
        }
        let unread = self.directory.as_ref().map_or(0, |d| self.badge_count(d));
        if self.badge != Some(unread) {
            self.badge = Some(unread);
            crate::notify::badge(unread);
        }
        // Wake up for the next refresh even when nothing moves.
        ctx.request_repaint_after(MESSAGES_FRONT_EVERY);
        None
    }

    /// Something couldn't be fetched: Teams unreachable shows as being offline (and
    /// clears when it answers again), anything else as an error.
    fn failed(&mut self, e: Error) {
        log_warn!("{e}");
        match e {
            Error::Network(_) => self.offline = true,
            e => self.error = Some(e.to_string()),
        }
    }

    /// Someone's calling: a notification (a click brings drift up), and in the window
    /// a bar with Call back and Decline that rings until one is clicked or it would
    /// have stopped ringing. drift can't take the call itself: it's answered on
    /// another device, or the caller is called back from Teams on the web.
    fn called(&mut self, ctx: &egui::Context, id: String, from: &str, name: String, group: bool) {
        if from == self.me_id || self.ringing.as_ref().is_some_and(|r| r.id == id) {
            return;
        }
        let title = if group { format!("{name} is calling (group call)") } else { format!("{name} is calling") };
        let ctx2 = ctx.clone();
        crate::notify::show(&title, Some("Call"), "Answer on your phone, or call back from drift", move || ctx2.request_repaint());
        let backend = self.backend.clone();
        let (call, person) = (id.clone(), from.to_string());
        self.address_load = Load::start(ctx, move || backend.address(&person).map(|a| (call, a)));
        self.ringing = Some(Ringing { id, from: from.to_string(), name, address: None, group, since: Instant::now() });
        self.rang_at = None;
    }

    /// Call the caller back (the ringing stops): Teams on the web opens calling them,
    /// or opens as it is when their address isn't known.
    pub fn call_back(&mut self, ctx: &egui::Context) {
        if let Some(call) = self.ringing.take() {
            ctx.open_url(egui::OpenUrl::new_tab(call_back_link(call.address.as_deref())));
        }
    }

    /// Stop the ringing here (the call still rings on the user's other devices: Teams
    /// takes a decline only from a client that has joined the call).
    pub fn decline_call(&mut self) {
        self.ringing = None;
    }

    /// While a call rings: the sound every few seconds (the notice shows it), until
    /// it's been ringing as long as Teams rings.
    fn ring(&mut self, ctx: &egui::Context) {
        const RINGS_FOR: Duration = Duration::from_secs(45);
        const EVERY: Duration = Duration::from_secs(4);
        if self.ringing.as_ref().is_some_and(|r| r.since.elapsed() >= RINGS_FOR) {
            self.ringing = None;
        }
        if self.ringing.is_none() {
            return;
        }
        if self.rang_at.is_none_or(|at| at.elapsed() >= EVERY) {
            self.rang_at = Some(Instant::now());
            crate::notify::chime();
        }
        ctx.request_repaint_after(Duration::from_millis(500));
    }

    /// A message Teams pushed: into the open conversation (and the kept ones) right
    /// away, new or in place of the one it changes. The fetch that follows confirms it.
    fn pushed(&mut self, conversation: &str, message: Message) {
        let place = |messages: &mut Vec<Message>| {
            // Those shown as on their way are put back after (see `with_sent_here`).
            messages.retain(|m| !m.sending);
            match messages.iter_mut().find(|m| m.id == message.id) {
                Some(old) => {
                    // Reactions aren't in a push the same way; keep what's known.
                    let reactions = std::mem::take(&mut old.reactions);
                    let client_id = message.client_id.clone().or_else(|| old.client_id.take());
                    *old = Message { reactions, client_id, ..message.clone() };
                }
                None => {
                    let key = |m: &Message| (m.at, m.id.parse::<i64>().unwrap_or(0));
                    let at = messages.partition_point(|m| key(m) <= key(&message));
                    messages.insert(at, message.clone());
                }
            }
        };
        if let Some(kept) = self.cache.get_mut(conversation) {
            place(kept);
        }
        if self.open.as_deref() == Some(conversation)
            && let Some(mut messages) = self.messages.take()
        {
            place(&mut messages);
            self.with_sent_here(conversation, &mut messages);
            self.messages = Some(messages);
        }
    }

    /// Keep a conversation's messages for opening it again quickly (the most recent
    /// conversations' only).
    fn cache_messages(&mut self, id: &str, messages: &[Message]) {
        const KEPT: usize = 40;
        self.cache.insert(id.to_string(), messages.to_vec());
        if self.cache.len() > KEPT {
            let newest = |m: &Vec<Message>| m.last().map_or(0, |m| m.at);
            if let Some(oldest) = self
                .cache
                .iter()
                .filter(|(k, _)| Some(k.as_str()) != self.open.as_deref())
                .min_by_key(|(_, m)| newest(m))
                .map(|(k, _)| k.clone())
            {
                self.cache.remove(&oldest);
            }
        }
    }

    /// Messages sent from here that Teams doesn't list yet stay at the bottom; once
    /// it does (the same text from the user, since a minute before), they go.
    fn with_sent_here(&mut self, id: &str, messages: &mut Vec<Message>) {
        let now = crate::model::time::now_ms();
        let me = self.me_id.clone();
        // What a message says, without its pictures: those sent with it come back in
        // Teams' copy, but aren't in the one shown here.
        let said = |body: &[crate::model::Block]| {
            text::flatten(&body.iter().filter(|b| !matches!(b, crate::model::Block::Image { .. })).cloned().collect::<Vec<_>>())
        };
        self.sent_here.retain(|(c, shown)| {
            if c != id {
                return now - shown.at < 120_000;
            }
            let listed = messages.iter().any(|m| m.author.id == me && m.at >= shown.at - 60_000 && said(&m.body) == said(&shown.body));
            !listed && now - shown.at < 120_000
        });
        for (_, shown) in self.sent_here.iter().filter(|(c, _)| c == id) {
            messages.push(shown.clone());
        }
    }

    /// The newest conversations whose messages aren't kept (or are older than their
    /// newest message): fetched ahead.
    fn queue_prefetch(&mut self) {
        const AHEAD: usize = 8;
        let Some(d) = self.directory.as_ref() else { return };
        let mut newest: Vec<&Conversation> = d.conversations.iter().filter(|c| c.kind != Kind::Feed && c.last.is_some()).collect();
        newest.sort_by_key(|c| std::cmp::Reverse(c.last.as_ref().map_or(0, |l| l.at)));
        let stale = |c: &Conversation| {
            let last = c.last.as_ref().map_or(0, |l| l.at);
            self.cache.get(&c.id).is_none_or(|m| m.last().is_none_or(|m| m.at < last))
        };
        // Popped from the end: the newest last.
        self.prefetch = newest
            .into_iter()
            .take(AHEAD)
            .filter(|c| stale(c) && Some(c.id.as_str()) != self.open.as_deref())
            .map(|c| c.id.clone())
            .rev()
            .collect();
    }

    /// Forward a message to another conversation (as a quote, saying who wrote it where).
    pub fn forward(&mut self, ctx: &egui::Context, message: &Message, to: &str) {
        let place =
            self.open.as_deref().and_then(|o| self.directory.as_ref()?.conversation(o)).map_or("a chat".to_string(), |c| c.title.clone());
        let outgoing = markdown::Outgoing { html: forwarded_html(message, &place), ..Default::default() };
        let (backend, to) = (self.backend.clone(), to.to_string());
        self.chores.push((Chore::Forward, Load::start(ctx, move || backend.send(&to, &outgoing).map(|()| false))));
    }

    /// The user typed in the composer: the others hear of it, once every few seconds.
    pub fn typed(&mut self) {
        let Some(open) = self.open.clone() else { return };
        if self.draft.trim().is_empty()
            || self.typing_sent.as_ref().is_some_and(|(c, at)| *c == open && at.elapsed() < Duration::from_secs(5))
        {
            return;
        }
        self.typing_sent = Some((open.clone(), Instant::now()));
        let backend = self.backend.clone();
        // Not a chore: nobody needs to hear if it didn't go.
        std::thread::spawn(move || {
            if let Err(e) = backend.typing(&open) {
                log_debug!("telling the others of typing: {e}");
            }
        });
    }

    /// "Maya is typing…" for the open conversation, if anyone is (Teams says so again
    /// every few seconds while they type; a message from them ends it too).
    pub fn typing(&mut self, ctx: &egui::Context) -> Option<String> {
        const LASTS: Duration = Duration::from_secs(6);
        let open = self.open.as_ref()?;
        let who = self.typing.get_mut(open)?;
        who.retain(|(.., at)| at.elapsed() < LASTS);
        let names: Vec<&str> = who.iter().map(|(_, name, _)| name.split_whitespace().next().unwrap_or(name)).collect();
        if names.is_empty() {
            return None;
        }
        ctx.request_repaint_after(Duration::from_secs(1));
        Some(match names.as_slice() {
            [one] => format!("{one} is typing…"),
            [a, b] => format!("{a} and {b} are typing…"),
            [a, rest @ ..] => format!("{a} and {} others are typing…", rest.len()),
            [] => unreachable!(),
        })
    }

    /// Every half-written message, the open conversation's included (not an edit).
    pub fn all_drafts(&self) -> HashMap<String, String> {
        let mut all = self.drafts.clone();
        // While a message is edited, what was being written before it.
        let draft = match (&self.editing, &self.before_edit) {
            (Some((false, _)), Some((false, before))) => before,
            (Some((false, _)), _) => "",
            _ => &self.draft,
        };
        if let Some(open) = &self.open
            && !draft.trim().is_empty()
        {
            all.insert(open.clone(), draft.to_string());
        }
        all
    }

    /// Keep what's half-written in the open conversation for when it's opened again
    /// (not an edit of a message: that's dropped).
    fn keep_draft(&mut self) {
        let Some(open) = self.open.clone() else { return };
        // An edit is dropped; what was being written before it is kept.
        if self.editing.as_ref().is_some_and(|(reply, _)| !reply) {
            self.editing = None;
            self.end_edit(false);
        }
        let draft = std::mem::take(&mut self.draft);
        if draft.trim().is_empty() {
            self.drafts.remove(&open);
        } else {
            self.drafts.insert(open, draft);
        }
    }

    /// Open a conversation; its messages load right away.
    pub fn open(&mut self, id: &str) {
        self.place_in_tab(id, false);
        if self.open.as_deref() == Some(id) {
            return;
        }
        self.keep_draft();
        if let Some(left) = self.open.clone()
            && !self.stepping
        {
            self.back.retain(|b| *b != left);
            self.back.push(left);
            if self.back.len() > HISTORY {
                self.back.remove(0);
            }
            self.forward.clear();
        }
        self.open = Some(id.to_string());
        self.marked = None;
        self.recent.retain(|r| r != id);
        self.recent.insert(0, id.to_string());
        self.recent.truncate(30);
        self.newest = NEWEST;
        // What was fetched before shows at once; the fetch that follows brings it up to date.
        self.messages = self.cache.get(id).cloned().map(|mut m| {
            self.with_sent_here(id, &mut m);
            m
        });
        self.read_by.clear();
        self.read_at = None;
        self.pinned = self.pinned_cache.get(id).cloned().unwrap_or_default();
        self.pinned_load = Load::Idle;
        self.pinned_at = None;
        self.pins_open = false;
        self.older.clear();
        self.older_load = Load::Idle;
        self.not_back = None;
        self.messages_load = Load::Idle;
        self.messages_at = None;
        self.thread = None;
        self.focus = None;
        self.find = None;
        self.side = Side::List;
        self.draft = self.drafts.remove(id).unwrap_or_default();
        self.reply_draft.clear();
        self.quoting = None;
        self.editing = None;
        self.attachments.clear();
        self.new_after = None;
        self.new_scrolled = false;
        self.new_checked = false;
        self.check_new();
    }

    /// Where the open conversation's unread messages start, from the list (once per
    /// opening); it's read from then on.
    fn check_new(&mut self) {
        let Some(id) = self.open.clone() else { return };
        let Some(c) = self.directory.as_ref().and_then(|d| d.conversation(&id)) else { return };
        if !self.new_checked {
            self.new_checked = true;
            self.new_after = c.read_up_to.filter(|_| c.unread);
        }
    }

    /// Activity from its feeds, as one list by time. Posts in channels followed in Teams
    /// (the notifications feed has every one) are left out: they're in their channels.
    /// The feeds' items as Activity shows them; those new since the last time.
    fn took_activity(&mut self, feeds: Vec<(String, Vec<Message>)>) -> Vec<ActivityItem> {
        let before = (self.activity.is_some()).then(|| std::mem::take(&mut self.activity_newest));
        self.activity_newest.clear();
        let mut items = Vec::new();
        let mut new = Vec::new();
        for (feed, messages) in feeds {
            let seen = before.as_ref().map(|b| b.get(&feed).map_or(0, |target| target.id));
            // The directory may already reflect a read in another client.
            let read = self.feed_read_up_to(&feed);
            if let Some(newest) = messages.iter().filter_map(Message::read_target).max_by_key(|target| target.id) {
                self.activity_newest.insert(feed.clone(), newest);
            }
            for m in messages {
                if m.source.as_ref().is_some_and(|s| s.what == "follow") {
                    continue;
                }
                let item = ActivityItem { feed: feed.clone(), message: m };
                if let Some(seen) = seen
                    && let Some((_, id)) = item.position()
                    && id > seen
                    && read.is_none_or(|read| id > read)
                {
                    new.push(item.clone());
                }
                items.push(item);
            }
        }
        items.sort_by_key(|item| item.message.at);
        self.activity = Some(items);
        new.sort_by_key(|item| item.message.at);
        new
    }

    /// New Activity items: a notification each (a click opens Activity). Mentions in
    /// chats aren't, as the chat's own message already was; followed channels' posts
    /// aren't in Activity's items at all (the channels notify themselves).
    fn notify_activity(&mut self, ctx: &egui::Context, new: &[ActivityItem]) {
        if !self.may_notify() || self.viewing_activity(ctx) {
            return;
        }
        let directory = self.directory.as_ref();
        let told_by_chat = |m: &Message| {
            let Some(source) = &m.source else { return false };
            let chat = directory.and_then(|d| d.conversation(&source.conversation));
            source.what.starts_with("mention") && chat.is_some_and(|c| matches!(c.kind, Kind::Chat | Kind::Meeting) && !c.muted)
        };
        let new: Vec<_> = new.iter().filter(|item| item.message.author.id != self.me_id && !told_by_chat(&item.message)).collect();
        let click = |feed: &str| {
            let (tx, feed, ctx) = (self.clicked.0.clone(), feed.to_owned(), ctx.clone());
            move || {
                let _ = tx.send(feed);
                ctx.request_repaint();
            }
        };
        if new.len() > 3 {
            let who: Vec<&str> =
                new.iter().map(|item| item.message.author.name.as_str()).collect::<std::collections::BTreeSet<_>>().into_iter().collect();
            let items: Vec<_> = new.iter().filter_map(|item| item.position()).collect();
            let title = format!("{} new in Activity", items.len());
            self.chat_notifications.show_activity(&items, &title, None, &who.join(", "), click(&new[0].feed));
            return;
        }
        for item in new {
            let Some(position) = item.position() else { continue };
            let m = &item.message;
            let source = m.source.as_ref();
            let verb = source.map_or("", |s| s.verb());
            let title = if verb.is_empty() { m.author.name.clone() } else { format!("{} {verb}", m.author.name) };
            let place = source.map(|s| s.title.as_str()).filter(|t| !t.is_empty());
            let body: String = crate::model::text::said(&m.body).chars().take(160).collect();
            let body = self.told(body, false);
            self.chat_notifications.show_activity(&[position], &title, place, &body, click(&item.feed));
        }
    }

    fn viewing_activity(&self, ctx: &egui::Context) -> bool {
        self.section == Section::Activity && ctx.input(|i| i.viewport().focused.unwrap_or(true))
    }

    /// Up to which item a feed has been read.
    fn feed_read_up_to(&self, feed: &str) -> Option<i64> {
        self.directory.as_ref().and_then(|d| d.conversation(feed)).and_then(|c| c.read_up_to)
    }

    /// Whether an item is after what its feed had been read up to (`then`: when Activity
    /// was opened, else now).
    fn after_read(&self, item: &ActivityItem, then: Option<&HashMap<String, i64>>) -> bool {
        let Some((feed, id)) = item.position() else { return false };
        let read = then.and_then(|positions| positions.get(feed).copied()).or_else(|| self.feed_read_up_to(feed));
        read.is_some_and(|read| id > read)
    }

    /// How many activity items came after what was last read (before the feeds are
    /// loaded, 1 for each that has anything new).
    pub fn activity_unread(&self) -> usize {
        let Some(directory) = self.directory.as_ref() else { return 0 };
        match &self.activity {
            Some(items) => items.iter().filter(|m| self.after_read(m, None)).count(),
            None => directory.activity_feeds().iter().filter(|c| c.unread).count(),
        }
    }

    /// Whether an activity item is new: after what was read when Activity was opened.
    pub fn activity_is_new(&self, item: &ActivityItem) -> bool {
        self.after_read(item, self.activity_new_after.as_ref())
    }

    /// With Activity shown, mark its feeds read up to their newest items (as Teams does
    /// when its bell is opened); the items that were new stay marked while it's shown.
    fn read_activity(&mut self, ctx: &egui::Context) {
        if self.section != Section::Activity {
            self.activity_new_after = None;
            return;
        }
        // The unread count can be zero for a feed without a read position yet.
        if !self.viewing_activity(ctx) || self.activity.as_ref().is_none_or(Vec::is_empty) {
            return;
        }
        let Some(directory) = self.directory.as_ref() else { return };
        let feeds: Vec<_> = self
            .activity_newest
            .iter()
            .filter(|(id, newest)| directory.conversation(id).is_some_and(|feed| feed.read_up_to.is_none_or(|read| read < newest.id)))
            .map(|(id, newest)| (id.clone(), newest.clone()))
            .collect();
        if !feeds.is_empty() && self.activity_new_after.is_none() {
            let then = self.activity_newest.keys().filter_map(|f| Some((f.clone(), self.feed_read_up_to(f)?))).collect();
            self.activity_new_after = Some(then);
        }
        for (id, newest) in feeds {
            self.set_read_position(ctx, &id, newest);
        }
    }

    /// Fetch everything again now.
    pub fn refresh(&mut self) {
        self.directory_at = None;
        self.meetings_at = None;
        self.messages_at = None;
        self.activity_at = None;
        self.presence_at = None;
    }
}

/// The Teams markup of a quoted message, put above the reply.
fn quote_html(m: &Message) -> String {
    let esc = |s: &str| s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
    let preview: String = text::said(&m.body).chars().take(240).collect();
    format!(
        "<blockquote itemscope=\"\" itemtype=\"http://schema.skype.com/Reply\" itemid=\"{id}\"><strong itemprop=\"mri\" itemid=\"{mri}\">{name}</strong><span itemprop=\"time\" itemid=\"{id}\"></span><p itemprop=\"preview\">{preview}</p></blockquote>",
        id = m.id,
        mri = esc(&m.author.id),
        name = esc(&m.author.name),
        preview = esc(&preview),
    )
}

/// A message forwarded: who wrote it and where, then all of it, as a quote.
fn forwarded_html(m: &Message, place: &str) -> String {
    let esc = |s: &str| s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
    let body = markdown::to_html_with(&text::to_markdown(&m.body), &[], &[]).html;
    format!("<p><i>Forwarded from {name} in {place}</i></p><blockquote>{body}</blockquote>", name = esc(&m.author.name), place = esc(place),)
}

/// Who a one-to-one chat is with.
/// How many conversations back the history goes.
const HISTORY: usize = 50;

/// Chats started here that the service doesn't list yet, at the top of `d`'s.
fn keep_started(d: &mut Directory, started: &[Conversation]) {
    for c in started.iter().rev() {
        if d.conversation(&c.id).is_none() {
            d.conversations.insert(0, c.clone());
        }
    }
}

fn person(c: &Conversation) -> Option<&str> {
    match c.members.as_slice() {
        [one] if c.kind == Kind::Chat => Some(one.id.as_str()),
        _ => None,
    }
}

/// A fetched picture copied, or saved where the user picks (nothing if they don't).
fn picture_done(what: PictureAction, bytes: &[u8]) -> Result<(), Error> {
    let failed = |e: String| Error::Service(e);
    match what {
        PictureAction::Copy => {
            let image = super::pictures::decode(bytes).ok_or_else(|| failed("It isn't a picture drift can read.".into()))?;
            let rgba: Vec<u8> = image.pixels.iter().flat_map(|c| c.to_srgba_unmultiplied()).collect();
            let data = arboard::ImageData { width: image.size[0], height: image.size[1], bytes: rgba.into() };
            arboard::Clipboard::new().and_then(|mut c| c.set_image(data)).map_err(|e| failed(e.to_string()))
        }
        PictureAction::Save => {
            let ending = match super::pictures::image_info(bytes).map(|(_, _, mime)| mime) {
                Some("image/png") => "png",
                Some("image/gif") => "gif",
                _ => "jpg",
            };
            let mut dialog = rfd::FileDialog::new().set_title("Save image").set_file_name(format!("image.{ending}"));
            if let Some(dir) = downloads_folder() {
                dialog = dialog.set_directory(dir);
            }
            let Some(to) = dialog.save_file() else { return Ok(()) };
            std::fs::write(&to, bytes).map_err(|e| failed(e.to_string()))?;
            reveal(&to);
            Ok(())
        }
    }
}

/// The user's Downloads folder, if there is one.
pub fn downloads_folder() -> Option<std::path::PathBuf> {
    std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
        .map(|home| std::path::PathBuf::from(home).join("Downloads"))
        .filter(|d| d.is_dir())
}

/// Show a saved file in the file manager (its folder, elsewhere than macOS).
fn reveal(path: &std::path::Path) {
    let shown = if cfg!(target_os = "macos") {
        std::process::Command::new("open").arg("-R").arg(path).spawn()
    } else {
        let folder = path.parent().unwrap_or(path);
        let opener = if cfg!(windows) { "explorer" } else { "xdg-open" };
        std::process::Command::new(opener).arg(folder).spawn()
    };
    if let Err(e) = shown {
        log_warn!("showing a download: {e}");
    }
}

/// Teams on the web, where a caller is called back (drift doesn't take calls itself).
const TEAMS_WEB: &str = "https://teams.microsoft.com/";

/// The link that has Teams on the web call `address` (a sign-in address, as Teams'
/// call links take); Teams on the web itself without one.
fn call_back_link(address: Option<&str>) -> String {
    match address.filter(|a| a.contains('@')) {
        Some(address) => url::Url::parse_with_params("https://teams.microsoft.com/l/call/0/0", [("users", address)])
            .map_or_else(|_| TEAMS_WEB.to_string(), String::from),
        None => TEAMS_WEB.to_string(),
    }
}

/// How long before a meeting it's reminded of, and how long after its start still.
const REMIND_BEFORE: i64 = 60_000;
const REMIND_AFTER: i64 = 5 * 60_000;

/// A meeting as reminded of: by id and start, so a meeting moved is reminded of again.
fn reminder_key(m: &Meeting) -> String {
    format!("{}@{}", m.id, m.start)
}

/// The meetings to remind of now (not cancelled, not declined, not yet reminded),
/// and when the next one is due.
fn reminders<'a>(meetings: &'a [Meeting], now: i64, reminded: &HashSet<String>) -> (Vec<&'a Meeting>, Option<i64>) {
    let mut due = Vec::new();
    let mut next: Option<i64> = None;
    for m in meetings.iter().filter(|m| !m.cancelled && m.response != "Decline") {
        let from = m.start - REMIND_BEFORE;
        if now < from {
            next = Some(next.map_or(from, |n| n.min(from)));
        } else if now <= m.start + REMIND_AFTER && !reminded.contains(&reminder_key(m)) {
            due.push(m);
        }
    }
    (due, next)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn workspace(open: &str) -> Workspace {
        let ctx = egui::Context::default();
        let mut ws = Workspace::new(&ctx, Arc::new(crate::demo::Demo), Some(open.to_string()));
        ws.messages = Some(crate::demo::Demo.messages(open).unwrap());
        ws
    }

    #[test]
    fn goes_back_and_forward_through_what_was_open() {
        let mut ws = workspace("19:a");
        ws.open("19:b");
        ws.open("19:c");
        ws.go(false);
        assert_eq!(ws.open.as_deref(), Some("19:b"));
        ws.go(false);
        assert_eq!(ws.open.as_deref(), Some("19:a"));
        assert!(ws.back.is_empty());
        ws.go(true);
        assert_eq!(ws.open.as_deref(), Some("19:b"));
        // Somewhere new drops what was ahead.
        ws.open("19:d");
        assert!(ws.forward.is_empty());
        ws.go(false);
        assert_eq!(ws.open.as_deref(), Some("19:b"));
    }

    #[test]
    fn tabs_open_close_and_step() {
        let mut ws = workspace("19:a");
        // A click puts it in the open tab; a double click on it gives it its own and
        // puts back what was there.
        ws.open("19:b");
        assert_eq!(ws.chat_tabs, ["19:b"]);
        ws.open_in_tab("19:b");
        assert_eq!(ws.chat_tabs, ["19:a", "19:b"]);
        // ⌘-click: a new tab after the open one.
        ws.open("19:a");
        ws.open_in_tab("19:c");
        assert_eq!(ws.chat_tabs, ["19:a", "19:c", "19:b"]);
        assert_eq!(ws.open.as_deref(), Some("19:c"));
        // One already in a tab is switched to.
        ws.open("19:b");
        assert_eq!(ws.chat_tabs.len(), 3);
        ws.step_tab(1);
        assert_eq!(ws.open.as_deref(), Some("19:a"));
        ws.step_tab(-1);
        assert_eq!(ws.open.as_deref(), Some("19:b"));
        // Closing the open one opens the one beside it; the last stays.
        ws.close_tab("19:b");
        assert_eq!((ws.chat_tabs.clone(), ws.open.as_deref()), (vec!["19:a".to_string(), "19:c".into()], Some("19:c")));
        ws.close_tab("19:a");
        ws.close_tab("19:c");
        assert_eq!(ws.chat_tabs, ["19:c"]);
    }

    fn outbox(conversation: &str, text: &str) -> Outbox {
        Outbox { conversation: conversation.into(), reply: false, text: text.into(), attachments: Vec::new(), quoting: None, editing: None }
    }

    #[test]
    fn messages_fetched_further_back_stay_before_the_newest() {
        let mut ws = workspace("19:maya");
        let newest = ws.messages.clone().unwrap();
        let first = newest[0].clone();
        let mut old = first.clone();
        old.id = "1".into();
        old.at = first.at - 86_400_000;
        // One among the newest that's since been deleted: not brought back.
        let mut deleted = first.clone();
        deleted.id = "2".into();
        deleted.at = first.at + 1;
        ws.older = vec![old, deleted, first.clone()];
        let mut messages = newest.clone();
        ws.with_older(&mut messages);
        assert_eq!(messages.len(), newest.len() + 1);
        assert_eq!(messages[0].id, "1");
        // Shown: focused, and laid out back to it.
        let len = messages.len();
        ws.messages = Some(messages);
        assert!(ws.show_pinned("1"));
        assert_eq!(ws.focus.as_deref(), Some("1"));
        assert!(ws.newest >= len);
    }

    #[test]
    fn a_message_that_failed_goes_back_where_it_was_written() {
        let mut ws = workspace("19:maya");
        ws.put_back(outbox("19:maya", "see you at 1"), "HTTP 503".into());
        assert_eq!(ws.draft, "see you at 1");
        assert!(ws.unsent.as_ref().is_some_and(|(c, reply, why)| c == "19:maya" && !reply && why == "HTTP 503"));
    }

    #[test]
    fn a_failed_message_from_elsewhere_becomes_that_conversations_draft() {
        let mut ws = workspace("19:maya");
        ws.draft = "typing here".into();
        ws.put_back(outbox("19:tomas", "rebased"), "offline".into());
        assert_eq!(ws.draft, "typing here");
        assert_eq!(ws.drafts.get("19:tomas").map(String::as_str), Some("rebased"));
    }

    #[test]
    fn editing_a_message_keeps_what_was_being_written() {
        let mut ws = workspace("19:maya");
        ws.draft = "half a thought".into();
        let mine = ws.messages.iter().flatten().find(|m| m.author.id == crate::demo::ME).unwrap().clone();
        ws.edit(&mine, false);
        assert_ne!(ws.draft, "half a thought");
        assert_eq!(ws.all_drafts().get("19:maya").map(String::as_str), Some("half a thought"));
        ws.cancel_compose(false);
        assert_eq!(ws.draft, "half a thought");
        assert!(ws.editing.is_none());
    }

    #[test]
    fn a_deleted_message_comes_back_on_undo() {
        let mut ws = workspace("19:maya");
        let ctx = egui::Context::default();
        let before: Vec<String> = ws.messages.iter().flatten().map(|m| m.id.clone()).collect();
        ws.delete(&ctx, "3004");
        assert!(!ws.messages.iter().flatten().any(|m| m.id == "3004"));
        ws.undo_delete();
        assert_eq!(ws.messages.iter().flatten().map(|m| m.id.clone()).collect::<Vec<_>>(), before);
        assert!(ws.pending_delete.is_none());
    }

    #[test]
    fn meetings_are_reminded_of_once_a_minute_before() {
        let meeting = |id: &str, start: i64| Meeting {
            id: id.into(),
            subject: "Stand-up".into(),
            start,
            end: start + 900_000,
            organizer: String::new(),
            location: String::new(),
            join_url: None,
            chat: None,
            cancelled: false,
            response: "Accept".into(),
        };
        let start = 10_000_000;
        let none = HashSet::new();
        let ids = |(due, _): (Vec<&Meeting>, Option<i64>)| due.iter().map(|m| m.id.clone()).collect::<Vec<_>>();
        let m = [meeting("a", start)];
        assert!(ids(reminders(&m, start - 61_000, &none)).is_empty());
        assert_eq!(reminders(&m, start - 61_000, &none).1, Some(start - 60_000));
        assert_eq!(ids(reminders(&m, start - 59_000, &none)), ["a"]);
        assert_eq!(ids(reminders(&m, start + 299_000, &none)), ["a"]);
        assert!(ids(reminders(&m, start + 301_000, &none)).is_empty());
        let once = HashSet::from([reminder_key(&m[0])]);
        assert!(ids(reminders(&m, start - 30_000, &once)).is_empty());
        // Moved: reminded again.
        let moved = [meeting("a", start + 3_600_000)];
        assert_eq!(ids(reminders(&moved, start + 3_600_000 - 30_000, &once)), ["a"]);
        let declined = [Meeting { response: "Decline".into(), ..meeting("b", start) }];
        let cancelled = [Meeting { cancelled: true, ..meeting("c", start) }];
        assert!(ids(reminders(&declined, start, &none)).is_empty() && ids(reminders(&cancelled, start, &none)).is_empty());
    }

    #[test]
    fn new_messages_notify_only_when_they_should() {
        let mut ws = workspace("19:maya");
        ws.notifications = true;
        ws.me = "Alex Morgan".into();
        ws.me_id = crate::demo::ME.into();
        let ctx = egui::Context::default();
        let mut directory = crate::demo::Demo.directory().unwrap();
        // The first list only says what's been seen.
        ws.notify_new(&ctx, &directory);
        assert!(ws.toasts.conversations().is_empty());
        let newer = |d: &mut Directory, id: &str, author: &str, author_id: &str| {
            let c = d.conversations.iter_mut().find(|c| c.id == id).unwrap();
            let last = c.last.as_mut().unwrap();
            (last.at, last.author, last.author_id) = (last.at + 60_000, author.into(), author_id.into());
        };
        newer(&mut directory, "19:release", "Priya Nair", "8:orgid:priya"); // someone else: yes
        newer(&mut directory, "19:tomas", "Alex Morgan", crate::demo::ME); // the user's own: no
        newer(&mut directory, "19:maya", "Maya Lindqvist", "8:orgid:maya"); // on screen, in front: no
        let muted = directory.conversations.iter().find(|c| c.muted).map(|c| c.id.clone()).unwrap();
        newer(&mut directory, &muted, "Jonas Weber", "8:orgid:jonas"); // muted: no
        // A namesake of the user is someone else.
        newer(&mut directory, "19:priya", "Alex Morgan", "8:orgid:other-alex");
        ws.notify_new(&ctx, &directory);
        assert_eq!(ws.toasts.conversations(), ["19:release", "19:priya"]);
    }

    #[test]
    fn followed_channels_notify_as_set_in_teams() {
        let mut ws = workspace("19:maya");
        ws.notifications = true;
        ws.me_id = crate::demo::ME.into();
        let ctx = egui::Context::default();
        let mut directory = crate::demo::Demo.directory().unwrap();
        let set = |d: &mut Directory, id: &str, follow: Follow| {
            d.teams.iter_mut().flat_map(|t| t.channels.iter_mut()).find(|c| c.id == id).unwrap().follow = follow;
        };
        set(&mut directory, "19:alerts@thread.tacv2", Follow::Posts);
        set(&mut directory, "19:nightly@thread.tacv2", Follow::Posts);
        ws.notify_new(&ctx, &directory);
        let newer = |d: &mut Directory, id: &str, reply: bool| {
            let last = d.conversations.iter_mut().find(|c| c.id == id).unwrap().last.as_mut().unwrap();
            (last.at, last.author_id, last.reply) = (last.at + 60_000, "28:bot".into(), reply);
        };
        newer(&mut directory, "19:alerts@thread.tacv2", false); // a post, posts followed: yes
        newer(&mut directory, "19:nightly@thread.tacv2", true); // a reply, only posts followed: no
        newer(&mut directory, "19:design@thread.tacv2", false); // not followed: no
        ws.notify_new(&ctx, &directory);
        assert_eq!(ws.toasts.conversations(), ["19:alerts@thread.tacv2"]);
    }

    #[test]
    fn what_comes_in_while_elsewhere_stays_unread() {
        let mut ws = workspace("19:maya");
        ws.directory = Some(crate::demo::Demo.directory().unwrap());
        let in_front = |focused: bool| {
            let ctx = egui::Context::default();
            let mut raw = egui::RawInput::default();
            raw.viewports.entry(egui::ViewportId::ROOT).or_default().focused = Some(focused);
            ctx.begin_pass(raw);
            ctx
        };
        ws.mark_read(&in_front(false));
        assert!(ws.marked.is_none());
        ws.mark_read(&in_front(true));
        assert!(ws.marked.as_ref().is_some_and(|(c, _)| c == "19:maya"));
    }

    #[test]
    fn a_stale_directory_cannot_undo_a_read_or_hide_a_new_message() {
        let id = "19:maya";
        let mut ws = workspace(id);
        let mut stale = crate::demo::Demo.directory().unwrap();
        stale.conversations.retain(|c| c.id == id);
        stale.conversations[0].read_at = Some(100);
        ws.directory = Some(stale.clone());
        ws.check_new();
        assert_eq!(ws.new_after, Some(3002));
        assert_eq!(ws.badge_count(ws.directory.as_ref().unwrap()), 1);

        let messages = ws.messages.as_mut().unwrap();
        let last = messages.last().unwrap().clone();
        let last_id = last.id.parse::<i64>().unwrap();
        messages.push(Message { id: "9000".into(), sending: true, ..last.clone() });
        messages.push(Message { id: "sending-123".into(), sending: false, ..last });

        let ctx = egui::Context::default();
        ctx.begin_pass(egui::RawInput::default());
        ws.mark_read(&ctx);
        let (position, load) = ws.read_updates.get_mut(id).unwrap().writing.as_mut().unwrap();
        assert_eq!(position.up_to, last_id);
        let (tx, rx) = std::sync::mpsc::channel();
        tx.send(Ok(())).unwrap();
        *load = Load::Running(rx);
        let (tx, rx) = std::sync::mpsc::channel();
        tx.send(Ok((stale.clone(), ws.me.clone(), ws.me_id.clone()))).unwrap();
        ws.directory_load = Load::Running(rx);
        ws.notifications = false;
        ws.tick(&ctx);
        assert_eq!(ws.badge_count(ws.directory.as_ref().unwrap()), 0);
        assert_eq!(ws.directory.as_ref().unwrap().conversations[0].read_up_to, Some(last_id));

        let mut newer = stale;
        newer.conversations[0].last_message.as_mut().unwrap().id = last_id + 1;
        ws.reconcile_read_positions(&mut newer);
        assert_eq!(ws.badge_count(&newer), 1);
    }

    #[test]
    fn a_queued_mark_unread_wins_over_a_read_already_in_flight() {
        let id = "19:maya";
        let mut ws = workspace(id);
        ws.directory = Some(crate::demo::Demo.directory().unwrap());
        let ctx = egui::Context::default();
        ctx.begin_pass(egui::RawInput::default());
        ws.mark_read(&ctx);
        let mut stale_read = ws.directory.clone().unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        ws.read_updates.get_mut(id).unwrap().writing.as_mut().unwrap().1 = Load::Running(rx);

        ws.unread_from(&ctx, "3007");
        let update = &ws.read_updates[id];
        assert_eq!(update.writing.as_ref().unwrap().0.up_to, 3010);
        assert_eq!(update.queued.as_ref().unwrap().0.up_to, 3006);
        tx.send(Ok(())).unwrap();
        assert!(ws.collect_read_updates(&ctx).is_none());
        ws.reconcile_read_positions(&mut stale_read);
        let c = stale_read.conversation(id).unwrap();
        assert!(c.unread);
        assert_eq!(c.read_up_to, Some(3006));
    }

    #[test]
    fn the_dock_counts_unread_chats_and_followed_channels() {
        let ws = workspace("19:maya");
        let mut d = crate::demo::Demo.directory().unwrap();
        for c in &mut d.conversations {
            c.unread = false;
        }
        let set = |d: &mut Directory, id: &str, unread: bool, follow: Follow| {
            d.conversations.iter_mut().find(|c| c.id == id).unwrap().unread = unread;
            if let Some(c) = d.teams.iter_mut().flat_map(|t| t.channels.iter_mut()).find(|c| c.id == id) {
                c.follow = follow;
            }
        };
        set(&mut d, "19:maya", true, Follow::Nothing);
        set(&mut d, "19:alerts@thread.tacv2", true, Follow::Posts); // followed: counts
        set(&mut d, "19:design@thread.tacv2", true, Follow::Nothing); // not followed: doesn't
        assert_eq!(ws.badge_count(&d), 2);
    }

    #[test]
    fn a_private_reply_goes_to_the_one_on_one_chat_quoting_the_message() {
        let mut ws = workspace(crate::demo::OPEN);
        ws.directory = Some(crate::demo::Demo.directory().unwrap());
        assert_eq!(ws.private_chats().get("8:orgid:maya").map(String::as_str), Some("19:maya"));
        let mut m = ws.messages.iter().flatten().next().unwrap().clone();
        m.author.id = "8:orgid:maya".into();
        ws.reply_privately(m.clone());
        assert_eq!(ws.open.as_deref(), Some("19:maya"));
        assert_eq!(ws.quoting.as_ref().map(|(reply, q)| (*reply, q.id.clone())), Some((false, m.id.clone())));
        // Nobody to reply to: nothing changes.
        m.author.id = "8:orgid:nobody".into();
        ws.reply_privately(m);
        assert_eq!(ws.open.as_deref(), Some("19:maya"));
    }

    #[test]
    fn forwards_say_who_wrote_it_where() {
        let ws = workspace("19:maya");
        let m = ws.messages.iter().flatten().find(|m| m.id == "3006").unwrap();
        let html = forwarded_html(m, "Maya <& co>");
        assert!(html.starts_with("<p><i>Forwarded from Alex Morgan in Maya &lt;&amp; co&gt;</i></p><blockquote>"));
        assert!(html.contains("<b>release cut at 15:00</b>"));
    }

    #[test]
    fn a_sent_message_shows_at_once_until_teams_lists_it() {
        let mut ws = workspace("19:maya");
        ws.me_id = crate::demo::ME.into();
        ws.me = "Alex Morgan".into();
        ws.draft = "on my way".into();
        ws.send(&egui::Context::default(), false);
        let last = ws.messages.as_ref().unwrap().last().unwrap().clone();
        assert!(last.sending && text::flatten(&last.body) == "on my way");
        // A fetch from before it went: it stays at the bottom.
        let mut before = crate::demo::Demo.messages("19:maya").unwrap();
        ws.with_sent_here("19:maya", &mut before);
        assert!(before.last().unwrap().sending);
        // Teams lists it: the one shown goes.
        let mut after = crate::demo::Demo.messages("19:maya").unwrap();
        after.push(Message { id: "9999".into(), sending: false, at: last.at + 500, ..last.clone() });
        ws.with_sent_here("19:maya", &mut after);
        assert!(!after.iter().any(|m| m.sending));
        assert!(ws.sent_here.is_empty());
        // Sent with a picture: Teams' copy has the picture too, and is the same message.
        ws.draft = "a picture of it".into();
        ws.send(&egui::Context::default(), false);
        let last = ws.messages.as_ref().unwrap().last().unwrap().clone();
        let mut listed = crate::demo::Demo.messages("19:maya").unwrap();
        let mut body = vec![crate::model::Block::Image { url: "https://example.com/a.png".into(), size: None }];
        body.extend(last.body.clone());
        listed.push(Message { id: "10000".into(), sending: false, at: last.at + 500, body, ..last.clone() });
        ws.with_sent_here("19:maya", &mut listed);
        assert!(!listed.iter().any(|m| m.sending));
    }

    #[test]
    fn activity_takes_reactions_from_the_notifications_feed() {
        let mut ws = workspace("19:maya");
        ws.directory = Some(crate::demo::Demo.directory().unwrap());
        let feeds = ws.directory.as_ref().unwrap().activity_feeds().iter().map(|c| c.id.clone()).collect::<Vec<_>>();
        assert_eq!(feeds, ["48:mentions", "48:notifications"]);
        ws.took_activity(feeds.iter().map(|f| (f.clone(), crate::demo::Demo.messages(f).unwrap())).collect());
        let items = ws.activity.clone().unwrap();
        // The followed channel's post is left out; the rest by time.
        let what: Vec<&str> = items.iter().map(|item| item.message.source.as_ref().unwrap().what.as_str()).collect();
        assert_eq!(what, ["mention", "reactionInChat", "reply", "mention"]);
        // Each against its own feed: two new mentions, and the reaction.
        assert_eq!(ws.activity_unread(), 3);
        ws.section = Section::Activity;
        ws.read_activity(&egui::Context::default());
        assert_eq!(ws.activity_unread(), 0);
        assert!(ws.activity_is_new(&items[1]), "still marked while Activity is shown");
        let d = ws.directory.as_ref().unwrap();
        assert_eq!(d.conversation("48:notifications").unwrap().read_up_to, Some(4102));

        let mut stale = crate::demo::Demo.directory().unwrap();
        ws.reconcile_read_positions(&mut stale);
        ws.directory = Some(stale);
        assert_eq!(ws.activity_unread(), 0);
    }

    #[test]
    fn activity_waits_for_focus_and_reads_feeds_without_a_previous_position() {
        let mut ws = workspace("19:maya");
        let feed = "48:notifications";
        let mut directory = crate::demo::Demo.directory().unwrap();
        directory.conversations.iter_mut().find(|c| c.id == feed).unwrap().read_up_to = None;
        ws.directory = Some(directory);
        ws.took_activity(vec![(feed.into(), crate::demo::Demo.messages(feed).unwrap())]);
        ws.section = Section::Activity;
        let background = egui::Context::default();
        let mut input = egui::RawInput::default();
        input.viewports.entry(egui::ViewportId::ROOT).or_default().focused = Some(false);
        background.begin_pass(input);
        ws.read_activity(&background);
        assert_eq!(ws.feed_read_up_to(feed), None);
        assert!(ws.read_updates.is_empty());

        ws.read_activity(&egui::Context::default());
        assert_eq!(ws.feed_read_up_to(feed), Some(4102));
    }

    #[test]
    fn activity_read_elsewhere_does_not_notify_on_a_late_fetch() {
        let mut ws = workspace("19:maya");
        let mut directory = crate::demo::Demo.directory().unwrap();
        directory.conversations.iter_mut().find(|c| c.id == "48:mentions").unwrap().read_up_to = Some(4200);
        ws.directory = Some(directory);
        ws.took_activity(vec![]);

        let mut mention = crate::demo::Demo.messages("48:mentions").unwrap().pop().unwrap();
        let mut reaction = crate::demo::Demo.messages("48:notifications").unwrap().remove(0);
        mention.id = "4200".into();
        reaction.id = "4200".into();
        let new = ws.took_activity(vec![("48:notifications".into(), vec![reaction]), ("48:mentions".into(), vec![mention])]);
        assert_eq!(new.len(), 1);
        assert_eq!(new[0].feed, "48:notifications");
        assert_eq!(ws.activity_unread(), 1);
    }

    #[test]
    fn new_activity_items_are_told_once() {
        let mut ws = workspace("19:maya");
        ws.directory = Some(crate::demo::Demo.directory().unwrap());
        let load = || ["48:mentions", "48:notifications"].map(|f| (f.to_string(), crate::demo::Demo.messages(f).unwrap())).to_vec();
        // The first load only says what's there.
        assert!(ws.took_activity(load()).is_empty());
        assert!(ws.took_activity(load()).is_empty());
        let mut feeds = load();
        let mut reaction = feeds[1].1.iter().find(|m| m.source.as_ref().unwrap().what == "reactionInChat").unwrap().clone();
        reaction.id = "4200".into();
        let mut follow = feeds[1].1.iter().find(|m| m.source.as_ref().unwrap().what == "follow").unwrap().clone();
        follow.id = "4201".into();
        feeds[1].1.extend([reaction, follow]);
        let new = ws.took_activity(feeds);
        assert_eq!(new.iter().filter_map(ActivityItem::position).collect::<Vec<_>>(), [("48:notifications", 4200)]);
    }

    #[test]
    fn pushed_messages_show_without_a_fetch() {
        let mut ws = workspace("19:maya");
        ws.me_id = crate::demo::ME.into();
        let count = ws.messages.as_ref().unwrap().len();
        let mut m = ws.messages.as_ref().unwrap()[0].clone();
        // After the newest (the demo's are at fixed times of today, some maybe still to come).
        let newest = ws.messages.as_ref().unwrap().iter().map(|m| m.at).max().unwrap();
        (m.id, m.at, m.author.id) = ("9001".into(), newest + 1000, "8:orgid:maya".into());
        ws.pushed("19:maya", m.clone());
        assert_eq!(ws.messages.as_ref().unwrap().len(), count + 1);
        assert_eq!(ws.messages.as_ref().unwrap().last().unwrap().id, "9001");
        // The same message changed (an edit): in place.
        m.edited = true;
        ws.pushed("19:maya", m);
        assert_eq!(ws.messages.as_ref().unwrap().len(), count + 1);
        assert!(ws.messages.as_ref().unwrap().last().unwrap().edited);
        // Another conversation's: not here.
        let other = ws.messages.as_ref().unwrap()[1].clone();
        ws.pushed("19:tomas", Message { id: "9002".into(), ..other });
        assert_eq!(ws.messages.as_ref().unwrap().len(), count + 1);
    }

    #[test]
    fn a_conversation_fetched_before_opens_at_once() {
        let mut ws = workspace("19:maya");
        let tomas = crate::demo::Demo.messages("19:tomas").unwrap();
        ws.cache_messages("19:tomas", &tomas);
        ws.open("19:tomas");
        assert_eq!(ws.messages.as_deref(), Some(tomas.as_slice()));
        ws.open("19:release");
        assert!(ws.messages.is_none());
    }

    #[test]
    fn says_who_is_typing() {
        let mut ws = workspace("19:release");
        let ctx = egui::Context::default();
        assert_eq!(ws.typing(&ctx), None);
        let now = Instant::now();
        ws.typing.insert("19:release".into(), vec![("8:orgid:priya".into(), "Priya Nair".into(), now)]);
        assert_eq!(ws.typing(&ctx).as_deref(), Some("Priya is typing…"));
        ws.typing.get_mut("19:release").unwrap().push(("8:orgid:lea".into(), "Lea Novak".into(), now));
        assert_eq!(ws.typing(&ctx).as_deref(), Some("Priya and Lea are typing…"));
        // Said long ago: over.
        ws.typing.insert("19:release".into(), vec![("8:orgid:priya".into(), "Priya Nair".into(), now - Duration::from_secs(10))]);
        assert_eq!(ws.typing(&ctx), None);
    }

    #[test]
    fn moving_between_conversations() {
        let mut ws = workspace("19:maya");
        ws.directory = Some(crate::demo::Demo.directory().unwrap());
        let first = ws.neighbour(1, false);
        assert!(first.is_some_and(|id| id != "19:maya"));
        // From the newest, up goes nowhere.
        ws.open = Some(crate::demo::OPEN.to_string());
        let newest = {
            let mut all: Vec<_> =
                ws.directory.as_ref().unwrap().conversations.iter().filter(|c| c.last.is_some() && c.kind != Kind::Feed).collect();
            all.sort_by_key(|c| std::cmp::Reverse(c.last.as_ref().map_or(0, |l| l.at)));
            all[0].id.clone()
        };
        ws.open = Some(newest);
        assert_eq!(ws.neighbour(-1, false), None);
    }

    #[test]
    fn calls_back_by_address() {
        assert_eq!(
            call_back_link(Some("lea.novak@halcyon.example")),
            "https://teams.microsoft.com/l/call/0/0?users=lea.novak%40halcyon.example"
        );
        assert_eq!(
            call_back_link(Some("o'neil+x@halcyon.example")),
            "https://teams.microsoft.com/l/call/0/0?users=o%27neil%2Bx%40halcyon.example"
        );
        // Not an address (an id, say): Teams on the web as it is.
        assert_eq!(call_back_link(Some("8:orgid:lea")), TEAMS_WEB);
        assert_eq!(call_back_link(None), TEAMS_WEB);
    }
}
