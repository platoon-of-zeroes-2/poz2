//! Milestone 74: the British mortar pit's tubes (BUG-396).
//!
//! Retail (patch 4.0.24336.0, read from `AttribArchive.sga`): a finished
//! `brit_3_inch_mortar_emplacement_mp` mans ONE 3-inch mortar. The upgrade
//! `upgrade/british/items/mortar_pit_second_mortar` (100 manpower, 20 s, no requirement,
//! once per pit, hotkey M) puts a second mortar and two more crewmen on `hardpoint_02`:
//! "Adds an additional mortar improve the effectiveness of auto-fire and all HE barrages."
//!
//! * **Auto-fire** (`brit_3_inch_mortar_{1,2}_auto_light_he_mp`): 80 damage in a 4 m blast,
//!   25-85 m, a 10 degree scatter cone. A shell takes aim 1.0 s (second tube 2.0 s) +
//!   wind-up 2.1 + wind-down 1.2 + reload 6.0. The sim used to drop a never-missing 90 in
//!   5 m every 3.4 s, about three times the retail fire of one tube.
//! * **Barrages**: three light or four heavy shells per tube (`..._barrage_single` against
//!   the two `artillery_attack` actions of the twin ability).
use std::collections::BTreeMap;

use crate::construction::emplacement_abilities::{EmplacementRound, RoundKind};
use crate::{FieldDefenseKind, PlayerId, SIM_DT, SimWorld, stats};

/// Retail price of `mortar_pit_second_mortar` (manpower only).
pub const SECOND_TUBE_COST_MP: f32 = 100.0;
/// Retail `time_cost/time_seconds` of `mortar_pit_second_mortar`.
pub const SECOND_TUBE_SECS: f32 = 20.0;
/// `weapon_bag/range` of the pit's auto-fire weapons.
pub const PIT_RANGE_MIN_M: f32 = 25.0;
pub const PIT_RANGE_MAX_M: f32 = 85.0;
/// Seconds per auto-fire shell of the first and the second tube: fire aim + wind-up 2.1 +
/// wind-down 1.2 + reload 6.0.
pub const PIT_TUBE_CYCLE_SECS: [f32; 2] = [10.3, 11.3];
/// Damage of every 3-inch HE shell.
pub const PIT_SHELL_DAMAGE: f32 = 80.0;
/// Blast radius of the light shell. (The barrages' shells come from
/// [`crate::indirect::indirect_fire::IndirectBook`].)
pub const PIT_SHELL_RADIUS_M: f32 = 4.0;

/// Milestone 74 sim state.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct M74State {
    /// Mortar pits with a second tube bought, by field defense id.
    #[serde(default)]
    pub(crate) second_tubes: BTreeMap<u32, SecondTube>,
}

/// A mortar pit's second tube: on order until `build_left` runs out, then firing.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct SecondTube {
    /// Seconds until the tube is manned.
    pub build_left: f32,
    /// Seconds until its next auto-fire shell.
    pub fire_cd: f32,
}

/// What the second-mortar card shows.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SecondTubeStatus {
    /// Bought (under way or done).
    pub ordered: bool,
    /// `0..=1` of the work.
    pub progress: f32,
    /// Seconds of work left.
    pub secs_left: f32,
    /// Manned and firing.
    pub done: bool,
}

/// The blast of a light 3-inch shell: `area_effect/distance` 1 / 2 / 3 m of 4, `damage`
/// 0.85 / 0.5 / 0.25.
fn shell_profile() -> stats::AoeProfile {
    let (n, m, f, r) = (1.0, 2.0, 3.0, PIT_SHELL_RADIUS_M);
    stats::AoeProfile {
        near_frac: n / r,
        mid_frac: m / r,
        far_frac: f / r,
        mid_mult: 0.5 / 0.85,
        far_mult: 0.25 / 0.85,
        max_members: -1,
        near_mult: 0.85,
    }
}

