//! Claude-Desktop-style native Rust GUI for `ramharness`.

use std::collections::VecDeque;
use std::path::Path;

use eframe::egui;
use eframe::egui::Align;
use eframe::egui::Color32;
use eframe::egui::CornerRadius;
use eframe::egui::Frame;
use eframe::egui::Key;
use eframe::egui::Layout;
use eframe::egui::Margin;
use eframe::egui::RichText;
use eframe::egui::ScrollArea;
use eframe::egui::Stroke;
use eframe::egui::TextEdit;
use eframe::egui::Vec2;
use serde_json::Value;

use crate::markdown::render_markdown;
use crate::rpc::BackendClient;
use crate::rpc::BackendMsg;
use crate::rpc::LaunchConfig;
use crate::rpc::SessionSummary;
use crate::rpc::default_exe;
use crate::theme::Palette;
use crate::theme::ThemeMode;
use crate::transcript::DiffKind;
use crate::transcript::Item;
use crate::transcript::ToolStatus;
use crate::transcript::Transcript;

const PROVIDERS: &[&str] = &[
    "raminfer",
    "ollama",
    "nim",
    "gemini",
    "openai",
    "openrouter",
    "compatible",
    "echo",
];

const MODES: &[&str] = &["read-only", "workspace-write", "danger-full-access"];

#[derive(Debug, Clone)]
struct PendingApproval {
    id: String,
    tool: String,
    summary: String,
    reason: String,
}

#[derive(Debug, Clone)]
struct PendingQuestion {
    id: String,
    questions: Vec<Value>,
    index: usize,
    custom: String,
    answers: serde_json::Map<String, Value>,
}

pub struct RamharnessApp {
    theme: ThemeMode,
    config: LaunchConfig,
    backend: Option<BackendClient>,
    session_id: Option<String>,
    sessions: Vec<SessionSummary>,
    transcript: Transcript,
    input: String,
    running: bool,
    status_line: String,
    approvals: VecDeque<PendingApproval>,
    questions: VecDeque<PendingQuestion>,
    show_settings: bool,
    show_files: bool,
    show_palette: bool,
    palette_query: String,
    workspace_files: Vec<String>,
    context_limit: u64,
}

