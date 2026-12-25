//! Milestone 21, lane A: the retail rules JD asked for after playing M20.
//!
//! - Reinforce cancel with a full refund, an explicit vault over light cover, the Conscript
//!   tripwire flare and the PaK 40's Target Weak Point.
//! - Walk-on call-ins enter from outside the playable rect and take no orders until in.
//! - Player orders are clamped inside the playable rect.
//! - Soviet team weapons crew six; Conscript 7-man rules; Conscript sandbags are twice as
//!   wide; the T-34/85, KV-1 and KV-8 train at the Soviet Tank Depot once the commander
//!   unlocks them; a wrecked HQ stays a husk until engineers repair it to full health.
//!
//! Retail numbers come from `AttribArchive.sga` 4.0.24336.0 (paths beside each constant).

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::protocol::{
    BuildingKind, CommanderSquadUpgrade, Faction, FieldDefenseKind, RetailRosterUnit, SimCommand,
    SquadRole, SquadUpgrade,
};
use crate::{
    DamageSource, PlayerId, ReconReveal, SIM_DT, SimWorld, Squad, SquadId, TeamId, TickerKind,
    dist_sq, is_crewed_weapon,
};

/// Extra sight of a garrisoned squad (m). Retail authors no `hold_ext` sight field; JD's
/// brief asks for 10-12 m and the renderer's fog already adds 12 m from the building.
pub const GARRISON_SIGHT_BONUS_M: f32 = 12.0;

/// Explicit vault over a fence or sandbag line (s).
pub const VAULT_COVER_SECS: f32 = 0.75;
/// A vault starts only when the squad is this close to the cover it hops (m).
pub const VAULT_COVER_REACH_M: f32 = 6.0;
/// Farthest a vault carries the squad (m).
pub const VAULT_COVER_MAX_HOP_M: f32 = 8.0;

/// `fieldcraft_trip_flare_mp`: 15 munitions, 30 s recharge, 4 m range, veterancy 1.
pub const TRIPWIRE_FLARE_COST_MUN: f32 = 15.0;
pub const TRIPWIRE_FLARE_RECHARGE_SECS: f32 = 30.0;
pub const TRIPWIRE_FLARE_PLANT_RANGE_M: f32 = 4.0;
/// An enemy squad this close trips the wire (m).
pub const TRIPWIRE_FLARE_TRIGGER_M: f32 = 2.5;
/// `fieldcraft_mine_mp`: 80 damage within 2 m, one soldier at most.
pub const TRIPWIRE_FLARE_DAMAGE: f32 = 80.0;
pub const TRIPWIRE_FLARE_DAMAGE_RADIUS_M: f32 = 2.0;
/// The flare lights this much ground for the planter's team (m, s). Retail
/// `flare_fire_mp` burns 5 s plus a 3 s action; the radius is this build's estimate.
pub const TRIPWIRE_FLARE_REVEAL_RADIUS_M: f32 = 30.0;
pub const TRIPWIRE_FLARE_REVEAL_SECS: f32 = 8.0;

/// `pak40_target_weak_point_mp`: 30 munitions, 45 m, 30 s recharge, veterancy 1, 2 s aim,
/// penetration x10, `vehicle_crew_shocked` for 5 s.
pub const TARGET_WEAK_POINT_COST_MUN: f32 = 30.0;
pub const TARGET_WEAK_POINT_RANGE_M: f32 = 45.0;
pub const TARGET_WEAK_POINT_RECHARGE_SECS: f32 = 30.0;
pub const TARGET_WEAK_POINT_AIM_SECS: f32 = 2.0;
pub const TARGET_WEAK_POINT_STUN_SECS: f32 = 5.0;

/// Soviet MG, AT gun, mortar and howitzer crews (`m1910_maxim`, `pm-41`, `zis-3`
/// loadouts list six soldiers).
pub const SOVIET_TEAM_WEAPON_CREW: u32 = 6;

/// Half length of a sandbag fence piece (m): the retail German, OKW and British fence
/// simbox half extent `x 2.46` (a 4.92 m piece; Milestone 52, BUG-079, was 2.4). Walls
/// take their own blueprint's simbox ([`SimWorld::sandbag_half_len`]).
pub const SANDBAG_HALF_LEN_M: f32 = crate::m52::FENCE_SANDBAG_HALF_LEN_M;
/// Conscript sandbags are the retail Soviet wall, twice as wide: `sand_bag_soviet_mp`
/// simbox half extent `x 4.8`, a 9.6 m wall.
pub const CONSCRIPT_SANDBAG_HALF_LEN_M: f32 = crate::m52::WALL_SANDBAG_HALF_LEN_M;

/// Walk-on call-ins appear `speed * WALK_ON_LEAD_SECS` (3 s, Milestone 39; 4.5 s and up
/// to 16 m before) metres outside the playable edge, within these.
pub const WALK_ON_MIN_OUTSIDE_M: f32 = 6.0;
pub const WALK_ON_MAX_OUTSIDE_M: f32 = 10.0;
/// Player orders land at least this far inside the playable edge (m).
pub const COMMAND_CLAMP_INSET_M: f32 = 2.0;

/// A tripwire flare a Conscript squad planted ([`SimWorld::tripwire_flares`]).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TripwireFlare {
    pub id: u32,
    pub owner: PlayerId,
    pub team: TeamId,
    pub x: f32,
    pub z: f32,
    /// Seconds the flare still burns once tripped; `None` while the wire is set.
    pub burning_secs: Option<f32>,
}

/// One squad vaulting cover.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
struct Vault {
    from: (f32, f32),
    to: (f32, f32),
    elapsed: f32,
    /// Seconds it takes ([`vault_secs`]).
    #[serde(default = "shortest_vault")]
    secs: f32,
    /// The squad's route when it took off. A different one at the landing is a new order's.
    #[serde(default)]
    route: Vec<(f32, f32)>,
}

/// One walk-on squad still outside the playable rect.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub(crate) struct WalkOn {
    entry: (f32, f32),
    waypoints: Vec<(f32, f32)>,
    /// Ticks the squad has waited at its entry for the last of its men.
    #[serde(default)]
    waited: u32,
    /// It came to its entry this tick; its own way begins with the next.
    #[serde(default)]
    done: bool,
}

/// How far (m) a unit comes in a tick on its way in from off the map.
fn walk_on_step(sq: &Squad) -> f32 {
    sq.speed.max(2.0) * SIM_DT
}

fn shortest_vault() -> f32 {
    VAULT_COVER_SECS
}

/// Milestone 85 (BUG-561): the middle of `sq` goes the `hop` metres over a wall at the squad's
/// own pace, in whole ticks. It took 0.75 s for any distance up to eight metres.
fn vault_secs(sq: &Squad, hop: f32) -> f32 {
    let pace = if sq.is_suppressed() {
        sq.speed * crate::SUPPRESSED_SPEED_MULT
    } else {
        sq.speed.max(sq.cur_speed)
    };
    ((hop / pace.max(1.0) / SIM_DT).round() * SIM_DT).max(VAULT_COVER_SECS)
}

