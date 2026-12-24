//! Draws the window.

use crate::changes::Changed;
use crate::chat::{Item, Question, Tool};
use crate::cli::Cli;
use crate::history::{self, Past};
use crate::image::Picture;
use crate::session::{Command, Session};
use crate::style::{
    self, ACCENT, ACCENT_TEXT, BUBBLE, CODE, EDGE, FIELD, GREEN, MUTED, PAGE, RED, SIDE, TEXT,
};
use crate::tool::{self, Line, Mark};
use crate::{App, Changes, Shared};
use eframe::egui::{
    self, Align, Color32, CursorIcon, Frame, Key, Label, Layout, Margin, RichText, ScrollArea,
    Sense, Stroke, TextStyle, TextWrapMode, Ui, vec2,
};
use fastframe_ui::{
    Button, DropdownButton, Icon, Menu, MenuItem, Questionnaire, QuestionnaireChoice,
    QuestionnaireInput, QuestionnaireItem, QuestionnaireState, TextView, Textarea, input_styles,
    motion,
};
use serde_json::{Map, Value};
use std::path::{Path, PathBuf};
use std::time::Instant;

/// Widest the conversation gets, so lines stay readable.
const COLUMN: f32 = 760.0;
const GAP: f32 = 14.0;
const SMALL: f32 = 12.5;
const LOGIN: &str = "claude auth login";

enum Answer {
    Permission(bool),
    Questions(Map<String, Value>),
}

/// What a conversation asks of the app around it.
enum Action {
    Open(PathBuf),
    PickFolder,
}

/// The CLI's name for a mode, its label, and what it means.
const MODES: [(&str, &str, &str); 4] = [
    ("default", "Ask first", "asks before changes and commands"),
    ("acceptEdits", "Accept edits", "edits files without asking"),
    ("plan", "Plan", "looks and plans, changes nothing"),
    ("auto", "Auto", "Claude decides what is safe"),
];

impl App {
    pub fn draw(&mut self, ui: &mut Ui) {
        self.receive();
        let width = ui.available_width();
        let sidebar = self.sidebar.unwrap_or(width >= 860.0);
        if ui.input(|i| i.key_pressed(Key::Escape)) && self.session().chat.busy.is_some() {
            self.session().tell(Cli::interrupt);
        }
        if sidebar {
            self.sidebar(ui, width);
        }
        self.header(ui, sidebar);
        let page = Frame::new().fill(PAGE);
        let session = &mut self.sessions[self.current];
        let mut action = None;
        if session.blank() && self.changes.is_none() {
            egui::CentralPanel::default()
                .frame(page)
                .show(ui, |ui| action = session.welcome(ui, &self.shared));
        } else {
            egui::Panel::bottom("composer")
                .frame(page.inner_margin(Margin::symmetric(0, 8)))
                .show_separator_line(false)
                .show(ui, |ui| {
                    column(ui, |ui| {
                        session.request(ui);
                        action = session.composer(ui, 1, "Type / for commands", &self.shared);
                    });
                });
            egui::CentralPanel::default()
                .frame(page)
                .show(ui, |ui| match &mut self.changes {
                    Some(changes) => show_changes(ui, changes),
                    None => session.transcript(ui, &self.shared.ctx),
                });
        }
        match action {
            Some(Action::Open(folder)) => self.open(folder),
            Some(Action::PickFolder) => self.pick_folder(),
            None => {}
        }
    }

