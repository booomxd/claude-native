//! What one conversation looks like, built from the CLI's messages. No UI and no I/O.

use serde_json::{Map, Value, json};
use std::collections::VecDeque;
use std::time::Instant;

/// Longest tool output kept. The CLI has the rest; holding it here only costs memory.
const OUTPUT_LIMIT: usize = 20_000;

#[derive(Debug, PartialEq)]
pub enum Item {
    User(String),
    Assistant(String),
    Tool(Tool),
    Note(String),
    /// The CLI's login is missing or expired.
    Login,
    /// The CLI is not running; carries the reason.
    Stopped(String),
}

#[derive(Debug, PartialEq)]
pub struct Tool {
    id: String,
    pub name: String,
    pub input: Value,
    pub output: Option<Output>,
    pub open: bool,
}

#[derive(Debug, PartialEq)]
pub struct Output {
    pub text: String,
    pub failed: bool,
}

#[derive(Debug)]
pub struct Permission {
    pub id: String,
    pub tool: String,
    pub input: Value,
}

#[derive(Debug, PartialEq)]
pub struct Question {
    pub text: String,
    /// Label and description.
    pub options: Vec<(String, String)>,
    pub multiple: bool,
}

impl Permission {
    /// The questions, when this is Claude asking the user something.
    pub fn questions(&self) -> Option<Vec<Question>> {
        if self.tool != "AskUserQuestion" {
            return None;
        }
        let parse = |q: &Value| {
            let options = q["options"].as_array()?.iter().map(|o| {
                let description = o["description"].as_str().unwrap_or_default();
                Some((o["label"].as_str()?.to_owned(), description.to_owned()))
            });
            Some(Question {
                text: q["question"].as_str()?.to_owned(),
                options: options.collect::<Option<_>>()?,
                multiple: q["multiSelect"] == true,
            })
        };
        self.input["questions"]
            .as_array()?
            .iter()
            .map(parse)
            .collect()
    }
}

/// Share of the plan's limits used, from 0 to 1.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Limits {
    pub five_hour: Option<f64>,
    pub week: Option<f64>,
}

#[derive(Default)]
pub struct Chat {
    pub items: Vec<Item>,
    /// Requests waiting for the user, oldest first.
    pub pending: VecDeque<Permission>,
    /// When the turn in progress started.
    pub busy: Option<Instant>,
    /// Set once the first turn starts, so the conversation can be resumed.
    pub session: Option<String>,
    pub model: String,
    pub limits: Limits,
    context_used: u64,
    context_size: u64,
    /// Whether the last item is a reply that is still growing.
    live: bool,
}

impl Chat {
    pub fn user(&mut self, text: &str) {
        self.push(Item::User(text.to_owned()));
        self.busy = Some(Instant::now());
    }

    #[cfg(test)]
    pub fn streaming(&self) -> bool {
        self.live
    }

    /// Share of the context window used, from 0 to 1, once known.
    pub fn context(&self) -> Option<f64> {
        (self.context_size > 0).then(|| self.context_used as f64 / self.context_size as f64)
    }

    pub fn stopped(&mut self, reason: &str) {
        self.busy = None;
        self.pending.clear();
        self.push(Item::Stopped(reason.trim().to_owned()));
    }

    /// Answers the oldest request and returns the message to send.
    pub fn answer(&mut self, allow: bool) -> Option<Value> {
        let p = self.pending.pop_front()?;
        Some(respond(
            &p.id,
            if allow {
                json!({"behavior": "allow", "updatedInput": p.input})
            } else {
                json!({"behavior": "deny", "message": "The user denied this request."})
            },
        ))
    }

    /// Answers the oldest request, which must be a question, with question text to answer.
    pub fn answer_questions(&mut self, answers: Map<String, Value>) -> Option<Value> {
        let mut p = self.pending.pop_front()?;
        p.input["answers"] = answers.into();
        Some(respond(
            &p.id,
            json!({"behavior": "allow", "updatedInput": p.input}),
        ))
    }

    /// Takes in one CLI message. Returns a reply when one is due without asking the user.
    pub fn apply(&mut self, m: &Value) -> Option<Value> {
        match m["type"].as_str().unwrap_or_default() {
            "control_request" => return self.request(m),
            "control_cancel_request" => self.pending.retain(|p| m["request_id"] != p.id.as_str()),
            // Subagent traffic carries a parent id; only the main conversation is shown.
            _ if !m["parent_tool_use_id"].is_null() => {}
            "system" if m["subtype"] == "init" => {
                self.model = string(&m["model"]);
                self.session = m["session_id"].as_str().map(str::to_owned);
            }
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
            "assistant" => self.assistant(m),
            "user" => {
                for block in blocks(m) {
                    let id = block["tool_use_id"].as_str();
                    let tool = self.items.iter_mut().rev().find_map(|item| match item {
                        Item::Tool(t) if id == Some(&t.id) => Some(t),
                        _ => None,
                    });
                    if let Some(tool) = tool {
                        tool.output = Some(Output {
                            text: output_text(&block["content"]),
                            failed: block["is_error"] == true,
                        });
                    }
                }
            }
            "rate_limit_event" => {
                let used =
                    |w: &str| m["rate_limit_info"]["unifiedWindows"][w]["utilization"].as_f64();
                self.limits = Limits {
                    five_hour: used("five_hour"),
                    week: used("seven_day"),
                };
            }
            "result" => {
                self.busy = None;
                self.pending.clear();
                self.live = false;
                let models = m["modelUsage"].as_object();
                if let Some(size) = models
                    .and_then(|u| u.get(&self.model).or_else(|| u.values().next()))
                    .and_then(|u| u["contextWindow"].as_u64())
                {
                    self.context_size = size;
                }
                if m["terminal_reason"]
                    .as_str()
                    .is_some_and(|r| r.starts_with("aborted"))
                {
                    self.push(Item::Note("Stopped".to_owned()));
                } else if m["subtype"] != "success" {
                    self.push(Item::Note(format!("Turn ended: {}", string(&m["subtype"]))));
                }
            }
            _ => {}
        }
        None
    }