impl RamharnessApp {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        let workspace = std::env::current_dir()
            .map(|p| p.display().to_string())
            .unwrap_or_else(|_| ".".to_string());
        let theme = ThemeMode::Dark;
        Palette::for_mode(theme).apply(&cc.egui_ctx, theme);
        cc.egui_ctx.options_mut(|opts| {
            opts.theme_preference = egui::ThemePreference::Dark;
        });
        let config = LaunchConfig {
            exe: default_exe(),
            workspace: workspace.clone(),
            provider: "echo".to_string(),
            model: String::new(),
            permission_mode: "workspace-write".to_string(),
            plan: false,
            allow_network: false,
        };
        let workspace_files = scan_workspace_files(Path::new(&workspace), 160);
        let mut app = Self {
            theme,
            config,
            backend: None,
            session_id: None,
            sessions: Vec::new(),
            transcript: Transcript::default(),
            input: String::new(),
            running: false,
            status_line: "Connecting…".to_string(),
            approvals: VecDeque::new(),
            questions: VecDeque::new(),
            show_settings: false,
            show_files: false,
            show_palette: false,
            palette_query: String::new(),
            workspace_files,
            context_limit: 128_000,
        };
        app.connect(&cc.egui_ctx);
        app
    }

    fn connect(&mut self, ctx: &egui::Context) {
        let ctx_clone = ctx.clone();
        self.transcript.clear();
        self.approvals.clear();
        self.questions.clear();
        self.running = false;
        self.session_id = None;
        self.workspace_files = scan_workspace_files(Path::new(&self.config.workspace), 160);
        match BackendClient::spawn(&self.config, move || ctx_clone.request_repaint()) {
            Ok(client) => {
                self.backend = Some(client);
                self.status_line = format!("Starting {}…", self.config.provider);
            }
            Err(err) => {
                self.backend = None;
                self.status_line = err;
            }
        }
    }

    fn toggle_theme(&mut self, ctx: &egui::Context) {
        self.theme = match self.theme {
            ThemeMode::Dark => ThemeMode::Light,
            ThemeMode::Light => ThemeMode::Dark,
        };
        Palette::for_mode(self.theme).apply(ctx, self.theme);
    }

    fn drain_backend(&mut self) {
        let mut messages = Vec::new();
        if let Some(backend) = &self.backend {
            while let Ok(msg) = backend.rx.try_recv() {
                messages.push(msg);
            }
        }
        for msg in messages {
            match msg {
                BackendMsg::Ready {
                    session_id,
                    model,
                    mode,
                } => {
                    self.session_id = Some(session_id.clone());
                    if !model.is_empty() {
                        self.transcript.active_model = Some(model);
                    }
                    if !mode.is_empty() {
                        self.config.permission_mode = mode;
                    }
                    self.status_line = format!("Connected · {}", short_id(&session_id));
                    if let Some(backend) = &self.backend {
                        let _ = backend.list_sessions();
                    }
                }
                BackendMsg::Sessions(list) => self.sessions = list,
                BackendMsg::Event(event) => {
                    self.transcript.apply(&event);
                }
                BackendMsg::TurnDone { error } => {
                    self.running = false;
                    self.status_line = match error {
                        Some(err) => format!("Stopped: {err}"),
                        None => "Ready".to_string(),
                    };
                    if let Some(backend) = &self.backend {
                        let _ = backend.list_sessions();
                    }
                }
                BackendMsg::Approval {
                    id,
                    tool,
                    summary,
                    reason,
                } => {
                    self.approvals.push_back(PendingApproval {
                        id,
                        tool,
                        summary,
                        reason,
                    });
                }
                BackendMsg::Question { id, questions } => {
                    if !questions.is_empty() {
                        self.questions.push_back(PendingQuestion {
                            id,
                            questions,
                            index: 0,
                            custom: String::new(),
                            answers: serde_json::Map::new(),
                        });
                    }
                }
                BackendMsg::Notice(text) => {
                    self.transcript.items.push(Item::Note {
                        source: "engine".to_string(),
                        text,
                    });
                }
                BackendMsg::Error(err) => {
                    self.status_line = err.clone();
                    self.transcript.items.push(Item::Status {
                        text: err,
                        error: true,
                    });
                }
                BackendMsg::Disconnected => {
                    self.running = false;
                    self.backend = None;
                    self.status_line =
                        "Backend disconnected. Click New chat to reconnect.".to_string();
                }
            }
        }
    }

    fn send_prompt(&mut self, text: String) {
        let trimmed = text.trim();
        if trimmed.is_empty() {
            return;
        }
        let Some(session_id) = self.session_id.clone() else {
            self.status_line = "Not connected to a session yet.".to_string();
            return;
        };
        let Some(backend) = &self.backend else {
            self.status_line = "Backend is not running.".to_string();
            return;
        };
        if self.running {
            if let Err(err) = backend.steer(&session_id, trimmed) {
                self.status_line = err;
            } else {
                self.transcript.push_pending_steer(trimmed);
            }
        } else {
            self.running = true;
            self.status_line = "Working…".to_string();
            if let Err(err) = backend.prompt(&session_id, trimmed) {
                self.running = false;
                self.status_line = err;
            }
        }
    }

    fn render_sidebar(&mut self, root_ui: &mut egui::Ui, p: Palette) {
        let ctx = root_ui.ctx().clone();
        egui::Panel::left("sidebar")
            .resizable(true)
            .default_size(258.0)
            .size_range(216.0..=360.0)
            .frame(
                Frame::new()
                    .fill(p.sidebar_bg)
                    .inner_margin(Margin::symmetric(14, 14)),
            )
            .show(root_ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new("ramharness")
                            .size(18.0)
                            .strong()
                            .color(p.text),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let toggle = match self.theme {
                            ThemeMode::Dark => "Light",
                            ThemeMode::Light => "Dark",
                        };
                        if ui.small_button(toggle).clicked() {
                            self.toggle_theme(&ctx);
                        }
                    });
                });
                ui.add_space(10.0);

                if ui
                    .add_sized(
                        [ui.available_width(), 34.0],
                        egui::Button::new(
                            RichText::new("+ New chat").strong().color(Color32::WHITE),
                        )
                        .fill(p.accent)
                        .stroke(Stroke::NONE)
                        .corner_radius(CornerRadius::same(8)),
                    )
                    .clicked()
                {
                    self.connect(&ctx);
                }

                ui.add_space(14.0);
                ui.label(RichText::new("Provider").size(11.5).color(p.muted));
                egui::ComboBox::from_id_salt("provider_box")
                    .selected_text(&self.config.provider)
                    .width(ui.available_width())
                    .show_ui(ui, |ui| {
                        for name in PROVIDERS {
                            ui.selectable_value(
                                &mut self.config.provider,
                                (*name).to_string(),
                                *name,
                            );
                        }
                    });

                ui.add_space(8.0);
                ui.label(RichText::new("Model").size(11.5).color(p.muted));
                ui.horizontal(|ui| {
                    ui.add(
                        TextEdit::singleline(&mut self.config.model)
                            .hint_text("provider default")
                            .desired_width((ui.available_width() - 56.0).max(80.0)),
                    );
                    if ui.small_button("Switch").clicked()
                        && let (Some(backend), Some(sid)) = (&self.backend, &self.session_id)
                        && !self.config.model.trim().is_empty()
                    {
                        let route = if self.config.model.contains(':') {
                            self.config.model.trim().to_string()
                        } else {
                            format!("{}:{}", self.config.provider, self.config.model.trim())
                        };
                        let _ = backend.switch_model(sid, &route);
                    }
                });

                ui.add_space(8.0);
                ui.label(RichText::new("Permissions").size(11.5).color(p.muted));
                let prev_mode = self.config.permission_mode.clone();
                egui::ComboBox::from_id_salt("mode_box")
                    .selected_text(&self.config.permission_mode)
                    .width(ui.available_width())
                    .show_ui(ui, |ui| {
                        for m in MODES {
                            ui.selectable_value(
                                &mut self.config.permission_mode,
                                (*m).to_string(),
                                *m,
                            );
                        }
                    });
                let prev_plan = self.config.plan;
                ui.add_space(4.0);
                ui.checkbox(&mut self.config.plan, "Plan mode");
                ui.checkbox(&mut self.config.allow_network, "Allow network");

                if (prev_mode != self.config.permission_mode || prev_plan != self.config.plan)
                    && let (Some(backend), Some(sid)) = (&self.backend, &self.session_id)
                {
                    let _ = backend.set_mode(sid, &self.config.permission_mode, self.config.plan);
                }

                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    if ui.small_button("Workspace").clicked() {
                        self.show_settings = !self.show_settings;
                    }
                    if ui.small_button("Files").clicked() {
                        self.show_files = !self.show_files;
                    }
                    if ui.small_button("Ctrl+K").clicked() {
                        self.show_palette = true;
                        self.palette_query.clear();
                    }
                });
                if self.show_settings {
                    ui.add_space(6.0);
                    ui.label(RichText::new("Folder").size(11.0).color(p.muted));
                    ui.add(
                        TextEdit::singleline(&mut self.config.workspace)
                            .desired_width(ui.available_width()),
                    );
                    ui.label(RichText::new("Executable").size(11.0).color(p.muted));
                    ui.add(
                        TextEdit::singleline(&mut self.config.exe)
                            .desired_width(ui.available_width()),
                    );
                    ui.add_space(4.0);
                    if ui.button("Reconnect").clicked() {
                        self.connect(&ctx);
                    }
                }

                ui.add_space(14.0);
                ui.label(RichText::new("Recent sessions").size(11.5).color(p.muted));
                ui.add_space(4.0);
                ScrollArea::vertical()
                    .max_height((ui.available_height() - 62.0).max(80.0))
                    .show(ui, |ui| {
                        let mut resume_id = None;
                        for s in &self.sessions {
                            let active = self.session_id.as_deref() == Some(s.session_id.as_str());
                            let fill = if active {
                                p.accent_soft
                            } else {
                                Color32::TRANSPARENT
                            };
                            let text_color = if active { p.text } else { p.muted };
                            let stroke = if active {
                                Stroke::new(1.0, p.accent)
                            } else {
                                Stroke::NONE
                            };
                            let label =
                                format!("{}  ·  {} ev", short_id(&s.session_id), s.event_count);
                            let btn = egui::Button::new(RichText::new(label).size(12.0).color(text_color))
                                .fill(fill)
                                .stroke(stroke)
                                .corner_radius(CornerRadius::same(7))
                                .min_size(Vec2::new(ui.available_width(), 26.0));
                            if ui.add(btn).clicked() && !active {
                                resume_id = Some(s.session_id.clone());
                            }
                        }
                        if let (Some(sid), Some(backend)) = (resume_id, &self.backend) {
                            self.transcript.clear();
                            let _ = backend.resume_session(&sid);
                        }
                    });

                ui.with_layout(Layout::bottom_up(Align::LEFT), |ui| {
                    ui.label(RichText::new(&self.status_line).size(11.0).color(p.muted));
                    if self.transcript.context_tokens > 0 {
                        let ratio = (self.transcript.context_tokens as f32
                            / self.context_limit as f32)
                            .clamp(0.0, 1.0);
                        ui.add(
                            egui::ProgressBar::new(ratio)
                                .fill(p.accent)
                                .desired_height(6.0),
                        );
                        ui.label(
                            RichText::new(format!(
                                "Context {} / {} · {} total",
                                fmt_tokens(self.transcript.context_tokens),
                                fmt_tokens(self.context_limit),
                                fmt_tokens(self.transcript.total_tokens),
                            ))
                            .size(11.0)
                            .color(p.muted),
                        );
                    }
                });
            });
    }

    fn render_file_drawer(&mut self, root_ui: &mut egui::Ui, p: Palette) {
        if !self.show_files {
            return;
        }
        egui::Panel::right("files")
            .resizable(true)
            .default_size(240.0)
            .size_range(180.0..=360.0)
            .frame(
                Frame::new()
                    .fill(p.sidebar_bg)
                    .inner_margin(Margin::symmetric(12, 14)),
            )
            .show(root_ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Workspace files").strong().color(p.text));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui.small_button("Close").clicked() {
                            self.show_files = false;
                        }
                    });
                });
                ui.add_space(6.0);
                ScrollArea::vertical().show(ui, |ui| {
                    let mut picked = None;
                    for rel in &self.workspace_files {
                        let btn = egui::Button::new(
                            RichText::new(rel).monospace().size(11.5).color(p.muted),
                        )
                        .fill(Color32::TRANSPARENT)
                        .stroke(Stroke::NONE)
                        .min_size(Vec2::new(ui.available_width(), 22.0));
                        if ui.add(btn).clicked() {
                            picked = Some(rel.clone());
                        }
                    }
                    if let Some(rel) = picked {
                        if !self.input.is_empty() && !self.input.ends_with(' ') {
                            self.input.push(' ');
                        }
                        self.input.push('@');
                        self.input.push_str(&rel);
                        self.input.push(' ');
                    }
                });
            });
    }

    fn render_composer(&mut self, root_ui: &mut egui::Ui, p: Palette) {
        let ctx = root_ui.ctx().clone();
        egui::Panel::bottom("composer")
            .frame(
                Frame::new()
                    .fill(p.canvas_bg)
                    .inner_margin(Margin::symmetric(24, 12)),
            )
            .show(root_ui, |ui| {
                let col_width = ui.available_width().min(780.0);
                let side_pad = ((ui.available_width() - col_width) * 0.5).max(0.0);

                // Pending approval card
                if let Some(approval) = self.approvals.front().cloned() {
                    ui.horizontal(|ui| {
                        ui.add_space(side_pad);
                        ui.vertical(|ui| {
                            ui.set_width(col_width);
                            Frame::new()
                                .fill(p.surface_bg)
                                .stroke(Stroke::new(1.0, p.warn))
                                .corner_radius(CornerRadius::same(12))
                                .inner_margin(Margin::same(12))
                                .show(ui, |ui| {
                                    ui.label(
                                        RichText::new(format!("Allow {}?", approval.tool))
                                            .strong()
                                            .color(p.warn),
                                    );
                                    ui.label(RichText::new(&approval.summary).color(p.text));
                                    if !approval.reason.is_empty() {
                                        ui.label(
                                            RichText::new(&approval.reason)
                                                .size(12.0)
                                                .color(p.muted),
                                        );
                                    }
                                    ui.add_space(8.0);
                                    ui.horizontal(|ui| {
                                        if ui
                                            .add(
                                                egui::Button::new(
                                                    RichText::new("Allow").color(Color32::WHITE),
                                                )
                                                .fill(p.ok)
                                                .stroke(Stroke::NONE),
                                            )
                                            .clicked()
                                        {
                                            if let Some(backend) = &self.backend {
                                                let _ = backend.resolve_approval(&approval.id, true);
                                            }
                                            self.approvals.pop_front();
                                        }
                                        if ui.button("Deny").clicked() {
                                            if let Some(backend) = &self.backend {
                                                let _ =
                                                    backend.resolve_approval(&approval.id, false);
                                            }
                                            self.approvals.pop_front();
                                        }
                                    });
                                });
                        });
                    });
                    ui.add_space(8.0);
                }

                // Pending ask/question card
                if let Some(qstate) = self.questions.front_mut() {
                    let mut finish_answers = None;
                    let q_id = qstate.id.clone();
                    let q_val = qstate.questions[qstate.index].clone();
                    let prompt = q_val["question"].as_str().unwrap_or("Question").to_string();
                    let options = q_val["options"].as_array().cloned().unwrap_or_default();
                    ui.horizontal(|ui| {
                        ui.add_space(side_pad);
                        ui.vertical(|ui| {
                            ui.set_width(col_width);
                            Frame::new()
                                .fill(p.surface_bg)
                                .stroke(Stroke::new(1.0, p.accent))
                                .corner_radius(CornerRadius::same(12))
                                .inner_margin(Margin::same(12))
                                .show(ui, |ui| {
                                    ui.label(RichText::new(&prompt).strong().color(p.text));
                                    ui.add_space(6.0);
                                    let mut picked: Option<String> = None;
                                    ui.horizontal_wrapped(|ui| {
                                        for opt in &options {
                                            let label = opt["label"].as_str().unwrap_or("Option");
                                            if ui.button(label).clicked() {
                                                picked = Some(label.to_string());
                                            }
                                        }
                                    });
                                    ui.add_space(4.0);
                                    ui.horizontal(|ui| {
                                        ui.add(
                                            TextEdit::singleline(&mut qstate.custom)
                                                .hint_text("Or type your own answer")
                                                .desired_width((ui.available_width() - 80.0).max(120.0)),
                                        );
                                        if ui.button("Answer").clicked()
                                            && !qstate.custom.trim().is_empty()
                                        {
                                            picked = Some(qstate.custom.trim().to_string());
                                            qstate.custom.clear();
                                        }
                                    });
                                    if let Some(ans) = picked {
                                        qstate.answers.insert(prompt, Value::String(ans));
                                        qstate.index += 1;
                                        if qstate.index >= qstate.questions.len() {
                                            finish_answers =
                                                Some(Value::Object(qstate.answers.clone()));
                                        }
                                    }
                                });
                        });
                    });
                    if let Some(answers) = finish_answers {
                        if let Some(backend) = &self.backend {
                            let _ = backend.answer_question(&q_id, answers);
                        }
                        self.questions.pop_front();
                    }
                    ui.add_space(8.0);
                }

                // Floating rounded composer
                ui.horizontal(|ui| {
                    ui.add_space(side_pad);
                    ui.vertical(|ui| {
                        ui.set_width(col_width);
                        let border = if self.config.plan {
                            p.accent
                        } else {
                            p.border
                        };
                        Frame::new()
                            .fill(p.surface_bg)
                            .stroke(Stroke::new(1.0, border))
                            .corner_radius(CornerRadius::same(14))
                            .inner_margin(Margin::symmetric(14, 10))
                            .show(ui, |ui| {
                                let hint = if self.running {
                                    "Send a follow-up to steer the running turn…"
                                } else {
                                    "Ask ramharness to read, edit, or run code…"
                                };
                                let resp = ui.add(
                                    TextEdit::multiline(&mut self.input)
                                        .desired_rows(2)
                                        .desired_width(ui.available_width())
                                        .frame(Frame::NONE)
                                        .hint_text(hint),
                                );
                                let submit_key = resp.has_focus()
                                    && ctx.input(|i| i.key_pressed(Key::Enter) && !i.modifiers.shift);
                                let cancel_key =
                                    self.running && ctx.input(|i| i.key_pressed(Key::Escape));
                                if cancel_key
                                    && let (Some(backend), Some(sid)) =
                                        (&self.backend, &self.session_id)
                                {
                                    let _ = backend.cancel(sid);
                                }
                                ui.add_space(6.0);
                                ui.horizontal(|ui| {
                                    let model = self
                                        .transcript
                                        .active_model
                                        .as_deref()
                                        .unwrap_or(self.config.provider.as_str());
                                    let mode_tag = if self.config.plan {
                                        format!("{model} · plan mode")
                                    } else {
                                        format!("{model} · {}", self.config.permission_mode)
                                    };
                                    ui.label(RichText::new(mode_tag).size(11.5).color(p.muted));

                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                        let label = if self.running { "Steer" } else { "Send" };
                                        if (ui
                                            .add(
                                                egui::Button::new(
                                                    RichText::new(label)
                                                        .strong()
                                                        .color(Color32::WHITE),
                                                )
                                                .fill(p.accent)
                                                .stroke(Stroke::NONE)
                                                .corner_radius(CornerRadius::same(8)),
                                            )
                                            .clicked()
                                            || submit_key)
                                            && !self.input.trim().is_empty()
                                        {
                                            let text = std::mem::take(&mut self.input);
                                            self.send_prompt(text);
                                        }
                                        if self.running
                                            && ui.button("Stop").clicked()
                                            && let (Some(backend), Some(sid)) =
                                                (&self.backend, &self.session_id)
                                        {
                                            let _ = backend.cancel(sid);
                                        }
                                    });
                                });
                            });
                    });
                });
            });
    }

    fn render_main(&mut self, root_ui: &mut egui::Ui, p: Palette) {
        egui::CentralPanel::default()
            .frame(
                Frame::new()
                    .fill(p.canvas_bg)
                    .inner_margin(Margin::symmetric(24, 16)),
            )
            .show(root_ui, |ui| {
                let col_width = ui.available_width().min(780.0);
                let side_pad = ((ui.available_width() - col_width) * 0.5).max(0.0);
                ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .stick_to_bottom(true)
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.add_space(side_pad);
                            ui.vertical(|ui| {
                                ui.set_width(col_width);
                                if self.transcript.items.is_empty() {
                                    self.render_empty_state(ui, p, col_width);
                                } else {
                                    for item in &self.transcript.items {
                                        render_item(ui, p, item);
                                        ui.add_space(12.0);
                                    }
                                }
                            });
                        });
                    });
            });
    }

    fn render_empty_state(&mut self, ui: &mut egui::Ui, p: Palette, col_width: f32) {
        ui.add_space(72.0);
        ui.vertical_centered(|ui| {
            ui.label(
                RichText::new("What are we building today?")
                    .size(28.0)
                    .strong()
                    .color(p.text),
            );
            ui.add_space(8.0);
            ui.label(
                RichText::new(format!(
                    "Working in {} with {}",
                    short_path(&self.config.workspace),
                    self.config.provider
                ))
                .size(13.5)
                .color(p.muted),
            );
            ui.add_space(28.0);
            let starters = [
                "Explain this architecture",
                "Find and fix a bug",
                "Review git changes",
            ];
            let gap = 12.0;
            let card_w = ((col_width - gap * 2.0) / 3.0).clamp(150.0, 230.0);
            let total_w = card_w * 3.0 + gap * 2.0;
            let mut chosen = None;
            ui.horizontal(|ui| {
                ui.add_space(((col_width - total_w) * 0.5).max(0.0));
                for (i, starter) in starters.iter().enumerate() {
                    if i > 0 {
                        ui.add_space(gap);
                    }
                    if ui
                        .add_sized(
                            [card_w, 46.0],
                            egui::Button::new(RichText::new(*starter).size(12.5).color(p.text))
                                .fill(p.surface_bg)
                                .stroke(Stroke::new(1.0, p.border))
                                .corner_radius(CornerRadius::same(10)),
                        )
                        .clicked()
                    {
                        chosen = Some((*starter).to_string());
                    }
                }
            });
            if let Some(prompt) = chosen {
                self.send_prompt(prompt);
            }
        });
    }

    fn render_command_palette(&mut self, ctx: &egui::Context, p: Palette) {
        if !self.show_palette {
            return;
        }
        let mut action = None;
        egui::Window::new("Command palette")
            .collapsible(false)
            .resizable(false)
            .title_bar(false)
            .anchor(egui::Align2::CENTER_TOP, Vec2::new(0.0, 72.0))
            .fixed_size(Vec2::new(420.0, 260.0))
            .frame(
                Frame::new()
                    .fill(p.surface_bg)
                    .stroke(Stroke::new(1.0, p.border_focus))
                    .corner_radius(CornerRadius::same(12))
                    .inner_margin(Margin::same(12)),
            )
            .show(ctx, |ui| {
                ui.add(
                    TextEdit::singleline(&mut self.palette_query)
                        .hint_text("Type a command… (Esc to close)")
                        .desired_width(ui.available_width()),
                );
                ui.add_space(8.0);
                let q = self.palette_query.trim().to_ascii_lowercase();
                let commands = [
                    ("new", "New chat"),
                    ("theme", "Toggle dark / light theme"),
                    ("plan", "Toggle plan mode"),
                    ("files", "Toggle workspace files drawer"),
                    ("stop", "Interrupt running turn"),
                ];
                for (id, label) in commands {
                    if !q.is_empty() && !label.to_ascii_lowercase().contains(&q) && !id.contains(&q)
                    {
                        continue;
                    }
                    let btn = egui::Button::new(RichText::new(label).color(p.text))
                        .fill(Color32::TRANSPARENT)
                        .stroke(Stroke::NONE)
                        .min_size(Vec2::new(ui.available_width(), 28.0));
                    if ui.add(btn).clicked() {
                        action = Some(id);
                    }
                }
            });
        if ctx.input(|i| i.key_pressed(Key::Escape)) {
            self.show_palette = false;
        }
        if let Some(id) = action {
            self.show_palette = false;
            match id {
                "new" => self.connect(ctx),
                "theme" => self.toggle_theme(ctx),
                "plan" => {
                    self.config.plan = !self.config.plan;
                    if let (Some(backend), Some(sid)) = (&self.backend, &self.session_id) {
                        let _ = backend.set_mode(sid, &self.config.permission_mode, self.config.plan);
                    }
                }
                "files" => self.show_files = !self.show_files,
                "stop" => {
                    if let (Some(backend), Some(sid)) = (&self.backend, &self.session_id) {
                        let _ = backend.cancel(sid);
                    }
                }
                _ => {}
            }
        }
    }
}

