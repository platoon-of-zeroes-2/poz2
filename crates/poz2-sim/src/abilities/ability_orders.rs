//! Milestone 72: abilities whose retail effect is an act rather than a set of modifiers.
//!
//! The kit card classifies an ability by words in its name, and the ones below then did
//! something else entirely, or nothing:
//!
//! - BUG-352: the Jaeger officers' interrogation and the Terror Officer's Forced Retreat
//!   fired mortar shells;
//! - BUG-353: a booby trap on a capture point blew up by itself after eight seconds;
//! - BUG-354: propaganda shells did 60 damage (Commissar) or nothing (commander);
//! - BUG-355: info icons worked as buttons: the M5's passive heal icon healed everyone
//!   within 10 m to full, for free;
//! - BUG-356: trip flares laid barbed wire, the M3's PIAT and Vickers K crates armed the
//!   half-track, the sWS set up no headquarters, the bulldozer raised no barrier, tearing
//!   down an emplacement, scuttling a PaK 43, supervising production, halting a retreat and
//!   calling the 25-pounders gave the squad a little accuracy;
//! - BUG-357: aimed at the ground, the recon flights and the 221's medical supplies refused;
//! - BUG-358: field repair mended a quarter of a tank at once, and healing abilities mended
//!   every soldier near at once, instead of at their retail rates.
//!
//! Every delay, radius and amount is the ability's own in `AttribArchive.sga`.

use poz2_map::portable_math::PortableMath;
use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::indirect::base_artillery::BaseArtilleryMode;
use crate::match_play::queued_orders::mix_u64;
use crate::commanders::commander_cards::{CardState, CrateKind};
use crate::commanders::recon_flights::{
    self, P47_RECON_LANE_M, ReconAim, STUKA_RECON_LANE_M, TYPHOON_RECON_SIGHT_M, UHU_RECON_STEM,
};
use crate::squad_kits::{AbilityArchetype, AbilityTargetMode, RetailAbilitySpec};
use crate::{
    BuildingId, BuildingKind, DamageSource, FieldDefenseKind, PlayerId, PointId, PointKind,
    ReconReveal, SIM_DT, SIM_TICK_HZ, SimWorld, SquadId, SquadRole, TeamId, TickerKind, dist_sq,
};

/// `health_regeneration_modifier` counts per simulation tick, eight a second: that is what
/// makes a medkit (+0.5 for 20 s) mend one 80-health soldier. The archive names no unit.
pub const REGEN_PER_SEC: f32 = SIM_TICK_HZ as f32;

/// How near a wreck or an empty weapon the salvage click may land (m).
const SALVAGE_CLICK_M: f32 = 10.0;
/// Seconds without fighting the retail healing auras ask for (`in_combat_since` 10).
const AURA_CALM_SECS: u64 = 10;
/// `tommy_medic_healing_aura_mp`, `ambulance_healing_aura_mp`: +0.25.
const AURA_REGEN: f32 = 0.25;
/// `hold_ext/on_loaded_squad_actions` of the M5, M3 and 251 half-tracks: +0.4.
const PASSENGER_REGEN: f32 = 0.4;

/// The two salvos of a propaganda barrage: seconds after the call, shells, and the radius
/// they scatter over (m).
pub(crate) type LeafletSalvos = [(f32, u32, f32); 2];
/// `commissar_propaganda_artillery`.
const COMMISSAR_LEAFLETS: LeafletSalvos = [(2.0, 1, 10.0), (4.0, 4, 10.0)];
/// `fear_propaganda_artillery`, the Soviet commander's.
pub(crate) const FEAR_LEAFLETS: LeafletSalvos = [(2.0, 1, 5.0), (5.0, 8, 15.0)];

/// How long a fallen soldier can be questioned (sim choice: the retail body's lifetime).
const CASUALTY_SECS: f32 = 60.0;
/// Reach around the click that finds a casualty (m).
const CASUALTY_REACH_M: f32 = 6.0;

/// Icons on the retail card that only inform: their files author no `action_list`.
pub const INFO_ICONS: &[&str] = &[
    "ambulance_base_durability_icon_mp",
    "commando_assassinate_mp",
    "elite_bazookas",
    "elite_bazookas_soviet_mp",
    "elite_bren_guns",
    "half_track_healing_mp",
    "healing_251",
    "m3_vet_point_capture_ability_mp",
    "m42_tracking_ui_ui_item_mp",
    "panzer_grenadiers_combined_arms",
    "penal_last_man_ui_mp",
    "scout_car_223_signal_flags",
    "stealth_detection_ui_m20_mp",
    "stealth_detection_ui_mp",
    "t70_vet_point_capture_ability_mp",
];

pub fn is_info_icon(stem: &str) -> bool {
    INFO_ICONS.contains(&stem)
}

/// The marker an empty Sturmtiger carries, and its two abilities (BUG-361).
pub const STURMTIGER_EMPTY: &str = "ability_lock_out_sturmtiger_not_reloaded";
pub const STURMTIGER_ROCKET: &str = "sturmtiger_380mm_rocket_attack";
pub const STURMTIGER_RELOAD: &str = "sturmtiger_380mm_rocket_reload";

/// The British officer's Heroic Charge: he sends another infantry squad of his player's
/// forward (`target_special_validation`: infantry, own, not himself, no team weapon).
pub const HEROIC_CHARGE: &str = "heroic_charge_mp";

/// The Pathfinders' Setup Beacon ([`crate::SimCommand::PlaceRadioBeacon`]).
pub(crate) const PLANT_BEACON: &str = "pathfinder_plant_beacon";

impl SimWorld {
    /// Firing the Sturmtiger's rocket leaves its tube empty until the crew reloads it.
    pub(crate) fn m72_tube_fired(&mut self, squad_id: SquadId, stem: &str) {
        if stem == STURMTIGER_ROCKET {
            let state = self.m23.squads.entry(squad_id).or_default();
            state
                .installed_kit_upgrades
                .insert(STURMTIGER_EMPTY.to_string());
        }
    }
}

/// The Sd.Kfz. 251/20's searchlight sweep.
pub(crate) const UHU_DETECTION_STEM: &str = "detection_ir_half_track_mp";

/// Abilities that switch a unit's `extended_sight` on: `(ability, radius, finds vehicles)`;
/// the others find infantry. What they find is seen through the fog.
pub const DETECTORS: &[(&str, f32, bool)] = &[
    ("conscript_tank_detection_mp", 90.0, true),
    ("stormtrooper_tank_detection_mp", 90.0, true),
    ("tommy_tank_detection_mp", 90.0, true),
    ("partisan_tank_detection_mp", 80.0, true),
    ("scout_car_halftrack_infantry_awareness_mp", 70.0, false),
    (UHU_DETECTION_STEM, 90.0, false),
    (UHU_DETECTION_STEM, 90.0, true),
];

/// Abilities the keyword rules aim wrongly: retail `ability_bag/target`.
pub(crate) fn target_mode(stem: &str) -> Option<AbilityTargetMode> {
    Some(match stem {
        "luftwaffe_officer_recon_mp"
        | "major_quick_recon_run"
        | "major_quick_recon_run_improved"
        | "officer_recon_sweep"
        | UHU_RECON_STEM
        | "scout_car_221_drop_medpack"
        | "drop_medpack_ability_half_track_mp"
        | "assault_pioneer_drop_medpack_ability_mp"
        | "isu152_concrete_piercing_round_mp"
        | "pershing_hvap_piercing_shot_ability" => AbilityTargetMode::GroundPoint,
        "terror_officer_force_retreat" => AbilityTargetMode::EnemyUnit,
        "m3_equip_piat" | "m3_equip_vickers" | HEROIC_CHARGE => AbilityTargetMode::FriendlyUnit,
        _ => return None,
    })
}

