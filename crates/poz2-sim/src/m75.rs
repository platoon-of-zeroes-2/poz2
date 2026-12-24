//! Milestone 75 lane A: JD's playtest fixes in the sim (BUG-402 to BUG-414; BUG-401 is
//! the painted cover map in `poz2-map`).
//!
//! Every number below is read from the live `AttribArchive.sga` (patch 4.0.24336.0); the
//! live tests in `m75_sim_tests` fail when a row drifts from the archive.
//!
//! * **Transports (BUG-403).** Every multiplayer `hold_ext` ([`crate::m58::RETAIL_HOLDS`])
//!   authors `enable_trigger_attack_in_hold false`: nobody fires from inside.
//!   `percent_unload_on_death 0.5`: when the hull dies half the riders (rounded up) climb
//!   out and the rest die with it; the commando glider (`0.0`) loses everyone. No
//!   `hold_ext` field moves damage from a hit on the hull to the riders, so a shot that does
//!   not kill the vehicle hurts nobody inside. The Vickers K and Wasp packages switch the
//!   carrier's hold off (`enable_hold_action switch_on false`).
//! * **Vickers K (BUG-404).** `vickers_k_universal_carrier` `tracking/normal` `max_left` -45,
//!   `max_right` 45: it fires only inside 45° either side of the hull's nose.
//! * **Infiltration Commandos (BUG-406).** `infiltration_commando_squad_mp` loads three
//!   `commando_mp` and the spawn adds two slots (`add_to_squad_loadout_action count 2`):
//!   three of five step out of the building one at a time.
//! * **Captured team weapons (BUG-408).** The capturer's own crew mans the gun
//!   ([`Squad::captured_crew_stem`], [`Squad::crew_faction`]).
//! * **Raketenwerfer (BUG-409).** The one AT gun allowed into a building.
//! * **Thrown abilities (BUG-410).** Grenades and smoke leave the hand of the soldier
//!   nearest the target after the weapon's wind-up; a suppressed squad's reach is cut by
//!   `ability_max_range_modifier` 0.67; abilities with one `shared_timer` recharge together.
//! * **Slit trenches (BUG-411).** `hold_ext` one squad (infantry, HMG, sniper),
//!   `tp_garrison_cover`: seated, a squad has heavy cover all round.
//! * **Centaur (BUG-412).** A vehicle autocannon's burst streams its rounds.
//! * **AT guns (BUG-413).** `priority.penetration` 140 against `current_target` 8: armour
//!   in reach beats the infantry being shot.
//! * **Attack stances (BUG-414).** [`AttackStance`]: Classic (retail) holds in range.
use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::{Faction, SIM_DT, SimWorld, Squad, SquadId, UnitBlueprintStats};

/// Weapon the Universal Carrier's Vickers K package fits on hardpoint 2.
pub const UC_VICKERS_K_WEAPON: &str = "vickers_k_universal_carrier";
/// `vickers_k_universal_carrier` `weapon_bag/tracking/normal/max_right` (= -`max_left`).
pub const UC_VICKERS_K_HALF_ARC_DEG: f32 = 45.0;

/// `hold_ext/percent_unload_on_death` of every multiplayer transport (the glider's 0).
pub const TRANSPORT_UNLOAD_ON_DEATH: f32 = 0.5;
/// `hold_ext/unload_seconds`: one soldier leaves a hold this often.
pub const HOLD_UNLOAD_SECS: f32 = 0.125;

/// Soldiers `infiltration_commando_squad_mp` loads (`squad_loadout_ext` `num` 3).
pub const INFILTRATION_COMMANDO_MODELS: u32 = 3;
/// The squad it may reinforce to (`add_to_squad_loadout_action count` 2 on top).
pub const INFILTRATION_COMMANDO_MAX_MODELS: u32 = 5;
/// Seconds between two commandos stepping out of the building (a garrison unload: the
/// house door lets one man through at a time).
pub const BUILDING_EXIT_INTERVAL_SECS: f32 = 0.5;

