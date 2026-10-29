//! Digital Ternary Logic: a balanced-ternary logic simulator.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod canvas;
mod circuits;
mod demo;
mod editor;
mod menus;
mod sim_runner;
mod theme;

fn main() -> eframe::Result {
    // DTL_WINDOW=WIDTHxHEIGHT sets the initial size (handy for checking layouts).
    let size = std::env::var("DTL_WINDOW")
        .ok()
        .and_then(|v| {
            v.split_once('x')
                .and_then(|(w, h)| Some([w.parse().ok()?, h.parse().ok()?]))
        })
        .unwrap_or([1280.0, 800.0]);
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Digital Ternary Logic")
            .with_inner_size(size)
            .with_min_inner_size([800.0, 500.0]),
        ..Default::default()
    };
    eframe::run_native(
        "Digital Ternary Logic",
        options,
        Box::new(|cc| Ok(Box::new(app::DtlApp::new(cc)))),
    )
}
