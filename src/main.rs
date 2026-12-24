#![cfg_attr(not(test), windows_subsystem = "windows")]

mod chat;
mod cli;
mod recent;
mod style;
mod tool;
mod view;

use chat::{Chat, Item};
use cli::{Cli, Event};
use eframe::egui;
use fastframe_ui::QuestionnaireState;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, channel};

struct App {
    ctx: egui::Context,
    chat: Chat,
    cli: Option<Cli>,
    folder: Option<PathBuf>,
    recent: Vec<PathBuf>,
    /// Set while the folder dialog is open.
    picking: Option<Receiver<Option<PathBuf>>>,
    draft: String,
    /// Put the cursor in the message box on the next frame.
    focus: bool,
    /// The form for the question being asked, with its request id.
    form: Option<(String, QuestionnaireState)>,
    /// Row heights at `rows_width`: measured once shown, estimated before that.
    rows: Vec<f32>,
    rows_width: f32,
}

impl App {
    fn new(ctx: egui::Context) -> Self {
        Self {
            ctx,
            chat: Chat::default(),
            cli: None,
            folder: None,
            recent: Vec::new(),
            picking: None,
            draft: String::new(),
            focus: true,
            form: None,
            rows: Vec::new(),
            rows_width: 0.0,
        }
    }

    /// Starts an empty conversation in `folder`.
    fn open(&mut self, folder: PathBuf) {
        recent::add(&mut self.recent, &folder);
        // Losing the list of recent folders is not worth interrupting anyone for.
        let _ = recent::save(&self.recent);
        self.folder = Some(folder);
        self.chat = Chat::default();
        self.start(&[]);
    }

    /// Starts the CLI again and carries on with the same conversation when it can.
    fn restart(&mut self) {
        // Taken, so that a session that cannot be resumed is not tried twice.
        let note = match self.chat.session.take() {
            Some(id) => {
                self.start(&["--resume", &id]);
                "Restarted"
            }
            None => {
                self.start(&[]);
                "Restarted. Claude does not remember the messages above."
            }
        };
        if self.cli.is_some() {
            self.chat.push(Item::Note(note.to_owned()));
        }
    }

    fn start(&mut self, args: &[&str]) {
        // The old process has to be gone before a new one uses the same conversation.
        self.cli = None;
        self.form = None;
        self.focus = true;
        let Some(folder) = &self.folder else { return };
        let Some(exe) = cli::find_claude() else {
            self.chat
                .stopped("Claude Code is not installed, or not on PATH.");
            return;
        };
        let ctx = self.ctx.clone();
        match Cli::spawn(&exe, folder, args, move || ctx.request_repaint()) {
            Ok(cli) => self.cli = Some(cli),
            Err(e) => self.chat.stopped(&e.to_string()),
        }
    }

    fn pick_folder(&mut self) {
        let (tx, rx) = channel();
        let ctx = self.ctx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(rfd::FileDialog::new().pick_folder());
            ctx.request_repaint();
        });
        self.picking = Some(rx);
    }

    fn send_draft(&mut self) {
        if self.cli.is_none() || self.chat.busy.is_some() || self.draft.trim().is_empty() {
            return;
        }
        let text = std::mem::take(&mut self.draft);
        self.chat.user(&text);
        self.tell(|c| c.prompt(&text));
        self.focus = true;
    }

    /// Runs `f` on the CLI. A failure means its input is closed, so it has stopped.
    fn tell(&mut self, f: impl FnOnce(&mut Cli) -> std::io::Result<()>) {
        if let Some(cli) = &mut self.cli
            && let Err(e) = f(cli)
        {
            self.cli = None;
            self.chat.stopped(&e.to_string());
        }
    }

    fn receive(&mut self) {
        while let Some(event) = self.cli.as_ref().and_then(|c| c.events.try_recv().ok()) {
            match event {
                Event::Message(m) => {
                    if let Some(reply) = self.chat.apply(&m) {
                        self.tell(|c| c.send(&reply));
                    }
                }
                Event::Exited(stderr) => {
                    self.cli = None;
                    self.chat.stopped(&stderr);
                }
            }
        }
        if let Some(picked) = self.picking.as_ref().and_then(|rx| rx.try_recv().ok()) {
            self.picking = None;
            if let Some(folder) = picked {
                self.open(folder);
            }
        }
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.draw(ui);
    }
}

fn main() -> eframe::Result {
    let options = eframe::NativeOptions {
        renderer: eframe::Renderer::Glow,
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1000.0, 720.0])
            .with_min_inner_size([480.0, 360.0]),
        ..Default::default()
    };
    eframe::run_native(
        "Claude Native",
        options,
        Box::new(|cc| {
            style::install(&cc.egui_ctx);
            let mut app = App::new(cc.egui_ctx.clone());
            app.recent = recent::load();
            let folder = std::env::args_os().nth(1).map(PathBuf::from);
            if let Some(folder) = folder.or_else(|| app.recent.first().cloned()) {
                app.open(folder);
            }
            Ok(Box::new(app))
        }),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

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
            app.chat.items.push(Item::User(format!("question {i}.")));
            app.chat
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
        let ctx = app.ctx.clone();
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
        let found = texts.iter().find(|(text, _)| text.contains(label));
        let pos = found
            .unwrap_or_else(|| panic!("no {label:?} in {texts:?}"))
            .1;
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
            app.folder = Some(PathBuf::from(r"C:\work\project"));
            app.recent = vec![
                PathBuf::from(r"C:\work\project"),
                PathBuf::from(r"C:\work\other"),
            ];
            if started {
                app.chat.push(Item::User("hello".to_owned()));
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
        assert_eq!(app.draft, "one\ntwo");
        let plain = key(egui::Key::Enter, egui::Modifiers::NONE);
        painted(&mut app, &mut time, plain);
        assert_eq!(
            app.draft, "one\ntwo",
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
        app.chat.push(Item::Assistant(reply.to_owned()));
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
        app.chat.user("hello");
        app.chat.apply(&serde_json::json!({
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
        assert_eq!(app.chat.pending.len(), 1);
        // The same prompt does go away when Allow is clicked.
        click(&mut app, &mut time, "Allow");
        assert!(app.chat.pending.is_empty());
    }
}
