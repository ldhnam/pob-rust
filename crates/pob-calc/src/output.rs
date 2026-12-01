//! The last step of PoB's `calcs.buildOutput` (`Calcs.lua`), after `perform`: the full DPS of
//! the skills marked for it, and values the passive tree shows (extra points, increased life,
//! mana and defences from the tree).

use pob_mods::ModCfg;
use pob_types::ModType;

use crate::env::Env;
use crate::tools::{Q, names};

/// The outputs `calcs.buildOutput` adds in `MAIN` mode once `perform` has run.
pub fn build_output(env: &mut Env<'_>) {
    // TODO: PoB's `calcs.calcFullDPS` adds up the socket groups marked "include in full DPS"
    // (T6.3). A build without socket groups has none, so both are 0.
    env.player.set("FullDPS", 0.0);
    env.player.set("FullDotDPS", 0.0);
    // TODO: cost warnings, which calculate every active skill (T6.3).
    let player = Q::player(env);
    let extra_points = player.sum(ModType::Base, &["ExtraPoints"]);
    // Increased stats from the passive tree only.
    let tree = ModCfg { source: Some("Tree".into()), ..ModCfg::default() };
    let inc = |list: &[&str]| player.q().sum(ModType::Inc, Some(&tree), &names(list));
    let values = [
        ("ExtraPoints", extra_points),
        ("Spec:LifeInc", inc(&["Life"])),
        ("Spec:ManaInc", inc(&["Mana"])),
        ("Spec:ArmourInc", inc(&["Armour", "ArmourAndEvasion"])),
        ("Spec:EvasionInc", inc(&["Evasion", "ArmourAndEvasion"])),
        ("Spec:EnergyShieldInc", inc(&["EnergyShield"])),
    ];
    for (k, v) in values {
        env.player.set(k, v);
    }
}