impl eframe::App for RamharnessApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        if ctx.input(|i| i.modifiers.command && i.key_pressed(Key::K)) {
            self.show_palette = !self.show_palette;
            self.palette_query.clear();
        }
        self.drain_backend();
        let p = Palette::for_mode(self.theme);
        self.render_sidebar(ui, p);
        self.render_file_drawer(ui, p);
        self.render_composer(ui, p);
        self.render_main(ui, p);
        self.render_command_palette(&ctx, p);
    }
}

fn render_item(ui: &mut egui::Ui, p: Palette, item: &Item) {
    match item {
        Item::User { text } => {
            ui.with_layout(Layout::right_to_left(Align::TOP), |ui| {
                Frame::new()
                    .fill(p.surface_alt)
                    .stroke(Stroke::new(1.0, p.border))
                    .corner_radius(CornerRadius::same(12))
                    .inner_margin(Margin::symmetric(14, 10))
                    .show(ui, |ui| {
                        ui.set_max_width(580.0);
                        ui.label(RichText::new(text).color(p.text));
                    });
            });
        }
        Item::Assistant { text, .. } => {
            if text.trim().is_empty() {
                return;
            }
            render_markdown(ui, p, text);
        }
        Item::Tool {
            call_id,
            tool,
            summary,
            status,
            output,
            diff,
        } => {
            let dot_color = match status {
                ToolStatus::Running => p.accent,
                ToolStatus::Done => p.ok,
                ToolStatus::Failed | ToolStatus::Denied => p.err,
            };
            Frame::new()
                .fill(p.surface_bg)
                .stroke(Stroke::new(1.0, p.border))
                .corner_radius(CornerRadius::same(10))
                .inner_margin(Margin::symmetric(12, 8))
                .show(ui, |ui| {
                    let header = format!("{tool}  ·  {summary}");
                    egui::CollapsingHeader::new(
                        RichText::new(header).monospace().size(12.5).color(dot_color),
                    )
                    .id_salt(call_id)
                    .default_open(!diff.is_empty())
                    .show(ui, |ui| {
                        if !diff.is_empty() {
                            Frame::new()
                                .fill(p.code_bg)
                                .corner_radius(CornerRadius::same(6))
                                .inner_margin(Margin::same(8))
                                .show(ui, |ui| {
                                    for line in diff {
                                        let (prefix, fg, bg) = match line.kind {
                                            DiffKind::Add => ("+", p.ok, p.ok_bg),
                                            DiffKind::Remove => ("-", p.err, p.err_bg),
                                            DiffKind::Meta => ("·", p.muted, Color32::TRANSPARENT),
                                        };
                                        Frame::new().fill(bg).show(ui, |ui| {
                                            ui.label(
                                                RichText::new(format!("{prefix} {}", line.text))
                                                    .monospace()
                                                    .size(11.5)
                                                    .color(fg),
                                            );
                                        });
                                    }
                                });
                        }
                        if !output.is_empty() {
                            ui.add_space(4.0);
                            ui.label(
                                RichText::new(output)
                                    .monospace()
                                    .size(11.5)
                                    .color(p.muted),
                            );
                        }
                    });
                });
        }
        Item::Note { source, text } => {
            ui.label(
                RichText::new(format!("[{source}] {text}"))
                    .size(12.0)
                    .color(p.muted),
            );
        }
        Item::Status { text, error } => {
            let color = if *error { p.err } else { p.muted };
            ui.label(RichText::new(text).size(12.5).color(color));
        }
    }
}

