//! Exact Claude Desktop–inspired native Rust UI for `ramharness`.
//!
//! Layout principles:
//! - Minimalist borderless sidebar rail (`Recents`, `+ New chat`, `Workspace`, `Files`, theme toggle).
//! - Empty state vertically centers the editorial serif greeting + terracotta starburst emblem
//!   *directly above* the floating 20px-rounded composer card.
//! - Active conversation pins the composer cleanly at the bottom beneath a centered 740px prose column.
//! - Model, permission mode, plan mode, network, and attach controls live cleanly *inside* the
//!   composer toolbar as quiet ghost pills — never cluttering the left sidebar.

use std::collections::VecDeque;
use std::f32::consts::TAU;
use std::path::Path;

use eframe::egui;
use eframe::egui::Align;
use eframe::egui::Color32;
use eframe::egui::CornerRadius;
use eframe::egui::FontId;
use eframe::egui::Frame;
use eframe::egui::Key;
use eframe::egui::Layout;
use eframe::egui::Margin;
use eframe::egui::Pos2;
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
use crate::theme::install_fonts;
use crate::theme::serif_family;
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
    show_sidebar: bool,
    show_settings: bool,
    show_files: bool,
    show_palette: bool,
    palette_query: String,
    workspace_files: Vec<String>,
    context_limit: u64,
}

