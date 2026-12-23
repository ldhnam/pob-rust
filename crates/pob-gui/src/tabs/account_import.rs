//! The Import/Export tab's "Import By Account Name" section, laid out like Path of Building's.
//!
//! First the user types an account name; then they choose a league and a character of it, and what
//! to import. The site is asked on another thread (`pob_import::account`). What it says about a
//! character goes to `app.rs` as an [`Imported`], since putting it into the build needs the app.

use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::Duration;

use eframe::egui::{self, Rect, vec2};
use pob_build::character::{ItemImportOptions, TreeImportOptions};
use pob_import::account::{
    Account, AccountClient, AccountError, Character, Realm, first_league, has_discriminator,
};
use serde_json::Value;

use crate::ui::{style, widgets as w};

/// A character the site gave us, and what to put into the build.
pub struct Imported {
    pub json: Value,
    pub part: Part,
    /// The character's name, for the build's.
    pub name: String,
}

/// A part of a character, with the options chosen for it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Part {
    Tree(TreeImportOptions),
    Items(ItemImportOptions),
}

/// What the other thread sends back.
enum Reply {
    Account(Result<Account, AccountError>),
    Character(Result<Imported, AccountError>),
}

/// The section's state between frames.
pub struct AccountImport {
    client: Arc<AccountClient>,
    /// The site is being asked.
    job: Option<Receiver<Reply>>,
    /// The account name box.
    name: String,
    /// Index into `Realm::ALL`.
    realm: usize,
    /// How it goes, with colour codes.
    status: String,
    /// The account whose characters are shown, once there is one.
    account: Option<Account>,
    /// Its leagues, then "All".
    leagues: Vec<String>,
    league: usize,
    /// Index into the shown characters (the chosen league's).
    character: usize,
    /// The league and character imported last, chosen again when the account is opened again.
    last_league: Option<String>,
    last_character: Option<String>,
    /// PoB's check boxes.
    delete_jewels: bool,
    items: ItemImportOptions,
    /// The question whether to replace the tree is open.
    confirm: bool,
    /// The items come after the tree that is being asked for.
    items_next: bool,
}

impl Default for AccountImport {
    fn default() -> Self {
        // Debug hook (see debug.rs): saved answers in place of the site's, for whatever name.
        let saved = std::env::var_os("POB_GUI_ACCOUNT");
        let name = if saved.is_some() { "Someone#1234" } else { "" };
        let client = match saved {
            Some(folder) => AccountClient::from_folder(folder.into()),
            None => AccountClient::default(),
        };
        Self {
            client: Arc::new(client),
            job: None,
            name: name.into(),
            realm: 0,
            status: "Idle".into(),
            account: None,
            leagues: Vec::new(),
            league: 0,
            character: 0,
            last_league: None,
            last_character: None,
            delete_jewels: true,
            items: ItemImportOptions {
                clear_items: true,
                clear_skills: true,
                ignore_weapon_swap: false,
            },
            confirm: false,
            items_next: false,
        }
    }
}

/// PoB's colour for a character of this class or ascendancy.
fn class_colour(class: &str) -> &'static str {
    match class {
        "Witch" | "Elementalist" | "Necromancer" | "Occultist" | "Harbinger" | "Herald"
        | "Bog Shaman" => "^x7070FF",
        "Templar" | "Guardian" | "Inquisitor" | "Hierophant" | "Architect of Chaos"
        | "Polytheist" | "Puppeteer" => "^xC040FF",
        "Shadow"
        | "Assassin"
        | "Trickster"
        | "Saboteur"
        | "Surfcaster"
        | "Servant of Arakaali"
        | "Blind Prophet" => "^x30C0D0",
        "Duelist" | "Gladiator" | "Slayer" | "Champion" | "Gambler" | "Paladin" | "Aristocrat" => {
            "^xE0E070"
        }
        "Ranger" | "Raider" | "Pathfinder" | "Deadeye" | "Warden" | "Daughter of Oshabi"
        | "Whisperer" | "Wildspeaker" => "^x70FF70",
        "Marauder"
        | "Juggernaut"
        | "Berserker"
        | "Chieftain"
        | "Antiquarian"
        | "Behemoth"
        | "Ancestral Commander" => "^xE05030",
        "Scion" | "Ascendant" | "Reliquarian" | "Luminary" | "Scavenger" => "^xFFF0F0",
        _ => "^7",
    }
}

impl AccountImport {
    /// Shows how the import into the build went.
    pub fn done(&mut self, result: Result<&str, String>) {
        self.status = match result {
            Ok(message) => format!("^x33FF77{message}"),
            Err(message) => format!("^xDD0022{message}"),
        };
    }

    /// Asks the site on another thread; [`Self::poll`] takes the answer.
    fn start(&mut self, status: &str, work: impl FnOnce(&AccountClient) -> Reply + Send + 'static) {
        let (tx, rx) = channel();
        let client = Arc::clone(&self.client);
        std::thread::spawn(move || {
            let _ = tx.send(work(&client));
        });
        self.job = Some(rx);
        self.status = format!("^7{status}");
    }

