//! Gets the timeless jewel tables that aren't on this computer yet.
//!
//! The app comes with the tables of five timeless jewels. Those of Glorious Vanity and the abyss
//! jewels are large (22 to 30 MB each), so they are fetched when a build first has such a jewel:
//! on the desktop from Path of Building's GitHub repository, checked against the hashes in our
//! data and kept in the cache folder; in the browser from the site that serves the page. The
//! build is calculated without the jewel until then, with a warning, and again once the table
//! is here.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError, channel};

use pob_data::GameData;

/// The downloads: one at a time.
#[derive(Default)]
pub struct TableDownloads {
    /// The jewel type being fetched, and where its result arrives.
    busy: Option<(u8, Receiver<Result<(), String>>)>,
    /// Types still to fetch.
    queue: Vec<u8>,
    /// Why a type's last try failed. A later calculation that needs it tries again.
    failed: BTreeMap<u8, String>,
}

impl TableDownloads {
    /// Starts and finishes downloads; call it every frame, after the calculation. Returns true
    /// when a table has arrived, so the build should be calculated again.
    pub fn poll(&mut self, data: &Arc<GameData>, ctx: &eframe::egui::Context) -> bool {
        for ty in data.timeless_tables.take_wanted() {
            let busy = self.busy.as_ref().is_some_and(|(b, _)| *b == ty);
            if !busy && !self.queue.contains(&ty) {
                self.queue.push(ty);
            }
        }
        let mut arrived = false;
        if let Some((ty, rx)) = self.busy.take() {
            match rx.try_recv() {
                Ok(Ok(())) => arrived = true,
                Ok(Err(e)) => {
                    self.failed.insert(ty, e);
                }
                Err(TryRecvError::Empty) => self.busy = Some((ty, rx)),
                Err(TryRecvError::Disconnected) => {
                    self.failed.insert(ty, "the download stopped unexpectedly".into());
                }
            }
        }
        if self.busy.is_none() && !self.queue.is_empty() {
            let ty = self.queue.remove(0);
            self.failed.remove(&ty);
            let (tx, rx) = channel();
            let (data, ctx) = (Arc::clone(data), ctx.clone());
            #[cfg(not(target_arch = "wasm32"))]
            std::thread::spawn(move || {
                let _ = tx.send(fetch(&data, ty));
                ctx.request_repaint();
            });
            #[cfg(target_arch = "wasm32")]
            wasm_bindgen_futures::spawn_local(async move {
                let _ = tx.send(fetch(&data, ty).await);
                ctx.request_repaint();
            });
            self.busy = Some((ty, rx));
        }
        arrived
    }

    /// What to tell the user next to the build's own warnings.
    pub fn warnings(&self, data: &GameData) -> Vec<String> {
        let name = |ty: u8| {
            let size: u64 =
                data.timeless.files.get(&ty).into_iter().flatten().map(|f| f.bytes).sum();
            (jewel_name(data, ty), size.div_ceil(1_000_000))
        };
        let pending = self.busy.iter().map(|(ty, _)| *ty).chain(self.queue.iter().copied());
        let mut out: Vec<String> = pending
            .map(|ty| {
                let (name, mb) = name(ty);
                format!("Downloading the {name} table ({mb} MB); the numbers don't include it yet")
            })
            .collect();
        out.extend(self.failed.iter().map(|(ty, e)| {
            let (name, _) = name(*ty);
            format!(
                "The numbers don't include the {name} jewel; its table couldn't be downloaded: {e}"
            )
        }));
        out
    }
}

/// A jewel type's name with spaces: "Glorious Vanity" for `GloriousVanity`.
fn jewel_name(data: &GameData, ty: u8) -> String {
    let mut out = String::new();
    for c in data.timeless.names.get(&ty).map_or("timeless jewel", String::as_str).chars() {
        if c.is_ascii_uppercase() && !out.is_empty() {
            out.push(' ');
        }
        out.push(c);
    }
    out
}

/// The folder downloaded tables are kept in.
#[cfg(not(target_arch = "wasm32"))]
pub fn cache_dir() -> Option<std::path::PathBuf> {
    directories::ProjectDirs::from("", "", "pob-rust").map(|d| d.cache_dir().join("timeless"))
}

/// Downloads a type's table, keeps its files for next time, and unpacks it.
#[cfg(not(target_arch = "wasm32"))]
fn fetch(data: &GameData, ty: u8) -> Result<(), String> {
    let files = data.timeless.files.get(&ty).ok_or("unknown jewel type")?;
    let commit = &data.manifest.upstream.commit;
    let dir = cache_dir();
    let mut zip = Vec::new();
    for f in files {
        let bytes = pob_import::download_table_file(commit, &f.file, f.bytes, &f.sha256)
            .map_err(|e| e.to_string())?;
        // A failed write only means downloading it again next time. The rename makes sure a
        // file with the final name is always complete.
        if let Some(dir) = &dir {
            let part = dir.join(format!("{}.tmp", f.file));
            let _ = std::fs::create_dir_all(dir)
                .and_then(|()| std::fs::write(&part, &bytes))
                .and_then(|()| std::fs::rename(&part, dir.join(&f.file)));
        }
        zip.extend(bytes);
    }
    data.timeless_tables.insert(&data.timeless, ty, &zip).map_err(|e| e.to_string())
}

/// Fetches a type's table from the site that serves the page (`cargo xtask web` puts the
/// files there), and unpacks it.
#[cfg(target_arch = "wasm32")]
async fn fetch(data: &GameData, ty: u8) -> Result<(), String> {
    let files = data.timeless.files.get(&ty).ok_or("unknown jewel type")?;
    let mut zip = Vec::new();
    for f in files {
        zip.extend(crate::data::fetch_resource(&format!("data/poe1/timeless/{}", f.file)).await?);
    }
    data.timeless_tables.insert(&data.timeless, ty, &zip).map_err(|e| e.to_string())
}
