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
    /// How hard the model thinks, as the CLI last reported it.
    pub effort: String,
    /// The permission mode the CLI last confirmed. Empty means "default".
    mode: String,
    /// Commands and agents that keep running after the turn that started them.
    pub background: usize,
    context_used: u64,
    context_size: u64,
    /// Whether the last item is a reply that is still growing.
    live: bool,
}

impl Chat {
    pub fn user(&mut self, text: &str, images: usize) {
        self.push(Item::User(with_images(text, images)));
        self.busy = Some(Instant::now());
    }

    #[cfg(test)]
    pub fn streaming(&self) -> bool {
        self.live
    }

    /// Share of the context window used, from 0 to 1, once known.
    pub fn context(&self) -> Option<f64> {
        (self.context_size > 0).then_some(self.context_used as f64 / self.context_size as f64)
    }

    pub fn mode(&self) -> &str {
        if self.mode.is_empty() {
            "default"
        } else {
            &self.mode
        }
    }

    pub fn stopped(&mut self, reason: &str) {
        self.busy = None;
        self.background = 0;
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
            "control_response" => {
                let response = &m["response"];
                if response["subtype"] == "error" {
                    self.push(Item::Note(string(&response["error"])));
                }
                // The answers to changing the mode and the model.
                if let Some(mode) = response["response"]["mode"].as_str() {
                    self.mode = mode.to_owned();
                }
                if let Some(model) = response["response"]["model"].as_str() {
                    self.model = model.to_owned();
                }
                let applied = &response["response"]["applied"];
                if applied.is_object() {
                    self.model = string(&applied["model"]);
                    // Some models have no such setting.
                    self.effort = string(&applied["effort"]);
                }
            }
            "system" => {
                if let Some(mode) = m["permissionMode"].as_str() {
                    self.mode = mode.to_owned();
                }
                if let Some(tasks) = m["tasks"].as_array()
                    && m["subtype"] == "background_tasks_changed"
                {
                    self.background = tasks.len();
                }
                if m["subtype"] == "init" {
                    self.model = string(&m["model"]);
                    self.session = m["session_id"].as_str().map(str::to_owned);
                    // A finished background task starts a turn without a message from the user.
                    self.busy.get_or_insert_with(Instant::now);
                }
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
            "user" => self.outputs(m),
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

    /// Takes in one line of a saved conversation.
    pub fn replay(&mut self, m: &Value) {
        let hidden = ["isSidechain", "isMeta", "isCompactSummary"];
        if hidden.iter().any(|key| m[key] == true) || !m["error"].is_null() {
            return;
        }
        match m["type"].as_str() {
            Some("assistant") => self.assistant(m),
            Some("user") => {
                let content = &m["message"]["content"];
                let texts = blocks(m).filter_map(|b| b["text"].as_str());
                let texts: Vec<_> = content.as_str().into_iter().chain(texts).collect();
                let images = blocks(m).filter(|b| b["type"] == "image").count();
                let typed: Vec<_> = texts.into_iter().filter_map(typed).collect();
                let typed = with_images(&typed.join("\n"), images);
                if typed.starts_with("[Request interrupted by user") {
                    self.push(Item::Note("Stopped".to_owned()));
                } else if !typed.is_empty() {
                    self.push(Item::User(typed));
                }
                self.outputs(m);
            }
            _ => {}
        }
    }

    /// Joins tool results to their calls.
    fn outputs(&mut self, m: &Value) {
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

fn with_images(text: &str, images: usize) -> String {
    let images = std::iter::repeat_n("[Image]", images);
    let lines = Some(text).filter(|t| !t.trim().is_empty()).into_iter();
    lines.chain(images).collect::<Vec<_>>().join("\n")
}

/// What the user typed, without what Claude Code adds around it. `None` if none of it was typed.
fn typed(text: &str) -> Option<String> {
    let inside = |tag: &str| {
        let rest = text.split_once(&format!("<{tag}>"))?.1;
        Some(rest.split_once(&format!("</{tag}>"))?.0.trim().to_owned())
    };
    let start = text.trim_start();
    if start.starts_with("<command-") {
        let name = inside("command-name")?;
        let args = inside("command-args").unwrap_or_default();
        return Some(format!("{name} {args}").trim_end().to_owned());
    }
    let added = ["<system-reminder>", "<local-command", "<task-notification>"];
    (!added.iter().any(|tag| start.starts_with(tag))).then(|| text.to_owned())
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

    #[test]
    fn saved_lines_become_the_same_conversation() {
        let mut c = Chat::default();
        for m in [
            json!({"type": "user", "message": {"content": "hello"}}),
            json!({"type": "user", "isMeta": true, "message": {"content": "hidden"}}),
            json!({"type": "user", "message": {"content": "<command-name>/review</command-name>\n<command-args>2</command-args>"}}),
            json!({"type": "user", "message": {"content": [
                {"type": "image", "source": {}}, {"type": "text", "text": "look"},
                {"type": "text", "text": "<system-reminder>no</system-reminder>"}]}}),
            json!({"type": "assistant", "message": {"content": [{"type": "tool_use", "id": "a", "name": "Read", "input": {}}]}}),
            json!({"type": "user", "message": {"content": [{"type": "tool_result", "tool_use_id": "a", "content": "ok"}]}}),
            json!({"type": "user", "message": {"content": [{"type": "text", "text": "[Request interrupted by user]"}]}}),
            json!({"type": "attachment", "message": {"content": "no"}}),
        ] {
            c.replay(&m);
        }
        let users: Vec<_> = c
            .items
            .iter()
            .filter_map(|i| match i {
                Item::User(t) => Some(&**t),
                _ => None,
            })
            .collect();
        assert_eq!(users, ["hello", "/review 2", "look\n[Image]"]);
        assert!(matches!(&c.items[3], Item::Tool(t) if t.output.as_ref().unwrap().text == "ok"));
        assert_eq!(c.items[4], Item::Note("Stopped".into()));
        assert!(c.busy.is_none());
    }

    #[test]
    fn modes_and_background_work_follow_the_cli() {
        let mut c = Chat::default();
        assert_eq!(c.mode(), "default");
        c.apply(&json!({"type": "control_response", "response": {"subtype": "success", "response": {"mode": "plan"}}}));
        assert_eq!(c.mode(), "plan");
        // Approving a plan changes the mode from the CLI's side.
        c.apply(&json!({"type": "system", "subtype": "status", "permissionMode": "acceptEdits"}));
        assert_eq!(c.mode(), "acceptEdits");
        c.apply(
            &json!({"type": "control_response", "response": {"subtype": "error", "error": "No"}}),
        );
        assert_eq!(
            (c.mode(), c.items.last()),
            ("acceptEdits", Some(&Item::Note("No".into())))
        );
        c.apply(
            &json!({"type": "system", "subtype": "background_tasks_changed", "tasks": [{}, {}]}),
        );
        assert_eq!(c.background, 2);
        c.apply(&json!({"type": "control_response", "response": {"subtype": "success", "response": {"applied": {"model": "n", "effort": "high"}}}}));
        assert_eq!((&*c.model, &*c.effort), ("n", "high"));
        c.apply(&json!({"type": "system", "subtype": "init", "model": "m", "session_id": "s"}));
        assert!(c.busy.is_some(), "a turn can start on its own");
    }
}