    /// Takes the site's answer once it is there; call it every frame. Returns a character to
    /// put into the build.
    pub fn poll(&mut self, ctx: &egui::Context) -> Option<Imported> {
        let answer = self.job.as_ref()?.try_recv();
        if let Err(TryRecvError::Empty) = answer {
            ctx.request_repaint_after(Duration::from_millis(100));
            return None;
        }
        self.job = None;
        self.items_next &= matches!(answer, Ok(Reply::Character(Ok(_))));
        match answer {
            Ok(Reply::Account(Ok(account))) => {
                self.status = "^7Character list successfully retrieved.".into();
                self.name = account.name.clone();
                self.leagues = account.leagues();
                self.league = first_league(&self.leagues, self.last_league.as_deref());
                self.leagues.push("All".into());
                self.account = Some(account);
                self.choose_character();
            }
            Ok(Reply::Character(Ok(imported))) => {
                if std::mem::take(&mut self.items_next) {
                    self.import(Part::Items(self.items));
                }
                return Some(imported);
            }
            Ok(Reply::Account(Err(e)) | Reply::Character(Err(e))) => self.done(Err(e.to_string())),
            Err(_) => self.done(Err("The download stopped unexpectedly".into())),
        }
        None
    }

    /// The characters of the chosen league.
    fn shown(&self) -> Vec<&Character> {
        let all = self.league + 1 >= self.leagues.len();
        let league = self.leagues.get(self.league);
        let characters = self.account.iter().flat_map(|a| &a.characters);
        characters.filter(|c| all || Some(&c.league) == league).collect()
    }

    /// Chooses the character that was imported last, or the first.
    fn choose_character(&mut self) {
        let last = |c: &&Character| Some(&c.name) == self.last_character.as_ref();
        self.character = self.shown().iter().position(last).unwrap_or(0);
    }

    /// Asks for a part of the chosen character.
    fn import(&mut self, part: Part) {
        let Some(account) = self.account.clone() else { return };
        let Some(character) = self.shown().get(self.character).map(|c| (*c).clone()) else {
            return;
        };
        self.last_character = Some(character.name.clone());
        // PoB keeps no league when "All" is chosen.
        self.last_league =
            self.leagues.get(self.league).filter(|_| self.league + 1 < self.leagues.len()).cloned();
        let status = match part {
            Part::Tree(_) => "Retrieving character passive tree...",
            Part::Items(_) => "Retrieving character items...",
        };
        self.start(status, move |client| {
            let json = match part {
                Part::Tree(_) => client.passive_tree(&account, &character),
                Part::Items(_) => client.items(&account, &character),
            };
            let name = character.name;
            Reply::Character(json.map(|json| Imported { json, part, name }))
        });
    }