    fn header(&mut self, ui: &mut Ui, sidebar: bool) {
        let frame = Frame::new()
            .fill(PAGE)
            .inner_margin(Margin::symmetric(10, 6));
        egui::Panel::top("header").frame(frame).show(ui, |ui| {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let folder = self.session().folder.clone();
                let looking = self.changes.is_some();
                let button = Button::ghost("Changes").small().selected(looking);
                if ui.add_enabled(folder.is_some(), button).clicked() {
                    self.changes = folder
                        .filter(|_| !looking)
                        .map(|f| Changes::look(&f, &self.shared.ctx));
                }
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    let label = if sidebar {
                        "Hide conversations"
                    } else {
                        "Show conversations"
                    };
                    if icon_button(ui, Icon::PanelLeft, label, Color32::TRANSPARENT, true) {
                        self.sidebar = Some(!sidebar);
                    }
                    if !sidebar
                        && icon_button(ui, Icon::Plus, "New chat", Color32::TRANSPARENT, true)
                    {
                        self.new_chat();
                    }
                    let title = RichText::new(self.session().title()).color(TEXT);
                    ui.add(Label::new(title).truncate());
                });
            });
        });
    }

    fn new_chat(&mut self) {
        match self.session().folder.clone() {
            Some(folder) => self.open(folder),
            None => self.pick_folder(),
        }
    }

    fn sidebar(&mut self, ui: &mut Ui, width: f32) {
        let frame = Frame::new()
            .fill(SIDE)
            .inner_margin(Margin::symmetric(8, 8));
        egui::Panel::left("conversations")
            .exact_size((width * 0.4).min(250.0))
            .resizable(false)
            .frame(frame)
            .show(ui, |ui| {
                let size = vec2(ui.available_width(), 34.0);
                let (rect, new) = ui.allocate_exact_size(size, Sense::click());
                new.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "New chat"));
                if new.hovered() || new.has_focus() {
                    ui.painter().rect_filled(rect, 8, FIELD);
                }
                let middle = rect.left_center();
                let icon = egui::Rect::from_center_size(middle + vec2(17.0, 0.0), vec2(16.0, 16.0));
                Icon::Plus.paint(ui.painter(), icon, TEXT);
                let font = TextStyle::Body.resolve(ui.style());
                let at = middle + vec2(33.0, 0.0);
                ui.painter()
                    .text(at, egui::Align2::LEFT_CENTER, "New chat", font, TEXT);
                if new.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                    self.new_chat();
                }
                ui.add_space(6.0);
                self.conversations(ui);
            });
    }

    /// The open conversations, then the saved ones under the folder they belong to.
    fn conversations(&mut self, ui: &mut Ui) {
        enum Row<'a> {
            Heading(String, String),
            Open(usize),
            Saved(&'a Past),
        }
        let mut rows = Vec::new();
        let open = |&i: &usize| !self.sessions[i].blank();
        rows.extend((0..self.sessions.len()).rev().filter(open).map(Row::Open));
        if !rows.is_empty() {
            rows.insert(0, Row::Heading("Open".to_owned(), String::new()));
        }
        // Folders come in the order they were last used.
        let mut folders: Vec<(String, Vec<&Past>)> = Vec::new();
        for past in &self.past {
            let is_open =
                |s: &Session| [&s.chat.session, &s.opened].contains(&&Some(past.id.clone()));
            if self.sessions.iter().any(is_open) {
                continue;
            }
            // Windows does not tell capital letters apart.
            let key = past.folder.to_string_lossy().to_lowercase();
            match folders.iter_mut().find(|(folder, _)| *folder == key) {
                Some((_, saved)) => saved.push(past),
                None => folders.push((key, vec![past])),
            }
        }
        for (_, saved) in folders {
            let folder = &saved[0].folder;
            let path = folder.display().to_string();
            rows.push(Row::Heading(folder_name(folder), path));
            rows.extend(saved.into_iter().map(Row::Saved));
        }

        const ROW: f32 = 30.0;
        let (mut switch, mut reopen) = (None, None);
        ui.spacing_mut().item_spacing.y = 2.0;
        let area = ScrollArea::vertical().auto_shrink(false);
        area.show_rows(ui, ROW, rows.len(), |ui, range| {
            for row in &rows[range] {
                match row {
                    Row::Heading(name, path) => {
                        let size = vec2(ui.available_width(), ROW);
                        let bottom = Layout::left_to_right(Align::Max);
                        ui.allocate_ui_with_layout(size, bottom, |ui| {
                            ui.set_height(ROW);
                            ui.add_space(10.0);
                            let name = RichText::new(name).color(MUTED).size(SMALL);
                            let label = ui.add(Label::new(name).truncate().selectable(false));
                            if !path.is_empty() {
                                label.on_hover_text(path);
                            }
                        });
                    }
                    Row::Open(i) => {
                        let session = &self.sessions[*i];
                        let (dot, state) = if !session.chat.pending.is_empty() {
                            (ACCENT_TEXT, "Waiting")
                        } else if session.chat.busy.is_some() {
                            (GREEN, "Working…")
                        } else if session.chat.background > 0 {
                            (GREEN, "In background")
                        } else {
                            (MUTED, "")
                        };
                        let current = *i == self.current;
                        if conversation(ui, ROW, session.title(), state, Some(dot), current) {
                            switch = Some(*i);
                        }
                    }
                    Row::Saved(past) => {
                        let age = history::age(past.changed);
                        if conversation(ui, ROW, &past.title, &age, None, false) {
                            reopen = Some((*past).clone());
                        }
                    }
                }
            }
        });
        if let Some(i) = switch {
            self.switch(i);
        }
        if let Some(past) = reopen {
            self.reopen(&past);
        }
    }
}

impl Session {
    fn welcome(&mut self, ui: &mut Ui, shared: &Shared) -> Option<Action> {
        ui.add_space((ui.available_height() * 0.5 - 130.0).max(20.0));
        column(ui, |ui| {
            ui.vertical_centered(|ui| {
                ui.label(
                    RichText::new("What's up next?")
                        .font(style::heading())
                        .color(TEXT),
                );
            });
            ui.add_space(18.0);
            self.composer(ui, 3, "Describe a task or ask a question", shared)
        })
    }

