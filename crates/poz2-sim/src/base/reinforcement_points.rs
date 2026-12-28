//! Reinforcement radii and the USF Major's forward retreat point.
//!
//! * **Reinforcement (BUG-065).** `spawner_ext/reinforce_radius`: Soviet HQ and British HQ
//!   truck 30 m, Wehrmacht and OKW HQ 25 m, other base buildings 20 m (the USF HQ
//!   `rifle_command_mp` too), OKW trucks none; half-tracks 20 m, Sd.Kfz. 250 15 m, OKW
//!   Opel Blitz 25 m, ZiS-6 and WC51 ambulance 20 m. The sim used 24 m for every base
//!   building and 18 m for every half-track, and the reinforcement step ignored radio
//!   beacons, refunding a reinforcement bought there on the next tick.
//! * **Major retreat point (BUG-066).** `officer_retreat_point_mp` is a toggle: it holds
//!   the Major still (`move_enable_modifier` -1, a move interrupts it) and takes
//!   retreating squads after `initial_delay_time` 10 s. The sim fired it as a forced
//!   retreat on a target squad, which never happened, so no point was ever set.
//!
//! Retail numbers come from `AttribArchive.sga`, patch 4.0.24336.0.

use serde::{Deserialize, Serialize};
use crate::{PlayerId, SIM_TICK_HZ, SimWorld, Squad, SquadId, SquadRole, TeamId};

// ---- 3. reinforcement radii and the USF Major's retreat point -------------------------------

/// Distance a squad may drift past the retail reinforce radius before a queued
/// reinforcement is refunded (m): the squad centre shifts as each soldier joins.
pub const REINFORCE_STEP_SLACK_M: f32 = 2.0;

/// Retail `spawner_ext/reinforce_radius` of the base building `kind` of `faction` (m; 0:
/// none). Soviet HQ (`hq_mp`) and British HQ truck 30, Wehrmacht and OKW HQs 25, every
/// other base building 20 (the USF HQ is `rifle_command_mp`), the OKW trucks and base
/// bunkers 0. The sim used 24 m for every base building, OKW trucks included.
pub fn base_building_reinforce_radius(faction: crate::Faction, kind: crate::BuildingKind) -> f32 {
    use crate::BuildingKind as K;
    use crate::Faction as F;
    match (faction, kind) {
        (_, K::BaseBunker) => 0.0,
        (F::Soviet | F::British, K::Hq) => 30.0,
        (F::Wehrmacht | F::Okw, K::Hq) => 25.0,
        (F::Okw, _) => 0.0,
        _ => 20.0,
    }
}

/// How far the OKW Battlegroup HQ (`heavy_armor_support_mp`) reinforces once it does (m).
/// Its own radius is 0; `reinforce_radius_modifier` adds 25 in the home sector, and anywhere
/// in supply with a Battlegroup HQ upgrade.
pub const BATTLEGROUP_HQ_REINFORCE_M: f32 = 25.0;

/// How much longer the infantry of a player with a forward retreat point waits for each
/// replacement, wherever it stands: `base_building_retreat_point_mp`,
/// `forward_hq_retreat_point_mp`, `glider_retreat_point_mp` and `officer_retreat_point_mp`
/// all put `squad_reinforce_time` x1.75 on every infantry squad the player owns, for as long
/// as the point is on.
pub const FORWARD_RETREAT_REINFORCE_TIME: f32 = 1.75;

