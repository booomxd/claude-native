#![cfg_attr(not(test), windows_subsystem = "windows")]

mod changes;
mod chat;
mod cli;
mod glass;
mod history;
mod image;
mod organize;
mod recent;
mod session;
mod style;
mod tool;
mod view;

use changes::Changed;
use eframe::egui;
use history::Past;
use session::{Command, Limit, Model, Session};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, channel};
use std::thread;

struct App {
    shared: Shared,
    /// Never empty.
    sessions: Vec<Session>,
    current: usize,
    next_id: u64,
    past: Vec<Past>,
    listing: Option<Receiver<Vec<Past>>>,
    shelf: organize::Shelf,
    /// What the list of conversations is searched for.
    search: String,
    /// Whether the search field had the keyboard on the last frame.
    searching: bool,
    /// What is being named in the list of conversations.
    naming: Option<view::Naming>,
    /// Whether the user wants the list of conversations. Until they say, it depends on the width.
    sidebar: Option<bool>,
    /// Set while the changes are on screen instead of the conversation.
    changes: Option<Changes>,
}

/// What every conversation needs.
struct Shared {
    ctx: egui::Context,
    recent: Vec<PathBuf>,
    /// Set while the folder dialog is open.
    picking: Option<Receiver<Option<PathBuf>>>,
    models: Vec<Model>,
    /// The plan's limits, which all conversations share.
    five_hour: Option<Limit>,
    week: Option<Limit>,
    commands: Vec<Command>,
}

struct Changes {
    folder: PathBuf,
    loading: Option<Receiver<Result<Vec<Changed>, String>>>,
    /// Something changed while the last look was still going on.
    stale: bool,
    files: Result<Vec<Changed>, String>,
}

impl Changes {
    fn look(folder: &Path, ctx: &egui::Context) -> Self {
        let mut changes = Self {
            folder: folder.to_owned(),
            loading: None,
            stale: false,
            files: Ok(Vec::new()),
        };
        changes.refresh(ctx);
        changes
    }

    fn refresh(&mut self, ctx: &egui::Context) {
        if self.loading.is_some() {
            self.stale = true;
            return;
        }
        let folder = self.folder.clone();
        self.loading = Some(background(ctx, move || changes::load(&folder)));
    }

    fn receive(&mut self, ctx: &egui::Context) {
        let Some(mut files) = self.loading.as_ref().and_then(|rx| rx.try_recv().ok()) else {
            return;
        };
        // Files the user has folded stay folded.
        if let (Ok(new), Ok(old)) = (&mut files, &self.files) {
            for file in new {
                file.open = old
                    .iter()
                    .find(|f| f.path == file.path)
                    .is_none_or(|f| f.open);
            }
        }
        self.files = files;
        self.loading = None;
        if std::mem::take(&mut self.stale) {
            self.refresh(ctx);
        }
    }
}

/// Runs `work` on its own thread and wakes the window when it is done.
fn background<T: Send + 'static>(
    ctx: &egui::Context,
    work: impl FnOnce() -> T + Send + 'static,
) -> Receiver<T> {
    let (tx, rx) = channel();
    let ctx = ctx.clone();
    thread::spawn(move || {
        let _ = tx.send(work());
        ctx.request_repaint();
    });
    rx
}

impl App {
    fn new(ctx: egui::Context) -> Self {
        Self {
            shared: Shared {
                ctx,
                recent: Vec::new(),
                picking: None,
                models: Vec::new(),
                five_hour: None,
                week: None,
                commands: Vec::new(),
            },
            sessions: vec![Session::new(0, None)],
            current: 0,
            next_id: 1,
            past: Vec::new(),
            listing: None,
            shelf: organize::Shelf::default(),
            search: String::new(),
            searching: false,
            naming: None,
            sidebar: None,
            changes: None,
        }
    }

    fn session(&mut self) -> &mut Session {
        &mut self.sessions[self.current]
    }

    fn show(&mut self, session: Session) {
        self.next_id += 1;
        self.sessions.push(session);
        self.switch(self.sessions.len() - 1);
    }

    fn switch(&mut self, index: usize) {
        self.current = index;
        self.session().focus = true;
        self.changes = None;
    }

