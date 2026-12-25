//! One open conversation: what is on screen, and the CLI process behind it.

use crate::chat::{Chat, Item};
use crate::cli::{self, Cli, Event};
use crate::image::Picture;
use crate::{Shared, background, changes, history};
use eframe::egui;
use fastframe_ui::QuestionnaireState;
use serde_json::Value;
use std::path::PathBuf;
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

/// How long an unused CLI may keep its memory. The next message starts it again.
pub const IDLE: Duration = Duration::from_secs(10 * 60);

pub struct Session {
    pub id: u64,
    pub folder: Option<PathBuf>,
    title: String,
    pub chat: Chat,
    pub cli: Option<Cli>,
    pub draft: String,
    pub images: Vec<Picture>,
    /// The highlighted row in the command list.
    pub picked: usize,
    /// Put the cursor at the end of the message box on the next frame.
    pub focus: bool,
    /// The form for the question being asked, with its request id.
    pub form: Option<(String, QuestionnaireState)>,
    /// Row heights at `rows_width`: measured once shown, estimated before that.
    pub rows: Vec<f32>,
    pub rows_width: f32,
    /// How much of the page the message box covers.
    pub covered: f32,
    /// How far down to scroll, until the newest message is reached.
    pub jump: Option<f32>,
    branch: Option<(Instant, Option<String>)>,
    /// The model the user picked, if any, for when the CLI starts again.
    pub model: Option<String>,
    pub effort: Option<String>,
    pub touched: Instant,
    pub loading: Option<Receiver<Chat>>,
    /// The saved conversation this was opened from.
    pub opened: Option<String>,
}

impl Session {
    /// The git branch of the folder, looked up again every two seconds at most.
    pub fn branch(&mut self) -> Option<String> {
        let fresh = |(at, _): &&(Instant, _)| at.elapsed().as_secs() < 2;
        if self.branch.as_ref().filter(fresh).is_none() {
            let branch = self.folder.as_deref().and_then(changes::branch);
            self.branch = Some((Instant::now(), branch));
        }
        self.branch.as_ref().and_then(|(_, branch)| branch.clone())
    }

    pub fn new(id: u64, folder: Option<PathBuf>) -> Self {
        Self {
            id,
            folder,
            title: String::new(),
            chat: Chat::default(),
            cli: None,
            draft: String::new(),
            images: Vec::new(),
            picked: 0,
            focus: true,
            form: None,
            rows: Vec::new(),
            rows_width: 0.0,
            covered: 0.0,
            jump: None,
            branch: None,
            model: None,
            effort: None,
            touched: Instant::now(),
            loading: None,
            opened: None,
        }
    }

    /// Opens a saved conversation. The CLI starts only once the user begins to type.
    pub fn saved(id: u64, past: &history::Past, ctx: &egui::Context) -> Self {
        let copy = past.clone();
        let rx = background(ctx, move || history::load(&copy));
        Self {
            title: past.title.clone(),
            loading: Some(rx),
            opened: Some(past.id.clone()),
            ..Self::new(id, Some(past.folder.clone()))
        }
    }

    pub fn title(&self) -> &str {
        if !self.title.is_empty() {
            return &self.title;
        }
        let first = self.chat.items.iter().find_map(|item| match item {
            Item::User(text) => text.trim().lines().next(),
            _ => None,
        });
        first.unwrap_or_default()
    }

    /// What Claude Code calls this conversation, once it has one.
    pub fn saved_as(&self) -> Option<&str> {
        self.chat.session.as_deref().or(self.opened.as_deref())
    }

    /// Whether nothing has been said yet.
    pub fn blank(&self) -> bool {
        self.chat.items.is_empty() && self.loading.is_none()
    }

    fn drafting(&self) -> bool {
        !self.draft.trim().is_empty() || !self.images.is_empty()
    }

    /// Whether the session would lose something if it left the list of open ones.
    pub fn in_use(&self) -> bool {
        self.drafting() || (self.cli.is_some() && !self.blank())
    }

    /// Time left before the CLI may be stopped, or `None` while it has to stay.
    pub fn idle_in(&self) -> Option<Duration> {
        let working =
            self.chat.busy.is_some() || !self.chat.pending.is_empty() || self.chat.background > 0;
        (self.cli.is_some() && !working).then(|| IDLE.saturating_sub(self.touched.elapsed()))
    }

    pub fn start(&mut self, ctx: &egui::Context) {
        // The old process has to be gone before a new one uses the same conversation.
        self.cli = None;
        self.form = None;
        self.touched = Instant::now();
        self.chat.background = 0;
        let Some(folder) = &self.folder else { return };
        let Some(exe) = cli::find_claude() else {
            self.chat
                .stopped("Claude Code was not found. Install it, then restart.\nHow to: https://github.com/booomxd/nimblet/blob/main/docs/setup.md");
            return;
        };
        let mut args: Vec<&str> = Vec::new();
        if let Some(model) = &self.model {
            args.extend(["--model", model]);
        }
        if let Some(effort) = &self.effort {
            args.extend(["--effort", effort]);
        }
        if let Some(id) = &self.chat.session {
            args.extend(["--resume", id]);
        }
        let wake = ctx.clone();
        match Cli::spawn(&exe, folder, self.chat.mode(), &args, move || {
            wake.request_repaint()
        }) {
            Ok(cli) => self.cli = Some(cli),
            Err(e) => self.chat.stopped(&e.to_string()),
        }
    }

