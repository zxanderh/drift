# drift

**A free and open source, ultra-lightweight desktop client for Microsoft Teams chats
and channels, written in Rust.**

[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)
![Platforms](https://img.shields.io/badge/platforms-macOS%20%7C%20Linux%20%7C%20Windows-lightgrey.svg)

drift is for the way most people actually use Teams: messages with colleagues, a few
channels to keep an eye on, and the odd call. It shows just that, in one calm sidebar,
in a single native process — no browser engine, no helper processes, no idle CPU, and
a fraction of the memory the official app keeps busy doing nothing.

> **Early days.** Messages, live updates and notifications all work across your chats,
> channels and teams. Calls still open in Teams itself.

## Features

- **Sign in with Microsoft:** your work or school account, in a small window with
  Microsoft's own sign-in page (MFA included). The sign-in is kept in the system
  keychain (macOS Keychain, Windows Credential Manager, Secret Service) and renewed
  on its own
- **Personal accounts too** (*Use a personal account* on the sign-in page): Teams for
  personal use with a personal Microsoft account (outlook.com, hotmail.com, live.com,
  or any address signed up as a Microsoft account). Chats, messages,
  pictures and notifications work; teams, the calendar, search, status and files are
  for work and school accounts only for now, and new messages come by polling (Teams
  for personal use doesn't push them)
- **Tabs, not clutter:** Activity, Chats, Teams and Calendar in the top bar, with counts
  of what's unread; the meeting on now (or next today) sits beside them with *Join*
- **Calendar:** your meetings for the next two weeks by day, the one on now marked;
  *Join* opens the meeting straight in Teams on the web, a click on a meeting opens its
  chat
- **One list for what's going on:** chats and channels together, newest first, each
  with its newest message and the time; chips narrow it to unread chats, people or
  meetings, and the search field to a name
- **Chats as bubbles:** others' on the left with their picture, yours on the right;
  runs of messages share one bubble group, with a day pill between days
- **Channels with threads:** posts as bubbles with a link to their thread, which
  opens beside the channel for reading and replying
- **Right-click a message** to react, reply with a quote, reply in its thread, copy
  it or open its link; your own also to edit or delete; click a reaction to add
  yours (or take it back), or react with any emoji (☺ in the bar over a message).
  Reactions and emoji are Teams' own, in colour
- **Choose quick reactions:** select *Customize reaction hotbar…* from a message's
  *More actions* or right-click menu. Pick an emoji for each slot, use *Remove* to
  show fewer reactions, or restore the defaults. *Done* saves the bar's order
- **Write like in Teams:** Markdown (`**bold**`, `*italic*`, `~~strike~~`, `` `code` ``,
  code blocks, lists, `>` quotes, links), `@` to mention a colleague, ↑ in an empty box
  to edit your last message, Esc to cancel a quote or an edit
- **Search:** typing in the search field narrows the list to names, and after a moment
  finds messages too (in all your chats and channels, as Teams' search does), with
  what you typed marked; a click opens that message. ⌘K jumps to it
- **In a conversation:** find in its messages (⌘F): every match marked, the list of
  them beside the conversation, ↑ ↓ (or Enter, Shift+Enter) to go from one to the
  next; see who's in it (or who wrote in a channel) and open your chat with them; pick
  an emoji from Teams' whole set or your organization's own, by category or searched by name (the ones you used lately first); attach pictures (or drop them on the window)
- **Pictures** in messages, and your organization's own emoji in messages and reactions
  (`:name:` sends one)
- **Activity:** who mentioned you or replied, what they wrote and where; a click
  opens that very message, marked (in its thread if it's a reply)
- **Notifications** for new messages in your chats and meeting chats, and for mentions
  and replies (Activity), with a sound of drift's own; a click opens the conversation.
  Channels you pick ("Notify about every post") notify for every post. Muted chats and
  the one on screen stay quiet; the Dock icon shows how many chats are unread. Pause
  them for an hour or until tomorrow from the menu under your picture; sound, message
  text and channel posts in Settings
- **Profiles**: click someone's name or picture (in a message, the people panel, or a one-on-one
  chat's header) for their card: title and department, how they show and what they're doing,
  their status message, out of office and until when (with their automatic reply), email, phone,
  office and manager, and a chat or call with them.
- **Remind me** of a message from its right-click menu: in 20 minutes, an hour, three hours,
  tomorrow morning, next Monday, or a day and time you pick. When it comes due you get a notification that opens the message
  (one due while drift was closed comes when it next starts)
- **Meeting reminders** a minute before each meeting; a click joins it
- **Who has read it:** "Seen by" under your last message, and in group chats the names
  in a message's menu
- **Drafts:** what you leave half-written stays with its conversation, also after a
  restart; a "New messages" line marks where unread messages start
- **Files** shared in messages, opened in the browser; links in pasted text are kept,
  and a pasted screenshot is attached
- **Your status:** available, busy, do not disturb, be right back, appear away or
  appear offline, from the menu under your picture; a dot on the avatar of everyone
  you chat with shows theirs (out of office too)
- **Live:** new messages arrive as they're sent, pushed by Teams
- **Quick switcher (⌘T)** to jump to any chat, channel or tab; ⌘1–⌘4 for the tabs;
  ⌥↑ ⌥↓ for the previous or next conversation (with ⇧, the next unread); ⌘/ lists
  every shortcut
- **Settings (⌘,):** themes, accent and text size; which tabs the top bar shows; a
  compact list, with or without message previews; what notifies; Enter or ⌘Enter to
  send
- **Pin and unpin** chats and channels from their right-click menu
- **Pinned messages** in a strip under the conversation's header: click it to go to
  the message, or open the list of all of them
- **Read here, read in Teams:** opening a conversation marks it read for Teams too
- **Messages as written:** bold, italics, strikethrough, code, tables, quotes, links,
  mentions and emoji; reactions under them; cards from bots and connectors (pull
  requests, alerts) as one compact row that opens its link
- **Updates itself** from the GitHub releases, installing on restart
- **Modern UI:** panels floating on a canvas; three dark themes (Midnight, Dim, Slate)
  and two light ones (Paper, Cool), or follow the system; seven accent colours; text
  from 90 to 125% (⌘+ ⌘−); Geist and Geist Mono
- Runs on macOS, Linux and Windows

## Install

Download drift from the [latest release](https://github.com/domknez/drift/releases/latest):

- **macOS**: unzip `drift-<version>-macos-arm64.zip` (Apple silicon),
  `drift-<version>-macos-x86_64.zip` (Intel) or `drift-<version>-macos-universal.zip`
  (both) and drag `drift.app` to Applications. The app isn't notarized yet, so macOS stops it the
  first time: open it with right-click → Open, or run
  `xattr -dr com.apple.quarantine /Applications/drift.app` once.
- **Linux** (x86_64): unpack `drift-<version>-linux-x86_64.tar.gz` and run `drift`. It
  needs glibc 2.35 or newer (Ubuntu 22.04, Debian 12 and later), GTK 3, WebKitGTK 4.1
  and D-Bus.
- **Windows** (x86_64): unzip `drift-<version>-windows-x86_64.zip` and run `drift.exe`.

drift keeps itself up to date: it checks for a new release now and then, downloads it
in the background (checked against the release's SHA-256 sums) and offers *Restart to
update* in the top bar; quitting installs it too. Turn it off under your picture
(*Update automatically*), or update from a terminal with `drift update`.

## Customize displayed message text

Put `text-transform.json`, `text-transform.yaml`, or `text-transform.yml` in
drift's settings directory. If more than one exists, drift uses the first in
that order. After saving changes,
press Ctrl+R (Cmd+R on macOS) to refresh and apply them. On Linux the directory is
`~/.config/drift/` by default, or `$XDG_CONFIG_HOME/drift/` if set. Use
`~/Library/Application Support/drift/` on macOS and `%APPDATA%\drift\` on Windows.

```json
[
  {
    "pattern": "\\b(DENT-[0-9]+)\\b",
    "text": "Ticket $1",
    "url": "https://tickets.example.com/browse/$1",
    "tooltip": "Open ticket $1",
    "bold": true,
    "color": "#2584B8"
  }
]
```

Only `pattern` is required. Use Rust [regex syntax](https://docs.rs/regex/latest/regex/#syntax)
for the pattern and `$0`, `$1`, or `${name}` for captures in `text`, `url`, and
`tooltip`. Omit `text` to keep the matching words, or set it to `""` to hide them.
Use `bold`, `italic`, `underline`, `strikethrough`, and `code` with `true` or
`false`. Omitted styles are inherited. Replacement text starts with the style of
the first character it replaces. Colors use `#RRGGBB`. Links require an HTTPS
destination, which is shown alongside the tooltip. Tooltips also work on plain text.

Use a string or an array of strings for `tooltip`. Array entries are shown on
separate lines. Tooltips support Markdown bold, italic, strikethrough, and code.
For dynamic values, `tooltipContext` runs a Bash command that prints a JSON
object. Refer to a property with `${name}`. Regex captures take precedence if
the names overlap. Inline `${{ command }}` inserts the command's stdout.

```json
[
  {
    "pattern": "\\b(DENT-[0-9]+)\\b",
    "tooltipContext": "printf '%s' '{\"status\":\"Open\"}'",
    "tooltip": [
      "**$1**",
      "*Status* ${status}",
      "${{ printf 'Ticket %s' \"$1\" }}"
    ]
  }
]
```

Commands run when the tooltip opens and use `bash` from `PATH`. Use `"$0"` for
the whole match and `"$1"`, `"$2"`, and so on for capture groups inside commands.
Named captures are available as `DRIFT_CAPTURE_name` and JSON properties as
`DRIFT_CONTEXT_name` for shell-compatible names. Use `$$` for a literal dollar
sign in tooltip text. The commands share a five-second timeout and each can
return up to 64 KiB. Only use commands you trust in this local file.

YAML supports the same keys. Use single quotes for regexes and a `|-` block to
write the command on multiple lines.

```yaml
- pattern: '\b(DENT-[0-9]+)\b'
  tooltipContext: |-
    set -e
    printf '%s\n' '{"status":"Open"}'
  tooltip:
    - '**$1**'
    - 'Status: ${status}'
```

Rules run in file order against the original displayed text. The first rule wins
where matches overlap. They apply to paragraphs, table cells, and quoted text and
can match across changes in formatting. Existing links, mentions, emoji, and
standalone code blocks keep their original rendering. The transforms affect local
message display and leave the Teams message, edit composer, and forwarding intact.

## Releases

Every commit to `main` that passes CI is tagged with the next patch version
(`v0.1.0` → `v0.1.1`) and released for all three platforms, by
`.github/workflows/tag.yml` and `release.yml`. A commit whose message contains
`[skip release]` isn't released.

For a bigger step, tag the commit by hand and push the tag; the next automatic
versions count on from it:

```sh
git tag -a v0.2.0 -m "drift 0.2.0" <commit>
git push origin v0.2.0
```

To release a new commit under a version of your choosing, push it together with its
tag (`git push --atomic origin main v0.2.0`) so it isn't also given the next patch
version.

## Build

```sh
cargo build --release
./target/release/drift
```

On macOS, `scripts/bundle-macos.sh` makes `dist/drift.app` (with its icon and an
identity of its own, which notifications need); drag it to Applications.

Linux needs D-Bus, GTK 3 and WebKitGTK 4.1 development packages (see
`.github/linux-deps.sh`).

## How it works

drift talks to the same services the Teams web app uses: the chat service for
conversations and messages, the chat aggregator for teams, channels and chats, and the
middle tier for people's names. It signs in with the Teams web client's public client
id, so no app registration and no administrator are needed. These services are not a
documented public API: they may change, and your organisation's policies apply to
drift as they do to any Teams client.

## Under the hood

```
src/
├── main.rs        entry point: the app, or the sign-in window (login.rs)
├── backend.rs     the Backend trait the UI talks to, and its errors
├── model/         conversations, teams, channels, messages; message HTML as styled
│                  runs (text.rs); times (time.rs)
├── teams/         Microsoft Teams: signing in and tokens (auth.rs), requests (http.rs),
│                  answers as model types (parse.rs)
├── ui/
│   ├── app.rs        the sign-in page or the workspace, the theme
│   ├── workspace.rs  the signed-in state: sidebar, open conversation, refreshes
│   ├── views/        the top bar, the list, the conversation, the thread, Settings,
│   │                 sign-in
│   ├── widgets.rs    avatars, message text, cards, reactions
│   └── style/        palette, type scale, metrics, icons — all visual constants
├── demo.rs        a made-up workspace (DRIFT_DEMO=1) for screenshots
├── login.rs       "Sign in with Microsoft" webview helper (its own process)
├── credentials.rs the sign-in in one OS keychain item
├── settings.rs    settings file
├── update.rs      new versions from GitHub releases: check, download, install
└── log.rs         DRIFT_LOG levels and the log file
```

- **Settings** live in `~/Library/Application Support/drift/` (macOS), `%APPDATA%\drift\`
  (Windows) or `~/.config/drift/` (Linux). The log is `~/Library/Logs/drift/drift.log`
  on macOS; `DRIFT_LOG=debug` prints more.
- `DRIFT_DEMO=1` opens a made-up workspace instead of your account (with
  `DRIFT_THEME=light|dark`); `DRIFT_SCREENSHOT=file.png` saves the window once it has
  loaded and quits.
- `cargo test` covers the parsers (message HTML, the services' answers, times) and the
  sign-in helpers.

## License

[MIT](LICENSE). drift is not affiliated with or endorsed by Microsoft. Microsoft Teams
is a trademark of Microsoft Corporation.