/// BUG-414: how a squad given an attack order (or an attack-move target) closes on it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum AttackStance {
    /// Retail: fire from where it stands when the target is in range; walk into range
    /// only when it is not, and follow a target that leaves range.
    #[default]
    Classic,
    /// Close to the weapon's best (mid) range before firing, then hold there.
    SmartCloseIn,
    /// Classic, but never follow a target into the fog of war.
    NoFowChase,
    /// Never move for an attack: fire if in range, otherwise hold.
    StandGround,
}

impl AttackStance {
    pub const ALL: [AttackStance; 4] = [
        AttackStance::Classic,
        AttackStance::SmartCloseIn,
        AttackStance::NoFowChase,
        AttackStance::StandGround,
    ];

    /// Short label for the UI.
    pub fn label(self) -> &'static str {
        match self {
            AttackStance::Classic => "Classic",
            AttackStance::SmartCloseIn => "Smart close-in",
            AttackStance::NoFowChase => "No fog chase",
            AttackStance::StandGround => "Stand ground",
        }
    }
}

/// Milestone 75 sim state.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct M75State {
    /// Squads still stepping out of a building one soldier at a time.
    #[serde(default)]
    pub(crate) building_exits: BTreeMap<SquadId, BuildingExit>,
    /// Smoke grenades in the thrower's hand or in the air.
    #[serde(default)]
    pub(crate) smoke_throws: Vec<SmokeThrow>,
}

/// Soldiers of a squad still inside the building it is leaving.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct BuildingExit {
    /// Soldiers still inside.
    pub inside: u32,
    /// Seconds until the next one is out.
    pub next_secs: f32,
    /// The door they come out of.
    pub door: (f32, f32),
}

/// A smoke grenade thrown by a squad: wound up in the thrower's hand, then in flight.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct SmokeThrow {
    pub squad_id: SquadId,
    /// Where it leaves the hand (the soldier nearest the target).
    pub from: (f32, f32),
    pub target: (f32, f32),
    /// Seconds of wind-up left before it leaves the hand.
    pub windup_secs: f32,
    /// Seconds of flight once thrown.
    pub flight_secs: f32,
    pub radius: f32,
    pub duration_secs: f32,
}

/// BUG-412: rounds a vehicle cannon's burst streams over its retail burst duration, or
/// `None` for a single-shot gun (or an MG, whose shot event already stands for a burst).
pub fn vehicle_burst(attacker: &Squad, rounds: u32) -> Option<u32> {
    (attacker.role.is_vehicle()
        && attacker.weapon.is_cannon
        && !attacker.weapon.is_mortar
        && attacker.weapon.rounds_per_burst > 1
        && attacker.weapon.burst_duration_secs > SIM_DT
        && rounds > 1)
        .then_some(rounds)
}

/// BUG-404: half the arc (rad) a vehicle's slot weapon fires in about the hull's nose, for
/// a mount retail limits (the Universal Carrier's Vickers K); `None` all round.
pub fn slot_weapon_hull_half_arc(attacker: &Squad, weapon_stem: &str) -> Option<f32> {
    // BUG-477 (M84): every slot weapon of a Universal Carrier lays inside its forward arc
    // (and fires within the casemate fire cone of it), not the Vickers K's retail 45°.
    if attacker.role.is_vehicle() && crate::m56::is_universal_carrier(attacker) {
        return Some(
            (crate::m84::UC_FORWARD_HALF_ARC_DEG + crate::m79::CASEMATE_FIRE_CONE_DEG).to_radians(),
        );
    }
    (attacker.role.is_vehicle() && weapon_stem == UC_VICKERS_K_WEAPON)
        .then(|| UC_VICKERS_K_HALF_ARC_DEG.to_radians())
}