fn scan_workspace_files(root: &Path, limit: usize) -> Vec<String> {
    let mut out = Vec::new();
    walk(root, root, limit, &mut out);
    out.sort();
    out
}

fn walk(root: &Path, dir: &Path, limit: usize, out: &mut Vec<String>) {
    if out.len() >= limit {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut list: Vec<_> = entries.flatten().collect();
    list.sort_by_key(|e| e.file_name());
    for entry in list {
        if out.len() >= limit {
            return;
        }
        let name = entry.file_name();
        let name_str = name.to_string_lossy();
        if matches!(
            name_str.as_ref(),
            ".git" | "target" | "node_modules" | ".trail" | "dist"
        ) {
            continue;
        }
        let path = entry.path();
        if path.is_dir() {
            walk(root, &path, limit, out);
        } else if let Ok(rel) = path.strip_prefix(root) {
            out.push(rel.to_string_lossy().replace('\\', "/"));
        }
    }
}

fn short_id(id: &str) -> String {
    if id.len() > 14 {
        format!("{}…", &id[..12])
    } else {
        id.to_string()
    }
}

fn short_path(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or(path)
}

fn fmt_tokens(n: u64) -> String {
    if n >= 1_000_000 {
        format!("{:.1}M", n as f64 / 1_000_000.0)
    } else if n >= 1_000 {
        format!("{:.1}k", n as f64 / 1_000.0)
    } else {
        n.to_string()
    }
}