/// Abilities this module carries out although their archetype reads as a barrage.
pub(crate) fn is_order_not_barrage(stem: &str) -> bool {
    stem.ends_with("interrogation")
        || stem == "terror_officer_force_retreat"
        || stem == "commissar_propaganda_artillery"
        || crate::abilities::ability_effects::accessory_shot(stem).is_some_and(|s| s.line > 0)
}

/// A trap under a strategic point.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TrapKind {
    /// `booby_trap`, `cmd_booby_trap_wg`: 80 damage within 6 m.
    Booby,
    /// `concussive_trap_mp`: 20 damage within 4 m, and the squad is stunned.
    Concussive,
    /// `flare_booby_trap`: shows who is taking the point.
    Flare,
    /// `soviet_scorched_earth_trap_mp`: ten incendiary mortar rounds' worth of fire.
    ScorchedEarth,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PointTrap {
    pub point: PointId,
    pub owner: PlayerId,
    pub team: TeamId,
    pub kind: TrapKind,
    pub x: f32,
    pub z: f32,
}

/// `(trap, seconds to plant, spacing to another trap)` of a capture-point trap ability.
pub fn point_trap(stem: &str) -> Option<(TrapKind, f32, f32)> {
    Some(match stem {
        "engineer_booby_trap" => (TrapKind::Booby, 15.25, 10.0),
        "jaeger_booby_trap" | "stormtrooper_booby_trap" | "waffen_booby_trap_capture_point" => {
            (TrapKind::Booby, 15.0, 10.0)
        }
        "partisan_concussive_trap" => (TrapKind::Concussive, 10.0, 10.0),
        "flare_trap_capture_point" => (TrapKind::Flare, 4.0, 5.0),
        "scorched_earth_policy_trap_mp" => (TrapKind::ScorchedEarth, 15.0, 10.0),
        _ => return None,
    })
}

/// What happens when a [`DelayedAct`] runs out.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Act {
    Interrogate,
    ForceRetreat(SquadId),
    Trap(TrapKind, PointId),
    TripFlare,
    HandWeapon(SquadId, String),
    TearDown(u32),
    Scuttle,
    Barrier,
    HullDown(SquadId),
    Supplies,
    /// A crate of munitions or fuel leaves the plane.
    Crate {
        munitions: f32,
        fuel: f32,
    },
    /// So does one of a commander's special crates.
    CardCrate(CrateKind),
    /// Or a crew-served weapon, by retail squad.
    Gun(String),
    /// One propaganda shell; the first of a salvo always scares.
    Propaganda {
        first: bool,
    },
}

/// What a capture-point trap cost the squad laying it (`refundable`, `can_interrupt`): given
/// back, and the recharge with it, unless the trap was finished (`can_prevent_refund`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TrapPrice {
    pub stem: String,
    pub mp: f32,
    pub mun: f32,
    pub fuel: f32,
    /// Seconds the planting takes, for its progress bar.
    pub plant_secs: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DelayedAct {
    pub act: Act,
    pub owner: PlayerId,
    pub team: TeamId,
    pub x: f32,
    pub z: f32,
    pub secs: f32,
    /// The squad doing it: it must live and stay put, or the act is lost.
    pub by: Option<SquadId>,
}

/// An area that mends friendly infantry.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HealArea {
    /// The squad it moves with, or nothing for dropped supplies.
    pub on: Option<SquadId>,
    pub team: TeamId,
    pub x: f32,
    pub z: f32,
    pub radius: f32,
    pub secs: f32,
    /// It ends when its squad moves off (`move_enable_modifier`).
    #[serde(default)]
    pub stationary: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Casualty {
    pub team: TeamId,
    pub x: f32,
    pub z: f32,
    pub secs: f32,
}

/// Milestone 72 state.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct M72State {
    pub traps: Vec<PointTrap>,
    pub acts: Vec<DelayedAct>,
    /// What the squads still laying a trap paid for it.
    pub trap_prices: BTreeMap<SquadId, TrapPrice>,
    pub heals: Vec<HealArea>,
    /// Captains supervising a base building (`captain_supervise`: production x4).
    pub supervising: BTreeMap<SquadId, BuildingId>,
    /// Spotter planes circling a command vehicle: seconds left.
    pub spotter_planes: BTreeMap<SquadId, f32>,
    pub casualties: Vec<Casualty>,
    /// Soldiers each infantry squad had last tick, with its place and side.
    last_models: BTreeMap<SquadId, (u32, f32, f32, TeamId, PlayerId)>,
    /// The commander cards at work ([`crate::commanders::commander_cards`]).
    pub cards: CardState,
    /// Blast penetration of a shell in the air whose weapon is not its squad's gun, by
    /// grenade id (BUG-377).
    #[serde(default)]
    pub shell_pen: BTreeMap<u32, f32>,
    /// What the recon planes in the air see, by aircraft id.
    #[serde(default)]
    pub recon_flights: BTreeMap<u32, crate::commanders::recon_flights::ReconFlight>,
    /// What the blast being resolved right now does to armor.
    #[serde(skip)]
    pub(crate) blast_armor: Option<BlastArmor>,
}

/// How a blast meets a hull: `area_effect/aoe_penetration` near / mid / far, and the share
/// of its damage (`deflection_damage_multiplier`) that gets through a plate it fails to
/// penetrate.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct BlastArmor {
    pub pen: [f32; 3],
    pub chip: f32,
}

/// Production speed under a supervising Captain (`production_speed_modifier`).
pub const SUPERVISE_SPEED: f32 = 4.0;
/// How near the Captain stays to what he supervises (m, sim choice).
const SUPERVISE_REACH_M: f32 = 25.0;

/// Whether engineers can dig `sq` in: retail `german_hulldown_ability` targets entities of
/// unit type `hull_down` (the Ostheer's tanks and assault guns, and the OKW Tiger), so no
/// car or half-track (BUG-398). A hull with no retail identity counts by its armor.
fn takes_hull_down(sq: &crate::Squad) -> bool {
    sq.role.is_vehicle()
        && crate::RetailUnitIdentity::by_sbps(&sq.retail_squad)
            .map_or(sq.armor_front > 10.0, |u| u.unit_types.contains(&"hull_down"))
}

