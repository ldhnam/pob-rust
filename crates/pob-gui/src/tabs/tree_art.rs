//! Passive tree sprite sheets: metadata from `data/poe1/tree/<v>/sprites.json`, images from
//! `assets/tree/<v>/`, decoded on a background thread and uploaded as egui textures.

use std::collections::HashMap;
#[cfg(not(target_arch = "wasm32"))]
use std::sync::mpsc::Sender;
use std::sync::mpsc::{Receiver, channel};

use eframe::egui::{self, ColorImage, Rect, TextureHandle, TextureId, pos2};

/// Sprite categories the tree view draws, besides the `*Bloodline` sheets.
const CATEGORIES: &[&str] = &[
    "frame",
    "groupBackground",
    "startNode",
    "ascendancy",
    "line",
    "normalInactive",
    "notableInactive",
    "keystoneInactive",
    "masteryInactive",
    "normalActive",
    "notableActive",
    "keystoneActive",
    "jewel",
];

/// One sprite: a texture region and its pixel size.
#[derive(Clone, Copy)]
pub struct Sprite {
    pub texture: TextureId,
    pub uv: Rect,
    pub width: f32,
    pub height: f32,
}

struct Category {
    file: String,
    sheet_w: f32,
    sheet_h: f32,
    /// Sprite name → (x, y, w, h) in sheet pixels.
    coords: HashMap<String, [f32; 4]>,
}

/// Sprite sheets for one tree version (filled in as images finish decoding).
pub struct TreeArt {
    categories: HashMap<String, Category>,
    textures: HashMap<String, TextureHandle>,
    pending: usize,
    rx: Option<Receiver<Loaded>>,
}

/// Messages from the background loader.
enum Loaded {
    Meta(HashMap<String, Category>),
    Image(String, Option<ColorImage>),
    Done,
}

impl TreeArt {
    /// Starts loading the sprite metadata and sheets for a tree version in the background
    /// (a thread natively, an async task in the browser).
    pub fn load(version: &str) -> TreeArt {
        let (tx, rx) = channel();
        let version = version.to_string();
        #[cfg(not(target_arch = "wasm32"))]
        std::thread::spawn(move || {
            let read = |path: &str| crate::data::read_resource(path);
            load_sheets(&version, read, &tx);
        });
        #[cfg(target_arch = "wasm32")]
        wasm_bindgen_futures::spawn_local(async move {
            let meta_path = format!("data/poe1/tree/{version}/sprites.json");
            let Ok(meta) = crate::data::fetch_resource(&meta_path).await else {
                let _ = tx.send(Loaded::Done);
                return;
            };
            let categories = parse_categories(&meta);
            let files = sheet_files(&categories);
            let _ = tx.send(Loaded::Meta(categories));
            for file in files {
                let bytes = crate::data::fetch_resource(&format!("assets/tree/{version}/{file}"))
                    .await
                    .ok();
                let _ = tx.send(Loaded::Image(file, bytes.and_then(|b| decode(&b))));
            }
            let _ = tx.send(Loaded::Done);
        });
        TreeArt { categories: HashMap::new(), textures: HashMap::new(), pending: 1, rx: Some(rx) }
    }

    /// Uploads sheets that finished decoding. Returns true while some are still loading.
    pub fn poll(&mut self, ctx: &egui::Context) -> bool {
        if let Some(rx) = &self.rx {
            while let Ok(msg) = rx.try_recv() {
                match msg {
                    Loaded::Meta(categories) => self.categories = categories,
                    Loaded::Image(file, Some(image)) => {
                        let tex = ctx.load_texture(
                            format!("tree/{file}"),
                            image,
                            egui::TextureOptions::LINEAR,
                        );
                        self.textures.insert(file, tex);
                    }
                    Loaded::Image(_, None) => {}
                    Loaded::Done => self.pending = 0,
                }
            }
            if self.pending == 0 {
                self.rx = None;
            }
        }
        self.rx.is_some()
    }

    /// True once at least the node and frame sheets are available.
    pub fn ready(&self) -> bool {
        ["frame", "normalInactive"].iter().all(|c| {
            self.categories.get(*c).is_some_and(|cat| self.textures.contains_key(&cat.file))
        })
    }

