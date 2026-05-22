#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod config;
mod ffmpeg;
mod logger;
mod platform;
mod queue;
mod telemetry;

fn main() -> eframe::Result<()> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("PRESSURE")
            .with_inner_size([820.0, 700.0])
            .with_min_inner_size([600.0, 480.0]),
        ..Default::default()
    };

    eframe::run_native(
        "PRESSURE",
        options,
        Box::new(|cc| Ok(Box::new(app::PressureApp::new(cc)))),
    )
}