    /// Draws the section in `area`. `has_passives` says whether the build has a tree to lose.
    pub fn ui(&mut self, ui: &mut egui::Ui, area: Rect, has_passives: bool) {
        let at = |x: f32, y: f32, width: f32, height: f32| {
            Rect::from_min_size(area.min + vec2(x, y), vec2(width, height))
        };
        w::section(ui, area, "Import By Account Name");
        let label = |ui: &egui::Ui, x: f32, y: f32, text: &str| {
            w::label(ui, area.min + vec2(x, y), text, style::TEXT_SIZE);
        };
        label(ui, 6.0, 14.0, &format!("^7Character import status: {}", self.status));
        let idle = self.job.is_none();
        if self.account.is_none() {
            label(
                ui,
                6.0,
                40.0,
                "^7To start importing a character, enter the character's account name:",
            );
            let realms = Realm::ALL.map(Realm::label);
            let rect = at(6.0, 60.0, 60.0, 20.0);
            let picked = w::dropdown(ui, rect, "account_realm", &realms, Some(self.realm), idle);
            self.realm = picked.unwrap_or(self.realm);
            let rect = at(74.0, 60.0, 200.0, 20.0);
            let resp = w::edit(ui, rect, "account_name", "", &mut self.name, "Name#1234");
            let enter = resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            let complete = has_discriminator(self.name.trim());
            let start =
                w::button(ui, at(282.0, 60.0, 60.0, 20.0), "Start", complete && idle, false);
            if start.clicked() || (enter && complete && idle) {
                let (name, realm) = (self.name.clone(), Realm::ALL[self.realm]);
                self.start("Retrieving character list...", move |client| {
                    Reply::Account(client.account(&name, realm))
                });
            }
            if !complete && !self.name.trim().is_empty() {
                label(ui, 74.0, 86.0, "^xDD0022Missing discriminator e.g. #1234");
            }
            label(
                ui,
                6.0,
                112.0,
                "^7Only public profiles can be imported. The name is sent to pathofexile.com only.",
            );
            return;
        }

        label(ui, 6.0, 40.0, "^7Choose character to import data from:");
        label(ui, 6.0, 63.0, "^7League:");
        let rect = at(60.0, 61.0, 150.0, 18.0);
        if let Some(i) =
            w::dropdown(ui, rect, "account_league", &self.leagues, Some(self.league), idle)
        {
            self.league = i;
            self.choose_character();
        }
        let all = self.league + 1 >= self.leagues.len();
        let names: Vec<String> = self
            .shown()
            .iter()
            .map(|c| {
                let league = if all { format!(" in {}", c.league) } else { String::new() };
                format!("{}, {} lvl {}{league}", c.name, c.class, c.level)
            })
            .collect();
        let rect = at(6.0, 85.0, 400.0, 18.0);
        let picked = w::dropdown(ui, rect, "account_character", &names, Some(self.character), idle);
        self.character = picked.unwrap_or(self.character);
        if let Some(c) = self.shown().get(self.character) {
            label(ui, 414.0, 87.0, &format!("{}{}", class_colour(&c.class), c.class));
        }

        label(ui, 6.0, 121.0, "^7Import:");
        if w::button(ui, at(60.0, 119.0, 170.0, 20.0), "Passive Tree and Jewels", idle, false)
            .clicked()
        {
            if has_passives {
                self.confirm = true;
            } else {
                self.import_tree();
            }
        }
        let rect = at(336.0, 120.0, 18.0, 18.0);
        w::checkbox(ui, rect, "Delete jewels:", &mut self.delete_jewels, true)
            .on_hover_text("Delete all equipped jewels when importing.");
        if w::button(ui, at(60.0, 155.0, 110.0, 20.0), "Items and Skills", idle, false).clicked() {
            self.import(Part::Items(self.items));
        }
        let boxes = [
            (268.0, "Delete skills:", &mut self.items.clear_skills, "all existing skills"),
            (414.0, "Delete equipment:", &mut self.items.clear_items, "all equipped items"),
        ];
        for (x, text, value, what) in boxes {
            w::checkbox(ui, at(x, 156.0, 18.0, 18.0), text, value, true)
                .on_hover_text(format!("Delete {what} when importing."));
        }
        let rect = at(576.0, 156.0, 18.0, 18.0);
        w::checkbox(ui, rect, "Ignore weapon swap:", &mut self.items.ignore_weapon_swap, true)
            .on_hover_text("Ignore items and skills in weapon swap.");
        label(
            ui,
            6.0,
            185.0,
            "^7Tip: after importing, check the bandit and pantheon choices on the Configuration tab:",
        );
        label(ui, 6.0, 201.0, "^7public profiles don't have them.");
        if w::button(ui, at(6.0, 222.0, 60.0, 20.0), "Close", idle, false).clicked() {
            self.account = None;
            self.status = "Idle".into();
        }
        self.confirm_window(ui);
    }

    /// The chosen character, for the Compare tab's "Re-import Current"; `None` without one, or
    /// while the site is being asked.
    pub fn chosen(&self) -> Option<String> {
        let shown = self.shown();
        let c = shown.get(self.character).filter(|_| self.job.is_none())?;
        Some(format!("{} ({}, {})", c.name, c.class, c.league))
    }

    /// How the import goes, with colour codes.
    pub fn status(&self) -> &str {
        &self.status
    }

    /// The section with an account open whose answers are in `folder`.
    #[cfg(test)]
    pub fn opened(folder: std::path::PathBuf) -> Self {
        let client = AccountClient::from_folder(folder);
        let account = client.account("Someone#1234", Realm::ALL[0]).unwrap();
        Self { client: Arc::new(client), account: Some(account), ..Self::default() }
    }

    /// Imports the chosen character's tree, items and skills in place of the build's.
    pub fn reimport(&mut self) {
        self.delete_jewels = true;
        self.items.clear_items = true;
        self.items.clear_skills = true;
        self.import_tree();
        self.items_next = true;
    }

    fn import_tree(&mut self) {
        // The app fills in the points when the character is there.
        let options = TreeImportOptions { delete_jewels: self.delete_jewels, extra_points: 0 };
        self.import(Part::Tree(options));
    }

    /// PoB's question before the build's tree is replaced.
    fn confirm_window(&mut self, ui: &egui::Ui) {
        if !self.confirm {
            return;
        }
        egui::Window::new("Character Import")
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, vec2(0.0, 0.0))
            .show(ui.ctx(), |ui| {
                ui.label("Importing the passive tree will overwrite your current tree.");
                let (row, _) = ui.allocate_exact_size(vec2(400.0, 32.0), egui::Sense::hover());
                let at = |x: f32| {
                    Rect::from_min_size(
                        egui::pos2(row.center().x + x, row.top() + 10.0),
                        vec2(80.0, 20.0),
                    )
                };
                if w::button(ui, at(-90.0), "Import", true, false).clicked() {
                    self.confirm = false;
                    self.import_tree();
                }
                if w::button(ui, at(10.0), "Cancel", true, false).clicked() {
                    self.confirm = false;
                }
            });
    }
}