/// BUG-403: riders may fire from inside `transport` (retail `enable_trigger_attack_in_hold`,
/// false for every multiplayer transport).
pub fn riders_fire_from_hold(_transport: &Squad) -> bool {
    false
}

/// BUG-403: soldiers of a `models`-strong squad who climb out of a transport that dies
/// (`percent_unload_on_death`, rounded up).
/// The commando glider (`glider_commandos_only_mp`, `0.0`) unloads nobody.
pub fn riders_surviving_death(transport_squad: &str, models: u32) -> u32 {
    if transport_squad == GLIDER_SQUAD {
        return 0;
    }
    ((models as f32) * TRANSPORT_UNLOAD_ON_DEATH).ceil() as u32
}

/// The commando glider: retail `percent_unload_on_death` 0.0, `unload_seconds` 0.5.
pub const GLIDER_SQUAD: &str = "glider_commandos_only_mp";

/// BUG-413: whether `attacker`'s focus on a non-vehicle gives way to a vehicle in reach.
/// Only AT guns with Prioritize Vehicles on: retail AT gun weapons weight
/// `priority.penetration` 140 against `priority.current_target` 8, so armour in reach
/// beats the squad already being shot.
pub fn at_focus_yields_to_vehicles(attacker: &Squad, vehicles_only: bool) -> bool {
    vehicles_only && attacker.role == crate::SquadRole::AtGun
}

impl SimWorld {
    /// Milestone 75 per-tick work: soldiers stepping out of a building.
    pub(crate) fn step_m75(&mut self) {
        self.step_m75_building_exits();
        self.step_m75_smoke_throws();
    }

    /// BUG-406: one more soldier of a squad leaving a building every
    /// [`BUILDING_EXIT_INTERVAL_SECS`] until all of it is out.
    fn step_m75_building_exits(&mut self) {
        if self.m75.building_exits.is_empty() {
            return;
        }
        let ids: Vec<SquadId> = self.m75.building_exits.keys().copied().collect();
        for id in ids {
            let Some(exit) = self.m75.building_exits.get_mut(&id) else {
                continue;
            };
            let Some(sq) = self.squads.get_mut(&id).filter(|s| s.models > 0) else {
                // The squad died at the door: whoever was inside goes with it.
                self.m75.building_exits.remove(&id);
                continue;
            };
            exit.next_secs -= SIM_DT;
            if exit.next_secs > 1e-4 {
                continue;
            }
            exit.next_secs = BUILDING_EXIT_INTERVAL_SECS;
            exit.inside = exit.inside.saturating_sub(1);
            if sq.models < sq.max_models {
                sq.model_hps.push(sq.hp_per_model);
                sq.models = sq.model_hps.len() as u32;
                while sq.slot_offsets.len() < sq.models as usize {
                    let k = sq.slot_offsets.len() as f32;
                    sq.slot_offsets
                        .push(((k * 1.3).sin() * 1.6, (k * 1.3).cos() * 1.6));
                }
                sq.sync_model_origins();
            }
            if exit.inside == 0 {
                self.m75.building_exits.remove(&id);
            }
        }
    }

    /// Soldiers of squad `id` still inside the building it is stepping out of (the
    /// renderer shows only the rest).
    pub fn m75_soldiers_inside(&self, id: SquadId) -> u32 {
        self.m75.building_exits.get(&id).map_or(0, |e| e.inside)
    }

