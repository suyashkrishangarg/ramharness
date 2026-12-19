//! Exact Claude Desktop warm neutral palette and typography setup.

use eframe::egui;
use eframe::egui::Color32;
use eframe::egui::CornerRadius;
use eframe::egui::FontData;
use eframe::egui::FontDefinitions;
use eframe::egui::FontFamily;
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
    pub user_bubble: Color32,
    pub hover_bg: Color32,
    pub hairline: Color32,
    pub border: Color32,
    pub text: Color32,
    pub muted: Color32,
    pub faint: Color32,
    pub accent: Color32,
    pub accent_soft: Color32,
    pub ok: Color32,
    pub ok_bg: Color32,
    pub err: Color32,
    pub err_bg: Color32,
    pub warn: Color32,
    pub code_bg: Color32,
    pub code_text: Color32,
}

impl Palette {
    pub fn for_mode(mode: ThemeMode) -> Self {
        match mode {
            // Exact Claude Desktop dark warm charcoal palette
            ThemeMode::Dark => Self {
                sidebar_bg: Color32::from_rgb(31, 30, 28),   // #1F1E1C
                canvas_bg: Color32::from_rgb(38, 38, 36),    // #262624
                surface_bg: Color32::from_rgb(48, 48, 46),   // #30302E
                user_bubble: Color32::from_rgb(20, 20, 19),  // #141413
                hover_bg: Color32::from_rgb(44, 43, 40),     // #2C2B28
                hairline: Color32::from_rgb(49, 48, 45),     // #31302D
                border: Color32::from_rgb(66, 65, 61),       // #42413D
                text: Color32::from_rgb(250, 249, 245),      // #FAF9F5
                muted: Color32::from_rgb(166, 163, 155),     // #A6A39B
                faint: Color32::from_rgb(120, 118, 112),     // #787670
                accent: Color32::from_rgb(217, 119, 87),     // #D97757
                accent_soft: Color32::from_rgba_unmultiplied(217, 119, 87, 36),
                ok: Color32::from_rgb(114, 186, 128),
                ok_bg: Color32::from_rgba_unmultiplied(114, 186, 128, 28),
                err: Color32::from_rgb(224, 108, 117),
                err_bg: Color32::from_rgba_unmultiplied(224, 108, 117, 28),
                warn: Color32::from_rgb(229, 192, 123),
                code_bg: Color32::from_rgb(26, 25, 23),      // #1A1917
                code_text: Color32::from_rgb(196, 218, 230),
            },
            // Exact Claude Desktop parchment light palette
            ThemeMode::Light => Self {
                sidebar_bg: Color32::from_rgb(240, 238, 230), // #F0EEE6
                canvas_bg: Color32::from_rgb(250, 249, 245),  // #FAF9F5
                surface_bg: Color32::from_rgb(255, 255, 255), // #FFFFFF
                user_bubble: Color32::from_rgb(240, 238, 230),
                hover_bg: Color32::from_rgb(230, 227, 218),
                hairline: Color32::from_rgb(226, 223, 213),
                border: Color32::from_rgb(216, 212, 200),
                text: Color32::from_rgb(20, 20, 19),          // #141413
                muted: Color32::from_rgb(115, 114, 108),      // #73726C
                faint: Color32::from_rgb(154, 152, 145),
                accent: Color32::from_rgb(217, 119, 87),      // #D97757
                accent_soft: Color32::from_rgba_unmultiplied(217, 119, 87, 28),
                ok: Color32::from_rgb(46, 125, 71),
                ok_bg: Color32::from_rgba_unmultiplied(46, 125, 71, 22),
                err: Color32::from_rgb(186, 52, 62),
                err_bg: Color32::from_rgba_unmultiplied(186, 52, 62, 22),
                warn: Color32::from_rgb(176, 122, 22),
                code_bg: Color32::from_rgb(238, 236, 228),
                code_text: Color32::from_rgb(38, 86, 118),
            },
        }
    }

