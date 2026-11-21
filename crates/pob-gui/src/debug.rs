//! Developer hooks (environment variables), used to check the UI without a human at the screen:
//!
//! - `POB_GUI_SCREENSHOT=<path.png>`: after a few frames, save a PNG of the window and quit.
//! - `POB_GUI_TAB=<name>`: start on a tab (e.g. `skills`).

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use eframe::egui;

#[derive(Default)]
pub struct DebugHooks {
    screenshot: Option<String>,
    frame: u32,
    done: Arc<AtomicBool>,
}

impl DebugHooks {
    pub fn from_env() -> Self {
        Self { screenshot: std::env::var("POB_GUI_SCREENSHOT").ok(), ..Default::default() }
    }

    /// Call once per frame.
    pub fn frame(&mut self, ctx: &egui::Context) {
        let Some(path) = self.screenshot.clone() else { return };
        self.frame += 1;
        if self.frame == 15 {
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