/// Live `brit_3_inch_mortar_{1,2}_auto_light_he_mp`.
pub(crate) fn pit_mortar() -> stats::WeaponStats {
    stats::WeaponStats {
        name: "3-Inch Mortar".to_string(),
        damage: PIT_SHELL_DAMAGE,
        range_far: PIT_RANGE_MAX_M,
        pen_near: 35.0,
        pen_mid: 35.0,
        pen_far: 35.0,
        aoe_radius: PIT_SHELL_RADIUS_M,
        aoe: shell_profile(),
        is_mortar: true,
        point_blank: false,
        scatter_angle_deg: 10.0,
        scatter_distance_ratio: 0.08,
        scatter_distance_max: 7.0,
        projectile_stem: "brit_3_inch_mortar_round_slot_1_mp".to_string(),
        ..Default::default()
    }
}

impl SimWorld {
    /// Whether field defense `id` is a finished, standing British mortar pit.
    fn is_british_mortar_pit(&self, defense_id: u32) -> bool {
        self.field_defenses.iter().any(|d| {
            d.id == defense_id
                && d.kind == FieldDefenseKind::MortarPit
                && d.faction == crate::Faction::British
                && !d.destroyed
                && d.hp > 0.0
                && d.build_progress >= 0.999
        })
    }

    /// The second mortar of British mortar pit `defense_id`; `None` for anything else.
    pub fn mortar_pit_second_tube(&self, defense_id: u32) -> Option<SecondTubeStatus> {
        self.is_british_mortar_pit(defense_id).then(|| {
            let left = self.m74.second_tubes.get(&defense_id).map(|t| t.build_left);
            let secs_left = left.unwrap_or(0.0).max(0.0);
            SecondTubeStatus {
                ordered: left.is_some(),
                progress: left.map_or(0.0, |_| 1.0 - secs_left / SECOND_TUBE_SECS),
                secs_left,
                done: left.is_some_and(|l| l <= 0.0),
            }
        })
    }

    /// Mortars firing from pit `defense_id`: one, or two with the second one manned.
    pub fn mortar_pit_tubes(&self, defense_id: u32) -> u32 {
        let second = self.m74.second_tubes.get(&defense_id);
        1 + u32::from(second.is_some_and(|t| t.build_left <= 0.0))
    }

    /// Buy the second mortar ([`crate::SimCommand::UpgradeMortarPit`]): paid now, manned
    /// after [`SECOND_TUBE_SECS`]; the first mortar fires on meanwhile. Returns whether the
    /// work started.
    pub(crate) fn start_second_tube(&mut self, player_id: PlayerId, defense_id: u32) -> bool {
        if !self.is_british_mortar_pit(defense_id)
            || self.m74.second_tubes.contains_key(&defense_id)
        {
            return false;
        }
        let Some((x, z)) = self
            .field_defenses
            .iter()
            .find(|d| d.id == defense_id && d.owner == player_id)
            .map(|d| (d.x, d.z))
        else {
            return false;
        };
        let Some(p) = self.players.get_mut(player_id as usize) else {
            return false;
        };
        if p.resources.manpower < SECOND_TUBE_COST_MP {
            self.note_resource_denied(player_id, SECOND_TUBE_COST_MP, 0.0, 0.0, 0);
            return false;
        }
        p.resources.manpower -= SECOND_TUBE_COST_MP;
        self.m74.second_tubes.insert(
            defense_id,
            SecondTube {
                build_left: SECOND_TUBE_SECS,
                fire_cd: 0.0,
            },
        );
        self.push_ticker(x, z, "SECOND MORTAR ORDERED", crate::TickerKind::Xp);
        true
    }

