//! What one conversation looks like, built from the CLI's messages. No UI and no I/O.

use serde_json::{Value, json};
use std::collections::VecDeque;

#[derive(Debug, PartialEq)]
pub enum Item {
    User(String),
    Assistant(String),
    Tool(String),
    ToolError(String),
    Note(String),
}

impl Item {
    pub fn text(&self) -> &str {
        match self {
            Self::User(t)
            | Self::Assistant(t)
            | Self::Tool(t)
            | Self::ToolError(t)
            | Self::Note(t) => t,
        }
    }
}

#[derive(Debug)]
pub struct Permission {
    id: String,
    pub tool: String,
    pub input: Value,
}

#[derive(Default)]
pub struct Chat {
    pub items: Vec<Item>,
    /// Requests waiting for the user, oldest first.
    pub pending: VecDeque<Permission>,
    pub busy: bool,
    /// Whether the last item is a reply that is still growing.
    live: bool,
}

impl Chat {
    pub fn user(&mut self, text: &str) {
        self.push(Item::User(text.to_owned()));
        self.busy = true;
    }

    #[cfg(test)]
    pub fn streaming(&self) -> bool {
        self.live
    }

    pub fn exited(&mut self, stderr: &str) {
        self.busy = false;
        self.pending.clear();
        self.push(Item::Note(format!(
            "Claude Code stopped. {}",
            stderr.trim()
        )));
    }

    /// Answers the oldest request and returns the message to send.
    pub fn answer(&mut self, allow: bool) -> Option<Value> {
        let p = self.pending.pop_front()?;
        let verdict = if allow {
            json!({"behavior": "allow", "updatedInput": p.input})
        } else {
            json!({"behavior": "deny", "message": "The user denied this request."})
        };
        self.push(Item::Note(format!(
            "{} {}",
            if allow { "Allowed" } else { "Denied" },
            p.tool
        )));
        Some(json!({
            "type": "control_response",
            "response": {"subtype": "success", "request_id": p.id, "response": verdict},
        }))
    }

    /// Takes in one CLI message. Returns a reply when one is due without asking the user.
    pub fn apply(&mut self, m: &Value) -> Option<Value> {
        match m["type"].as_str().unwrap_or_default() {
            "control_request" => return self.request(m),
            "control_cancel_request" => self.pending.retain(|p| m["request_id"] != p.id.as_str()),
            // Subagent traffic carries a parent id; only the main conversation is shown.
            _ if !m["parent_tool_use_id"].is_null() => {}
            "stream_event" => {
                if let Some(text) = m["event"]["delta"]["text"].as_str() {
                    match self.items.last_mut() {
                        Some(Item::Assistant(reply)) if self.live => reply.push_str(text),
                        _ => {
                            self.push(Item::Assistant(text.to_owned()));
                            self.live = true;
                        }
                    }
                }
            }
            "assistant" => {
                for block in m["message"]["content"].as_array().into_iter().flatten() {
                    match block["type"].as_str() {
                        Some("text") => {
                            // The finished block replaces its streamed copy.
                            if self.live {
                                self.items.pop();
                            }
                            self.push(Item::Assistant(string(&block["text"])));
                        }
                        Some("tool_use") => {
                            self.push(Item::Tool(format!(
                                "{} {}",
                                string(&block["name"]),
                                block["input"]
                            )));
                        }
                        _ => {}
                    }
                }
            }
            "user" => {
                for block in m["message"]["content"].as_array().into_iter().flatten() {
                    if block["is_error"] == true {
                        self.push(Item::ToolError(string(&block["content"])));
                    }
                }
            }
            "result" => {
                self.busy = false;
                self.pending.clear();
                self.live = false;
                if m["subtype"] != "success" {
                    self.push(Item::Note(format!("Turn ended: {}", string(&m["subtype"]))));
                }
            }
            _ => {}
        }
        None
    }

    fn request(&mut self, m: &Value) -> Option<Value> {
        let (id, request) = (string(&m["request_id"]), &m["request"]);
        if request["subtype"] == "can_use_tool" && request["tool_name"].is_string() {
            self.pending.push_back(Permission {
                id,
                tool: string(&request["tool_name"]),
                input: request["input"].clone(),
            });
            return None;
        }
        // Refuse what this app does not understand, so the CLI neither hangs nor goes ahead.
        Some(json!({
            "type": "control_response",
            "response": {"subtype": "error", "request_id": id, "error": "Unsupported request"},
        }))
    }

    fn push(&mut self, item: Item) {
        self.live = false;
        self.items.push(item);
    }
}

fn string(v: &Value) -> String {
    v.as_str().map_or_else(|| v.to_string(), str::to_owned)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ask(id: &str) -> Value {
        json!({"type": "control_request", "request_id": id, "request":
            {"subtype": "can_use_tool", "tool_name": "Write", "input": {"file_path": "a.txt"}}})
    }

    #[test]
    fn finished_text_replaces_streamed_text() {
        let mut c = Chat::default();
        for t in ["Hel", "lo"] {
            c.apply(&json!({"type": "stream_event", "event": {"delta": {"type": "text_delta", "text": t}}}));
        }
        assert_eq!(c.items, [Item::Assistant("Hello".into())]);
        c.apply(&json!({"type": "assistant", "message": {"content": [{"type": "text", "text": "Hello!"}]}}));
        assert_eq!(c.items, [Item::Assistant("Hello!".into())]);
    }

    #[test]
    fn answers_go_to_the_matching_request() {
        let mut c = Chat::default();
        assert!(c.apply(&ask("1")).is_none());
        assert!(c.apply(&ask("2")).is_none());
        let allow = c.answer(true).unwrap();
        assert_eq!(allow["response"]["request_id"], "1");
        assert_eq!(
            allow["response"]["response"],
            json!({"behavior": "allow", "updatedInput": {"file_path": "a.txt"}})
        );
        let deny = c.answer(false).unwrap();
        assert_eq!(deny["response"]["request_id"], "2");
        assert_eq!(deny["response"]["response"]["behavior"], "deny");
        assert!(c.answer(true).is_none());
    }

    #[test]
    fn cancelled_and_unknown_requests_are_never_allowed() {
        let mut c = Chat::default();
        c.apply(&ask("1"));
        c.apply(&json!({"type": "control_cancel_request", "request_id": "1"}));
        assert!(c.answer(true).is_none());
        let reply = c.apply(
            &json!({"type": "control_request", "request_id": "9", "request": {"subtype": "new"}}),
        );
        assert_eq!(reply.unwrap()["response"]["subtype"], "error");
    }
}
