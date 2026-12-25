//! How fast builders of each rank and number work.
//!
//! *  **Construction rates.** `squad_engineer_ext/construction_rate_multiplier` is 1.0 on all
//!    five builders; the differences are veterancy `construction_rate` modifiers
//!    ([`RETAIL_CONSTRUCT_RATES`]).
//!
//! Retail numbers come from `AttribArchive.sga`, patch 4.0.24336.0.

use crate::{*, BuildingKind, Faction};

/// Retail construction speed of one builder squad.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RetailConstructRate {
    /// Squad blueprint stem.
    pub sbps: &'static str,
    /// `squad_engineer_ext/construction_rate_multiplier`.
    pub base: f32,
    /// `squad_veterancy_ext` `construction_rate` multipliers: `(veterancy rank, multiplier)`.
    pub vet: &'static [(u8, f32)],
}

/// Every retail multiplayer squad whose construction rate is not a plain 1.0
/// (`attrib/sbps/races/**`), plus the five builders.
pub const RETAIL_CONSTRUCT_RATES: &[RetailConstructRate] = &[
    RetailConstructRate {
        sbps: "combat_engineer_squad_mp",
        base: 1.0,
        vet: &[],
    },
    RetailConstructRate {
        sbps: "pioneer_squad_mp",
        base: 1.0,
        vet: &[],
    },
    RetailConstructRate {
        sbps: "rear_echelon_squad_mp",
        base: 1.0,
        vet: &[],
    },
    RetailConstructRate {
        sbps: "assault_pioneer_squad_mp",
        base: 1.0,
        vet: &[(3, 1.118_034), (4, 1.118_034)],
    },
    RetailConstructRate {
        sbps: "sapper_squad_mp",
        base: 1.0,
        vet: &[(2, 1.3)],
    },
    RetailConstructRate {
        sbps: "sapper_squad_demolition_mp",
        base: 1.0,
        vet: &[(2, 1.3)],
    },
    RetailConstructRate {
        sbps: "sapper_squad_recovery_mp",
        base: 1.0,
        vet: &[(2, 1.3)],
    },
    RetailConstructRate {
        sbps: "conscript_squad_mp",
        base: 1.0,
        vet: &[(1, 1.35)],
    },
    RetailConstructRate {
        sbps: "assault_engineer_squad_mp",
        base: 1.0,
        vet: &[(1, 1.5)],
    },
    RetailConstructRate {
        sbps: "assault_engineer_squad_5_man_mp",
        base: 1.0,
        vet: &[(1, 1.5)],
    },
];

/// The retail construction-rate multiplier of squad `sbps` at veterancy `vet_level`.
pub fn retail_construct_rate(sbps: &str, vet_level: u8) -> f32 {
    let Some(row) = RETAIL_CONSTRUCT_RATES.iter().find(|r| r.sbps == sbps) else {
        return 1.0;
    };
    row.vet
        .iter()
        .filter(|(rank, _)| *rank <= vet_level)
        .fold(row.base, |acc, (_, m)| acc * m)
}

/// Read `construction_rate_multiplier` and the veterancy `construction_rate` modifiers of
/// squad `sbps` from the archive: `(base, [(rank, multiplier)])`. `None` when the blueprint
/// is missing.
pub fn load_retail_construct_rate(
    vfs: &poz2_vfs::Vfs,
    sbps: &str,
) -> Option<(f32, Vec<(u8, f32)>)> {
    use poz2_rgd::{RgdFile, RgdValue};
    let suffix = format!("/{sbps}.rgd");
    let path = vfs
        .iter()
        .map(|e| e.vfs_path.clone())
        .find(|p| p.starts_with("attrib/sbps/races/") && p.ends_with(&suffix))?;
    let rgd = RgdFile::parse(&vfs.read(&path).ok()?).ok()?;
    let base = rgd
        .root
        .get_path(&["squad_engineer_ext", "construction_rate_multiplier"])
        .and_then(RgdValue::as_f32)
        .unwrap_or(1.0);
    let rate_key = poz2_rgd::rgd_key_hash("construction_rate");
    let rank_key = poz2_rgd::rgd_key_hash("veterancy_rank");
    fn walk(t: &poz2_rgd::RgdTable, rank: u8, key: u32, out: &mut Vec<(u8, f32)>) {
        for e in &t.entries {
            let Some(child) = e.value.as_table() else {
                continue;
            };
            if e.key_hash == key {
                if let Some(v) = child.get("value").and_then(RgdValue::as_f32) {
                    out.push((rank, v));
                }
                continue;
            }
            walk(child, rank, key, out);
        }
    }
    // `race_list/<race>/info/veterancy_rank_info` repeats the key `veterancy_rank`, once
    // per rank: the `i`-th occurrence is veterancy rank `i + 1`.
    fn ranks_of(t: &poz2_rgd::RgdTable, rank_key: u32, rate_key: u32, out: &mut Vec<(u8, f32)>) {
        let mut rank = 0u8;
        for e in &t.entries {
            let Some(child) = e.value.as_table() else {
                continue;
            };
            if e.key_hash == rank_key {
                rank += 1;
                walk(child, rank, rate_key, out);
                continue;
            }
            ranks_of(child, rank_key, rate_key, out);
        }
    }
    let mut vet = Vec::new();
    if let Some(ranks) = rgd
        .root
        .get_path(&["squad_veterancy_ext", "race_list"])
        .and_then(RgdValue::as_table)
    {
        ranks_of(ranks, rank_key, rate_key, &mut vet);
    }
    Some((base, vet))
}

