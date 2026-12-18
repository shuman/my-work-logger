mod app;
mod engine;
mod export;
mod icon;
mod invoice;
mod mirror;
mod model;
mod pdf;
mod dock;
mod sync;
mod notes;
mod storage;
mod titlebar;
mod ui;

use app::WorkLoggerApp;
use eframe::egui;

const APP_ICON_PNG: &[u8] = include_bytes!("../assets/app-icon-256.png");

fn main() -> eframe::Result<()> {
    let mut viewport = egui::ViewportBuilder::default()
        .with_title("My Work Logger")
        .with_inner_size([1280.0, 820.0])
        .with_min_inner_size([900.0, 600.0])
        // Seamless window: content runs under a transparent title bar, the header
        // doubles as the drag area, and the window buttons sit inside it.
        .with_fullsize_content_view(true)
        .with_titlebar_shown(false)
        .with_title_shown(false);

    if let Ok(icon) = eframe::icon_data::from_png_bytes(APP_ICON_PNG) {
        viewport = viewport.with_icon(icon);
    }

    let options = eframe::NativeOptions {
        viewport,
        renderer: eframe::Renderer::Wgpu,
        // Reopen with the last window size, position and maximized/full-screen state
        persist_window: true,
        ..Default::default()
    };

    eframe::run_native(
        "My Work Logger",
        options,
        Box::new(|cc| Ok(Box::new(WorkLoggerApp::new(cc)))),
    )
}