    /// Starts an empty conversation in `folder`, in place of one that is still empty.
    fn open(&mut self, folder: PathBuf) {
        recent::add(&mut self.shared.recent, &folder);
        // Losing the list of recent folders is not worth interrupting anyone for.
        let _ = recent::save(&self.shared.recent);
        let ctx = self.shared.ctx.clone();
        if self.session().blank() {
            self.changes = None;
            let session = self.session();
            if session.cli.is_none() || session.folder.as_ref() != Some(&folder) {
                session.folder = Some(folder);
                session.start(&ctx);
            }
            session.focus = true;
        } else {
            let mut session = Session::new(self.next_id, Some(folder));
            session.start(&ctx);
            self.show(session);
        }
    }

    fn reopen(&mut self, past: &Past) {
        self.show(Session::saved(self.next_id, past, &self.shared.ctx));
    }

    fn pick_folder(&mut self) {
        let dialog = || rfd::FileDialog::new().pick_folder();
        self.shared.picking = Some(background(&self.shared.ctx, dialog));
    }

    fn list_past(&mut self) {
        self.listing = Some(background(&self.shared.ctx, history::list));
    }

    fn receive(&mut self) {
        let mut ended = false;
        for (i, session) in self.sessions.iter_mut().enumerate() {
            ended |= session.receive(&mut self.shared) && i == self.current;
        }
        if let Some(changes) = &mut self.changes {
            changes.receive(&self.shared.ctx);
            if ended {
                changes.refresh(&self.shared.ctx);
            }
        }
        if let Some(past) = self.listing.as_ref().and_then(|rx| rx.try_recv().ok()) {
            self.listing = None;
            self.past = past;
        }
        let picked = self
            .shared
            .picking
            .as_ref()
            .and_then(|rx| rx.try_recv().ok());
        if let Some(picked) = picked {
            self.shared.picking = None;
            if let Some(folder) = picked {
                self.open(folder);
            }
        }
        self.rest();
    }

    /// Stops CLIs nobody has used for a while, and lets go of conversations that are only on disk.
    fn rest(&mut self) {
        let mut next = None;
        for session in &mut self.sessions {
            match session.idle_in() {
                Some(left) if left.is_zero() => session.cli = None,
                Some(left) => next = next.into_iter().chain([left]).min(),
                None => {}
            }
        }
        if let Some(left) = next {
            self.shared.ctx.request_repaint_after(left);
        }
        let (count, current) = (self.sessions.len(), self.session().id);
        self.sessions.retain(|s| s.id == current || s.in_use());
        if self.sessions.len() < count {
            let at = self.sessions.iter().position(|s| s.id == current);
            self.current = at.expect("the current session is kept");
            self.list_past();
        }
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.draw(ui);
    }
}

