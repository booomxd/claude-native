<img src="assets/logo.svg" width="96" alt="">

# Nimblet

A small native Windows window for [Claude Code](https://code.claude.com/docs), written in Rust with [egui](https://github.com/emilk/egui) and [fastframe](https://github.com/crmne/fastframe). There is no webview: it runs the `claude` program you already have and draws the chat itself.

![A sample conversation with an edit waiting for approval](docs/screenshot.png)

| New chat | Chats in order |
|---|---|
| ![A new chat with the model menu open](docs/new-chat.png) | ![The menu of a chat in the list](docs/organize.png) |

**Unofficial.** This project is not made or endorsed by Anthropic. "Claude" is Anthropic's trademark.

## Install

Download the installer or the portable zip from the **[latest release](https://github.com/booomxd/nimblet/releases/latest)**, then follow the **[setup guide](docs/setup.md)**. You need 64-bit Windows 10 or 11, and Claude Code, signed in.

## Status

Early, but it covers everyday use:

- several conversations at once, with a list of the open ones and the saved ones, grouped by folder
- pin, rename, group, archive and search conversations: use the ⋯ button on a row, or right-click it
- saved conversations open straight away, because Claude Code only starts when you begin to type
- conversations left alone for 10 minutes stop Claude Code to free its memory, and pick up where they were on the next message
- formatted replies that appear as they are written, with a copy button on code blocks
- tool calls you can open to see the input and output
- **Allow** and **Deny** for anything that needs permission, showing the command, edit or plan
- menus for the model, its effort and the permission mode, using what your Claude Code offers
- **Changes**, a view of what differs from the last git commit
- `/` for commands and skills, and Ctrl+V for pictures
- Claude's multiple-choice questions
- a menu with context and plan usage, and when the limits reset
- a frosted glass look, drawn by the app itself, with next to no animation
- restart after a crash or an expired login, keeping the conversation
- Claude Code and its MCP servers end when the window closes or crashes

Not there yet: "always allow", the mode that skips all permission prompts, searching inside conversations, dropping files in, updating itself.

Saved conversations are the ones Claude Code keeps in `~/.claude/projects`, including those from the terminal and the desktop app. This app only reads them. Do not carry on with one in two windows at once.

## Memory

Private memory on one Windows 11 PC with an NVIDIA GPU, from a few readings. The glass is about 20 MB of it, and the window can use more for its first seconds:

| | Memory |
|---|---|
| Window, short chat | about 65 MB |
| Window, 1,500 formatted messages | about 70 MB |
| Window at 1920 × 1040, new chat | about 100 MB |
| Claude Code itself, for each conversation in use | about 220 MB, plus any MCP servers |

## Build it

You need Windows, [Rust](https://rustup.rs) 1.98 or later with the MSVC build tools, and Claude Code, signed in (`claude auth login`).

```powershell
git clone https://github.com/booomxd/nimblet
cd nimblet
cargo run --release -- "C:\path\to\your\project"
```

Without a folder it opens the last one you used, or lets you choose. This is real Claude Code: whatever you allow happens in that folder, and it uses your Claude account. A conversation always opens in the mode that asks for permission, but your own Claude Code allow rules still apply.

## Tests

```powershell
cargo test
cargo test -- --include-ignored
```

The second command also runs tests against the real CLI. They need a login, use a little of your quota, and one expects at least one local MCP server in your configuration.

## How it works

| File | Job |
|---|---|
| `src/cli.rs` | Starts `claude`, exchanges JSON lines with it, and ends everything it started |
| `src/chat.rs` | Turns those messages into a conversation and tracks permission requests |
| `src/session.rs` | Holds one open conversation, and stops and wakes its CLI |
| `src/history.rs` | Lists and reads saved conversations |
| `src/changes.rs` | Asks git what has changed |
| `src/image.rs` | Prepares pasted pictures |
| `src/glass.rs` | Draws the frosted glass |
| `src/tool.rs` | Describes a tool call in words and lines |
| `src/organize.rs` | Remembers names, pins, groups and the archive, in the app's own file |
| `src/recent.rs` | Remembers recent folders |
| `src/view.rs`, `src/style.rs` | Draw the window |
| `src/main.rs` | Connects them |
| `installer/`, `.github/workflows/release.yml` | Build, test and publish a release when a version tag is pushed |

The JSON messages for permissions are not a documented public interface, so a Claude Code update can break this app.

## License

[MIT](LICENSE)

The interface font is [Inter](https://rsms.me/inter/), under the SIL Open Font License 1.1. Releases come with the licences of everything built into them, in `THIRD-PARTY.txt`.