impl SimWorld {
    // ---- 5. construction rates ---------------------------------------------------------

    /// Retail construction-rate multiplier of squad `squad_id` (its blueprint and
    /// veterancy; [`retail_construct_rate`]).
    pub fn squad_construct_rate(&self, squad_id: SquadId) -> f32 {
        self.squads.get(&squad_id).map_or(1.0, |s| {
            // Milestone 64: Anvil Heavy Engineers' retail `construction_rate` x2
            // (`sappers_heavy_squad_mp`) on construction and building repair.
            let heavy = if s
                .commander_upgrades
                .contains(&crate::CommanderSquadUpgrade::HeavyEngineers)
            {
                crate::HEAVY_ENGINEER_REPAIR_MULT
            } else {
                1.0
            };
            retail_construct_rate(&s.retail_squad, s.vet_level) * heavy
        })
    }
}

// ---- construction speed (BUG-152) ------------------------------------------------------

/// Retail `tuning/building_info/build_decrease`: each further builder on a site works this
/// much less than the one before him.
pub const RETAIL_BUILD_DECREASE: f32 = 0.025;
/// Retail `engineer_ext` `max_engineers`: no site takes more than eight builders.
pub const RETAIL_MAX_BUILDERS: u32 = 8;

/// How many "builder seconds" of a retail `cost_ext/time_cost/time_seconds` `builders` men
/// put in each second: the first man 1.0, the second 0.975, the third 0.95 and so on, up to
/// eight. Four pioneers work 3.85 times as fast as one, six conscripts 5.625 times.
pub fn retail_builder_rate(builders: u32) -> f32 {
    (0..builders.min(RETAIL_MAX_BUILDERS))
        .map(|i| 1.0 - RETAIL_BUILD_DECREASE * i as f32)
        .sum()
}

/// Retail `time_seconds` of the base buildings engineers raise (`barracks_mp`,
/// `weapon_support_center_mp`, `motorpool_mp`, `tank_depot_mp`; `bereich_festung_mp`,
/// `dolch_aktionen_mp`, `hintere_panzerwerk_mp`, `schweres_kriegswerk_mp`) and of OKW's
/// three trucks, which set themselves up in 45 s with no builders. `None` for the armies
/// whose buildings arrive with a tech purchase.
pub fn retail_building_secs(faction: Faction, kind: BuildingKind) -> Option<f32> {
    use BuildingKind as B;
    Some(match (faction, kind) {
        (Faction::Soviet, B::Barracks) => 48.0,
        (Faction::Soviet, B::SupportDepot) => 80.0,
        (Faction::Soviet, B::MotorPool) => 170.0,
        (Faction::Soviet, B::TankDepot) => 150.0,
        (Faction::Wehrmacht, B::Barracks) => 52.0,
        (Faction::Wehrmacht, B::SupportDepot) => 78.0,
        (Faction::Wehrmacht, B::MotorPool) => 114.0,
        (Faction::Wehrmacht, B::TankDepot) => 124.0,
        (Faction::Okw, B::Barracks | B::SupportDepot | B::MotorPool) => 45.0,
        _ => return None,
    })
}

/// Whether work on `building` counts per builder ([`retail_builder_rate`]): only a Soviet or
/// Wehrmacht building that carries its retail time. Buildings with another time (scenario
/// fixtures, US Forces posts) keep the older whole-squad rate.
pub fn building_counts_work_per_builder(
    faction: Faction,
    building: &crate::PlacedBuilding,
) -> bool {
    matches!(faction, Faction::Soviet | Faction::Wehrmacht)
        && retail_building_secs(faction, building.kind)
            .is_some_and(|secs| (building.build_time_secs - secs).abs() < 1e-3)
}