    /// The commands that fit what is typed. Enter or Tab puts the highlighted one in the message box.
    fn palette(&mut self, ui: &mut Ui, shared: &Shared) {
        let Some(typed) = self
            .draft
            .strip_prefix('/')
            .filter(|t| !t.contains(char::is_whitespace))
        else {
            self.picked = 0;
            return;
        };
        if shared.commands.is_empty() {
            ui.label(RichText::new("Loading commands…").color(MUTED).size(SMALL));
            return;
        }
        let found = shared.matching(typed);
        let Some(last) = found.len().checked_sub(1) else {
            return;
        };
        let pressed = |key| ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, key));
        let (up, down) = (pressed(Key::ArrowUp), pressed(Key::ArrowDown));
        self.picked = match (up, down) {
            (true, _) => self.picked.min(last).saturating_sub(1),
            (_, true) => (self.picked + 1).min(last),
            _ => self.picked.min(last),
        };
        let mut chosen = None;
        // With the whole name typed, Enter sends it.
        if pressed(Key::Tab) || (found[self.picked].name != typed && pressed(Key::Enter)) {
            chosen = Some(self.picked);
        }
        const ROW: f32 = 26.0;
        card(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            let mut area = ScrollArea::vertical()
                .max_height(ROW * 8.0)
                .auto_shrink([false, true]);
            if up || down {
                area = area.vertical_scroll_offset((self.picked as f32 - 3.5).max(0.0) * ROW);
            }
            area.show_rows(ui, ROW, found.len(), |ui, range| {
                for i in range {
                    let size = vec2(ui.available_width(), ROW);
                    let (rect, row) = ui.allocate_exact_size(size, Sense::click());
                    let command: &Command = found[i];
                    row.widget_info(|| {
                        egui::WidgetInfo::labeled(egui::Role::Button, true, &command.name)
                    });
                    if i == self.picked || row.hovered() {
                        ui.painter().rect_filled(rect, 6, EDGE);
                    }
                    let mut line = ui.new_child(
                        egui::UiBuilder::new()
                            .max_rect(rect.shrink2(vec2(8.0, 0.0)))
                            .layout(Layout::left_to_right(Align::Center)),
                    );
                    let name = RichText::new(format!("/{}", command.name)).color(TEXT);
                    line.add(Label::new(name).selectable(false));
                    let about = RichText::new(&command.description).color(MUTED).size(SMALL);
                    line.add(Label::new(about).truncate().selectable(false));
                    if row.clicked() {
                        chosen = Some(i);
                    }
                }
            });
        });
        ui.add_space(6.0);
        if let Some(i) = chosen {
            self.draft = format!("/{} ", found[i].name);
            self.focus = true;
        }
    }

    fn pasted(&mut self, ui: &mut Ui) {
        let events = ui.input(|i| i.events.clone());
        for event in events {
            if let egui::Event::PasteImage(image) = event {
                self.images.extend(Picture::new(&image));
            }
        }
        if self.images.is_empty() {
            return;
        }
        ui.add_space(8.0);
        ui.horizontal_wrapped(|ui| {
            let mut gone = None;
            for (i, image) in self.images.iter().enumerate() {
                let [w, h] = image.size;
                let button = Button::new(format!("Image {w}×{h}  ×")).small();
                if ui.add(button).on_hover_text("Remove").clicked() {
                    gone = Some(i);
                }
            }
            if let Some(i) = gone {
                self.images.remove(i);
            }
        });
    }

    fn composer(
        &mut self,
        ui: &mut Ui,
        rows: usize,
        hint: &str,
        shared: &Shared,
    ) -> Option<Action> {
        let mut action = None;
        self.palette(ui, shared);
        let frame = Frame::new()
            .fill(FIELD)
            .stroke(Stroke::new(1.0, EDGE))
            .corner_radius(14)
            .inner_margin(Margin {
                left: 14,
                right: 8,
                top: 4,
                bottom: 4,
            });
        frame.show(ui, |ui| {
            self.pasted(ui);
            // The button sits beside the last line.
            let button = 28.0;
            let width = ui.available_width() - button - 8.0;
            let field = Textarea::new(&mut self.draft)
                .style(&input_styles::Plain)
                .auto_grow(rows, 10)
                .submit_on_enter(true)
                .focus_ring(false)
                .width(width)
                .placeholder(hint)
                .accessibility_label("Message")
                .id_salt("message")
                .show(ui);
            if std::mem::take(&mut self.focus) {
                field.response.request_focus();
                let id = field.response.id;
                let mut state =
                    egui::text_edit::TextEditState::load(ui.ctx(), id).unwrap_or_default();
                let end = egui::text::CCursor::new(self.draft.chars().count());
                let range = egui::text::CCursorRange::one(end);
                state.cursor.set_char_range(Some(range));
                state.store(ui.ctx(), id);
            }
            if !self.draft.is_empty() || !self.images.is_empty() {
                self.wake(&shared.ctx);
            }
            let line = field.response.rect;
            let corner = egui::pos2(line.left() + width + 8.0 + button, line.bottom() - 4.0);
            let place = egui::Rect::from_min_max(corner - vec2(button, button), corner);
            ui.scope_builder(egui::UiBuilder::new().max_rect(place), |ui| {
                if self.chat.busy.is_some() {
                    if icon_button(ui, Icon::Square, "Stop (Esc)", EDGE, true) {
                        self.tell(Cli::interrupt);
                    }
                    return;
                }
                let ready =
                    self.cli.is_some() && !(self.draft.trim().is_empty() && self.images.is_empty());
                let send = icon_button(ui, Icon::ArrowUp, "Send (Enter)", ACCENT, ready);
                if send || field.submitted {
                    if self.draft.trim() == "/clear" {
                        // A new conversation, so the old one stays on screen and in the list.
                        self.draft.clear();
                        action = self.folder.clone().map(Action::Open);
                    } else {
                        self.send_draft();
                    }
                }
            });
        });
        ui.add_space(4.0);
        self.footer(ui, shared).or(action)
    }

    fn footer(&mut self, ui: &mut Ui, shared: &Shared) -> Option<Action> {
        let mut action = None;
        let row = vec2(ui.available_width(), 28.0);
        // A narrow window has no room for the usage beside the folder.
        let wide = row.x >= 600.0;
        ui.allocate_ui_with_layout(row, Layout::left_to_right(Align::Center), |ui| {
            // What the menus on the right leave over, in letters.
            let room = (row.x - if wide { 530.0 } else { 270.0 }) / 8.0;
            if room >= 6.0 {
                let room = room as usize;
                action = self.folder_menu(ui, shared, room);
                let name = self.folder.as_deref().map(folder_name).unwrap_or_default();
                // The icon and the menu's arrow take about four letters.
                let left = room.saturating_sub(name.chars().count() + 4);
                if let Some(branch) = self.branch()
                    && left >= 4
                {
                    let text = RichText::new(shorten(&branch, left))
                        .color(MUTED)
                        .size(SMALL);
                    ui.label(text).on_hover_text(branch);
                }
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 16.0;
                self.mode_menu(ui);
                self.model_menu(ui, shared);
                let usage = [
                    ("Context", self.chat.context()),
                    ("5-hour limit", self.chat.limits.five_hour),
                    ("Week", self.chat.limits.week),
                ];
                for (name, share) in usage.into_iter().rev() {
                    if let Some(share) = share.filter(|_| wide) {
                        let text = format!("{name} {:.0}%", share * 100.0);
                        ui.label(RichText::new(text).color(MUTED).size(SMALL));
                    }
                }
            });
        });
        action
    }

    fn mode_menu(&mut self, ui: &mut Ui) {
        let now = self.chat.mode();
        let label = MODES.iter().find(|m| m.0 == now).map_or(now, |m| m.1);
        let mut chosen = None;
        DropdownButton::new(Button::ghost(label).small())
            .menu(Menu::new().min_width(300.0))
            .show(ui, |menu| {
                for (mode, name, about) in MODES {
                    let item = MenuItem::new(format!("{name}  –  {about}")).checked(mode == now);
                    if menu.add(item).clicked() {
                        chosen = Some(mode);
                    }
                }
            });
        if let Some(mode) = chosen {
            self.wake(ui.ctx());
            self.tell(|c| c.set_mode(mode));
        }
    }

    fn model_menu(&mut self, ui: &mut Ui, shared: &Shared) {
        let label = match model_name(&self.chat.model) {
            name if name.is_empty() => "Model".to_owned(),
            name => name,
        };
        let mut chosen = None;
        let shown = DropdownButton::new(Button::ghost(label).small())
            .menu(Menu::new().min_width(200.0))
            .show(ui, |menu| {
                if shared.models.is_empty() {
                    menu.label("Loading models…");
                }
                for older in [false, true] {
                    if older && shared.models.iter().any(|m| m.older) {
                        menu.separator();
                        menu.label("Older");
                    }
                    for model in shared.models.iter().filter(|m| m.older == older) {
                        let current = self.model.as_ref() == Some(&model.value);
                        let item = MenuItem::new(model.name.as_str()).checked(current);
                        if menu.add(item).clicked() {
                            chosen = Some(model.value.clone());
                        }
                    }
                }
            });
        if shown.inner.is_some() && shared.models.is_empty() {
            self.wake(ui.ctx());
        }
        if let Some(model) = chosen {
            self.wake(ui.ctx());
            self.tell(|c| c.set_model(&model));
            self.model = Some(model);
        }
    }

    fn folder_menu(&mut self, ui: &mut Ui, shared: &Shared, longest: usize) -> Option<Action> {
        let name = match &self.folder {
            Some(folder) => folder_name(folder),
            None => "Choose a folder".to_owned(),
        };
        let mut chosen = None;
        let mut pick = false;
        ui.spacing_mut().item_spacing.x = 0.0;
        ui.add_space(4.0);
        ui.add(Icon::Folder.size(15.0).color(MUTED));
        DropdownButton::new(Button::ghost(shorten(&name, longest)).small())
            .menu(Menu::new().min_width(260.0))
            .disabled(shared.picking.is_some())
            .show(ui, |menu| {
                if !shared.recent.is_empty() {
                    menu.label("Recent");
                }
                for folder in &shared.recent {
                    // The name goes first, because a long path is cut off at its end.
                    let path = folder.parent().unwrap_or(folder).display();
                    let label = format!("{}  –  {path}", folder_name(folder));
                    if menu.item(label).clicked() {
                        chosen = Some(folder.clone());
                    }
                }
                if !shared.recent.is_empty() {
                    menu.separator();
                }
                pick = menu.item("Open folder…").clicked();
            });
        if pick {
            return Some(Action::PickFolder);
        }
        chosen.map(Action::Open)
    }

    /// Whatever Claude is waiting for: a permission or an answer.
    fn request(&mut self, ui: &mut Ui) {
        let Some(p) = self.chat.pending.front() else {
            self.form = None;
            return;
        };
        if self.form.as_ref().is_none_or(|(id, _)| *id != p.id) {
            let form = p.questions().and_then(|q| form(&q));
            self.form = form.map(|state| (p.id.clone(), state));
        }
        let mut answer = None;
        card(ui, |ui| {
            if let Some((_, state)) = &mut self.form {
                let shown = Questionnaire::new(state).id_salt("question").show(ui);
                if let Some(done) = shown.submitted() {
                    let questions = p.questions().unwrap_or_default();
                    let answers = questions.into_iter().enumerate().filter_map(|(i, q)| {
                        let answer = done.answer(&i.to_string())?;
                        let mut parts = answer.choices().to_vec();
                        parts.extend(answer.text().filter(|t| !t.is_empty()).map(str::to_owned));
                        (!parts.is_empty()).then(|| (q.text, Value::from(parts.join(", "))))
                    });
                    let answers: Map<_, _> = answers.collect();
                    answer = Some(Answer::Questions(answers));
                }
                return;
            }
            let title = match p.tool.as_str() {
                "Bash" | "PowerShell" => "Run this command?".to_owned(),
                "Write" => "Write this file?".to_owned(),
                "Edit" => "Make this edit?".to_owned(),
                "ExitPlanMode" => "Go ahead with this plan?".to_owned(),
                _ => format!("Allow {}?", tool::summary(&p.tool, &p.input)),
            };
            ui.label(RichText::new(title).color(TEXT).strong());
            ui.add_space(6.0);
            let mut input = p.input.clone();
            if p.tool == "ExitPlanMode"
                && let Some(Value::String(plan)) =
                    input.as_object_mut().and_then(|i| i.remove("plan"))
            {
                ScrollArea::vertical()
                    .id_salt("plan")
                    .max_height(300.0)
                    .auto_shrink([false, true])
                    .show(ui, |ui| markdown(ui, &plan));
                ui.add_space(8.0);
            }
            let rest = tool::detail(&p.tool, &input);
            if !rest.is_empty() {
                code(ui, "request", &rest, 240.0);
            }
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                let allow = ui.add(Button::primary("Allow")).clicked();
                let deny = ui.add(Button::new("Deny")).clicked();
                if allow || deny {
                    answer = Some(Answer::Permission(allow && !deny));
                }
            });
        });
        ui.add_space(8.0);
        let reply = answer.and_then(|answer| match answer {
            Answer::Permission(allow) => self.chat.answer(allow),
            Answer::Questions(answers) => self.chat.answer_questions(answers),
        });
        if let Some(reply) = reply {
            self.tell(|c| c.send(&reply));
            self.focus = true;
        }
    }

    fn transcript(&mut self, ui: &mut Ui, ctx: &egui::Context) {
        if self.loading.is_some() {
            ui.centered_and_justified(|ui| ui.label(RichText::new("Loading…").color(MUTED)));
            return;
        }
        let mut restart = false;
        let mut area = ScrollArea::vertical()
            .auto_shrink(false)
            .stick_to_bottom(true);
        if let Some(to) = self.jump {
            area = area.vertical_scroll_offset(to);
        }
        let area = area.show(ui, |ui| {
            ui.add_space(GAP);
            column(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                let width = ui.available_width();
                if self.rows_width != width {
                    self.rows_width = width;
                    self.rows.clear();
                }
                let count = self.chat.items.len();
                self.rows.truncate(count);
                for (i, item) in self.chat.items.iter_mut().enumerate() {
                    if i == self.rows.len() {
                        self.rows.push(estimated_height(item, width));
                    }
                    // Laying out every message each frame costs hundreds of MB in a long chat.
                    let size = vec2(width, self.rows[i]);
                    if ui.is_rect_visible(egui::Rect::from_min_size(ui.cursor().min, size)) {
                        let last = i + 1 == count;
                        let row = ui.push_id(i, |ui| {
                            ui.set_width(width);
                            restart |= show(ui, item, last);
                        });
                        self.rows[i] = row.response.rect.height();
                    } else {
                        ui.allocate_space(size);
                    }
                    ui.add_space(GAP);
                }
                if let Some(since) = self.chat.busy {
                    working(ui, since, !self.chat.pending.is_empty());
                    ui.add_space(GAP);
                }
            });
        });
        let view = area.inner_rect;
        let end = area.content_size.y - view.height();
        let away = end - area.state.clamped_offset().y;
        if away > 120.0 {
            let middle = egui::pos2(view.center().x, view.bottom() - 24.0);
            let place = egui::Rect::from_center_size(middle, vec2(28.0, 28.0));
            ui.scope_builder(egui::UiBuilder::new().max_rect(place), |ui| {
                if icon_button(ui, Icon::ArrowDown, "Newest message", EDGE, true) {
                    self.jump = Some(end);
                }
            });
        }
        // Heights are estimates until a message is shown, so the end can move on the way there.
        self.jump = self.jump.filter(|_| away > 0.5).map(|_| end);
        if self.jump.is_some() {
            ui.ctx().request_repaint();
        }
        if restart {
            self.restart(ctx);
        }
    }
}