    /// Words of the M75 state for [`SimWorld::state_hash`].
    pub(crate) fn m75_hash_words(&self) -> Vec<u64> {
        let exits = self.m75.building_exits.iter().map(|(id, e)| {
            u64::from(*id)
                ^ (u64::from(e.inside) << 24)
                ^ (u64::from(e.next_secs.to_bits()) << 32)
                ^ 0x7501_0000_0000_0000
        });
        let throws = self.m75.smoke_throws.iter().map(|t| {
            u64::from(t.squad_id)
                ^ (u64::from(t.windup_secs.to_bits()) << 32)
                ^ (u64::from(t.target.0.to_bits()) << 8)
                ^ 0x7502_0000_0000_0000
        });
        // Attack stances steer every attack order: a peer on another stance would drift.
        let stances = self
            .players
            .iter()
            .enumerate()
            .filter(|(_, p)| p.attack_stance != AttackStance::Classic)
            .map(|(i, p)| (i as u64) ^ ((p.attack_stance as u64) << 8) ^ 0x7503_0000_0000_0000)
            .chain(self.squads.values().filter_map(|sq| {
                sq.attack_stance.map(|st| {
                    u64::from(sq.id) ^ ((st as u64) << 40) ^ 0x7504_0000_0000_0000
                })
            }));
        exits.chain(throws).chain(stances).collect()
    }
}

impl Squad {
    /// The squad stem its soldiers come from: a captured gun's capturer crew
    /// ([`Squad::captured_crew_stem`], BUG-408), else its own [`Squad::retail_squad`].
    pub fn crew_stem(&self) -> &str {
        self.captured_crew_stem
            .as_deref()
            .unwrap_or(self.retail_squad.as_str())
    }
}

/// BUG-408: crew `gun` (another army's team weapon) with `crew_faction`'s own crew of the
/// same role (`crew_bp`): its stem for the renderer and reinforcing, its soldiers' health.
pub fn crew_captured_weapon(gun: &mut Squad, crew_faction: Faction, crew_bp: &UnitBlueprintStats) {
    gun.crew_faction = Some(crew_faction);
    gun.captured_crew_stem = Some(crew_bp.retail_squad.clone()).filter(|s| !s.is_empty());
    if crew_bp.hp_per_model > 0.0 {
        gun.hp_per_model = crew_bp.hp_per_model;
        for hp in &mut gun.model_hps {
            *hp = hp.min(crew_bp.hp_per_model);
        }
        gun.current_model_hp = gun.model_hps.last().copied().unwrap_or(0.0);
    }
}

/// BUG-409: the OKW Raketenwerfer, the one AT gun retail lets into a building.
pub fn is_raketenwerfer(sq: &Squad) -> bool {
    sq.retail_squad.contains("raketenwerfer")
}

/// BUG-409: an AT gun that may not garrison: every one but the Raketenwerfer.
pub fn at_gun_kept_out_of_buildings(sq: &Squad) -> bool {
    sq.role == crate::SquadRole::AtGun && !is_raketenwerfer(sq)
}

/// BUG-411: whether field defense `defense_id` is a finished slit trench (retail
/// `slit_trench_german_mp` / `slit_trench_sapper_mp` `hold_ext`: one squad, 7 soldiers).
pub fn is_slit_trench(w: &SimWorld, defense_id: u32) -> bool {
    w.field_defenses.iter().any(|d| {
        d.id == defense_id
            && d.kind == crate::FieldDefenseKind::SlitTrench
            && !d.destroyed
            && d.build_progress >= 0.999
    })
}

/// Metres a squad steps out of the trench or fighting position it leaves.
const LEAVE_POSITION_STEP_M: f32 = 3.0;

impl SimWorld {
    /// BUG-411: `squad_id` (of `player_id`) climbs out of the slit trench or fighting
    /// position it holds, a few metres back from the side it faced. `false` if it holds none.
    pub(crate) fn m75_leave_position(&mut self, player_id: crate::PlayerId, squad_id: SquadId) -> bool {
        let Some(did) = self.fighting_position_of(squad_id) else {
            return false;
        };
        if self.squads.get(&squad_id).is_none_or(|s| s.owner != player_id) {
            return false;
        }
        self.m42.fighting_positions.remove(&did);
        if let Some(sq) = self.squads.get_mut(&squad_id) {
            let (sx, sz) = (sq.facing_yaw.sin(), sq.facing_yaw.cos());
            let (x, z) = (sq.x - sx * LEAVE_POSITION_STEP_M, sq.z - sz * LEAVE_POSITION_STEP_M);
            sq.order = crate::OrderKind::None;
            sq.waypoints = vec![(x, z)];
            sq.target_pos = Some((x, z));
            sq.capturing_point = None;
        }
        true
    }
}

