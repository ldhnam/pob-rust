//! `EvalMod`: decides whether a mod applies right now, and by how much.
//!
//! A *mod* (modifier) is one effect, like "+10 to Strength". Its *tags* add conditions ("while
//! on Low Life") and scalings ("per Power Charge"). [`ModQuery::eval_mod`] checks each tag
//! against the query's config ([`ModCfg`]), conditions, multipliers, stats and actors, scales
//! the value, and applies global limits. It is a tag-by-tag port of Path of Building's
//! `ModStore:EvalMod`; comments point out PoB oddities we keep on purpose.

use pob_types::{KeywordFlags, ModFlags, StatKey, Var};

use crate::actor::get_actor;
use crate::query::{GlobalLimits, ModQuery};
use crate::tag::{Sockets, SocketsName};
use crate::{Actor, ActorRef, GemInfo, ListValue, Mod, ModCfg, ModValue, Tag};

/// Applies `f` to the number a scaling tag changes.
///
/// That is the value itself, or for a `LIST` value the nested mod's value or the keyed data's
/// value. Other shapes are left alone (PoB would fail on them, but no data does this).
/// `impl FnOnce(f64) -> f64` accepts any closure that is called at most once.
fn scale(value: &mut ModValue, f: impl FnOnce(f64) -> f64) {
    match value {
        ModValue::Number(n) => *n = f(*n),
        ModValue::List(l) => match &mut **l {
            ListValue::Mod(p) => {
                if let ModValue::Number(n) = &mut p.inner.value {
                    *n = f(*n);
                }
            }
            ListValue::Data(d) => {
                if let Some(crate::DataValue::Number(n)) = &mut d.value {
                    *n = f(*n);
                }
            }
            _ => {}
        },
        ModValue::Bool(_) => {}
    }
}

/// True if `gem` is of type `ty`, like PoB's `calcLib.gemIsType` without the transfigured lookup.
///
/// `ty` is a lower-case type such as `"aoe"`, `"active skill"` or a gem name. `SocketedIn` tags
/// call it this way; [`GemLookup::gem_is_type`](crate::GemLookup::gem_is_type) adds the rest.
pub fn gem_is_type(gem: &GemInfo, ty: &str) -> bool {
    let has = |t: &str| gem.tags.iter().any(|g| g == t);
    let name = gem.name.to_lowercase();
    let active = matches!(ty, "active skill" | "grants_active_skill" | "skill");
    ty == "all"
        || (ty == "elemental" && (has("fire") || has("cold") || has("lightning")))
        || (ty == "aoe" && has("area"))
        || (ty == "trap or mine" && (has("trap") || has("mine")))
        || (active && has("grants_active_skill") && !has("support"))
        || (ty == "non-vaal" && !has("vaal"))
        || (ty == "non-exceptional" && !has("exceptional"))
        || ty == name
        || ty == name.strip_prefix("vaal ").unwrap_or(&name)
        || (!active && has(ty))
}

/// Normalises an `ItemCondition` slot name the way PoB does, e.g. `"body armour"` becomes
/// `"Body Armour"`.
///
/// Lower-case it, capitalise each letter that starts a run of letters and digits, then trim.
fn title_slot(slot: &str) -> String {
    let lower = slot.to_lowercase();
    let mut out = String::with_capacity(lower.len());
    let mut chars = lower.chars().peekable();
    while let Some(c) = chars.next() {
        if c.is_ascii_lowercase() {
            out.push(c.to_ascii_uppercase());
            while let Some(&n) = chars.peek() {
                if n.is_ascii_alphanumeric() {
                    out.push(n);
                    chars.next();
                } else {
                    break;
                }
            }
        } else {
            out.push(c);
        }
    }
    out.trim().to_string()
}

// `'a` is how long the stores and actor that this query borrows stay alive. Actors returned
// from here can live that long too, not just as long as `&self`.
impl<'a> ModQuery<'a> {
    /// Reads multiplier `var` from `target` (this store or another actor's).
    /// Missing `var` gives 0.
    fn mult_of(target: &ModQuery, var: Option<Var>, cfg: Option<&ModCfg>) -> f64 {
        // PoB would fail on a missing variable; no data omits it.
        var.map_or(0.0, |v| target.get_multiplier(v, cfg, false))
    }

