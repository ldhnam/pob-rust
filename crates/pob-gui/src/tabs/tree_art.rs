//! Passive tree sprite sheets: metadata from `data/poe1/tree/<v>/sprites.json`, images from
//! `assets/tree/<v>/`, decoded on a background thread and uploaded as egui textures.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, channel};

use eframe::egui::{self, ColorImage, Rect, TextureHandle, TextureId, pos2};

/// Sprite categories the tree view draws (others, e.g. bloodlines, come later).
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
    rx: Option<Receiver<(String, Option<ColorImage>)>>,
}

impl TreeArt {
    /// Reads the sprite metadata and starts decoding the sheets in the background.
    pub fn load(data_dir: PathBuf, assets_dir: PathBuf, version: &str) -> TreeArt {
        let mut categories = HashMap::new();
        if let Ok(json) = pob_data::raw::load_tree_sprites(&data_dir, version) {
            for name in CATEGORIES {
                let Some(entry) = json["sprites"].get(*name) else { continue };
                let url = entry["filename"].as_str().unwrap_or_default();
                let file = url
                    .split('?')
                    .next()
                    .unwrap_or(url)
                    .rsplit('/')
                    .next()
                    .unwrap_or(url)
                    .to_string();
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
                    (*name).to_string(),
                    Category {
                        file,
                        sheet_w: entry["w"].as_f64().unwrap_or(1.0) as f32,
                        sheet_h: entry["h"].as_f64().unwrap_or(1.0) as f32,
                        coords,
                    },
                );
            }
        }
        let mut files: Vec<String> = categories.values().map(|c| c.file.clone()).collect();
        files.sort();
        files.dedup();
        let (tx, rx) = channel();
        let dir = assets_dir.join("tree").join(version);
        let pending = files.len();
        std::thread::spawn(move || {
            for file in files {
                let image = image::open(dir.join(&file)).ok().map(|img| {
                    let rgba = img.to_rgba8();
                    let size = [rgba.width() as usize, rgba.height() as usize];
                    ColorImage::from_rgba_unmultiplied(size, rgba.as_raw())
                });
                if tx.send((file, image)).is_err() {
                    return;
                }
            }
        });
        TreeArt { categories, textures: HashMap::new(), pending, rx: Some(rx) }
    }

    /// Uploads sheets that finished decoding. Returns true while some are still loading.
    pub fn poll(&mut self, ctx: &egui::Context) -> bool {
        if let Some(rx) = &self.rx {
            while let Ok((file, image)) = rx.try_recv() {
                self.pending = self.pending.saturating_sub(1);
                if let Some(image) = image {
                    let tex = ctx.load_texture(
                        format!("tree/{file}"),
                        image,
                        egui::TextureOptions::LINEAR,
                    );
                    self.textures.insert(file, tex);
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