impl SimWorld {
    /// BUG-414: `squad_id`'s own attack stance (`None`: its player's).
    pub(crate) fn set_squad_attack_stance(
        &mut self,
        player_id: crate::PlayerId,
        squad_id: SquadId,
        stance: Option<AttackStance>,
    ) {
        if let Some(sq) = self
            .squads
            .get_mut(&squad_id)
            .filter(|s| s.owner == player_id)
        {
            sq.attack_stance = stance;
        }
    }

    /// BUG-414: the attack stance `squad_id` follows: its own, else its player's.
    pub fn effective_attack_stance(&self, squad_id: SquadId) -> AttackStance {
        let Some(sq) = self.squads.get(&squad_id) else {
            return AttackStance::default();
        };
        sq.attack_stance.unwrap_or_else(|| {
            self.players
                .get(sq.owner as usize)
                .map(|p| p.attack_stance)
                .unwrap_or_default()
        })
    }
}

/// BUG-414: share of its full range a Classic squad walks to when its target is out of
/// range (just inside, so the target drifting a step does not restart the walk).
pub const CLASSIC_RANGE_FRACTION: f32 = 0.97;

/// BUG-414: `(distance, engage range, target x, target z, target seen)` of an attack order
/// as `stance` plays it: `(distance, engage, x, z)`, the squad holding while
/// `distance <= engage`. Stand ground never moves; no-fog-chase holds while the target
/// is hidden.
pub fn stance_gap(stance: AttackStance, gap: (f32, f32, f32, f32, bool)) -> (f32, f32, f32, f32) {
    let (dist, engage, x, z, seen) = gap;
    let engage = match stance {
        AttackStance::StandGround => f32::INFINITY,
        AttackStance::NoFowChase if !seen => f32::INFINITY,
        _ => engage,
    };
    (dist, engage, x, z)
}

/// BUG-410: where a thrown grenade or smoke leaves the hand: the soldier of `sq` nearest
/// the target (the squad centre with no soldier placed).
pub fn throw_origin(sq: &Squad, tx: f32, tz: f32) -> (f32, f32) {
    (0..sq.models as usize)
        .map(|i| crate::model_world_pos(sq, i))
        .min_by(|a, b| {
            crate::dist_sq(a.0, a.1, tx, tz).total_cmp(&crate::dist_sq(b.0, b.1, tx, tz))
        })
        .unwrap_or((sq.x, sq.z))
}

/// BUG-410: retail infantry `suppressed_activate_actions` cut ability reach by
/// `ability_max_range_modifier` 0.67 while suppressed or pinned.
pub const SUPPRESSED_ABILITY_RANGE_MULT: f32 = 0.67;

/// BUG-410: the multiplier on a thrown or targeted ability's reach for `sq` now.
pub fn suppressed_range_mult(sq: &Squad) -> f32 {
    if sq.role.is_infantry() && !sq.role.is_team_weapon() && sq.is_suppressed() {
        SUPPRESSED_ABILITY_RANGE_MULT
    } else {
        1.0
    }
}

/// What a [`crate::SimCommand::ThrowGrenade`] order has a squad throw.
#[derive(Debug, Clone, Copy)]
pub(crate) struct GrenadeInHand {
    /// The squad's own grenade; `None`: a Soviet frag, or the army's (the Molotov).
    pub own: Option<crate::SquadGrenade>,
    pub soviet_frag: bool,
    pub munitions: f32,
    pub recharge_secs: f32,
    /// How far it reaches right now (m), less while the squad is suppressed.
    pub range: f32,
    /// Nearer than this (m) a rifle grenade is refused.
    pub min: f32,
}