    pub fn apply(&self, ctx: &egui::Context, mode: ThemeMode) {
        let mut visuals = match mode {
            ThemeMode::Dark => egui::Visuals::dark(),
            ThemeMode::Light => egui::Visuals::light(),
        };
        visuals.dark_mode = mode == ThemeMode::Dark;
        visuals.panel_fill = self.canvas_bg;
        visuals.window_fill = self.surface_bg;
        visuals.extreme_bg_color = self.surface_bg;
        visuals.faint_bg_color = self.hover_bg;
        visuals.text_edit_bg_color = Some(Color32::TRANSPARENT);
        visuals.override_text_color = None;
        visuals.selection.bg_fill = self.accent_soft;
        visuals.selection.stroke = Stroke::new(1.0, self.accent);
        visuals.window_stroke = Stroke::new(1.0, self.border);
        visuals.window_corner_radius = CornerRadius::same(14);
        visuals.menu_corner_radius = CornerRadius::same(12);
        visuals.button_frame = false;

        // Quiet borderless controls by default (Claude Desktop style)
        visuals.widgets.noninteractive.bg_fill = self.surface_bg;
        visuals.widgets.noninteractive.weak_bg_fill = Color32::TRANSPARENT;
        visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0, self.hairline);
        visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0, self.text);
        visuals.widgets.noninteractive.corner_radius = CornerRadius::same(8);

        visuals.widgets.inactive.bg_fill = self.hover_bg;
        visuals.widgets.inactive.weak_bg_fill = Color32::TRANSPARENT;
        visuals.widgets.inactive.bg_stroke = Stroke::NONE;
        visuals.widgets.inactive.fg_stroke = Stroke::new(1.0, self.muted);
        visuals.widgets.inactive.corner_radius = CornerRadius::same(8);

        visuals.widgets.hovered.bg_fill = self.hover_bg;
        visuals.widgets.hovered.weak_bg_fill = self.hover_bg;
        visuals.widgets.hovered.bg_stroke = Stroke::NONE;
        visuals.widgets.hovered.fg_stroke = Stroke::new(1.0, self.text);
        visuals.widgets.hovered.corner_radius = CornerRadius::same(8);

        visuals.widgets.active.bg_fill = self.accent_soft;
        visuals.widgets.active.weak_bg_fill = self.accent_soft;
        visuals.widgets.active.bg_stroke = Stroke::NONE;
        visuals.widgets.active.fg_stroke = Stroke::new(1.0, self.text);
        visuals.widgets.active.corner_radius = CornerRadius::same(8);

        visuals.widgets.open.bg_fill = self.hover_bg;
        visuals.widgets.open.weak_bg_fill = self.hover_bg;
        visuals.widgets.open.bg_stroke = Stroke::new(1.0, self.border);
        visuals.widgets.open.fg_stroke = Stroke::new(1.0, self.text);
        visuals.widgets.open.corner_radius = CornerRadius::same(8);

        let theme = match mode {
            ThemeMode::Dark => egui::Theme::Dark,
            ThemeMode::Light => egui::Theme::Light,
        };
        ctx.set_theme(theme);
        ctx.set_visuals_of(theme, visuals);
    }
}

/// Loads clean native sans (Segoe UI), editorial serif (Georgia) for greetings,
/// and crisp monospace (Cascadia Code / Consolas) for code & diffs.
pub fn install_fonts(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();

    let sans_candidates = [
        r"C:\Windows\Fonts\segoeui.ttf",
        "/System/Library/Fonts/SFNS.ttf",
        "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
    ];
    for path in sans_candidates {
        if let Ok(bytes) = std::fs::read(path) {
            fonts
                .font_data
                .insert("ui_sans".to_string(), FontData::from_owned(bytes).into());
            fonts
                .families
                .entry(FontFamily::Proportional)
                .or_default()
                .insert(0, "ui_sans".to_string());
            break;
        }
    }

    let serif_candidates = [
        r"C:\Windows\Fonts\georgia.ttf",
        "/System/Library/Fonts/Supplemental/Georgia.ttf",
        "/usr/share/fonts/truetype/dejavu/DejaVuSerif.ttf",
    ];
    for path in serif_candidates {
        if let Ok(bytes) = std::fs::read(path) {
            fonts
                .font_data
                .insert("display_serif".to_string(), FontData::from_owned(bytes).into());
            fonts
                .families
                .entry(FontFamily::Name("serif".into()))
                .or_default()
                .push("display_serif".to_string());
            break;
        }
    }
    // Always ensure serif family falls back to proportional
    fonts
        .families
        .entry(FontFamily::Name("serif".into()))
        .or_default()
        .push("ui_sans".to_string());

    let mono_candidates = [
        r"C:\Windows\Fonts\CascadiaCode.ttf",
        r"C:\Windows\Fonts\consola.ttf",
        "/System/Library/Fonts/SFNSMono.ttf",
        "/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf",
    ];
    for path in mono_candidates {
        if let Ok(bytes) = std::fs::read(path) {
            fonts
                .font_data
                .insert("ui_mono".to_string(), FontData::from_owned(bytes).into());
            fonts
                .families
                .entry(FontFamily::Monospace)
                .or_default()
                .insert(0, "ui_mono".to_string());
            break;
        }
    }

    ctx.set_fonts(fonts);
}

pub fn serif_family() -> FontFamily {
    FontFamily::Name("serif".into())
}