impl SimWorld {
    /// Carry out `spec` when it is one of this module's. `None`: someone else's ability.
    /// A refusal comes before the price is paid.
    pub(crate) fn m72_order(
        &mut self,
        squad_id: SquadId,
        spec: &RetailAbilitySpec,
        aim: (f32, f32),
        target_squad: Option<SquadId>,
        end: Option<(f32, f32)>,
    ) -> Option<bool> {
        let sq = self.squads.get(&squad_id)?;
        let (owner, team, x, z, yaw) = (sq.owner, sq.team, sq.x, sq.z, sq.facing_yaw);
        let stem = spec.stem.as_str();
        if is_info_icon(stem) {
            return Some(false);
        }
        if self.m72_ability_is_moot(sq, stem) {
            return Some(false);
        }
        if let Some((kind, secs, spacing)) = point_trap(stem) {
            let Some((point, px, pz)) = self.m72_trappable_point(team, kind, spacing, aim) else {
                self.push_ticker(
                    aim.0,
                    aim.1,
                    "NEEDS A CAPTURED POINT WITHOUT A TRAP",
                    TickerKind::Bounce,
                );
                return Some(false);
            };
            return Some(self.m72_pay_and_start(
                squad_id,
                spec,
                Act::Trap(kind, point),
                (px, pz),
                secs,
                true,
            ));
        }
        let start = |w: &mut Self, act: Act, at: (f32, f32), secs: f32, stays: bool| {
            Some(w.m72_pay_and_start(squad_id, spec, act, at, secs, stays))
        };
        let refuse = |w: &mut Self, why: &str| {
            w.push_ticker(aim.0, aim.1, why, TickerKind::Bounce);
            Some(false)
        };
        match stem {
            "jaeger_interrogation" | "stormtrooper_jaeger_interrogation" => {
                let near = CASUALTY_REACH_M * CASUALTY_REACH_M;
                if !self
                    .m72
                    .casualties
                    .iter()
                    .any(|c| c.team != team && dist_sq(c.x, c.z, aim.0, aim.1) <= near)
                {
                    return refuse(self, "NEEDS AN ENEMY CASUALTY");
                }
                start(self, Act::Interrogate, aim, 4.0, true)
            }
            "terror_officer_force_retreat" => {
                let target = target_squad.and_then(|t| self.squads.get(&t)).filter(|t| {
                    t.team != team
                        && t.models > 0
                        && t.role.is_infantry()
                        && !t.role.is_vehicle()
                        && t.garrisoned_in.is_none()
                        && t.role != SquadRole::AtGun
                });
                let Some(t) = target.map(|t| t.id) else {
                    return refuse(self, "NEEDS INFANTRY IN THE OPEN");
                };
                start(self, Act::ForceRetreat(t), aim, 3.0, false)
            }
            "officer_stop_retreat_mp" => {
                let running: Vec<SquadId> = self
                    .squads
                    .values()
                    .filter(|s| s.owner == owner && s.retreating && s.models > 0)
                    .map(|s| s.id)
                    .collect();
                if running.is_empty() {
                    return refuse(self, "NOBODY IS RETREATING");
                }
                if !self.pay_kit_ability(squad_id, spec) {
                    return Some(false);
                }
                for id in running {
                    self.m72_stop_retreat(id);
                }
                Some(true)
            }
            "commissar_propaganda_artillery" => {
                if !self.pay_kit_ability(squad_id, spec) {
                    return Some(false);
                }
                self.m72_propaganda(owner, aim, COMMISSAR_LEAFLETS);
                Some(true)
            }
            s if s.starts_with("fieldcraft_trip_flare") => {
                start(self, Act::TripFlare, aim, 7.5, true)
            }
            "m3_equip_piat" | "m3_equip_vickers" => {
                let gun = if stem.ends_with("piat") {
                    "piat_launcher_mp"
                } else {
                    "infantry_vickers_k_machine_gun_mp"
                };
                let able = |s: &crate::Squad| {
                    s.id != squad_id
                        && s.team == team
                        && s.role.is_infantry()
                        && !s.role.is_team_weapon()
                        && !s.role.is_vehicle()
                        && s.models > 0
                        && s.has_free_weapon_slot()
                };
                let near = |s: &crate::Squad| dist_sq(s.x, s.z, aim.0, aim.1);
                let target = target_squad
                    .and_then(|t| self.squads.get(&t))
                    .filter(|s| able(s))
                    .or_else(|| {
                        let close = self.squads.values().filter(|s| able(s) && near(s) <= 100.0);
                        close.min_by(|a, b| near(a).total_cmp(&near(b)).then(a.id.cmp(&b.id)))
                    });
                let Some(t) = target.map(|t| t.id) else {
                    return refuse(self, "NEEDS INFANTRY WITH A FREE WEAPON SLOT");
                };
                start(self, Act::HandWeapon(t, gun.to_string()), aim, 1.5, false)
            }
            "construct_infantry_barracks"
            | "construct_armored_infantry_command"
            | "construct_tank_command" => {
                let kind = match stem {
                    "construct_infantry_barracks" => BuildingKind::Barracks,
                    "construct_armored_infantry_command" => BuildingKind::MotorPool,
                    _ => BuildingKind::SupportDepot,
                };
                self.deploy_sws_truck(owner, squad_id, kind);
                Some(!self.squads.contains_key(&squad_id))
            }
            "sherman_bulldozer_construct_barrier_mp" => start(self, Act::Barrier, aim, 4.0, true),
            "sapper_emplacement_tear_down" => {
                let emplacement = self
                    .field_defenses
                    .iter()
                    .filter(|d| d.owner == owner && !d.destroyed && d.build_progress >= 0.999)
                    .filter(|d| {
                        matches!(
                            d.kind,
                            FieldDefenseKind::Bofors
                                | FieldDefenseKind::SeventeenPounder
                                | FieldDefenseKind::MortarPit
                        )
                    })
                    .map(|d| (dist_sq(d.x, d.z, aim.0, aim.1), d.id, d.x, d.z))
                    .filter(|d| d.0 <= 64.0)
                    .min_by(|a, b| a.0.total_cmp(&b.0));
                let Some((_, id, dx, dz)) = emplacement else {
                    return refuse(self, "NEEDS YOUR OWN EMPLACEMENT");
                };
                start(self, Act::TearDown(id), (dx, dz), 15.0, true)
            }
            "scuttle_pak43_timed" => start(self, Act::Scuttle, (x, z), 15.0, false),
            "goliath_self_destruct_mp" => {
                if !self.pay_kit_ability(squad_id, spec) {
                    return Some(false);
                }
                self.m72_blow_goliath(squad_id);
                Some(true)
            }
            "german_hulldown_ability" => {
                let tank = target_squad
                    .and_then(|t| self.squads.get(&t))
                    .filter(|t| t.team == team && takes_hull_down(t))
                    .or_else(|| {
                        self.squads
                            .values()
                            .filter(|s| s.team == team && s.models > 0 && takes_hull_down(s))
                            .filter(|s| dist_sq(s.x, s.z, aim.0, aim.1) <= 64.0)
                            .min_by(|a, b| {
                                dist_sq(a.x, a.z, aim.0, aim.1)
                                    .total_cmp(&dist_sq(b.x, b.z, aim.0, aim.1))
                                    .then(a.id.cmp(&b.id))
                            })
                    });
                let Some((t, tx, tz)) = tank.map(|t| (t.id, t.x, t.z)) else {
                    return refuse(self, "NEEDS A TANK");
                };
                start(self, Act::HullDown(t), (tx, tz), 7.5, true)
            }
            "german_hulldown_disable" => {
                let running: Vec<String> =
                    self.m23.squads.get(&squad_id).map_or_else(Vec::new, |s| {
                        s.active_buffs
                            .keys()
                            .filter(|k| k.contains("hulldown") && !k.contains('#'))
                            .cloned()
                            .collect()
                    });
                for key in &running {
                    self.end_kit_buff(squad_id, key);
                    if let Some(s) = self.m23.squads.get_mut(&squad_id) {
                        s.active_toggles.remove(key);
                    }
                }
                Some(!running.is_empty())
            }
            "captain_supervise" => {
                let site = self
                    .buildings
                    .iter()
                    .filter(|b| b.owner == owner && b.is_complete())
                    .map(|b| (dist_sq(b.x, b.z, aim.0, aim.1), b.id))
                    .filter(|b| b.0 <= SUPERVISE_REACH_M * SUPERVISE_REACH_M)
                    .min_by(|a, b| a.0.total_cmp(&b.0));
                let Some((_, id)) = site else {
                    return refuse(self, "NEEDS A BASE BUILDING");
                };
                if !self.pay_kit_ability(squad_id, spec) {
                    return Some(false);
                }
                self.m72.supervising.insert(squad_id, id);
                Some(true)
            }
            s if s.starts_with("qf_25lb_coordinated_fire_order") => {
                // The base guns keep the price and the recharge ([`SimWorld::fire_base_artillery`]).
                let before = self.base_artillery_cooldown(owner, BaseArtilleryMode::HighExplosive);
                self.fire_base_artillery(owner, BaseArtilleryMode::HighExplosive, aim.0, aim.1);
                Some(
                    before <= 0.0
                        && self.base_artillery_cooldown(owner, BaseArtilleryMode::HighExplosive)
                            > 0.0,
                )
            }
            "command_vehicle_plane" => {
                if !self.pay_kit_ability(squad_id, spec) {
                    return Some(false);
                }
                self.m72.spotter_planes.insert(squad_id, 45.0);
                Some(true)
            }
            "luftwaffe_officer_recon_mp"
            | "major_quick_recon_run"
            | "major_quick_recon_run_improved"
            | "officer_recon_sweep"
            | UHU_RECON_STEM => {
                if !self.pay_kit_ability(squad_id, spec) {
                    return Some(false);
                }
                // The Stuka, P-47 or Typhoon looks down its lane for its pass; the improved run's
                // second P-47 circles 75 m for 8 s.
                let lane = match stem {
                    "luftwaffe_officer_recon_mp" | UHU_RECON_STEM => STUKA_RECON_LANE_M,
                    "officer_recon_sweep" => TYPHOON_RECON_SIGHT_M,
                    _ => P47_RECON_LANE_M,
                };
                let (radius, loiter) = if stem.ends_with("improved") {
                    (75.0, Some(8.0))
                } else {
                    (lane, None)
                };
                // Flown from the click toward the second one (issue #87).
                let aim = ReconAim {
                    at: aim,
                    heading: end.and_then(|nose| recon_flights::bearing(aim, nose)),
                };
                self.launch_recon(owner, aim, radius, lane, loiter, spec.display_name.clone());
                Some(true)
            }
            "soviet_commissar_medic_timed_area_heal_mp" | "brit_medic_tommy_timed_area_heal_mp" => {
                if !self.pay_kit_ability(squad_id, spec) {
                    return Some(false);
                }
                self.m72.heals.push(HealArea {
                    on: Some(squad_id),
                    team,
                    x,
                    z,
                    radius: 10.0,
                    secs: 30.0,
                    stationary: false,
                });
                Some(true)
            }
            // The British medics' station (`medic_healing_aura_mp`, 15 m, 30 s): they stay put.
            "medic_area_heal" => {
                if !self.pay_kit_ability(squad_id, spec) {
                    return Some(false);
                }
                if let Some(sq) = self.squads.get_mut(&squad_id) {
                    sq.target_pos = None;
                    sq.waypoints.clear();
                }
                self.m72.heals.push(HealArea {
                    on: Some(squad_id),
                    team,
                    x,
                    z,
                    radius: 15.0,
                    secs: 30.0,
                    stationary: true,
                });
                Some(true)
            }
            "scout_car_221_drop_medpack" => start(self, Act::Supplies, aim, 3.0, true),
            "drop_medpack_ability_half_track_mp" | "assault_pioneer_drop_medpack_ability_mp" => {
                start(self, Act::Supplies, aim, 0.0, false)
            }
            "minesweeper_deploy_mp" | "minesweeper_put_away_mp" => {
                let deploy = stem.contains("deploy");
                if sq.has_minesweeper == deploy || !self.pay_kit_ability(squad_id, spec) {
                    return Some(false);
                }
                if let Some(sq) = self.squads.get_mut(&squad_id) {
                    sq.has_minesweeper = deploy;
                }
                Some(true)
            }
            s if s.starts_with("force_reload_") => {
                if sq.mag_remaining >= sq.weapon.mag_size.max(1)
                    || !self.pay_kit_ability(squad_id, spec)
                {
                    return Some(false);
                }
                if let Some(sq) = self.squads.get_mut(&squad_id) {
                    sq.mag_remaining = sq.weapon.mag_size.max(1);
                    sq.shot_cooldown = sq.shot_cooldown.max(sq.weapon.reload_secs);
                }
                Some(true)
            }
            "garrisoned_squad_facing" | "garrisoned_squad_facing_unset" => {
                let to = if stem.ends_with("unset") {
                    yaw
                } else {
                    (aim.0 - x).patan2(aim.1 - z)
                };
                if let Some(sq) = self.squads.get_mut(&squad_id) {
                    sq.facing_yaw = to;
                    sq.desired_facing = (!stem.ends_with("unset")).then_some(to);
                }
                Some(true)
            }
            "sherman_ammo_switch_he_shell_mp" | "sherman_ammo_switch_ap_shell_mp" => {
                self.m72_switch_sherman_shells(owner, squad_id, stem.contains("_he_"))
            }
            _ if spec.archetype == AbilityArchetype::Repair => {
                Some(self.m72_field_repair(owner, squad_id, spec, aim, target_squad))
            }
            _ => None,
        }
    }