impl SimWorld {
    /// The grenade squad `id` of `player` throws, ready or not.
    pub(crate) fn grenade_in_hand(
        &self,
        player: crate::PlayerId,
        id: SquadId,
    ) -> Option<GrenadeInHand> {
        use crate::BulletinStat as B;
        let sq = self.squads.get(&id)?;
        let army = self.players.get(player as usize)?.faction;
        // Guards (PTRS) and Shock Troops throw a frag grenade, not the Conscript Molotov,
        // and need no HQ research for it.
        let soviet_frag = crate::soviet_line_throws_frag(army, sq.role, &sq.display_name);
        let own = if soviet_frag {
            None
        } else {
            crate::base_tech::commander_grenade(sq).or_else(|| crate::squad_grenade(army, sq.role))
        };
        let (munitions, recharge_secs, base_range, range_mult) = if let Some(g) = own {
            // The US Riflemen Mk 2 reads its retail ability's bulletin modifiers.
            match crate::retail_squad_grenade_ability(g.name) {
                Some(name) => {
                    let mult = |stat| self.bulletin_target_mult(player, name, stat);
                    (
                        g.cost_mun * mult(B::AbilityMunitionCost),
                        g.recharge_secs * mult(B::AbilityRecharge),
                        g.range,
                        mult(B::AbilityRange),
                    )
                }
                None => (g.cost_mun, g.recharge_secs, g.range, 1.0),
            }
        } else if soviet_frag {
            (
                crate::SOVIET_FRAG_GRENADE_MUN,
                crate::SOVIET_FRAG_GRENADE_RECHARGE_SECS,
                crate::SOVIET_FRAG_GRENADE_RANGE,
                1.0,
            )
        } else {
            let ab = self.stats.grenade_for_faction(army);
            let mult = |stat| self.bulletin_target_mult(player, &ab.id, stat);
            (
                ab.cost_mun * mult(B::AbilityMunitionCost),
                ab.recharge_secs * mult(B::AbilityRecharge),
                ab.range,
                mult(B::AbilityRange),
            )
        };
        let cheaper = self.has_bulletin(player, crate::IntelBulletinId::GrenadeMunitions);
        // Every grenade keeps its retail range (Milestone 35: stat-driven grenades used to be
        // stretched to at least 22 m). The Conscript Molotov is thrown by
        // `molotov_cocktail_weapon_mp`, whose `range/max` 15 m is shorter than its ability's
        // 20 m: the weapon's reach is the throw.
        let molotov = own.is_none() && !soviet_frag && army == Faction::Soviet;
        let base_range = if molotov {
            base_range.min(crate::MOLOTOV_THROW_RANGE_M)
        } else {
            base_range
        };
        let rifle = own.filter(|g| g.payload == crate::GrenadePayload::RifleGrenade);
        Some(GrenadeInHand {
            own,
            soviet_frag,
            munitions: if cheaper { munitions * 0.85 } else { munitions },
            recharge_secs,
            // BUG-410: retail `ability_max_range_modifier` 0.67 while suppressed.
            range: base_range * range_mult * suppressed_range_mult(sq),
            min: rifle.map_or(0.0, |g| crate::m55::legacy_rifle_grenade_min_range(g.name)),
        })
    }

    /// Whether squad `id` may throw `hand` now: its research done, its recharge over.
    pub(crate) fn grenade_ready(
        &self,
        player: crate::PlayerId,
        id: SquadId,
        hand: &GrenadeInHand,
    ) -> bool {
        use crate::{BuildingTech, FactionTech, SquadRole};
        let (Some(s), Some(p)) = (self.squads.get(&id), self.players.get(player as usize)) else {
            return false;
        };
        let line = s.role == SquadRole::LineInfantry;
        let unlocked = !line
            || match p.faction {
                // Infantry Sections throw the Mills Bomb after the HQ research.
                Faction::British => self.has_building_tech(player, BuildingTech::BritishMillsBomb),
                // US Riflemen throw the Mk 2 Frag after the Grenade Package.
                Faction::UsForces => self.has_faction_tech(player, FactionTech::UsfGrenades),
                Faction::Soviet => hand.soviet_frag || hand.own.is_some() || p.unlocked_molotov,
                Faction::Wehrmacht | Faction::Okw => true,
            };
        unlocked
            && s.owner == player
            && !s.retreating
            && !s.role.is_vehicle()
            && s.grenade_cd_secs <= 0.0
            && s.pending_throw.is_none()
    }
}