/// Transports that reinforce, by `sbps` stem (live `spawner_ext/reinforce_radius` of the
/// hull): Sd.Kfz. 250 15 m, OKW Opel Blitz 25 m, every other 20 m. Half-tracks that do
/// not reinforce in retail are listed at 0 (M15A1, M21 mortar, 250/7 mortar, 251/17,
/// 251/20, Stuka zu Fuss, SWS, ZiS-6 supply truck). The sim used 18 m for every
/// half-track and none of the trucks, carriers or the ambulance.
pub const RETAIL_TRANSPORT_REINFORCE_BY_SBPS: &[(&str, f32)] = &[
    ("m3_halftrack_squad_mp", 20.0),
    ("m3_halftrack_assault_mp", 20.0),
    ("m3_halftrack_squad_assault_mp", 20.0),
    ("aef_halftrack_squad_mp", 20.0),
    ("dodge_wc51_ambulance_squad_mp", 20.0),
    ("m3_halftrack_squad__resupply_mp", 20.0),
    ("m5_halftrack_squad_brits_mp", 20.0),
    ("universal_carrier_resupply", 20.0),
    ("infantry_250_halftrack_mp", 15.0),
    ("mechanized_250_halftrack_mp", 15.0),
    ("mechanized_250_halftrack_grenadiers_mp", 15.0),
    ("sdkfz_251_halftrack_squad_mp", 20.0),
    ("sdkfz_251_halftrack_squad_mp_2", 20.0),
    ("m5_halftrack_squad_mp", 20.0),
    ("m5_halftrack__assault_squad_mp", 20.0),
    ("zis_6_transport_truck_mp", 20.0),
    ("opel_blitz_squad_mp", 25.0),
    ("m15a1_aa_halftrack_squad_mp", 0.0),
    ("m21_mortar_halftrack_squad_mp", 0.0),
    ("mortar_250_halftrack_squad_mp", 0.0),
    ("mortar_250_halftrack_squad_westgerman_mp", 0.0),
    ("sdkfz_251_17_flak_halftrack_squad_mp", 0.0),
    ("sdkfz_251_20_ir_searchlight_halftrack_squad_mp", 0.0),
    ("sdkfz_251_wurfrahmen_40_halftrack_squad_mp", 0.0),
    ("sws_halftrack_squad_mp", 0.0),
    ("zis_6_supply_truck_mp", 0.0),
];

/// Reinforce radius of the transport `sq` (m; 0: it does not reinforce). A half-track
/// with no listed retail squad keeps the standard 20 m; a Quad .50 conversion none.
pub fn transport_reinforce_radius(sq: &Squad) -> f32 {
    if sq.models == 0 || sq.has_quad_fifty || sq.boarded_in.is_some() {
        return 0.0;
    }
    if let Some(&(_, r)) = RETAIL_TRANSPORT_REINFORCE_BY_SBPS
        .iter()
        .find(|(s, _)| *s == sq.retail_squad)
    {
        return r;
    }
    if sq.role == SquadRole::Halftrack {
        20.0
    } else {
        0.0
    }
}

/// `officer_retreat_point_mp`, the USF Major's Establish Retreat Point toggle.
pub const OFFICER_RETREAT_POINT_STEM: &str = "officer_retreat_point_mp";
/// Its `initial_delay_time`: the point takes retreating squads 10 s after it is set (s).
pub const OFFICER_RETREAT_POINT_DELAY_SECS: f32 = 10.0;
/// The Major stands still while the point is up (`move_enable_modifier` -1); a move order
/// interrupts it (`can_interrupt`). Formation shuffle up to this far keeps it (m).
const OFFICER_RETREAT_POINT_DRIFT_M: f32 = 1.5;

/// A USF Major's retreat point.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OfficerRetreatPoint {
    pub owner: PlayerId,
    pub x: f32,
    pub z: f32,
    /// First tick it takes retreating squads.
    pub active_tick: u64,
}

impl SimWorld {
    /// How far the finished base building `b` reinforces right now (m; 0: not at all).
    ///
    /// The OKW Battlegroup HQ does in its owner's base, and in the field, in supply, once it
    /// has its Mechanized upgrade or its Retreat Point: a squad that falls back on the
    /// forward headquarters fills its ranks there, whether the point is on or off
    /// ([`crate::SimCommand::SetForwardRetreat`]).
    pub fn building_reinforce_radius(&self, b: &crate::PlacedBuilding) -> f32 {
        use crate::BuildingTech as T;
        let Some(p) = self.players.get(b.owner as usize) else {
            return 0.0;
        };
        if p.faction == crate::Faction::Okw && b.kind == crate::BuildingKind::Barracks {
            let upgraded = self.has_building_tech(b.owner, T::OkwBattlegroupMechanized)
                || self.has_building_tech(b.owner, T::OkwRetreatPoint);
            let reinforces = self.point_in_player_base(b.owner, b.x, b.z)
                || (upgraded && self.point_in_team_supply(b.team, b.x, b.z));
            return if reinforces { BATTLEGROUP_HQ_REINFORCE_M } else { 0.0 };
        }
        base_building_reinforce_radius(p.faction, b.kind)
    }

