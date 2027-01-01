//! What a mine is by its own files: who sets it off, when it arms, how long lifting it takes
//! and what its blast does.
//!
//! Read from `mine_ext` of every `ebps/**` mine and from the weapon on its `combat_ext`
//! hardpoint ([`live_mines`], into [`crate::ArmyStatsDb::retail_mines`]). Without the game the
//! table comes from `retail_mines.json`, which the same loader writes:
//! `cargo test -p poz2-sim --lib regenerate_retail_mines -- --ignored`.

use std::collections::BTreeMap;
use std::sync::OnceLock;

use poz2_rgd::RgdValue;
use poz2_vfs::Vfs;
use serde::{Deserialize, Serialize};

use crate::abilities::ability_orders::{blast_on_hull, BlastArmor};
use crate::combat::friendly_fire::FriendlyFireBands;
use crate::construction::retail_constructions::{construction_runtime, ConstructionRuntime, MineTrigger};
use crate::stats::{patch_weapon_from_rgd, read_rgd, AoeProfile, RgdPathIndex, WeaponStats};
use crate::*;

/// One mine.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RetailMine {
    /// `mine_ext/trigger_type`: `vehicle`, or nothing where any unit sets it off.
    pub trigger: MineTrigger,
    /// `mine_ext/initial_delay_seconds`.
    pub arm_secs: f32,
    /// `mine_ext/defuse_seconds`.
    pub defuse_secs: f32,
    /// The weapon on its hardpoint, and `damage`, `penetration` of it.
    pub weapon: String,
    pub damage: f32,
    pub penetration: f32,
    /// `target_type_table` `infantry` `damage_multiplier`.
    pub infantry_mult: f32,
    /// `area_effect`: radius, bands and the men of one squad it can hurt.
    pub radius: f32,
    pub aoe: AoeProfile,
    /// `area_effect/damage_friendly`.
    pub friendly: [f32; 3],
    /// `suppression/amount` through `area_effect/suppression`.
    pub suppression: [f32; 3],
}

impl RetailMine {
    fn read(vfs: &Vfs, idx: &RgdPathIndex, ebp: &str) -> Option<Self> {
        let root = read_rgd(vfs, idx.ebps.get(ebp)?)?.root;
        let num = |key: &str| root.get_path(&["mine_ext", key]).and_then(RgdValue::as_f32);
        let trigger = match root.get_path(&["mine_ext", "trigger_type"]).and_then(RgdValue::as_str) {
            Some("vehicle") => MineTrigger::Vehicles,
            _ => MineTrigger::Any,
        };
        let stem = root
            .get_path(&["combat_ext", "hardpoints", "hardpoint", "weapon_table", "weapon", "weapon"])
            .and_then(RgdValue::as_str)?
            .to_ascii_lowercase();
        let mut w = WeaponStats::default();
        patch_weapon_from_rgd(vfs, idx.weapons.get(&stem)?, &mut w, false);
        Some(Self {
            trigger,
            arm_secs: num("initial_delay_seconds")?,
            defuse_secs: num("defuse_seconds")?,
            weapon: stem,
            damage: w.damage,
            penetration: w.pen_near,
            infantry_mult: w.infantry_dmg_mult,
            radius: w.aoe_radius,
            aoe: w.aoe,
            friendly: w.aoe_friendly?,
            suppression: w.aoe_suppression.map(|band| band * w.suppression_per_shot),
        })
    }

    /// Damage to a soldier and to a vehicle in the middle of the blast.
    pub fn infantry_damage(&self) -> f32 {
        self.damage * self.infantry_mult
    }

    /// To a hull whose plate lets [`Self::penetration`] in: every one for an anti-tank mine, a
    /// car's alone for the S-mine and the PMD-6.
    pub fn vehicle_damage(&self) -> f32 {
        self.damage
    }

    fn friendly_bands(&self) -> FriendlyFireBands {
        self.friendly.into()
    }
}

/// How far a hull reaches from its middle towards a blast (m).
const HULL_REACH_M: f32 = 2.5;

/// The mines of the installed game, by entity: every one a construction row, an engineer's
/// menu or a mine-laying ability puts in the ground.
pub(crate) fn live_mines(vfs: &Vfs, idx: &RgdPathIndex) -> BTreeMap<String, RetailMine> {
    MINES
        .iter()
        .filter_map(|ebp| Some((ebp.to_string(), RetailMine::read(vfs, idx, ebp)?)))
        .collect()
}

/// Every mine this build lays.
const MINES: &[&str] = &[
    "aef_mine_mp",
    "aef_mine_riflemen_mp",
    "anti_personnel_mines",
    "brit_mine_mp",
    "flare_mine_mp",
    "halftrack_riegel_43_mine_mp",
    "light_anti_vehicle_mines",
    "m20_m6_at_mine_mp",
    "m20_m6_at_mine_vet_3_mp",
    "m7_mines_mp",
    "mine_field_mine_mp",
    "riegel_43_mine_mp",
    "schu_mine_42_mp",
    "soviet_mine_mp",
    "teller_mine_mp",
    "tommy_aef_mine_mp",
];

/// The table embedded for worlds with no installed game.
pub fn offline_mines() -> &'static BTreeMap<String, RetailMine> {
    static MINES: OnceLock<BTreeMap<String, RetailMine>> = OnceLock::new();
    MINES.get_or_init(|| serde_json::from_str(include_str!("../retail_mines.json")).unwrap_or_default())
}

