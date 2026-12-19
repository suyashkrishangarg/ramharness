//! Claude-Desktop-style native Rust GUI for `ramharness`.

use std::collections::VecDeque;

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
    show_settings: bool,
    context_limit: u64,
}

impl RamharnessApp {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        let workspace = std::env::current_dir()
            .map(|p| p.display().to_string())
            .unwrap_or_else(|_| ".".to_string());
        let theme = ThemeMode::Dark;
        Palette::for_mode(theme).apply(&cc.egui_ctx, theme);
        let config = LaunchConfig {
            exe: default_exe(),
            workspace,
            provider: "echo".to_string(),
            model: String::new(),
            permission_mode: "workspace-write".to_string(),
            plan: false,
            allow_network: false,
        };
        let mut app = Self {
            theme,
            config,
            backend: None,
            session_id: None,
            sessions: Vec::new(),
            transcript: Transcript::default(),
            input: String::new(),
            running: false,
            status_line: "Ready — click New chat or send a message".to_string(),
            approvals: VecDeque::new(),
            show_settings: false,
            context_limit: 128_000,
        };
        app.connect(&cc.egui_ctx);
        app
    }

    fn connect(&mut self, ctx: &egui::Context) {
        let ctx_clone = ctx.clone();
        self.transcript.clear();
        self.approvals.clear();
        self.running = false;
        self.session_id = None;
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
                    self.status_line = "Backend disconnected. Click New chat to reconnect."
                        .to_string();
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
            .default_size(256.0)
            .size_range(210.0..=360.0)
            .frame(
                Frame::new()
                    .fill(p.sidebar_bg)
                    .inner_margin(Margin::symmetric(14, 14)),
            )
            .show(root_ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new("ramharness").size(18.0).strong().color(p.text));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let toggle = match self.theme {
                            ThemeMode::Dark => "Light",
                            ThemeMode::Light => "Dark",
                        };
                        if ui.small_button(toggle).clicked() {
                            self.theme = match self.theme {
                                ThemeMode::Dark => ThemeMode::Light,
                                ThemeMode::Light => ThemeMode::Dark,
                            };
                            Palette::for_mode(self.theme).apply(&ctx, self.theme);
                        }
                    });
                });
                ui.add_space(10.0);

                if ui
                    .add_sized(
                        [ui.available_width(), 34.0],
                        egui::Button::new(RichText::new("+ New chat").strong().color(Color32::WHITE))
                            .fill(p.accent)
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
                ui.checkbox(&mut self.config.plan, "Plan mode");
                ui.checkbox(&mut self.config.allow_network, "Allow network");

                if (prev_mode != self.config.permission_mode || prev_plan != self.config.plan)
                    && let (Some(backend), Some(sid)) = (&self.backend, &self.session_id)
                {
                    let _ = backend.set_mode(sid, &self.config.permission_mode, self.config.plan);
                }

                ui.add_space(10.0);
                if ui.small_button("Workspace & exe settings").clicked() {
                    self.show_settings = !self.show_settings;
                }
                if self.show_settings {
                    ui.add_space(6.0);
                    ui.label(RichText::new("Workspace").size(11.0).color(p.muted));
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
                ScrollArea::vertical().max_height(260.0).show(ui, |ui| {
                    let mut resume_id = None;
                    for s in &self.sessions {
                        let active = self.session_id.as_deref() == Some(s.session_id.as_str());
                        let label = format!("{}  ({} ev)", short_id(&s.session_id), s.event_count);
                        let resp = ui.selectable_label(active, label);
                        if resp.clicked() && !active {
                            resume_id = Some(s.session_id.clone());
                        }
                    }
                    if let (Some(sid), Some(backend)) = (resume_id, &self.backend) {
                        self.transcript.clear();
                        let _ = backend.resume_session(&sid);
                    }
                });

                ui.with_layout(Layout::bottom_up(Align::LEFT), |ui| {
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
                    ui.label(
                        RichText::new(&self.status_line)
                            .size(11.0)
                            .color(p.muted),
                    );
                });
            });
    }

    fn render_main(&mut self, root_ui: &mut egui::Ui, p: Palette) {
        let ctx = root_ui.ctx().clone();
        egui::CentralPanel::default()
            .frame(
                Frame::new()
                    .fill(p.canvas_bg)
                    .inner_margin(Margin::symmetric(24, 16)),
            )
            .show(root_ui, |ui| {
                let col_width = ui.available_width().min(780.0);
                let side_pad = ((ui.available_width() - col_width) * 0.5).max(0.0);

                let bottom_reserve = if self.approvals.is_empty() { 118.0 } else { 210.0 };
                let scroll_height = (ui.available_height() - bottom_reserve).max(120.0);

                // Centered conversation column
                ScrollArea::vertical()
                    .max_height(scroll_height)
                    .auto_shrink([false, false])
                    .stick_to_bottom(true)
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.add_space(side_pad);
                            ui.vertical(|ui| {
                                ui.set_width(col_width);
                                if self.transcript.items.is_empty() {
                                    self.render_empty_state(ui, p);
                                } else {
                                    for item in &self.transcript.items {
                                        render_item(ui, p, item);
                                        ui.add_space(10.0);
                                    }
                                }
                            });
                        });
                    });

                ui.add_space(10.0);

                // Inline approval card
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
                                                .fill(p.ok),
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
                                                let _ = backend.resolve_approval(&approval.id, false);
                                            }
                                            self.approvals.pop_front();
                                        }
                                    });
                                });
                        });
                    });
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
                                let cancel_key = self.running
                                    && ctx.input(|i| i.key_pressed(Key::Escape));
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

    fn render_empty_state(&mut self, ui: &mut egui::Ui, p: Palette) {
        ui.add_space(64.0);
        ui.vertical_centered(|ui| {
            ui.label(
                RichText::new("What are we building today?")
                    .size(26.0)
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
            ui.add_space(24.0);
            let starters = [
                "Explain this repository's architecture",
                "Find and fix the most important bug",
                "Review my uncommitted git changes",
            ];
            let mut chosen = None;
            ui.horizontal_wrapped(|ui| {
                ui.add_space((ui.available_width() - 560.0).max(0.0) * 0.5);
                for starter in starters {
                    if ui
                        .add(
                            egui::Button::new(RichText::new(starter).size(12.5).color(p.text))
                                .fill(p.surface_bg)
                                .stroke(Stroke::new(1.0, p.border))
                                .corner_radius(CornerRadius::same(10))
                                .min_size(Vec2::new(175.0, 38.0)),
                        )
                        .clicked()
                    {
                        chosen = Some(starter.to_string());
                    }
                }
            });
            if let Some(prompt) = chosen {
                self.send_prompt(prompt);
            }
        });
    }
}

impl eframe::App for RamharnessApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.drain_backend();
        let p = Palette::for_mode(self.theme);
        self.render_sidebar(ui, p);
        self.render_main(ui, p);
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
            ui.label(RichText::new(text).size(14.0).color(p.text));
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
