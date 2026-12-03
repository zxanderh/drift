//! The services' JSON as `model` types. Fields are read leniently: the web client's
//! API isn't documented, and what's missing gets a default rather than an error.

use super::http;
use crate::model::event::{Event, What};
use crate::model::{
    Author, Availability, Card, Channel, Conversation, CustomEmoji, File, Follow, Kind, Meeting, Message, Person, Picture, Presence,
    Preview, Profile, Reaction, ReadTarget, SearchHit, Source, Status, Team, text, time,
};
use serde_json::Value;
use std::collections::HashMap;

fn str_of<'a>(v: &'a Value, keys: &[&str]) -> Option<&'a str> {
    keys.iter().find_map(|k| v[*k].as_str()).filter(|s| !s.is_empty())
}

fn client_message_id(m: &Value) -> Option<String> {
    ["clientmessageid", "clientMessageId"].iter().find_map(|key| match &m[*key] {
        Value::String(id) if !id.is_empty() && id.bytes().all(|byte| byte.is_ascii_digit()) => Some(id.clone()),
        Value::Number(id) if id.is_u64() => Some(id.to_string()),
        _ => None,
    })
}

/// Teams and their channels from the aggregator's roster (archived ones left out).
pub fn teams(roster: &Value) -> Vec<Team> {
    let live = |v: &&Value| !v["isArchived"].as_bool().unwrap_or(false);
    let mut teams: Vec<Team> = roster["teams"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(live)
        .filter_map(|t| {
            let id = str_of(t, &["id"])?.to_string();
            let mut channels: Vec<Channel> = t["channels"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(live)
                .filter_map(|c| {
                    let cid = str_of(c, &["id"])?.to_string();
                    let general = c["isGeneral"].as_bool().or(c["isGeneralChannel"].as_bool()).unwrap_or(cid == id);
                    Some(Channel {
                        name: str_of(c, &["displayName"]).unwrap_or(if general { "General" } else { "Channel" }).to_string(),
                        id: cid,
                        general,
                        unread: !c["isMessageRead"].as_bool().unwrap_or(true),
                        // isFavorite on a channel is whether it's shown in its team's list, not a pin.
                        pinned: c["isPinned"].as_bool().unwrap_or(false),
                        muted: c["isMuted"].as_bool().unwrap_or(false),
                        last: preview(&c["lastMessage"]),
                        follow: follow(c),
                    })
                })
                .collect();
            // General first, then favourites, the rest by name.
            channels.sort_by_key(|c| (!c.general, !c.pinned, c.name.to_lowercase()));
            let name = str_of(t, &["displayName"]).unwrap_or("Team").to_string();
            let picture = str_of(&t["teamSiteInformation"], &["groupId"]).map(|group| Picture::Team {
                group: group.to_string(),
                etag: str_of(t, &["pictureETag"]).unwrap_or("").to_string(),
                name: name.clone(),
            });
            Some(Team { name, id, channels, picture })
        })
        .collect();
    teams.sort_by_key(|t| t.name.to_lowercase());
    teams
}

/// The chats from the aggregator's roster: hidden ones left out, newest first.
/// Chats without a title are named by `name_of(member ids)` later.
/// Per-chat extras the chat service doesn't give: who's in it (for naming 1:1s and
/// drawing their pictures), a group's title, whether it's a favourite or muted.
pub struct RosterChat {
    pub members: Vec<String>,
    pub title: String,
    pub favorite: bool,
    pub muted: bool,
}

/// The roster's chats by id (the chat service lists the chats; this names them).
pub fn roster_chats(roster: &Value) -> std::collections::HashMap<String, RosterChat> {
    roster["chats"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|c| {
            let id = str_of(c, &["id"])?.to_string();
            let members = c["members"].as_array().into_iter().flatten().filter_map(|m| m["mri"].as_str().map(str::to_string)).collect();
            let extra = RosterChat {
                members,
                title: str_of(c, &["title"]).unwrap_or("").to_string(),
                favorite: c["isFavorite"].as_bool().unwrap_or(false) || c["isSticky"].as_bool().unwrap_or(false),
                muted: c["isMuted"].as_bool().unwrap_or(false),
            };
            Some((id, extra))
        })
        .collect()
}

/// The chat with oneself, for notes.
pub const NOTES: &str = "48:notes";

/// The chat service's conversation list: what's unread and the newest message, by id.
pub fn conversations(v: &Value) -> Vec<Conversation> {
    v["conversations"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|c| {
            let id = str_of(c, &["id"])?.to_string();
            let props = &c["threadProperties"];
            let cprops = &c["properties"];
            // productThreadType is the clearest signal; fall back to threadType.
            let kind = match props["productThreadType"].as_str() {
                // The chat with oneself (notes), which Teams keeps among its streams.
                _ if id == NOTES => Kind::Chat,
                Some("OneToOneChat" | "Chat") => Kind::Chat,
                Some("Meeting") => Kind::Meeting,
                Some(t) if t.starts_with("Teams") => Kind::Channel,
                Some(t) if t.starts_with("StreamOf") => Kind::Feed,
                _ => match props["threadType"].as_str() {
                    Some("topic" | "space") => Kind::Channel,
                    Some("meeting") => Kind::Meeting,
                    Some(t) if t.starts_with("streamof") => Kind::Feed,
                    _ if id.starts_with("48:") => Kind::Feed,
                    _ => Kind::Chat,
                },
            };
            let last = preview(&c["lastMessage"]);
            let mut horizon = cprops["consumptionhorizon"].as_str().unwrap_or_default().split(';');
            let read_up_to = horizon.next().and_then(|id| id.parse::<i64>().ok());
            let read_at = horizon.next().and_then(|at| at.parse::<i64>().ok());
            let newest = &c["lastMessage"];
            let last_id = newest["id"].as_i64().or_else(|| newest["id"].as_str()?.parse().ok()).filter(|id| *id > 0);
            let last_message = last_id.map(|id| ReadTarget { id, client_id: client_message_id(newest) });
            let unread = matches!((last_id, read_up_to), (Some(l), Some(r)) if l > r);
            // properties come as strings in this view ("true"/"false").
            let flag = |v: &Value, k: &str| v[k].as_str() == Some("true") || v[k].as_bool() == Some(true);
            let join_url = embedded(&props["meetingInfo"])["meetingJoinUrl"]
                .as_str()
                .or(embedded(&cprops["meetingInfo"])["meetingJoinUrl"].as_str())
                .filter(|u| text::safe_link(u))
                .map(str::to_string);
            Some(Conversation {
                id,
                kind,
                title: str_of(props, &["topic"]).unwrap_or("").to_string(),
                last,
                last_message,
                unread,
                read_up_to,
                read_at,
                pinned: flag(cprops, "favorite"),
                muted: cprops["alerts"].as_str().is_some_and(|a| a.eq_ignore_ascii_case("mute")),
                join_url,
                picture: None,
                members: Vec::new(),
                // A message request from someone the user doesn't know: quarantined
                // until it's accepted (often spam). Teams keeps it out of the chat list.
                request: c["memberProperties"]["relationshipState"]["inQuarantine"].as_bool() == Some(true),
            })
        })
        .collect()
}

fn preview(m: &Value) -> Option<Preview> {
    let at = str_of(m, &["composetime", "composeTime", "originalarrivaltime", "originalArrivalTime"]).and_then(time::parse_iso)?;
    let content = str_of(m, &["content"]).unwrap_or("");
    let kind = str_of(m, &["messagetype", "messageType"]).unwrap_or("");
    // Someone added, a new name, a call: said in words, by no one (so it never
    // notifies, nor reads as someone's message), but a meeting started notifies as
    // its starter's.
    if let Some(text) = event(kind, content) {
        let event = event_of(m, kind, content);
        if let Some(Event { what: What::MeetingStarted, by: Some((id, name)), .. }) = &event {
            let author = name.clone().unwrap_or_default();
            return Some(Preview { author, author_id: id.clone(), text: "Started a meeting".into(), at, reply: false, event });
        }
        return Some(Preview { author: String::new(), author_id: String::new(), text, at, reply: false, event });
    }
    let body = if kind.starts_with("RichText") { text::from_html(content) } else { text::plain(content) };
    // A card's markup says little or nothing: what the card says, and its title.
    let mut text = text::said(&body);
    if kind == "RichText/Media_Card" || text.trim().is_empty() {
        let swift = (kind == "RichText/Media_Card").then(|| swift(content)).flatten();
        let summary = swift.as_ref().and_then(|s| s["summary"].as_str()).map(|s| text::flatten(&text::plain(s))).unwrap_or_default();
        let card = swift.as_ref().and_then(|s| card(&s["attachments"])).or_else(|| card(&m["properties"]["cards"]));
        let title = card.map(|c| c.title).unwrap_or_default();
        let said = match (summary.trim(), title.trim()) {
            ("", t) | (t, "") => t.to_string(),
            (s, t) if s == t => s.to_string(),
            (s, t) => format!("{s}: {t}"),
        };
        if !said.is_empty() {
            text = said;
        }
    }
    let author = str_of(m, &["imdisplayname", "imDisplayName"]).unwrap_or("").to_string();
    // `from` is a link ending in the author's id.
    let from = str_of(m, &["from"]).unwrap_or("");
    let author_id = from.rsplit('/').next().unwrap_or(from).to_string();
    // A reply's thread is another message's: its root, or the post its link names.
    let id = str_of(m, &["id"]).unwrap_or("");
    let link_root = str_of(m, &["conversationLink"]).and_then(|l| l.split_once(";messageid=")).map(|(_, r)| r);
    let root = str_of(m, &["rootMessageId"]).or(link_root);
    let reply = !id.is_empty() && root.is_some_and(|r| r != id);
    Some(Preview { author, author_id, text, at, reply, event: None })
}

/// What a membership or conversation event says, without names (the list puts
/// them in from the event, where it knows them); None for messages.
fn event(kind: &str, content: &str) -> Option<String> {
    if !kind.starts_with("ThreadActivity/") {
        return kind.starts_with("Event/Call").then(|| "Meeting".to_string());
    }
    Some(Event::parse(kind, content).map_or_else(|| "Conversation updated".into(), |e| e.told(&HashMap::new(), "", "chat")))
}

/// What in a channel notifies: its notification settings (JSON in a string), or
/// just that it's followed.
fn follow(channel: &Value) -> Follow {
    let settings =
        str_of(channel, &["channelNotificationSettings"]).and_then(|s| serde_json::from_str::<Value>(s).ok()).unwrap_or_default();
    match settings["allNewPosts"].as_str() {
        Some("On") if settings["includeReplies"].as_bool().unwrap_or(false) => Follow::Everything,
        Some("On") => Follow::Posts,
        Some(_) => Follow::Nothing,
        None if channel["isFollowed"].as_bool().unwrap_or(false) => Follow::Posts,
        None => Follow::Nothing,
    }
}

/// A message list from the chat service, oldest first. Control messages, call and
/// membership events and deleted messages are left out.
pub fn messages(v: &Value, me: &str) -> Vec<Message> {
    let mut out: Vec<Message> = v["messages"].as_array().into_iter().flatten().filter_map(|m| message(m, me)).collect();
    out.sort_by_key(|m| (m.at, m.id.parse::<i64>().unwrap_or(0)));
    out
}

/// The ids of the messages pinned in a thread (its `pinnedItems` property, JSON
/// as text, pinned last at the end), the latest pinned first.
pub fn pinned(thread: &Value) -> Vec<String> {
    let items: Vec<Value> = thread["properties"]["pinnedItems"].as_str().and_then(|s| serde_json::from_str(s).ok()).unwrap_or_default();
    items
        .iter()
        .rev()
        .filter(|i| i["itemType"].as_str() == Some("Message"))
        .filter_map(|i| i["itemId"].as_str().map(str::to_string))
        .collect()
}

/// A thread's `pinnedItems` (JSON as text) with `message` taken out, and put in
/// last when `pinned`: shaped like the pins already there, pinned by `me` at `now`.
pub fn repinned(items: &str, message: &str, pinned: bool, me: &str, now: i64) -> String {
    let mut items: Vec<Value> = serde_json::from_str(items).unwrap_or_default();
    let like = items.last().cloned();
    items.retain(|i| i["itemId"].as_str() != Some(message));
    if pinned {
        let mut item = match like {
            Some(Value::Object(mut fields)) => {
                for (key, value) in fields.iter_mut() {
                    let key = key.to_lowercase();
                    if key.contains("time") || key.ends_with("at") {
                        *value = if value.is_string() { Value::String(now.to_string()) } else { Value::from(now) };
                    } else if key.contains("by") || key.contains("user") {
                        *value = Value::String(me.to_string());
                    }
                }
                Value::Object(fields)
            }
            _ => serde_json::json!({ "pinnedBy": me, "pinnedTime": now }),
        };
        item["itemId"] = Value::String(message.to_string());
        item["itemType"] = Value::String("Message".to_string());
        items.push(item);
    }
    Value::Array(items).to_string()
}

/// The event a message is, if it is one; a meeting's start is told as its sender's.
fn event_of(m: &Value, kind: &str, content: &str) -> Option<Event> {
    let mut event = Event::parse(kind, content)?;
    if event.what == What::MeetingStarted && event.by.is_none() {
        let from = str_of(m, &["from"]).unwrap_or("");
        let id = from.rsplit('/').next().unwrap_or(from);
        let name = str_of(m, &["imdisplayname", "imDisplayName"]).filter(|n| !n.trim().is_empty()).map(str::to_string);
        if !id.is_empty() {
            event.by = Some((id.to_string(), name));
        }
    }
    Some(event)
}

pub fn message(m: &Value, me: &str) -> Option<Message> {
    let kind = str_of(m, &["messagetype"])?;
    if let Some(event) = event_of(m, kind, str_of(m, &["content"]).unwrap_or("")) {
        let by = event.by.as_ref().map_or_else(
            || Author { id: String::new(), name: String::new() },
            |(id, name)| Author { id: id.clone(), name: name.clone().unwrap_or_default() },
        );
        return Some(Message {
            id: str_of(m, &["id"])?.to_string(),
            client_id: client_message_id(m),
            root: None,
            author: by,
            at: str_of(m, &["originalarrivaltime", "composetime"]).and_then(time::parse_iso).unwrap_or(0),
            body: Vec::new(),
            card: None,
            files: Vec::new(),
            edited: false,
            reactions: Vec::new(),
            source: None,
            sending: false,
            event: Some(event),
        });
    }
    if !matches!(kind, "Text" | "RichText" | "RichText/Html" | "RichText/Media_Card") || m["properties"]["deletetime"].is_string() {
        return None;
    }
    let id = str_of(m, &["id"])?.to_string();
    let activity = &m["properties"]["activity"];
    let content = str_of(m, &["content"]).unwrap_or("");
    let swift = (kind == "RichText/Media_Card").then(|| swift(content)).flatten();
    let mut body = match &swift {
        // A connector's card: its summary as the text (the rest of the content repeats it).
        Some(card) => text::plain(card["summary"].as_str().unwrap_or("")),
        None if kind == "Text" => text::plain(content),
        None => text::from_html(content),
    };
    if body.is_empty()
        && let Some(preview) = str_of(activity, &["messagePreview"])
    {
        body = text::plain(preview);
    }
    let card = swift
        .as_ref()
        .and_then(|s| card(&s["attachments"]))
        .or_else(|| card(&m["properties"]["cards"]))
        .or_else(|| card(&m["properties"]["attachments"]));
    let files = files(&m["properties"]["files"]);
    if body.is_empty() && card.is_none() && files.is_empty() {
        return None;
    }
    let at = str_of(m, &["originalarrivaltime", "composetime"]).and_then(time::parse_iso).unwrap_or(0);
    // Channel replies name their post (`rootMessageId`, or `…;messageid=<post id>` in the link).
    let root = str_of(m, &["rootMessageId"])
        .map(str::to_string)
        .or_else(|| {
            str_of(m, &["conversationLink", "conversationid"]).and_then(|l| l.rsplit_once(";messageid=").map(|(_, r)| r.to_string()))
        })
        .filter(|r| *r != id);
    let from = str_of(m, &["from"]).unwrap_or("");
    // Activity-feed items are written by the service; who acted is in `activity`.
    let author = match str_of(activity, &["sourceUserId"]) {
        Some(id) => Author { id: id.to_string(), name: str_of(activity, &["sourceUserImDisplayName"]).unwrap_or("Someone").to_string() },
        None => Author {
            id: from.rsplit('/').next().unwrap_or(from).to_string(),
            name: str_of(m, &["imdisplayname", "fromDisplayNameInToken"]).unwrap_or("Someone").to_string(),
        },
    };
    let number = |k: &str| activity[k].as_i64().map(|n| n.to_string()).or_else(|| str_of(activity, &[k]).map(str::to_string));
    let source_message = number("sourceMessageId");
    let source = str_of(activity, &["sourceThreadId"]).map(|conversation| Source {
        conversation: conversation.to_string(),
        root: number("sourceReplyChainId").filter(|r| Some(r) != source_message.as_ref() && r != "0"),
        message: source_message.clone(),
        title: str_of(activity, &["sourceThreadTopic"]).unwrap_or("").to_string(),
        what: str_of(activity, &["activityType"]).unwrap_or("").to_string(),
        detail: str_of(activity, &["activitySubtype"]).unwrap_or("").to_string(),
    });
    Some(Message {
        id,
        client_id: client_message_id(m),
        root,
        author,
        at,
        body,
        card,
        files,
        edited: !m["properties"]["edittime"].is_null() || m["skypeeditedid"].is_string(),
        reactions: reactions(&m["properties"]["emotions"], me),
        source,
        sending: false,
        event: None,
    })
}

/// The card JSON inside a `RichText/Media_Card` message:
/// `<URIObject type="SWIFT.1">…<Swift b64="…"/>…</URIObject>`.
pub fn swift(content: &str) -> Option<Value> {
    let at = content.find("<Swift")?;
    let tag = &content[at..content[at..].find('>').map(|e| at + e)?];
    let start = tag.find("b64=\"")? + 5;
    let b64 = &tag[start..start + tag[start..].find('"')?];
    serde_json::from_slice(&super::auth::base64url(b64)?).ok()
}

/// A JSON value the service may send as JSON text instead.
fn embedded(v: &Value) -> Value {
    match v {
        Value::String(s) => serde_json::from_str(s).unwrap_or(Value::Null),
        v => v.clone(),
    }
}

/// Files shared in a message (`properties.files`): each one's name and its page.
fn files(v: &Value) -> Vec<File> {
    embedded(v)
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|f| {
            let name = str_of(f, &["fileName", "title"])?.to_string();
            let info = &f["fileInfo"];
            let url =
                str_of(info, &["shareUrl", "fileUrl"]).or_else(|| str_of(f, &["objectUrl"])).filter(|u| text::safe_link(u))?.to_string();
            Some(File { name, url })
        })
        .collect()
}

fn reactions(v: &Value, me: &str) -> Vec<Reaction> {
    embedded(v)
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|e| {
            let users = e["users"].as_array()?;
            let mine = users.iter().any(|u| u["mri"].as_str() == Some(me));
            let key = str_of(e, &["key"])?.to_string();
            let who = users.iter().filter_map(|u| u["mri"].as_str().map(str::to_string)).collect();
            (!users.is_empty()).then_some(Reaction { key, count: users.len(), mine, who })
        })
        .collect()
}