/// Centres `add` in a column no wider than [`COLUMN`].
fn column<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    let side = ((ui.available_width() - COLUMN) / 2.0).max(16.0);
    let margin = Margin::symmetric(side as i8, 0);
    if side <= f32::from(i8::MAX) {
        return Frame::new().inner_margin(margin).show(ui, add).inner;
    }
    // Margins stop at 127 points, so wide windows need the space added by hand.
    let mut area = ui.available_rect_before_wrap();
    area.min.x += side;
    area.max.x -= side;
    let shown = ui.scope_builder(egui::UiBuilder::new().max_rect(area), add);
    shown.inner
}

/// One row in the list of conversations. Returns whether it was clicked.
fn conversation(
    ui: &mut Ui,
    height: f32,
    title: &str,
    about: &str,
    dot: Option<Color32>,
    current: bool,
) -> bool {
    let size = vec2(ui.available_width(), height);
    let (rect, row) = ui.allocate_exact_size(size, Sense::click());
    row.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, current, title));
    if current || row.hovered() {
        let fill = if current { FIELD } else { BUBBLE };
        ui.painter().rect_filled(rect, 8, fill);
    }
    if row.has_focus() {
        let stroke = Stroke::new(1.0, ACCENT_TEXT);
        ui.painter()
            .rect_stroke(rect, 8, stroke, egui::StrokeKind::Inside);
    }
    let mut inner = rect.shrink2(vec2(10.0, 0.0));
    if let Some(color) = dot {
        let middle = inner.left_center() + vec2(3.0, 0.0);
        ui.painter().circle_filled(middle, 3.5, color);
        inner.min.x += 14.0;
    }
    let right = Layout::right_to_left(Align::Center);
    let mut line = ui.new_child(egui::UiBuilder::new().max_rect(inner).layout(right));
    let about = RichText::new(about).color(MUTED).size(11.5);
    line.add(Label::new(about).selectable(false));
    line.with_layout(Layout::left_to_right(Align::Center), |ui| {
        let title = RichText::new(title).color(TEXT);
        ui.add(Label::new(title).truncate().selectable(false));
    });
    row.on_hover_cursor(CursorIcon::PointingHand).clicked()
}