    /// Reads `var`, or sums the multipliers in `list` when the tag has a list instead.
    fn sum_mults(
        target: &ModQuery,
        var: Option<Var>,
        list: &Option<Vec<Var>>,
        cfg: Option<&ModCfg>,
    ) -> f64 {
        match list {
            Some(vars) => vars.iter().map(|v| target.get_multiplier(*v, cfg, false)).sum(),
            None => Self::mult_of(target, var, cfg),
        }
    }

    /// Reads `stat`, or sums the stats in `list` when the tag has a list instead.
    fn sum_stats(
        target: &ModQuery,
        stat: Option<StatKey>,
        list: &Option<Vec<StatKey>>,
        cfg: Option<&ModCfg>,
    ) -> f64 {
        match list {
            Some(stats) => stats.iter().map(|s| target.get_stat(*s, cfg)).sum(),
            None => stat.map_or(0.0, |s| target.get_stat(s, cfg)),
        }
    }

    /// The actor a tag names, found from this query's actor (see [`get_actor`]).
    fn tag_actor(&self, which: ActorRef) -> Option<&'a dyn Actor> {
        self.actor().and_then(|a| get_actor(a, which))
    }

    /// Evaluates a mod's tags.
    ///
    /// Returns `None` when a tag doesn't match (the mod doesn't apply). Otherwise returns the
    /// value after every scaling tag and, when `global_limits` is given, after the global caps.
    /// Most tags that name an actor return `None` (via `?`) if that actor doesn't exist.
    pub fn eval_mod(
        &self,
        m: &Mod,
        cfg: Option<&ModCfg>,
        global_limits: Option<&mut GlobalLimits>,
    ) -> Option<ModValue> {
        let mut value = m.value.clone();
        for tag in &m.tags {
            match tag {
                Tag::Multiplier {
                    var,
                    var_list,
                    actor,
                    div,
                    div_var,
                    base,
                    limit,
                    limit_var,
                    limit_stat,
                    limit_actor,
                    limit_total,
                    limit_neg_total,
                    invert,
                    no_floor,
                    ..
                } => {
                    // Declaring `limit_actor_q` outside the `match` lets it outlive the match,
                    // so `limit_target` can borrow it. The same pattern repeats below.
                    let limit_actor_q;
                    let limit_target: &ModQuery = match limit_actor {
                        Some(a) => {
                            limit_actor_q = self.tag_actor(*a)?.mod_query();
                            &limit_actor_q
                        }
                        None => self,
                    };
                    let actor_q;
                    let target: &ModQuery = match actor {
                        Some(a) => {
                            actor_q = self.tag_actor(*a)?.mod_query();
                            &actor_q
                        }
                        None => self,
                    };
                    let base_mult = Self::sum_mults(target, *var, var_list, cfg);
                    // `divVar` wins over `div`. (PoB writes it into the tag itself; the result
                    // is the same each time.)
                    let div = match div_var {
                        Some(v) => Some(self.get_multiplier(*v, cfg, false)),
                        None => *div,
                    }
                    .unwrap_or(1.0);
                    // Round down, with a small nudge so 2.9999 from float error still gives 3.
                    let mut mult = if *no_floor {
                        base_mult / div
                    } else {
                        (base_mult / div + 0.0001).floor()
                    };
                    let (mut cap_total, mut cap_neg_total) = (None, None);
                    let lim = limit
                        .or_else(|| limit_var.map(|v| limit_target.get_multiplier(v, cfg, false)))
                        .or_else(|| limit_stat.map(|s| limit_target.get_stat(s, cfg)));
                    if let Some(lim) = lim {
                        if *limit_total {
                            cap_total = Some(lim);
                        } else if *limit_neg_total {
                            cap_neg_total = Some(lim);
                        } else {
                            mult = mult.min(lim);
                        }
                    }
                    if *invert && mult != 0.0 {
                        mult = 1.0 / mult;
                    }
                    let add = base.unwrap_or(0.0);
                    scale(&mut value, |v| {
                        let mut v = v * mult + add;
                        if let Some(c) = cap_total {
                            v = v.min(c);
                        }
                        if let Some(c) = cap_neg_total {
                            v = v.max(c);
                        }
                        v
                    });
                }
                Tag::MultiplierThreshold {
                    var,
                    var_list,
                    actor,
                    threshold,
                    threshold_var,
                    threshold_actor,
                    upper,
                    equals,
                } => {
                    let threshold_q;
                    let threshold_target: Option<&ModQuery> = match threshold_actor {
                        Some(a) => {
                            threshold_q = self.tag_actor(*a)?.mod_query();
                            Some(&threshold_q)
                        }
                        None => None,
                    };
                    let actor_q;
                    let target: &ModQuery = match actor {
                        Some(a) => {
                            actor_q = self.tag_actor(*a)?.mod_query();
                            &actor_q
                        }
                        None => self,
                    };
                    let mult = Self::sum_mults(target, *var, var_list, cfg);
                    let threshold = threshold.unwrap_or_else(|| {
                        Self::mult_of(threshold_target.unwrap_or(target), *threshold_var, cfg)
                    });
                    if (*upper && mult > threshold)
                        || (*equals && mult != threshold)
                        || (!*upper && mult < threshold)
                    {
                        return None;
                    }
                }
                Tag::PerStat {
                    stat,
                    stat_list,
                    actor,
                    div,
                    div_var,
                    base,
                    limit,
                    limit_var,
                    limit_total,
                    ..
                } => {
                    // An actor that can't be found (e.g. `parent` on the player) falls back to
                    // this store instead of failing the tag.
                    let actor_q = actor.and_then(|a| self.tag_actor(a)).map(|a| a.mod_query());
                    let target = actor_q.as_ref().unwrap_or(self);
                    let base_stat = Self::sum_stats(target, *stat, stat_list, cfg);
                    let div = match div_var {
                        Some(v) => Some(self.get_multiplier(*v, cfg, false)),
                        None => *div,
                    }
                    .unwrap_or(1.0);
                    let mut mult = (base_stat / div + 0.0001).floor();
                    let mut cap_total = None;
                    if let Some(lim) =
                        limit.or_else(|| limit_var.map(|v| self.get_multiplier(v, cfg, false)))
                    {
                        if *limit_total {
                            cap_total = Some(lim);
                        } else {
                            mult = mult.min(lim);
                        }
                    }
                    let add = base.unwrap_or(0.0);
                    scale(&mut value, |v| {
                        let v = v * mult + add;
                        cap_total.map_or(v, |c| v.min(c))
                    });
                }
                Tag::PercentStat {
                    stat,
                    stat_list,
                    actor,
                    percent,
                    percent_var,
                    base,
                    floor,
                    limit,
                    limit_var,
                    limit_total,
                } => {
                    let actor_q = actor.and_then(|a| self.tag_actor(a)).map(|a| a.mod_query());
                    let target = actor_q.as_ref().unwrap_or(self);
                    let base_stat = Self::sum_stats(target, *stat, stat_list, cfg);
                    let percent =
                        percent.or_else(|| percent_var.map(|v| self.get_multiplier(v, cfg, false)));
                    let mut mult = base_stat * percent.map_or(1.0, |p| p / 100.0);
                    if *floor {
                        mult = mult.floor();
                    }
                    let mut cap_total = None;
                    if let Some(lim) =
                        limit.or_else(|| limit_var.map(|v| self.get_multiplier(v, cfg, false)))
                    {
                        if *limit_total {
                            cap_total = Some(lim);
                        } else {
                            mult = mult.min(lim);
                        }
                    }
                    let add = base.unwrap_or(0.0);
                    scale(&mut value, |v| {
                        let v = (v * mult + add).ceil();
                        cap_total.map_or(v, |c| v.min(c))
                    });
                }
                Tag::StatThreshold {
                    stat,
                    stat_list,
                    threshold,
                    threshold_stat,
                    threshold_percent,
                    threshold_percent_var,
                    upper,
                } => {
                    // With `statList`, PoB's loop variable shadows the total and the sum fails
                    // at runtime (see docs/upstream-quirks.md, Q14). No data uses it, so we
                    // keep the total at 0.
                    let value_stat = if stat_list.is_some() {
                        0.0
                    } else {
                        stat.map_or(0.0, |s| self.get_stat(s, cfg))
                    };
                    let mut threshold = threshold
                        .unwrap_or_else(|| threshold_stat.map_or(0.0, |s| self.get_stat(s, cfg)));
                    if threshold_percent.is_some() || threshold_percent_var.is_some() {
                        let tp = threshold_percent.or_else(|| {
                            threshold_percent_var.map(|v| self.get_multiplier(v, cfg, false))
                        });
                        threshold *= tp.map_or(1.0, |p| p / 100.0);
                    }
                    if (*upper && value_stat > threshold) || (!*upper && value_stat < threshold) {
                        return None;
                    }
                }
                Tag::DistanceRamp { ramp } => {
                    // No distance in the config means the mod doesn't apply.
                    let dist = cfg.and_then(|c| c.skill_dist)?;
                    let point = |i: usize| {
                        (
                            ramp[i].first().copied().unwrap_or(0.0),
                            ramp[i].get(1).copied().unwrap_or(0.0),
                        )
                    };
                    // Clamp to the end points, else interpolate linearly between the two
                    // points around `dist`.
                    let (first, last) = (point(0), point(ramp.len() - 1));
                    let factor = if dist <= first.0 {
                        Some(first.1)
                    } else if dist >= last.0 {
                        Some(last.1)
                    } else {
                        (0..ramp.len() - 1).find_map(|i| {
                            let (d0, m0) = point(i);
                            let (d1, m1) = point(i + 1);
                            (dist <= d1).then(|| m0 + (m1 - m0) * (dist - d0) / (d1 - d0))
                        })
                    };
                    if let Some(f) = factor {
                        scale(&mut value, |v| v * f);
                    }
                }
                Tag::MeleeProximity { ramp } => {
                    let dist = cfg.and_then(|c| c.skill_dist)?;
                    let max = ramp.first().copied().unwrap_or(0.0);
                    // PoB leaves distances strictly between 15 and 16 (and 39 and 40)
                    // unchanged, so we do too.
                    if dist <= 15.0 {
                        scale(&mut value, |v| v * max);
                    } else if (16.0..=39.0).contains(&dist) {
                        scale(&mut value, |v| v * (max - (max / 25.0) * (dist - 15.0)));
                    } else if dist >= 40.0 {
                        scale(&mut value, |_| 0.0);
                    }
                }
                Tag::Limit { limit, limit_var } => {
                    let lim = limit.unwrap_or_else(|| Self::mult_of(self, *limit_var, cfg));
                    scale(&mut value, |v| v.min(lim));
                }
                Tag::Condition { var, var_list, neg, .. } => {
                    let skill_cond = |v: Var| {
                        cfg.is_some_and(|c| c.skill_cond.get(&v).copied().unwrap_or(false))
                    };
                    let added = |v: Var| self.actor().and_then(|a| a.all_one_hand_added(v));
                    let mut matched = false;
                    match var_list {
                        Some(vars) => {
                            for v in vars {
                                if let (true, Some(a)) = (*neg, added(*v)) {
                                    // Varunastra counts as every one-handed weapon and adds
                                    // those conditions, which would wrongly fail a negated
                                    // tag. If Varunastra added this one (`true`), skip it;
                                    // otherwise (`false`) the tag fails.
                                    if !a {
                                        return None;
                                    }
                                } else if self.get_condition(*v, cfg, false) || skill_cond(*v) {
                                    matched = true;
                                    break;
                                }
                            }
                        }
                        None => {
                            let v = (*var)?;
                            if let (true, Some(a)) = (*neg, added(v)) {
                                if !a {
                                    return None;
                                }
                            } else {
                                matched = self.get_condition(v, cfg, false) || skill_cond(v);
                            }
                        }
                    }
                    if *neg {
                        matched = !matched;
                    }
                    if !matched {
                        return None;
                    }
                }
                Tag::ActorCondition { actor, var, var_list, neg } => {
                    // With no variable (or no such actor), the tag instead checks whether the
                    // query's `cfg.actor` names this actor.
                    let actor_q;
                    let target: Option<&ModQuery> = match actor {
                        Some(a) => match self.tag_actor(*a) {
                            Some(found) => {
                                actor_q = found.mod_query();
                                Some(&actor_q)
                            }
                            None => None,
                        },
                        None => Some(self),
                    };
                    let mut matched = false;
                    match target {
                        Some(t) if var.is_some() || var_list.is_some() => {
                            matched = match var_list {
                                Some(vars) => vars.iter().any(|v| t.get_condition(*v, cfg, false)),
                                None => var.is_some_and(|v| t.get_condition(v, cfg, false)),
                            };
                        }
                        _ => {
                            if let (Some(a), Some(c)) = (actor, cfg) {
                                matched = c.actor.as_deref() == Some(actor_name(*a));
                            }
                        }
                    }
                    if *neg {
                        matched = !matched;
                    }
                    if !matched {
                        return None;
                    }
                }
                Tag::ItemCondition {
                    item_slot,
                    search_cond,
                    rarity_cond,
                    name_cond,
                    corrupted_cond,
                    shaper_cond,
                    elder_cond,
                    all_slots,
                    both_slots,
                    exclude_self,
                    neg,
                } => {
                    if !self.item_condition(
                        cfg,
                        item_slot.as_deref().unwrap_or(""),
                        search_cond.as_deref(),
                        rarity_cond.as_deref(),
                        name_cond.as_deref(),
                        *corrupted_cond,
                        *shaper_cond,
                        *elder_cond,
                        *all_slots,
                        *both_slots,
                        *exclude_self,
                        *neg,
                    ) {
                        return None;
                    }
                }
                Tag::SocketedIn { slot_name, keyword, socket_color, sockets, neg } => {
                    let c = cfg?;
                    // Each check must be true (or all false with `neg`). PoB also bails out
                    // when the tag has no slot, keyword or colour; our tag always has a slot.
                    let mut checks: Vec<bool> =
                        vec![c.slot_name.as_deref() == Some(slot_name.as_str())];
                    let all = matches!(sockets, Some(Sockets::Named(SocketsName::All)));
                    if let Some(k) = keyword {
                        checks.push(c.skill_gem.as_ref().is_some_and(|g| gem_is_type(g, k)));
                    } else if socket_color.is_some() && !all {
                        checks.push(socket_color.as_deref() == c.socket_color.as_deref());
                    }
                    if let Some(sockets) = sockets {
                        let count = match socket_color.as_deref() {
                            Some("R") => c.strength_gems,
                            Some("G") => c.dexterity_gems,
                            Some("B") => c.intelligence_gems,
                            _ => None,
                        }
                        .unwrap_or(0.0);
                        match sockets {
                            Sockets::Named(SocketsName::All) => {
                                let total = c.intelligence_gems.unwrap_or(0.0)
                                    + c.dexterity_gems.unwrap_or(0.0)
                                    + c.strength_gems.unwrap_or(0.0);
                                checks.push(total == count && total > 0.0);
                            }
                            Sockets::List(list) => {
                                let n = c.socket_num?;
                                checks.push(list.contains(&n));
                            }
                            Sockets::Count(n) => checks.push(count < *n),
                        }
                    }
                    if checks.iter().any(|v| v == neg) {
                        return None;
                    }
                }
                Tag::SkillName {
                    skill_name,
                    skill_name_list,
                    include_transfigured,
                    summon_skill,
                    neg,
                    ..
                } => {
                    let mut matched = if *include_transfigured {
                        let id =
                            |name: &str| self.gems().and_then(|g| g.game_id_for_name(name, true));
                        let wanted = if *summon_skill {
                            cfg.and_then(|c| c.summon_skill_name.as_deref()).and_then(id)
                        } else {
                            cfg.and_then(|c| c.skill_name.as_deref()).and_then(id)
                        }
                        .unwrap_or_default();
                        match skill_name_list {
                            Some(names) => names.iter().any(|n| id(n).is_some_and(|i| i == wanted)),
                            None => skill_name.as_deref().and_then(id).is_some_and(|i| i == wanted),
                        }
                    } else {
                        let wanted = if *summon_skill {
                            cfg.and_then(|c| c.summon_skill_name.clone())
                        } else {
                            cfg.and_then(|c| c.skill_name.clone())
                        }
                        .unwrap_or_default()
                        .to_lowercase();
                        match skill_name_list {
                            Some(names) => names.iter().any(|n| n.to_lowercase() == wanted),
                            None => skill_name.as_ref().is_some_and(|n| n.to_lowercase() == wanted),
                        }
                    };
                    if *neg {
                        matched = !matched;
                    }
                    if !matched {
                        return None;
                    }
                }
                Tag::SkillId { skill_id } => {
                    if cfg.and_then(|c| c.skill_id.as_deref()) != Some(skill_id.as_str()) {
                        return None;
                    }
                }
                Tag::SkillPart { skill_part, skill_part_list, neg } => {
                    let c = cfg?;
                    let mut matched = match skill_part_list {
                        Some(parts) => parts.iter().any(|p| Some(*p) == c.skill_part),
                        // As in Lua, a missing part on both sides counts as equal.
                        None => *skill_part == c.skill_part,
                    };
                    if *neg {
                        matched = !matched;
                    }
                    if !matched {
                        return None;
                    }
                }
                Tag::SkillType { skill_type, skill_type_list, neg } => {
                    let types = cfg.and_then(|c| c.skill_types.as_ref());
                    let has = |t: &pob_types::SkillType| types.is_some_and(|s| s.contains(*t));
                    let mut matched = match skill_type_list {
                        Some(list) => list.iter().any(has),
                        None => skill_type.as_ref().is_some_and(has),
                    };
                    if *neg {
                        matched = !matched;
                    }
                    if !matched {
                        return None;
                    }
                }
                Tag::BaseFlag { base_flag, neg } => {
                    let flags = cfg.and_then(|c| c.base_flags.as_ref());
                    let mut matched = flags.is_some_and(|f| f.iter().any(|x| x == base_flag));
                    if *neg {
                        matched = !matched;
                    }
                    if !matched {
                        return None;
                    }
                }
                Tag::SlotName { slot_name, slot_name_list, neg } => {
                    let c = cfg?;
                    let mut matched = match slot_name_list {
                        Some(slots) => {
                            slots.iter().any(|s| Some(s.as_str()) == c.slot_name.as_deref())
                        }
                        None => slot_name.as_deref() == c.slot_name.as_deref(),
                    };
                    if *neg {
                        matched = !matched;
                    }
                    if !matched {
                        return None;
                    }
                }
                Tag::ModFlagOr { mod_flags } => {
                    if !cfg.map_or(ModFlags::empty(), |c| c.flags).intersects(*mod_flags) {
                        return None;
                    }
                }
                Tag::KeywordFlagAnd { keyword_flags } => {
                    if !cfg
                        .map_or(KeywordFlags::empty(), |c| c.keyword_flags)
                        .contains(*keyword_flags)
                    {
                        return None;
                    }
                }
                Tag::MonsterTag { monster_tag, monster_tag_list, neg, .. } => {
                    let tags = self.actor().and_then(|a| a.monster_tags())?;
                    let mut matched = tags.iter().any(|t| {
                        let t = t.to_lowercase();
                        match monster_tag_list {
                            Some(list) => list.iter().any(|n| n.to_lowercase() == t),
                            None => monster_tag.as_ref().is_some_and(|n| n.to_lowercase() == t),
                        }
                    });
                    if *neg {
                        matched = !matched;
                    }
                    if !matched {
                        return None;
                    }
                }
                // These tags are read elsewhere (item, jewel and buff processing), not here.
                Tag::Global {}
                | Tag::GlobalEffect { .. }
                | Tag::SlotNumber { .. }
                | Tag::InSlot { .. }
                | Tag::DisablesItem { .. }
                | Tag::IgnoreCond {}
                | Tag::Skill { .. } => {}
            }
        }

        // Global limits: a running total per key across all mods of one query, so the sum of
        // those mods never passes the cap. `let ... else` binds the fields when the tag has
        // both a cap and a key, and skips the tag otherwise.
        if let Some(limits) = global_limits {
            for tag in &m.tags {
                let (Tag::Multiplier {
                    global_limit: Some(cap), global_limit_key: Some(key), ..
                }
                | Tag::PerStat { global_limit: Some(cap), global_limit_key: Some(key), .. }
                | Tag::MonsterTag {
                    global_limit: Some(cap), global_limit_key: Some(key), ..
                }) = tag
                else {
                    continue;
                };
                let used = limits.entry(key.clone()).or_insert(0.0);
                let mut v = value.as_number().unwrap_or(0.0);
                if *used + v > *cap {
                    v = *cap - *used;
                }
                *used += v;
                value = ModValue::Number(v);
            }
        }
        Some(value)
    }

    /// Checks an `ItemCondition` tag against the actor's equipped items.
    ///
    /// Collects the items to look at (one slot, both slots, or all slots), runs each requested
    /// check on each item, and passes if no check disagrees with `neg`. With no items, it
    /// passes only when negated. Kalandra's Touch copies the other ring, so it is swapped
    /// for that ring.
    #[allow(clippy::too_many_arguments)]
    fn item_condition(
        &self,
        cfg: Option<&ModCfg>,
        item_slot: &str,
        search_cond: Option<&str>,
        rarity_cond: Option<&str>,
        name_cond: Option<&str>,
        corrupted_cond: Option<bool>,
        shaper_cond: Option<bool>,
        elder_cond: Option<bool>,
        all_slots: bool,
        both_slots: bool,
        exclude_self: bool,
        neg: bool,
    ) -> bool {
        let slot = title_slot(item_slot);
        let cfg_item = cfg.and_then(|c| c.item.as_deref());
        let kalandra = |i: &dyn crate::ItemView| i.name().contains("Kalandra's Touch");
        let mut items: Vec<(String, &dyn crate::ItemView)> = Vec::new();
        if let Some(actor) = self.actor() {
            if all_slots {
                items = actor.items();
            } else if actor.has_item_list() {
                if both_slots {
                    let (s1, s2) = (format!("{slot} 1"), format!("{slot} 2"));
                    let mut i1 = actor.item(&s1);
                    let mut i2 = actor.item(&s2);
                    if i1.is_some_and(kalandra) {
                        i1 = i2;
                    }
                    if i2.is_some_and(kalandra) {
                        i2 = i1;
                    }
                    if let (Some(a), Some(b)) = (i1, i2) {
                        items = vec![(s1, a), (s2, b)];
                    }
                } else {
                    let mut item = actor.item(&slot).or(cfg_item);
                    if item.is_some_and(kalandra) {
                        let swapped = match slot.chars().last() {
                            Some('1') => format!("{}2", &slot[..slot.len() - 1]),
                            Some('2') => format!("{}1", &slot[..slot.len() - 1]),
                            _ => slot.clone(),
                        };
                        item = actor.item(&swapped);
                    }
                    if let Some(i) = item.or(cfg_item) {
                        items = vec![(slot.clone(), i)];
                    }
                }
            }
        }
        let mut matches = Vec::new();
        if let Some(search) = search_cond {
            let search = search.to_lowercase();
            for (s, item) in &items {
                let not_jewel = item.item_type() != "Jewel" && item.item_type() != "Graft";
                if ((!all_slots || not_jewel) && *s != slot) || !exclude_self {
                    matches.push(item.find_modifier_substring(&search, &s.to_lowercase()));
                }
            }
        }
        if let Some(r) = rarity_cond {
            matches.extend(items.iter().map(|(_, i)| i.rarity() == r));
        }
        // These are only checked when set to true, as in PoB (`false` means "don't check").
        if corrupted_cond == Some(true) {
            matches.extend(items.iter().map(|(_, i)| i.corrupted()));
        }
        if shaper_cond == Some(true) {
            matches.extend(items.iter().map(|(_, i)| i.shaper()));
        }
        if elder_cond == Some(true) {
            matches.extend(items.iter().map(|(_, i)| i.elder()));
        }
        if let Some(n) = name_cond {
            let n = n.to_lowercase();
            matches.extend(items.iter().map(|(_, i)| i.name().to_lowercase() == n));
        }
        let matched = !matches.contains(&neg);
        matched && (!items.is_empty() || neg)
    }
}

/// The tag spelling of an actor, e.g. `"enemy"`.
fn actor_name(a: ActorRef) -> &'static str {
    match a {
        ActorRef::Player => "player",
        ActorRef::Minion => "minion",
        ActorRef::Enemy => "enemy",
        ActorRef::Parent => "parent",
        ActorRef::PartyMembers => "partyMembers",
    }
}