/// An adaptive card (or a hero card) reduced to what the UI shows: the emphasised
/// line as the title (a Markdown link in it is the card's link), the other lines,
/// and its facts.
fn card(v: &Value) -> Option<Card> {
    let v = embedded(v);
    if v.is_null() {
        return None;
    }
    let mut found = Found::default();
    walk(&v, &mut found);
    let mut lines: Vec<(String, bool)> = found.lines.into_iter().map(|(l, strong)| (strip_link(&l, &mut found.link), strong)).collect();
    lines.retain(|(l, _)| !l.is_empty());
    let at = lines.iter().position(|(_, strong)| *strong).unwrap_or(0);
    if lines.is_empty() && found.facts.is_empty() {
        return None;
    }
    let title = if lines.is_empty() { String::new() } else { lines.remove(at).0 };
    let detail = lines.into_iter().map(|(l, _)| l).take(2).collect::<Vec<_>>().join(" · ");
    let facts = found.facts.into_iter().map(|(t, v)| (t.trim_end_matches(':').to_string(), strip_link(&v, &mut None))).take(6).collect();
    Some(Card { title, detail, link: found.link, facts })
}

#[derive(Default)]
struct Found {
    /// Text lines, and whether each is emphasised (bold, or a larger size).
    lines: Vec<(String, bool)>,
    facts: Vec<(String, String)>,
    link: Option<String>,
}