fn main() -> eframe::Result {
    let icon = include_bytes!("../assets/icon.png");
    let icon = eframe::icon_data::from_png_bytes(icon).expect("the icon is a PNG");
    let options = eframe::NativeOptions {
        renderer: eframe::Renderer::Glow,
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1000.0, 720.0])
            .with_min_inner_size([480.0, 360.0])
            .with_icon(icon),
        ..Default::default()
    };
    eframe::run_native(
        "Nimblet",
        options,
        Box::new(|cc| {
            style::install(&cc.egui_ctx);
            glass::install(&cc.egui_ctx, cc.gl.as_ref());
            let mut app = App::new(cc.egui_ctx.clone());
            recent::move_in();
            app.shelf = organize::Shelf::load();
            app.shared.recent = recent::load();
            app.list_past();
            let folder = std::env::args_os().nth(1).map(PathBuf::from);
            if let Some(folder) = folder.or_else(|| app.shared.recent.first().cloned()) {
                app.open(folder);
            }
            Ok(Box::new(app))
        }),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use chat::Item;
    use serde_json::json;

    /// Draws one frame and returns the texts it painted.
    fn frame(ctx: &egui::Context, app: &mut App, time: f64, scroll: f32) -> Vec<String> {
        let mut input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(800.0, 600.0),
            )),
            time: Some(time),
            ..Default::default()
        };
        input
            .events
            .push(egui::Event::PointerMoved(egui::pos2(300.0, 250.0)));
        if scroll != 0.0 {
            input.events.push(egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: egui::vec2(0.0, scroll),
                phase: egui::TouchPhase::Move,
                modifiers: egui::Modifiers::NONE,
                source: egui::MouseWheelSource::Unknown,
            });
        }
        let mut output = ctx.run_ui(input, |ui| app.draw(ui));
        // Nothing is painted here, and egui panics in debug builds if textures are dropped unused.
        output.textures_delta.clear();
        let texts = output.shapes.iter().filter_map(|s| match &s.shape {
            egui::Shape::Text(t) => Some(t.galley.text().to_owned()),
            _ => None,
        });
        texts.collect()
    }

    #[test]
    fn long_chats_draw_only_what_is_visible_and_scroll_to_both_ends() {
        let ctx = egui::Context::default();
        style::install(&ctx);
        let mut app = App::new(ctx.clone());
        for i in 0..500 {
            app.session()
                .chat
                .items
                .push(Item::User(format!("question {i}.")));
            app.session()
                .chat
                .items
                .push(Item::Assistant("The quick brown fox. ".repeat(80)));
        }
        let mut time = 0.0;
        let mut run = |app: &mut App, frames: usize, scroll: f32| {
            let mut seen = Vec::new();
            for _ in 0..frames {
                time += 0.016;
                seen = frame(&ctx, app, time, scroll);
                assert!(seen.len() < 60, "{} texts laid out", seen.len());
            }
            seen
        };
        let has = |seen: &[String], what: &str| seen.iter().any(|t| t.contains(what));

        assert!(
            has(&run(&mut app, 5, 0.0), "question 499."),
            "opens at the newest message"
        );
        run(&mut app, 400, 500.0);
        assert!(
            has(&run(&mut app, 60, 0.0), "question 0."),
            "reaches the first message"
        );
        run(&mut app, 400, -500.0);
        assert!(
            has(&run(&mut app, 60, 0.0), "question 499."),
            "returns to the newest message"
        );
        run(&mut app, 100, 500.0);
        assert!(!has(&run(&mut app, 60, 0.0), "question 499."));
        app.session().jump = Some(0.0);
        assert!(
            has(&run(&mut app, 10, 0.0), "question 499."),
            "jumps to the newest message"
        );
        assert_eq!(app.session().jump, None);
    }

    /// Draws a frame with `events` and returns each painted text with its middle.
    fn painted(
        app: &mut App,
        time: &mut f64,
        events: Vec<egui::Event>,
    ) -> Vec<(String, egui::Pos2)> {
        *time += 0.05;
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1000.0, 720.0),
            )),
            time: Some(*time),
            events,
            ..Default::default()
        };
        let ctx = app.shared.ctx.clone();
        let mut output = ctx.run_ui(input, |ui| app.draw(ui));
        output.textures_delta.clear();
        let texts = output.shapes.iter().filter_map(|s| match &s.shape {
            egui::Shape::Text(t) => Some((
                t.galley.text().to_owned(),
                t.visual_bounding_rect().center(),
            )),
            _ => None,
        });
        texts.collect()
    }

    /// Clicks the first text that contains `label`, then lets animations finish.
    fn click(app: &mut App, time: &mut f64, label: &str) -> Vec<String> {
        let texts = painted(app, time, vec![]);
        let exact = texts.iter().find(|(text, _)| text == label);
        let found = exact.or_else(|| texts.iter().find(|(text, _)| text.contains(label)));
        let pos = found
            .unwrap_or_else(|| panic!("no {label:?} in {texts:?}"))
            .1;
        press(app, time, pos)
    }

    fn press(app: &mut App, time: &mut f64, pos: egui::Pos2) -> Vec<String> {
        painted(app, time, vec![egui::Event::PointerMoved(pos)]);
        for pressed in [true, false] {
            let button = egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            painted(app, time, vec![button]);
        }
        for _ in 0..10 {
            painted(app, time, vec![]);
        }
        painted(app, time, vec![])
            .into_iter()
            .map(|(text, _)| text)
            .collect()
    }

    #[test]
    fn the_folder_menu_opens_on_both_screens() {
        for started in [false, true] {
            let ctx = egui::Context::default();
            style::install(&ctx);
            let mut app = App::new(ctx);
            app.session().folder = Some(PathBuf::from(r"C:\work\project"));
            app.shared.recent = vec![
                PathBuf::from(r"C:\work\project"),
                PathBuf::from(r"C:\work\other"),
            ];
            if started {
                app.session().chat.push(Item::User("hello".to_owned()));
            }
            let mut time = 0.0;
            painted(&mut app, &mut time, vec![]);
            let texts = click(&mut app, &mut time, "project");
            assert!(
                ["other", "Open folder"]
                    .iter()
                    .all(|x| texts.iter().any(|t| t.contains(x))),
                "{started}: {texts:?}"
            );
        }
    }

    fn key(key: egui::Key, modifiers: egui::Modifiers) -> Vec<egui::Event> {
        let event = |pressed| egui::Event::Key {
            key,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers,
        };
        vec![event(true), event(false)]
    }

    #[test]
    fn shift_enter_adds_a_line() {
        let ctx = egui::Context::default();
        style::install(&ctx);
        let mut app = App::new(ctx);
        let mut time = 0.0;
        painted(&mut app, &mut time, vec![]);
        painted(
            &mut app,
            &mut time,
            vec![egui::Event::Text("one".to_owned())],
        );
        let shift = key(egui::Key::Enter, egui::Modifiers::SHIFT);
        painted(&mut app, &mut time, shift);
        painted(
            &mut app,
            &mut time,
            vec![egui::Event::Text("two".to_owned())],
        );
        assert_eq!(app.session().draft, "one\ntwo");
        let plain = key(egui::Key::Enter, egui::Modifiers::NONE);
        painted(&mut app, &mut time, plain);
        assert_eq!(
            app.session().draft,
            "one\ntwo",
            "Enter sends instead of adding a line"
        );
    }

    #[test]
    fn the_copy_button_copies_only_the_code() {
        let ctx = egui::Context::default();
        style::install(&ctx);
        ctx.enable_accesskit();
        let mut app = App::new(ctx.clone());
        let reply = "Run this:\n\n```sh\ncargo build\n```\nThen wait.";
        app.session().chat.push(Item::Assistant(reply.to_owned()));
        let mut run = |time: f64, events| {
            let size = egui::vec2(1000.0, 720.0);
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
                time: Some(time),
                events,
                ..Default::default()
            };
            let mut output = ctx.run_ui(input, |ui| app.draw(ui));
            output.textures_delta.clear();
            output.platform_output
        };
        run(0.0, vec![]);
        let tree = run(0.1, vec![]).accesskit_update.unwrap();
        let mut nodes = tree.nodes.iter().map(|(_, node)| node);
        let button = nodes.find(|n| n.label() == Some("Copy code")).unwrap();
        let at = button.bounds().unwrap();
        let pos = egui::pos2((at.x0 + at.x1) as f32 / 2.0, (at.y0 + at.y1) as f32 / 2.0);
        run(0.2, vec![egui::Event::PointerMoved(pos)]);
        let mut commands = Vec::new();
        for (time, pressed) in [(0.3, true), (0.4, false)] {
            let event = egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            commands.extend(run(time, vec![event]).commands);
        }
        let copied = egui::OutputCommand::CopyText("cargo build".to_owned());
        assert!(commands.contains(&copied), "{commands:?}");
    }

    #[test]
    fn typing_never_answers_a_permission_prompt() {
        let ctx = egui::Context::default();
        style::install(&ctx);
        let mut app = App::new(ctx);
        app.session().chat.user("hello", 0);
        app.session().chat.apply(&serde_json::json!({
            "type": "control_request",
            "request_id": "1",
            "request": {"subtype": "can_use_tool", "tool_name": "Bash", "input": {"command": "ls"}},
        }));
        let mut time = 0.0;
        painted(&mut app, &mut time, vec![]);
        for k in [egui::Key::Enter, egui::Key::Space, egui::Key::Y] {
            painted(&mut app, &mut time, key(k, egui::Modifiers::NONE));
            painted(&mut app, &mut time, vec![]);
        }
        assert_eq!(app.session().chat.pending.len(), 1);
        // The same prompt does go away when Allow is clicked.
        click(&mut app, &mut time, "Allow");
        assert!(app.session().chat.pending.is_empty());
    }

    /// Types into the message box.
    fn write(app: &mut App, time: &mut f64, text: &str) {
        painted(app, time, vec![egui::Event::Text(text.to_owned())]);
        painted(app, time, vec![]);
    }

    fn commands(names: &[&str]) -> Vec<Command> {
        let command = |name: &&str| Command {
            name: (*name).to_owned(),
            description: format!("about {name}"),
        };
        names.iter().map(command).collect()
    }

    #[test]
    fn slash_commands_are_found_and_completed() {
        let ctx = egui::Context::default();
        style::install(&ctx);
        let mut app = App::new(ctx);
        app.shared.commands = commands(&["code-review", "compact", "review"]);
        let mut time = 0.0;
        painted(&mut app, &mut time, vec![]);
        write(&mut app, &mut time, "/rev");
        let names: Vec<_> = app
            .shared
            .matching("rev")
            .iter()
            .map(|c| c.name.clone())
            .collect();
        assert_eq!(names, ["review", "code-review"]);
        let none = egui::Modifiers::NONE;
        painted(&mut app, &mut time, key(egui::Key::ArrowDown, none));
        painted(&mut app, &mut time, key(egui::Key::Enter, none));
        painted(&mut app, &mut time, vec![]);
        assert_eq!(app.session().draft, "/code-review ");
        // The cursor is after the command, ready for its arguments.
        write(&mut app, &mut time, "42");
        assert_eq!(app.session().draft, "/code-review 42");
    }

    /// Presses `pressed` and returns whether that would stop the reply.
    fn escape_stops(app: &mut App, time: &mut f64, pressed: egui::Key) -> bool {
        *time += 0.05;
        let size = egui::vec2(1000.0, 720.0);
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
            time: Some(*time),
            events: key(pressed, egui::Modifiers::NONE),
            ..Default::default()
        };
        let mut stops = false;
        let ctx = app.shared.ctx.clone();
        let mut output = ctx.run_ui(input, |ui| {
            stops |= app.stops(ui.ctx());
            app.draw(ui);
        });
        output.textures_delta.clear();
        stops
    }

    #[test]
    fn chats_are_pinned_named_grouped_archived_and_found() {
        let ctx = egui::Context::default();
        style::install(&ctx);
        let mut app = App::new(ctx);
        let past = |id: &str, title: &str| Past::sample(id, title, r"C:\work\site");
        app.past = vec![past("a", "alpha"), past("b", "beta"), past("c", "gamma")];
        let mut time = 0.0;
        let none = egui::Modifiers::NONE;
        painted(&mut app, &mut time, vec![]);
        // Opens the menu of the chat called `title` with its button.
        let menu = |app: &mut App, time: &mut f64, title: &str| {
            let texts = painted(app, time, vec![]);
            let row = texts.iter().find(|(text, _)| text == title);
            let y = row.unwrap_or_else(|| panic!("no {title} in {texts:?}")).1.y;
            press(app, time, egui::pos2(224.0, y));
        };
        let order = |app: &mut App, time: &mut f64, names: &[&str]| {
            let texts = painted(app, time, vec![]);
            let at = |name: &&str| texts.iter().position(|(t, _)| t == name);
            let places: Vec<_> = names.iter().map(at).collect();
            assert!(places.iter().all(Option::is_some), "{names:?} in {texts:?}");
            assert!(places.is_sorted(), "{names:?} in {texts:?}");
        };
        let shows = |app: &mut App, time: &mut f64, name: &str| {
            painted(app, time, vec![]).iter().any(|(t, _)| t == name)
        };

        order(&mut app, &mut time, &["site", "alpha", "beta", "gamma"]);
        menu(&mut app, &mut time, "gamma");
        click(&mut app, &mut time, "Pin");
        order(&mut app, &mut time, &["Pinned", "gamma", "site", "alpha"]);

        // Escape leaves a name as it was, and does not stop the reply being written.
        app.session().chat.user("hello", 0);
        for (end, name) in [(egui::Key::Escape, "beta"), (egui::Key::Enter, "delta")] {
            menu(&mut app, &mut time, "beta");
            click(&mut app, &mut time, "Rename");
            write(&mut app, &mut time, "delta");
            assert!(!escape_stops(&mut app, &mut time, end));
            let texts = painted(&mut app, &mut time, vec![]);
            assert!(texts.iter().any(|(t, _)| t == name), "{name}: {texts:?}");
            assert!(app.naming.is_none());
        }
        assert_eq!(app.session().draft, "");

        menu(&mut app, &mut time, "alpha");
        click(&mut app, &mut time, "Move to group");
        click(&mut app, &mut time, "New group…");
        write(&mut app, &mut time, "Work");
        painted(&mut app, &mut time, key(egui::Key::Enter, none));
        order(
            &mut app,
            &mut time,
            &["Pinned", "gamma", "Work", "alpha", "site", "delta"],
        );
        click(&mut app, &mut time, "Work");
        assert!(!shows(&mut app, &mut time, "alpha"), "folded");
        click(&mut app, &mut time, "Work");
        assert!(shows(&mut app, &mut time, "alpha"));

        menu(&mut app, &mut time, "delta");
        click(&mut app, &mut time, "Archive");
        assert!(shows(&mut app, &mut time, "Archived"));
        assert!(!shows(&mut app, &mut time, "delta"));
        click(&mut app, &mut time, "Search chats");
        write(&mut app, &mut time, "DEL");
        assert!(shows(&mut app, &mut time, "delta"), "also in the archive");
        assert!(!shows(&mut app, &mut time, "alpha"));

        // Escape first clears the search, then leaves it, and only then stops the reply.
        for stops in [false, false, true] {
            assert_eq!(escape_stops(&mut app, &mut time, egui::Key::Escape), stops);
            painted(&mut app, &mut time, vec![]);
            assert!(shows(&mut app, &mut time, "alpha"));
        }
    }

    #[test]
    fn the_mode_and_model_menus_list_their_choices() {
        let ctx = egui::Context::default();
        style::install(&ctx);
        let mut app = App::new(ctx);
        app.shared.models = vec![Model {
            value: "opus".to_owned(),
            name: "Opus 9".to_owned(),
            resolved: "claude-opus-9".to_owned(),
            older: false,
            efforts: vec!["low".to_owned(), "xhigh".to_owned()],
        }];
        let day = json!({"utilization": 0.25, "resetsAt": 0});
        let windows = json!({"five_hour": day, "seven_day": day});
        app.shared
            .learn(&json!({"rate_limit_info": {"unifiedWindows": windows}}));
        let mut time = 0.0;
        painted(&mut app, &mut time, vec![]);
        for (menu, choice) in [("Ask first", "Accept edits"), ("Model", "Opus 9")] {
            let texts = click(&mut app, &mut time, menu);
            assert!(texts.iter().any(|t| t.contains(choice)), "{texts:?}");
            click(&mut app, &mut time, menu);
        }
        let texts = click(&mut app, &mut time, "Usage 25%");
        assert!(texts.iter().any(|t| t == "Weekly limit"), "{texts:?}");
        click(&mut app, &mut time, "Usage 25%");
        app.session().chat.model = "claude-opus-9[1m]".to_owned();
        click(&mut app, &mut time, "Opus 9");
        click(&mut app, &mut time, "Effort");
        click(&mut app, &mut time, "Extra");
        assert_eq!(app.session().effort.as_deref(), Some("xhigh"));
    }

    #[test]
    fn pasted_pictures_are_attached_and_can_be_removed() {
        let ctx = egui::Context::default();
        style::install(&ctx);
        let mut app = App::new(ctx);
        let mut time = 0.0;
        painted(&mut app, &mut time, vec![]);
        let image = egui::ColorImage::filled([40, 30], egui::Color32::RED);
        let paste = egui::Event::PasteImage(std::sync::Arc::new(image));
        painted(&mut app, &mut time, vec![paste]);
        assert_eq!(app.session().images.len(), 1);
        click(&mut app, &mut time, "Image 40×30");
        assert!(app.session().images.is_empty());
    }

    #[test]
    fn conversations_are_listed_and_switched() {
        let ctx = egui::Context::default();
        style::install(&ctx);
        let mut app = App::new(ctx);
        app.session().chat.push(Item::User("first one".to_owned()));
        app.session().draft = "unsent".to_owned();
        let mut other = Session::new(app.next_id, None);
        other.chat.push(Item::User("second one".to_owned()));
        app.show(other);
        let mut time = 0.0;
        painted(&mut app, &mut time, vec![]);
        assert_eq!(app.current, 1);
        click(&mut app, &mut time, "first one");
        assert_eq!(app.session().title(), "first one");
        assert_eq!(app.session().draft, "unsent");
        // The second has no process and nothing unsent, so it is not kept in memory.
        assert_eq!(app.sessions.len(), 1);
    }

    #[test]
    fn changes_are_shown_and_fold() {
        let ctx = egui::Context::default();
        style::install(&ctx);
        let mut app = App::new(ctx);
        app.session().folder = Some(PathBuf::from(r"C:\work"));
        app.session().chat.push(Item::User("hello".to_owned()));
        let line = (tool::Mark::Added, "a new line".to_owned());
        app.changes = Some(Changes {
            folder: PathBuf::from(r"C:\work"),
            loading: None,
            stale: false,
            files: Ok(vec![Changed {
                path: "src/a.rs".to_owned(),
                added: 5000,
                removed: 0,
                lines: vec![line; 5000],
                open: true,
            }]),
        });
        let mut time = 0.0;
        painted(&mut app, &mut time, vec![]);
        let count = |texts: &[String]| texts.iter().filter(|t| t.contains("a new line")).count();
        let texts: Vec<_> = painted(&mut app, &mut time, vec![])
            .into_iter()
            .map(|t| t.0)
            .collect();
        assert!((5..60).contains(&count(&texts)), "{}", count(&texts));
        let texts = click(&mut app, &mut time, "src/a.rs");
        assert_eq!(count(&texts), 0);
    }

    /// Waits for the current turn to end.
    fn finish(app: &mut App) {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(90);
        while app.session().chat.busy.is_some() {
            assert!(
                std::time::Instant::now() < deadline,
                "{:?}",
                app.session().chat.items
            );
            thread::sleep(std::time::Duration::from_millis(20));
            app.receive();
        }
    }

    #[test]
    #[ignore]
    fn a_resting_conversation_stops_and_wakes_with_its_memory() {
        let dir = std::env::temp_dir().join(format!("nimblet-rest-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut app = App::new(egui::Context::default());
        let ctx = app.shared.ctx.clone();
        let session = app.session();
        session.folder = Some(dir.clone());
        session.model = Some("haiku".to_owned());
        session.start(&ctx);
        session.draft = "Remember the word pineapple. Reply ok.".to_owned();
        session.send_draft();
        finish(&mut app);
        assert!(app.shared.models.len() > 2 && app.shared.commands.len() > 2);
        app.receive();
        assert!(app.session().cli.is_some(), "still fresh");

        let long_ago = std::time::Instant::now()
            .checked_sub(session::IDLE)
            .unwrap();
        app.session().touched = long_ago;
        app.session().chat.background = 1;
        app.receive();
        assert!(
            app.session().cli.is_some(),
            "background work is not interrupted"
        );
        app.session().chat.background = 0;
        app.receive();
        assert!(app.session().cli.is_none(), "resting");

        // The same conversation as the list of saved ones shows it.
        let id = app.session().chat.session.clone();
        let past = history::list()
            .into_iter()
            .find(|p| Some(&p.id) == id.as_ref());
        let past = past.expect("listed");
        assert_eq!(past.folder, dir);
        assert!(past.title.contains("pineapple"), "{}", past.title);
        app.reopen(&past);
        while app.session().loading.is_some() {
            app.receive();
        }
        assert!(app.session().cli.is_none(), "reading starts nothing");
        let first = Item::User("Remember the word pineapple. Reply ok.".to_owned());
        assert_eq!(app.session().chat.items[0], first);

        let session = app.session();
        session.model = Some("haiku".to_owned());
        session.draft = "Which word? Reply with only it.".to_owned();
        session.wake(&ctx);
        session.send_draft();
        finish(&mut app);
        let last = format!("{:?}", app.session().chat.items.last()).to_lowercase();
        drop(app);
        history::forget(&dir);
        assert!(last.contains("pineapple"), "{last}");
    }
}
