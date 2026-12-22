//! What a flask or tincture does on this character: the "Effective flask stats" lines of Path
//! of Building's item tooltips (the first part of `ItemsTab:AddItemStatDifferences`).
//!
//! The item's own tooltip shows its stats alone; these lines count the character's mods too:
//! how much a flask recovers and how fast, its charges, and its uptime. A line is only there
//! when the character changes something. Lines keep PoB's colour codes (`^7`, `^8`).

use std::collections::BTreeMap;

use pob_build::model::ConfigValue;
use pob_data::raw::RawItemBase;
use pob_items::ParsedItem;
use pob_types::ModType;
use serde_json::Value;

use crate::env::Env;
use crate::flasks::player_cfg;
use crate::items::data_num;
use crate::sidebar::c_format;
use crate::tools::Q;

/// Lua's `%d`: the number without its fraction.
fn int(value: f64) -> String {
    c_format("d", value)
}

/// The lines for a flask, headed "Effective flask stats:"; none when there is nothing to say.
/// `empty_slots` is how many flask slots hold no flask.
pub(crate) fn flask_stats(
    env: &Env<'_>,
    item: &ParsedItem,
    base: &RawItemBase,
    empty_slots: usize,
) -> Vec<String> {
    let Some(flask) = &base.flask else { return Vec::new() };
    let empty = BTreeMap::new();
    let data = item.mods.as_ref().and_then(|m| m.flask_data.as_ref()).unwrap_or(&empty);
    let num = |key: &str| data_num(data, key);
    let is_set = |key: &str| data.get(key).and_then(Value::as_bool) == Some(true);
    let q = Q::player(env);
    let cfg = player_cfg();
    let inc = |name: &str| q.sum(ModType::Inc, &[name]);
    let flat = |name: &str| q.sum(ModType::Base, &[name]);
    // PoB multiplies by `1 + inc / 100` everywhere.
    let scale = |inc: f64| 1.0 + inc / 100.0;
    let out = |name: &str| env.player.out(name);
    let (life, mana) = (flask.life.is_some(), flask.mana.is_some());
    let base_name = item.base_name.as_deref().unwrap_or("");

    let mut stats: Vec<String> = Vec::new();
    let dur_inc = inc("FlaskDuration");
    let mut effect_inc = q.sum_cfg(ModType::Inc, &cfg, &["FlaskEffect"]);
    if base_name == "Iron Flask" {
        effect_inc += q.sum_cfg(ModType::Inc, &cfg, &["IronFlaskEffect"]);
    }
    if item.rarity == "MAGIC" && !life && !mana {
        effect_inc += q.sum_cfg(ModType::Inc, &cfg, &["MagicUtilityFlaskEffect"]);
    }
    let (mut life_dur, mut mana_dur) = (0.0, 0.0);
    let rate_inc = inc("FlaskRecoveryRate");
    if life {
        let life_inc = inc("FlaskLifeRecovery");
        let life_more = q.more("FlaskLifeRecovery");
        let instant = num("instantPerc") + flat("LifeFlaskInstantRecovery");
        // More recovery on low life isn't scaled by flask effect, so the effect is taken out
        // of it before it multiplies everything.
        let low_life_more = q.more("FlaskLifeRecoveryLowLife");
        let low_life =
            if low_life_more > 1.0 { (low_life_more - 1.0) / scale(effect_inc) + 1.0 } else { 1.0 };
        let inst = num("lifeBase") * instant / 100.0
            * scale(life_inc)
            * life_more
            * scale(effect_inc)
            * low_life;
        let gradual = num("lifeBase")
            * (1.0 - instant / 100.0)
            * scale(life_inc)
            * life_more
            * scale(effect_inc)
            * scale(dur_inc)
            * low_life;
        let grad = gradual * out("LifeRecoveryRateMod");
        let es_grad = gradual * out("EnergyShieldRecoveryRateMod");
        life_dur = num("duration") * scale(dur_inc)
            / scale(rate_inc)
            / scale(inc("FlaskLifeRecoveryRate"))
            / q.more("FlaskLifeRecoveryRate");
        let full_life = env
            .config_input
            .get("conditionFullLife")
            .is_some_and(|v| !matches!(v, ConfigValue::Bool(false)));
        if num("lifeAdditional") > 0.0 && !full_life {
            // "Recover an additional N% of Flask's Life Recovery Amount over 10 seconds".
            let added =
                num("lifeAdditional") / 100.0 * num("lifeTotal") * out("LifeRecoveryRateMod");
            let added_during = life_dur / 10.0 * added;
            let (left_dur, left) = (10.0 - life_dur, added - added_during);
            if inst > 0.0 && grad > 0.0 {
                stats.push(format!(
                    "^8Life recovered: ^7{} ^8(^7{}^8 instantly, plus ^7{} ^8over^7 {life_dur:.2}s^8, \
                     and an additional ^7{} ^8over subsequent ^7{left_dur:.2}s^8)",
                    int(inst + grad + added),
                    int(inst),
                    int(grad + added_during),
                    int(left)
                ));
            } else if inst > 0.0 {
                life_dur = 0.0;
                stats.push(format!(
                    "^8Life recovered: ^7{} ^8(^7{}^8 instantly, and an additional ^7{} ^8over \
                     ^7{:.2}s^8)",
                    int(inst + added),
                    int(inst),
                    int(added),
                    10.0
                ));
            } else {
                stats.push(format!(
                    "^8Life recovered: ^7{} ^8(^7{} ^8over ^7{life_dur:.2}s^8, and an additional \
                     ^7{} ^8over subsequent ^7{left_dur:.2}s^8)",
                    int(grad + added),
                    int(grad + added_during),
                    int(left)
                ));
            }
        } else {
            recovery_line(
                &mut stats,
                "Life",
                (inst, grad),
                &mut life_dur,
                (num("lifeTotal"), num("duration")),
            );
        }
        if q.flag("LifeFlaskAppliesToEnergyShield") {
            if inst > 0.0 && es_grad > 0.0 {
                stats.push(both_line("Energy Shield", inst, es_grad, life_dur));
            } else if inst > 0.0 && es_grad == 0.0 {
                stats.push(format!("^8Energy Shield recovered: ^7{} ^8instantly", int(inst)));
            } else if inst == 0.0 && es_grad > 0.0 {
                stats.push(over_line("Energy Shield", es_grad, life_dur));
            }
        }
    }
    if mana {
        let mana_inc = inc("FlaskManaRecovery");
        let instant = num("instantPerc") + flat("ManaFlaskInstantRecovery");
        let inst = num("manaBase") * instant / 100.0 * scale(mana_inc) * scale(effect_inc);
        let gradual = num("manaBase")
            * (1.0 - instant / 100.0)
            * scale(mana_inc)
            * scale(effect_inc)
            * scale(dur_inc);
        let grad = gradual * out("ManaRecoveryRateMod");
        let life_grad = gradual * out("LifeRecoveryRateMod");
        mana_dur = num("duration") * scale(dur_inc)
            / scale(rate_inc)
            / scale(inc("FlaskManaRecoveryRate"));
        recovery_line(
            &mut stats,
            "Mana",
            (inst, grad),
            &mut mana_dur,
            (num("manaTotal"), num("duration")),
        );
        if q.flag("ManaFlaskAppliesToLife") && life_grad > 0.0 {
            stats.push(over_line("Life", life_grad, mana_dur));
        }
    }
    if !life && !mana && dur_inc != 0.0 {
        // PoB rounds to one decimal and writes a zero after it.
        stats.push(format!("^8Flask effect duration: ^7{:.1}0s", num("duration") * scale(dur_inc)));
    }

    let effect_mod = 1.0 + (num("effectInc") + effect_inc) / 100.0;
    if effect_mod != 1.0 {
        let percent = c_format("+d", effect_mod * 100.0 - 100.0);
        stats.push(format!("^8Flask effect modifier: ^7{percent}%"));
    }
    let used_inc = inc("FlaskChargesUsed");
    if used_inc != 0.0 {
        let used = (num("chargesUsed") * scale(used_inc)).floor();
        let max = num("chargesMax");
        stats.push(format!(
            "^8Charges used: ^7{} ^8of ^7{} ^8(^7{} ^8uses)",
            int(used),
            int(max),
            int((max / used).floor())
        ));
    }
    let gain_mod = num("gainMod") * scale(inc("FlaskChargesGained"));
    if gain_mod != 1.0 {
        let percent = c_format("+d", gain_mod * 100.0 - 100.0);
        stats.push(format!("^8Charge gain modifier: ^7{percent}%"));
    }

    // Charges generated per second.
    let mut generated = flat("FlaskChargesGenerated");
    if life {
        generated += flat("LifeFlaskChargesGenerated");
    }
    if mana {
        generated += flat("ManaFlaskChargesGenerated");
    }
    if !life && !mana {
        generated += flat("UtilityFlaskChargesGenerated");
    }
    let generated = generated * gain_mod;
    let on_ward_break = if base_name == "Iron Flask" {
        flat("IronFlaskChargesGeneratedOnWardBreak") * gain_mod
    } else {
        0.0
    };
    let per_empty = flat("FlaskChargesGeneratedPerEmptyFlask") * empty_slots as f64 * gain_mod;
    if generated + per_empty > 0.0 {
        stats.push(format!("^8Charges generated: ^7{:.2}^8 per second", generated + per_empty));
    }
    if on_ward_break > 0.0 {
        stats.push(format!("^8Charges generated on Ward Break: ^7{on_ward_break:.2}"));
    }
    let free = flat("FlaskChanceNotConsumeCharges").min(100.0);
    if free != 0.0 {
        stats.push(format!("^8Chance to not consume charges: ^7{}%", int(free)));
    }

    // Uptime: for a life or mana flask, only when its effect stays at full life or mana.
    let duration =
        if life && (is_set("lifeEffectNotRemoved") || q.flag("LifeFlaskEffectNotRemoved")) {
            Some(life_dur)
        } else if mana && (is_set("manaEffectNotRemoved") || q.flag("ManaFlaskEffectNotRemoved")) {
            Some(mana_dur)
        } else {
            (!life && !mana).then(|| num("duration") * scale(dur_inc))
        };
    let used = num("chargesUsed") * scale(used_inc);
    if let Some(duration) = duration
        && used > 0.0
        && duration > 0.0
    {
        // The charges come every 3 seconds, those for empty slots every 5.
        let minimum =
            (duration - duration % 3.0) * generated + (duration - duration % 5.0) * per_empty;
        let min_percent = (minimum / used * 100.0).min(100.0);
        if min_percent < 100.0 && free < 100.0 {
            let average = (generated + per_empty) * duration;
            let average_used = used * (100.0 - free) / 100.0;
            let percent = (average / average_used * 100.0).min(100.0);
            stats.push(format!(
                "^8Flask uptime: ^7{}%^8 average, ^7{}%^8 minimum",
                int(percent),
                int(min_percent)
            ));
        } else {
            stats.push("^8Flask uptime: ^7100%^8".into());
        }
    }
    headed("^7Effective flask stats:", stats)
}