fn walk(v: &Value, found: &mut Found) {
    match v {
        Value::Object(o) => {
            let kind = o.get("type").and_then(Value::as_str).unwrap_or("");
            let text = |k: &str| o.get(k).and_then(Value::as_str);
            if found.link.is_none() && kind == "Action.OpenUrl" {
                found.link = text("url").filter(|u| text::safe_link(u)).map(str::to_string);
            }
            if matches!(kind, "TextBlock" | "TextRun") {
                if let Some(t) = text("text") {
                    let strong = text("weight") == Some("bolder") || matches!(text("size"), Some("medium" | "large" | "extraLarge"));
                    found.lines.push((time::card_functions(&text::flatten_keeping_links(&text::from_html(t))), strong));
                }
            } else if let (Some(t), Some(value)) = (text("title"), text("value")) {
                found.facts.push((t.to_string(), time::card_functions(value)));
            } else if let Some(t) = text("title").filter(|_| kind.is_empty()) {
                found.lines.push((t.to_string(), true));
            }
            for (k, child) in o {
                if k != "text" && k != "title" && k != "value" {
                    walk(child, found);
                }
            }
        }
        Value::Array(a) => a.iter().for_each(|c| walk(c, found)),
        Value::String(s) if s.trim_start().starts_with('{') || s.trim_start().starts_with('[') => walk(&embedded(v), found),
        _ => {}
    }
}

