//! Milestone 32 lane A: the retail veterancy and weapon ballistics zero-drift gate across
//! the five armies (patch 4.0.24336.0 `AttribArchive.sga`), Vet 1-5 modifiers in play, and
//! the crater floor height.
//!
//! The live tests skip when no CoH2 install is found. The `#[ignore]` ones are audit tools:
//! `cargo test -p poz2-sim report_live_drifts -- --ignored --nocapture` prints every drift.
use poz2_map::portable_math::PortableMath;
use crate::*;
use poz2_rgd::{RgdFile, RgdTable, RgdValue};

fn live_vfs() -> Option<poz2_vfs::Vfs> {
    let dir = poz2_vfs::discover_coh2_install(None).ok()?;
    poz2_vfs::Vfs::mount(&dir, "english").ok()
}

fn walk_mods(t: &RgdTable, ctx: &str, out: &mut std::collections::BTreeMap<String, u32>) {
    if let Some(r) = t.get("$REF").and_then(RgdValue::as_str) {
        if let Some(m) = r.strip_prefix("modifiers\\") {
            let usage = t
                .get("usage_type")
                .and_then(RgdValue::as_str)
                .unwrap_or("?");
            let app = t
                .get("application_type")
                .and_then(RgdValue::as_str)
                .unwrap_or("?");
            let tgt = t
                .get("target_type_name")
                .and_then(RgdValue::as_str)
                .unwrap_or("");
            let tgt = if tgt.is_empty() {
                ""
            } else if tgt.starts_with("hardpoint") {
                "hardpoint"
            } else {
                "other"
            };
            *out.entry(format!("{m} {usage} {app} {tgt} [{ctx}]"))
                .or_default() += 1;
            return;
        }
        if r.starts_with("action\\") && !r.contains("apply_modifiers") {
            *out.entry(format!("ACTION {r} [{ctx}]")).or_default() += 1;
        }
    }
    for e in &t.entries {
        if let Some(s) = e.value.as_table() {
            walk_mods(s, ctx, out);
        }
    }
}

#[test]
#[ignore]
fn census_vet_modifier_kinds() {
    let vfs = live_vfs().expect("install");
    let mut out = std::collections::BTreeMap::new();
    for e in vfs.iter() {
        let p = &e.vfs_path;
        if !p.starts_with("attrib/sbps/races/") || !p.ends_with("_mp.rgd") {
            continue;
        }
        let Some(rgd) = vfs.read(p).ok().and_then(|b| RgdFile::parse(&b).ok()) else {
            continue;
        };
        let Some(v) = rgd
            .root
            .get("squad_veterancy_ext")
            .and_then(RgdValue::as_table)
        else {
            continue;
        };
        let Some(rl) = v.get("race_list").and_then(RgdValue::as_table) else {
            continue;
        };
        for race in &rl.entries {
            let Some(rt) = race.value.as_table() else {
                continue;
            };
            let Some(ri) = rt
                .get_path(&["info", "veterancy_rank_info"])
                .and_then(RgdValue::as_table)
            else {
                continue;
            };
            for rank in ri.get_all("veterancy_rank") {
                let Some(rk) = rank.as_table() else { continue };
                for sect in [
                    "squad_actions",
                    "squad_entity_actions",
                    "leader_actions",
                    "non_leader_actions",
                ] {
                    if let Some(s) = rk.get(sect).and_then(RgdValue::as_table) {
                        walk_mods(s, sect, &mut out);
                    }
                }
            }
        }
    }
    for (k, n) in &out {
        eprintln!("{n:5} {k}");
    }
}

fn dump_mods(t: &RgdTable, depth: usize, chain: &str) {
    if let Some(r) = t.get("$REF").and_then(RgdValue::as_str)
        && let Some(m) = r.strip_prefix("modifiers\\")
    {
        let usage = t
            .get("usage_type")
            .and_then(RgdValue::as_str)
            .unwrap_or("?");
        let tgt = t
            .get("target_type_name")
            .and_then(RgdValue::as_str)
            .unwrap_or("");
        let v = t
            .get("value")
            .and_then(RgdValue::as_f32)
            .unwrap_or(f32::NAN);
        eprintln!(
            "{:w$}{m} {usage} {v:.3} tgt={tgt} via {chain}",
            "",
            w = depth * 2
        );
        return;
    }
    let here = t
        .get("$REF")
        .and_then(RgdValue::as_str)
        .map(|r| r.trim_start_matches("action\\").to_string());
    let chain = match &here {
        Some(h) if !h.contains("apply_modifiers") => format!("{chain}>{h}"),
        _ => chain.to_string(),
    };
    for e in &t.entries {
        if let Some(s) = e.value.as_table() {
            dump_mods(s, depth, &chain);
        }
    }
}

