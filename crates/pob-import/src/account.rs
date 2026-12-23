//! Characters of public Path of Exile profiles, by account name and without a sign-in.
//!
//! This is what Path of Building's "Import By Account Name" does: [`AccountClient::account`] asks
//! pathofexile.com for an account's characters, and [`AccountClient::passive_tree`] and
//! [`AccountClient::items`] for one of them. Those two return the shape of the game's API, which
//! `pob_build::character` puts into a build.
//!
//! The network rules are those of the crate (docs/10-security.md §2.2). The site also says how
//! often it may be asked; [`RateLimits`] keeps to that. An account name never gets into an error.

use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::{ImportError, MAX_RESPONSE_BYTES, TIMEOUT, fetch_with};

const HOST: &str = "www.pathofexile.com";
/// A wait up to this long is done on the spot; for a longer one the user gets a message.
const SHORT_WAIT: Duration = Duration::from_secs(10);
/// The longest wait we believe, whatever the site says.
const LONGEST_WAIT: Duration = Duration::from_secs(3600);

/// Where an account plays.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Realm {
    #[default]
    Pc,
    Xbox,
    Sony,
}

impl Realm {
    pub const ALL: [Realm; 3] = [Realm::Pc, Realm::Xbox, Realm::Sony];

    /// The name PoB shows.
    pub fn label(self) -> &'static str {
        match self {
            Realm::Pc => "PC",
            Realm::Xbox => "Xbox",
            Realm::Sony => "Sony",
        }
    }

    /// The site's name for it.
    fn code(self) -> &'static str {
        match self {
            Realm::Pc => "pc",
            Realm::Xbox => "xbox",
            Realm::Sony => "sony",
        }
    }
}

/// Why an account or a character couldn't be read, in PoB's words.
#[derive(Debug, thiserror::Error)]
pub enum AccountError {
    #[error("Account profile is private or does not exist.")]
    Private,
    #[error("Account name is incorrect.")]
    UnknownName,
    #[error("The account has no characters to import.")]
    NoCharacters,
    #[error("Error processing character list, try again later")]
    BadList,
    #[error("Failed to retrieve character list.")]
    NoProfileName,
    #[error("Error retrieving character list, try again ({0})")]
    List(ImportError),
    #[error("Failed to retrieve character data, try again.")]
    NoData,
    #[error("Error importing character data, try again ({0})")]
    Character(ImportError),
}

/// A character in an account's list.
#[derive(Debug, Clone, PartialEq)]
pub struct Character {
    pub name: String,
    /// The ascendancy, or the class of a character without one.
    pub class: String,
    pub league: String,
    pub level: u64,
}

/// An account with its characters.
#[derive(Debug, Clone, PartialEq)]
pub struct Account {
    /// The name as the profile page spells it: the site wants that spelling for a character.
    pub name: String,
    pub realm: Realm,
    /// Sorted by name.
    pub characters: Vec<Character>,
}

impl Account {
    /// The leagues with characters, sorted.
    pub fn leagues(&self) -> Vec<String> {
        let mut leagues: Vec<String> = self.characters.iter().map(|c| c.league.clone()).collect();
        leagues.sort();
        leagues.dedup();
        leagues
    }
}

/// The place in `leagues` of the league to show first: the last one used, or the permanent league
/// its characters moved to when it ended, or the first (PoB's choice).
pub fn first_league(leagues: &[String], last: Option<&str>) -> usize {
    let Some(last) = last else { return 0 };
    // Ruthless leagues have an "R" in the name and go the same way.
    let permanent = if last.contains("Hardcore") {
        "Hardcore"
    } else if last.contains("HC SSF") {
        "SSF Hardcore"
    } else if last.contains("SSF") {
        "SSF Standard"
    } else {
        "Standard"
    };
    let find = |name: &str| leagues.iter().position(|l| l == name);
    find(last).or_else(|| find(permanent)).unwrap_or(0)
}