/// `sq` sets out over a wall to `to` and goes on along `route` from there. Milestone 85
/// (BUG-559): it keeps its route on the way. A squad without one has arrived: its next Shift
/// order began, and whatever it was told in the air was wiped.
fn take_off(sq: &mut Squad, to: (f32, f32), route: Vec<(f32, f32)>) -> Vault {
    let from = (sq.x, sq.z);
    let secs = vault_secs(sq, dist_sq(from.0, from.1, to.0, to.1).sqrt());
    sq.waypoints = if route.is_empty() { vec![to] } else { route };
    sq.target_pos = sq.waypoints.first().copied();
    sq.vault_timer = secs;
    sq.facing_yaw = (to.0 - from.0).atan2(to.1 - from.1);
    Vault {
        from,
        to,
        elapsed: 0.0,
        secs,
        route: sq.waypoints.clone(),
    }
}

/// Longest a squad waits where it comes onto the map for its men to be in too (ticks).
const WALK_ON_WAIT_TICKS: u32 = 3 * crate::SIM_TICK_HZ;

/// Lane A's private per-match state.
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub(crate) struct M21State {
    /// Manpower paid for each queued reinforcement, oldest first.
    reinforce_paid: BTreeMap<SquadId, Vec<f32>>,
    vaults: BTreeMap<SquadId, Vault>,
    /// Where the middle of each squad stood that a vault has carried on in this tick.
    #[serde(skip)]
    carried: BTreeMap<SquadId, (f32, f32)>,
    pub(crate) walk_ons: BTreeMap<SquadId, WalkOn>,
    /// Sandbag walls Conscripts built.
    wide_sandbags: BTreeSet<u32>,
    flare_recharge: BTreeMap<SquadId, f32>,
    pending_flares: BTreeMap<SquadId, (f32, f32)>,
    weak_point_recharge: BTreeMap<SquadId, f32>,
    /// PaK 40s aiming a Target Weak Point shell: `(target, seconds left)`.
    weak_point_aim: BTreeMap<SquadId, (SquadId, f32)>,
    next_flare_id: u32,
    /// Set while a Molotov's flame splash runs through the blast code (no explosion).
    pub(crate) flame_splash: bool,
}

impl M21State {
    /// The squads a vault has carried on in this tick, and where the middle of each stood
    /// before that.
    pub(crate) fn carried(&self) -> &BTreeMap<SquadId, (f32, f32)> {
        &self.carried
    }
}

/// Commander tanks Soviet players train at the Tank Depot once unlocked. Retail does the
/// same: `tank_depot_mp` `spawner_ext` lists all three behind their unlock upgrade
/// (BUG-278). The other armies' commander units are [`crate::m69_roster::COMMANDER_BUILDS`].
pub static COMMANDER_T4_ROSTER: &[RetailRosterUnit] = &[
    RetailRosterUnit {
        faction: Faction::Soviet,
        sbps: "t_34_85_squad_mp",
        sbps_path: "attrib/sbps/races/soviet/vehicles/t_34_squad/t_34_85_squad_mp.rgd",
        name: "T-34/85 Medium Tank",
        role: SquadRole::LightTank,
        building: BuildingKind::TankDepot,
        requires: None,
        manpower: 380.0,
        munitions: 0.0,
        fuel: 130.0,
        popcap: 14,
        build_secs: 45.0,
        models: 1,
    },
    RetailRosterUnit {
        faction: Faction::Soviet,
        sbps: "kv-1_commander_mp",
        sbps_path: "attrib/sbps/races/soviet/vehicles/kv-1/kv-1_commander_mp.rgd",
        name: "KV-1 Heavy Tank",
        role: SquadRole::LightTank,
        building: BuildingKind::TankDepot,
        requires: None,
        manpower: 420.0,
        munitions: 0.0,
        fuel: 145.0,
        popcap: 16,
        build_secs: 60.0,
        models: 1,
    },
    RetailRosterUnit {
        faction: Faction::Soviet,
        sbps: "kv-8_mp",
        sbps_path: "attrib/sbps/races/soviet/vehicles/kv-8/kv-8_mp.rgd",
        name: "KV-8 Flamethrower Tank",
        role: SquadRole::LightTank,
        building: BuildingKind::TankDepot,
        requires: None,
        manpower: 390.0,
        munitions: 0.0,
        fuel: 145.0,
        popcap: 14,
        build_secs: 55.0,
        models: 1,
    },
];

/// The commander passive (`attrib/commander_ability/soviet/commander/passive/...`) that
/// unlocks a [`COMMANDER_T4_ROSTER`] unit.
pub fn commander_t4_unlock(sbps: &str) -> Option<&'static str> {
    match sbps {
        "t_34_85_squad_mp" => Some("t34_85_unlock"),
        "kv-1_commander_mp" => Some("kv1_unlock"),
        "kv-8_mp" => Some("kv-8_unlock"),
        _ => None,
    }
}

/// A [`COMMANDER_T4_ROSTER`] unit by squad blueprint.
pub fn commander_t4_unit(sbps: &str) -> Option<&'static RetailRosterUnit> {
    COMMANDER_T4_ROSTER.iter().find(|u| u.sbps == sbps)
}

/// A conscript squad (`conscript_squad_mp`, or its display name).
pub fn is_conscript_squad(sq: &Squad) -> bool {
    let key = format!("{} {}", sq.retail_squad, sq.display_name).to_ascii_lowercase();
    key.contains("conscript")
}

/// Whether sandbag walls this squad lays are Conscript walls, twice as wide
/// ([`CONSCRIPT_SANDBAG_HALF_LEN_M`]). The renderer asks this to space and draw a drag.
pub fn lays_wide_sandbags(sq: &Squad) -> bool {
    is_conscript_squad(sq)
}

/// A PaK 40 crew (`pak40_75mm_at_gun_squad_mp`).
pub fn is_pak40_squad(sq: &Squad) -> bool {
    let key = format!("{} {}", sq.retail_squad, sq.display_name).to_ascii_lowercase();
    key.contains("pak40") || key.contains("pak 40") || key.contains("pak_40")
}

/// A ZiS-3 crew (`m1942_zis-3_76mm_at_gun_squad_mp`).
pub fn is_zis3_squad(sq: &Squad) -> bool {
    let key = format!("{} {}", sq.retail_squad, sq.display_name).to_ascii_lowercase();
    key.contains("zis")
}

/// A crewed howitzer (ML-20, B-4, leFH 18, M1 Pack Howitzer, 25-pounder).
pub fn is_howitzer_squad(sq: &Squad) -> bool {
    let key = format!("{} {}", sq.retail_squad, sq.display_name).to_ascii_lowercase();
    [
        "howitzer",
        "ml-20",
        "ml_20",
        "b-4",
        "b4_",
        "le_fh",
        "lefh",
        "25_pounder",
        "25-pounder",
    ]
    .iter()
    .any(|n| key.contains(n))
}