    /// Whether a sprite category is known.
    pub fn has_category(&self, category: &str) -> bool {
        self.categories.contains_key(category)
    }

    /// Looks up a sprite by name in any sheet, preferring `category` (upstream keeps one
    /// `spriteMap` by name; e.g. `ClassesAbyssal` is only in the bloodline sheet).
    pub fn sprite_any(&self, category: &str, name: &str) -> Option<Sprite> {
        self.sprite(category, name).or_else(|| {
            let mut cats: Vec<&String> = self
                .categories
                .iter()
                .filter(|(_, c)| c.coords.contains_key(name))
                .map(|(k, _)| k)
                .collect();
            cats.sort();
            cats.first().and_then(|c| self.sprite(c, name))
        })
    }

    /// Looks up a sprite by category and name (e.g. `"frame"`, `"PSSkillFrame"`).
    pub fn sprite(&self, category: &str, name: &str) -> Option<Sprite> {
        let cat = self.categories.get(category)?;
        let [x, y, w, h] = *cat.coords.get(name)?;
        let tex = self.textures.get(&cat.file)?;
        Some(Sprite {
            texture: tex.id(),
            uv: Rect::from_min_max(
                pos2(x / cat.sheet_w, y / cat.sheet_h),
                pos2((x + w) / cat.sheet_w, (y + h) / cat.sheet_h),
            ),
            width: w,
            height: h,
        })
    }
}

/// Native loader body: metadata, then each sheet.
#[cfg(not(target_arch = "wasm32"))]
fn load_sheets(version: &str, read: impl Fn(&str) -> Result<Vec<u8>, String>, tx: &Sender<Loaded>) {
    if let Ok(meta) = read(&format!("data/poe1/tree/{version}/sprites.json")) {
        let categories = parse_categories(&meta);
        let files = sheet_files(&categories);
        let _ = tx.send(Loaded::Meta(categories));
        for file in files {
            let image =
                read(&format!("assets/tree/{version}/{file}")).ok().and_then(|b| decode(&b));
            if tx.send(Loaded::Image(file, image)).is_err() {
                return;
            }
        }
    }
    let _ = tx.send(Loaded::Done);
}

/// Parses the sprite metadata JSON into the categories the view uses.
fn parse_categories(json: &[u8]) -> HashMap<String, Category> {
    let mut categories = HashMap::new();
    let Ok(json) = serde_json::from_slice::<serde_json::Value>(json) else { return categories };
    // The fixed categories plus every bloodline sheet (upstream loads all of `sprites`).
    let bloodlines: Vec<String> = json["sprites"]
        .as_object()
        .map(|m| m.keys().filter(|k| k.ends_with("Bloodline")).cloned().collect())
        .unwrap_or_default();
    let names = CATEGORIES.iter().map(|s| s.to_string()).chain(bloodlines);
    for name in names {
        let name = name.as_str();
        let Some(entry) = json["sprites"].get(name) else { continue };
        let url = entry["filename"].as_str().unwrap_or_default();
        let file =
            url.split('?').next().unwrap_or(url).rsplit('/').next().unwrap_or(url).to_string();
        let coords = entry["coords"]
            .as_object()
            .map(|m| {
                m.iter()
                    .map(|(k, c)| {
                        let f = |key: &str| c[key].as_f64().unwrap_or(0.0) as f32;
                        (k.clone(), [f("x"), f("y"), f("w"), f("h")])
                    })
                    .collect()
            })
            .unwrap_or_default();
        categories.insert(
            name.to_string(),
            Category {
                file,
                sheet_w: entry["w"].as_f64().unwrap_or(1.0) as f32,
                sheet_h: entry["h"].as_f64().unwrap_or(1.0) as f32,
                coords,
            },
        );
    }
    categories
}

fn sheet_files(categories: &HashMap<String, Category>) -> Vec<String> {
    let mut files: Vec<String> = categories.values().map(|c| c.file.clone()).collect();
    files.sort();
    files.dedup();
    files
}

fn decode(bytes: &[u8]) -> Option<ColorImage> {
    let rgba = image::load_from_memory(bytes).ok()?.to_rgba8();
    let size = [rgba.width() as usize, rgba.height() as usize];
    Some(ColorImage::from_rgba_unmultiplied(size, rgba.as_raw()))
}