    /// Pay for `spec` and set its work going.
    fn m72_pay_and_start(
        &mut self,
        squad_id: SquadId,
        spec: &RetailAbilitySpec,
        act: Act,
        at: (f32, f32),
        secs: f32,
        stays: bool,
    ) -> bool {
        if !self.pay_kit_ability(squad_id, spec) {
            return false;
        }
        let Some(sq) = self.squads.get_mut(&squad_id) else {
            return false;
        };
        let (owner, team) = (sq.owner, sq.team);
        if stays {
            sq.waypoints.clear();
            sq.target_pos = None;
            sq.cur_speed = 0.0;
        }
        let by = (stays || act == Act::Scuttle).then_some(squad_id);
        if matches!(act, Act::Trap(..)) && secs > 0.0 {
            let price = TrapPrice {
                stem: spec.stem.clone(),
                mp: spec.cost_mp,
                mun: spec.cost_mun,
                fuel: spec.cost_fuel,
                plant_secs: secs,
            };
            self.m72.trap_prices.insert(squad_id, price);
        }
        let act = DelayedAct {
            act,
            owner,
            team,
            x: at.0,
            z: at.1,
            secs,
            by,
        };
        if secs <= 0.0 {
            self.m72_finish(act);
        } else {
            self.m72.acts.push(act);
        }
        true
    }

