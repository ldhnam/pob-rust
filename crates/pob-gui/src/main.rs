//! Desktop and web GUI for the Rust port of Path of Building (PoB), built on egui/eframe
//! (see ADR-005).
//!
//! `main` loads the game data, then hands it to [`app::App`], which draws the whole window.
//! There are two `main` functions: one for native builds and one for the browser (wasm32).
//! `#[cfg(...)]` compiles only the one that matches the target.

mod app;
mod compare;
mod data;
mod debug;
mod tabs;
mod text;
mod timeless;
mod ui;
mod undo;

use web_time::Instant;

#[cfg(not(target_arch = "wasm32"))]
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
    // eframe calls this closure once to build the app. `move` hands ownership of `data`,
    // `started` and `open_path` to the closure, because it runs after `main`'s locals are gone.
    eframe::run_native(
        "pob-rust",
        options,
        Box::new(move |cc| Ok(Box::new(app::App::new(cc, data, started, open_path)))),
    )
}

/// Web entry: load the data, then run the app on the page's `<canvas id="pob_canvas">`.
#[cfg(target_arch = "wasm32")]
fn main() {
    use wasm_bindgen::JsCast;
    // The browser has no blocking I/O, so the work runs as an async task. `spawn_local`
    // starts it on the page's event loop and `main` returns right away.
    wasm_bindgen_futures::spawn_local(async {
        let started = Instant::now();
        let document = web_sys::window().and_then(|w| w.document()).expect("browser document");
        let status = document.get_element_by_id("status");
        let data = match data::load_game_data().await {
            Ok(d) => d,
            Err(e) => {
                if let Some(s) = status {
                    s.set_text_content(Some(&format!("Couldn't load game data: {e}")));
                }
                return;
            }
        };
        if let Some(s) = &status {
            s.remove();
        }
        let canvas = document
            .get_element_by_id("pob_canvas")
            .and_then(|c| c.dyn_into::<web_sys::HtmlCanvasElement>().ok())
            .expect("<canvas id=\"pob_canvas\">");
        eframe::WebRunner::new()
            .start(
                canvas,
                eframe::WebOptions::default(),
                Box::new(move |cc| Ok(Box::new(app::App::new(cc, data, started, None)))),
            )
            .await
            .expect("starting the app");
    });
}