    /// Whether `player_id` has a forward retreat point to switch on or off: the OKW Retreat
    /// Point researched, or a Forward Assembly with its own.
    pub fn has_forward_retreat(&self, player_id: PlayerId) -> bool {
        self.has_building_tech(player_id, crate::BuildingTech::OkwRetreatPoint)
            || self.field_defenses.iter().any(|d| {
                d.owner == player_id
                    && !d.destroyed
                    && self.forward_assembly_has(
                        d.id,
                        crate::base::forward_assembly::ForwardAssemblyUpgrade::RetreatPoint,
                    )
            })
    }

    /// Whether `player_id`'s squads may retreat to the forward point
    /// ([`Self::has_forward_retreat`]) at the moment.
    pub fn forward_retreat_enabled(&self, player_id: PlayerId) -> bool {
        self.has_forward_retreat(player_id) && !self.m66.forward_retreat_off.contains(&player_id)
    }

    /// Whether `player_id` pays for a forward retreat point now ([`FORWARD_RETREAT_REINFORCE_TIME`]):
    /// a Battlegroup HQ, Forward Assembly, glider or Major takes retreating squads.
    pub fn forward_retreat_slows_reinforcement(&self, player_id: PlayerId) -> bool {
        !self.okw_retreat_points(player_id).is_empty()
            || !self.forward_assembly_retreat_points(player_id).is_empty()
            || !self.officer_retreat_points(player_id).is_empty()
    }

    /// What multiplies the seconds each replacement for `sq` takes: bulletins, commander
    /// cards and the price of a forward retreat point. The order for the first soldier and the
    /// queue behind it both use it; the first used to miss the commander cards.
    pub(crate) fn squad_reinforce_time_factor(&self, sq: &Squad) -> f32 {
        let slowed = !sq.role.is_vehicle() && self.forward_retreat_slows_reinforcement(sq.owner);
        self.reinforce_time_mult(sq.owner, &sq.retail_squad) / self.m72_reinforce_speed(sq)
            * if slowed { FORWARD_RETREAT_REINFORCE_TIME } else { 1.0 }
    }

    pub(crate) fn set_forward_retreat(&mut self, player_id: PlayerId, enabled: bool) {
        if enabled {
            self.m66.forward_retreat_off.remove(&player_id);
        } else if self.has_forward_retreat(player_id) {
            self.m66.forward_retreat_off.insert(player_id);
        }
    }

    /// `player_id`'s Battlegroup HQs that take retreating squads now.
    pub fn okw_retreat_points(&self, player_id: PlayerId) -> Vec<(f32, f32)> {
        if !self.has_building_tech(player_id, crate::BuildingTech::OkwRetreatPoint)
            || self.m66.forward_retreat_off.contains(&player_id)
        {
            return Vec::new();
        }
        self.buildings
            .iter()
            .filter(|b| {
                b.owner == player_id && b.kind == crate::BuildingKind::Barracks && b.is_complete()
            })
            .map(|b| (b.x, b.z))
            .collect()
    }

