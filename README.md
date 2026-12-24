# claude-native

A small native Windows window for [Claude Code](https://code.claude.com/docs), written in Rust with [egui](https://github.com/emilk/egui) and [fastframe](https://github.com/crmne/fastframe). There is no webview: it runs the `claude` program you already have and draws the chat itself.

**Unofficial.** This project is not made or endorsed by Anthropic. "Claude" is Anthropic's trademark.

## Status

Early prototype. It can:

- hold one conversation, with replies appearing as they are written
- ask before Claude uses a tool that needs permission, with **Allow** and **Deny**
- stop a reply partway
- end Claude Code and its MCP servers when the window closes or crashes

Not there yet: a folder picker, markdown, Claude's multiple-choice questions, resuming a conversation, choosing a model.

## Memory

Private memory on one Windows 11 PC with an NVIDIA GPU, from single readings:

| | Memory |
|---|---|
| Window, short chat | about 50 MB (readings from 46 to 97 MB) |
| Window, 1,500 messages | 54 MB |
| Claude Code itself | about 220 MB, plus any MCP servers |

## Run it

You need Windows, [Rust](https://rustup.rs) 1.98 or later with the MSVC build tools, and Claude Code, signed in (`claude auth login`).

```powershell
git clone https://github.com/booomxd/claude-native
cd claude-native
cargo run --release -- "C:\path\to\your\project"
```

Without a folder it uses the current one. This is real Claude Code: whatever you allow happens in that folder, and it uses your Claude account. It always starts in the mode that asks for permission, but your own Claude Code allow rules still apply.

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
| `src/main.rs` | Draws the window |

The JSON messages for permissions are not a documented public interface, so a Claude Code update can break this app.

## License

[MIT](LICENSE)
