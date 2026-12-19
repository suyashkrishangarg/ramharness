//! Claude-Desktop-inspired warm neutral palette for `ramharness-desktop`.
//!
//! Follows `design-taste-frontend`: restrained warm charcoal (dark) and
//! parchment cream (light) surfaces, single terracotta accent, calm sage/crimson
//! status tones, zero preset purple or neon glow.

use eframe::egui;
use eframe::egui::Color32;
use eframe::egui::CornerRadius;
use eframe::egui::Stroke;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ThemeMode {
    Dark,
    Light,
}

#[derive(Debug, Clone, Copy)]
pub struct Palette {
    pub sidebar_bg: Color32,
    pub canvas_bg: Color32,
    pub surface_bg: Color32,
    pub surface_alt: Color32,
    pub border: Color32,
    pub border_focus: Color32,
    pub text: Color32,
    pub muted: Color32,
    pub accent: Color32,
    pub accent_soft: Color32,
    pub ok: Color32,
    pub ok_bg: Color32,
    pub err: Color32,
    pub err_bg: Color32,
    pub warn: Color32,
    pub code_bg: Color32,
}

impl Palette {
    pub fn for_mode(mode: ThemeMode) -> Self {
        match mode {
            ThemeMode::Dark => Self {
                sidebar_bg: Color32::from_rgb(20, 19, 18),
                canvas_bg: Color32::from_rgb(27, 26, 24),
                surface_bg: Color32::from_rgb(36, 34, 32),
                surface_alt: Color32::from_rgb(44, 41, 38),
                border: Color32::from_rgb(54, 50, 46),
                border_focus: Color32::from_rgb(217, 119, 87),
                text: Color32::from_rgb(236, 233, 225),
                muted: Color32::from_rgb(154, 148, 138),
                accent: Color32::from_rgb(217, 119, 87),
                accent_soft: Color32::from_rgba_unmultiplied(217, 119, 87, 34),
                ok: Color32::from_rgb(114, 186, 128),
                ok_bg: Color32::from_rgba_unmultiplied(114, 186, 128, 28),
                err: Color32::from_rgb(224, 108, 117),
                err_bg: Color32::from_rgba_unmultiplied(224, 108, 117, 28),
                warn: Color32::from_rgb(229, 192, 123),
                code_bg: Color32::from_rgb(22, 21, 19),
            },
            ThemeMode::Light => Self {
                sidebar_bg: Color32::from_rgb(237, 234, 226),
                canvas_bg: Color32::from_rgb(246, 244, 238),
                surface_bg: Color32::from_rgb(255, 255, 255),
                surface_alt: Color32::from_rgb(241, 238, 230),
                border: Color32::from_rgb(223, 219, 208),
                border_focus: Color32::from_rgb(200, 100, 66),
                text: Color32::from_rgb(30, 28, 25),
                muted: Color32::from_rgb(111, 106, 97),
                accent: Color32::from_rgb(200, 100, 66),
                accent_soft: Color32::from_rgba_unmultiplied(200, 100, 66, 26),
                ok: Color32::from_rgb(46, 125, 71),
                ok_bg: Color32::from_rgba_unmultiplied(46, 125, 71, 22),
                err: Color32::from_rgb(186, 52, 62),
                err_bg: Color32::from_rgba_unmultiplied(186, 52, 62, 22),
                warn: Color32::from_rgb(176, 122, 22),
                code_bg: Color32::from_rgb(238, 235, 227),
            },
        }
    }

    pub fn apply(&self, ctx: &egui::Context, mode: ThemeMode) {
        let mut visuals = match mode {
            ThemeMode::Dark => egui::Visuals::dark(),
            ThemeMode::Light => egui::Visuals::light(),
        };
        visuals.panel_fill = self.canvas_bg;
        visuals.window_fill = self.surface_bg;
        visuals.extreme_bg_color = self.surface_bg;
        visuals.faint_bg_color = self.surface_alt;
        visuals.override_text_color = Some(self.text);
        visuals.selection.bg_fill = self.accent_soft;
        visuals.selection.stroke = Stroke::new(1.0, self.accent);
        visuals.window_stroke = Stroke::new(1.0, self.border);
        visuals.widgets.noninteractive.bg_fill = self.surface_bg;
        visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0, self.border);
        visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0, self.text);
        visuals.widgets.inactive.bg_fill = self.surface_alt;
        visuals.widgets.inactive.bg_stroke = Stroke::new(1.0, self.border);
        visuals.widgets.inactive.fg_stroke = Stroke::new(1.0, self.text);
        visuals.widgets.inactive.corner_radius = CornerRadius::same(8);
        visuals.widgets.hovered.bg_fill = self.surface_alt;
        visuals.widgets.hovered.bg_stroke = Stroke::new(1.0, self.border_focus);
        visuals.widgets.hovered.corner_radius = CornerRadius::same(8);
        visuals.widgets.active.bg_fill = self.accent_soft;
        visuals.widgets.active.bg_stroke = Stroke::new(1.0, self.accent);
        visuals.widgets.active.corner_radius = CornerRadius::same(8);
        ctx.set_visuals(visuals);
    }
}