    /// Starts the CLI if it is resting. A CLI that failed waits for the Restart button.
    pub fn wake(&mut self, ctx: &egui::Context) {
        let failed = matches!(self.chat.items.last(), Some(Item::Stopped(_) | Item::Login));
        if self.cli.is_none() && self.loading.is_none() && !failed {
            self.start(ctx);
        }
    }

    /// Starts the CLI again and carries on with the same conversation when it can.
    pub fn restart(&mut self, ctx: &egui::Context) {
        self.start(ctx);
        self.focus = true;
        if self.cli.is_some() {
            let note = if self.chat.session.is_some() {
                "Restarted"
            } else {
                "Restarted. Claude does not remember the messages above."
            };
            self.chat.push(Item::Note(note.to_owned()));
        }
    }

    pub fn send_draft(&mut self) {
        if self.cli.is_none() || self.chat.busy.is_some() || !self.drafting() {
            return;
        }
        let text = std::mem::take(&mut self.draft);
        let images = std::mem::take(&mut self.images);
        self.chat.user(&text, images.len());
        self.tell(|c| c.prompt(&text, &images));
        self.focus = true;
        self.touched = Instant::now();
    }

    /// Runs `f` on the CLI. A failure means its input is closed, so it has stopped.
    pub fn tell(&mut self, f: impl FnOnce(&mut Cli) -> std::io::Result<()>) {
        if let Some(cli) = &mut self.cli
            && let Err(e) = f(cli)
        {
            self.cli = None;
            self.chat.stopped(&e.to_string());
        }
    }

    /// Takes in what the CLI has sent. Returns whether a turn ended.
    pub fn receive(&mut self, shared: &mut Shared) -> bool {
        let mut ended = false;
        if let Some(chat) = self.loading.as_ref().and_then(|rx| rx.try_recv().ok()) {
            self.loading = None;
            self.chat = chat;
        }
        while let Some(event) = self.cli.as_ref().and_then(|c| c.events.try_recv().ok()) {
            self.touched = Instant::now();
            match event {
                Event::Message(m) => {
                    ended |= m["type"] == "result";
                    shared.learn(&m);
                    let answer = &m["response"]["response"];
                    // The effort can change with the model, and only once that has changed.
                    if answer["models"].is_array() || answer["model"].is_string() {
                        self.tell(Cli::ask_settings);
                    }
                    if let Some(reply) = self.chat.apply(&m) {
                        self.tell(|c| c.send(&reply));
                    }
                }
                Event::Exited(stderr) => {
                    self.cli = None;
                    if stderr.contains("No conversation found") {
                        // Trying it again would fail the same way.
                        self.chat.session = None;
                    }
                    self.chat.stopped(&stderr);
                    ended = true;
                }
            }
        }
        ended
    }
}

/// A model the CLI offers.
pub struct Model {
    pub value: String,
    pub name: String,
    /// The full name of the model `value` stands for.
    pub resolved: String,
    /// An older one, listed apart from the rest.
    pub older: bool,
    /// How hard it can be told to think.
    pub efforts: Vec<String>,
}

/// One of the plan's limits.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Limit {
    /// The share used, from 0 to 1.
    pub used: f64,
    /// When it starts over, in seconds since 1970.
    pub resets: u64,
}

/// A slash command or skill the CLI offers.
pub struct Command {
    pub name: String,
    pub description: String,
}

impl Shared {
    /// Keeps the models and commands from the CLI's answer to `initialize`.
    pub fn learn(&mut self, m: &Value) {
        let windows = &m["rate_limit_info"]["unifiedWindows"];
        if windows.is_object() {
            let limit = |name: &str| {
                Some(Limit {
                    used: windows[name]["utilization"].as_f64()?,
                    resets: windows[name]["resetsAt"].as_u64()?,
                })
            };
            self.five_hour = limit("five_hour");
            self.week = limit("seven_day");
        }
        let response = &m["response"]["response"];
        let text = |v: &Value| v.as_str().unwrap_or_default().to_owned();
        if let Some(models) = response["models"].as_array() {
            let model = |m: &Value| Model {
                value: text(&m["value"]),
                name: text(&m["displayName"]),
                resolved: text(&m["resolvedModel"]),
                older: m["overflow"] == true,
                efforts: m["supportedEffortLevels"]
                    .as_array()
                    .map(|levels| levels.iter().map(text).collect())
                    .unwrap_or_default(),
            };
            self.models = models.iter().map(model).collect();
        }
        if let Some(commands) = response["commands"].as_array() {
            let command = |c: &Value| Command {
                name: text(&c["name"]),
                description: text(&c["description"])
                    .lines()
                    .collect::<Vec<_>>()
                    .join(" "),
            };
            self.commands = commands.iter().map(command).collect();
        }
    }

    /// Commands matching what follows the slash: names that start with it, then ones that contain it.
    pub fn matching(&self, typed: &str) -> Vec<&Command> {
        let typed = typed.to_lowercase();
        let has = |c: &&Command, start: bool| {
            let name = c.name.to_lowercase();
            name.starts_with(&typed) == start && name.contains(&typed)
        };
        let first = self.commands.iter().filter(|c| has(c, true));
        first
            .chain(self.commands.iter().filter(|c| has(c, false)))
            .collect()
    }
}
