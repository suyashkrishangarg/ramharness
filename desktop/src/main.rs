//! Entry point for `ramharness-desktop`.

mod app;
mod markdown;
mod rpc;
mod theme;
mod transcript;

use eframe::egui;

fn main() -> eframe::Result<()> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("ramharness")
            .with_inner_size([1120.0, 680.0])
            .with_min_inner_size([820.0, 520.0]),
        ..Default::default()
    };
    eframe::run_native(
        "ramharness",
        options,
        Box::new(|cc| Ok(Box::new(app::RamharnessApp::new(cc)))),
    )
}