/// The lines for a tincture, headed "Effective tincture stats:".
pub(crate) fn tincture_stats(env: &Env<'_>, item: &ParsedItem, base: &RawItemBase) -> Vec<String> {
    let Some(tincture) = &base.tincture else { return Vec::new() };
    let empty = BTreeMap::new();
    let data = item.mods.as_ref().and_then(|m| m.tincture_data.as_ref()).unwrap_or(&empty);
    let num = |key: &str| data_num(data, key);
    let q = Q::player(env);
    let cfg = player_cfg();
    let sum = |ty: ModType, name: &str| q.sum_cfg(ty, &cfg, &[name]);
    let mut effect_inc = sum(ModType::Inc, "TinctureEffect");
    if item.rarity == "MAGIC" {
        effect_inc += sum(ModType::Inc, "MagicTinctureEffect");
    }
    let mut stats = Vec::new();
    let effect_mod = (1.0 + (num("effectInc") + effect_inc) / 100.0)
        * (1.0 + item.quality.unwrap_or(0.0) / 100.0);
    if effect_mod != 1.0 {
        let percent = c_format("+d", effect_mod * 100.0 - 100.0);
        stats.push(format!("^8Tincture effect modifier: ^7{percent}%"));
    }
    let burn = num("manaBurn")
        / (1.0 + sum(ModType::Inc, "TinctureManaBurnRate") / 100.0)
        / (1.0 + sum(ModType::More, "TinctureManaBurnRate") / 100.0);
    stats.push(format!("^8Mana Burn Inflicted Every Second: ^7{:.2}", 1.0 / burn));
    let no_burn = q.sum(ModType::Base, &["TincturesNotInflictManaBurn"]).min(100.0);
    if no_burn != 0.0 {
        stats.push(format!("^8Chance to not inflict Mana Burn: ^7{}%", int(no_burn)));
    }
    let cooldown_inc = sum(ModType::Inc, "TinctureCooldownRecovery") + num("cooldownInc");
    let cooldown = tincture.cooldown.unwrap_or(0.0) / (1.0 + cooldown_inc / 100.0);
    stats.push(format!("^8Tincture Cooldown when deactivated: ^7{cooldown:.2}^8 seconds"));
    headed("^7Effective tincture stats:", stats)
}