fn show_changes(ui: &mut Ui, changes: &mut Changes) {
    let files = match &mut changes.files {
        Ok(files) if !files.is_empty() => files,
        shown => {
            let text = match shown {
                _ if changes.loading.is_some() => "Loading…",
                Err(e) => e,
                Ok(_) => "Nothing has changed since the last commit.",
            };
            ui.centered_and_justified(|ui| ui.label(RichText::new(text).color(MUTED)));
            return;
        }
    };
    let frame = Frame::new().inner_margin(Margin::symmetric(14, 8));
    frame.show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        let height = 22.0;
        let mono = TextStyle::Monospace.resolve(ui.style());
        let indent = 2.0 * ui.fonts_mut(|fonts| fonts.glyph_width(&mono, ' '));
        let length = |f: &Changed| 1 + if f.open { f.lines.len() } else { 0 };
        let count = files.iter().map(length).sum();
        let view = ui.available_width();
        ScrollArea::both()
            .auto_shrink(false)
            .show_rows(ui, height, count, |ui, range| {
                ui.style_mut().wrap_mode = Some(TextWrapMode::Extend);
                let mut start = 0;
                for file in files {
                    let next = start + length(file);
                    for row in range.start.max(start)..range.end.min(next) {
                        if row == start {
                            changed_file(ui, file, vec2(view, height));
                        } else if let Some(line) = file.lines.get(row - start - 1) {
                            let size = vec2(view, height);
                            let middle = Layout::left_to_right(Align::Center);
                            ui.allocate_ui_with_layout(size, middle, |ui| {
                                ui.set_height(height);
                                // Lines up with the text after a plus or minus.
                                ui.add_space(if line.0 == Mark::Plain { indent } else { 0.0 });
                                code_line(ui, line);
                            });
                        }
                    }
                    start = next;
                }
            });
    });
}

