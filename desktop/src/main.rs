//! Entry point for `ramharness-desktop`.

mod app;
mod rpc;
mod theme;
mod transcript;

use eframe::egui;

fn main() -> eframe::Result<()> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("ramharness")
            .with_inner_size([1280.0, 820.0])
            .with_min_inner_size([840.0, 560.0]),
        ..Default::default()
    };
    eframe::run_native(
        "ramharness",
        options,
        Box::new(|cc| Ok(Box::new(app::RamharnessApp::new(cc)))),
    )
}