    /// The captured point at `aim` a trap may go under.
    fn m72_trappable_point(
        &self,
        team: TeamId,
        kind: TrapKind,
        spacing: f32,
        aim: (f32, f32),
    ) -> Option<(PointId, f32, f32)> {
        let p = self
            .points
            .iter()
            .filter(|p| p.owner_team == Some(team))
            .filter(|p| kind != TrapKind::ScorchedEarth || p.kind != PointKind::Victory)
            .map(|p| (dist_sq(p.x, p.z, aim.0, aim.1), p))
            .filter(|(d, _)| *d <= 100.0)
            .min_by(|a, b| a.0.total_cmp(&b.0))?
            .1;
        let free = !self
            .m72
            .traps
            .iter()
            .any(|t| dist_sq(t.x, t.z, p.x, p.z) <= spacing * spacing);
        free.then_some((p.id, p.x, p.z))
    }

    fn m72_stop_retreat(&mut self, squad_id: SquadId) {
        if let Some(sq) = self.squads.get_mut(&squad_id) {
            sq.retreating = false;
            sq.waypoints.clear();
            sq.target_pos = None;
            sq.cur_speed = 0.0;
            sq.order = crate::OrderKind::None;
        }
    }

    /// `self_destruct_goliath_mp`: 200 damage within 8 m, to friend and foe alike, through any
    /// armor. The Goliath goes with it.
    fn m72_blow_goliath(&mut self, squad_id: SquadId) {
        let Some(sq) = self.squads.get_mut(&squad_id) else {
            return;
        };
        let (x, z) = (sq.x, sq.z);
        let source = DamageSource::from_squad(sq);
        sq.model_hps.clear();
        sq.models = 0;
        sq.current_model_hp = 0.0;
        let (damage, radius) = (200.0, 8.0);
        let profile = crate::stats::AoeProfile {
            near_frac: 2.5 / radius,
            mid_frac: 5.0 / radius,
            far_frac: 1.0,
            mid_mult: 0.75,
            far_mult: 0.25,
            max_members: -1,
            near_mult: 1.0,
        };
        let hit: Vec<(SquadId, f32, bool)> = self
            .squads
            .values()
            .filter(|s| s.models > 0)
            .map(|s| (s.id, dist_sq(s.x, s.z, x, z).sqrt(), s.role.is_vehicle()))
            .filter(|(_, d, _)| *d <= radius + 4.0)
            .collect();
        let mut dead = vec![squad_id];
        for (id, d, vehicle) in hit {
            let wiped = if vehicle {
                // The blast reaches the hull's near side.
                self.hurt_and_record(
                    id,
                    damage * profile.falloff((d - 2.5).max(0.0), radius),
                    &source,
                )
            } else {
                self.blast_and_record(id, x, z, radius, damage, &profile, &source)
            };
            if wiped {
                dead.push(id);
            }
        }
        self.damage_world_buildings_near(x, z, damage, Some(&source));
        let boom = crate::ExplosionEvent {
            x,
            z,
            radius,
            remaining_secs: 0.5,
        };
        self.explosions.push(boom);
        self.last_explosions.push(boom);
        // A charge that size tears a hole deep enough for green cover, like a demolition's.
        let (r, depth) = crate::indirect::craters::heavy_crater_size(radius);
        self.add_crater(x, z, r, depth, true);
        self.cleanup_dead_squads(dead);
    }

    /// Queue a propaganda barrage at `aim`: the sure first shell, then the others, 2.5 to
    /// 3 s apart, each after its fall from 100 m (M85, BUG-518: all of them came on one
    /// guessed clock, the first a second and a half early and never off the point).
    pub(crate) fn m72_propaganda(
        &mut self,
        owner: PlayerId,
        aim: (f32, f32),
        salvos: LeafletSalvos,
    ) {
        let Some(team) = self.players.get(owner as usize).map(|p| p.team) else {
            return;
        };
        let fall = (self.indirect_shell("off_map_propaganda_artillery")).map_or(3.6, |s| {
            s.windup_secs() + s.arc.map_or(0.0, |arc| arc.drop_secs(1.0, 100.0))
        });
        for (i, (delay, shells, radius)) in salvos.into_iter().enumerate() {
            let mut secs = delay + fall;
            for _ in 0..shells {
                let r = radius * self.next_rand_f32().sqrt();
                let a = self.next_rand_f32() * std::f32::consts::TAU;
                self.m72.acts.push(DelayedAct {
                    act: Act::Propaganda { first: i == 0 },
                    owner,
                    team,
                    x: aim.0 + r * a.psin(),
                    z: aim.1 + r * a.pcos(),
                    secs,
                    by: None,
                });
                secs += 2.5 + 0.5 * self.next_rand_f32();
            }
        }
    }

    /// Repairs and salvage ordered from the kit card become the ordinary orders, at the
    /// squad's retail rate.
    fn m72_field_repair(
        &mut self,
        owner: PlayerId,
        squad_id: SquadId,
        spec: &RetailAbilitySpec,
        aim: (f32, f32),
        target_squad: Option<SquadId>,
    ) -> bool {
        let close = |x: f32, z: f32| dist_sq(x, z, aim.0, aim.1);
        if spec.stem.contains("salvage") {
            let found = self.salvage_near(squad_id, aim.0, aim.1, SALVAGE_CLICK_M);
            let Some((wreck_id, ..)) = found else {
                self.push_ticker(aim.0, aim.1, "NEEDS A WRECK OR AN EMPTY WEAPON", TickerKind::Bounce);
                return false;
            };
            return self.pay_kit_ability(squad_id, spec) && {
                self.apply_commands(
                    owner,
                    &[crate::SimCommand::SalvageWreck { squad_id, wreck_id }],
                );
                self.m44.salvage_jobs.contains_key(&squad_id)
            };
        }
        let Some(team) = self.squads.get(&squad_id).map(|s| s.team) else {
            return false;
        };
        let tank = target_squad
            .and_then(|t| self.squads.get(&t))
            .filter(|t| t.team == team && t.role.is_vehicle() && t.models > 0)
            .or_else(|| {
                self.squads
                    .values()
                    .filter(|t| {
                        t.team == team
                            && t.role.is_vehicle()
                            && t.models > 0
                            && close(t.x, t.z) <= 100.0
                    })
                    .min_by(|a, b| {
                        close(a.x, a.z)
                            .total_cmp(&close(b.x, b.z))
                            .then(a.id.cmp(&b.id))
                    })
            })
            .map(|t| t.id);
        let Some(tank) = tank else {
            self.push_ticker(aim.0, aim.1, "NEEDS A VEHICLE", TickerKind::Bounce);
            return false;
        };
        if !self.can_squad_repair_vehicles(squad_id) || !self.pay_kit_ability(squad_id, spec) {
            return false;
        }
        self.apply_commands(
            owner,
            &[crate::SimCommand::RepairVehicle {
                squad_id,
                target_squad_id: tank,
            }],
        );
        true
    }

    /// A trap given up before it was finished: its price comes back and the squad may start
    /// again at once.
    fn refund_trap(&mut self, by: SquadId, owner: PlayerId) {
        let Some(price) = self.m72.trap_prices.remove(&by) else {
            return;
        };
        if let Some(p) = self.players.get_mut(owner as usize) {
            p.resources.manpower += price.mp;
            p.resources.munitions += price.mun;
            p.resources.fuel += price.fuel;
        }
        if let Some(state) = self.m23.squads.get_mut(&by) {
            state.ability_cooldowns.remove(&price.stem);
        }
    }

