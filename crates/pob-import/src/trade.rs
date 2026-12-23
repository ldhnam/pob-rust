//! The leagues of Path of Exile's trade site, for the list in "Buy Similar".
//!
//! This is the only thing asked from the trade site. The search itself is a link the user opens in
//! their browser (`pob_build::trade`). Nothing about the build or the user is sent.

use serde_json::Value;

use crate::{ImportError, TIMEOUT, fetch};

const HOST: &str = "www.pathofexile.com";
const PATH: &str = "/api/trade/data/leagues";
/// The list is a few kilobytes.
const MAX_BYTES: u64 = 256 * 1024;

/// The leagues that are always there, in PoB's order.
pub const PERMANENT_LEAGUES: [&str; 4] = ["Standard", "Hardcore", "Ruthless", "Hardcore Ruthless"];

/// The leagues of a realm (`pc`, `sony` or `xbox`): the current ones first, those without hardcore
/// or ruthless rules at the top, then the permanent ones. This blocks until done.
pub fn trade_leagues(realm: &str) -> Result<Vec<String>, ImportError> {
    let body = fetch(&format!("https://{HOST}{PATH}"), &[HOST], MAX_BYTES, TIMEOUT)?;
    leagues_in(&body, realm).ok_or_else(|| ImportError::Network("an unknown answer".into()))
}

fn leagues_in(answer: &[u8], realm: &str) -> Option<Vec<String>> {
    let answer: Value = serde_json::from_slice(answer).ok()?;
    let mut out: Vec<String> = Vec::new();
    for league in answer["result"].as_array()? {
        let Some(name) = league["id"].as_str().filter(|_| league["realm"] == realm) else {
            continue;
        };
        if PERMANENT_LEAGUES.contains(&name) {
            continue;
        }
        if name.contains("Hardcore") || name.contains("Ruthless") {
            out.push(name.to_string());
        } else {
            out.insert(0, name.to_string());
        }
    }
    out.extend(PERMANENT_LEAGUES.map(String::from));
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_current_league_comes_first() {
        let league = |realm: &str, id: &str| serde_json::json!({ "id": id, "realm": realm });
        let answer = serde_json::json!({ "result": [
            league("pc", "Hardcore Mirage"),
            league("pc", "Mirage"),
            league("pc", "Standard"),
            league("pc", "Hardcore"),
            league("sony", "Other"),
        ] });
        let leagues = leagues_in(answer.to_string().as_bytes(), "pc").unwrap();
        assert_eq!(leagues[..3], ["Mirage", "Hardcore Mirage", "Standard"]);
        assert_eq!(leagues.len(), 6);
        assert!(leagues_in(b"<html>", "pc").is_none());
        assert!(leagues_in(b"{\"error\": 1}", "pc").is_none());
    }
}