fn changed_file(ui: &mut Ui, file: &mut Changed, size: egui::Vec2) {
    let (rect, row) = ui.allocate_exact_size(size, Sense::click());
    row.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, file.open, &file.path));
    ui.painter()
        .rect_filled(rect, 4, if row.hovered() { EDGE } else { FIELD });
    let layout = Layout::left_to_right(Align::Center);
    let inside = rect.shrink2(vec2(8.0, 0.0));
    let mut line = ui.new_child(egui::UiBuilder::new().max_rect(inside).layout(layout));
    let icon = if file.open {
        Icon::ChevronDown
    } else {
        Icon::ChevronRight
    };
    line.add(icon.size(14.0).color(MUTED));
    for (text, color) in [
        (file.path.clone(), TEXT),
        (format!("+{}", file.added), GREEN),
        (format!("−{}", file.removed), RED),
    ] {
        line.add(Label::new(RichText::new(text).color(color)).selectable(false));
    }
    if row.on_hover_cursor(CursorIcon::PointingHand).clicked() {
        file.open = !file.open;
    }
}

/// Draws one item. Returns whether the user asked to restart.
fn show(ui: &mut Ui, item: &mut Item, last: bool) -> bool {
    match item {
        Item::User(text) => {
            ui.with_layout(Layout::right_to_left(Align::TOP), |ui| {
                let bubble = Frame::new()
                    .fill(BUBBLE)
                    .corner_radius(12)
                    .inner_margin(Margin::symmetric(14, 10));
                bubble.show(ui, |ui| {
                    ui.set_max_width(ui.available_width() * 0.8);
                    ui.add(Label::new(RichText::new(text.as_str()).color(TEXT)).wrap());
                });
            });
        }
        Item::Assistant(text) => markdown(ui, text),
        Item::Tool(call) => show_tool(ui, call),
        Item::Note(text) => {
            ui.label(RichText::new(text.as_str()).color(MUTED).size(SMALL));
        }
        Item::Login => {
            return card(ui, |ui| {
                ui.label(
                    RichText::new("You are not logged in to Claude Code")
                        .color(TEXT)
                        .strong(),
                );
                ui.label(
                    RichText::new("Run this in a terminal, sign in, then restart:").color(MUTED),
                );
                ui.add_space(6.0);
                code(ui, "login", &[(Mark::Plain, LOGIN.to_owned())], 40.0);
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    let restart = last && ui.add(Button::primary("Restart")).clicked();
                    if ui.add(Button::new("Copy command")).clicked() {
                        ui.ctx().copy_text(LOGIN.to_owned());
                    }
                    restart
                })
                .inner
            });
        }
        Item::Stopped(reason) => {
            return card(ui, |ui| {
                ui.label(RichText::new("Claude Code stopped").color(TEXT).strong());
                if !reason.is_empty() {
                    let lines: Vec<_> = reason
                        .lines()
                        .map(|l| (Mark::Plain, l.to_owned()))
                        .collect();
                    ui.add_space(6.0);
                    code(ui, "reason", &lines, 160.0);
                }
                ui.add_space(8.0);
                last && ui.add(Button::primary("Restart")).clicked()
            });
        }
    }
    false
}