    /// Another order takes `squad_id` off the trap it is laying. Pressing the same button
    /// again (`stem`) does not.
    pub(crate) fn call_off_trap(&mut self, player: PlayerId, squad_id: SquadId, stem: Option<&str>) {
        let price = self.m72.trap_prices.get(&squad_id);
        if price.is_none_or(|p| stem == Some(p.stem.as_str())) {
            return;
        }
        let laying = |a: &DelayedAct| {
            a.by == Some(squad_id) && a.owner == player && matches!(a.act, Act::Trap(..))
        };
        let Some(i) = self.m72.acts.iter().position(laying) else {
            return;
        };
        let a = self.m72.acts.remove(i);
        self.push_ticker(a.x, a.z, "INTERRUPTED", TickerKind::Bounce);
        self.refund_trap(squad_id, a.owner);
    }

    /// The capture-point trap `squad_id` is laying: where, and how far along (0 to 1).
    pub fn trap_being_laid(&self, squad_id: SquadId) -> Option<(f32, f32, f32)> {
        let price = self.m72.trap_prices.get(&squad_id)?;
        let mut acts = self.m72.acts.iter();
        let a = acts.find(|a| a.by == Some(squad_id) && matches!(a.act, Act::Trap(..)))?;
        let done = 1.0 - a.secs / price.plant_secs.max(SIM_DT);
        Some((a.x, a.z, done.clamp(0.0, 1.0)))
    }

    /// The finished traps under strategic points that `team` laid, for its own markers.
    pub fn point_traps_of(&self, team: TeamId) -> impl Iterator<Item = &PointTrap> {
        self.m72.traps.iter().filter(move |t| t.team == team)
    }

    /// Per tick: work under way, traps, healing, casualties.
    pub(crate) fn step_m72_orders(&mut self) {
        self.m72_note_casualties();
        // Work under way. A squad that leaves, dies or runs loses it.
        let mut done = Vec::new();
        let mut acts = std::mem::take(&mut self.m72.acts);
        let mut lost = Vec::new();
        for a in &acts {
            if let (Act::Trap(..), Some(by)) = (&a.act, a.by) {
                self.m86_note_work(by, crate::combat::situational_modifiers::Work::Trap);
            }
        }
        acts.retain_mut(|a| {
            if let Some(by) = a.by {
                let there = self.squads.get(&by).is_some_and(|s| {
                    s.models > 0
                        && !s.retreating
                        && (s.target_pos.is_none() || a.act == Act::Scuttle)
                });
                if !there {
                    lost.push((a.x, a.z, by, a.owner, matches!(a.act, Act::Trap(..))));
                    return false;
                }
            }
            a.secs -= SIM_DT;
            if a.secs <= 0.0 {
                done.push(a.clone());
            }
            a.secs > 0.0
        });
        self.m72.acts = acts;
        for (x, z, by, owner, trap) in lost {
            self.push_ticker(x, z, "INTERRUPTED", TickerKind::Bounce);
            if trap {
                self.refund_trap(by, owner);
            }
        }
        for a in done {
            if let (Act::Trap(..), Some(by)) = (&a.act, a.by) {
                self.m72.trap_prices.remove(&by);
            }
            self.m72_finish(a);
        }
        self.m72_step_traps();
        self.m72_step_heals();
        // Supervising lasts while the Captain stays.
        let mut posts = std::mem::take(&mut self.m72.supervising);
        posts.retain(|id, site| {
            let Some(s) = self
                .squads
                .get(id)
                .filter(|s| s.models > 0 && !s.retreating)
            else {
                return false;
            };
            self.buildings.iter().any(|b| {
                b.id == *site
                    && b.is_complete()
                    && dist_sq(b.x, b.z, s.x, s.z) <= (SUPERVISE_REACH_M * 2.0).powi(2)
            })
        });
        self.m72.supervising = posts;
        // The spotter plane keeps within 70 m of its command vehicle and sees 100 m all round.
        let mut planes = std::mem::take(&mut self.m72.spotter_planes);
        planes.retain(|id, secs| {
            *secs -= SIM_DT;
            let Some(s) = self.squads.get(id).filter(|s| s.models > 0) else {
                return false;
            };
            self.recon_reveals.push(ReconReveal {
                team: s.team,
                x: s.x,
                z: s.z,
                radius: TYPHOON_RECON_SIGHT_M,
                remaining_secs: SIM_DT * 1.5,
            });
            *secs > 0.0
        });
        self.m72.spotter_planes = planes;
        self.m72_step_detectors();
    }

    fn m72_step_detectors(&mut self) {
        let mut found = Vec::new();
        for (id, state) in &self.m23.squads {
            for (_, radius, vehicles) in DETECTORS
                .iter()
                .filter(|(stem, ..)| state.active_buffs.contains_key(*stem))
            {
                let Some(s) = self.squads.get(id).filter(|s| s.models > 0) else {
                    continue;
                };
                found.extend(
                    self.squads
                        .values()
                        .filter(|t| {
                            t.team != s.team && t.models > 0 && t.role.is_vehicle() == *vehicles
                        })
                        .filter(|t| dist_sq(t.x, t.z, s.x, s.z) <= radius * radius)
                        .map(|t| ReconReveal {
                            team: s.team,
                            x: t.x,
                            z: t.z,
                            radius: 2.0,
                            remaining_secs: SIM_DT * 1.5,
                        }),
                );
            }
        }
        self.recon_reveals.extend(found);
    }

    fn m72_finish(&mut self, a: DelayedAct) {
        let at = (a.x, a.z);
        match a.act {
            // The HQ sees everything for ten seconds (`extended_sight` 1000 m).
            Act::Interrogate => {
                self.recon_reveals.push(ReconReveal {
                    team: a.team,
                    x: a.x,
                    z: a.z,
                    radius: 1000.0,
                    remaining_secs: 10.0,
                });
                self.push_ticker(a.x, a.z, "INTERROGATED", TickerKind::Xp);
            }
            Act::ForceRetreat(t) => {
                if self
                    .squads
                    .get(&t)
                    .is_some_and(|t| t.garrisoned_in.is_none())
                {
                    self.force_retreat(t);
                }
            }
            Act::Trap(kind, point) => {
                self.m72.traps.push(PointTrap {
                    point,
                    owner: a.owner,
                    team: a.team,
                    kind,
                    x: a.x,
                    z: a.z,
                });
                self.push_ticker(a.x, a.z, "TRAP SET", TickerKind::Xp);
            }
            Act::TripFlare => self.m21_place_trip_flare(a.owner, a.team, a.x, a.z),
            Act::HandWeapon(t, gun) => {
                if let Some(t) = self
                    .squads
                    .get_mut(&t)
                    .filter(|t| t.models > 0 && t.has_free_weapon_slot())
                {
                    crate::push_slot_weapon(t, &gun, 1, None, None);
                    if let Some(w) = t.slot_weapons.last_mut() {
                        w.item_slots = 1;
                    }
                    t.weapon_slots_used = t.weapon_slots_used.saturating_add(1);
                }
            }
            Act::TearDown(id) => {
                if let Some(d) = self
                    .field_defenses
                    .iter_mut()
                    .find(|d| d.id == id && !d.destroyed)
                {
                    d.hp = 0.0;
                    d.destroyed = true;
                    if let Some(p) = self.players.get_mut(a.owner as usize) {
                        p.resources.manpower += 100.0;
                    }
                }
            }
            Act::Scuttle => {
                if let Some(p) = self.players.get_mut(a.owner as usize) {
                    p.resources.manpower += 150.0;
                    p.resources.fuel += 15.0;
                }
                if let Some(id) = a.by {
                    if let Some(sq) = self.squads.get_mut(&id) {
                        sq.model_hps.clear();
                        sq.models = 0;
                        sq.current_model_hp = 0.0;
                    }
                    self.cleanup_dead_squads(vec![id]);
                }
            }
            Act::Barrier => self.kit_place_defense(a.owner, a.team, FieldDefenseKind::Sandbags, at),
            Act::HullDown(t) => {
                if let Some(parts) = crate::abilities::ability_effects::ability_parts("german_hulldown_tanks_mp")
                {
                    self.m72_start_parts(t, "german_hulldown_tanks_mp", parts);
                }
            }
            // The dropped supplies mend within 10 m for 30 s.
            Act::Supplies => {
                self.m72.heals.push(HealArea {
                    on: None,
                    team: a.team,
                    x: a.x,
                    z: a.z,
                    radius: 10.0,
                    secs: 30.0,
                    stationary: false,
                });
            }
            Act::Crate { munitions, fuel } => {
                self.m72_drop_crate(a.team, a.x, a.z, munitions, fuel, None)
            }
            Act::CardCrate(kind) => self.m72_drop_crate(a.team, a.x, a.z, 0.0, 0.0, Some(kind)),
            Act::Gun(stem) => self.m72_drop_gun(a.owner, &stem, a.x, a.z),
            Act::Propaganda { first } => self.m72_propaganda_shell(&a, first),
        }
    }