    /// Whether a friendly base building, transport or construction within its retail reach
    /// (plus `slack` m) reinforces a squad of `team` at `(x, z)`. `exclude` skips one squad
    /// (the reinforcing squad itself).
    pub(crate) fn m50_reinforce_anchor_reaches(
        &self,
        team: TeamId,
        x: f32,
        z: f32,
        slack: f32,
        exclude: Option<SquadId>,
    ) -> bool {
        let reach = |ax: f32, az: f32, r: f32| {
            r > 0.0 && crate::dist_sq(x, z, ax, az) <= (r + slack) * (r + slack)
        };
        let building = self.buildings.iter().any(|b| {
            b.team == team
                && b.is_complete()
                && b.hp > 0.0
                && reach(b.x, b.z, self.building_reinforce_radius(b))
        });
        building
            || self.squads.values().any(|s| {
                // Milestone 63 (BUG-214): retail `reinforce_radius_modifier` of a rank
                // (half-tracks Vet 2: x1.2).
                s.team == team
                    && Some(s.id) != exclude
                    && reach(s.x, s.z, {
                        let r = transport_reinforce_radius(s);
                        if r > 0.0 && s.vet_level > 0 {
                            r * s.vet_mods().reinforce_radius_mult
                        } else {
                            r
                        }
                    })
            })
            || self
                .retail_reinforce_anchors()
                .iter()
                .any(|&(t, ax, az, r2)| t == team && reach(ax, az, r2.sqrt()))
    }

    /// Whether the squad may keep reinforcing where it stands: an anchor in reach (with
    /// [`REINFORCE_STEP_SLACK_M`]), or, for airborne squads, their radio beacon. The
    /// reinforcement step used to ignore radio beacons, so a paid reinforcement at a beacon
    /// was refunded on the next tick.
    pub(crate) fn m50_squad_keeps_reinforcing(&self, sq: &Squad) -> bool {
        self.m50_reinforce_anchor_reaches(sq.team, sq.x, sq.z, REINFORCE_STEP_SLACK_M, Some(sq.id))
            || self.radio_beacon_reinforces(sq)
    }

    /// Set the Major's retreat point where he stands (Establish Retreat Point).
    pub(crate) fn m50_establish_retreat_point(&mut self, squad_id: SquadId) -> bool {
        let delay = (OFFICER_RETREAT_POINT_DELAY_SECS * SIM_TICK_HZ as f32).round() as u64;
        let tick = self.tick;
        let Some(sq) = self.squads.get_mut(&squad_id) else {
            return false;
        };
        sq.waypoints.clear();
        sq.target_pos = None;
        sq.cur_speed = 0.0;
        let point = OfficerRetreatPoint {
            owner: sq.owner,
            x: sq.x,
            z: sq.z,
            active_tick: tick + delay,
        };
        self.m50.retreat_points.insert(squad_id, point);
        true
    }

    /// Fold the Major's retreat point and switch his toggle off.
    pub(crate) fn m50_fold_retreat_point(&mut self, squad_id: SquadId) {
        if self.m50.retreat_points.remove(&squad_id).is_some()
            && let Some(s) = self.m23.squads.get_mut(&squad_id)
        {
            s.active_toggles.remove(OFFICER_RETREAT_POINT_STEM);
        }
    }

    pub(crate) fn m50_step_retreat_points(&mut self) {
        let r2 = OFFICER_RETREAT_POINT_DRIFT_M * OFFICER_RETREAT_POINT_DRIFT_M;
        let folded: Vec<SquadId> = self
            .m50
            .retreat_points
            .iter()
            .filter(|(id, p)| {
                let holds = self.squads.get(id).is_some_and(|s| {
                    s.models > 0
                        && !s.retreating
                        && s.boarded_in.is_none()
                        && s.target_pos.is_none()
                        && s.waypoints.is_empty()
                        && crate::dist_sq(s.x, s.z, p.x, p.z) <= r2
                });
                let toggled = self
                    .m23
                    .squads
                    .get(id)
                    .is_some_and(|k| k.active_toggles.contains(OFFICER_RETREAT_POINT_STEM));
                !(holds && toggled)
            })
            .map(|(id, _)| *id)
            .collect();
        for id in folded {
            self.m50_fold_retreat_point(id);
        }
    }

    /// `player_id`'s Major retreat points that take retreating squads now.
    pub fn officer_retreat_points(&self, player_id: PlayerId) -> Vec<(f32, f32)> {
        self.m50
            .retreat_points
            .values()
            .filter(|p| p.owner == player_id && self.tick >= p.active_tick)
            .map(|p| (p.x, p.z))
            .collect()
    }
}