/// `[text](url)` as its text; the first url is kept as the link.
fn strip_link(s: &str, link: &mut Option<String>) -> String {
    let mut out = String::new();
    let mut rest = s;
    while let Some(open) = rest.find('[') {
        let Some(close) = rest[open..].find("](").map(|c| open + c) else { break };
        let Some(end) = rest[close + 2..].find(')').map(|e| close + 2 + e) else { break };
        out.push_str(&rest[..open]);
        out.push_str(&rest[open + 1..close]);
        if link.is_none() {
            *link = Some(rest[close + 2..end].to_string()).filter(|u| text::safe_link(u));
        }
        rest = &rest[end + 1..];
    }
    out.push_str(rest);
    out.trim().to_string()
}

/// Each member's read position in a thread: up to which message (its id, a time in
/// ms) they have read.
pub fn read_positions(v: &Value) -> Vec<(String, i64)> {
    v["consumptionhorizons"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|h| {
            let id = str_of(h, &["id"])?.to_string();
            let up_to = str_of(h, &["consumptionhorizon"])?.split(';').next()?.parse::<i64>().ok()?;
            Some((id, up_to))
        })
        .collect()
}

/// The user's status from their presence entry. A status set with an end that has
/// passed no longer counts.
pub fn status(entry: &Value) -> Status {
    let presence = &entry["presence"];
    let forced = &presence["forcedAvailability"];
    let current = forced["expiry"].as_str().and_then(time::parse_iso).is_none_or(|end| end > time::now_ms());
    Status {
        shown: Availability::from_key(str_of(presence, &["availability"]).unwrap_or("")),
        set: str_of(forced, &["availability"]).filter(|_| current).map(Availability::from_key).filter(|a| *a != Availability::Unknown),
    }
}

/// The organisation's emoji from the chat aggregator's custom emoji list (deleted
/// ones left out). `ams` is where their pictures are.
pub fn custom_emoji(v: &Value, ams: &str) -> Vec<CustomEmoji> {
    v["categories"]
        .as_array()
        .into_iter()
        .flatten()
        .flat_map(|c| c["emoticons"].as_array().into_iter().flatten())
        .filter(|e| !e["isDeleted"].as_bool().unwrap_or(false))
        .filter_map(|e| {
            let key = str_of(e, &["id"])?.to_string();
            let document = str_of(e, &["documentId"]).or_else(|| key.split_once(';').map(|(_, d)| d))?;
            let name = e["shortcuts"][0].as_str().or_else(|| key.split_once(';').map(|(n, _)| n))?.trim_matches(':').to_string();
            let keywords = e["keywords"].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_lowercase).collect();
            Some(CustomEmoji { src: format!("{ams}/v1/objects/{document}/views/imgt1_anim"), key, name, keywords })
        })
        .collect()
}

/// Each person's presence from a presence answer, by id.
pub fn presences(v: &Value) -> Vec<(String, Presence)> {
    v.as_array()
        .into_iter()
        .flatten()
        .filter_map(|entry| {
            let presence = &entry["presence"];
            let availability = Availability::from_key(str_of(presence, &["availability"]).unwrap_or(""));
            let out_of_office = presence["calendarData"]["isOutOfOffice"].as_bool().unwrap_or(false);
            Some((str_of(entry, &["mri"])?.to_string(), Presence { availability, out_of_office }))
        })
        .collect()
}

/// Meetings from the middle tier's calendar view, earliest first.
pub fn meetings(v: &Value) -> Vec<Meeting> {
    let mut list: Vec<Meeting> = v["value"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|e| {
            let start = str_of(e, &["startTime"]).and_then(time::parse_iso)?;
            let end = str_of(e, &["endTime"]).and_then(time::parse_iso).unwrap_or(start);
            Some(Meeting {
                id: str_of(e, &["objectId", "iCalUID"]).unwrap_or("").to_string(),
                subject: str_of(e, &["subject"]).unwrap_or("(no subject)").to_string(),
                start,
                end,
                organizer: str_of(e, &["organizerName"]).unwrap_or("").to_string(),
                location: str_of(e, &["location"]).unwrap_or("").to_string(),
                join_url: str_of(e, &["skypeTeamsMeetingUrl", "joinOnlineMeetingUrl"]).filter(|u| text::safe_link(u)).map(str::to_string),
                chat: str_of(&e["skypeTeamsDataObject"], &["cid"]).map(str::to_string),
                cancelled: e["isCancelled"].as_bool().unwrap_or(false),
                response: str_of(e, &["myResponseType"]).unwrap_or("").to_string(),
            })
        })
        .collect();
    list.sort_by_key(|m| (m.start, m.end));
    list
}

/// Messages found by Microsoft 365 search.
pub fn search_hits(v: &Value) -> Vec<SearchHit> {
    v["EntitySets"][0]["ResultSets"][0]["Results"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|r| {
            let src = &r["Source"];
            let conversation = str_of(src, &["ClientConversationId", "ClientThreadId"])?.to_string();
            let message = str_of(src, &["InternetMessageId"])?.to_string();
            let at = str_of(src, &["DateTimeSent", "DateTimeReceived", "DateTimeCreated"]).and_then(time::parse_iso).unwrap_or(0);
            let author = str_of(&src["From"]["EmailAddress"], &["Name"]).unwrap_or("").to_string();
            let summary = str_of(r, &["HitHighlightedSummary"]).or(str_of(src, &["Preview"])).unwrap_or("");
            // The summary marks the matches with <c0>…</c0>; the text alone is kept.
            let text = text::flatten(&text::from_html(&summary.replace("<c0>", "").replace("</c0>", "")));
            let place = match (str_of(src, &["TeamName"]), str_of(src, &["ChannelName"])) {
                (Some(team), Some(channel)) => format!("{channel} · {team}"),
                (_, Some(channel)) => channel.to_string(),
                _ => str_of(src, &["Subject", "DisplayTo"]).unwrap_or("").to_string(),
            };
            Some(SearchHit { conversation, message, author, at, text, place })
        })
        .collect()
}