    /// Leaflets and loudspeakers: every enemy infantry squad within 15 m rolls one effect.
    /// Weights 25 nothing, 35 frightened, 30 pinned, 10 runs; the first shell frightens.
    fn m72_propaganda_shell(&mut self, a: &DelayedAct, first: bool) {
        let hit: Vec<SquadId> = self
            .squads
            .values()
            .filter(|s| {
                s.team != a.team && s.models > 0 && s.role.is_infantry() && !s.role.is_vehicle()
            })
            .filter(|s| !s.retreating && dist_sq(s.x, s.z, a.x, a.z) <= 225.0)
            .map(|s| s.id)
            .collect();
        for id in hit {
            let roll = if first { 0.3 } else { self.next_rand_f32() };
            if roll < 0.25 {
                continue;
            }
            if roll < 0.60 {
                if let Some(parts) =
                    crate::abilities::ability_effects::ability_parts(crate::abilities::ability_effects::PROPAGANDA_FEAR)
                {
                    self.m72_start_parts(id, crate::abilities::ability_effects::PROPAGANDA_FEAR, parts);
                }
            } else if roll < 0.90 {
                let tick = self.tick;
                if let Some(s) = self.squads.get_mut(&id) {
                    s.receive_suppression(1.0, tick);
                }
            } else {
                self.force_retreat(id);
            }
        }
        self.push_ticker(a.x, a.z, "PROPAGANDA", TickerKind::Bounce);
    }

    /// A trap springs when the other side starts taking its point.
    fn m72_step_traps(&mut self) {
        let mut sprung = Vec::new();
        let points = &self.points;
        self.m72.traps.retain(|t| {
            let taken = points.iter().find(|p| p.id == t.point).is_some_and(|p| {
                p.capturing_team.is_some_and(|c| c != t.team)
                    || p.owner_team.is_some_and(|o| o != t.team)
            });
            if taken {
                sprung.push(t.clone());
            }
            !taken
        });
        for t in sprung {
            let source = DamageSource::labeled(t.owner, "BOOBY TRAP", SquadRole::Pioneer, false);
            let (damage, radius) = match t.kind {
                TrapKind::Booby => (80.0, 6.0),
                TrapKind::Concussive => (20.0, 4.0),
                TrapKind::ScorchedEarth => (10.0, 4.0),
                TrapKind::Flare => (0.0, 0.0),
            };
            if t.kind == TrapKind::Flare {
                let burn = crate::abilities::tripwire_flares::TRIPWIRE_FLARE_REVEAL_SECS;
                self.recon_reveals.push(ReconReveal {
                    team: t.team,
                    x: t.x,
                    z: t.z,
                    radius: 30.0,
                    remaining_secs: burn,
                });
                self.push_ticker(t.x, t.z, "FLARE TRAP", TickerKind::Bounce);
                continue;
            }
            // The retail trap goes off among the capturing squad, which stands in the circle.
            let reach = crate::POINT_CAPTURE_RADIUS_M;
            let hit: Vec<(SquadId, f32, f32)> = self
                .squads
                .values()
                .filter(|s| {
                    s.team != t.team && s.models > 0 && dist_sq(s.x, s.z, t.x, t.z) <= reach * reach
                })
                .map(|s| (s.id, s.x, s.z))
                .collect();
            let at = hit
                .iter()
                .min_by(|a, b| {
                    dist_sq(a.1, a.2, t.x, t.z)
                        .total_cmp(&dist_sq(b.1, b.2, t.x, t.z))
                        .then(a.0.cmp(&b.0))
                })
                .map_or((t.x, t.z), |h| (h.1, h.2));
            let profile = crate::stats::AoeProfile::default();
            let mut dead = Vec::new();
            for (id, ..) in hit
                .iter()
                .filter(|h| dist_sq(h.1, h.2, at.0, at.1) <= radius * radius)
            {
                if self.blast_and_record(*id, at.0, at.1, radius, damage, &profile, &source) {
                    dead.push(*id);
                } else if t.kind == TrapKind::Concussive
                    && let Some(s) = self.squads.get_mut(id)
                {
                    s.shot_cooldown = s.shot_cooldown.max(CONCUSSION_SECS);
                    let tick = self.tick;
                    s.receive_suppression(1.0, tick);
                }
            }
            self.cleanup_dead_squads(dead);
            if t.kind == TrapKind::ScorchedEarth {
                self.spawn_fire_zone(
                    t.x,
                    t.z,
                    radius,
                    t.team,
                    (crate::abilities::squad_kit_barrages::INCENDIARY_BARRAGE_FIRE_SECS * SIM_TICK_HZ as f32) as u32,
                    crate::abilities::squad_kit_barrages::INCENDIARY_BARRAGE_FIRE_DPS,
                    &source,
                );
            }
            let boom = crate::ExplosionEvent {
                x: at.0,
                z: at.1,
                radius,
                remaining_secs: 0.5,
            };
            self.explosions.push(boom);
            self.last_explosions.push(boom);
            self.push_ticker(t.x, t.z, "BOOBY TRAP", TickerKind::Bounce);
        }
    }

