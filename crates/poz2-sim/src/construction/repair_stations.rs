//! What a building that keeps medics or repair engineers sends out, by its own files.
//!
//! Read from `repair_station_ext/race_list` of every `ebps/**` building and the
//! `repair_engineer_ext` of the soldier it names ([`live_stations`], into
//! [`crate::ArmyStatsDb::repair_stations`]). Without the game the table comes from
//! `retail_repair_stations.json`, which the same loader writes:
//! `cargo test -p poz2-sim --lib regenerate_repair_stations -- --ignored`.

use std::collections::BTreeMap;
use std::sync::OnceLock;

use poz2_rgd::{RgdTable, RgdValue};
use poz2_vfs::Vfs;
use serde::{Deserialize, Serialize};

use crate::abilities::heal_auras::{laid, MEDICS};
use crate::attendants::AttendantKind;
use crate::protocol::Faction;
use crate::stats::{read_rgd, RgdPathIndex};
use crate::ArmyStatsDb;

/// One building's station for one army.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StationProfile {
    pub kind: AttendantKind,
    /// `engineer_to_spawn`.
    pub soldier: String,
    /// `number_of_engineers`.
    pub count: u8,
    /// `repair_radius` (m).
    pub radius_m: f32,
    /// `repair_engineer_ext/repair_rate` of the soldier: hit points a second.
    pub rate: f32,
    /// Its `target_info` refuses who `is_in_combat`.
    pub spares_combat: bool,
    /// Its `target_info` takes `commonwealth_emplacements` too.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub mends_emplacements: bool,
    /// `add_aura/area_info/radius` of a soldier who carries
    /// [`crate::abilities::heal_auras::MEDICS`] (m).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub aura_m: Option<f32>,
}

/// An ambient house a Wehrmacht or Soviet commander makes a forward post of. Every one of them
/// (350) has the same station, and the posts of this build stand for any.
const AMBIENT_HOUSE: &str = "plaster01_3x3x3_01";

/// The buildings that keep a station in this build.
const STATIONS: &[&str] = &[
    AMBIENT_HOUSE,
    "brit_forward_hq_commander_mp",
    "brit_forward_hq_mp",
    "brit_forward_hq_repair_mp",
    "bunker_mp",
    "concrete_repair_bunker_commander_mp",
    "glider_headquarters",
    "heavy_armor_support_mp",
    "hq_mp",
    "light_armor_support_mp",
    "repair_station_mp",
    "soviet_forward_hq_urban_defense_mp",
    "soviet_rally_point_airbourne_mp",
];

/// Every `has_unit_type` a target filter asks for or refuses, and whether it refuses who is in
/// combat.
fn targets(t: &RgdTable, negated: bool, types: &mut Vec<(String, bool)>, spares_combat: &mut bool) {
    let text = |k: &str| t.get(k).and_then(RgdValue::as_str).unwrap_or("").to_ascii_lowercase();
    let kind = text("$REF");
    let mut negated = negated;
    if kind.ends_with("\\not.lua") {
        negated = !negated;
    } else if kind.ends_with("\\has_unit_type.lua") {
        types.push((text("unit_type"), !negated));
    } else if kind.ends_with("\\is_in_combat.lua") {
        *spares_combat |= negated;
    }
    for sub in t.entries.iter().filter_map(|e| e.value.as_table()) {
        targets(sub, negated, types, spares_combat);
    }
}

fn read_row(vfs: &Vfs, idx: &RgdPathIndex, info: &RgdTable) -> Option<StationProfile> {
    let num = |k: &str| info.get(k).and_then(RgdValue::as_f32);
    let soldier = info.get("engineer_to_spawn").and_then(RgdValue::as_str)?.to_ascii_lowercase();
    let count = num("number_of_engineers").filter(|n| *n >= 1.0)?.min(12.0) as u8;
    let man = read_rgd(vfs, idx.ebps.get(&soldier)?)?.root;
    let (mut types, mut spares_combat) = (Vec::new(), false);
    targets(info.get("target_info")?.as_table()?, false, &mut types, &mut spares_combat);
    let takes = |what: &str| types.iter().any(|(t, wanted)| *wanted && t == what);
    let vehicles = takes("vehicle");
    Some(StationProfile {
        kind: if vehicles { AttendantKind::RepairPioneer } else { AttendantKind::Medic },
        soldier,
        count,
        radius_m: num("repair_radius")?,
        rate: man.get_path(&["repair_engineer_ext", "repair_rate"]).and_then(RgdValue::as_f32)?,
        spares_combat,
        mends_emplacements: takes("commonwealth_emplacements"),
        aura_m: laid(&man).filter(|a| a.aura == MEDICS).and_then(|a| a.radius_m),
    })
}

/// The stations of the installed game: building, then the race folder of the army that owns it
/// (`""` for any other).
pub(crate) fn live_stations(vfs: &Vfs, idx: &RgdPathIndex) -> StationTable {
    fn rows<'a>(t: &'a RgdTable, out: &mut Vec<(&'a str, &'a RgdTable)>) {
        if let Some(info) = t.get("info").and_then(RgdValue::as_table) {
            out.push((t.get("ext_key").and_then(RgdValue::as_str).unwrap_or(""), info));
            return;
        }
        t.entries.iter().filter_map(|e| e.value.as_table()).for_each(|sub| rows(sub, out));
    }
    let mut out = StationTable::new();
    for ebp in STATIONS {
        let Some(file) = idx.ebps.get(*ebp).and_then(|p| read_rgd(vfs, p)) else { continue };
        let Some(list) = file.root.get_path(&["repair_station_ext", "race_list"]).and_then(RgdValue::as_table) else {
            continue;
        };
        let mut found = Vec::new();
        rows(list, &mut found);
        let races: BTreeMap<String, StationProfile> = found
            .into_iter()
            .filter_map(|(race, info)| Some((race.to_string(), read_row(vfs, idx, info)?)))
            .collect();
        if !races.is_empty() {
            out.insert(ebp.to_string(), races);
        }
    }
    out
}

/// [`ArmyStatsDb::repair_stations`].
pub type StationTable = BTreeMap<String, BTreeMap<String, StationProfile>>;

/// The table embedded for worlds with no installed game.
pub(crate) fn offline_table() -> StationTable {
    static STATIONS: OnceLock<StationTable> = OnceLock::new();
    STATIONS
        .get_or_init(|| serde_json::from_str(include_str!("../retail_repair_stations.json")).unwrap_or_default())
        .clone()
}

impl ArmyStatsDb {
    /// The station building `ebp` keeps for an army of `faction`.
    pub fn repair_station(&self, ebp: &str, faction: Faction) -> Option<&StationProfile> {
        let ebp = match ebp {
            // `forward_repair_station_mp`, `command_hq`: abilities cast on an ambient house.
            crate::commanders::commander_cards::FORWARD_STATION | "command_hq" => AMBIENT_HOUSE,
            crate::commanders::commander_cards::GLIDER_HQ => "glider_headquarters",
            ebp => ebp,
        };
        let races = self.repair_stations.get(ebp)?;
        races.get(faction.code()).or_else(|| races.get(""))
    }
}