/// The header and the lines, or nothing without lines.
fn headed(header: &str, mut stats: Vec<String>) -> Vec<String> {
    if !stats.is_empty() {
        stats.insert(0, header.into());
    }
    stats
}

/// "Life recovered: 1200 (400 instantly, plus 800 over 3.00s)".
fn both_line(what: &str, inst: f64, grad: f64, duration: f64) -> String {
    format!(
        "^8{what} recovered: ^7{} ^8(^7{}^8 instantly, plus ^7{} ^8over^7 {duration:.2}s^8)",
        int(inst + grad),
        int(inst),
        int(grad)
    )
}

/// "Life recovered: 800 over 3.00s".
fn over_line(what: &str, grad: f64, duration: f64) -> String {
    format!("^8{what} recovered: ^7{} ^8over ^7{duration:.2}s", int(grad))
}

/// The line for a flask's life or mana recovery (instant, gradual), when it differs from the
/// flask's own (total, duration) or is partly instant. A flask that recovers everything at
/// once gets duration 0.
fn recovery_line(
    stats: &mut Vec<String>,
    what: &str,
    (inst, grad): (f64, f64),
    duration: &mut f64,
    (own_total, own_duration): (f64, f64),
) {
    if inst > 0.0 && grad > 0.0 {
        stats.push(both_line(what, inst, grad, *duration));
    } else if inst + grad != own_total || (inst == 0.0 && *duration != own_duration) {
        if inst > 0.0 {
            *duration = 0.0;
            stats.push(format!("^8{what} recovered: ^7{} ^8instantly", int(inst)));
        } else if grad > 0.0 {
            stats.push(over_line(what, grad, *duration));
        }
    }
}