impl RamharnessApp {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        install_fonts(&cc.egui_ctx);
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
            show_sidebar: true,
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
        let pref = match self.theme {
            ThemeMode::Dark => egui::ThemePreference::Dark,
            ThemeMode::Light => egui::ThemePreference::Light,
        };
        ctx.options_mut(|opts| opts.theme_preference = pref);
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
                    self.status_line = short_id(&session_id);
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
                        None => short_id(self.session_id.as_deref().unwrap_or("ready")),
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
                    self.status_line = "Disconnected".to_string();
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
            self.status_line = "Not connected".to_string();
            return;
        };
        let Some(backend) = &self.backend else {
            self.status_line = "Disconnected".to_string();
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
        if !self.show_sidebar {
            return;
        }
        let ctx = root_ui.ctx().clone();
        egui::Panel::left("sidebar")
            .resizable(true)
            .default_size(246.0)
            .size_range(200.0..=320.0)
            .frame(
                Frame::new()
                    .fill(p.sidebar_bg)
                    .stroke(Stroke::new(1.0, p.hairline))
                    .inner_margin(Margin::symmetric(12, 14)),
            )
            .show(root_ui, |ui| {
                // Brand row
                ui.horizontal(|ui| {
                    draw_starburst(ui, 18.0, p.accent);
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new("ramharness")
                            .font(FontId::new(17.5, serif_family()))
                            .color(p.text),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui
                            .add(
                                egui::Button::new(RichText::new("◧").size(14.0).color(p.muted))
                                    .fill(Color32::TRANSPARENT)
                                    .frame(false),
                            )
                            .on_hover_text("Collapse sidebar")
                            .clicked()
                        {
                            self.show_sidebar = false;
                        }
                    });
                });

                ui.add_space(14.0);

                // Quiet Claude-Desktop-style nav rows
                if sidebar_row(ui, p, "+", "New chat", false, true) {
                    self.connect(&ctx);
                }
                if sidebar_row(ui, p, "⌘", "Commands  Ctrl+K", self.show_palette, false) {
                    self.show_palette = true;
                    self.palette_query.clear();
                }
                if sidebar_row(ui, p, "▤", "Files", self.show_files, false) {
                    self.show_files = !self.show_files;
                }
                if sidebar_row(ui, p, "⚙", "Workspace & model", self.show_settings, false) {
                    self.show_settings = !self.show_settings;
                }

                ui.add_space(18.0);
                ui.horizontal(|ui| {
                    ui.add_space(8.0);
                    ui.label(RichText::new("Recents").size(11.5).color(p.faint));
                });
                ui.add_space(6.0);

                ScrollArea::vertical()
                    .max_height((ui.available_height() - 62.0).max(80.0))
                    .show(ui, |ui| {
                        let mut resume_id = None;
                        for s in &self.sessions {
                            let active = self.session_id.as_deref() == Some(s.session_id.as_str());
                            let title = format!("Session {}", short_id(&s.session_id));
                            let fill = if active {
                                p.hover_bg
                            } else {
                                Color32::TRANSPARENT
                            };
                            let text_color = if active { p.text } else { p.muted };
                            let btn = egui::Button::new(
                                RichText::new(title).size(12.8).color(text_color),
                            )
                            .fill(fill)
                            .stroke(Stroke::NONE)
                            .corner_radius(CornerRadius::same(8))
                            .min_size(Vec2::new(ui.available_width(), 30.0));
                            let resp = ui.add(btn);
                            if s.event_count > 0 {
                                resp.clone().on_hover_text(format!("{} events", s.event_count));
                            }
                            if resp.clicked() && !active {
                                resume_id = Some(s.session_id.clone());
                            }
                        }
                        if let (Some(sid), Some(backend)) = (resume_id, &self.backend) {
                            self.transcript.clear();
                            let _ = backend.resume_session(&sid);
                        }
                    });

                // Bottom workspace + theme row
                ui.with_layout(Layout::bottom_up(Align::LEFT), |ui| {
                    ui.horizontal(|ui| {
                        ui.add_space(6.0);
                        ui.label(
                            RichText::new(short_path(&self.config.workspace))
                                .size(12.0)
                                .color(p.muted),
                        );
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            let toggle = match self.theme {
                                ThemeMode::Dark => "Light",
                                ThemeMode::Light => "Dark",
                            };
                            if ui
                                .add(
                                    egui::Button::new(
                                        RichText::new(toggle).size(11.5).color(p.muted),
                                    )
                                    .fill(Color32::TRANSPARENT)
                                    .frame(false),
                                )
                                .clicked()
                            {
                                self.toggle_theme(&ctx);
                            }
                        });
                    });
                    if self.transcript.context_tokens > 0 {
                        ui.add_space(4.0);
                        let ratio = (self.transcript.context_tokens as f32
                            / self.context_limit as f32)
                            .clamp(0.0, 1.0);
                        ui.add(
                            egui::ProgressBar::new(ratio)
                                .fill(p.accent)
                                .desired_height(4.0),
                        );
                        ui.label(
                            RichText::new(format!(
                                "{} / {} ctx",
                                fmt_tokens(self.transcript.context_tokens),
                                fmt_tokens(self.context_limit),
                            ))
                            .size(10.5)
                            .color(p.faint),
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
                    .stroke(Stroke::new(1.0, p.hairline))
                    .inner_margin(Margin::symmetric(12, 14)),
            )
            .show(root_ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Files").size(13.0).strong().color(p.text));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui
                            .add(
                                egui::Button::new(RichText::new("×").size(15.0).color(p.muted))
                                    .fill(Color32::TRANSPARENT)
                                    .frame(false),
                            )
                            .clicked()
                        {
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

    /// Renders the elevated 20px-rounded Claude Desktop composer card with quiet
    /// toolbar pills inside it (model selector, mode, plan, network, attach, send).
    fn render_composer_card(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, p: Palette) {
        let border = if self.config.plan {
            p.accent
        } else {
            p.border
        };
        Frame::new()
            .fill(p.surface_bg)
            .stroke(Stroke::new(1.0, border))
            .corner_radius(CornerRadius::same(20))
            .inner_margin(Margin::symmetric(16, 14))
            .show(ui, |ui| {
                let hint = if self.running {
                    "Reply to steer the running turn…"
                } else {
                    "How can I help you today?"
                };
                let resp = ui.add(
                    TextEdit::multiline(&mut self.input)
                        .desired_rows(2)
                        .desired_width(ui.available_width())
                        .font(FontId::proportional(14.5))
                        .frame(Frame::NONE)
                        .hint_text(RichText::new(hint).color(p.faint)),
                );
                let submit_key =
                    resp.has_focus() && ctx.input(|i| i.key_pressed(Key::Enter) && !i.modifiers.shift);
                let cancel_key = self.running && ctx.input(|i| i.key_pressed(Key::Escape));
                if cancel_key
                    && let (Some(backend), Some(sid)) = (&self.backend, &self.session_id)
                {
                    let _ = backend.cancel(sid);
                }

                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    // Left quiet toolbar pills
                    if ghost_pill(ui, p, "+", false).on_hover_text("Attach workspace file").clicked()
                    {
                        self.show_files = !self.show_files;
                    }
                    let mode_label = match self.config.permission_mode.as_str() {
                        "read-only" => "Read",
                        "danger-full-access" => "Full",
                        _ => "Edit",
                    };
                    if ghost_pill(ui, p, mode_label, false)
                        .on_hover_text("Cycle permission mode")
                        .clicked()
                    {
                        let next = match self.config.permission_mode.as_str() {
                            "read-only" => "workspace-write",
                            "workspace-write" => "danger-full-access",
                            _ => "read-only",
                        };
                        self.config.permission_mode = next.to_string();
                        if let (Some(backend), Some(sid)) = (&self.backend, &self.session_id) {
                            let _ = backend.set_mode(sid, next, self.config.plan);
                        }
                    }
                    if ghost_pill(ui, p, "Plan", self.config.plan).clicked() {
                        self.config.plan = !self.config.plan;
                        if let (Some(backend), Some(sid)) = (&self.backend, &self.session_id) {
                            let _ =
                                backend.set_mode(sid, &self.config.permission_mode, self.config.plan);
                        }
                    }
                    if ghost_pill(ui, p, "Web", self.config.allow_network).clicked() {
                        self.config.allow_network = !self.config.allow_network;
                    }

                    // Right: model dropdown + circular terracotta Send button
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let has_text = !self.input.trim().is_empty();
                        if self.running && !has_text {
                            if circle_button(ui, p.text, p.canvas_bg, "■")
                                .on_hover_text("Stop (Esc)")
                                .clicked()
                                && let (Some(backend), Some(sid)) =
                                    (&self.backend, &self.session_id)
                            {
                                let _ = backend.cancel(sid);
                            }
                        } else {
                            let bg = if has_text { p.accent } else { p.hover_bg };
                            let fg = if has_text { Color32::WHITE } else { p.faint };
                            if (circle_button(ui, bg, fg, "↑")
                                .on_hover_text(if self.running { "Steer (Enter)" } else { "Send (Enter)" })
                                .clicked()
                                || submit_key)
                                && has_text
                            {
                                let text = std::mem::take(&mut self.input);
                                self.send_prompt(text);
                            }
                        }

                        ui.add_space(6.0);
                        let shown_model = if !self.config.model.trim().is_empty() {
                            self.config.model.trim()
                        } else {
                            self.transcript
                                .active_model
                                .as_deref()
                                .unwrap_or(self.config.provider.as_str())
                        };
                        let prev_provider = self.config.provider.clone();
                        egui::ComboBox::from_id_salt("composer_provider")
                            .selected_text(RichText::new(shown_model).size(12.0).color(p.muted))
                            .show_ui(ui, |ui| {
                                for name in PROVIDERS {
                                    ui.selectable_value(
                                        &mut self.config.provider,
                                        (*name).to_string(),
                                        *name,
                                    );
                                }
                            });
                        if prev_provider != self.config.provider {
                            self.connect(ctx);
                        }
                    });
                });
            });
    }

    fn render_pending_cards(&mut self, ui: &mut egui::Ui, p: Palette) {
        if let Some(approval) = self.approvals.front().cloned() {
            Frame::new()
                .fill(p.surface_bg)
                .stroke(Stroke::new(1.0, p.warn))
                .corner_radius(CornerRadius::same(14))
                .inner_margin(Margin::same(14))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(
                        RichText::new(format!("Allow {}?", approval.tool))
                            .strong()
                            .color(p.warn),
                    );
                    ui.label(RichText::new(&approval.summary).color(p.text));
                    if !approval.reason.is_empty() {
                        ui.label(RichText::new(&approval.reason).size(12.0).color(p.muted));
                    }
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        if ui
                            .add(
                                egui::Button::new(RichText::new("Allow").color(Color32::WHITE))
                                    .fill(p.ok)
                                    .corner_radius(CornerRadius::same(8))
                                    .min_size(Vec2::new(72.0, 28.0)),
                            )
                            .clicked()
                        {
                            if let Some(backend) = &self.backend {
                                let _ = backend.resolve_approval(&approval.id, true);
                            }
                            self.approvals.pop_front();
                        }
                        if ui
                            .add(
                                egui::Button::new(RichText::new("Deny").color(p.text))
                                    .fill(p.hover_bg)
                                    .corner_radius(CornerRadius::same(8))
                                    .min_size(Vec2::new(72.0, 28.0)),
                            )
                            .clicked()
                        {
                            if let Some(backend) = &self.backend {
                                let _ = backend.resolve_approval(&approval.id, false);
                            }
                            self.approvals.pop_front();
                        }
                    });
                });
            ui.add_space(10.0);
        }

        if let Some(qstate) = self.questions.front_mut() {
            let mut finish_answers = None;
            let q_id = qstate.id.clone();
            let q_val = qstate.questions[qstate.index].clone();
            let prompt = q_val["question"].as_str().unwrap_or("Question").to_string();
            let options = q_val["options"].as_array().cloned().unwrap_or_default();
            Frame::new()
                .fill(p.surface_bg)
                .stroke(Stroke::new(1.0, p.accent))
                .corner_radius(CornerRadius::same(14))
                .inner_margin(Margin::same(14))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(RichText::new(&prompt).strong().color(p.text));
                    ui.add_space(6.0);
                    let mut picked: Option<String> = None;
                    ui.horizontal_wrapped(|ui| {
                        for opt in &options {
                            let label = opt["label"].as_str().unwrap_or("Option");
                            if ui
                                .add(
                                    egui::Button::new(RichText::new(label).color(p.text))
                                        .fill(p.hover_bg)
                                        .corner_radius(CornerRadius::same(8)),
                                )
                                .clicked()
                            {
                                picked = Some(label.to_string());
                            }
                        }
                    });
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        ui.add(
                            TextEdit::singleline(&mut qstate.custom)
                                .hint_text("Or type your own answer")
                                .desired_width((ui.available_width() - 80.0).max(120.0)),
                        );
                        if ui
                            .add(
                                egui::Button::new(RichText::new("Answer").color(Color32::WHITE))
                                    .fill(p.accent)
                                    .corner_radius(CornerRadius::same(8)),
                            )
                            .clicked()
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
                            finish_answers = Some(Value::Object(qstate.answers.clone()));
                        }
                    }
                });
            if let Some(answers) = finish_answers {
                if let Some(backend) = &self.backend {
                    let _ = backend.answer_question(&q_id, answers);
                }
                self.questions.pop_front();
            }
            ui.add_space(10.0);
        }
    }

    fn render_main(&mut self, root_ui: &mut egui::Ui, p: Palette) {
        let ctx = root_ui.ctx().clone();
        let is_empty = self.transcript.items.is_empty();

        if !is_empty {
            // Active conversation: composer pinned smoothly at the bottom
            egui::Panel::bottom("composer")
                .frame(
                    Frame::new()
                        .fill(p.canvas_bg)
                        .inner_margin(Margin::symmetric(24, 12)),
                )
                .show(root_ui, |ui| {
                    let col_width = ui.available_width().min(740.0);
                    let side_pad = ((ui.available_width() - col_width) * 0.5).max(0.0);
                    ui.horizontal(|ui| {
                        ui.add_space(side_pad);
                        ui.vertical(|ui| {
                            ui.set_width(col_width);
                            self.render_pending_cards(ui, p);
                            self.render_composer_card(ui, &ctx, p);
                            ui.add_space(4.0);
                            ui.vertical_centered(|ui| {
                                ui.label(
                                    RichText::new("ramharness runs commands in an OS sandbox · verify edits · Ctrl+K")
                                        .size(10.5)
                                        .color(p.faint),
                                );
                            });
                        });
                    });
                });
        }

        egui::CentralPanel::default()
            .frame(
                Frame::new()
                    .fill(p.canvas_bg)
                    .inner_margin(Margin::symmetric(24, 16)),
            )
            .show(root_ui, |ui| {
                // Minimal expand button when sidebar is collapsed
                if !self.show_sidebar
                    && ui
                        .add(
                            egui::Button::new(RichText::new("◧").size(15.0).color(p.muted))
                                .fill(Color32::TRANSPARENT)
                                .frame(false),
                        )
                        .clicked()
                {
                    self.show_sidebar = true;
                }

                let col_width = ui.available_width().min(740.0);
                let side_pad = ((ui.available_width() - col_width) * 0.5).max(0.0);

                if is_empty {
                    // Exact Claude Desktop centered hero: greeting + composer card together!
                    let top_pad = (ui.available_height() * 0.24).max(40.0);
                    ui.add_space(top_pad);
                    ui.horizontal(|ui| {
                        ui.add_space(side_pad);
                        ui.vertical(|ui| {
                            ui.set_width(col_width);
                            ui.vertical_centered(|ui| {
                                ui.horizontal(|ui| {
                                    let approx = 390.0;
                                    ui.add_space(((col_width - approx) * 0.5).max(0.0));
                                    draw_starburst(ui, 26.0, p.accent);
                                    ui.add_space(10.0);
                                    ui.label(
                                        RichText::new("Ready when you are")
                                            .font(FontId::new(31.0, serif_family()))
                                            .color(p.text),
                                    );
                                });
                            });
                            ui.add_space(24.0);
                            self.render_pending_cards(ui, p);
                            self.render_composer_card(ui, &ctx, p);
                            ui.add_space(14.0);
                            let mut chosen = None;
                            ui.horizontal(|ui| {
                                let starters = [
                                    "Explain this architecture",
                                    "Find and fix a bug",
                                    "Review git changes",
                                ];
                                ui.add_space(((col_width - 470.0) * 0.5).max(0.0));
                                for s in starters {
                                    if ui
                                        .add(
                                            egui::Button::new(
                                                RichText::new(s).size(12.0).color(p.muted),
                                            )
                                            .fill(Color32::TRANSPARENT)
                                            .stroke(Stroke::new(1.0, p.hairline))
                                            .corner_radius(CornerRadius::same(16))
                                            .min_size(Vec2::new(148.0, 30.0)),
                                        )
                                        .clicked()
                                    {
                                        chosen = Some(s.to_string());
                                    }
                                    ui.add_space(8.0);
                                }
                            });
                            if let Some(prompt) = chosen {
                                self.send_prompt(prompt);
                            }
                        });
                    });
                } else {
                    ScrollArea::vertical()
                        .auto_shrink([false, false])
                        .stick_to_bottom(true)
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.add_space(side_pad);
                                ui.vertical(|ui| {
                                    ui.set_width(col_width);
                                    for item in &self.transcript.items {
                                        render_item(ui, p, item);
                                        ui.add_space(16.0);
                                    }
                                });
                            });
                        });
                }
            });
    }

    fn render_settings_modal(&mut self, ctx: &egui::Context, p: Palette) {
        if !self.show_settings {
            return;
        }
        egui::Window::new("Workspace & model")
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
            .fixed_size(Vec2::new(420.0, 260.0))
            .frame(
                Frame::new()
                    .fill(p.surface_bg)
                    .stroke(Stroke::new(1.0, p.border))
                    .corner_radius(CornerRadius::same(16))
                    .inner_margin(Margin::same(18)),
            )
            .show(ctx, |ui| {
                ui.label(RichText::new("Workspace folder").size(12.0).color(p.muted));
                ui.add(
                    TextEdit::singleline(&mut self.config.workspace)
                        .desired_width(ui.available_width()),
                );
                ui.add_space(10.0);
                ui.label(RichText::new("Custom model id").size(12.0).color(p.muted));
                ui.add(
                    TextEdit::singleline(&mut self.config.model)
                        .hint_text("provider default")
                        .desired_width(ui.available_width()),
                );
                ui.add_space(10.0);
                ui.label(RichText::new("ramharness executable").size(12.0).color(p.muted));
                ui.add(
                    TextEdit::singleline(&mut self.config.exe)
                        .desired_width(ui.available_width()),
                );
                ui.add_space(16.0);
                ui.horizontal(|ui| {
                    if ui
                        .add(
                            egui::Button::new(RichText::new("Reconnect").color(Color32::WHITE))
                                .fill(p.accent)
                                .corner_radius(CornerRadius::same(8))
                                .min_size(Vec2::new(96.0, 30.0)),
                        )
                        .clicked()
                    {
                        self.show_settings = false;
                        self.connect(ctx);
                    }
                    if ui
                        .add(
                            egui::Button::new(RichText::new("Switch model").color(p.text))
                                .fill(p.hover_bg)
                                .corner_radius(CornerRadius::same(8))
                                .min_size(Vec2::new(96.0, 30.0)),
                        )
                        .clicked()
                        && let (Some(backend), Some(sid)) = (&self.backend, &self.session_id)
                        && !self.config.model.trim().is_empty()
                    {
                        let route = if self.config.model.contains(':') {
                            self.config.model.trim().to_string()
                        } else {
                            format!("{}:{}", self.config.provider, self.config.model.trim())
                        };
                        let _ = backend.switch_model(sid, &route);
                        self.show_settings = false;
                    }
                    if ui
                        .add(
                            egui::Button::new(RichText::new("Close").color(p.text))
                                .fill(p.hover_bg)
                                .corner_radius(CornerRadius::same(8))
                                .min_size(Vec2::new(72.0, 30.0)),
                        )
                        .clicked()
                    {
                        self.show_settings = false;
                    }
                });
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
            .anchor(egui::Align2::CENTER_TOP, Vec2::new(0.0, 88.0))
            .fixed_size(Vec2::new(420.0, 240.0))
            .frame(
                Frame::new()
                    .fill(p.surface_bg)
                    .stroke(Stroke::new(1.0, p.border))
                    .corner_radius(CornerRadius::same(14))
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
                for (id, label) in [
                    ("new", "New chat"),
                    ("theme", "Switch dark / light theme"),
                    ("plan", "Toggle plan mode"),
                    ("files", "Toggle workspace files drawer"),
                    ("settings", "Workspace & model settings"),
                    ("stop", "Stop running turn"),
                ] {
                    if !q.is_empty() && !label.to_ascii_lowercase().contains(&q) && !id.contains(&q)
                    {
                        continue;
                    }
                    let btn = egui::Button::new(RichText::new(label).color(p.text))
                        .fill(Color32::TRANSPARENT)
                        .stroke(Stroke::NONE)
                        .corner_radius(CornerRadius::same(8))
                        .min_size(Vec2::new(ui.available_width(), 30.0));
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
                "settings" => self.show_settings = true,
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
        self.render_main(ui, p);
        self.render_settings_modal(&ctx, p);
        self.render_command_palette(&ctx, p);
    }
}

/// Draws a refined terracotta starburst emblem matching Claude Desktop's visual mark.
fn draw_starburst(ui: &mut egui::Ui, size: f32, color: Color32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(size), egui::Sense::hover());
    let center = rect.center();
    let rays = 12usize;
    let outer = size * 0.48;
    let stroke = Stroke::new((size * 0.095).max(1.8), color);
    for i in 0..rays {
        let angle = (i as f32 / rays as f32) * TAU;
        let len = if i % 2 == 0 { outer } else { outer * 0.72 };
        let end = Pos2::new(center.x + angle.cos() * len, center.y + angle.sin() * len);
        ui.painter().line_segment([center, end], stroke);
    }
}

fn sidebar_row(
    ui: &mut egui::Ui,
    p: Palette,
    icon: &str,
    label: &str,
    active: bool,
    emphasize: bool,
) -> bool {
    let fill = if active { p.hover_bg } else { Color32::TRANSPARENT };
    let text_color = if emphasize || active { p.text } else { p.muted };
    let text = format!("{icon}   {label}");
    let btn = egui::Button::new(RichText::new(text).size(13.0).color(text_color))
        .fill(fill)
        .stroke(Stroke::NONE)
        .corner_radius(CornerRadius::same(8))
        .min_size(Vec2::new(ui.available_width(), 30.0));
    ui.add(btn).clicked()
}

fn ghost_pill(ui: &mut egui::Ui, p: Palette, label: &str, active: bool) -> egui::Response {
    let fill = if active {
        p.accent_soft
    } else {
        Color32::TRANSPARENT
    };
    let fg = if active { p.accent } else { p.muted };
    let stroke = if active {
        Stroke::new(1.0, p.accent)
    } else {
        Stroke::new(1.0, p.hairline)
    };
    ui.add(
        egui::Button::new(RichText::new(label).size(12.0).color(fg))
            .fill(fill)
            .stroke(stroke)
            .corner_radius(CornerRadius::same(14))
            .min_size(Vec2::new(30.0, 26.0)),
    )
}

fn circle_button(
    ui: &mut egui::Ui,
    bg: Color32,
    fg: Color32,
    glyph: &str,
) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(30.0), egui::Sense::click());
    ui.painter().circle_filled(rect.center(), 15.0, bg);
    ui.painter().text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        glyph,
        FontId::proportional(14.5),
        fg,
    );
    resp
}

fn render_item(ui: &mut egui::Ui, p: Palette, item: &Item) {
    match item {
        Item::User { text } => {
            ui.with_layout(Layout::right_to_left(Align::TOP), |ui| {
                Frame::new()
                    .fill(p.user_bubble)
                    .corner_radius(CornerRadius::same(16))
                    .inner_margin(Margin::symmetric(16, 10))
                    .show(ui, |ui| {
                        ui.set_max_width(560.0);
                        ui.label(RichText::new(text).size(14.5).color(p.text));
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
                .stroke(Stroke::new(1.0, p.hairline))
                .corner_radius(CornerRadius::same(12))
                .inner_margin(Margin::symmetric(12, 8))
                .show(ui, |ui| {
                    let header = format!("●  {tool}  ·  {summary}");
                    egui::CollapsingHeader::new(
                        RichText::new(header).monospace().size(12.2).color(dot_color),
                    )
                    .id_salt(call_id)
                    .default_open(!diff.is_empty())
                    .show(ui, |ui| {
                        if !diff.is_empty() {
                            Frame::new()
                                .fill(p.code_bg)
                                .corner_radius(CornerRadius::same(8))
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
                    .color(p.faint),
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
