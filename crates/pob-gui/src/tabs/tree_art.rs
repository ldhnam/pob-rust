//! Loads the passive tree's sprite sheets: big images that pack many small node and frame
//! pictures, plus JSON metadata saying where each picture sits.
//!
//! The metadata comes from `data/poe1/tree/<v>/sprites.json` and the images from
//! `assets/tree/<v>/`. [`TreeArt::load`] starts loading in the background (a thread natively,
//! an async task in the browser), which sends [`Loaded`] messages over a channel.
//! [`TreeArt::poll`] receives them each frame and uploads finished images as egui textures.
//! The tree view then looks up a [`Sprite`] by category and name.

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
    "mastery",
    "masteryInactive",
    "masteryConnected",
    "masteryActiveSelected",
    "masteryActiveEffect",
    "normalActive",
    "notableActive",
    "keystoneActive",
    "tattooActiveEffect",
];

/// One sprite: which texture, the region of it to draw, and its size in pixels.
///
/// `uv` is the region in texture coordinates, where 0 to 1 spans the whole sheet.
#[derive(Clone, Copy)]
pub struct Sprite {
    pub texture: TextureId,
    pub uv: Rect,
    pub width: f32,
    pub height: f32,
}

/// One sprite sheet's metadata (PoB calls the sheets sprite categories).
struct Category {
    /// The image file name.
    file: String,
    /// The sheet's size in pixels, if the metadata has it (else it's the image's).
    sheet_w: Option<f32>,
    sheet_h: Option<f32>,
    /// Sprite name → (x, y, w, h) in sheet pixels.
    coords: HashMap<String, [f32; 4]>,
}

/// Sprite sheets for one tree version (filled in as images finish decoding).
pub struct TreeArt {
    categories: HashMap<String, Category>,
    /// Uploaded textures by image file name. A `TextureHandle` frees the texture when dropped.
    textures: HashMap<String, TextureHandle>,
    /// 1 until the loader sends `Done`, then 0.
    pending: usize,
    /// The receiving end of the loader's channel; `None` once loading is finished.
    rx: Option<Receiver<Loaded>>,
}

/// Messages from the background loader.
enum Loaded {
    /// The parsed metadata; sent first.
    Meta(HashMap<String, Category>),
    /// A decoded image by file name, or `None` if it couldn't be read or decoded.
    Image(String, Option<ColorImage>),
    /// Loading is finished (also sent when the metadata is missing).
    Done,
}

impl TreeArt {
    /// Starts loading the sprite metadata and sheets for a tree version (or the timeless jewels',
    /// `pob_data::raw::LEGION_ART`) in the background
    /// (a thread natively, an async task in the browser).
    pub fn load(version: &str) -> TreeArt {
        // `tx` (sender) goes to the loader and `rx` (receiver) stays in `TreeArt`. The loader
        // gets its own copy of `version` via `move`, since it outlives this call.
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

    /// Starts loading the pictures for jewels, which are single files and the same for every tree
    /// version. Get them with [`TreeArt::picture`].
    pub fn load_jewels() -> TreeArt {
        let (tx, rx) = channel();
        let files = pob_data::raw::JEWEL_PICTURES.iter().map(|name| format!("{name}.png"));
        #[cfg(not(target_arch = "wasm32"))]
        std::thread::spawn(move || {
            for file in files {
                let bytes = crate::data::read_resource(&format!("assets/tree/jewels/{file}")).ok();
                let image = bytes.and_then(|b| decode(&b));
                if tx.send(Loaded::Image(file, image)).is_err() {
                    return;
                }
            }
            let _ = tx.send(Loaded::Done);
        });
        #[cfg(target_arch = "wasm32")]
        wasm_bindgen_futures::spawn_local(async move {
            for file in files {
                let path = format!("assets/tree/jewels/{file}");
                let bytes = crate::data::fetch_resource(&path).await.ok();
                let _ = tx.send(Loaded::Image(file, bytes.and_then(|b| decode(&b))));
            }
            let _ = tx.send(Loaded::Done);
        });
        TreeArt { categories: HashMap::new(), textures: HashMap::new(), pending: 1, rx: Some(rx) }
    }

    /// A picture that has a file of its own, by its name without the extension.
    pub fn picture(&self, name: &str) -> Option<Sprite> {
        let texture = self.textures.get(&format!("{name}.png"))?;
        let [width, height] = texture.size().map(|s| s as f32);
        let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
        Some(Sprite { texture: texture.id(), uv, width, height })
    }

    /// Takes in everything the loader has sent so far and uploads finished images as textures.
    ///
    /// Returns true while loading is still going, so the caller can keep requesting repaints.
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

    /// Looks up a sprite by name in any sheet, preferring `category`.
    ///
    /// PoB keeps one lookup table of sprites by name across all sheets, and some sprites live
    /// in an unexpected sheet (e.g. `ClassesAbyssal` is only in a bloodline sheet). Other
    /// sheets are searched in sorted order, so the result doesn't depend on hash map order.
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
        // The timeless jewels' metadata leaves out how big its sheets are.
        let [tex_w, tex_h] = tex.size().map(|s| s as f32);
        let sheet_w = cat.sheet_w.unwrap_or(tex_w);
        let sheet_h = cat.sheet_h.unwrap_or(tex_h);
        Some(Sprite {
            texture: tex.id(),
            uv: Rect::from_min_max(
                pos2(x / sheet_w, y / sheet_h),
                pos2((x + w) / sheet_w, (y + h) / sheet_h),
            ),
            width: w,
            height: h,
        })
    }
}