/// MG, AT gun, mortar or howitzer: a team weapon whose Soviet crew is six.
pub fn is_soviet_crew_weapon(sq: &Squad) -> bool {
    !sq.role.is_vehicle()
        && (matches!(
            sq.role,
            SquadRole::MachineGun | SquadRole::AtGun | SquadRole::Mortar
        ) || is_howitzer_squad(sq))
}

/// The 7-man upgrade is barred from a Conscript squad that already carries a slot weapon or
/// the commander PPsH / PTRS package (JD's rule).
pub fn seven_man_blocked(sq: &Squad) -> bool {
    let conscript_like = sq.role == SquadRole::LineInfantry
        && !sq.display_name.to_ascii_lowercase().contains("guard");
    if !conscript_like {
        return false;
    }
    let ppsh_ptrs = |u: &CommanderSquadUpgrade| {
        matches!(
            u,
            CommanderSquadUpgrade::ConscriptPpsh | CommanderSquadUpgrade::ConscriptPtrs
        )
    };
    !sq.slot_weapons.is_empty()
        || sq.weapon_slots_used > 0
        || sq.commander_upgrades.iter().any(ppsh_ptrs)
        || sq
            .pending_commander_upgrade
            .as_ref()
            .is_some_and(|(u, _)| ppsh_ptrs(u))
        || sq
            .squad_upgrades
            .iter()
            .any(|u| matches!(u, SquadUpgrade::Ptrs))
}

impl SimWorld {
    // ---------------------------------------------------------------- queries

    /// A walk-on call-in still outside the playable rect. It takes no orders until in.
    pub fn is_entering_battlefield(&self, squad: &Squad) -> bool {
        self.m21.walk_ons.contains_key(&squad.id)
            || squad.x.abs() > self.playable_width * 0.5
            || squad.z.abs() > self.playable_height * 0.5
    }

    /// Sight radius a squad sees with: garrisoned squads add [`GARRISON_SIGHT_BONUS_M`].
    pub fn effective_sight_radius(&self, sq: &Squad) -> f32 {
        // SU-85 Focused Sight: all-round sight shrinks to the retail cone start radius; the
        // cone itself is [`SimWorld::squad_focused_sight_cone`] (Milestone 26).
        if self.m26.focused_sight.contains(&sq.id) {
            return crate::m26::FOCUSED_SIGHT_INNER_RADIUS_M.min(sq.effective_vision_radius());
        }
        if sq.garrisoned_in.is_some() {
            sq.vision_radius + sq.m86.sight_add + GARRISON_SIGHT_BONUS_M
        } else {
            // Optics Damaged (Milestone 33) cuts a vehicle's sight to 12 m until repaired.
            sq.effective_vision_radius()
        }
    }

    /// Half length of field defense `defense_id` when it is a sandbag wall (m).
    pub fn sandbag_half_len(&self, defense_id: u32) -> f32 {
        if self.m21.wide_sandbags.contains(&defense_id) {
            return CONSCRIPT_SANDBAG_HALF_LEN_M;
        }
        // Milestone 52 (BUG-079): the retail simbox of the wall's blueprint.
        self.field_defenses
            .iter()
            .find(|d| d.id == defense_id && d.kind == crate::protocol::FieldDefenseKind::Sandbags)
            .map_or(SANDBAG_HALF_LEN_M, |d| {
                self.retail_sandbag_half_extents(d).0
            })
    }

    /// Half depth (m) across sandbag wall `defense_id`: its blueprint's retail simbox.
    pub fn sandbag_half_depth(&self, defense_id: u32) -> f32 {
        self.field_defenses
            .iter()
            .find(|d| d.id == defense_id && d.kind == crate::protocol::FieldDefenseKind::Sandbags)
            .map_or(crate::m52::FENCE_SANDBAG_HALF_DEPTH_M, |d| {
                self.retail_sandbag_half_extents(d).1
            })
    }

    /// Whether sandbag wall `defense_id` is a Conscript's (the Soviet wall).
    pub fn sandbag_is_conscript_wall(&self, defense_id: u32) -> bool {
        self.m21.wide_sandbags.contains(&defense_id)
    }