/// A copy of it for [`ArmyStatsDb::retail_mines`].
pub(crate) fn offline_table() -> BTreeMap<String, RetailMine> {
    offline_mines().clone()
}

/// The mine an army's plain mine tile of `kind` lays.
fn mine_of_kind(faction: Faction, kind: FieldDefenseKind) -> &'static str {
    match (kind, faction) {
        (FieldDefenseKind::TellerMine, _) => "teller_mine_mp",
        (FieldDefenseKind::SMineField, _) => "mine_field_mine_mp",
        (_, Faction::UsForces) => "aef_mine_mp",
        (_, Faction::British) => "brit_mine_mp",
        (_, Faction::Soviet) => "soviet_mine_mp",
        (_, Faction::Okw | Faction::Wehrmacht) => "schu_mine_42_mp",
    }
}

impl ArmyStatsDb {
    /// The mine `ebp`. One that is no mine of its own (the S-mine field is made of
    /// `mine_field_mine_mp`) goes by the kind it is laid as.
    pub fn retail_mine(&self, faction: Faction, kind: FieldDefenseKind, ebp: Option<&str>) -> &RetailMine {
        let usual = mine_of_kind(faction, kind);
        ebp.and_then(|ebp| self.retail_mines.get(ebp))
            .or_else(|| self.retail_mines.get(usual))
            .or_else(|| offline_mines().get(usual))
            .expect("the offline table holds every army's mine")
    }

    /// What the construction row `ebp` puts in the ground, where that is a mine.
    pub fn mine_of_row(&self, ebp: &str) -> Option<&RetailMine> {
        let mine = match construction_runtime(ebp) {
            ConstructionRuntime::Field(FieldDefenseKind::SMineField) => "mine_field_mine_mp",
            _ => ebp,
        };
        self.retail_mines.get(mine)
    }
}

/// A blast a mine set off.
pub(crate) struct MineBlast {
    pub mine: RetailMine,
    pub at: (f32, f32),
    pub team: Option<TeamId>,
    pub source: DamageSource,
}

impl SimWorld {
    /// What field defense `d` is by its files.
    pub fn mine_profile(&self, d: &FieldDefense) -> &RetailMine {
        let ebp = self.retail_placed.get(&d.id).map(|p| p.ebp.as_str());
        self.stats.retail_mine(d.faction, d.kind, ebp)
    }

    /// The blast of `b` on everyone in it: soldiers through the weapon's bands and its limit
    /// of men, hulls by their plate and how near their side is, its own side by
    /// `damage_friendly`. Returns the vehicles it struck with the health share they had before.
    pub(crate) fn blow_mine(&mut self, b: &MineBlast) -> Vec<(SquadId, f32)> {
        let (mine, (x, z)) = (&b.mine, b.at);
        let own = mine.friendly_bands().profile(&mine.aoe);
        let near = (mine.radius + 6.0).powi(2);
        let hit: Vec<(SquadId, bool, bool, f32)> = self
            .squads
            .values()
            .filter(|s| s.models > 0 && s.boarded_in.is_none() && dist_sq(s.x, s.z, x, z) <= near)
            .map(|s| (s.id, s.role.is_vehicle(), Some(s.team) == b.team, dist_sq(s.x, s.z, x, z).sqrt()))
            .collect();
        let armor = BlastArmor { pen: [mine.penetration; 3], chip: 0.0 };
        let (mut struck, mut dead) = (Vec::new(), Vec::new());
        for (sid, vehicle, friend, dist) in hit {
            let aoe = if friend { &own } else { &mine.aoe };
            let wiped = if vehicle {
                let reach = (dist - HULL_REACH_M).max(0.0);
                let roll = crate::det_roll(self.tick, sid, x.to_bits() ^ z.to_bits().rotate_left(13));
                let let_in = self.squads.get(&sid).map_or(0.0, |s| {
                    blast_on_hull(s, (x, z), armor, 1.0, &mine.aoe, (reach, mine.radius), roll)
                });
                let damage = mine.vehicle_damage() * aoe.falloff(reach, mine.radius) * let_in;
                if damage <= 0.0 {
                    continue;
                }
                let before = self.squads.get(&sid).map_or(1.0, |s| s.hp_ratio());
                struck.push((sid, before));
                self.hurt_and_record(sid, damage, &b.source)
            } else {
                if !friend {
                    self.suppress_by_mine(sid, mine, (x, z));
                }
                self.blast_and_record(sid, x, z, mine.radius, mine.infantry_damage(), aoe, &b.source)
            };
            if wiped {
                dead.push(sid);
            }
        }
        self.cleanup_dead_squads(dead);
        struck
    }

    fn suppress_by_mine(&mut self, sid: SquadId, mine: &RetailMine, at: (f32, f32)) {
        let tick = self.tick;
        let Some(sq) = self.squads.get_mut(&sid) else { return };
        let reach = crate::combat::model_reach::engage_d2(at.0, at.1, sq).sqrt();
        let amount = crate::combat::suppression::blast_suppression_at(mine.suppression, &mine.aoe, reach, mine.radius);
        sq.receive_suppression(amount, tick);
    }
}