/// Display names by id from the middle tier's profile answer.
pub fn profiles(v: &Value) -> Vec<(String, String)> {
    // Teams for personal use's lookup may answer a bare list.
    let list = v["value"].as_array().filter(|a| !a.is_empty()).or(v["resolvedUsers"].as_array()).or(v.as_array());
    list.into_iter()
        .flatten()
        .filter_map(|p| Some((str_of(p, &["mri"])?.to_string(), str_of(p, &["displayName", "givenName"])?.to_string())))
        .collect()
}

/// `person`'s card from a profile lookup's answer: who they are and their address.
pub fn profile(v: &Value, person: &str) -> Profile {
    let list = v["value"].as_array().filter(|a| !a.is_empty()).or(v["resolvedUsers"].as_array()).or(v.as_array());
    let found = list.into_iter().flatten().find(|p| p["mri"].as_str() == Some(person));
    let s = |keys: &[&str]| found.and_then(|p| str_of(p, keys)).map(|s| s.trim().to_string()).unwrap_or_default();
    Profile {
        id: person.to_string(),
        name: s(&["displayName", "givenName"]),
        title: s(&["jobTitle"]),
        department: s(&["department"]),
        company: s(&["companyName", "tenantName"]),
        email: Some(s(&["email", "userPrincipalName"])).filter(|a| a.contains('@')).unwrap_or_default(),
        ..Default::default()
    }
}

/// How `profile`'s person shows from a presence answer: availability, what they're
/// doing, their status message, and whether (and until when) they're out of
/// office. A message whose end has passed no longer counts.
pub fn presence_details(v: &Value, profile: &mut Profile, now: i64) {
    let Some(entry) = v.as_array().into_iter().flatten().find(|e| e["mri"].as_str() == Some(profile.id.as_str())) else { return };
    let presence = &entry["presence"];
    let calendar = &presence["calendarData"];
    let out_of_office = calendar["isOutOfOffice"].as_bool().unwrap_or(false);
    let availability = Availability::from_key(str_of(presence, &["availability"]).unwrap_or(""));
    profile.presence = Some(Presence { availability, out_of_office });
    profile.activity = activity(str_of(presence, &["activity"]).unwrap_or("")).to_string();
    let end = |note: &Value| note["expiry"].as_str().and_then(time::parse_iso);
    let said = |note: &Value| text::flatten(&text::from_html(note["message"].as_str().unwrap_or(""))).trim().to_string();
    let note = &presence["note"];
    if end(note).is_none_or(|end| end > now) {
        profile.note = said(note);
    }
    if out_of_office {
        let away = &calendar["outOfOfficeNote"];
        profile.away_note = said(away);
        // An end years away is no end: it's on until turned off.
        profile.away_until = end(away).filter(|end| *end > now && *end < now + 400 * 86_400_000);
    }
}

/// What someone's doing, in words, when it says more than their availability.
fn activity(key: &str) -> &'static str {
    match key {
        "InAMeeting" => "In a meeting",
        "InACall" | "InAConferenceCall" => "In a call",
        "Presenting" => "Presenting",
        "Focusing" => "Focusing",
        "OffWork" => "Off work",
        "UrgentInterruptionsOnly" => "Urgent interruptions only",
        _ => "",
    }
}

/// What Graph says of someone, where the profile lookup didn't: phone, office, and
/// the rest when missing.
pub fn graph_profile(v: &Value, profile: &mut Profile) {
    let s = |key: &str| str_of(v, &[key]).map(str::trim).filter(|s| !s.is_empty()).map(str::to_string);
    let fill = |field: &mut String, value: Option<String>| {
        if field.is_empty()
            && let Some(value) = value
        {
            *field = value;
        }
    };
    fill(&mut profile.title, s("jobTitle"));
    fill(&mut profile.department, s("department"));
    fill(&mut profile.company, s("companyName"));
    fill(&mut profile.email, s("mail"));
    fill(&mut profile.office, s("officeLocation"));
    fill(&mut profile.phone, s("mobilePhone").or_else(|| v["businessPhones"][0].as_str().map(str::to_string)));
}

/// The sign-in address of `person` in a profile lookup's answer.
pub fn address(v: &Value, person: &str) -> Option<String> {
    let list = v["value"].as_array().filter(|a| !a.is_empty()).or(v["resolvedUsers"].as_array());
    let found = list.into_iter().flatten().find(|p| p["mri"].as_str() == Some(person))?;
    str_of(found, &["userPrincipalName", "email"]).filter(|a| a.contains('@')).map(str::to_string)
}

/// The people a lookup by address found (in the organisation, or outside it when
/// `outside`), those with an id only.
pub fn found(v: &Value, outside: bool) -> Vec<Person> {
    let list = v["value"].as_array().or(v.as_array());
    list.into_iter()
        .flatten()
        .filter_map(|p| {
            let id = str_of(p, &["mri"])?.to_string();
            let address = str_of(p, &["email", "userPrincipalName", "sipAddress"]).unwrap_or_default().to_string();
            let name = str_of(p, &["displayName", "givenName"]).map_or_else(|| address.clone(), str::to_string);
            let outside = outside.then(|| str_of(p, &["tenantName"]).unwrap_or("Another organisation").to_string());
            Some(Person { id, name, address, outside })
        })
        .collect()
}

