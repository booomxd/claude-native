# claude-native

A small native Windows window for [Claude Code](https://code.claude.com/docs), written in Rust with [egui](https://github.com/emilk/egui) and [fastframe](https://github.com/crmne/fastframe). There is no webview: it runs the `claude` program you already have and draws the chat itself.

![A sample conversation with an edit waiting for approval](docs/screenshot.png)

**Unofficial.** This project is not made or endorsed by Anthropic. "Claude" is Anthropic's trademark.

## Status

Early, but usable for one conversation at a time:

- formatted replies that appear as they are written, with a copy button on code blocks
- stopping a reply partway
- tool calls you can open to see the input and output
- **Allow** and **Deny** for anything that needs permission, showing the command or the edit
- Claude's multiple-choice questions
- a menu of recent folders
- context and plan usage under the message box
- restart after a crash or an expired login, keeping the conversation
- Claude Code and its MCP servers end when the window closes or crashes

Not there yet: reopening old conversations, choosing a model or permission mode, "always allow", pasting images.
## Memory

Private memory on one Windows 11 PC with an NVIDIA GPU, from single readings:

| | Memory |
|---|---|
| Window, short chat | 44 to 86 MB |
| Window, 1,500 formatted messages | 43 to 88 MB |
| Claude Code itself | about 220 MB, plus any MCP servers |

## Run it

You need Windows, [Rust](https://rustup.rs) 1.98 or later with the MSVC build tools, and Claude Code, signed in (`claude auth login`).

```powershell
git clone https://github.com/booomxd/claude-native
cd claude-native
cargo run --release -- "C:\path\to\your\project"
```

Without a folder it opens the last one you used, or lets you choose. This is real Claude Code: whatever you allow happens in that folder, and it uses your Claude account. It always starts in the mode that asks for permission, but your own Claude Code allow rules still apply.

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
| `src/tool.rs` | Describes a tool call in words and lines |
| `src/recent.rs` | Remembers recent folders |
| `src/view.rs`, `src/style.rs` | Draw the window |
| `src/main.rs` | Connects them |

The JSON messages for permissions are not a documented public interface, so a Claude Code update can break this app.

## License

[MIT](LICENSE)
