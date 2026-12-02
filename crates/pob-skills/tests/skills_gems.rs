//! Support checks and gem processing checked against Path of Building.
//!
//! The fixture `tests/fixtures/skills_gems.json.gz` holds PoB's answer to "can this support
//! apply to this active skill?" for every support and active skill (using the skill's own
//! types), and the result of `SkillsTab:ProcessSocketGroup` for every gem at several levels,
//! every active skill by skill id, and a list of gem names (including unknown and ambiguous
//! ones). Regenerate it with
//! `cargo run -p pob-export -- export --only skills_gems`.

use std::io::Read;
use std::path::PathBuf;

use pob_skills::rules::{minion_types, skill_types};
use pob_skills::{ActiveSkillView, GemInstance, SkillData, can_support, process_gem};
use serde_json::{Value, json};

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn fixture() -> Value {
    let file = std::fs::File::open(root().join("tests/fixtures/skills_gems.json.gz")).unwrap();
    let mut text = String::new();
    flate2::read::GzDecoder::new(file).read_to_string(&mut text).unwrap();
    serde_json::from_str(&text).unwrap()
}

fn skill_data() -> SkillData {
    SkillData::from_game_data(&pob_data::GameData::load(&root().join("../../data/poe1")).unwrap())
}

fn names(v: &Value) -> Vec<String> {
    v.as_array().unwrap().iter().map(|x| x.as_str().unwrap().to_string()).collect()
}

#[test]
fn support_matrix_matches_pob() {
    let fixture = fixture();
    let data = skill_data();
    let supports = names(&fixture["supports"]);
    let actives = names(&fixture["actives"]);
    let views: Vec<ActiveSkillView<'_>> = actives
        .iter()
        .map(|id| {
            let skill = &data.skills[id];
            ActiveSkillView {
                effect: Some(skill),
                has_gem: data.gem_for_skill(id).is_some(),
                skill_types: skill_types(skill),
                minion_types: minion_types(skill),
                ..ActiveSkillView::default()
            }
        })
        .collect();
    let mut failures = Vec::new();
    let mut total = 0;
    for (sid, row) in supports.iter().zip(fixture["matrix"].as_array().unwrap()) {
        let support = &data.skills[sid];
        for ((aid, view), want) in actives.iter().zip(&views).zip(row.as_str().unwrap().bytes()) {
            total += 1;
            let ours = can_support(support, false, view, false);
            if ours != (want == b'1') {
                failures.push(format!("{sid} on {aid}: ours {ours}, pob {}", want as char));
            }
        }
    }
    for f in failures.iter().take(30) {
        eprintln!("{f}");
    }
    assert!(failures.is_empty(), "{} of {total} pairs differ", failures.len());
}

#[test]
fn gem_processing_matches_pob() {
    let fixture = fixture();
    let data = skill_data();
    let cases = fixture["gems"].as_array().unwrap();
    let mut failures = Vec::new();
    for case in cases {
        let input = &case["input"];
        let text = |k: &str| input[k].as_str().unwrap_or_default();
        let level = input["level"].as_u64().unwrap() as u32;
        let gem = GemInstance::new(text("gemId"), text("skillId"), text("nameSpec"), level);
        let g = process_gem(&gem, None, &data);
        let mut ours = json!({
            "nameSpec": g.name_spec, "level": g.level, "color": g.color,
            "hasGem": g.has_gem, "hasEffect": g.has_effect,
        });
        let mut put = |k: &str, v: Option<Value>| {
            if let Some(v) = v {
                ours[k] = v;
            }
        };
        put("gemId", g.gem_id.map(Value::from));
        put("skillId", g.skill_id.map(Value::from));
        put("errMsg", g.err_msg.map(Value::from));
        put("naturalMaxLevel", g.natural_max_level.map(Value::from));
        put("reqLevel", g.req_level.map(Value::from));
        put("reqStr", g.req_str.map(Value::from));
        put("reqDex", g.req_dex.map(Value::from));
        put("reqInt", g.req_int.map(Value::from));
        let pob = &case["result"];
        // Which two gems an "ambiguous name" message names depends on Lua's table order, so
        // the fixture keeps only the start of the message (see docs/upstream-quirks.md, Q23).
        if let Some(msg) = ours["errMsg"].as_str()
            && let Some(i) = msg.find(": matches ")
        {
            ours["errMsg"] = Value::from(&msg[..i]);
        }
        if &ours != pob {
            failures.push(format!("{input}:\n    ours {ours}\n    pob  {}", case["result"]));
        }
    }
    for f in failures.iter().take(20) {
        eprintln!("{f}");
    }
    assert!(failures.is_empty(), "{} of {} gem cases differ", failures.len(), cases.len());
}