/// Shows a reply, with a copy button on each code block.
fn markdown(ui: &mut Ui, text: &str) {
    ui.spacing_mut().item_spacing.y = 12.0;
    for (i, (part, code)) in split_code(text).into_iter().enumerate() {
        let shown = ui.push_id(i, |ui| ui.add(TextView::markdown(part))).inner;
        let Some(code) = code else { continue };
        let corner = shown.rect.right_bottom() - vec2(32.0, 32.0);
        let button = egui::Rect::from_min_size(corner, vec2(28.0, 28.0));
        let copied = ui.scope_id().with(("copied", i));
        let now = ui.input(|input| input.time);
        let recent = ui
            .data(|data| data.get_temp::<f64>(copied))
            .is_some_and(|at| now - at < 1.5);
        let (icon, label) = if recent {
            ui.request_repaint_after_secs(1.5);
            (Icon::Check, "Copied")
        } else {
            (Icon::Copy, "Copy code")
        };
        let mut over = ui.new_child(egui::UiBuilder::new().id_salt(copied).max_rect(button));
        if icon_button(&mut over, icon, label, Color32::TRANSPARENT, true) {
            ui.copy_text(code.to_owned());
            ui.data_mut(|data| data.insert_temp(copied, now));
        }
    }
}

/// Splits markdown around its fenced code blocks: each part, and the code if it is one.
// shortcut: only fences at the start of a line, so code inside a list gets no copy button.
fn split_code(text: &str) -> Vec<(&str, Option<&str>)> {
    let mut parts = Vec::new();
    let (mut start, mut at) = (0, 0);
    let mut open: Option<(&str, usize)> = None;
    for line in text.split_inclusive('\n') {
        let next = at + line.len();
        let mark = line.chars().next().filter(|c| matches!(c, '`' | '~'));
        match (open, mark) {
            (None, Some(mark)) => {
                let info = line.trim_start_matches(mark);
                let fence = &line[..line.len() - info.len()];
                // Backticks later in the line make it inline code.
                if fence.len() >= 3 && !(mark == '`' && info.contains('`')) {
                    if !text[start..at].trim().is_empty() {
                        parts.push((&text[start..at], None));
                    }
                    start = at;
                    open = Some((fence, next));
                }
            }
            (Some((fence, code)), _) => {
                let indent = line.len() - line.trim_start_matches(' ').len();
                let rest = line.trim().strip_prefix(fence);
                if indent < 4 && rest.is_some_and(|r| r.chars().all(|c| fence.starts_with(c))) {
                    let code = text[code..at].trim_end_matches('\n');
                    parts.push((&text[start..next], Some(code)));
                    start = next;
                    open = None;
                }
            }
            _ => {}
        }
        at = next;
    }
    if !text[start..].trim().is_empty() {
        // Still being written, or never closed.
        parts.push((&text[start..], open.map(|(_, code)| &text[code..])));
    }
    parts
}

fn show_tool(ui: &mut Ui, call: &mut Tool) {
    let dot = match &call.output {
        None => MUTED,
        Some(o) if o.failed => RED,
        Some(_) => GREEN,
    };
    let title = tool::summary(&call.name, &call.input);
    let row = ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        let (rect, _) = ui.allocate_exact_size(vec2(8.0, 18.0), Sense::hover());
        ui.painter().circle_filled(rect.center(), 3.5, dot);
        let width = ui.available_width() - 24.0;
        ui.scope(|ui| {
            ui.set_max_width(width);
            let text = RichText::new(&title).monospace().color(MUTED);
            ui.add(Label::new(text).truncate().selectable(false));
        });
        let chevron = if call.open {
            Icon::ChevronDown
        } else {
            Icon::ChevronRight
        };
        ui.add(chevron.size(14.0).color(MUTED));
    });
    let header = ui
        .interact(
            row.response.rect,
            ui.scope_id().with("header"),
            Sense::click(),
        )
        .on_hover_cursor(CursorIcon::PointingHand);
    header.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, call.open, &title));
    if header.has_focus() {
        let stroke = Stroke::new(1.0, ACCENT_TEXT);
        ui.painter().rect_stroke(
            header.rect.expand(2.0),
            4,
            stroke,
            egui::StrokeKind::Outside,
        );
    }
    if header.clicked() {
        call.open = !call.open;
    }
    if call.open {
        ui.add_space(6.0);
        code(ui, "input", &tool::detail(&call.name, &call.input), 260.0);
        if let Some(output) = &call.output {
            ui.add_space(6.0);
            let lines: Vec<_> = output
                .text
                .lines()
                .map(|l| (Mark::Plain, l.to_owned()))
                .collect();
            code(ui, "output", &lines, 260.0);
        }
    }
}

/// Fixed-width lines in a box that scrolls. Only the lines in view are laid out.
fn code(ui: &mut Ui, salt: &str, lines: &[Line], max_height: f32) {
    let frame = Frame::new()
        .fill(CODE)
        .corner_radius(8)
        .inner_margin(Margin::symmetric(12, 8));
    frame.show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.spacing_mut().item_spacing.y = 2.0;
        let row = ui.text_style_height(&TextStyle::Monospace);
        ScrollArea::both()
            .id_salt(salt)
            .max_height(max_height)
            .auto_shrink([false, true])
            .show_rows(ui, row, lines.len(), |ui, range| {
                ui.style_mut().wrap_mode = Some(TextWrapMode::Extend);
                for line in &lines[range] {
                    code_line(ui, line);
                }
            });
    });
}

