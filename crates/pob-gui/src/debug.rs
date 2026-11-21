//! Developer hooks (environment variables), used to check the UI without a human at the screen:
//!
//! - `POB_GUI_SCREENSHOT=<path.png>`: after ~2 s (so background loading finishes), save a PNG of
//!   the window and quit.
//! - `POB_GUI_BENCH=1`: redraw continuously for 5 s (after 2 s of loading), print the frame rate,
//!   then quit.
//! - `POB_GUI_SCREENSHOT_DELAY=<seconds>`: wait longer before the screenshot (default 2).
//! - `POB_GUI_IMPORT=<code or link>`: import a build at startup, as the Import/Export tab does.
//! - `POB_GUI_TAB=<name>`: start on a tab (e.g. `skills`).
//! - `POB_GUI_TREE_URL=<tree link>`: start with that tree allocated.
//! - `POB_GUI_HOVER_NODE=<node id>`: draw the tree as if that node were hovered.
//! - `POB_GUI_TREE_VIEW=<x>,<y>,<zoom>`: start the tree view centred on a tree position.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use eframe::egui;

#[derive(Default)]
pub struct DebugHooks {
    bench: Option<Bench>,
    screenshot: Option<String>,
    started: Option<web_time::Instant>,
    requested: bool,
    done: Arc<AtomicBool>,
}

impl DebugHooks {
    pub fn from_env() -> Self {
        Self {
            screenshot: std::env::var("POB_GUI_SCREENSHOT").ok(),
            bench: std::env::var_os("POB_GUI_BENCH").map(|_| Bench::default()),
            ..Default::default()
        }
    }

    /// Call once per frame.
    pub fn frame(&mut self, ctx: &egui::Context) {
        if let Some(b) = &mut self.bench {
            if b.tick() {
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
            ctx.request_repaint();
        }
        let Some(path) = self.screenshot.clone() else { return };
        let started = *self.started.get_or_insert_with(web_time::Instant::now);
        let delay: f64 = std::env::var("POB_GUI_SCREENSHOT_DELAY")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(2.0);
        if !self.requested && started.elapsed() > web_time::Duration::from_secs_f64(delay) {
            self.requested = true;
            let done = self.done.clone();
            let repaint = ctx.clone();
            ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(
                egui::ScreenshotCallback::new(move |img| {
                    let [w, h] = img.size;
                    let bytes: Vec<u8> = img.pixels.iter().flat_map(|c| c.to_array()).collect();
                    match image::save_buffer(
                        &path,
                        &bytes,
                        w as u32,
                        h as u32,
                        image::ExtendedColorType::Rgba8,
                    ) {
                        Ok(()) => println!("saved {path}"),
                        Err(e) => eprintln!("screenshot failed: {e}"),
                    }
                    done.store(true, Ordering::SeqCst);
                    repaint.request_repaint();
                }),
            ));
        }
        if self.done.load(Ordering::SeqCst) {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        ctx.request_repaint();
    }
}

/// Frame-rate measurement for `POB_GUI_BENCH`.
#[derive(Default)]
struct Bench {
    start: Option<web_time::Instant>,
    measuring_since: Option<web_time::Instant>,
    frames: u32,
    reported: bool,
}

impl Bench {
    /// Returns true when the measurement is done (and printed).
    fn tick(&mut self) -> bool {
        let now = web_time::Instant::now();
        let start = *self.start.get_or_insert(now);
        if now - start < web_time::Duration::from_secs(2) {
            return false;
        }
        let since = *self.measuring_since.get_or_insert(now);
        self.frames += 1;
        let elapsed = (now - since).as_secs_f64();
        if elapsed >= 5.0 && !self.reported {
            self.reported = true;
            println!("bench: {:.1} fps over {:.1} s", self.frames as f64 / elapsed, elapsed);
        }
        self.reported
    }
}
