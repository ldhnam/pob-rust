//! Path of Building in Rust: desktop GUI (egui/eframe, see ADR-005).

mod app;
mod data;
mod debug;
mod tabs;
mod text;

use std::time::Instant;

fn main() -> eframe::Result<()> {
    let started = Instant::now();
    let data = match data::load_game_data() {
        Ok(d) => d,
        Err(e) => {
            eprintln!("error: {e}");
            std::process::exit(1);
        }
    };
    // Optional build file to open: `pob-gui path/to/build.xml`.
    let open_path = std::env::args().nth(1);
    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_inner_size([1500.0, 950.0])
            .with_min_inner_size([900.0, 600.0])
            .with_title("Path of Building (Rust)"),
        ..Default::default()
    };
    eframe::run_native(
        "pob-rust",
        options,
        Box::new(move |cc| Ok(Box::new(app::App::new(cc, data, started, open_path)))),
    )
}