#[test]
#[ignore]
fn dump_vet_tables() {
    let vfs = live_vfs().expect("install");
    let filt = std::env::var("M32_FILTER").unwrap_or_default();
    let mut paths: Vec<_> = vfs
        .iter()
        .map(|e| e.vfs_path.clone())
        .filter(|p| {
            p.starts_with("attrib/sbps/races/")
                && p.ends_with("_mp.rgd")
                && filt.split(',').any(|f| p.contains(f))
        })
        .collect();
    paths.sort();
    for p in paths {
        let Some(rgd) = vfs.read(&p).ok().and_then(|b| RgdFile::parse(&b).ok()) else {
            continue;
        };
        let Some(v) = rgd
            .root
            .get("squad_veterancy_ext")
            .and_then(RgdValue::as_table)
        else {
            continue;
        };
        let Some(rl) = v.get("race_list").and_then(RgdValue::as_table) else {
            continue;
        };
        eprintln!("== {p}");
        for race in &rl.entries {
            let Some(rt) = race.value.as_table() else {
                continue;
            };
            let Some(ri) = rt
                .get_path(&["info", "veterancy_rank_info"])
                .and_then(RgdValue::as_table)
            else {
                continue;
            };
            eprintln!(" race {:08x}", race.key_hash);
            for (i, rank) in ri.get_all("veterancy_rank").enumerate() {
                let Some(rk) = rank.as_table() else { continue };
                eprintln!(
                    "  rank {} xp {:?}",
                    i + 1,
                    rk.get("experience_value").and_then(RgdValue::as_f32)
                );
                for sect in ["squad_actions", "squad_entity_actions"] {
                    if let Some(s) = rk.get(sect).and_then(RgdValue::as_table) {
                        dump_mods(s, 2, sect);
                    }
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------------------
// The audited roster: core and major doctrine squads of all five armies.
// ---------------------------------------------------------------------------------------

/// `(army, retail squad stem)` of every audited squad.
const AUDITED: &[(Faction, &str)] = &[
    (Faction::Soviet, "combat_engineer_squad_mp"),
    (Faction::Soviet, "conscript_squad_mp"),
    (Faction::Soviet, "penal_battalion_mp"),
    (Faction::Soviet, "guards_troops_mp"),
    (Faction::Soviet, "shock_troops_mp"),
    (Faction::Soviet, "m1910_maxim_heavy_machine_gun_squad_mp"),
    (Faction::Soviet, "m1942_zis-3_76mm_at_gun_squad_mp"),
    (Faction::Soviet, "pm-82_41_mortar_squad_mp"),
    (Faction::Soviet, "hm-120_38_mortar_squad_mp"),
    (Faction::Soviet, "sniper_team_mp"),
    (Faction::Soviet, "t-70m_mp"),
    (Faction::Soviet, "t_34_76_squad_mp"),
    (Faction::Soviet, "t_34_85_squad_mp"),
    (Faction::Soviet, "su-76m_mp"),
    (Faction::Soviet, "su-85_mp"),
    (Faction::Soviet, "kv-1_commander_mp"),
    (Faction::Soviet, "kv-8_mp"),
    (Faction::Soviet, "is-2_mp"),
    (Faction::Soviet, "katyusha_bm-13n_squad_mp"),
    (Faction::Wehrmacht, "pioneer_squad_mp"),
    (Faction::Wehrmacht, "grenadier_squad_mp"),
    (Faction::Wehrmacht, "panzer_grenadier_squad_mp"),
    (Faction::Wehrmacht, "mg42_heavy_machine_gun_squad_mp"),
    (Faction::Wehrmacht, "pak40_75mm_at_gun_squad_mp"),
    (Faction::Wehrmacht, "mortar_team_81mm_mp"),
    (Faction::Wehrmacht, "sniper_squad_mp"),
    (Faction::Wehrmacht, "scoutcar_sdkfz222_mp"),
    (Faction::Wehrmacht, "stug_iii_squad_mp"),
    (Faction::Wehrmacht, "panzer_iv_squad_mp"),
    (Faction::Wehrmacht, "ostwind_squad_mp"),
    (Faction::Wehrmacht, "panther_squad_mp"),
    (Faction::Wehrmacht, "brummbar_squad_mp"),
    (Faction::Wehrmacht, "tiger_squad_mp"),
    (Faction::UsForces, "rear_echelon_squad_mp"),
    (Faction::UsForces, "riflemen_squad_mp"),
    (Faction::UsForces, "paratrooper_squad_mp"),
    (Faction::UsForces, "ranger_squad_commander_mp"),
    (Faction::UsForces, "m2hb_50cal_hmg_squad_mp"),
    (Faction::UsForces, "m1_57mm_at_gun_squad_mp"),
    (Faction::UsForces, "m1_81mm_mortar_squad_mp"),
    (Faction::UsForces, "m5a1_stuart_squad_mp"),
    (Faction::UsForces, "m4a3_sherman_squad_mp"),
    (Faction::UsForces, "m4a3e8_sherman_easy_8_squad_mp"),
    (Faction::UsForces, "m36_tank_destroyer_squad_mp"),
    (Faction::UsForces, "m7b1_priest_squad_mp"),
    (Faction::UsForces, "m26_pershing_mp"),
    (Faction::Okw, "assault_pioneer_squad_mp"),
    (Faction::Okw, "volksgrenadier_squad_mp"),
    (Faction::Okw, "obersoldaten_squad_mp"),
    (Faction::Okw, "mg34_heavy_machine_gun_squad_mp"),
    (
        Faction::Okw,
        "raketenwerfer43_88mm_puppchen_antitank_gun_squad_mp",
    ),
    (Faction::Okw, "le_ig_18_inf_support_gun_squad_mp"),
    (Faction::Okw, "kubelwagen_squad_mp"),
    (Faction::Okw, "panzer_ii_luchs_squad_mp"),
    (Faction::Okw, "armored_car_sdkfz_234_squad_mp"),
    (Faction::Okw, "panzer_iv_ausf_j_battle_group_mp"),
    (Faction::Okw, "jagdpanzer_tank_destroyer_squad_mp"),
    (Faction::Okw, "panther_ausf_g_squad_mp"),
    (Faction::Okw, "king_tiger_squad_mp"),
    (Faction::British, "sapper_squad_mp"),
    (Faction::British, "tommy_squad_mp"),
    (Faction::British, "commando_squad_mp"),
    (Faction::British, "british_machine_gun_squad_mp"),
    (Faction::British, "brit_6_pounder_at_gun_squad_mp"),
    (Faction::British, "universal_carrier_squad_mp"),
    (Faction::British, "aec_armoured_car_squad_mp"),
    (Faction::British, "cromwell_mk4_75mm_squad_mp"),
    (Faction::British, "sherman_firefly_squad_mp"),
    (Faction::British, "churchill_default_squad_mp"),
];

pub(crate) struct Live {
    pub(crate) vfs: poz2_vfs::Vfs,
    pub(crate) db: ArmyStatsDb,
    pub(crate) sbps: std::collections::HashMap<String, String>,
    pub(crate) ebps: std::collections::HashMap<String, String>,
    pub(crate) weapons: std::collections::HashMap<String, String>,
}

pub(crate) fn live() -> Option<Live> {
    let vfs = live_vfs()?;
    let db = ArmyStatsDb::load_from_vfs(&vfs);
    let mut sbps = std::collections::HashMap::new();
    let mut ebps = std::collections::HashMap::new();
    let mut weapons = std::collections::HashMap::new();
    for e in vfs.iter() {
        let p = e.vfs_path.as_str();
        let Some(stem) = p.rsplit('/').next().and_then(|f| f.strip_suffix(".rgd")) else {
            continue;
        };
        let map = if p.starts_with("attrib/sbps/") {
            &mut sbps
        } else if p.starts_with("attrib/ebps/") {
            &mut ebps
        } else if p.starts_with("attrib/weapon/") {
            &mut weapons
        } else {
            continue;
        };
        map.entry(stem.to_string()).or_insert_with(|| p.to_string());
    }
    Some(Live {
        vfs,
        db,
        sbps,
        ebps,
        weapons,
    })
}

impl Live {
    pub(crate) fn rgd(&self, path: &str) -> RgdFile {
        RgdFile::parse(&self.vfs.read(path).expect(path)).expect(path)
    }

    /// The blueprint the sim fields for `stem`.
    pub(crate) fn blueprint(&self, stem: &str) -> UnitBlueprintStats {
        self.try_blueprint(stem)
            .unwrap_or_else(|| panic!("{stem}: not fielded"))
    }

    pub(crate) fn try_blueprint(&self, stem: &str) -> Option<UnitBlueprintStats> {
        if stem == "t-70m_mp" {
            return Some(variant_blueprint(&self.db, UnitVariant::T70));
        }
        self.db.retail_unit_blueprint(stem).cloned()
    }

    /// The sbps root and the modeled weapon `(weapon stem, hardpoint)` the loader reads: the
    /// first loadout entity's primary weapon.
    pub(crate) fn primary_weapon(&self, stem: &str) -> (RgdFile, Option<(String, u8)>) {
        let sbps = self.rgd(&self.sbps[stem]);
        let found = self.loadout_weapons(&sbps).into_iter().next();
        (sbps, found)
    }

    /// What the entity's `upgrade_add` spawn upgrades do to its 1-based hardpoints: the
    /// `(hardpoint, weapon)` guns they fit and the hardpoints they clear.
    pub(crate) fn spawn_guns(&self, ebps: &RgdTable) -> (Vec<(usize, String)>, Vec<usize>) {
        fn actions<'a>(t: &'a RgdTable, key: &str, out: &mut Vec<&'a RgdTable>) {
            for v in t.get_all(key).filter_map(RgdValue::as_table) {
                if v.get("hardpoint").is_some() {
                    out.push(v);
                } else {
                    out.extend(v.entries.iter().filter_map(|e| e.value.as_table()));
                }
            }
            for sub in t.entries.iter().filter_map(|e| e.value.as_table()) {
                if sub.get("hardpoint").is_none() {
                    actions(sub, key, out);
                }
            }
        }
        let Some(up) = ebps
            .get_path(&["action_apply_ext", "actions", "upgrade_add", "upgrade"])
            .and_then(RgdValue::as_str)
            .map(|u| format!("/{}.rgd", u.to_ascii_lowercase()))
            .and_then(|u| {
                self.vfs
                    .iter()
                    .find(|e| e.vfs_path.starts_with("attrib/upgrade/") && e.vfs_path.ends_with(&u))
            })
            .map(|e| self.rgd(&e.vfs_path).root)
        else {
            return Default::default();
        };
        let hp =
            |t: &RgdTable| t.get("hardpoint").and_then(RgdValue::as_f32).unwrap_or(1.0) as usize;
        let (mut add, mut remove) = (Vec::new(), Vec::new());
        actions(&up, "add_weapon", &mut add);
        actions(&up, "remove_weapon", &mut remove);
        let mut fitted: Vec<(usize, String)> = add
            .into_iter()
            .filter_map(|t| {
                Some((
                    hp(t),
                    t.get_path(&["weapon", "weapon"])?
                        .as_str()?
                        .to_ascii_lowercase(),
                ))
            })
            .collect();
        fitted.sort();
        fitted.dedup();
        (fitted, remove.into_iter().map(hp).collect())
    }

    /// Every loadout entity's primary weapon, in loadout order.
    pub(crate) fn loadout_weapons(&self, sbps: &RgdFile) -> Vec<(String, u8)> {
        let mut out = Vec::new();
        if let Some(list) = sbps
            .root
            .get_path(&["squad_loadout_ext", "unit_list"])
            .and_then(RgdValue::as_table)
        {
            for e in &list.entries {
                let Some(t) = e.value.as_table() else {
                    continue;
                };
                let Some(ety) = t.get("type").and_then(RgdValue::as_str) else {
                    continue;
                };
                let Some(ep) = self.ebps.get(&ety.to_ascii_lowercase()) else {
                    continue;
                };
                let body = self.rgd(ep).root;
                if let Some((w, hp)) = stats::extract_primary_weapon(&body) {
                    // Milestone 69 (BUG-280): a spawn upgrade's gun replaces the listed one.
                    let fitted = self
                        .spawn_guns(&body)
                        .0
                        .into_iter()
                        .find(|g| g.0 == usize::from(hp));
                    out.push((fitted.map_or(w, |g| g.1), hp));
                }
            }
        }
        out
    }

    /// The retail weapon file the fielded weapon was read from: the loadout weapon whose
    /// `weapon_bag.name` the blueprint carries, else the loader's pick.
    pub(crate) fn fielded_weapon_file(
        &self,
        stem: &str,
        bp: &UnitBlueprintStats,
    ) -> Option<String> {
        let sbps = self.rgd(&self.sbps[stem]);
        let all = self.loadout_weapons(&sbps);
        all.iter()
            .find(|(w, _)| {
                self.weapons.get(&w.to_ascii_lowercase()).is_some_and(|p| {
                    self.rgd(p)
                        .root
                        .get_path(&["weapon_bag", "name"])
                        .and_then(RgdValue::as_str)
                        == Some(bp.weapon.name.as_str())
                })
            })
            .or(all.first())
            .map(|(w, _)| w.clone())
    }
}

/// Raw per-rank `(xp, modifier file -> product)` straight from `squad_veterancy_ext`: an
/// independent reading of the multiplication modifiers on the squad and the modeled
/// weapon's hardpoint, outside any state-gated requirement.
pub(crate) fn raw_vet_ranks(
    sbps: &RgdFile,
    primary_hp: u8,
) -> Vec<(f32, std::collections::BTreeMap<String, f32>)> {
    fn walk(t: &RgdTable, hp: u8, out: &mut std::collections::BTreeMap<String, f32>) {
        let r = t.get("$REF").and_then(RgdValue::as_str).unwrap_or("");
        if let Some(m) = r.strip_prefix("modifiers\\") {
            if t.get("usage_type").and_then(RgdValue::as_str) != Some("multiplication") {
                return;
            }
            let tgt = t
                .get("target_type_name")
                .and_then(RgdValue::as_str)
                .unwrap_or("");
            if let Some(n) = tgt
                .strip_prefix("hardpoint_")
                .and_then(|n| n.parse::<u8>().ok())
                && n != hp
            {
                return;
            }
            let v = t.get("value").and_then(RgdValue::as_f32).unwrap_or(1.0);
            *out.entry(m.trim_end_matches(".lua").to_string())
                .or_insert(1.0) *= v;
            return;
        }
        if r == "action\\requirement_action.lua" {
            let gated = t
                .get("requirement_table")
                .and_then(RgdValue::as_table)
                .is_some_and(|rt| {
                    format!("{rt:?}").contains("required_in_state")
                        || rt.entries.iter().any(|e| {
                            e.value
                                .as_table()
                                .and_then(|x| x.get("$REF"))
                                .and_then(RgdValue::as_str)
                                == Some("requirements\\required_not.lua")
                        })
                });
            if gated {
                return;
            }
        }
        if matches!(
            r,
            "action\\ui_unit_modifier_action.lua" | "action\\add_aura.lua" | "action\\delay.lua"
        ) {
            return;
        }
        for e in &t.entries {
            if let Some(s) = e.value.as_table() {
                walk(s, hp, out);
            }
        }
    }
    let Some(rl) = sbps
        .root
        .get_path(&["squad_veterancy_ext", "race_list"])
        .and_then(RgdValue::as_table)
    else {
        return Vec::new();
    };
    let mut best = Vec::new();
    for race in &rl.entries {
        let Some(ri) = race
            .value
            .as_table()
            .and_then(|r| r.get_path(&["info", "veterancy_rank_info"]))
            .and_then(RgdValue::as_table)
        else {
            continue;
        };
        let mut ranks = Vec::new();
        for rank in ri.get_all("veterancy_rank") {
            let Some(rk) = rank.as_table() else { continue };
            let xp = rk
                .get("experience_value")
                .and_then(RgdValue::as_f32)
                .unwrap_or(0.0);
            let mut mods = std::collections::BTreeMap::new();
            for sect in [
                "squad_actions",
                "squad_entity_actions",
                "leader_actions",
                "non_leader_actions",
            ] {
                if let Some(s) = rk.get(sect).and_then(RgdValue::as_table) {
                    walk(s, primary_hp, &mut mods);
                }
            }
            ranks.push((xp, mods));
        }
        if ranks.len() > best.len() {
            best = ranks;
        }
    }
    best
}

/// The decoded field of a raw modifier file, if the sim models it.
fn decoded_field(r: &VetRankModifiers, file: &str) -> Option<f32> {
    Some(match file {
        "accuracy_weapon_modifier" => r.accuracy_mult,
        "received_accuracy_modifier" => r.received_accuracy_mult,
        "received_damage_modifier" => r.received_damage_mult,
        "cooldown_weapon_modifier" => r.cooldown_mult,
        "reload_weapon_modifier" => r.reload_mult,
        "armor_modifier" => r.armor_mult,
        "speed_maximum_modifier" => r.speed_mult,
        "weapon_penetration_modifier" => r.penetration_mult,
        "range_weapon_modifier" => r.range_mult,
        "sight_radius_modifier" => r.sight_mult,
        "weapon_suppression_modifier" => r.suppression_mult,
        "damage_weapon_modifier" => r.damage_mult,
        "health_maximum_modifier" => r.max_hp_mult,
        "rotation_speed_modifier" => r.rotation_mult,
        "horizontal_speed_weapon_modifier" => r.turret_traverse_mult,
        "weapon_scatter" => r.scatter_mult,
        _ => return None,
    })
}

/// Every vet drift between the fielded blueprint and the archive, as text.
pub(crate) fn vet_drifts(l: &Live, stem: &str) -> Vec<String> {
    let bp = l.blueprint(stem);
    let (sbps, primary) = l.primary_weapon(stem);
    let hp = primary.map_or(1, |p| p.1);
    let raw = raw_vet_ranks(&sbps, hp);
    let mut out = Vec::new();
    if raw.len() != bp.vet_ranks.len() {
        out.push(format!(
            "{stem}: {} ranks fielded, {} in the archive",
            bp.vet_ranks.len(),
            raw.len()
        ));
        return out;
    }
    for (i, ((xp, mods), r)) in raw.iter().zip(&bp.vet_ranks).enumerate() {
        if r.rank as usize != i + 1 || (r.xp_required - xp).abs() > 0.5 {
            out.push(format!(
                "{stem} r{}: xp {} fielded, {xp} retail",
                i + 1,
                r.xp_required
            ));
        }
        for (file, v) in mods {
            if let Some(d) = decoded_field(r, file)
                && (d - v).abs() > 1e-3
            {
                out.push(format!(
                    "{stem} r{}: {file} {d:.3} fielded, {v:.3} retail",
                    i + 1
                ));
            }
        }
        for (file, d) in [
            ("accuracy_weapon_modifier", r.accuracy_mult),
            ("received_accuracy_modifier", r.received_accuracy_mult),
            ("cooldown_weapon_modifier", r.cooldown_mult),
            ("reload_weapon_modifier", r.reload_mult),
            ("speed_maximum_modifier", r.speed_mult),
            ("weapon_penetration_modifier", r.penetration_mult),
            ("armor_modifier", r.armor_mult),
            ("sight_radius_modifier", r.sight_mult),
        ] {
            if !mods.contains_key(file) && (d - 1.0).abs() > 1e-3 {
                out.push(format!(
                    "{stem} r{}: {file} {d:.3} fielded, absent in retail",
                    i + 1
                ));
            }
        }
    }
    out
}

/// Raw weapon ballistics `(field, retail value)` of a weapon file.
pub(crate) fn raw_ballistics(l: &Live, weapon: &str) -> Vec<(&'static str, f32)> {
    let Some(path) = l.weapons.get(&weapon.to_ascii_lowercase()) else {
        return vec![("missing_weapon_file", f32::NAN)];
    };
    let w = l.rgd(path);
    let wb = w
        .root
        .get("weapon_bag")
        .and_then(RgdValue::as_table)
        .expect("weapon_bag");
    let f = |p: &[&str]| wb.get_path(p).and_then(RgdValue::as_f32);
    let mut out = Vec::new();
    if let (Some(a), Some(b)) = (f(&["damage", "min"]), f(&["damage", "max"])) {
        out.push((
            "damage",
            if a > 0.0 && b > 0.0 {
                (a + b) * 0.5
            } else {
                a.max(b)
            },
        ));
    }
    if let Some(r) = f(&["range", "max"]) {
        out.push(("range_far", r));
        if let Some(band) = f(&["range", "distance", "far"]).filter(|b| *b > 0.0 && *b < r) {
            out.push(("far_band", band));
        }
    }
    for (k, n) in [("acc_near", "near"), ("acc_mid", "mid"), ("acc_far", "far")] {
        if let Some(v) = f(&["accuracy", n]).filter(|v| *v > 0.0) {
            out.push((k, v));
        }
    }
    for (k, n) in [("pen_near", "near"), ("pen_mid", "mid"), ("pen_far", "far")] {
        if let Some(v) = f(&["penetration", n]).filter(|v| *v > 0.0) {
            out.push((k, v));
        }
    }
    if let Some(v) = f(&["moving", "accuracy_multiplier"]) {
        out.push(("moving_acc_mult", v.clamp(0.0, 2.0)));
    }
    if let Some(v) = wb
        .get_path(&["moving", "disable_moving_firing"])
        .and_then(RgdValue::as_bool)
    {
        out.push(("disable_moving_firing", if v { 1.0 } else { 0.0 }));
    }
    if let (Some(a), Some(b)) = (
        f(&["reload", "duration", "min"]),
        f(&["reload", "duration", "max"]),
    ) && (a + b) * 0.5 > 0.2
    {
        out.push(("reload_secs", (a + b) * 0.5));
    }
    out
}

pub(crate) fn fielded_ballistic(w: &WeaponStats, field: &str) -> f32 {
    match field {
        "damage" => w.damage,
        "range_far" => w.range_far,
        "acc_near" => w.acc_near,
        "acc_mid" => w.acc_mid,
        "acc_far" => w.acc_far,
        "pen_near" => w.pen_near,
        "pen_mid" => w.pen_mid,
        "pen_far" => w.pen_far,
        "moving_acc_mult" => w.moving_acc_mult,
        "disable_moving_firing" => {
            if w.disable_moving_firing {
                1.0
            } else {
                0.0
            }
        }
        "reload_secs" => w.reload_secs,
        "far_band" => w.far_breakpoint(),
        _ => 0.0,
    }
}

/// Every weapon drift between the fielded blueprint and the archive, as text.
pub(crate) fn weapon_drifts(l: &Live, stem: &str) -> Vec<String> {
    let bp = l.blueprint(stem);
    let Some(weapon) = l.fielded_weapon_file(stem, &bp) else {
        return vec![format!("{stem}: no retail weapon")];
    };
    let mut out = Vec::new();
    for (field, v) in raw_ballistics(l, &weapon) {
        let d = fielded_ballistic(&bp.weapon, field);
        let tol = (v.abs() * 1e-3).max(1e-3);
        if (d - v).abs() > tol {
            out.push(format!(
                "{stem} [{weapon}] {field}: {d} fielded, {v} retail"
            ));
        }
    }
    out
}

#[test]
#[ignore]
fn report_live_drifts() {
    let Some(l) = live() else { return };
    let mut keys: Vec<_> =
        l.db.doctrine_units
            .keys()
            .filter(|k| k.contains("ranger") || k.contains("brumm") || k.contains("commando"))
            .collect();
    keys.sort();
    eprintln!("doctrine keys: {keys:?}");
    for (_, stem) in AUDITED {
        if l.try_blueprint(stem).is_none() {
            eprintln!("MISSING {stem}");
            continue;
        }
        for d in vet_drifts(&l, stem) {
            eprintln!("VET {d}");
        }
        for d in weapon_drifts(&l, stem) {
            eprintln!("WPN {d}");
        }
    }
}

#[test]
#[ignore]
fn report_audited_vet_fields() {
    let Some(l) = live() else { return };
    for (_, stem) in AUDITED {
        let bp = l.blueprint(stem);
        for r in &bp.vet_ranks {
            let d = VetRankModifiers::default();
            let mut parts = Vec::new();
            let fields = [
                ("acc", r.accuracy_mult, d.accuracy_mult),
                ("racc", r.received_accuracy_mult, 1.0),
                ("rdmg", r.received_damage_mult, 1.0),
                ("cd", r.cooldown_mult, 1.0),
                ("rel", r.reload_mult, 1.0),
                ("arm", r.armor_mult, 1.0),
                ("spd", r.speed_mult, 1.0),
                ("pen", r.penetration_mult, 1.0),
                ("rng", r.range_mult, 1.0),
                ("sight", r.sight_mult, 1.0),
                ("supp", r.suppression_mult, 1.0),
                ("hp+", r.bonus_hp, 0.0),
                ("dmg", r.damage_mult, 1.0),
                ("rng+", r.range_add, 0.0),
                ("sight+", r.sight_add, 0.0),
                ("arm+", r.armor_add, 0.0),
                ("hp*", r.max_hp_mult, 1.0),
                ("rot", r.rotation_mult, 1.0),
                ("trav", r.turret_traverse_mult, 1.0),
                ("accel", r.acceleration_mult, 1.0),
                ("scat", r.scatter_mult, 1.0),
                ("macc", r.moving_accuracy_mult, 1.0),
                ("mracc", r.moving_received_accuracy_mult, 1.0),
            ];
            for (n, v, def) in fields {
                if (v - def).abs() > 1e-4 {
                    parts.push(format!("{n}={v:.3}"));
                }
            }
            eprintln!("{stem} r{} xp{} {}", r.rank, r.xp_required, parts.join(" "));
        }
    }
}

// ---------------------------------------------------------------------------------------
// 1. Permanent zero-drift gate
// ---------------------------------------------------------------------------------------

/// Fielded values that differ from the archive on purpose: retail snipers author `0`
/// damage (their kill is a critical the sim models as 80 damage), and the Katyusha and
/// Priest model their barrage on a dummy no-fire primary weapon.
pub(crate) const INTENTIONAL_WEAPON_OVERRIDES: &[(&str, &str)] = &[
    ("sniper_team_mp", "damage"),
    ("sniper_squad_mp", "damage"),
    ("katyusha_bm-13n_squad_mp", "damage"),
    ("m7b1_priest_squad_mp", "damage"),
];

#[test]
fn live_audited_squads_carry_their_retail_veterancy() {
    let Some(l) = live() else { return };
    let mut drifts = Vec::new();
    let mut statless = Vec::new();
    for (army, stem) in AUDITED {
        let bp = l.blueprint(stem);
        let want = if *army == Faction::Okw { 5 } else { 3 };
        assert_eq!(bp.vet_ranks.len(), want, "{stem}: rank count");
        for (i, r) in bp.vet_ranks.iter().enumerate() {
            assert_eq!(r.rank as usize, i + 1, "{stem}");
            assert!(r.xp_required > 0.0, "{stem} r{}: no XP threshold", r.rank);
            if i > 0 {
                assert!(
                    r.xp_required > bp.vet_ranks[i - 1].xp_required,
                    "{stem}: thresholds rise"
                );
            }
        }
        // A squad whose archive ranks change a modeled stat fields them (the 82 mm mortar's
        // ranks only shorten ability recharges, so it has none).
        let (sbps, primary) = l.primary_weapon(stem);
        let raw_has_stats =
            raw_vet_ranks(&sbps, primary.map_or(1, |p| p.1))
                .iter()
                .any(|(_, m)| {
                    m.keys()
                        .any(|f| decoded_field(&VetRankModifiers::default(), f).is_some())
                });
        if raw_has_stats {
            assert!(
                bp.vet_ranks.iter().any(|r| !r.is_ability_only()),
                "{stem}: no rank changes a stat"
            );
        }
        if !raw_has_stats {
            statless.push(*stem);
        }
        drifts.extend(vet_drifts(&l, stem));
    }
    assert!(
        drifts.is_empty(),
        "veterancy drift from the archive:\n{}",
        drifts.join("\n")
    );
    // Retail authors no stat modifier for these ranks: the mortars and the Katyusha only
    // shorten ability recharges, and the MG42 and Vickers ranks call the script hook
    // `XP1_Vet_Level1..3`, which no shipped `.scar` file defines.
    statless.sort_unstable();
    assert_eq!(
        statless,
        vec![
            "british_machine_gun_squad_mp",
            "hm-120_38_mortar_squad_mp",
            "katyusha_bm-13n_squad_mp",
            "m1_81mm_mortar_squad_mp",
            "mg42_heavy_machine_gun_squad_mp",
            "mortar_team_81mm_mp",
            "pm-82_41_mortar_squad_mp",
        ]
    );
}

#[test]
fn live_audited_weapons_match_the_archive_with_zero_drift() {
    let Some(l) = live() else { return };
    let mut drifts = Vec::new();
    for (_, stem) in AUDITED {
        for d in weapon_drifts(&l, stem) {
            let intentional = INTENTIONAL_WEAPON_OVERRIDES
                .iter()
                .any(|(s, f)| d.starts_with(&format!("{s} [")) && d.contains(&format!("] {f}:")));
            if !intentional {
                drifts.push(d);
            }
        }
    }
    assert!(
        drifts.is_empty(),
        "weapon drift from the archive:\n{}",
        drifts.join("\n")
    );
}

/// Named retail ranks, as the archive authors them.
#[test]
fn live_named_ranks_hold_their_retail_modifiers() {
    let Some(l) = live() else { return };
    let r = |stem: &str, rank: usize| l.blueprint(stem).vet_ranks[rank - 1].clone();
    let near = |a: f32, b: f32| (a - b).abs() < 1e-3;

    let c = l.blueprint("conscript_squad_mp");
    assert_eq!(
        c.vet_ranks
            .iter()
            .map(|r| r.xp_required)
            .collect::<Vec<_>>(),
        vec![480.0, 960.0, 1920.0]
    );
    assert!(near(
        r("conscript_squad_mp", 1).received_accuracy_mult,
        0.92
    ));
    assert!(near(r("conscript_squad_mp", 2).accuracy_mult, 1.4));
    assert!(near(
        c.cumulative_vet(3).received_accuracy_mult,
        0.92 * 0.707
    ));

    assert!(near(r("grenadier_squad_mp", 2).accuracy_mult, 1.4));
    assert!(near(r("grenadier_squad_mp", 3).received_damage_mult, 0.8));
    assert!(near(r("grenadier_squad_mp", 3).cooldown_mult, 0.8));

    // `weapon_penetration_modifier` used to be read as `penetration_weapon_modifier` and
    // never matched: the Vet 3 PaK 40 lost its +30% penetration.
    assert!(near(
        r("pak40_75mm_at_gun_squad_mp", 3).penetration_mult,
        1.3
    ));
    assert!(near(r("pak40_75mm_at_gun_squad_mp", 2).reload_mult, 0.7));
    assert!(near(r("pak40_75mm_at_gun_squad_mp", 2).rotation_mult, 1.3));

    let sherman = r("m4a3_sherman_squad_mp", 2);
    assert!(near(sherman.speed_mult, 1.2) && near(sherman.accuracy_mult, 1.3));
    assert!(near(sherman.acceleration_mult, 1.2) && near(sherman.rotation_mult, 1.2));
    assert!(near(
        r("m4a3_sherman_squad_mp", 3).turret_traverse_mult,
        1.35
    ));

    assert!(near(r("obersoldaten_squad_mp", 2).accuracy_mult, 1.4));
    assert!(near(
        r("obersoldaten_squad_mp", 3).received_accuracy_mult,
        0.71
    ));
    let volks = l.blueprint("volksgrenadier_squad_mp");
    assert_eq!(
        volks
            .vet_ranks
            .iter()
            .map(|r| r.xp_required)
            .collect::<Vec<_>>(),
        vec![480.0, 960.0, 1920.0, 2400.0, 3192.0]
    );

    // Panther Ausf. G Vet 5: +25% accuracy only while moving, not all the time.
    let g5 = r("panther_ausf_g_squad_mp", 5);
    assert!(near(g5.moving_accuracy_mult, 1.25) && near(g5.accuracy_mult, 1.0));
    assert!(near(r("panther_squad_mp", 2).armor_mult, 1.1));
    assert!(near(r("tiger_squad_mp", 2).range_add, 5.0));
    assert!(near(
        r("jagdpanzer_tank_destroyer_squad_mp", 2).bonus_hp,
        160.0
    ));
    assert!(near(
        r("armored_car_sdkfz_234_squad_mp", 3).damage_mult,
        1.333
    ));
    assert!(near(r("m5a1_stuart_squad_mp", 1).sight_add, 10.0));
}

/// A weapon modifier listed on several hardpoints counts once, on the modeled weapon's.
#[test]
fn live_hardpoint_modifiers_count_once_on_the_modeled_weapon() {
    let Some(l) = live() else { return };
    let ucs = poz2_rgd::UcsTable::default();
    // B-4 Vet 2: `damage_weapon_modifier` 1.78 on hardpoints 1-4 (was 1.78^4 ~ 10x).
    let b4 = l.rgd(&l.sbps["m1931_203mm_b-4_howitzer_artillery_mp"]);
    let ranks = stats::parse_squad_veterancy_on(&b4.root, &ucs, 1);
    assert!(
        (ranks[1].damage_mult - 1.78).abs() < 1e-3,
        "{}",
        ranks[1].damage_mult
    );
    // leFH 18 Vet 3: `range_weapon_modifier` 1.33 on hardpoints 1-5 (was 1.33^5 ~ 4.2x).
    let lefh = l.rgd(&l.sbps["howitzer_105mm_le_fh18_artillery_mp"]);
    let ranks = stats::parse_squad_veterancy_on(&lefh.root, &ucs, 1);
    assert!(
        (ranks[2].range_mult - 1.33).abs() < 1e-3,
        "{}",
        ranks[2].range_mult
    );
    // M15A1 Vet 1 accuracy is on its .50 cals (hardpoints 3 and 4), not hardpoint 1.
    let m15 = l.rgd(&l.sbps["m15a1_aa_halftrack_squad_mp"]);
    assert!(
        (stats::parse_squad_veterancy_on(&m15.root, &ucs, 1)[0].accuracy_mult - 1.0).abs() < 1e-4
    );
    assert!(
        (stats::parse_squad_veterancy_on(&m15.root, &ucs, 3)[0].accuracy_mult - 1.1).abs() < 1e-3
    );
}

/// `range.max` is the firing range; `range.distance.far` only starts the far band.
#[test]
fn live_weapons_fire_out_to_their_retail_max_range() {
    let Some(l) = live() else { return };
    let kt = l.blueprint("king_tiger_squad_mp").weapon;
    assert!(
        (kt.range_far - 45.0).abs() < 1e-3,
        "King Tiger KwK 43 fires to 45 m, not 40"
    );
    assert!((kt.far_breakpoint() - 40.0).abs() < 1e-3);
    let stuart = l.blueprint("m5a1_stuart_squad_mp").weapon;
    assert!(
        (stuart.range_far - 40.0).abs() < 1e-3,
        "Stuart 37 mm fires to 40 m, not 30"
    );
    // Between the far band and the max range the far accuracy holds.
    assert!((stuart.interp_accuracy(35.0) - stuart.acc_far).abs() < 1e-5);
    assert!((stuart.interp_accuracy(30.0) - stuart.acc_far).abs() < 1e-5);
    let pioneer = l.blueprint("pioneer_squad_mp").weapon;
    assert!(
        (pioneer.range_far - 35.0).abs() < 1e-3,
        "MP40 fires to 35 m"
    );
    // The 6-pounder reads its gun, not its crew's Lee-Enfield (crew listed first).
    let six = l.blueprint("brit_6_pounder_at_gun_squad_mp").weapon;
    assert!(
        six.pen_near > 100.0 && six.is_cannon,
        "{} pen {}",
        six.name,
        six.pen_near
    );
    assert!(
        !six.name.to_ascii_lowercase().contains("enfield"),
        "{}",
        six.name
    );
}

/// The extended-roster infantry and team weapons read their retail squad too.
#[test]
fn live_extended_infantry_and_team_weapons_are_retail() {
    let Some(l) = live() else { return };
    for stem in [
        "penal_battalion_mp",
        "panzer_grenadier_squad_mp",
        "paratrooper_squad_mp",
        "commando_squad_mp",
        "obersoldaten_squad_mp",
    ] {
        let bp = l.blueprint(stem);
        assert!(!bp.vet_ranks.is_empty(), "{stem}: veterancy");
        assert!(
            (bp.weapon.pen_near - 1.0).abs() < 1e-3,
            "{stem}: retail small-arms pen 1, not the placeholder 2"
        );
    }
    for stem in [
        "pm-82_41_mortar_squad_mp",
        "mortar_team_81mm_mp",
        "m1_81mm_mortar_squad_mp",
        "le_ig_18_inf_support_gun_squad_mp",
    ] {
        let bp = l.blueprint(stem);
        assert!(bp.weapon.is_mortar, "{stem} stays a mortar");
        assert!(bp.weapon.aoe_radius > 1.0, "{stem} keeps its blast");
        assert!(!bp.vet_ranks.is_empty(), "{stem}: veterancy");
    }
    for stem in ["sniper_team_mp", "sniper_squad_mp"] {
        let bp = l.blueprint(stem);
        assert!(
            bp.weapon.disable_moving_firing,
            "{stem}: retail snipers cannot fire on the move"
        );
        assert!(bp.weapon.damage >= 80.0, "{stem}: one-shot kill");
    }
}

// ---------------------------------------------------------------------------------------
// 2. Veterancy in play
// ---------------------------------------------------------------------------------------

fn live_world(f0: Faction, f1: Faction) -> Option<SimWorld> {
    let db = live()?.db;
    let mut w = SimWorld::from_map_with_setup(
        gameplay_tests::test_map(false),
        db,
        &MatchSetup {
            seed: 32,
            players: vec![(0, f0), (1, f1)],
        },
    );
    for p in &mut w.players {
        p.resources.manpower = 9000.0;
        p.resources.munitions = 9000.0;
        p.resources.fuel = 9000.0;
        p.popcap_max = 500;
    }
    Some(w)
}

fn spawn_stem(w: &mut SimWorld, player: PlayerId, stem: &str) -> SquadId {
    let bp = w
        .stats
        .retail_unit_blueprint(stem)
        .unwrap_or_else(|| panic!("{stem}"))
        .clone();
    let id = w.spawn_blueprint(player, bp).expect(stem);
    gameplay_tests::place(w, id, 0.0, 0.0);
    id
}

/// Raise `id` to `rank` through the sim's own experience path.
fn promote(w: &mut SimWorld, id: SquadId, rank: u8) {
    let xp = w.squads[&id]
        .vet_ranks
        .iter()
        .find(|r| r.rank == rank)
        .unwrap()
        .xp_required;
    let have = w.squads[&id].vet_xp;
    w.award_squad_vet_xp(id, (xp - have).max(0.0) + 1.0);
    assert_eq!(w.squads[&id].vet_level, rank);
}

#[test]
fn live_vet_ranks_reshape_speed_turning_sight_health_and_turrets() {
    let Some(mut w) = live_world(Faction::UsForces, Faction::Okw) else {
        return;
    };
    let sherman = spawn_stem(&mut w, 0, "m4a3_sherman_squad_mp");
    let base = w.squads[&sherman].clone();
    let trav0 = base.turret_traverse_rad_per_sec();
    promote(&mut w, sherman, 2);
    let s = &w.squads[&sherman];
    assert!(
        (s.speed / base.speed - 1.2).abs() < 1e-3,
        "Vet 2 Sherman +20% top speed"
    );
    assert!(
        (s.rotation_rate_rad / base.rotation_rate_rad - 1.2).abs() < 1e-3,
        "+20% turn rate"
    );
    assert!(
        (s.acceleration / base.acceleration - 1.2).abs() < 1e-3,
        "+20% acceleration"
    );
    promote(&mut w, sherman, 3);
    let trav3 = w.squads[&sherman].turret_traverse_rad_per_sec();
    assert!(
        (trav3 / trav0 - 1.35).abs() < 1e-3,
        "Vet 3 Sherman +35% turret traverse"
    );
    assert!((w.squads[&sherman].vet_mods().reload_mult - 0.8).abs() < 1e-3);

    let stuart = spawn_stem(&mut w, 0, "m5a1_stuart_squad_mp");
    let v0 = w.squads[&stuart].vision_radius;
    promote(&mut w, stuart, 3);
    let v3 = w.squads[&stuart].vision_radius;
    assert!(
        (v3 - (v0 + 10.0) * 1.3).abs() < 1e-2,
        "Stuart +10 m at Vet 1, x1.3 at Vet 3: {v0} -> {v3}"
    );

    let jp = spawn_stem(&mut w, 1, "jagdpanzer_tank_destroyer_squad_mp");
    let hp0 = w.squads[&jp].max_hp();
    promote(&mut w, jp, 2);
    assert!(
        (w.squads[&jp].max_hp() - hp0 - 160.0).abs() < 1e-2,
        "Jagdpanzer IV Vet 2 +160 HP"
    );
    assert!(
        (w.squads[&jp].total_hp() - (hp0 + 160.0)).abs() < 1e-2,
        "healthy hull keeps full health"
    );

    let panther = spawn_stem(&mut w, 1, "panther_ausf_g_squad_mp");
    promote(&mut w, panther, 2);
    let p = &w.squads[&panther];
    assert!(
        (p.vet_mods().armor(p.armor_front) / p.armor_front - 1.1).abs() < 1e-3,
        "Vet 2 Panther +10% armor"
    );

    let tiger = spawn_stem(&mut w, 1, "king_tiger_squad_mp");
    let kt_range = w.squads[&tiger].vet_weapon_range_far();
    assert!(
        (kt_range - 45.0).abs() < 1e-3,
        "King Tiger 88 fires to 45 m"
    );
}

#[test]
fn live_vet3_infantry_and_guns_take_their_combat_modifiers() {
    let Some(mut w) = live_world(Faction::Soviet, Faction::Wehrmacht) else {
        return;
    };
    let con = spawn_stem(&mut w, 0, "conscript_squad_mp");
    promote(&mut w, con, 3);
    let v = w.squads[&con].vet_mods();
    assert!(
        (v.received_accuracy_mult - 0.92 * 0.707).abs() < 1e-3,
        "Vet 3 Conscripts are harder to hit"
    );
    assert!((v.accuracy_mult - 1.4).abs() < 1e-3);
    let gren = spawn_stem(&mut w, 1, "grenadier_squad_mp");
    promote(&mut w, gren, 3);
    let v = w.squads[&gren].vet_mods();
    assert!((v.received_damage_mult - 0.8).abs() < 1e-3 && (v.cooldown_mult - 0.8).abs() < 1e-3);
    let pak = spawn_stem(&mut w, 1, "pak40_75mm_at_gun_squad_mp");
    promote(&mut w, pak, 3);
    let v = w.squads[&pak].vet_mods();
    assert!(
        (v.penetration_mult - 1.3).abs() < 1e-3,
        "Vet 3 PaK 40 +30% penetration"
    );
    assert!(
        (v.reload_mult - 0.63).abs() < 1e-3,
        "Vet 2 x Vet 3 reload 0.7 x 0.9"
    );
    let line = w.squads[&pak].better_info_stats_line();
    assert!(line.contains("Pen"), "{line}");
}

fn rifle_duel() -> (SimWorld, SquadId, SquadId) {
    let mut w = SimWorld::from_map_with_setup(
        gameplay_tests::test_map(false),
        ArmyStatsDb::defaults(),
        &MatchSetup {
            seed: 3232,
            players: vec![(0, Faction::Soviet), (1, Faction::Wehrmacht)],
        },
    );
    let a = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    let t = w.spawn_squad(1, SquadRole::LineInfantry).unwrap();
    gameplay_tests::place(&mut w, a, 0.0, -20.0);
    gameplay_tests::place(&mut w, t, 0.0, 16.0);
    for id in [a, t] {
        let sq = w.squads.get_mut(&id).unwrap();
        sq.order = OrderKind::None;
        sq.vision_radius = 90.0;
    }
    let sq = w.squads.get_mut(&a).unwrap();
    sq.weapon.range_far = 30.0;
    sq.weapon.range_far_band = 0.0;
    let tq = w.squads.get_mut(&t).unwrap();
    tq.hold_fire = true;
    tq.hp_per_model = 1.0e6;
    tq.model_hps.fill(1.0e6);
    (w, a, t)
}

fn team_shots(w: &mut SimWorld, team: TeamId, secs: u32) -> usize {
    let mut n = 0;
    for _ in 0..(secs * SIM_TICK_HZ) {
        w.step();
        n += w.last_shots.iter().filter(|s| s.team == team).count();
    }
    n
}

/// `range_weapon_modifier` addition lets a veteran engage past its base range.
#[test]
fn vet_range_bonus_reaches_targets_past_the_base_range() {
    let (mut w, a, _) = rifle_duel();
    for sq in w.squads.values_mut() {
        sq.speed = 0.0;
    }
    assert_eq!(team_shots(&mut w, 0, 6), 0, "36 m is past the 30 m rifle");
    let (mut w, a2, _) = rifle_duel();
    assert_eq!(a, a2);
    for sq in w.squads.values_mut() {
        sq.speed = 0.0;
    }
    let sq = w.squads.get_mut(&a).unwrap();
    sq.vet_ranks = vec![VetRankModifiers {
        rank: 1,
        xp_required: 1.0,
        range_add: 10.0,
        ..Default::default()
    }];
    sq.vet_level = 1;
    assert!((w.squads[&a].vet_weapon_range_far() - 40.0).abs() < 1e-4);
    assert!(team_shots(&mut w, 0, 6) > 0, "the Vet 1 rifle reaches 40 m");
}

/// `damage_weapon_modifier` scales every hit the modeled weapon lands.
#[test]
fn vet_damage_bonus_scales_each_hit() {
    let dealt = |mult: f32| {
        let (mut w, a, t) = rifle_duel();
        for sq in w.squads.values_mut() {
            sq.speed = 0.0;
        }
        gameplay_tests::place(&mut w, t, 0.0, 0.0);
        let sq = w.squads.get_mut(&a).unwrap();
        sq.vet_ranks = vec![VetRankModifiers {
            rank: 1,
            xp_required: 1.0,
            damage_mult: mult,
            ..Default::default()
        }];
        sq.vet_level = 1;
        let before = w.squads[&t].total_hp();
        let _ = team_shots(&mut w, 0, 6);
        before - w.squads[&t].total_hp()
    };
    let base = dealt(1.0);
    let vet = dealt(2.0);
    assert!(base > 0.0, "the rifles hit");
    assert!(
        (vet / base - 2.0).abs() < 0.02,
        "double damage per hit: {base} -> {vet}"
    );
}

// ---------------------------------------------------------------------------------------
// 3. Crater floor height
// ---------------------------------------------------------------------------------------

fn crater_world() -> SimWorld {
    SimWorld::from_map_with_setup(
        gameplay_tests::test_map(false),
        ArmyStatsDb::defaults(),
        &MatchSetup {
            seed: 7,
            players: vec![(0, Faction::Soviet), (1, Faction::Wehrmacht)],
        },
    )
}

#[test]
fn deformed_height_sits_down_in_a_demo_charge_bowl_and_up_on_its_rim() {
    let mut w = crater_world();
    let (cx, cz) = (12.0, -8.0);
    let ground = w.height_at(cx, cz);
    assert_eq!(
        w.crater_depth_offset_at(cx, cz),
        0.0,
        "flat before any crater"
    );
    assert_eq!(w.deformed_height_at(cx, cz), ground);
    w.add_demolition_crater(cx, cz);
    let dug = indirect::craters::DEMO_CRATER_DEPTH_M * indirect::craters::CRATER_FLOOR_DEPTH_SCALE;
    let centre = w.crater_depth_offset_at(cx, cz);
    assert!(
        (centre + dug).abs() < 0.02,
        "full dug depth {dug} at the centre: {centre}"
    );
    assert!((w.deformed_height_at(cx, cz) - (ground + centre)).abs() < 1e-5);
    // The bowl climbs back to the ground toward the rim...
    let r = indirect::craters::DEMO_CRATER_RADIUS_M;
    let half = w.crater_depth_offset_at(cx + r * 0.5, cz);
    assert!(centre < half && half < 0.0, "{centre} < {half} < 0");
    // ...and the churned lip stands proud of it.
    let rim = w.crater_depth_offset_at(cx + r, cz);
    assert!(
        (rim - indirect::craters::CRATER_FLOOR_LIP_FRACTION * dug).abs() < 0.02,
        "rim {rim}"
    );
    assert!(rim > 0.0 && rim < 0.5);
    assert_eq!(
        w.crater_depth_offset_at(cx + r * 2.0, cz),
        0.0,
        "untouched past the lip"
    );
    assert!(w.deformed_height_at(cx + r, cz) > w.height_at(cx + r, cz));
}

#[test]
fn deformed_height_sits_lower_inside_a_shell_crater() {
    let mut w = crater_world();
    let (x, z) = (-20.0, 14.0);
    w.spawn_crater(x, z, 4.0);
    let c = w.craters.last().unwrap().clone();
    let off = w.crater_depth_offset_at(x, z);
    assert!(
        (off + c.depth * indirect::craters::CRATER_FLOOR_DEPTH_SCALE).abs() < 0.02,
        "{off}"
    );
    assert!(w.deformed_height_at(x, z) < w.height_at(x, z));
    assert!(
        w.crater_depth_offset_at(x + c.radius, z) > 0.0,
        "raised rim"
    );
}

#[test]
fn stacked_craters_level_off_above_two_point_three_metres() {
    let mut w = crater_world();
    // Twelve demolition charges around one spot, each far enough apart not to merge.
    for i in 0..12 {
        let a = i as f32 * std::f32::consts::TAU / 12.0;
        w.add_demolition_crater(30.0 + a.pcos() * 2.0, 30.0 + a.psin() * 2.0);
    }
    assert!(w.craters.len() >= 12);
    let off = w.crater_depth_offset_at(30.0, 30.0);
    assert!(off < -indirect::craters::CRATER_FLOOR_STACK_KNEE_M, "deep: {off}");
    assert!(
        off > -indirect::craters::CRATER_FLOOR_MAX_DEPTH_M,
        "never a pit past 2.3 m: {off}"
    );
    for (dx, dz) in [(0.0, 0.0), (3.0, 0.0), (5.5, 0.0), (0.0, 6.2)] {
        let o = w.crater_depth_offset_at(30.0 + dx, 30.0 + dz);
        assert!(
            o.is_finite()
                && o > -indirect::craters::CRATER_FLOOR_MAX_DEPTH_M
                && o < indirect::craters::CRATER_FLOOR_MAX_RAISE_M,
            "{o}"
        );
    }
}

#[test]
fn a_crater_blown_in_a_burning_molotov_only_scorches() {
    let mut w = crater_world();
    w.fire_zones.push(FireZone {
        id: 9001,
        x: 5.0,
        z: 5.0,
        radius: 3.0,
        owner_team: 0,
        ttl_ticks: 80,
        max_ttl_ticks: 80,
        dps: 10.0,
        source_player: 0,
        source_name: "Molotov Cocktail".into(),
        source_role: SquadRole::LineInfantry,
        source_mortar: false,
        source_squad: None,
    });
    w.spawn_crater(5.2, 5.0, 4.0);
    assert_eq!(w.craters.len(), 1);
    assert!(w.scorch_only_craters.contains(&w.craters[0].id));
    assert_eq!(
        w.crater_depth_offset_at(5.2, 5.0),
        0.0,
        "the renderer never dents it"
    );
    w.fire_zones.clear();
    assert_eq!(
        w.crater_depth_offset_at(5.2, 5.0),
        0.0,
        "and it stays flat once the fire dies"
    );
    w.spawn_crater(-40.0, -40.0, 4.0);
    assert!(
        w.crater_depth_offset_at(-40.0, -40.0) < 0.0,
        "an ordinary shell still digs"
    );
}