/// BUG-410: retail ability groups that share one recharge (`ability_bag.shared_timer`),
/// by the squad that carries them: using one puts every other on the same cooldown.
pub const SHARED_ABILITY_TIMERS: &[(&str, &[&str])] = &[
    ("commando_squad_mp", &["tommy_gammon_bomb_medium_mp", "cover_smoke_grenades"]),
    ("commando_squad_piat_mp", &["tommy_gammon_bomb_medium_mp", "cover_smoke_grenades"]),
    ("commissar_commander_squad_mp", &["commissar_hold_the_line", "commissar_not_one_step_back"]),
    (
        "guards_airbourne_mp",
        &["rgd_1_smoke_grenade_airbourne_mp", "guards_airborne_throw_defensive_grenade_mp"],
    ),
    ("infiltration_commando_squad_mp", &["tommy_gammon_bomb_medium_mp", "cover_smoke_grenades"]),
    (
        "jaeger_officer_squad_mp",
        &["grenadier_rifle_grenade_ability_mp", "model_24_smoke_grenade_command_squad_mp"],
    ),
    (
        "panzer_grenadier_squad_mp",
        &["panzer_grenadier_bundled_grenade_mp", "model_24_smoke_grenade_panzergrenadiers_mp"],
    ),
    ("partisans_smg_mp", &["rgd_33_partisan_grenade_mp", "partisan_molotov_cocktail_mp"]),
    (
        "partisans_squad_mp",
        &["rgd_33_partisan_squad_grenade_mp", "partisan_squad_molotov_cocktail_mp"],
    ),
    (
        "penal_battalion_mp",
        &["satchel_charge_throw_ability_mp", "satchel_charge_throw_ability_homing_mp"],
    ),
    (
        "tommy_squad_assault_mp",
        &["tommy_mills_bomb_mp", "tommy_gammon_bomb_heavy_assault_section_mp", "british_smoke_grenade_mp"],
    ),
    ("tommy_squad_flame_mp", &["tommy_mills_bomb_mp", "tommy_gammon_bomb_heavy_mp"]),
    ("tommy_squad_mp", &["tommy_mills_bomb_mp", "tommy_gammon_bomb_heavy_mp"]),
    (
        "tommy_squad_tank_hunter_mp",
        &["tommy_mills_bomb_mp", "tommy_gammon_bomb_heavy_mp", "tommy_heat_grenade_mp"],
    ),
];

/// BUG-410: the abilities that share one recharge on squad `squad_stem`, if any.
pub fn shared_ability_timer(squad_stem: &str) -> Option<&'static [&'static str]> {
    SHARED_ABILITY_TIMERS
        .iter()
        .find(|(s, _)| *s == squad_stem)
        .map(|(_, a)| *a)
}

/// BUG-410: retail `cover_smoke_grenades` / `smoke_cover_grenade` throw: `ready_aim_time`
/// 0.125 + `fire/wind_up` 0.619 before the canister leaves the hand.
pub const SMOKE_THROW_WINDUP_SECS: f32 = 0.744;
/// Seconds a thrown smoke canister flies before it starts to smoke.
pub const SMOKE_THROW_FLIGHT_SECS: f32 = 0.75;