    fn m72_step_heals(&mut self) {
        let mut areas = std::mem::take(&mut self.m72.heals);
        areas.retain_mut(|a| {
            if let Some(on) = a.on {
                let Some(s) = self.squads.get(&on).filter(|s| s.models > 0) else {
                    return false;
                };
                if a.stationary && (s.target_pos.is_some() || s.retreating) {
                    return false;
                }
                (a.x, a.z) = (s.x, s.z);
            }
            a.secs -= SIM_DT;
            a.secs > 0.0
        });
        // The Opel Blitz's area is a toggle; the WC54 has its own step.
        let trucks: Vec<(TeamId, f32, f32, f32)> = self
            .m23
            .squads
            .iter()
            .filter(|(_, s)| s.active_toggles.contains("opel_heal_area"))
            .filter_map(|(id, _)| self.squads.get(id).filter(|s| s.models > 0))
            .map(|s| (s.team, s.x, s.z, 20.0))
            .collect();
        let zones: Vec<(TeamId, f32, f32, f32)> = areas
            .iter()
            .map(|a| (a.team, a.x, a.z, a.radius))
            .chain(trucks)
            .collect();
        self.m72.heals = areas;
        // Half-tracks whose card shows the heal icon mend the squads they carry.
        let ambulances: std::collections::BTreeSet<SquadId> = self
            .squads
            .values()
            .filter_map(|s| s.boarded_in)
            .collect::<std::collections::BTreeSet<_>>()
            .into_iter()
            .filter(|t| {
                self.squads
                    .get(t)
                    .and_then(|t| self.squad_kit(t))
                    .is_some_and(|k| {
                        k.abilities
                            .iter()
                            .any(|a| a.stem == "half_track_healing_mp" || a.stem == "healing_251")
                    })
            })
            .collect();
        if zones.is_empty() && ambulances.is_empty() {
            return;
        }
        let calm = AURA_CALM_SECS * u64::from(SIM_TICK_HZ);
        let tick = self.tick;
        for s in self
            .squads
            .values_mut()
            .filter(|s| s.models > 0 && s.role.is_infantry() && !s.role.is_vehicle())
        {
            let rate = if s.boarded_in.is_some_and(|t| ambulances.contains(&t)) {
                PASSENGER_REGEN
            } else if s
                .last_combat_tick
                .is_none_or(|t| tick.saturating_sub(t) >= calm)
                && zones
                    .iter()
                    .any(|z| z.0 == s.team && dist_sq(z.1, z.2, s.x, s.z) <= z.3 * z.3)
            {
                AURA_REGEN
            } else {
                continue;
            };
            let full = s.hp_per_model;
            for hp in s.model_hps.iter_mut().filter(|hp| **hp < full) {
                *hp = (*hp + rate * REGEN_PER_SEC * SIM_DT).min(full);
            }
            s.current_model_hp = s.model_hps.last().copied().unwrap_or(0.0);
        }
    }

    /// Remember where soldiers fell, for the Jaeger's interrogation.
    fn m72_note_casualties(&mut self) {
        for c in &mut self.m72.casualties {
            c.secs -= SIM_DT;
        }
        self.m72.casualties.retain(|c| c.secs > 0.0);
        let last = std::mem::take(&mut self.m72.last_models);
        for (id, (models, x, z, team, owner)) in &last {
            let now = self.squads.get(id).map_or(0, |s| s.models);
            if now < *models {
                self.m72.casualties.push(Casualty {
                    team: *team,
                    x: *x,
                    z: *z,
                    secs: CASUALTY_SECS,
                });
                self.m72_count_fallen(*owner, models - now);
            }
        }
        self.m72.last_models = self
            .squads
            .values()
            .filter(|s| s.role.is_infantry() && !s.role.is_vehicle() && s.models > 0)
            .map(|s| (s.id, (s.models, s.x, s.z, s.team, s.owner)))
            .collect();
    }

    pub(crate) fn hash_m72(&self, h: &mut u64) {
        let m = &self.m72;
        let f = |v: f32| u64::from(v.to_bits());
        for t in &m.traps {
            mix_u64(
                h,
                0x7200_0000 ^ u64::from(t.point) ^ (t.kind as u64) << 8 ^ u64::from(t.team) << 16,
            );
        }
        for a in &m.acts {
            mix_u64(h, f(a.secs) ^ f(a.x) << 32);
            mix_u64(h, f(a.z) ^ u64::from(a.by.unwrap_or(0)) << 32);
        }
        for (by, p) in &m.trap_prices {
            mix_u64(h, crate::fnv1a(p.stem.as_bytes()) ^ u64::from(*by));
            mix_u64(h, f(p.mun) ^ f(p.mp + p.fuel) << 32);
        }
        for a in &m.heals {
            mix_u64(h, f(a.secs) ^ f(a.x) << 32);
        }
        for (s, b) in &m.supervising {
            mix_u64(h, u64::from(*s) ^ u64::from(*b) << 32);
        }
        for (s, secs) in &m.spotter_planes {
            mix_u64(h, u64::from(*s) ^ f(*secs) << 32);
        }
        mix_u64(h, m.casualties.len() as u64);
        for (id, pen) in &m.shell_pen {
            mix_u64(h, u64::from(*id) ^ f(*pen) << 32);
        }
        self.hash_recon_flights(h);
        self.hash_m72_cards(h);
    }
}

impl SimWorld {
    /// What the shell or grenade `gid` of `source` does to armor (BUG-377): its own weapon's
    /// blast penetration when it was noted at launch, the squad gun's when that gun threw it,
    /// else the live number of its class.
    pub(crate) fn m72_shell_armor(
        &mut self,
        gid: u32,
        source: &DamageSource,
        damage: f32,
        shell: bool,
    ) -> BlastArmor {
        let rockets = source.role == SquadRole::RocketArtillery;
        let class = if rockets { ROCKET_CHIP } else { 0.0 };
        if let Some(pen) = self.m72.shell_pen.remove(&gid) {
            return BlastArmor {
                pen: [pen; 3],
                chip: class,
            };
        }
        let gun = source
            .squad_id
            .filter(|_| shell)
            .and_then(|id| self.squads.get(&id))
            .map(|s| &s.weapon);
        if let Some(w) = gun
            && (w.damage - damage).abs() < 1.0
            && w.structure.aoe_penetration.iter().any(|v| *v > 0.0)
        {
            return BlastArmor {
                pen: w.structure.aoe_penetration,
                chip: w.deflection_damage_multiplier,
            };
        }
        let pen = if rockets {
            [50.0; 3]
        } else {
            crate::combat::structure_armor::class_penetration(Some(source), damage)
        };
        BlastArmor { pen, chip: class }
    }
}

/// `deflection_damage_multiplier` of the Katyusha, Panzerwerfer, Calliope and Land Mattress
/// rockets.
const ROCKET_CHIP: f32 = 0.25;

/// Share of a blast `reach` m from its centre at `from` that hurts the hull `sq`: all of it
/// when the blast's penetration beats the plate it meets, the weapon's deflection share when
/// not. `roll` is uniform in 0..1.
pub(crate) fn blast_on_hull(
    sq: &crate::Squad,
    from: (f32, f32),
    armor: BlastArmor,
    pen_mult: f32,
    profile: &crate::stats::AoeProfile,
    (reach, radius): (f32, f32),
    roll: f32,
) -> f32 {
    let rear = crate::is_rear_armor_hit(from.0, from.1, sq.x, sq.z, sq.facing_yaw);
    let plate = sq
        .vet_mods()
        .armor(if rear { sq.armor_rear } else { sq.armor_front });
    let pen = crate::combat::structure_armor::band(armor.pen, profile, reach, radius) * pen_mult;
    if crate::shot_penetrates(roll, crate::penetration_ratio(pen, plate)) {
        1.0
    } else {
        armor.chip
    }
}

/// How long `concussive_trap_mp` keeps a squad from firing (s).
const CONCUSSION_SECS: f32 = 3.0;