    fn assistant(&mut self, m: &Value) {
        if m["error"] == "authentication_failed" {
            self.push(Item::Login);
            return;
        }
        let usage = &m["message"]["usage"];
        let used: u64 = [
            "input_tokens",
            "cache_read_input_tokens",
            "cache_creation_input_tokens",
        ]
        .iter()
        .filter_map(|key| usage[key].as_u64())
        .sum();
        if used > 0 {
            self.context_used = used;
        }
        for block in blocks(m) {
            match block["type"].as_str() {
                Some("text") => {
                    // The finished block replaces its streamed copy.
                    if self.live {
                        self.items.pop();
                    }
                    self.push(Item::Assistant(string(&block["text"])));
                }
                Some("tool_use") => self.push(Item::Tool(Tool {
                    id: string(&block["id"]),
                    name: string(&block["name"]),
                    input: block["input"].clone(),
                    output: None,
                    open: false,
                })),
                _ => {}
            }
        }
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

    pub fn push(&mut self, item: Item) {
        self.live = false;
        self.items.push(item);
    }
}

fn respond(id: &str, response: Value) -> Value {
    json!({
        "type": "control_response",
        "response": {"subtype": "success", "request_id": id, "response": response},
    })
}

fn blocks(m: &Value) -> impl Iterator<Item = &Value> {
    m["message"]["content"].as_array().into_iter().flatten()
}

/// Tool output is a string or a list of blocks, of which only text is shown.
fn output_text(content: &Value) -> String {
    let mut text = match content.as_array() {
        Some(parts) => {
            let part = |p: &Value| match p["text"].as_str() {
                Some(t) => t.to_owned(),
                None => format!("[{}]", string(&p["type"])),
            };
            parts.iter().map(part).collect::<Vec<_>>().join("\n")
        }
        None => string(content),
    };
    if text.len() > OUTPUT_LIMIT {
        text.truncate(text.floor_char_boundary(OUTPUT_LIMIT));
        text.push_str("\n… shortened");
        text.shrink_to_fit();
    }
    text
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

    #[test]
    fn tool_output_joins_its_call_and_is_capped() {
        let mut c = Chat::default();
        for id in ["a", "b"] {
            c.apply(&json!({"type": "assistant", "message": {"content":
                [{"type": "tool_use", "id": id, "name": "Read", "input": {}}]}}));
        }
        c.apply(&json!({"type": "user", "message": {"content":
            [{"type": "tool_result", "tool_use_id": "a", "is_error": true, "content": "é".repeat(OUTPUT_LIMIT)}]}}));
        let [Item::Tool(a), Item::Tool(b)] = &c.items[..] else {
            panic!("{:?}", c.items)
        };
        let output = a.output.as_ref().unwrap();
        assert!(
            output.failed
                && output.text.len() < OUTPUT_LIMIT + 50
                && output.text.ends_with("shortened")
        );
        assert!(b.output.is_none());
    }

    #[test]
    fn questions_are_read_and_answered() {
        let mut c = Chat::default();
        c.apply(&json!({"type": "control_request", "request_id": "1", "request": {
            "subtype": "can_use_tool", "tool_name": "AskUserQuestion", "input": {"questions": [
                {"question": "Pets?", "multiSelect": true, "options": [{"label": "Cat", "description": "Meow"}]}]}}}));
        let question = Question {
            text: "Pets?".into(),
            options: vec![("Cat".into(), "Meow".into())],
            multiple: true,
        };
        assert_eq!(c.pending[0].questions(), Some(vec![question]));
        let reply = c
            .answer_questions(Map::from_iter([("Pets?".into(), "Cat".into())]))
            .unwrap();
        let input = &reply["response"]["response"]["updatedInput"];
        assert_eq!(input["answers"], json!({"Pets?": "Cat"}));
        assert!(input["questions"].is_array(), "the questions go back too");
    }

    #[test]
    fn an_expired_login_is_recognised() {
        let mut c = Chat::default();
        c.apply(
            &json!({"type": "assistant", "error": "authentication_failed", "message": {"content":
            [{"type": "text", "text": "Failed to authenticate"}]}}),
        );
        assert_eq!(c.items, [Item::Login]);
    }
}