impl SimWorld {
    /// BUG-410: squad `squad_id` used kit ability `stem` (empty: its legacy grenade or
    /// smoke button) with a `secs` recharge: every other ability of its retail shared timer
    /// recharges for as long, the legacy grenade and smoke clocks included.
    pub(crate) fn m75_share_cooldown(&mut self, squad_id: SquadId, stem: &str, secs: f32) {
        if secs <= 0.0 {
            return;
        }
        let Some(group) = self
            .squads
            .get(&squad_id)
            .and_then(|s| shared_ability_timer(&s.retail_squad))
        else {
            return;
        };
        if !stem.is_empty() && !group.contains(&stem) {
            return;
        }
        let state = self.m23.squads.entry(squad_id).or_default();
        for other in group.iter().filter(|o| **o != stem) {
            let cd = state.ability_cooldowns.entry((*other).to_string()).or_insert(0.0);
            *cd = cd.max(secs);
        }
        // The legacy grenade and smoke buttons keep their own clocks: both run out with
        // the group (the one just used is already at least `secs`).
        let has_smoke = group.iter().any(|a| a.contains("smoke"));
        let has_grenade = group.iter().any(|a| !a.contains("smoke"));
        if let Some(sq) = self.squads.get_mut(&squad_id) {
            if has_smoke {
                sq.smoke_cd_secs = sq.smoke_cd_secs.max(secs);
            }
            if has_grenade {
                sq.grenade_cd_secs = sq.grenade_cd_secs.max(secs);
            }
        }
    }

    /// BUG-410: squad `squad_id` winds up a smoke canister at `target`: it leaves the hand
    /// of the soldier nearest the target after `windup` (the ability weapon's
    /// `ready_aim_time` + `wind_up`; default [`SMOKE_THROW_WINDUP_SECS`]) and smokes on
    /// landing.
    pub(crate) fn m75_throw_smoke(
        &mut self,
        squad_id: SquadId,
        target: (f32, f32),
        radius: f32,
        duration_secs: f32,
        windup: Option<f32>,
    ) {
        let Some(sq) = self.squads.get_mut(&squad_id) else {
            return;
        };
        sq.waypoints.clear();
        sq.target_pos = None;
        sq.cur_speed = 0.0;
        sq.facing_yaw = (target.0 - sq.x).atan2(target.1 - sq.z);
        let from = throw_origin(sq, target.0, target.1);
        self.m75.smoke_throws.push(SmokeThrow {
            squad_id,
            from,
            target,
            windup_secs: windup.unwrap_or(SMOKE_THROW_WINDUP_SECS),
            flight_secs: SMOKE_THROW_FLIGHT_SECS,
            radius,
            duration_secs,
        });
    }

    /// Smoke canisters still in a hand or in the air (renderer).
    pub fn m75_smoke_throws(&self) -> &[SmokeThrow] {
        &self.m75.smoke_throws
    }

    /// BUG-410: wind up, throw, and land smoke canisters.
    fn step_m75_smoke_throws(&mut self) {
        if self.m75.smoke_throws.is_empty() {
            return;
        }
        let mut landed = Vec::new();
        let squads = &self.squads;
        self.m75.smoke_throws.retain_mut(|t| {
            if t.windup_secs > 0.0 {
                // The throw is called off if the thrower dies or runs.
                let held = squads
                    .get(&t.squad_id)
                    .is_some_and(|s| s.models > 0 && !s.retreating);
                if !held {
                    return false;
                }
                t.windup_secs -= SIM_DT;
                return true;
            }
            t.flight_secs -= SIM_DT;
            if t.flight_secs <= 1e-4 {
                landed.push(*t);
                return false;
            }
            true
        });
        for t in landed {
            let id = self.next_fx_id;
            self.next_fx_id += 1;
            self.smoke_clouds.push(crate::SmokeCloud {
                id,
                x: t.target.0,
                z: t.target.1,
                radius: t.radius,
                remaining_secs: t.duration_secs,
            });
        }
    }
}