    /// Per tick: second mortars under way are finished, a destroyed pit loses its own, and
    /// the clocks of the manned ones run down.
    pub(crate) fn step_m74(&mut self) {
        if self.m74.second_tubes.is_empty() {
            return;
        }
        let standing: BTreeMap<u32, (f32, f32)> = self
            .field_defenses
            .iter()
            .filter(|d| !d.destroyed && d.hp > 0.0)
            .map(|d| (d.id, (d.x, d.z)))
            .collect();
        let mut manned = Vec::new();
        self.m74.second_tubes.retain(|id, tube| {
            let Some(&at) = standing.get(id) else {
                return false;
            };
            if tube.build_left > 0.0 {
                tube.build_left = (tube.build_left - SIM_DT).max(0.0);
                if tube.build_left <= 0.0 {
                    manned.push(at);
                }
            } else {
                tube.fire_cd = (tube.fire_cd - SIM_DT).max(0.0);
            }
            true
        });
        for (x, z) in manned {
            self.push_ticker(x, z, "SECOND MORTAR READY!", crate::TickerKind::Xp);
        }
    }

    /// Auto-fire of mortar pit `i` (an index into `field_defenses`): each loaded tube lobs
    /// one shell at the nearest enemy its team sees, scattered, on its retail arc. The
    /// first tube runs on the defense's own `fire_cd`.
    pub(crate) fn fire_mortar_pit(&mut self, i: usize) -> Vec<crate::ShotEvent> {
        let d = &self.field_defenses[i];
        let (id, owner, team, x, z) = (d.id, d.owner, d.team, d.x, d.z);
        let ready = [
            d.fire_cd <= 0.0,
            self.mortar_pit_tubes(id) == 2 && self.m74.second_tubes[&id].fire_cd <= 0.0,
        ];
        // The mortars are busy while a barrage runs.
        if ready == [false; 2] || self.emplacement_barraging(id) {
            return Vec::new();
        }
        let mut range = PIT_RANGE_MAX_M;
        if self.has_bulletin(owner, crate::IntelBulletinId::MortarRange) {
            range *= 1.08;
        }
        let Some((_, tx, tz, _)) =
            self.nearest_enemy(team, x, z, range, PIT_RANGE_MIN_M, false, false)
        else {
            return Vec::new();
        };
        let gun = pit_mortar();
        let mut shots = Vec::new();
        for (tube, _) in ready.iter().enumerate().filter(|(_, r)| **r) {
            let (u_lat, u_depth) = (self.next_rand_f32(), self.next_rand_f32());
            let (lx, lz) = gun
                .scatter_point(x, z, tx, tz, u_lat, u_depth)
                .unwrap_or((tx, tz));
            let dist = crate::dist_sq(x, z, lx, lz).sqrt();
            let flight = self.mortar_shell_flight_secs(&gun, dist);
            self.m66.rounds.push(EmplacementRound {
                defense_id: id,
                owner,
                team,
                x: lx,
                z: lz,
                delay_secs: flight,
                flight_secs: flight,
                kind: RoundKind::MortarAutoHe,
                shot_from: None,
            });
            let cycle = PIT_TUBE_CYCLE_SECS[tube];
            if tube == 0 {
                self.field_defenses[i].fire_cd = cycle;
            } else if let Some(t) = self.m74.second_tubes.get_mut(&id) {
                t.fire_cd = cycle;
            }
            shots.push(crate::ShotEvent {
                shooter_id: None,
                hardpoint: Some(tube as u8 + 1),
                from: (x, z),
                to: (lx, lz),
                team,
                is_cannon: true,
                hit: true,
                penetrated: true,
                is_sniper: false,
                sniper_kill: false,
                weapon_stem: crate::combat::weapon_stem::WeaponStem::EMPTY,
            });
        }
        shots
    }

    /// Words of the M74 state for [`SimWorld::state_hash`] (none without a second mortar).
    pub(crate) fn m74_hash_words(&self) -> Vec<u64> {
        self.m74
            .second_tubes
            .iter()
            .map(|(id, t)| {
                u64::from(*id)
                    ^ (u64::from(t.build_left.to_bits()) << 32)
                    ^ (u64::from(t.fire_cd.to_bits()) << 16)
                    ^ 0x7401_0000_0000_0000
            })
            .collect()
    }
}