    /// Commander tanks `player_id` may train at the Tank Depot now: its locked-in commander
    /// carries the unlock and its command points reach the unlock's cost (or it bought it).
    pub fn unlocked_t4_commander_units(
        &self,
        player_id: PlayerId,
    ) -> Vec<&'static RetailRosterUnit> {
        COMMANDER_T4_ROSTER
            .iter()
            .filter(|u| self.commander_build_block(player_id, u.sbps).is_none())
            .collect()
    }

    /// Manpower one queued reinforcement costs `squad_id` and the seconds it takes.
    pub(crate) fn reinforce_cost_and_time(
        &self,
        faction: Faction,
        squad_id: SquadId,
    ) -> (f32, f32) {
        self.squads
            .get(&squad_id)
            .map(|s| {
                // Milestone 36: the squad's own retail blueprint (body ebps
                // `cost_ext.time_cost` scaled by sbps `squad_reinforce_ext.time_cost_percentage`),
                // not the generic blueprint of its role.
                // M75 (BUG-408): a captured gun reinforces at its capturer crew's price.
                let stem = s.crew_stem();
                if self.stats.live_squads.contains(stem)
                    && let Some(bp) = self.stats.retail_unit_blueprint(stem)
                    && bp.reinforce_cost_mp > 0.0
                    && bp.reinforce_time_per_model_secs > 0.0
                {
                    // Milestone 63 (BUG-214): retail `squad_cost_manpower_modifier` of a
                    // rank cuts the price of each soldier (Royal Engineers Vet 3: 26 -> 23).
                    let vet = if s.vet_level > 0 || s.upgrade_mods.is_some() {
                        s.vet_mods().squad_cost_mp_mult
                    } else {
                        1.0
                    };
                    return (bp.reinforce_cost_mp * vet, bp.reinforce_time_per_model_secs);
                }
                let bp = self
                    .stats
                    .get_for_faction(s.crew_faction.unwrap_or(faction), s.role);
                let cost = if bp.reinforce_cost_mp > 0.1 {
                    bp.reinforce_cost_mp
                } else if bp.models <= 1 {
                    30.0
                } else {
                    (0.5 * bp.cost_mp / bp.models as f32).clamp(18.0, 42.0)
                };
                (cost, bp.reinforce_time_per_model_secs.max(4.0))
            })
            .unwrap_or((25.0, 5.0))
    }

    pub(crate) fn note_reinforce_paid(&mut self, squad_id: SquadId, cost: f32) {
        self.m21
            .reinforce_paid
            .entry(squad_id)
            .or_default()
            .push(cost);
    }

    // ---------------------------------------------------------------- command gate

    /// Player orders pass through here: walk-on squads refuse them, coordinates are clamped
    /// inside the playable rect, and the HQ / 7-man rules turn orders away. `None` drops it.
    #[allow(
        clippy::only_used_in_recursion,
        reason = "the gate itself is player-agnostic; the issuing player stays in its signature for the caller and tests"
    )]
    pub(crate) fn m21_sanitize_command(
        &self,
        player_id: PlayerId,
        cmd: &SimCommand,
    ) -> Option<SimCommand> {
        if let SimCommand::Queued(inner) = cmd {
            return self
                .m21_sanitize_command(player_id, inner)
                .map(|c| SimCommand::Queued(Box::new(c)));
        }
        if let Some(id) = cmd.squad_id()
            && let Some(sq) = self.squads.get(&id)
            && self.is_entering_battlefield(sq)
        {
            return None;
        }
        let hw = (self.playable_width * 0.5 - COMMAND_CLAMP_INSET_M).max(0.0);
        let hh = (self.playable_height * 0.5 - COMMAND_CLAMP_INSET_M).max(0.0);
        let cl = |x: &mut f32, z: &mut f32| {
            if x.is_finite() {
                *x = x.clamp(-hw, hw);
            }
            if z.is_finite() {
                *z = z.clamp(-hh, hh);
            }
        };
        let mut out = cmd.clone();
        // Milestone 60 (BUG-166): a target that is not a number is no order at all.
        if !crate::m60::command_points_finite(&out) {
            return None;
        }
        match &mut out {
            SimCommand::BuildStructure { kind: BuildingKind::Hq, .. } => return None,
            SimCommand::UpgradeSquad { squad_id, upgrade: SquadUpgrade::SevenMan } => {
                if self.squads.get(squad_id).is_some_and(seven_man_blocked) {
                    return None;
                }
            }
            SimCommand::UpgradeSquadCommander { squad_id, upgrade, .. }
                if matches!(
                    upgrade,
                    CommanderSquadUpgrade::ConscriptPpsh | CommanderSquadUpgrade::ConscriptPtrs
                ) && self.squads.get(squad_id).is_some_and(|s| s.has_seven_man) =>
            {
                return None;
            }
            SimCommand::Move { x, z, .. }
            | SimCommand::AttackMove { x, z, .. }
            | SimCommand::ReverseMove { x, z, .. }
            | SimCommand::BuildStructure { x, z, .. }
            | SimCommand::BuildFieldDefense { x, z, .. }
            | SimCommand::SetRallyPoint { x, z, .. }
            | SimCommand::SetBuildingRally { x, z, .. }
            | SimCommand::SetBuildingRallyPoint { x, z, .. }
            | SimCommand::PlaceRadioBeacon { x, z, .. }
            | SimCommand::VaultCover { x, z, .. }
            | SimCommand::PlantTripwireFlare { x, z, .. }
            // Milestone 60 (BUG-166): every other order with a ground target stays on the
            // map too (fire, throws, barrages, abilities, call-ins, constructions, pings).
            | SimCommand::BuildRetailConstruction { x, z, .. }
            | SimCommand::AttackGround { x, z, .. }
            | SimCommand::ThrowSmoke { x, z, .. }
            | SimCommand::ThrowGrenade { x, z, .. }
            | SimCommand::ThrowAtGrenade { x, z, .. }
            | SimCommand::UseCommanderAbility { x, z, .. }
            | SimCommand::UseRetailCommanderAbility { x, z, .. }
            | SimCommand::Barrage { x, z, .. }
            | SimCommand::FireBaseArtillery { x, z, .. }
            | SimCommand::CallOffMapDirectional { x, z, .. }
            | SimCommand::VaultBarrier { x, z, .. } => cl(x, z),
            SimCommand::CreepingBarrage { start_x, start_z, end_x, end_z, .. }
            | SimCommand::UseDirectionalCommanderAbility { start_x, start_z, end_x, end_z, .. } => {
                cl(start_x, start_z);
                cl(end_x, end_z);
            }
            SimCommand::ActivateSquadAbility { target_x, target_z, end_x, end_z, .. } => {
                cl(target_x, target_z);
                if let (Some(ex), Some(ez)) = (end_x.as_mut(), end_z.as_mut()) {
                    cl(ex, ez);
                }
            }
            SimCommand::QueueOrder {
                order:
                    crate::protocol::QueuedOrder::Move { x, z, .. }
                    | crate::protocol::QueuedOrder::AttackMove { x, z }
                    | crate::protocol::QueuedOrder::ReverseMove { x, z }
                    | crate::protocol::QueuedOrder::BuildFieldDefense { x, z, .. },
                ..
            } => cl(x, z),
            _ => {}
        }
        Some(out)
    }

    /// After a command ran: note which sandbag walls Conscripts just laid.
    pub(crate) fn m21_after_command(&mut self, cmd: &SimCommand, defenses_before: usize) {
        let SimCommand::BuildFieldDefense { squad_id, .. } = cmd else {
            return;
        };
        let conscript = self.squads.get(squad_id).is_some_and(lays_wide_sandbags);
        if !conscript {
            return;
        }
        let new_ids: Vec<u32> = self.field_defenses
            [defenses_before.min(self.field_defenses.len())..]
            .iter()
            .filter(|d| d.kind == FieldDefenseKind::Sandbags)
            .map(|d| d.id)
            .collect();
        self.m21.wide_sandbags.extend(new_ids);
    }

    /// The four lane-A commands.
    pub(crate) fn m21_apply_command(&mut self, player_id: PlayerId, cmd: &SimCommand) {
        match *cmd {
            SimCommand::CancelReinforce { squad_id } => self.cancel_reinforce(player_id, squad_id),
            SimCommand::VaultCover { squad_id, x, z } => {
                self.order_vault_cover(player_id, squad_id, x, z)
            }
            SimCommand::PlantTripwireFlare { squad_id, x, z } => {
                self.order_tripwire_flare(player_id, squad_id, x, z)
            }
            SimCommand::TargetWeakPoint {
                squad_id,
                target_id,
            } => self.order_target_weak_point(player_id, squad_id, target_id),
            _ => {}
        }
    }

    fn cancel_reinforce(&mut self, player_id: PlayerId, squad_id: SquadId) {
        let Some(faction) = self.players.get(player_id as usize).map(|p| p.faction) else {
            return;
        };
        let queued = self
            .squads
            .get(&squad_id)
            .filter(|s| s.owner == player_id)
            .map_or(0, |s| s.reinforce_queue);
        if queued == 0 {
            return;
        }
        let paid = self
            .m21
            .reinforce_paid
            .get_mut(&squad_id)
            .and_then(Vec::pop)
            .unwrap_or_else(|| self.reinforce_cost_and_time(faction, squad_id).0);
        self.players[player_id as usize].resources.manpower += paid;
        if let Some(sq) = self.squads.get_mut(&squad_id) {
            sq.reinforce_queue -= 1;
            if sq.reinforce_queue == 0 {
                sq.reinforce_timer_secs = 0.0;
                sq.reinforce_timer_total_secs = 0.0;
            }
            let (x, z) = (sq.x, sq.z);
            self.push_ticker(x, z, format!("+{paid:.0} MP REFUNDED"), TickerKind::Xp);
        }
    }

    fn order_vault_cover(&mut self, player_id: PlayerId, squad_id: SquadId, x: f32, z: f32) {
        let Some(sq) = self.squads.get(&squad_id) else {
            return;
        };
        if sq.owner != player_id
            || sq.models == 0
            || sq.role.is_vehicle()
            || is_crewed_weapon(sq.role)
            || sq.retreating
            || sq.garrisoned_in.is_some()
            || sq.boarded_in.is_some()
            || self.m21.vaults.contains_key(&squad_id)
        {
            return;
        }
        let (sx, sz) = (sq.x, sq.z);
        let hop = dist_sq(sx, sz, x, z).sqrt();
        if hop < 0.5 {
            return;
        }
        // Clip the hop to its maximum length.
        let k = (VAULT_COVER_MAX_HOP_M / hop).min(1.0);
        let to = (sx + (x - sx) * k, sz + (z - sz) * k);
        // Milestone 60 (BUG-165): over any map wall retail gives `vaultable_ext` (a low
        // stone wall is heavy cover and vaults too), never over one it does not.
        let map_wall = self
            .nav
            .vaultable_wall_crossed((sx, sz), to)
            .is_some_and(|(_, hit)| dist_sq(hit.0, hit.1, sx, sz) <= VAULT_COVER_REACH_M.powi(2));
        if !(map_wall || self.vaultable_cover_between((sx, sz), to))
            || self.nav.foot_wall_crossed_pad((sx, sz), to, true, 0.05)
        {
            return;
        }
        self.release_garrison_for_order(player_id, squad_id);
        if let Some(sq) = self.squads.get_mut(&squad_id) {
            sq.capturing_point = None;
            sq.cur_speed = 0.0;
            let v = take_off(sq, to, Vec::new());
            self.m21.vaults.insert(squad_id, v);
            self.m60.hop_trails.remove(&squad_id);
        }
    }

    /// Milestone 55: `squad_id`'s vault in progress (`from`, `to`, how much of it is done).
    #[allow(
        clippy::type_complexity,
        reason = "tuple result, destructured at its few call sites"
    )]
    pub(crate) fn m21_vault(&self, squad_id: SquadId) -> Option<((f32, f32), (f32, f32), f32)> {
        self.m21
            .vaults
            .get(&squad_id)
            .map(|v| (v.from, v.to, (v.elapsed / v.secs).clamp(0.0, 1.0)))
    }

    /// Milestone 55: start a vault from `from` to `to` straight away (the caller already
    /// checked the wall); from there the squad goes on along `route`. The hop is clipped to
    /// [`VAULT_COVER_MAX_HOP_M`].
    pub(crate) fn m21_begin_vault(
        &mut self,
        squad_id: SquadId,
        from: (f32, f32),
        to: (f32, f32),
        route: Vec<(f32, f32)>,
    ) {
        if self.m21.vaults.contains_key(&squad_id) {
            return;
        }
        // BUG-452 (M79): backstop for every vault path: none lands in barbed wire the squad
        // is not already standing in. Vaulting out of wire stays allowed.
        if self.m79_vault_lands_in_wire(from, to) {
            return;
        }
        let hop = dist_sq(from.0, from.1, to.0, to.1).sqrt();
        if hop < 0.05 {
            return;
        }
        let k = (VAULT_COVER_MAX_HOP_M / hop).min(1.0);
        let to = (from.0 + (to.0 - from.0) * k, from.1 + (to.1 - from.1) * k);
        let Some(sq) = self.squads.get_mut(&squad_id) else {
            return;
        };
        sq.x = from.0;
        sq.z = from.1;
        let v = take_off(sq, to, route);
        self.m21.vaults.insert(squad_id, v);
        // One step a tick: it may just have landed behind the wall before this one.
        if !self.m21.carried.contains_key(&squad_id) {
            self.carry_over(squad_id);
        }
    }

    /// Milestone 85 (BUG-559): a squad that got an order on its way over a wall sets out on
    /// it from where it landed; the route it was given began in the air.
    fn go_on_from_landing(&mut self, squad_id: SquadId, v: &Vault) {
        let Some(sq) = self.squads.get_mut(&squad_id) else {
            return;
        };
        let (Some(&goal), agent) = (sq.waypoints.last(), sq.nav_agent()) else {
            return;
        };
        if sq.waypoints == v.route {
            return;
        }
        let way = self.nav.find_path_for(sq.x, sq.z, goal.0, goal.1, agent);
        if !way.is_empty() {
            sq.target_pos = way.first().copied();
            sq.waypoints = way;
        }
    }

    /// Light cover (fences, low walls) or a sandbag wall crosses the hop, close to its start.
    fn vaultable_cover_between(&self, from: (f32, f32), to: (f32, f32)) -> bool {
        let (dx, dz) = (to.0 - from.0, to.1 - from.1);
        let len = (dx * dx + dz * dz).sqrt().max(0.01);
        let samples = (len / 0.4).ceil() as usize;
        let near_start =
            |px: f32, pz: f32| dist_sq(px, pz, from.0, from.1) <= VAULT_COVER_REACH_M.powi(2);
        let objects = &self.map.cover.objects;
        for i in 0..=samples {
            let t = i as f32 / samples as f32;
            let (px, pz) = (from.0 + dx * t, from.1 + dz * t);
            if !near_start(px, pz) {
                break;
            }
            let light = objects.iter().any(|o| {
                o.destructible && !o.blocks_infantry && o.level == 1 && {
                    let (ox, oz) = (px - o.x, pz - o.z);
                    (ox * o.tangent_x + oz * o.tangent_z).abs() <= o.half_len + 0.2
                        && (ox * o.normal_x + oz * o.normal_z).abs() <= o.half_depth + 0.4
                }
            });
            let sandbag = self.field_defenses.iter().any(|d| {
                d.kind == FieldDefenseKind::Sandbags && !d.destroyed && {
                    let (tx, tz) = crate::protocol::defense_axis(d.yaw);
                    let (nx, nz) = crate::protocol::defense_normal(d.yaw);
                    let (ox, oz) = (px - d.x, pz - d.z);
                    (ox * tx + oz * tz).abs() <= self.sandbag_half_len(d.id)
                        && (ox * nx + oz * nz).abs() <= 0.9
                }
            });
            if light || sandbag {
                return true;
            }
        }
        false
    }

    fn order_tripwire_flare(&mut self, player_id: PlayerId, squad_id: SquadId, x: f32, z: f32) {
        let Some(sq) = self.squads.get(&squad_id) else {
            return;
        };
        if sq.owner != player_id
            || !is_conscript_squad(sq)
            || sq.vet_level < 1
            || sq.models == 0
            || sq.retreating
            || self
                .m21
                .flare_recharge
                .get(&squad_id)
                .copied()
                .unwrap_or(0.0)
                > 0.0
            || self.players[player_id as usize].resources.munitions < TRIPWIRE_FLARE_COST_MUN
        {
            return;
        }
        let (sx, sz) = (sq.x, sq.z);
        if dist_sq(sx, sz, x, z) <= TRIPWIRE_FLARE_PLANT_RANGE_M.powi(2) {
            self.plant_tripwire_flare(player_id, squad_id, x, z);
            return;
        }
        // Walk up to the spot first; the flare goes down on arrival.
        let agent = sq.nav_agent();
        let path = self.nav.find_path_for(sx, sz, x, z, agent);
        if let Some(sq) = self.squads.get_mut(&squad_id) {
            sq.waypoints = if path.is_empty() { vec![(x, z)] } else { path };
            sq.target_pos = sq.waypoints.first().copied();
            sq.capturing_point = None;
        }
        self.m21.pending_flares.insert(squad_id, (x, z));
    }

    fn plant_tripwire_flare(&mut self, player_id: PlayerId, squad_id: SquadId, x: f32, z: f32) {
        let Some(team) = self.players.get(player_id as usize).map(|p| p.team) else {
            return;
        };
        if self.players[player_id as usize].resources.munitions < TRIPWIRE_FLARE_COST_MUN {
            return;
        }
        self.players[player_id as usize].resources.munitions -= TRIPWIRE_FLARE_COST_MUN;
        self.m21
            .flare_recharge
            .insert(squad_id, TRIPWIRE_FLARE_RECHARGE_SECS);
        self.m21_place_trip_flare(player_id, team, x, z);
    }

    /// Set a tripwire flare at `(x, z)`; the price is paid.
    pub(crate) fn m21_place_trip_flare(
        &mut self,
        player_id: PlayerId,
        team: TeamId,
        x: f32,
        z: f32,
    ) {
        self.m21.next_flare_id += 1;
        self.tripwire_flares.push(TripwireFlare {
            id: self.m21.next_flare_id,
            owner: player_id,
            team,
            x,
            z,
            burning_secs: None,
        });
        self.push_ticker(x, z, "TRIPWIRE FLARE SET", TickerKind::Xp);
    }

    fn order_target_weak_point(
        &mut self,
        player_id: PlayerId,
        squad_id: SquadId,
        target_id: SquadId,
    ) {
        let Some(sq) = self.squads.get(&squad_id) else {
            return;
        };
        let Some(t) = self.squads.get(&target_id) else {
            return;
        };
        let ok = sq.owner == player_id
            && is_pak40_squad(sq)
            && sq.vet_level >= 1
            && sq.models > 0
            && !sq.retreating
            && t.team != sq.team
            && t.models > 0
            && t.role.is_vehicle()
            && self.is_squad_visible_to_team(target_id, sq.team)
            && dist_sq(sq.x, sq.z, t.x, t.z) <= TARGET_WEAK_POINT_RANGE_M.powi(2)
            && self
                .m21
                .weak_point_recharge
                .get(&squad_id)
                .copied()
                .unwrap_or(0.0)
                <= 0.0
            && !self.m21.weak_point_aim.contains_key(&squad_id)
            && self.players[player_id as usize].resources.munitions >= TARGET_WEAK_POINT_COST_MUN;
        if !ok {
            return;
        }
        self.players[player_id as usize].resources.munitions -= TARGET_WEAK_POINT_COST_MUN;
        self.m21
            .weak_point_recharge
            .insert(squad_id, TARGET_WEAK_POINT_RECHARGE_SECS);
        self.m21
            .weak_point_aim
            .insert(squad_id, (target_id, TARGET_WEAK_POINT_AIM_SECS));
        if let Some(sq) = self.squads.get_mut(&squad_id) {
            sq.focus_target = Some(target_id);
        }
    }

    // ---------------------------------------------------------------- per tick

    /// Runs once per tick before movement: vaults, walk-ons, recharges.
    pub(crate) fn m21_step_before_movement(&mut self) {
        self.step_vaults();
        self.step_walk_ons();
        for cd in self
            .m21
            .flare_recharge
            .values_mut()
            .chain(self.m21.weak_point_recharge.values_mut())
        {
            *cd = (*cd - SIM_DT).max(0.0);
        }
    }

    /// Runs once per tick after combat: flares, weak-point shells, crew and reinforce books.
    pub(crate) fn m21_step_after_combat(&mut self) {
        self.step_pending_flares();
        self.step_tripwire_flares();
        self.step_weak_points();
        self.step_crew_rules();
        self.reconcile_m21_books();
    }

    fn step_vaults(&mut self) {
        self.m21.carried.clear();
        let ids: Vec<SquadId> = self.m21.vaults.keys().copied().collect();
        for id in ids {
            self.carry_over(id);
        }
    }

    /// Take the middle of a vaulting squad on by one tick. Its men walk over by themselves
    /// ([`SimWorld::step_movement`], BUG-561).
    fn carry_over(&mut self, id: SquadId) {
        let Some(mut v) = self.m21.vaults.remove(&id) else {
            return;
        };
        let Some(sq) = self.squads.get_mut(&id) else {
            return;
        };
        // One on its way home over a fence (BUG-613) has begun this hop since.
        if sq.models == 0 || sq.retreating && !self.m60.hops_home.contains(&id) {
            return;
        }
        v.elapsed += SIM_DT;
        let t = (v.elapsed / v.secs).min(1.0);
        self.m21.carried.insert(id, (sq.x, sq.z));
        sq.x = v.from.0 + (v.to.0 - v.from.0) * t;
        sq.z = v.from.1 + (v.to.1 - v.from.1) * t;
        sq.vault_timer = (v.secs - v.elapsed).max(0.0);
        if t >= 1.0 {
            self.go_on_from_landing(id, &v);
        } else {
            self.m21.vaults.insert(id, v);
        }
    }

    /// Put a just-routed walk-on squad outside the playable edge nearest its entry point,
    /// [`crate::m39::walk_on_outside_m`] metres out (`(speed * 3).clamp(6, 10)`: it crosses
    /// in within about 3 s), and hold its route until it is in.
    ///
    /// Milestone 85 (BUG-601): it comes in on ground that leads to where it is going from the
    /// start, in whole steps. It found that out at its entry, stood there for a tick, and made
    /// what was left of the way and its first step into the map in one: 12 m/s.
    pub(crate) fn begin_walk_on(&mut self, sid: SquadId) {
        let (hw, hh) = (self.playable_width * 0.5, self.playable_height * 0.5);
        // Milestone 40: a retail `map_entry_point` inside the border (City 17, eastern
        // Langres) is where retail units appear: walk on from just behind it instead of
        // from beyond the border.
        let authored = self
            .squads
            .get(&sid)
            .is_some_and(|sq| self.is_authored_entry_point(sq.x, sq.z));
        let Some(sq) = self.squads.get(&sid) else {
            return;
        };
        let goal = sq.waypoints.last().copied().or(sq.target_pos);
        let (ex, ez) = self.open_entry(sq, (sq.x, sq.z), goal);
        let Some(sq) = self.squads.get_mut(&sid) else {
            return;
        };
        let out = crate::m39::walk_on_outside_m(sq.speed);
        // Nearest edge of the playable rect and its outward normal.
        let edges = [
            (hw - ex, (1.0, 0.0)),
            (ex + hw, (-1.0, 0.0)),
            (hh - ez, (0.0, 1.0)),
            (ez + hh, (0.0, -1.0)),
        ];
        let (gap, (nx, nz)) = edges
            .into_iter()
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .unwrap_or((0.0, (1.0, 0.0)));
        let push = if authored { out } else { gap.max(0.0) + out };
        let step = walk_on_step(sq);
        let push = (push / step).round() * step;
        sq.x = ex + nx * push;
        sq.z = ez + nz * push;
        sq.facing_yaw = (-nx).atan2(-nz);
        sq.turret_yaw = sq.facing_yaw;
        let mut waypoints = std::mem::take(&mut sq.waypoints);
        if waypoints.is_empty()
            && let Some(t) = sq.target_pos
        {
            waypoints.push(t);
        }
        // The order stays visible (entry, then the destination); `step_walk_ons` drives it.
        sq.waypoints = std::iter::once((ex, ez))
            .chain(waypoints.iter().copied())
            .collect();
        sq.target_pos = Some((ex, ez));
        sq.cur_speed = 0.0;
        self.m21.walk_ons.insert(
            sid,
            WalkOn {
                entry: (ex, ez),
                waypoints,
                waited: 0,
                done: false,
            },
        );
    }

    /// `entry`, or the spot nearest to it from where `sq` gets to its `goal` (or its base).
    ///
    /// Milestone 29: an entry on a blocked map-edge strip would leave the squad unable to take
    /// a single legal step (and, as a walk-on, deaf to orders). A free entry cell can still be
    /// a walled-off pocket (the soak caught Guards Rifles entering Red Ball's east edge into
    /// one and running in place for the rest of the match), so the entry must be connected to
    /// the goal, not merely unblocked. The flood keeps an entry that already is.
    fn open_entry(&self, sq: &Squad, entry: (f32, f32), goal: Option<(f32, f32)>) -> (f32, f32) {
        let base = || {
            let owner = self.players.get(sq.owner as usize);
            owner.map_or((0.0, 0.0), |p| (p.hq_x, p.hq_z))
        };
        let goal = goal.unwrap_or_else(base);
        self.nav
            .nearest_reachable_world(entry, goal, sq.nav_agent(), 24)
            .filter(|s| dist_sq(s.0, s.1, entry.0, entry.1) > 0.25)
            .unwrap_or(entry)
    }

    fn step_walk_ons(&mut self) {
        let ids: Vec<SquadId> = self.m21.walk_ons.keys().copied().collect();
        for id in ids {
            let Some(w) = self.m21.walk_ons.get(&id).cloned() else {
                continue;
            };
            let Some(sq) = self.squads.get(&id).filter(|_| !w.done) else {
                self.m21.walk_ons.remove(&id);
                continue;
            };
            let from = (sq.x, sq.z);
            let step = walk_on_step(sq);
            let gap = |to: (f32, f32)| dist_sq(from.0, from.1, to.0, to.1).sqrt();
            let there = |entry: (f32, f32)| gap(entry) <= step + 0.01;
            let last = w.waypoints.last().copied();
            let mut entry = w.entry;
            if there(entry) {
                entry = self.open_entry(sq, entry, last);
            }
            let Some(sq) = self.squads.get_mut(&id) else {
                continue;
            };
            if let Some(walk) = self.m21.walk_ons.get_mut(&id) {
                walk.entry = entry;
            }
            if there(entry) {
                let agent = sq.nav_agent();
                (sq.x, sq.z) = entry;
                // BUG-499: its men come in beside it, through whatever stands along the edge.
                // It sets off when the last of them is on ground he can walk on from.
                let men = sq.slot_offsets.iter().take(sq.models as usize);
                let nav = &self.nav;
                let all_in = !agent.is_infantry()
                    || w.waited >= WALK_ON_WAIT_TICKS
                    || men.map(|o| (entry.0 + o.0, entry.1 + o.1)).all(|p| {
                        !nav.is_blocked_world_for(p.0, p.1, agent)
                            && nav.leg_clear_for(entry, p, agent)
                    });
                if !all_in {
                    sq.cur_speed = 0.0;
                    if let Some(walk) = self.m21.walk_ons.get_mut(&id) {
                        walk.waited += 1;
                    }
                    continue;
                }
                let path = last.map_or_else(Vec::new, |goal| {
                    self.nav.find_path_for(sq.x, sq.z, goal.0, goal.1, agent)
                });
                sq.waypoints = if path.is_empty() { w.waypoints } else { path };
                sq.target_pos = sq.waypoints.first().copied();
                if gap(entry) < 0.05 {
                    self.m21.walk_ons.remove(&id);
                } else if let Some(walk) = self.m21.walk_ons.get_mut(&id) {
                    walk.done = true;
                }
            } else {
                let d = gap(entry);
                let (dx, dz) = (entry.0 - from.0, entry.1 - from.1);
                sq.x += dx / d * step;
                sq.z += dz / d * step;
                crate::m26::face_or_turn(sq, dx.atan2(dz));
                sq.turret_yaw = sq.facing_yaw;
                sq.cur_speed = sq.speed;
                sq.waypoints = std::iter::once(entry)
                    .chain(w.waypoints.iter().copied())
                    .collect();
                sq.target_pos = Some(entry);
            }
        }
    }

    fn step_pending_flares(&mut self) {
        let pending: Vec<(SquadId, (f32, f32))> = self
            .m21
            .pending_flares
            .iter()
            .map(|(&k, &v)| (k, v))
            .collect();
        for (sid, (x, z)) in pending {
            let Some(sq) = self.squads.get(&sid) else {
                self.m21.pending_flares.remove(&sid);
                continue;
            };
            if sq.models == 0 || sq.retreating {
                self.m21.pending_flares.remove(&sid);
                continue;
            }
            let owner = sq.owner;
            if dist_sq(sq.x, sq.z, x, z) <= TRIPWIRE_FLARE_PLANT_RANGE_M.powi(2) {
                self.m21.pending_flares.remove(&sid);
                if let Some(sq) = self.squads.get_mut(&sid) {
                    sq.waypoints.clear();
                    sq.target_pos = None;
                }
                self.plant_tripwire_flare(owner, sid, x, z);
            } else if sq.target_pos.is_none() && sq.waypoints.is_empty() {
                // Stopped short (blocked or re-ordered): no flare.
                self.m21.pending_flares.remove(&sid);
            }
        }
    }

    fn step_tripwire_flares(&mut self) {
        let mut tripped: Vec<(usize, SquadId)> = Vec::new();
        for (i, f) in self.tripwire_flares.iter_mut().enumerate() {
            if let Some(left) = f.burning_secs.as_mut() {
                *left -= SIM_DT;
                continue;
            }
            let victim = self
                .squads
                .values()
                .filter(|s| {
                    s.team != f.team
                        && s.models > 0
                        && s.boarded_in.is_none()
                        && s.garrisoned_in.is_none()
                        && !s.role.is_vehicle()
                })
                .find(|s| dist_sq(s.x, s.z, f.x, f.z) <= TRIPWIRE_FLARE_TRIGGER_M.powi(2))
                .map(|s| s.id);
            if let Some(v) = victim {
                f.burning_secs = Some(TRIPWIRE_FLARE_REVEAL_SECS);
                tripped.push((i, v));
            }
        }
        let mut dead = Vec::new();
        for (i, victim) in tripped {
            let f = self.tripwire_flares[i].clone();
            self.recon_reveals.push(ReconReveal {
                team: f.team,
                x: f.x,
                z: f.z,
                radius: TRIPWIRE_FLARE_REVEAL_RADIUS_M,
                remaining_secs: TRIPWIRE_FLARE_REVEAL_SECS,
            });
            let in_blast = self.squads.get(&victim).is_some_and(|s| {
                dist_sq(s.x, s.z, f.x, f.z) <= TRIPWIRE_FLARE_DAMAGE_RADIUS_M.powi(2)
            });
            if in_blast {
                let source = DamageSource {
                    player: f.owner,
                    squad_id: None,
                    name: "Tripwire Flare".into(),
                    role: SquadRole::LineInfantry,
                    is_mortar: false,
                };
                if self.hurt_and_record(victim, TRIPWIRE_FLARE_DAMAGE, &source) {
                    dead.push(victim);
                }
            }
            self.push_ticker(f.x, f.z, "FLARE TRIPPED!", TickerKind::Critical);
        }
        if !dead.is_empty() {
            self.cleanup_dead_squads(dead);
        }
        self.tripwire_flares
            .retain(|f| f.burning_secs.is_none_or(|left| left > 0.0));
    }

    fn step_weak_points(&mut self) {
        let aims: Vec<(SquadId, (SquadId, f32))> = self
            .m21
            .weak_point_aim
            .iter()
            .map(|(&k, &v)| (k, v))
            .collect();
        let mut dead = Vec::new();
        for (sid, (tid, left)) in aims {
            let shooter = self
                .squads
                .get(&sid)
                .filter(|s| s.models > 0 && !s.retreating);
            let target = self.squads.get(&tid).filter(|t| t.models > 0);
            let (Some(s), Some(t)) = (shooter, target) else {
                self.m21.weak_point_aim.remove(&sid);
                continue;
            };
            if dist_sq(s.x, s.z, t.x, t.z) > (TARGET_WEAK_POINT_RANGE_M * 1.15).powi(2) {
                self.m21.weak_point_aim.remove(&sid);
                continue;
            }
            let left = left - SIM_DT;
            if left > 0.0 {
                self.m21.weak_point_aim.insert(sid, (tid, left));
                continue;
            }
            self.m21.weak_point_aim.remove(&sid);
            // Penetration x10: the shell always goes in.
            let dmg = s.weapon.damage.max(120.0);
            let source = DamageSource::from_squad(s);
            let (from, to, team) = ((s.x, s.z), (t.x, t.z), s.team);
            if let Some(t) = self.squads.get_mut(&tid) {
                t.crew_shocked_ticks = t
                    .crew_shocked_ticks
                    .max((TARGET_WEAK_POINT_STUN_SECS / SIM_DT).round() as u32);
            }
            self.last_shots.push(crate::ShotEvent {
                from,
                to,
                team,
                is_cannon: true,
                hit: true,
                penetrated: true,
                is_sniper: false,
                sniper_kill: false,
                weapon_stem: crate::m36::WeaponStem::EMPTY,
            });
            if let Some(s) = self.squads.get_mut(&sid) {
                s.firing_reveal_ticks = crate::FIRING_REVEAL_TICKS;
                s.last_combat_tick = Some(self.tick);
            }
            if self.hurt_and_record(tid, dmg, &source) {
                dead.push(tid);
            }
            self.push_ticker(to.0, to.1, "STUNNED!", TickerKind::Critical);
        }
        if !dead.is_empty() {
            self.cleanup_dead_squads(dead);
        }
    }

    /// Soviet MG, AT gun, mortar and howitzer squads crew six, whoever built or recrewed them.
    fn step_crew_rules(&mut self) {
        let soviet: Vec<PlayerId> = self
            .players
            .iter()
            .enumerate()
            .filter(|(_, p)| p.faction == Faction::Soviet)
            .map(|(i, _)| i as PlayerId)
            .collect();
        if soviet.is_empty() {
            return;
        }
        for sq in self.squads.values_mut() {
            if soviet.contains(&sq.owner)
                && sq.max_models < SOVIET_TEAM_WEAPON_CREW
                && is_soviet_crew_weapon(sq)
            {
                sq.max_models = SOVIET_TEAM_WEAPON_CREW;
                while sq.slot_offsets.len() < sq.max_models as usize {
                    let i = sq.slot_offsets.len() as f32;
                    sq.slot_offsets
                        .push(((i * 2.4).sin() * 1.8, (i * 2.4).cos() * 1.8));
                }
            }
            if sq.has_seven_man && seven_man_conscript(sq) {
                sq.weapon_slots_max = 0;
            }
        }
    }

    /// Drop book entries for squads that left the match, and paid reinforcements that
    /// arrived (the queue shrank).
    fn reconcile_m21_books(&mut self) {
        let squads = &self.squads;
        self.m21.reinforce_paid.retain(|id, paid| {
            let Some(sq) = squads.get(id) else {
                return false;
            };
            let q = sq.reinforce_queue as usize;
            if paid.len() > q {
                paid.drain(..paid.len() - q);
            }
            !paid.is_empty()
        });
        self.m21
            .flare_recharge
            .retain(|id, cd| *cd > 0.0 && squads.contains_key(id));
        self.m21
            .weak_point_recharge
            .retain(|id, cd| *cd > 0.0 && squads.contains_key(id));
        self.m21.walk_ons.retain(|id, _| squads.contains_key(id));
    }
}

/// A 7-man Conscript squad gives up its weapon slots (JD's rule).
fn seven_man_conscript(sq: &Squad) -> bool {
    sq.role == SquadRole::LineInfantry && !sq.display_name.to_ascii_lowercase().contains("guard")
}