/// The thread a new chat is, from where the chat service says it made it.
pub fn made_thread(location: Option<&str>, answer: &Value) -> Option<String> {
    let from_location = location.and_then(|l| l.split("/threads/").nth(1)).map(|t| http::decode(t.split(['?', '/']).next().unwrap_or(t)));
    from_location.or_else(|| str_of(answer, &["id", "threadId"]).map(str::to_string)).filter(|t| t.starts_with("19:"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn finds_people_by_address_in_and_outside_the_organisation() {
        let inside = json!({"type": "x", "value": [{"mri": "8:orgid:a", "displayName": "Ana", "userPrincipalName": "ana@us.example"}]});
        assert_eq!(
            found(&inside, false),
            [Person { id: "8:orgid:a".into(), name: "Ana".into(), address: "ana@us.example".into(), outside: None }]
        );
        let outside = json!([{"mri": "8:orgid:s", "displayName": "Simon", "email": "s@them.example", "tenantName": "Them", "type": "Federated"}, {"displayName": "no id"}]);
        assert_eq!(found(&outside, true)[0].outside.as_deref(), Some("Them"));
        assert_eq!(found(&outside, true).len(), 1);
        assert!(found(&json!({"value": []}), false).is_empty());
    }

    #[test]
    fn reads_where_a_new_chat_was_made() {
        let at = "https://emea.ng.msg.teams.microsoft.com/v1/threads/19%3Aa_b%40unq.gbl.spaces";
        assert_eq!(made_thread(Some(at), &Value::Null).as_deref(), Some("19:a_b@unq.gbl.spaces"));
        assert_eq!(made_thread(Some("https://x/v1/threads/19:c@thread.v2?view=1"), &Value::Null).as_deref(), Some("19:c@thread.v2"));
        assert_eq!(made_thread(None, &json!({"id": "19:d@thread.v2"})).as_deref(), Some("19:d@thread.v2"));
        assert_eq!(made_thread(None, &Value::Null), None);
    }

    #[test]
    fn events_read_as_words_by_no_one() {
        let add = "<addmember><eventtime>1</eventtime><initiator>8:orgid:a</initiator><target>8:orgid:b</target><detailedtargetinfo><id>8:orgid:b</id></detailedtargetinfo></addmember>";
        let p = preview(
            &json!({"messagetype": "ThreadActivity/AddMember", "content": add, "composetime": "2026-10-30T10:42:00Z", "from": "8:orgid:a"}),
        )
        .unwrap();
        assert_eq!((p.text.as_str(), p.author.as_str(), p.author_id.as_str()), ("Someone added Someone to the chat.", "", ""));
        let names = HashMap::from([("8:orgid:a".to_string(), "Ana".to_string()), ("8:orgid:b".to_string(), "Bo".to_string())]);
        assert_eq!(p.event.unwrap().told(&names, "", "chat"), "Ana added Bo to the chat.");
        assert_eq!(event("ThreadActivity/HistoryDisclosedUpdate", "<x/>").as_deref(), Some("Conversation updated"));
        assert_eq!(event("RichText/Html", "<p>hi</p>"), None);
    }

    #[test]
    fn reads_a_sign_in_address() {
        let v = json!({"value": [
            {"mri": "8:orgid:a", "displayName": "Lea Novak", "userPrincipalName": "lea@halcyon.example"},
            {"mri": "8:orgid:b", "displayName": "Jonas Weber", "email": "jonas@halcyon.example"},
            {"mri": "8:orgid:c", "displayName": "Nobody"}]});
        assert_eq!(address(&v, "8:orgid:a").as_deref(), Some("lea@halcyon.example"));
        assert_eq!(address(&v, "8:orgid:b").as_deref(), Some("jonas@halcyon.example"));
        assert_eq!(address(&v, "8:orgid:c"), None);
        assert_eq!(address(&v, "8:orgid:x"), None);
    }

    #[test]
    fn reads_custom_emoji() {
        let v = json!({"categories": [{"id": "customEmoji", "emoticons": [
            {"id": "wave;0-weu-d1-abc", "documentId": "0-weu-d1-abc", "shortcuts": ["wave"], "keywords": ["Hello"], "isDeleted": false},
            {"id": "gone;0-weu-d1-def", "documentId": "0-weu-d1-def", "shortcuts": ["gone"], "isDeleted": true}]}], "continuationToken": "x"});
        let found = custom_emoji(&v, "https://ams.example");
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].key, "wave;0-weu-d1-abc");
        assert_eq!(found[0].name, "wave");
        assert_eq!(found[0].keywords, ["hello"]);
        assert_eq!(found[0].src, "https://ams.example/v1/objects/0-weu-d1-abc/views/imgt1_anim");
    }

    #[test]
    fn reads_status() {
        let set = json!({"presence": {"availability": "Offline", "activity": "OffWork",
            "forcedAvailability": {"availability": "Offline", "activity": "OffWork", "expiry": "9999-12-31T23:59:59.9999999Z"}}});
        assert_eq!(status(&set), Status { shown: Availability::Offline, set: Some(Availability::Offline) });
        let ended =
            json!({"presence": {"availability": "Away", "forcedAvailability": {"availability": "Busy", "expiry": "2020-01-01T00:00:00Z"}}});
        assert_eq!(status(&ended), Status { shown: Availability::Away, set: None });
        assert_eq!(status(&json!({"presence": {"availability": "AvailableIdle"}})).shown, Availability::Available);
        let people = json!([
            {"mri": "8:orgid:a", "presence": {"availability": "Busy", "calendarData": {"isOutOfOffice": true}}},
            {"mri": "8:orgid:b", "presence": {"availability": "PresenceUnknown"}},
        ]);
        assert_eq!(
            presences(&people),
            vec![
                ("8:orgid:a".into(), Presence { availability: Availability::Busy, out_of_office: true }),
                ("8:orgid:b".into(), Presence { availability: Availability::Unknown, out_of_office: false }),
            ]
        );
    }

    const ME: &str = "8:orgid:me";

    #[test]
    fn reads_teams_and_channels() {
        let roster = json!({"teams": [
            {"id": "19:b@thread.tacv2", "displayName": "Side project", "channels": [{"id": "19:b@thread.tacv2", "displayName": "General", "isGeneral": true}]},
            {"id": "19:a@thread.tacv2", "displayName": "Halcyon", "channels": [
                {"id": "19:x@thread.tacv2", "displayName": "PR Reviews"},
                {"id": "19:a@thread.tacv2", "displayName": "General"},
                {"id": "19:old@thread.tacv2", "displayName": "Old", "isArchived": true}]},
            {"id": "19:gone@thread.tacv2", "displayName": "Gone", "isArchived": true}]});
        let teams = teams(&roster);
        assert_eq!(teams.iter().map(|t| t.name.as_str()).collect::<Vec<_>>(), ["Halcyon", "Side project"]);
        assert_eq!(teams[0].channels.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), ["General", "PR Reviews"]);
        assert!(teams[0].channels[0].general);
    }

    #[test]
    fn reads_what_is_pinned_latest_first() {
        let pins = r#"[{"itemId":"1700000000001","itemType":"Message"},{"itemId":"x","itemType":"Other"},{"itemId":"1700000000002","itemType":"Message"}]"#;
        let thread = json!({"properties": {"pinnedItems": pins}});
        assert_eq!(pinned(&thread), ["1700000000002", "1700000000001"]);
        assert!(pinned(&json!({"properties": {}})).is_empty());
        let had = r#"[{"itemId":"1","itemType":"Message","pinnedBy":"8:orgid:a","pinnedTime":5}]"#;
        let both: Vec<Value> = serde_json::from_str(&repinned(had, "2", true, "8:orgid:me", 9)).unwrap();
        assert_eq!(both[1], json!({"itemId": "2", "itemType": "Message", "pinnedBy": "8:orgid:me", "pinnedTime": 9}));
        assert_eq!(repinned(had, "1", false, "8:orgid:me", 9), "[]");
    }

    #[test]
    fn reads_what_a_channel_notifies() {
        let settings = |s: &str| json!({"channelNotificationSettings": s});
        assert_eq!(follow(&settings(r#"{"allNewPosts":"On","includeReplies":true}"#)), Follow::Everything);
        assert_eq!(follow(&settings(r#"{"allNewPosts":"On","includeReplies":false}"#)), Follow::Posts);
        assert_eq!(follow(&settings(r#"{"allNewPosts":"Off"}"#)), Follow::Nothing);
        assert_eq!(follow(&json!({"isFollowed": true})), Follow::Posts);
        assert_eq!(follow(&json!({"channelNotificationSettings": "not json"})), Follow::Nothing);
        // A reply names its thread's post; a post names itself.
        let at = "2026-11-05T09:30:00.000Z";
        let post = json!({"id": "17", "composetime": at, "conversationLink": "https://x/conversations/19:c@thread.tacv2;messageid=17"});
        let reply = json!({"id": "18", "composetime": at, "conversationLink": "https://x/conversations/19:c@thread.tacv2;messageid=17"});
        assert!(!preview(&post).unwrap().reply);
        assert!(preview(&reply).unwrap().reply);
        assert!(preview(&json!({"id": "19", "composetime": at, "rootMessageId": "17"})).unwrap().reply);
    }

    #[test]
    fn roster_names_and_members() {
        let roster = json!({"chats": [
            {"id": "19:a", "title": "Release crew", "isFavorite": true, "members": [{"mri": ME}, {"mri": "8:orgid:maya"}]},
            {"id": "19:b", "isMuted": true, "members": [{"mri": ME}, {"mri": "8:orgid:tom"}]}]});
        let map = roster_chats(&roster);
        assert_eq!(map["19:a"].title, "Release crew");
        assert!(map["19:a"].favorite && map["19:b"].muted);
        assert_eq!(map["19:b"].members, [ME, "8:orgid:tom"]);
    }

    #[test]
    fn classifies_and_tells_unread() {
        let v = json!({"conversations": [
            {"id": "19:x@thread.tacv2", "threadProperties": {"productThreadType": "TeamsStandardChannel", "topic": "PR Reviews"}, "properties": {"consumptionhorizon": "100;100;100", "favorite": "true"}, "lastMessage": {"id": "200", "composetime": "2026-10-30T09:00:00Z"}},
            {"id": "19:y", "threadProperties": {"productThreadType": "OneToOneChat"}, "properties": {"consumptionhorizon": "300;301;900"}, "lastMessage": {"id": "200", "clientmessageid": "18446744073709551616"}},
            {"id": "19:m", "threadProperties": {"productThreadType": "Meeting", "meetingInfo": "{\"meetingJoinUrl\":\"https://teams/x\"}"}},
            {"id": "48:mentions", "threadProperties": {"productThreadType": "StreamOfMentions"}}]});
        let c = conversations(&v);
        assert_eq!((c[0].kind, c[0].unread, c[0].title.as_str(), c[0].pinned), (Kind::Channel, true, "PR Reviews", true));
        assert_eq!((c[1].kind, c[1].unread), (Kind::Chat, false));
        assert_eq!((c[1].read_up_to, c[1].read_at), (Some(300), Some(301)));
        let last = c[1].last_message.as_ref().unwrap();
        assert_eq!((last.id, last.client_id.as_deref()), (200, Some("18446744073709551616")));
        assert_eq!((c[2].kind, c[2].join_url.as_deref()), (Kind::Meeting, Some("https://teams/x")));
        assert_eq!(c[3].kind, Kind::Feed);
    }

    #[test]
    fn reads_messages_oldest_first() {
        let v = json!({"messages": [
            {"id": "3", "clientmessageid": "9876543210000000000", "messagetype": "RichText/Html", "content": "<p>Approved</p>", "imdisplayname": "Alex", "from": "https://x/v1/users/ME/contacts/8:orgid:me",
             "originalarrivaltime": "2026-10-30T10:30:00.000Z", "conversationLink": "https://x/conversations/19:c@thread.tacv2;messageid=1",
             "properties": {"emotions": "[{\"key\":\"like\",\"users\":[{\"mri\":\"8:orgid:me\"},{\"mri\":\"8:orgid:b\"}]}]", "edittime": "1"}},
            {"id": "2", "messagetype": "ThreadActivity/AddMember", "content": "<addmember/>"},
            {"id": "4", "messagetype": "Text", "content": "gone", "properties": {"deletetime": "5"}},
            {"id": "1", "messagetype": "RichText/Html", "content": "<p>Take a look?</p>", "imdisplayname": "Tomás", "from": "8:orgid:t",
             "originalarrivaltime": "2026-10-30T10:05:00.000Z", "conversationLink": "https://x/conversations/19:c@thread.tacv2;messageid=1"}]});
        let m = messages(&v, ME);
        assert_eq!(m.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(), ["1", "3"]);
        assert_eq!(m[1].read_target(), Some(ReadTarget { id: 3, client_id: Some("9876543210000000000".into()) }));
        assert_eq!((m[0].root.as_deref(), m[1].root.as_deref()), (None, Some("1")));
        assert_eq!(m[1].author, Author { id: ME.into(), name: "Alex".into() });
        assert!(m[1].edited);
        assert_eq!((m[1].reactions[0].key.as_str(), m[1].reactions[0].count, m[1].reactions[0].mine), ("like", 2, true));
        assert!(m[1].reactions[0].who.contains(&ME.to_string()));
    }

    #[test]
    fn activity_items_name_who_acted() {
        let v = json!({"messages": [{"id": "9", "messagetype": "RichText/Html", "content": "<p>please take over</p>", "imdisplayname": "",
            "from": "8:orgid:me", "originalarrivaltime": "2026-10-30T10:00:00Z",
            "properties": {"activity": {"sourceUserId": "8:orgid:boris", "sourceUserImDisplayName": "Boris", "sourceThreadId": "19:x",
                "sourceThreadTopic": "[DEV] General", "activityType": "mention"}}}]});
        let m = messages(&v, ME).remove(0);
        assert_eq!(m.author, Author { id: "8:orgid:boris".into(), name: "Boris".into() });
        assert_eq!(
            m.source,
            Some(Source {
                conversation: "19:x".into(),
                message: None,
                root: None,
                title: "[DEV] General".into(),
                what: "mention".into(),
                detail: String::new()
            })
        );
    }

    #[test]
    fn reads_shared_files() {
        let files = json!([{"itemid": "a1", "fileName": "Q3 report.pdf", "objectUrl": "https://org.sharepoint.com/sites/x/Q3%20report.pdf",
            "fileInfo": {"shareUrl": "https://org.sharepoint.com/:b:/s/x/abc", "fileUrl": "https://org.sharepoint.com/sites/x/Q3%20report.pdf"}},
            {"fileName": "notes.txt", "objectUrl": "https://org-my.sharepoint.com/notes.txt"}]);
        let v = json!({"messages": [{"id": "1", "messagetype": "RichText/Html", "content": "", "originalarrivaltime": "2026-10-30T10:42:00Z",
            "imdisplayname": "Lea", "properties": {"files": files.to_string()}}]});
        let m = messages(&v, ME).remove(0);
        assert_eq!(
            m.files,
            [
                File { name: "Q3 report.pdf".into(), url: "https://org.sharepoint.com/:b:/s/x/abc".into() },
                File { name: "notes.txt".into(), url: "https://org-my.sharepoint.com/notes.txt".into() },
            ]
        );
        assert_eq!(m.files[0].kind(), "PDF");
    }

    #[test]
    fn reduces_cards() {
        let cards = json!([{"content": {"type": "AdaptiveCard", "body": [
            {"type": "TextBlock", "text": "Lea created a pull request"},
            {"type": "TextBlock", "text": "10500: manual trigger sends the picked rule again"},
            {"type": "FactSet", "facts": [{"title": "Target branch:", "value": "main"}]}],
            "actions": [{"type": "Action.OpenUrl", "title": "Open", "url": "https://example.com/pr/10500"}]}}]);
        let v = json!({"messages": [{"id": "1", "messagetype": "RichText/Html", "content": "", "originalarrivaltime": "2026-10-30T10:42:00Z",
            "imdisplayname": "Repos", "properties": {"cards": cards.to_string()}}]});
        let card = messages(&v, ME).remove(0).card.unwrap();
        assert_eq!(card.title, "Lea created a pull request");
        assert_eq!(card.detail, "10500: manual trigger sends the picked rule again");
        assert_eq!(card.facts, [("Target branch".to_string(), "main".to_string())]);
        assert_eq!(card.link.as_deref(), Some("https://example.com/pr/10500"));
    }

    #[test]
    fn reads_connector_cards() {
        use crate::model::text::Block;
        let card = json!({"summary": "Lea created a pull request", "attachments": [{"contentType": "application/vnd.microsoft.card.adaptive", "content": {
            "type": "AdaptiveCard", "body": [
                {"type": "ColumnSet", "columns": [{"type": "Column", "items": [{"type": "Image", "url": "https://x/icon.png"}]},
                    {"type": "Column", "items": [
                        {"type": "TextBlock", "size": "medium", "weight": "bolder", "text": "[10499: feat(timelines): pan by dragging](https://dev.example.com/pr/10499)"},
                        {"type": "TextBlock", "size": "small", "isSubtle": true, "text": "Active | pm-ui"}]}]},
                {"type": "Container", "items": [{"type": "FactSet", "facts": [{"title": "Target branch:", "value": "develop"}, {"title": "Source branch:", "value": "feature/pan"}]}]}]}}]});
        let b64 = {
            const A: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
            let bytes = card.to_string().into_bytes();
            bytes
                .chunks(3)
                .map(|c| {
                    let n = (u32::from(c[0]) << 16) | (u32::from(*c.get(1).unwrap_or(&0)) << 8) | u32::from(*c.get(2).unwrap_or(&0));
                    (0..=c.len()).map(|i| A[(n >> (18 - 6 * i) & 63) as usize] as char).collect::<String>()
                })
                .collect::<String>()
        };
        let content = format!(
            "<URIObject type=\"SWIFT.1\"><Title>Lea created a pull request</Title><Swift b64=\"{b64}\"/><Description>Lea created a pull request</Description></URIObject>"
        );
        let v = json!({"messages": [{"id": "1", "messagetype": "RichText/Media_Card", "content": content, "originalarrivaltime": "2026-10-30T10:42:00Z", "imdisplayname": "Azure Repos"}]});
        let m = messages(&v, ME).remove(0);
        assert_eq!(
            m.body,
            vec![Block::Text(
                text::plain("Lea created a pull request")
                    .into_iter()
                    .flat_map(|b| match b {
                        Block::Text(r) => r,
                        _ => vec![],
                    })
                    .collect()
            )]
        );
        let card = m.card.unwrap();
        assert_eq!(card.title, "10499: feat(timelines): pan by dragging");
        assert_eq!(card.link.as_deref(), Some("https://dev.example.com/pr/10499"));
        assert_eq!(card.detail, "Active | pm-ui");
        assert_eq!(card.facts.len(), 2);
        // The list's preview of it says what the card does (macOS shows no notification without text).
        let last = json!({"id": "1", "messagetype": "RichText/Media_Card", "content": content, "composetime": "2026-10-30T10:42:00Z"});
        assert_eq!(preview(&last).unwrap().text, "Lea created a pull request: 10499: feat(timelines): pan by dragging");
    }

    #[test]
    fn reads_read_positions() {
        let v = json!({"consumptionhorizons": [{"id": "8:orgid:maya", "consumptionhorizon": "1793304000000;1793304001000;123"}, {"id": "8:orgid:x"}]});
        assert_eq!(read_positions(&v), [("8:orgid:maya".to_string(), 1_793_304_000_000)]);
    }

    #[test]
    fn reads_the_calendar() {
        let v = json!({"value": [
            {"objectId": "b", "subject": "Release review", "startTime": "2026-10-30T14:00:00Z", "endTime": "2026-10-30T14:30:00Z", "organizerName": "Priya Nair"},
            {"objectId": "a", "subject": "Daily stand-up", "startTime": "2026-10-30T09:00:00Z", "endTime": "2026-10-30T09:15:00Z",
             "skypeTeamsMeetingUrl": "https://teams.microsoft.com/l/meetup-join/x", "skypeTeamsDataObject": {"cid": "19:meeting_x@thread.v2"}, "myResponseType": "Accepted"}]});
        let m = meetings(&v);
        assert_eq!(m.iter().map(|m| m.subject.as_str()).collect::<Vec<_>>(), ["Daily stand-up", "Release review"]);
        assert_eq!(m[0].join_url.as_deref(), Some("https://teams.microsoft.com/l/meetup-join/x"));
        assert_eq!(m[0].chat.as_deref(), Some("19:meeting_x@thread.v2"));
        assert_eq!(m[1].end - m[1].start, 30 * 60 * 1000);
    }

    #[test]
    fn reads_search_hits() {
        let v = json!({"EntitySets": [{"ResultSets": [{"Results": [{"HitHighlightedSummary": "can you check the <c0>release</c0> notes",
            "Source": {"ClientConversationId": "19:x@thread.v2", "InternetMessageId": "1793304000000", "DateTimeSent": "2026-10-29T20:00:00Z",
                "From": {"EmailAddress": {"Name": "Priya Nair"}}, "ChannelName": "General", "TeamName": "Halcyon"}}]}]}]});
        assert_eq!(
            search_hits(&v),
            [SearchHit {
                conversation: "19:x@thread.v2".into(),
                message: "1793304000000".into(),
                author: "Priya Nair".into(),
                at: 1_793_304_000_000,
                text: "can you check the release notes".into(),
                place: "General · Halcyon".into(),
            }]
        );
    }

    #[test]
    fn reads_profiles() {
        let v = json!({"value": [{"mri": "8:orgid:maya", "displayName": "Maya Lindqvist"}, {"mri": "8:orgid:x"}]});
        assert_eq!(profiles(&v), [("8:orgid:maya".to_string(), "Maya Lindqvist".to_string())]);
    }
}