/// The native loader: reads the metadata, then each sheet, sending each result as it's done.
///
/// It stops early if the receiver is gone (e.g. the tree view was dropped). `read` is any
/// closure that reads a resource file by path (`impl Fn` accepts any such closure type).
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
    // The fixed categories plus every bloodline sheet (PoB loads every sheet in the file).
    let bloodlines: Vec<String> = json["sprites"]
        .as_object()
        .map(|m| m.keys().filter(|k| k.ends_with("Bloodline")).cloned().collect())
        .unwrap_or_default();
    let names = CATEGORIES.iter().map(|s| s.to_string()).chain(bloodlines);
    for name in names {
        let name = name.as_str();
        let Some(entry) = json["sprites"].get(name) else { continue };
        // The JSON gives a URL; keep just the file name, without any `?query` part.
        let url = entry["filename"].as_str().unwrap_or_default();
        let file =
            url.split('?').next().unwrap_or(url).rsplit('/').next().unwrap_or(url).to_string();
        let coords = entry["coords"]
            .as_object()
            .map(|m| {
                m.iter()
                    .map(|(k, c)| {
                        // A picture that is in the sheet twice has lists here; PoB takes the last one.
                        let f = |key: &str| {
                            let value = c[key].as_array().and_then(|l| l.last()).unwrap_or(&c[key]);
                            value.as_f64().unwrap_or(0.0) as f32
                        };
                        (k.clone(), [f("x"), f("y"), f("w"), f("h")])
                    })
                    .collect()
            })
            .unwrap_or_default();
        categories.insert(
            name.to_string(),
            Category {
                file,
                sheet_w: entry["w"].as_f64().map(|w| w as f32),
                sheet_h: entry["h"].as_f64().map(|h| h as f32),
                coords,
            },
        );
    }
    categories
}

/// The distinct image files the categories use, sorted (some categories share a sheet).
fn sheet_files(categories: &HashMap<String, Category>) -> Vec<String> {
    let mut files: Vec<String> = categories.values().map(|c| c.file.clone()).collect();
    files.sort();
    files.dedup();
    files
}

/// Decodes image file bytes into an egui image.
fn decode(bytes: &[u8]) -> Option<ColorImage> {
    let rgba = image::load_from_memory(bytes).ok()?.to_rgba8();
    let size = [rgba.width() as usize, rgba.height() as usize];
    Some(ColorImage::from_rgba_unmultiplied(size, rgba.as_raw()))
}
