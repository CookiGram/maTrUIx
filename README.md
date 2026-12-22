<p align="center"><img src="assets/demo/demarrage.gif" alt="Startup in Rex: the logo is wiped by falling characters that reveal the interface, with its real avatars"></p>

# maTrUIx

**English** · [Français](README.fr.md)

Matrix, TUI, UI… and a sow (*truie* in French).

A [Matrix](https://matrix.org) client for the [Rex](https://terminaltrove.com/terminals/rex-terminal/) terminal, as pleasant with the keyboard as with the mouse: avatars and images in the terminal, threads that stay in place under their message, one room or thread per Rex tab. Sign-in and video rooms open in the browser.

> **Work in progress.** Version 1 targets a single user, in Rex only, on a Synapse server with MAS authentication (OAuth 2.0). A web view, another view of the same engine, is planned for version 2. Everything is described in the [specification](CAHIER-DES-CHARGES.md) (in French).

<p align="center"><img src="assets/demo/fils.gif" alt="Demo: a thread unfolded under its message, replying in place, a reaction, the shortcuts help"></p>

<p align="center"><img src="assets/demo/themes.gif" width="640" alt="Demo: colour themes and conversation styles"></p>

*Fictional mock-up (`--demo`), with a French interface. The animation at the top is filmed in Rex; the two above come from [VHS](https://github.com/charmbracelet/vhs), whose terminal does not display images (hence the pixelated avatars).*

## What works

- **Guided first sign-in**: the wizard queries the server (homeserver, MAS, simplified sliding sync), then you sign in with your SSO in the browser. The client never sees a password.
- **Your real rooms**: recent history, live messages, sending to a room or a thread (standard Matrix threads, compatible with Element).
- **Conversations**: server avatars (initials otherwise), sorted by last activity or alphabetically, search by name, filter by space.
- **Messages**: edits, reactions and deletions shown; encrypted messages readable once the device is verified with Element's recovery key.
- **Colour themes**: six palettes (`T`), including Catppuccin, Tokyo Night, Nord, Gruvbox and Dracula (colours taken from their published palettes, MIT licensed).
- **History**: reaching the top of a conversation loads older messages; day separators (“Yesterday”, “Monday 14 December”).
- **Drafts** shared between windows and kept in the encrypted local store: they survive a restart.
- **Survives network cuts**: maTrUIx reconnects on its own. A message stays “pending” until the server accepts it and is sent again after a cut, without duplicates; if the server refuses it, you can resend or discard it.
- **Invitations**: at the top of the list (✉); Enter accepts, `x` declines.
- **Quoted replies**: the quote (“↪ Alice: …”) is shown above the reply; `R` replies with a quote.
- **Calls and video rooms**: an ongoing call is shown in the list (📞 and the number of participants) and in the room banner, with who is in it; `C` (or right-clicking the room) joins it in the browser, using the server's call app set in the configuration. The client embeds no audio or video, and uses no third-party call service by default.
- **Proofread and rewrite** (`Ctrl+R`, `Ctrl+E` while writing): the draft is corrected or rephrased by macOS's on-device model (Apple Intelligence, macOS 26 or later), on the Mac, with no network and no key. The proposal is shown first: Enter replaces the draft without sending it, Escape keeps yours. Disabled in a remote (SSH) session. Rewriting, done by a small model, may drop a greeting or add an emoji: read the proposal.
- **Formatting**: bold, italic, `code`, code blocks, quotes, lists and links, both displayed and sent (Markdown, as in Element).
- **Attachments**: images shown in the conversation (preview), files, sending a file or a copied screenshot.
- **Room moderation**: delete someone else's message when my power level allows it (optional reason, local log without content).
- **Read/unread shared** with other clients (Matrix read receipts, per conversation and per thread).
- **Mentions**: flagged in the conversation and the list; macOS alert for a mention or a direct message (without the message text).
- **Inline threads**: a thread stays under its message, unfolds in place, and you reply without leaving the conversation. Read/unread per thread, jump to the next unread thread.
- **Rex tabs**: a room or thread opens on its own in a full-screen tab; one tab per target; tabs come back after Rex restarts; unread state reported to Rex.
- **A single shared engine** for all windows: same drafts, same unread counts, one Matrix session.

**Not yet**: `/admin` commands.

## Requirements

- macOS and the **Rex** terminal (other terminals are not supported).
- Rust, via [rustup](https://rustup.rs); the version is pinned by `rust-toolchain.toml`.
- A Matrix server with **MAS** (Matrix Authentication Service) authentication.
- Optional, for proofreading and rewriting: macOS 26 or later with Apple Intelligence turned on. Everything else works without it.

## Running

In a Rex tab:

```sh
git clone https://github.com/CookiGram/maTrUIx.git && cd maTrUIx
cargo build                 # the first build takes a few minutes
target/debug/matruix
```

On first launch, the wizard asks for your server name, then opens the sign-in in the browser. To explore the interface without an account: `target/debug/matruix --demo` (two fictional rooms).

### Installing for daily use

```sh
scripts/install.sh               # run again after each update
matruix                          # then, from any Rex tab
```

The script installs an optimized build in `~/.local/bin/matruix`, then:
- **the engine starts at login** (launchd) and keeps running with no window open: mention and direct-message alerts arrive even when maTrUIx is closed;
- **a small alerts app**, `~/Applications/maTrUIx.app`: clicking an alert opens the room or thread in a Rex tab. On the first alert, macOS asks for permission: accept it, or turn maTrUIx on in System Settings › Notifications;
- Rex's resume rule (`~/.config/rex/init.lua`) points to the installed program.

`scripts/install.sh --uninstall` removes all of this, without touching your session or data.

The interface is in French for now.

## Shortcuts

| Key | Action |
|---|---|
| `Tab` | switch between the conversation list and the conversation |
| `↑` `↓` | previous / next conversation or message |
| `/` | search: a conversation (from the list) or within messages (from the conversation, ↑↓ to browse) |
| `s` | sort: most recently active first, or alphabetical |
| `e` | next space (list filter), then all conversations |
| `?` | all shortcuts |
| `y` | copy the selected message's text |
| `w` | room members and their roles; Enter opens (or creates) a direct message; `a` `m` `s` makes them an administrator, a moderator or a plain member, with confirmation, if you have the rights |
| `t` | change the room's topic (if you have the rights) |
| `C` | join the room's call (or enter the video room) in the browser |
| `M` | mute or unmute the room's alerts (🔕, setting shared with Element) |
| `S` | next conversation style: cards, bubbles (mine on the right), airy flow (saved in the configuration) |
| `T` | next theme: Night blue, Catppuccin Mocha, Tokyo Night, Nord, Gruvbox, Dracula (saved in the configuration) |
| `V` | verify this device: recovery key, or Tab to compare emoji with Element |
| `Enter` | open the conversation; unfold or fold a thread; resend a message marked “non envoyé” (not sent) |
| `i` | write in the conversation |
| `r` | reply in the selected message's thread |
| `u` | open a link from the selected message |
| `R` | reply quoting the selected message (outside a thread, as in Element) |
| `+` | react to the selected message (1 to 8: 👍 ❤️ 😂 😮 😢 🎉 ✅ 👀, or a typed or pasted emoji then Enter; a second time removes it) |
| `e` | edit my selected message |
| `Ctrl+R` / `Ctrl+E` | while writing: proofread / rewrite the draft (Apple Intelligence, on this Mac) |
| `a` | attach a file (dropped or typed path; empty: clipboard image) |
| `d` | save the selected attachment to Downloads and open it (asks first for file types that could run something) |
| `Delete` | delete the selected message (mine; someone else's if I moderate the room) |
| `n` | go to the next unread thread; `b` to come back |
| `o` / `O` | open the room / the thread in a Rex tab |
| `Ctrl+O` / `Ctrl+Shift+O` | same, without leaving the window |
| `m` | from a tab: back to the main window |
| `q` | quit |

**Vim shortcuts**, on top of the usual keys: `j` `k` (down, up), `h` `l` (list, conversation), `gg` `G` (top, bottom), `Ctrl+u` `Ctrl+d` (half page), `Ctrl+b` `Ctrl+f` (page), `za` `zo` `zc` (thread), `zR` `zM` (unfold or fold all threads), `x` (delete), `y` (copy); while writing, `Ctrl+w` and `Ctrl+u` delete the word and the line.

A long thread opens on its latest replies (and every unread one): click “voir les réponses précédentes” (see earlier replies), or move up with `↑`, to read the beginning.

A GIF plays when its message is selected and the window is active, for 30 seconds at most; otherwise it stays a still image.

The mouse works too: click to select, click a link to open it in the browser, wheel to scroll, **right-click** for a menu of what is underneath. On a message: unfold the thread, reply, quote, react, copy, open the link or attachment, thread in a tab, edit or delete depending on your rights. On a room: open, Rex tab, members, mute alerts, or answer an invitation.

## Local data

Local data keeps the project's original name (`matrix-terminal-client`), so an existing session is not lost.

- **Configuration**: `~/.config/matrix-terminal-client/config.toml` (server, preferences; no secrets). Deleting it restarts the wizard.
- **Session and local store key**: in the macOS Keychain (service `matrix-terminal-client`).
- **Matrix SDK store**, encrypted: `~/Library/Application Support/matrix-terminal-client/store`.
- **Avatar thumbnails**: `~/Library/Caches/matrix-terminal-client/avatars`.
- **Image previews and GIFs**: `~/Library/Caches/matrix-terminal-client/previews`, deleted after 30 days and when the session ends.

For calls, set your server's web call app in the configuration; `{room}` is replaced by the room ID:

```toml
[call]
url = "https://element.example.org/#/room/{room}"         # the server's Element Web
# url = "https://call.example.org/room/#/?roomId={room}"  # or Element Call
```

Files and folders are readable by you only. The shared engine talks to the windows over a private Unix socket, with no network listener.

## Code layout

Rust workspace (matrix-rust-sdk, ratatui, ratatui-image):

| Crate | Role |
|---|---|
| `engine` | state: rooms, threads, read/unread, drafts; knows nothing about the terminal or Rex |
| `session` | the only place that talks to the Matrix server: discovery, OAuth sign-in, sync, sending |
| `link` | engine shared between windows, over a Unix socket |
| `config` | configuration file |
| `rex-adapter` | everything specific to Rex: tabs, resume, status, opening the browser |
| `tui` | interface: wizard, card-style conversation, startup screen |
| `polish` | proofread / rewrite: Swift bridge to macOS's on-device model (Foundation Models) |

```sh
cargo test                                  # tests
cargo clippy --all-targets -- -D warnings   # lint
```

## License

[MIT](LICENSE)
