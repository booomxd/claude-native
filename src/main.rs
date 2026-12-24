#![cfg_attr(not(test), windows_subsystem = "windows")]

mod chat;
mod cli;

use chat::{Chat, Item};
use cli::{Cli, Event};
use eframe::egui::{self, Color32, RichText};
use fastframe_ui::Button;

struct App {
    chat: Chat,
    cli: Option<Cli>,
    draft: String,
    /// Row heights at `rows_width`: measured once shown, estimated before that.
    rows: Vec<f32>,
    rows_width: f32,
}

impl App {
    fn new(ctx: egui::Context) -> Self {
        let mut chat = Chat::default();
        let started = std::env::args_os()
            .nth(1)
            .map_or_else(std::env::current_dir, |dir| Ok(dir.into()))
            .and_then(|dir| {
                let exe = cli::find_claude()
                    .ok_or(std::io::Error::other("claude.exe was not found on PATH"))?;
                Cli::spawn(&exe, &dir, &[], move || ctx.request_repaint())
            });
        let cli = started
            .map_err(|e| {
                chat.items
                    .push(Item::Note(format!("Could not start Claude Code: {e}")))
            })
            .ok();
        Self {
            chat,
            cli,
            draft: String::new(),
            rows: Vec::new(),
            rows_width: 0.0,
        }
    }

    /// Runs `f` on the CLI and shows a failure in the chat.
    fn tell(&mut self, f: impl FnOnce(&mut Cli) -> std::io::Result<()>) {
        if let Some(cli) = &mut self.cli
            && let Err(e) = f(cli)
        {
            self.chat
                .items
                .push(Item::Note(format!("Could not reach Claude Code: {e}")));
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
                    self.chat.exited(&stderr);
                    self.cli = None;
                }
            }
        }
    }

    fn permission(&mut self, ui: &mut egui::Ui) {
        let Some(p) = self.chat.pending.front() else {
            return;
        };
        ui.separator();
        ui.label(RichText::new(format!("Allow {}?", p.tool)).strong());
        egui::ScrollArea::vertical()
            .id_salt("input")
            .max_height(200.0)
            .show(ui, |ui| {
                ui.monospace(serde_json::to_string_pretty(&p.input).unwrap_or_default());
            });
        let answer = ui
            .horizontal(|ui| {
                let allow = ui.add(Button::primary("Allow")).clicked();
                let deny = ui.add(Button::destructive("Deny")).clicked();
                if deny {
                    Some(false)
                } else {
                    allow.then_some(true)
                }
            })
            .inner;
        if let Some(reply) = answer.and_then(|allow| self.chat.answer(allow)) {
            self.tell(|c| c.send(&reply));
        }
    }

    fn composer(&mut self, ui: &mut egui::Ui) {
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            let ready = self.cli.is_some() && !self.chat.busy;
            let width = ui.available_width() - 90.0;
            let field = ui.add(
                egui::TextEdit::singleline(&mut self.draft)
                    .hint_text("Message Claude Code")
                    .desired_width(width),
            );
            let entered = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            if self.chat.busy {
                if ui.add(Button::new("Stop")).clicked() {
                    self.tell(Cli::interrupt);
                }
            } else if (ui.add_enabled(ready, Button::primary("Send")).clicked() || entered && ready)
                && !self.draft.trim().is_empty()
            {
                let text = std::mem::take(&mut self.draft);
                self.chat.user(&text);
                self.tell(|c| c.prompt(&text));
                field.request_focus();
            }
        });
        ui.add_space(6.0);
    }
}

impl App {
    fn draw(&mut self, ui: &mut egui::Ui) {
        self.receive();
        egui::Panel::bottom("composer").show(ui, |ui| {
            self.permission(ui);
            self.composer(ui);
        });
        egui::CentralPanel::default().show(ui, |ui| {
            egui::ScrollArea::vertical()
                .auto_shrink(false)
                .stick_to_bottom(true)
                .show(ui, |ui| {
                    let width = ui.available_width();
                    if self.rows_width != width {
                        self.rows_width = width;
                        self.rows.clear();
                    }
                    self.rows.truncate(self.chat.items.len());
                    for (i, item) in self.chat.items.iter().enumerate() {
                        if i == self.rows.len() {
                            self.rows.push(estimated_height(item.text(), width));
                        }
                        // Laying out every message each frame costs hundreds of MB in a long chat.
                        let row = egui::Rect::from_min_size(
                            ui.cursor().min,
                            egui::vec2(width, self.rows[i]),
                        );
                        if !ui.is_rect_visible(row) {
                            ui.allocate_space(egui::vec2(0.0, self.rows[i]));
                            ui.add_space(6.0);
                            continue;
                        }
                        let shown = ui.label(match item {
                            Item::User(t) => RichText::new(format!("You: {t}")).strong(),
                            Item::Assistant(t) => RichText::new(t),
                            Item::Tool(t) => RichText::new(t).monospace().weak(),
                            Item::ToolError(t) => {
                                RichText::new(t).monospace().color(Color32::LIGHT_RED)
                            }
                            Item::Note(t) => RichText::new(t).italics().weak(),
                        });
                        self.rows[i] = shown.rect.height();
                        ui.add_space(6.0);
                    }
                });
        });
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.draw(ui);
    }
}

/// Close enough to place a message that has not been on screen yet.
fn estimated_height(text: &str, width: f32) -> f32 {
    let per_line = (width / 7.0).max(1.0) as usize;
    text.lines()
        .map(|line| line.len() / per_line + 1)
        .sum::<usize>()
        .max(1) as f32
        * 15.0
}

fn main() -> eframe::Result {
    let options = eframe::NativeOptions {
        renderer: eframe::Renderer::Glow,
        ..Default::default()
    };
    eframe::run_native(
        "Claude Native",
        options,
        Box::new(|cc| Ok(Box::new(App::new(cc.egui_ctx.clone())))),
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
        let mut app = App {
            chat: Chat::default(),
            cli: None,
            draft: String::new(),
            rows: Vec::new(),
            rows_width: 0.0,
        };
        for i in 0..500 {
            app.chat.items.push(Item::User(format!("question {i}.")));
            app.chat
                .items
                .push(Item::Assistant("The quick brown fox. ".repeat(80)));
        }
        let ctx = egui::Context::default();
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
}