fn code_line(ui: &mut Ui, (mark, text): &Line) {
    let (sign, color) = match mark {
        Mark::Plain => ("", TEXT),
        Mark::Added => ("+ ", GREEN),
        Mark::Removed => ("- ", RED),
        Mark::Note => ("", MUTED),
    };
    let text = RichText::new(format!("{sign}{text}")).monospace();
    ui.label(text.color(color));
}

fn card<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    let frame = Frame::new()
        .fill(BUBBLE)
        .stroke(Stroke::new(1.0, EDGE))
        .corner_radius(12)
        .inner_margin(14);
    let shown = frame.show(ui, |ui| {
        ui.set_width(ui.available_width());
        add(ui)
    });
    shown.inner
}

/// A square button showing only an icon. Returns whether it was clicked.
fn icon_button(ui: &mut Ui, icon: Icon, label: &str, fill: Color32, enabled: bool) -> bool {
    let sense = if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let (rect, response) = ui.allocate_exact_size(vec2(28.0, 28.0), sense);
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, label));
    let fill = if !enabled {
        fill.gamma_multiply(0.45)
    } else if response.hovered() {
        fill.gamma_multiply(1.2)
    } else {
        fill
    };
    ui.painter().rect_filled(rect, 8, fill);
    if response.has_focus() {
        let stroke = Stroke::new(1.0, TEXT);
        ui.painter()
            .rect_stroke(rect.expand(2.0), 10, stroke, egui::StrokeKind::Outside);
    }
    let color = if enabled { Color32::WHITE } else { MUTED };
    icon.paint(ui.painter(), rect.shrink(6.0), color);
    response.on_hover_text(label).clicked()
}

fn working(ui: &mut Ui, since: Instant, waiting: bool) {
    if waiting {
        ui.label(RichText::new("Waiting for you").color(ACCENT_TEXT));
        return;
    }
    const FRAMES: [&str; 6] = ["·", "✢", "✳", "✶", "✻", "✽"];
    let time = motion::indicator_time(ui, motion::STEPPED_FPS).unwrap_or(0.4);
    let frame = FRAMES[(time * 8.0) as usize % FRAMES.len()];
    ui.horizontal(|ui| {
        let (rect, _) = ui.allocate_exact_size(vec2(14.0, 18.0), Sense::hover());
        let font = TextStyle::Body.resolve(ui.style());
        ui.painter().text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            frame,
            font,
            ACCENT_TEXT,
        );
        ui.label(RichText::new("Working…").color(ACCENT_TEXT));
        let seconds = since.elapsed().as_secs();
        ui.label(
            RichText::new(format!("{seconds}s · Esc to stop"))
                .color(MUTED)
                .size(SMALL),
        );
    });
}

fn form(questions: &[Question]) -> Option<QuestionnaireState> {
    let items = questions.iter().enumerate().map(|(i, q)| {
        let choices = q.options.iter().map(|(label, description)| {
            let choice = QuestionnaireChoice::new(label, label);
            if description.is_empty() {
                choice
            } else {
                choice.description(description)
            }
        });
        QuestionnaireItem::new(i.to_string(), &q.text)
            .multiple(q.multiple)
            .choices(choices)
            .input(QuestionnaireInput::new("Something else").placeholder("Something else"))
    });
    QuestionnaireState::new(items.collect()).ok()
}

fn shorten(text: &str, longest: usize) -> String {
    match text.char_indices().nth(longest) {
        Some((end, _)) => format!("{}…", &text[..end]),
        None => text.to_owned(),
    }
}

fn folder_name(folder: &Path) -> String {
    let name = folder.file_name().unwrap_or(folder.as_os_str());
    name.to_string_lossy().into_owned()
}

/// "claude-opus-5-6[1m]" as "Opus 5.6". Names in another shape are kept.
fn model_name(id: &str) -> String {
    let Some(rest) = id.strip_prefix("claude-") else {
        return id.to_owned();
    };
    let rest = rest.split('[').next().unwrap_or(rest);
    let mut parts = rest.split('-');
    let name = parts.next().unwrap_or_default();
    let version: Vec<_> = parts.filter(|p| p.len() < 8).collect();
    let (first, tail) = name.split_at(name.len().min(1));
    format!("{}{tail} {}", first.to_uppercase(), version.join("."))
        .trim_end()
        .to_owned()
}

/// Close enough to place an item that has not been on screen yet.
fn estimated_height(item: &Item, width: f32) -> f32 {
    let text = match item {
        Item::User(text) | Item::Assistant(text) => text,
        Item::Tool(_) | Item::Note(_) => return 20.0,
        Item::Login | Item::Stopped(_) => return 120.0,
    };
    let per_line = (width / 7.0).max(1.0) as usize;
    text.lines()
        .map(|line| line.len() / per_line + 1)
        .sum::<usize>()
        .max(1) as f32
        * 19.0
}

#[cfg(test)]
mod tests {
    use super::split_code;

    #[test]
    fn code_blocks_are_split_out_whole() {
        let text = "Use `a`:\n\n```rust\nlet a = 1;\n\n```\nor\n~~~~\n```\nb\n```\n~~~~\n```x```\n```\nopen";
        let parts = split_code(text);
        let code: Vec<_> = parts.iter().filter_map(|(_, code)| *code).collect();
        assert_eq!(code, ["let a = 1;", "```\nb\n```", "open"]);
        // Nothing of the reply goes missing.
        let whole: String = parts.iter().map(|(part, _)| *part).collect();
        assert_eq!(whole, text);
    }
}