/// Whether the text ends in the four digits every account name has now (`Name#1234`).
pub fn has_discriminator(name: &str) -> bool {
    let Some((name, digits)) = name.rsplit_once(['#', '-']) else { return false };
    let before = name.chars().next_back();
    digits.len() == 4
        && digits.bytes().all(|b| b.is_ascii_digit())
        && before.is_some_and(|c| !c.is_whitespace())
}

/// The account name as the site knows it: no spaces on PC, `+` for those inside a console name,
/// and `#` before the digits.
fn clean_name(name: &str, realm: Realm) -> String {
    let name: String = match realm {
        Realm::Pc => name.split_whitespace().collect(),
        _ => name
            .trim_matches(|c: char| c.is_whitespace() || c == '?')
            .replace(char::is_whitespace, "+"),
    };
    with_hash(&name)
}

/// The name with its last `#` or `-` as `#`.
fn with_hash(name: &str) -> String {
    match name.rsplit_once(['#', '-']) {
        Some((name, digits)) => format!("{name}#{digits}"),
        None => name.to_string(),
    }
}

/// A text for use in a URL. A `+` in an account name already stands for a space, so it stays with
/// `keep_plus`.
fn url_encode(text: &str, keep_plus: bool) -> String {
    let mut out = String::with_capacity(text.len());
    for b in text.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) || (keep_plus && b == b'+') {
            out.push(char::from(b));
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// Undoes [`url_encode`]; a `%` that isn't followed by two digits stays.
fn url_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while let Some(&b) = bytes.get(i) {
        let code = bytes.get(i + 1..i + 3).filter(|_| b == b'%');
        let code = code.and_then(|hex| std::str::from_utf8(hex).ok());
        match code.and_then(|hex| u8::from_str_radix(hex, 16).ok()) {
            Some(decoded) => {
                out.push(decoded);
                i += 3;
            }
            None => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The account's name in a link of its profile page (`…/view-profile/<name>/characters`).
fn name_in_profile(page: &str) -> Option<String> {
    let names = page.split("/view-profile/").skip(1);
    let name = names.filter_map(|rest| {
        let (name, after) = rest.split_once('/')?;
        (after.starts_with("characters") && !name.is_empty() && name.len() <= 200).then_some(name)
    });
    // What a link can't hold means that this wasn't one.
    let mut name = name.filter(|name| !name.contains(['"', '\'', '<', '>', ' ', '\n']));
    Some(with_hash(&url_decode(name.next()?)))
}

/// When the next request may be sent, from what the site says with its answers. Its requests about
/// characters share one limit, so there is one time for all.
///
/// The site names its rules in `X-Rate-Limit-Rules` (say `Ip`). `X-Rate-Limit-Ip` has their
/// limits, as `requests:seconds:penalty`, and `X-Rate-Limit-Ip-State` how much of each is used,
/// as `requests:seconds:penalty left`. After too many requests it answers 429 with `Retry-After`.
#[derive(Default)]
struct RateLimits {
    next: Option<Instant>,
}

impl RateLimits {
    /// How long to wait before the next request.
    fn wait(&self, now: Instant) -> Duration {
        self.next.map_or(Duration::ZERO, |next| next.saturating_duration_since(now))
    }

    /// Reads the headers of an answer; `header` looks one up.
    fn note<'h>(&mut self, header: impl Fn(&str) -> Option<&'h str>, now: Instant) {
        let numbers = |text: &str| -> Vec<u64> {
            text.split(':').map(|n| n.trim().parse().unwrap_or(0)).collect()
        };
        let mut wait = header("retry-after").and_then(|v| v.trim().parse().ok()).unwrap_or(0);
        for rule in header("x-rate-limit-rules").unwrap_or_default().split(',').map(str::trim) {
            let rule = format!("x-rate-limit-{}", rule.to_ascii_lowercase());
            let limits = header(&rule).unwrap_or_default().split(',').map(numbers);
            let state = header(&format!("{rule}-state")).unwrap_or_default();
            for (limit, used) in limits.zip(state.split(',').map(numbers)) {
                if let ([most, period, ..], [used, _, penalty, ..]) = (&limit[..], &used[..]) {
                    wait = wait.max(*penalty);
                    if *most > 0 && used >= most {
                        wait = wait.max(*period);
                    }
                }
            }
        }
        // An answer without limits doesn't end a wait another one asked for.
        self.next = self.next.max(Some(now + Duration::from_secs(wait).min(LONGEST_WAIT)));
    }
}

/// Where the answers come from.
enum Source {
    /// The site, by its address (another one in tests).
    Site(String),
    /// Files in a folder, one per kind of request (see [`AccountClient::from_folder`]).
    Folder(PathBuf),
}

/// Reads public profiles. Its methods block until done, so call them off the UI thread.
///
/// Keep one for the whole program: it remembers the site's rate limits.
pub struct AccountClient {
    source: Source,
    limits: Mutex<RateLimits>,
}

impl Default for AccountClient {
    fn default() -> Self {
        Self::new(Source::Site(format!("https://{HOST}")))
    }
}

impl AccountClient {
    fn new(source: Source) -> Self {
        Self { source, limits: Mutex::default() }
    }

    /// A client that reads saved answers instead of asking the site, to look at the app without
    /// the network: `get-characters.json`, `view-profile.html`, `get-passive-skills.json` and
    /// `get-items.json` in `folder`.
    pub fn from_folder(folder: PathBuf) -> Self {
        Self::new(Source::Folder(folder))
    }

    /// The account with its characters.
    ///
    /// The site finds an account whatever the case of the name, but wants the exact one for a
    /// character. So as PoB, this also reads the profile page, which has it.
    pub fn account(&self, name: &str, realm: Realm) -> Result<Account, AccountError> {
        let name = url_encode(&clean_name(name, realm), true);
        let path =
            format!("/character-window/get-characters?accountName={name}&realm={}", realm.code());
        let list = self.get("get-characters.json", &path).map_err(|e| match e {
            ImportError::Status(401 | 403) => AccountError::Private,
            ImportError::Status(404) => AccountError::UnknownName,
            e => AccountError::List(e),
        })?;
        let list: Value = serde_json::from_slice(&list).map_err(|_| AccountError::BadList)?;
        let list = list.as_array().ok_or(AccountError::BadList)?;
        let mut characters: Vec<Character> = list
            .iter()
            .filter(|c| c["realm"].as_str().is_none_or(|r| r == realm.code()))
            .filter_map(|c| {
                Some(Character {
                    name: c["name"].as_str()?.to_string(),
                    class: c["class"].as_str().unwrap_or("?").to_string(),
                    league: c["league"].as_str().unwrap_or("?").to_string(),
                    level: c["level"].as_u64().unwrap_or(0),
                })
            })
            .collect();
        if characters.is_empty() {
            return Err(AccountError::NoCharacters);
        }
        characters.sort_by_key(|c| c.name.to_lowercase());

        let page = self
            .get("view-profile.html", &format!("/account/view-profile/{name}"))
            .map_err(AccountError::List)?;
        let name =
            name_in_profile(&String::from_utf8_lossy(&page)).ok_or(AccountError::NoProfileName)?;
        Ok(Account { name, realm, characters })
    }

    /// A character's passive tree with its jewels, for `Build::import_passive_tree`.
    pub fn passive_tree(
        &self,
        account: &Account,
        character: &Character,
    ) -> Result<Value, AccountError> {
        let passives = self.character("get-passive-skills", account, character)?;
        let mut out = describe(character);
        out["jewels"] = passives["items"].clone();
        out["passives"] = passives;
        Ok(out)
    }

    /// A character's items with their gems, for `Build::import_items_and_skills`.
    pub fn items(&self, account: &Account, character: &Character) -> Result<Value, AccountError> {
        let items = self.character("get-items", account, character)?;
        let mut out = describe(character);
        out["equipment"] = items["items"].clone();
        out["guardian"] = items["guardian"].clone();
        Ok(out)
    }

    /// One of the site's two answers about a character.
    fn character(
        &self,
        what: &str,
        account: &Account,
        character: &Character,
    ) -> Result<Value, AccountError> {
        let path = format!(
            "/character-window/{what}?accountName={}&character={}&realm={}",
            url_encode(&account.name, true),
            url_encode(&character.name, false),
            account.realm.code()
        );
        let kind = if what == "get-items" { "get-items.json" } else { "get-passive-skills.json" };
        let body = self.get(kind, &path).map_err(AccountError::Character)?;
        // The site answers `false` when it doesn't want to say.
        let data: Value = serde_json::from_slice(&body).map_err(|_| AccountError::NoData)?;
        if data.is_object() { Ok(data) } else { Err(AccountError::NoData) }
    }

    /// Asks for a path of the site. `kind` is the file a folder has the answer in.
    fn get(&self, kind: &'static str, path: &str) -> Result<Vec<u8>, ImportError> {
        let origin = match &self.source {
            Source::Site(origin) => origin,
            Source::Folder(folder) => {
                let file = folder.join(kind);
                return std::fs::read(file).map_err(|e| ImportError::Network(e.to_string()));
            }
        };
        // A thread that panicked with the lock leaves it usable: there is only a map inside.
        let limits = || self.limits.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let wait = limits().wait(Instant::now());
        if wait > SHORT_WAIT {
            return Err(ImportError::RateLimited(wait.as_secs() + 1));
        }
        std::thread::sleep(wait);
        let url = format!("{origin}{path}");
        let result = fetch_with(&url, &[HOST], MAX_RESPONSE_BYTES, TIMEOUT, |headers| {
            let header = |name: &str| headers.get(name).and_then(|v| v.to_str().ok());
            limits().note(header, Instant::now());
        });
        match result {
            Err(ImportError::Status(429)) => {
                let wait = limits().wait(Instant::now());
                Err(ImportError::RateLimited(wait.as_secs() + 1))
            }
            // Its text may have the address, and so the account name.
            Err(ImportError::HostNotAllowed(_)) => {
                Err(ImportError::HostNotAllowed("the site it leads to".into()))
            }
            result => result,
        }
    }
}

/// What the list says about a character, in the game's API's shape.
fn describe(character: &Character) -> Value {
    json!({
        "name": character.name,
        "class": character.class,
        "league": character.league,
        "level": character.level,
    })
}

#[cfg(test)]
mod tests {
    use std::io::{BufRead, BufReader, Write};
    use std::net::TcpListener;
    use std::sync::mpsc::{Receiver, channel};

    use super::*;

    /// A web server on this computer that gives these answers (status, extra headers, body), one
    /// per request, and passes on what was asked: the first line and the User-Agent.
    fn server(answers: Vec<(u16, &'static str, String)>) -> (AccountClient, Receiver<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let origin = format!("http://{}", listener.local_addr().unwrap());
        let (asked, requests) = channel();
        std::thread::spawn(move || {
            for (status, headers, body) in answers {
                let (mut stream, _) = listener.accept().unwrap();
                let mut lines = BufReader::new(stream.try_clone().unwrap()).lines();
                let first = lines.next().unwrap().unwrap();
                let rest: Vec<String> =
                    lines.map_while(Result::ok).take_while(|l| !l.is_empty()).collect();
                let agent = rest.iter().find(|l| l.to_lowercase().starts_with("user-agent"));
                asked.send(format!("{first} | {}", agent.unwrap())).unwrap();
                let length = body.len();
                let head = format!("HTTP/1.1 {status} X\r\nContent-Length: {length}\r\n");
                let head = format!("{head}Connection: close\r\n{headers}\r\n");
                stream.write_all(head.as_bytes()).unwrap();
                stream.write_all(body.as_bytes()).unwrap();
            }
        });
        (AccountClient::new(Source::Site(origin)), requests)
    }

    fn list() -> String {
        json!([
            { "name": "zed", "class": "Witch", "league": "Standard", "level": 3, "realm": "pc" },
            { "name": "Ädam", "class": "Slayer", "league": "Mirage", "level": 97, "realm": "pc" },
            { "name": "Box", "class": "Scion", "league": "Standard", "level": 5, "realm": "xbox" },
            { "class": "nameless" },
        ])
        .to_string()
    }

    const PROFILE: &str = r#"<a href="/account/view-profile/Some%C3%A9One-1234">x</a>
        <a href="/account/view-profile/Some%C3%A9One-1234/characters">Characters</a>"#;

    #[test]
    fn a_character_from_the_site() {
        let passives = json!({ "hashes": [1, 2], "items": [{ "x": 0 }] });
        let items = json!({ "items": [{ "id": "a" }], "guardian": [{ "id": "b" }] });
        let (client, requests) = server(vec![
            (200, "", list()),
            (200, "", PROFILE.into()),
            (200, "", passives.to_string()),
            (200, "", items.to_string()),
        ]);
        let account = client.account(" some éone-1234 ", Realm::Pc).unwrap();
        assert_eq!(account.name, "SomeéOne#1234");
        let names: Vec<&str> = account.characters.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(names, ["zed", "Ädam"], "the realm's, by name");
        assert_eq!(account.leagues(), ["Mirage", "Standard"]);

        let adam = &account.characters[1];
        let tree = client.passive_tree(&account, adam).unwrap();
        assert_eq!(
            tree,
            json!({ "name": "Ädam", "class": "Slayer", "league": "Mirage", "level": 97,
                "passives": passives, "jewels": [{ "x": 0 }] })
        );
        let items = client.items(&account, adam).unwrap();
        assert_eq!(
            (&items["equipment"][0]["id"], &items["guardian"][0]["id"]),
            (&json!("a"), &json!("b"))
        );

        let asked: Vec<String> = requests.iter().collect();
        let agent = format!("HTTP/1.1 | user-agent: pob-rust/{}", env!("CARGO_PKG_VERSION"));
        let expected = [
            "/character-window/get-characters?accountName=some%C3%A9one%231234&realm=pc",
            "/account/view-profile/some%C3%A9one%231234",
            "/character-window/get-passive-skills?accountName=Some%C3%A9One%231234&character=%C3%84dam&realm=pc",
            "/character-window/get-items?accountName=Some%C3%A9One%231234&character=%C3%84dam&realm=pc",
        ];
        for (asked, path) in asked.iter().zip(expected) {
            assert_eq!(asked.to_lowercase(), format!("GET {path} {agent}").to_lowercase());
        }
        assert_eq!(asked.len(), 4);
    }

    #[test]
    fn errors_in_pobs_words() {
        let error = |answers| {
            let (client, _requests) = server(answers);
            client.account("Someone#1234", Realm::Pc).unwrap_err().to_string()
        };
        assert_eq!(
            error(vec![(403, "", "{}".into())]),
            "Account profile is private or does not exist."
        );
        assert_eq!(error(vec![(404, "", "{}".into())]), "Account name is incorrect.");
        assert_eq!(
            error(vec![(500, "", String::new())]),
            "Error retrieving character list, try again (the site answered with HTTP 500)"
        );
        let bad = "Error processing character list, try again later";
        assert_eq!(error(vec![(200, "", "<html>".into())]), bad);
        assert_eq!(error(vec![(200, "", "false".into())]), bad);
        assert_eq!(error(vec![(200, "", "[]".into())]), "The account has no characters to import.");
        assert_eq!(
            error(vec![(200, "", list()), (200, "", "no links".into())]),
            "Failed to retrieve character list."
        );
        let other_site = "Location: https://evil.example/?Someone\r\n";
        let error = error(vec![(302, other_site, String::new())]);
        assert!(error.contains("isn't an allowed") && !error.contains("Someone"), "{error}");

        let (client, _requests) =
            server(vec![(200, "", "false".into()), (200, "", "[1".into()), (403, "", "".into())]);
        let realm = Realm::Pc;
        let character =
            Character { name: "A".into(), class: "Witch".into(), league: "L".into(), level: 1 };
        let account = Account { name: "S#1234".into(), realm, characters: Vec::new() };
        let error = |r: Result<Value, AccountError>| r.unwrap_err().to_string();
        let no_data = "Failed to retrieve character data, try again.";
        assert_eq!(error(client.passive_tree(&account, &character)), no_data);
        assert_eq!(error(client.items(&account, &character)), no_data);
        assert!(error(client.items(&account, &character)).contains("HTTP 403"));
    }

    /// After a 429, nothing more is sent until the time the site named.
    #[test]
    fn too_many_requests() {
        let (client, requests) = server(vec![(429, "Retry-After: 120\r\n", String::new())]);
        for _ in 0..3 {
            let error = client.account("Someone#1234", Realm::Pc).unwrap_err().to_string();
            assert!(error.contains("the site asks to wait"), "{error}");
        }
        assert_eq!(requests.iter().count(), 1);
    }

    #[test]
    fn rate_limit_headers() {
        let now = Instant::now();
        let wait = |headers: &[(&str, &'static str)]| {
            let mut limits = RateLimits::default();
            let find = |name: &str| headers.iter().find(|(n, _)| *n == name).map(|(_, v)| *v);
            limits.note(find, now);
            limits.note(|_| None, now);
            limits.wait(now).as_secs()
        };
        let ip = |state| {
            wait(&[
                ("x-rate-limit-rules", "Ip"),
                ("x-rate-limit-ip", "5:10:60,20:300:900"),
                ("x-rate-limit-ip-state", state),
            ])
        };
        assert_eq!(wait(&[]), 0);
        assert_eq!(ip("1:10:0,1:300:0"), 0);
        // As the site sent it on 2026-12-23.
        let real = [
            ("x-rate-limit-rules", "Ip"),
            ("x-rate-limit-ip", "15:60:120,90:1800:600,180:7200:3600"),
            ("x-rate-limit-ip-state", "15:60:0,16:1800:0,16:7200:0"),
        ];
        assert_eq!(wait(&real), 60);
        assert_eq!(ip("5:10:0,5:300:0"), 10, "the first is used up");
        assert_eq!(ip("5:10:0,20:300:0"), 300, "both are");
        assert_eq!(ip("6:10:60,6:300:0"), 60, "a penalty");
        assert_eq!(ip("x,::,"), 0);
        assert_eq!(wait(&[("retry-after", "99999999999")]), 3600, "no longer than an hour");
    }

    #[test]
    fn account_names() {
        assert_eq!(clean_name(" So me-One-1234 ", Realm::Pc), "Some-One#1234");
        assert_eq!(clean_name("? So me#1234 ", Realm::Xbox), "So+me#1234");
        assert_eq!(url_encode("So+me#1&a=/é", true), "So+me%231%26a%3D%2F%C3%A9");
        assert_eq!(url_decode("a%C3%A9%2x%"), "aé%2x%");
        for (name, ok) in [
            ("A#1234", true),
            ("A-1234", true),
            ("A 1234", false),
            ("#1234", false),
            (" #1234", false),
            ("A#123", false),
            ("A#12345", false),
            ("", false),
        ] {
            assert_eq!(has_discriminator(name), ok, "{name}");
        }
        assert_eq!(
            name_in_profile("/view-profile/a/b /view-profile/B-1/characters").unwrap(),
            "B#1"
        );
        assert_eq!(name_in_profile("/view-profile/\"x y\"/characters"), None);
    }

    #[test]
    fn leagues() {
        let leagues = ["Hardcore", "Mirage", "SSF Standard", "Standard"].map(String::from);
        let first = |last| first_league(&leagues, last);
        assert_eq!(first(None), 0);
        assert_eq!(first(Some("Mirage")), 1);
        assert_eq!(first(Some("Old")), 3);
        assert_eq!(first(Some("Hardcore Old")), 0);
        assert_eq!(first(Some("SSF Old")), 2);
        assert_eq!(first(Some("HC SSF Old")), 0, "no such league here");
    }
}
