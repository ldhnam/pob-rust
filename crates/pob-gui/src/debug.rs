//! Developer hooks, driven by environment variables, to check the UI without a human watching:
//!
//! - `POB_GUI_SCREENSHOT=<path.png>`: after ~2 s (so background loading finishes), save a PNG of
//!   the window and quit.
//! - `POB_GUI_BENCH=1`: redraw continuously for 5 s (after 2 s of loading), print the frame rate,
//!   then quit.
//! - `POB_GUI_SCREENSHOT_DELAY=<seconds>`: wait longer before the screenshot (default 2).
//! - `POB_GUI_IMPORT=<code or link>`: import a build at startup, as the Import/Export tab does.
//! - `POB_GUI_COMPARE=<code, link or build file>`: load a build into the Compare tab at startup.
//! - `POB_GUI_COMPARE_POWER=<stat label>`: start the Compare tab's power report for that stat.
//! - `POB_GUI_ACCOUNT=<folder>`: import characters from saved answers in this folder instead of
//!   asking pathofexile.com (see `AccountClient::from_folder`).
//! - `POB_GUI_TAB=<name>`: start on a tab (e.g. `skills`).
//! - `POB_GUI_TREE_URL=<tree link>`: start with that tree allocated.
//! - `POB_GUI_HOVER_NODE=<node id>`: draw the tree as if that node were hovered.
//! - `POB_GUI_TREE_VIEW=<x>,<y>,<zoom>`: start the tree view centred on a tree position.
//! - `POB_GUI_NODE_POWER=<stat label>`: start with the tree's heat map on, for that stat (e.g.
//!   `Life`; an unknown label means "Offence/Defence").
//! - `POB_GUI_NODE_POWER_DEPTH=<points>`: with `POB_GUI_NODE_POWER`, start with this "Custom" depth.
//! - `POB_GUI_POWER_REPORT=1`: with `POB_GUI_NODE_POWER`, also open the tree's power report.
//! - `POB_GUI_GEM_PICKER=<slot>`: on the Skills tab, open the gem picker of the first group's
//!   gem slot (from 0).
//! - `POB_GUI_SHOW_ITEM=<item text>`: start with this item shown on the Items tab (`\n` for
//!   line breaks).
//! - `POB_GUI_ITEM_LIST=<n>`: start the Items tab's browser on a list: 0 uniques, 1 rare
//!   templates, 2 bases.
//! - `POB_GUI_ITEM_SORT=<stat label>`: sort the item browser by a stat, e.g. `Combined DPS`.
//! - `POB_GUI_POINTER=<x>,<y>[;<x>,<y>...]`: click each point in turn (in points from the
//!   window's top left) but the last, where the pointer rests, to see a control's tooltip. An
//!   `r` before a point makes it a right click, a `d` a double click, and a `w` turns the mouse
//!   wheel there (down). `undo` and `redo` in place of a point press Ctrl+Z and Ctrl+Y. Use it with
//!   `POB_GUI_SCREENSHOT`.
//! - `POB_GUI_CONFIG=<name>=<value>[,<name>=<value>...]`: set Configuration tab inputs after
//!   the build opens, as if typed (`true`/`false`, a number, or text).
//!
//! [`DebugHooks`] handles the screenshot and bench hooks. The others are read where they apply
//! (in `app.rs` and the tab modules).

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use eframe::egui;

/// State for the screenshot and bench hooks, checked once per frame.
#[derive(Default)]
pub struct DebugHooks {
    bench: Option<Bench>,
    screenshot: Option<String>,
    started: Option<web_time::Instant>,
    requested: bool,
    /// Frames the `POB_GUI_POINTER` hook has run for.
    pointer_frame: usize,
    /// Set by the screenshot callback, which egui runs later. `Arc<AtomicBool>` is a flag that
    /// both sides can share and update safely without a lock.
    done: Arc<AtomicBool>,
}

impl DebugHooks {
    /// Reads `POB_GUI_SCREENSHOT` and `POB_GUI_BENCH` from the environment.
    pub fn from_env() -> Self {
        Self {
            screenshot: std::env::var("POB_GUI_SCREENSHOT").ok(),
            bench: std::env::var_os("POB_GUI_BENCH").map(|_| Bench::default()),
            ..Default::default()
        }
    }

    /// Puts the pointer where `POB_GUI_POINTER` says, in place of the real one's moves.
    pub fn input(&mut self, raw: &mut egui::RawInput) {
        let Ok(at) = std::env::var("POB_GUI_POINTER") else { return };
        // Shortcuts take a turn like a point.
        let turn = at.split(';').nth(self.pointer_frame / 30).map(str::trim);
        let shortcut = match turn {
            Some("undo") => Some(egui::Key::Z),
            Some("redo") => Some(egui::Key::Y),
            _ => None,
        };
        if let Some(key) = shortcut {
            if self.pointer_frame % 30 == 10 {
                let modifiers = egui::Modifiers::COMMAND;
                let (physical_key, repeat) = (None, false);
                raw.events.extend([true, false].map(|pressed| egui::Event::Key {
                    key,
                    physical_key,
                    pressed,
                    repeat,
                    modifiers,
                }));
            }
            self.pointer_frame += 1;
            return;
        }
        let points: Vec<(egui::Pos2, Option<char>)> = at
            .split(';')
            .filter_map(|p| {
                let p = p.trim();
                if p == "undo" || p == "redo" {
                    return Some((egui::Pos2::ZERO, None)); // Never used.
                }
                let kind = p.chars().next().filter(|c| "rdw".contains(*c));
                let (x, y) = p.trim_start_matches(['r', 'd', 'w']).split_once(',')?;
                let pos = egui::pos2(x.trim().parse().ok()?, y.trim().parse().ok()?);
                Some((pos, kind))
            })
            .collect();
        raw.events
            .retain(|e| !matches!(e, egui::Event::PointerMoved(_) | egui::Event::PointerGone));
        // Each point gets 30 frames: move there, then (but for the last one) press and release.
        // The pointer rests otherwise, as tooltips wait for that.
        let (point, step) = (self.pointer_frame / 30, self.pointer_frame % 30);
        let Some(&(pos, kind)) = points.get(point) else { return };
        let (right, double) = (kind == Some('r'), kind == Some('d'));
        self.pointer_frame += 1;
        let button = |pressed| egui::Event::PointerButton {
            pos,
            button: if right {
                egui::PointerButton::Secondary
            } else {
                egui::PointerButton::Primary
            },
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        let last = point + 1 == points.len();
        match step {
            0 => raw.events.push(egui::Event::PointerMoved(pos)),
            10 if kind == Some('w') => raw.events.push(egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: egui::vec2(0.0, -600.0),
                phase: egui::TouchPhase::Move,
                source: egui::MouseWheelSource::Wheel,
                modifiers: egui::Modifiers::NONE,
            }),
            12 if kind == Some('w') => {}
            10 if !last => raw.events.push(button(true)),
            12 if !last => raw.events.push(button(false)),
            14 if !last && double => raw.events.push(button(true)),
            16 if !last && double => raw.events.push(button(false)),
            _ => {}
        }
    }

    /// Runs the active hooks; call once per frame.
    ///
    /// Both hooks call `request_repaint` so egui keeps drawing frames even with no input.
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
            // The callback needs its own handles: cloning the `Arc` and the `Context` is cheap
            // (it copies a pointer), and `move` gives those copies to the closure.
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
