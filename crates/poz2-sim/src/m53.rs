//! Milestone 53: JD's playtest fixes (BUG-083..093), the simulation side.
//!
//! * **AI takeover waits before it picks a commander (BUG-083).** An army handed to the AI
//!   ([`SimWorld::set_ai_takeover`]) used to lock in a commander on the AI's first think.
//!   The sim now keeps each seat's continuous takeover clock ([`M53State::ai_takeover_since`],
//!   in the state hash) and refuses `SelectCommander` / `SelectRetailCommander` for that
//!   seat until the takeover has run longer than [`AI_TAKEOVER_COMMANDER_DELAY_TICKS`]
//!   (300 s). Toggling takeover off and on restarts the clock. CPU seats never take over, so
//!   they pick as before; a human who picks a commander first takes control back.
//! * **"Enemy killed" only for a real kill (BUG-084).** The voice event
//!   [`crate::m36::VoiceTriggerEvent::EnemyKilled`] fired whenever a squad's kill count rose,
//!   so one soldier falling spoke it. It now fires once per enemy squad wiped out (every
//!   soldier dead) or vehicle destroyed (not abandoned), credited to the squad that dealt
//!   the final blow ([`SquadWipe`]).
//! * **Burst weapons sound like bursts (BUG-087).** A soldier's whole SMG or rifle burst was
//!   one [`crate::ShotEvent`], so a Pioneer's 2 s MP40 burst cracked once every 3.4 s. The
//!   squad's fire rate already matched retail; now each burst is spread over its retail
//!   duration, one shot event per tick ([`BurstStream`]), and
//!   [`SimWorld::last_burst_rounds`] says how many rounds each event stands for. Damage is
//!   still rolled once, on the burst's first event; the follow-ups never hit.
//! * **The M5 half-track (BUG-086).** Its retail `hold_ext` takes two squads
//!   ([`M5_SQUAD_SLOTS`]) of infantry, mortar, heavy machine gun or sniper; its Quad .50
//!   "Anti-air Package" is a kit button ([`SimWorld::squad_entity_upgrades`]) for 90
//!   munitions and 30 s, and once bought the half-track carries and reinforces no one.
//! * **Flamethrower and minesweeper are not tech (BUG-085).** Retail `required_slot_item`
//!   rows with `max_owned 0` mean "carries none of it"; the kit parser read them as gates,
//!   so every engineer's flamethrower and sweeper showed a tech lock. They now exclude.
//! * **Barrages (BUG-092, BUG-093).** A squad firing a barrage holds its main weapon; AT
//!   guns apply their retail `target_type_table` infantry row; the SU-76 fires its retail 6
//!   HE rounds; the ZiS-3 and SU-76 HE shells fly their retail low arc ([`ShellArc`]).
//!
//! Retail values read from the live `AttribArchive.sga` (patch 4.0.24336.0): see the
//! constants below and `docs/bug-log.md` BUG-083..094.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::m23::{ActiveKitBarrage, RetailUpgradeView, UpgradeLockReason};
use crate::m25_constructions::{ConstructionRuntime, construction_runtime};
use crate::m36::WeaponStem;
use crate::m49::ArtilleryArc;
use crate::protocol::{FieldDefenseKind, SimCommand, SquadUpgrade};
use crate::squad_kits::{RetailSquadKit, RetailSquadUpgradeSpec, UpgradeArchetype};
use crate::{
    OrderKind, PlayerId, SIM_DT, SIM_TICK_HZ, ShotEvent, SimWorld, Squad, SquadId, SquadRole,
    TeamId, dist_sq,
};

/// BUG-083: a seat the AI took over picks no commander until the takeover has run longer
/// than this (300 s at 8 Hz). JD's rule; retail has no AI takeover.
pub const AI_TAKEOVER_COMMANDER_DELAY_TICKS: u64 = 300 * SIM_TICK_HZ as u64;

/// Retail M5 `hold_ext/num_squad_slots` (`m5_halftrack_mp`, `m5_halftrack_usf_mp`,
/// `m5_halftrack_british_mp`): two squads ride at once (`num_slots 14`).
pub const M5_SQUAD_SLOTS: usize = 2;

/// Retail M5 Quad .50 entity upgrades, one per army
/// (`attrib/upgrade/{soviet,aef,british}/items/…`): 90 munitions, 30 s, in supply, ui
/// position 1, hotkey F. Their actions switch the hold off (`enable_hold_action
/// switch_on false`) and put `m5_halftrack_quad_50_cal_m2hb_mp` on hardpoint 1; the
/// spawner's `reinforce_radius 20` requires the upgrade absent.
pub const M5_QUAD_STEM_SOVIET: &str = "m5_halftrack_72k_aa_gun_package_mp";
pub const M5_QUAD_STEM_USF: &str = "usf_m5_halftrack_72k_aa_gun_package_mp";
pub const M5_QUAD_STEM_BRITISH: &str = "m5_halftrack_72k_aa_gun_package_british_mp";
/// `ui_info/screen_name` 11007601 in `RelicCoH2.English.ucs`.
pub const M5_QUAD_DISPLAY_NAME: &str = "Anti-air Package";
pub const M5_QUAD_ICON: &str = "Icons_upgrades_icon_upgrade_soviet_quad_50_cal";
pub const M5_QUAD_UI_POSITION: u32 = 1;

/// Whether `stem` is one of the three M5 Quad .50 packages.
pub fn is_m5_quad_stem(stem: &str) -> bool {
    [M5_QUAD_STEM_SOVIET, M5_QUAD_STEM_USF, M5_QUAD_STEM_BRITISH].contains(&stem)
}

/// The Quad .50 package of an M5 squad blueprint (`aef_halftrack_squad_mp`,
/// `m5_halftrack_squad_brits_mp`, `m5_halftrack_squad_mp`).
pub fn m5_quad_stem_for(retail_squad: &str) -> &'static str {
    let s = retail_squad.to_ascii_lowercase();
    if s.contains("aef") || s.contains("usf") {
        M5_QUAD_STEM_USF
    } else if s.contains("brit") {
        M5_QUAD_STEM_BRITISH
    } else {
        M5_QUAD_STEM_SOVIET
    }
}

/// Gun barrages whose HE shell flies a retail low arc, with the projectile it fires:
/// SU-76 `su-76_barrage_ability_mp` (`use_accessory_weapon su76m_he_round_item_mp`,
/// weapon `su76_zis-3sh_gun_barrage_mp`) and ZiS-3 `at_76mm_he_barrage_ability_mp`
/// (`zis3_at_gun_he_shots_mp`).
pub const LOW_ARC_GUN_BARRAGES: [(&str, &str); 2] = [
    ("su-76_barrage_ability_mp", "su76_he_76mm_shell_mp"),
    ("at_76mm_he_barrage_ability_mp", "zis3_he_76mm_shell_mp"),
];

/// Retail `su76_he_76mm_shell_mp` / `zis3_he_76mm_shell_mp` `projectile_ext`: speed 29,
/// acceleration 5, `artillery/speed_distance_multiplier 0.05`, `speed_increment 0.5`,
/// `firing_angle_type 0` (the low solution). Used when the archive was not read.
pub const LOW_ARC_76MM_HE: ArtilleryArc = ArtilleryArc {
    speed: 29.0,
    gravity: 5.0,
    speed_per_m: 0.05,
    speed_increment: 0.5,
    high_angle: false,
};

/// Retail toggles whose recharge differs by direction, read from `ability_bag`
/// (`stem`, `toggled_recharge_time_on`, `toggled_recharge_time_off`). Guards Firing
/// Positions (`guard_hit_the_dirt_mp`): 1.5 s after switching on, 10 s after switching off
/// (`recharge_time 15` is not used by a toggle).
pub const TOGGLED_RECHARGES: [(&str, f32, f32); 1] = [("guard_hit_the_dirt_mp", 1.5, 10.0)];

/// `(on, off)` recharge of a direction-dependent toggle (BUG-088).
pub fn toggled_recharge(stem: &str) -> Option<(f32, f32)> {
    TOGGLED_RECHARGES
        .iter()
        .find(|(s, _, _)| *s == stem)
        .map(|&(_, on, off)| (on, off))
}

/// Milestone 53 lockstep state.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct M53State {
    /// Tick each seat's current AI takeover began (BUG-083). Gone when takeover is off.
    #[serde(default)]
    pub ai_takeover_since: BTreeMap<PlayerId, u64>,
    /// Soldier bursts still firing their rounds (BUG-087).
    #[serde(default)]
    pub bursts: Vec<BurstStream>,
    /// Passengers past the first of a transport that holds more than one squad (the M5),
    /// by transport. The first stays in [`Squad::transport_occupant`].
    #[serde(default)]
    pub transport_extra: BTreeMap<SquadId, Vec<SquadId>>,
    /// Flight shape of each gun-barrage HE shell in the air, by grenade id (BUG-093).
    #[serde(default)]
    pub shell_arcs: BTreeMap<u32, ShellArc>,
    /// Squads wiped out and vehicles destroyed this tick, with the squad that killed them.
    /// Cleared at the start of each tick.
    #[serde(skip)]
    pub wipes: Vec<SquadWipe>,
}

/// One squad wiped out (or vehicle destroyed) this tick, and who did it (BUG-084).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SquadWipe {
    pub killer_id: SquadId,
    pub victim_id: SquadId,
    pub victim_team: TeamId,
    pub victim_role: SquadRole,
    pub victim_is_vehicle: bool,
    pub x: f32,
    pub z: f32,
}

impl SquadWipe {
    pub fn of(killer_id: SquadId, victim: &Squad) -> Self {
        Self {
            killer_id,
            victim_id: victim.id,
            victim_team: victim.team,
            victim_role: victim.role,
            victim_is_vehicle: victim.role.is_vehicle(),
            x: victim.x,
            z: victim.z,
        }
    }
}

/// The rounds one squad-weapon shot of [`SimWorld::last_shots`] stands for (BUG-087).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct BurstRound {
    /// Index of the shot in [`SimWorld::last_shots`].
    pub shot_index: usize,
    pub squad_id: SquadId,
    pub model_index: u32,
    /// Rounds this event fires (at least one on the burst's first event).
    pub rounds: u32,
    /// Rounds in the whole burst.
    pub rounds_in_burst: u32,
    /// A later tick of a burst already running: sound and tracer only, never a hit.
    pub follow_up: bool,
}

/// One soldier's burst still firing, one shot event per tick over its retail duration.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BurstStream {
    pub squad_id: SquadId,
    pub model_index: u32,
    pub slot: Option<u8>,
    pub target_id: SquadId,
    pub team: TeamId,
    pub weapon_stem: WeaponStem,
    pub rounds_in_burst: u32,
    /// Ticks the burst lasts (`round(burst duration / SIM_DT)`).
    pub ticks: u32,
    /// The next tick of the burst to fire (1 after the opening shot).
    pub next_tick: u32,
}

/// Rounds a `rounds`-round burst over `ticks` ticks fires on tick `k` (the first tick fires
/// at least one; the shares add up to `rounds`).
pub fn burst_share(rounds: u32, ticks: u32, k: u32) -> u32 {
    let t = ticks.max(1) as u64;
    let r = rounds as u64;
    let cum = |n: u64| (n * r).div_ceil(t);
    (cum(k as u64 + 1) - cum(k as u64)) as u32
}

/// Ticks a burst of `burst_secs` lasts.
pub fn burst_ticks(burst_secs: f32) -> u32 {
    (burst_secs.max(0.0) / SIM_DT).round().max(1.0) as u32
}

impl BurstStream {
    /// A soldier opens a burst: the rounds of its first event, and the stream for the rest
    /// (`None` for a single shot or a burst shorter than two ticks).
    #[allow(clippy::too_many_arguments)]
    pub fn open(
        squad_id: SquadId,
        model_index: u32,
        slot: Option<u8>,
        target_id: SquadId,
        team: TeamId,
        weapon_stem: WeaponStem,
        rounds_in_burst: u32,
        burst_secs: f32,
    ) -> (u32, Option<Self>) {
        let rounds = rounds_in_burst.max(1);
        let ticks = burst_ticks(burst_secs);
        if rounds <= 1 || ticks <= 1 {
            return (rounds, None);
        }
        let first = burst_share(rounds, ticks, 0);
        let stream = (first < rounds).then_some(Self {
            squad_id,
            model_index,
            slot,
            target_id,
            team,
            weapon_stem,
            rounds_in_burst: rounds,
            ticks,
            next_tick: 1,
        });
        (first, stream)
    }
}

/// Flight shape of one gun-barrage HE shell (BUG-093), for the shell's look: Lane C draws
/// the round from `from` to `to` over `flight_secs` peaking `apex_m` above the line.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ShellArc {
    pub grenade_id: u32,
    /// Retail projectile blueprint (`su76_he_76mm_shell_mp`, `zis3_he_76mm_shell_mp`).
    pub projectile_stem: String,
    pub from: (f32, f32),
    pub to: (f32, f32),
    pub flight_secs: f32,
    /// Height of the arc's peak above the straight line (m).
    pub apex_m: f32,
    /// Retail `firing_angle_type 0`: the flat, direct solution (not a mortar lob).
    pub low_angle: bool,
}

/// Launch speed and elevation of `arc` over `dist` m (the solution
/// [`ArtilleryArc::flight_secs`] flies).
pub fn arc_solution(arc: &ArtilleryArc, dist: f32) -> (f32, f32) {
    let d = dist.max(0.5);
    let mut v = (arc.speed + arc.speed_per_m * d).max(1.0);
    let g = arc.gravity;
    if g <= 0.01 {
        return (v, 0.0);
    }
    let need = (g * d).sqrt();
    if v < need {
        let step = arc.speed_increment.max(0.05);
        v += ((need - v) / step).ceil() * step;
    }
    let s = (g * d / (v * v)).clamp(0.0, 1.0);
    let low = s.asin();
    let theta = if arc.high_angle {
        (std::f32::consts::PI - low) * 0.5
    } else {
        low * 0.5
    };
    (v, theta)
}

/// Peak height (m) of `arc` over `dist` m.
pub fn arc_apex_m(arc: &ArtilleryArc, dist: f32) -> f32 {
    let (v, theta) = arc_solution(arc, dist);
    if arc.gravity <= 0.01 {
        return 0.0;
    }
    let vy = v * theta.sin();
    vy * vy / (2.0 * arc.gravity)
}

impl SimWorld {
    // -----------------------------------------------------------------------------------
    // BUG-083: AI takeover commander delay
    // -----------------------------------------------------------------------------------

    /// Whether `player_id`'s commander pick is held back: the AI commands the army and the
    /// takeover has not yet run longer than [`AI_TAKEOVER_COMMANDER_DELAY_TICKS`].
    pub fn m53_commander_pick_locked(&self, player_id: PlayerId) -> bool {
        if !self.is_ai_takeover(player_id) {
            return false;
        }
        self.m53
            .ai_takeover_since
            .get(&player_id)
            .is_some_and(|&since| {
                self.tick.saturating_sub(since) <= AI_TAKEOVER_COMMANDER_DELAY_TICKS
            })
    }

    /// Seconds `player_id`'s army has been under continuous AI takeover (`None` when not).
    pub fn ai_takeover_secs(&self, player_id: PlayerId) -> Option<f32> {
        if !self.is_ai_takeover(player_id) {
            return None;
        }
        let since = self.m53.ai_takeover_since.get(&player_id)?;
        Some(self.tick.saturating_sub(*since) as f32 * SIM_DT)
    }

    // -----------------------------------------------------------------------------------
    // BUG-087: burst streams
    // -----------------------------------------------------------------------------------

    /// Fire the next tick of every burst still running: one follow-up shot event each.
    pub(crate) fn m53_step_bursts(&mut self) {
        let mut bursts = std::mem::take(&mut self.m53.bursts);
        for b in &mut bursts {
            let k = b.next_tick;
            b.next_tick += 1;
            let Some(sq) = self.squads.get(&b.squad_id) else {
                b.next_tick = b.ticks;
                continue;
            };
            let target = self.squads.get(&b.target_id).filter(|t| t.models > 0);
            let firing = sq.models > 0
                && !sq.retreating
                && !sq.hold_fire
                && b.model_index < sq.models
                && sq.boarded_in.is_none_or(|_| !sq.role.is_team_weapon());
            let Some(target) = target.filter(|_| firing) else {
                b.next_tick = b.ticks;
                continue;
            };
            let rounds = burst_share(b.rounds_in_burst, b.ticks, k);
            if rounds == 0 {
                continue;
            }
            let from = match sq.garrisoned_in {
                Some(_) => (sq.x, sq.z),
                None => sq
                    .slot_offsets
                    .get(b.model_index as usize)
                    .map_or((sq.x, sq.z), |o| (sq.x + o.0, sq.z + o.1)),
            };
            let to = (target.x, target.z);
            let shot_index = self.last_shots.len();
            self.last_shots.push(ShotEvent {
                from,
                to,
                team: b.team,
                is_cannon: false,
                hit: false,
                penetrated: false,
                is_sniper: false,
                sniper_kill: false,
                weapon_stem: b.weapon_stem,
            });
            self.last_shot_shooters.push(crate::m52::ShotShooter {
                shot_index,
                squad_id: b.squad_id,
                model_index: b.model_index,
                slot: b.slot,
            });
            self.last_burst_rounds.push(BurstRound {
                shot_index,
                squad_id: b.squad_id,
                model_index: b.model_index,
                rounds,
                rounds_in_burst: b.rounds_in_burst,
                follow_up: true,
            });
        }
        bursts.retain(|b| b.next_tick < b.ticks);
        self.m53.bursts = bursts;
        // Housekeeping: arcs of shells that landed, takeover clocks of seats handed back.
        let grenades = &self.grenades;
        self.m53
            .shell_arcs
            .retain(|id, _| grenades.iter().any(|g| g.id == *id));
        let players = &self.players;
        self.m53
            .ai_takeover_since
            .retain(|pid, _| players.get(*pid as usize).is_some_and(|p| p.ai_takeover));
    }

    /// Start this tick's new bursts (a soldier's new burst replaces his old one).
    pub(crate) fn m53_open_bursts(&mut self, new: Vec<BurstStream>) {
        for b in new {
            self.m53.bursts.retain(|o| {
                !(o.squad_id == b.squad_id && o.model_index == b.model_index && o.slot == b.slot)
            });
            self.m53.bursts.push(b);
        }
    }

    // -----------------------------------------------------------------------------------
    // BUG-086: the M5's two-squad hold and Quad .50
    // -----------------------------------------------------------------------------------

    /// Squads `t` can carry at once: its retail `hold_ext` `num_squad_slots`
    /// ([`crate::m58::RETAIL_HOLDS`], BUG-148: two in every M5, M3 and SdKfz 251 half-track
    /// and the Opel Blitz, one in the scout cars and carriers). A transport the table does
    /// not name seats two when it is an M5 ([`M5_SQUAD_SLOTS`]), else one.
    pub fn transport_capacity(t: &Squad) -> usize {
        if let Some(hold) = crate::m58::retail_hold(&t.retail_squad) {
            return usize::from(hold.squad_slots);
        }
        if t.is_m5_halftrack() {
            M5_SQUAD_SLOTS
        } else {
            1
        }
    }

    /// Every squad riding in `transport_id`, first boarded first.
    pub fn transport_passengers(&self, transport_id: SquadId) -> Vec<SquadId> {
        self.m53_passengers(transport_id)
    }

    pub(crate) fn m53_passengers(&self, transport_id: SquadId) -> Vec<SquadId> {
        let mut out: Vec<SquadId> = self
            .squads
            .get(&transport_id)
            .and_then(|t| t.transport_occupant)
            .into_iter()
            .collect();
        if let Some(extra) = self.m53.transport_extra.get(&transport_id) {
            out.extend(extra.iter().copied());
        }
        out
    }

    /// Whether transport `t` has a free squad seat.
    pub(crate) fn m53_has_room(&self, t: &Squad) -> bool {
        let riding = usize::from(t.transport_occupant.is_some())
            + self.m53.transport_extra.get(&t.id).map_or(0, Vec::len);
        riding < Self::transport_capacity(t)
    }

    /// Whether squad `s` may board transport `transport_id`: foot infantry boards any
    /// transport; an M5's retail hold also takes mortar and heavy machine gun teams
    /// (`hold_mortar`, `hold_heavy_machine_gun`; snipers are infantry already).
    ///
    /// BUG-148 (M58): the transport's own retail hold decides ([`crate::m58::RETAIL_HOLDS`]):
    /// which team weapons it takes (the SdKfz 251 and the M3 take both, the 251 "Stummel"
    /// variant no mortar, scout cars and carriers neither) and how many soldiers fit
    /// (`num_slots`: 14 in an M5, 12 in a 251, 7 in an M3A1).
    pub(crate) fn m53_can_board(&self, s: &Squad, transport_id: SquadId) -> bool {
        let transport = self.squads.get(&transport_id);
        let hold = transport.and_then(|t| crate::m58::retail_hold(&t.retail_squad));
        if let Some(hold) = hold {
            let aboard: u32 = self
                .m53_passengers(transport_id)
                .iter()
                .filter(|id| **id != s.id)
                .filter_map(|id| self.squads.get(id))
                .map(|p| p.models)
                .sum();
            if aboard + s.models > u32::from(hold.model_slots) {
                return false;
            }
        }
        if s.can_board_transport() {
            return true;
        }
        let takes = match (s.role, hold) {
            (SquadRole::MachineGun, Some(hold)) => hold.machine_guns,
            (SquadRole::Mortar, Some(hold)) => hold.mortars,
            (SquadRole::Mortar | SquadRole::MachineGun, None) => {
                transport.is_some_and(Squad::is_m5_halftrack)
            }
            _ => false,
        };
        takes && s.models > 0 && !s.retreating && s.boarded_in.is_none()
    }

    /// Seat `squad_id` in `transport_id` (the first seat, else the next free one).
    pub(crate) fn m53_seat_passenger(&mut self, transport_id: SquadId, squad_id: SquadId) {
        let Some(t) = self.squads.get_mut(&transport_id) else {
            return;
        };
        match t.transport_occupant {
            None => t.transport_occupant = Some(squad_id),
            Some(first) if first == squad_id => {}
            Some(_) => {
                let extra = self.m53.transport_extra.entry(transport_id).or_default();
                if !extra.contains(&squad_id) {
                    extra.push(squad_id);
                }
            }
        }
    }

    /// Drop `squad_id` from `transport_id`'s seats; the next passenger moves up.
    pub(crate) fn m53_forget_passenger(&mut self, transport_id: SquadId, squad_id: SquadId) {
        let promoted = match self.m53.transport_extra.get_mut(&transport_id) {
            Some(extra) => {
                extra.retain(|&p| p != squad_id);
                let first_gone = self
                    .squads
                    .get(&transport_id)
                    .is_some_and(|t| t.transport_occupant == Some(squad_id));
                let next = if first_gone && !extra.is_empty() {
                    Some(extra.remove(0))
                } else {
                    None
                };
                if extra.is_empty() {
                    self.m53.transport_extra.remove(&transport_id);
                }
                next
            }
            None => None,
        };
        if let Some(t) = self.squads.get_mut(&transport_id)
            && t.transport_occupant == Some(squad_id)
        {
            t.transport_occupant = promoted;
        }
    }

    /// Empty `transport_id`'s seats, returning who sat in them.
    pub(crate) fn m53_take_passengers(&mut self, transport_id: SquadId) -> Vec<SquadId> {
        let out = self.m53_passengers(transport_id);
        self.m53.transport_extra.remove(&transport_id);
        if let Some(t) = self.squads.get_mut(&transport_id) {
            t.transport_occupant = None;
        }
        out
    }

    /// One passenger climbs out (a move or retreat order); the others stay aboard.
    pub(crate) fn m53_unload_one(&mut self, transport_id: SquadId, squad_id: SquadId) {
        self.m53_forget_passenger(transport_id, squad_id);
        if !self.squads.contains_key(&transport_id) {
            return;
        }
        if let Some(occ) = self.squads.get_mut(&squad_id) {
            occ.boarded_in = None;
            occ.order = OrderKind::None;
            occ.waypoints.clear();
            occ.target_pos = None;
            occ.cur_speed = 0.0;
        }
        self.m85_climb_out(transport_id, &[squad_id]);
    }

    /// Upgrade buttons retail lists on the squad's vehicle blueprint (`ebps`
    /// `upgrade_ext/standard_upgrades`) rather than its squad card, so they are not in
    /// [`SimWorld::squad_retail_upgrades`]: the M5's Quad .50 "Anti-air Package" (BUG-086).
    /// The HUD shows them beside the kit upgrades; [`SimCommand::PurchaseSquadKitUpgrade`]
    /// with the view's stem buys one.
    pub fn squad_entity_upgrades(&self, squad_id: SquadId) -> Vec<RetailUpgradeView> {
        self.squads.get(&squad_id).map_or_else(Vec::new, |sq| {
            let mut views = self.m53_entity_upgrade_views(sq);
            views.extend(self.m56_uc_upgrade_views(sq));
            views
        })
    }

    fn m53_entity_upgrade_views(&self, sq: &Squad) -> Vec<RetailUpgradeView> {
        if !sq.is_m5_halftrack() {
            return Vec::new();
        }
        let stem = m5_quad_stem_for(&sq.retail_squad);
        if self
            .squad_kit(sq)
            .is_some_and(|k| k.upgrade(stem).is_some())
        {
            return Vec::new();
        }
        let installed = sq.has_quad_fifty;
        let in_progress = !installed && sq.pending_upgrade == Some(SquadUpgrade::QuadFifty);
        let progress = if installed {
            1.0
        } else if in_progress {
            (1.0 - sq.upgrade_remaining_secs / sq.upgrade_total_secs.max(1e-3)).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let cost_mun = crate::stats::QUAD_FIFTY_COST_MUN;
        let locked_reason = if installed || in_progress {
            None
        } else if sq.pending_upgrade.is_some() || sq.pending_commander_upgrade.is_some() {
            Some(UpgradeLockReason::MutuallyExclusive)
        } else if self
            .players
            .get(sq.owner as usize)
            .is_none_or(|p| p.resources.munitions < cost_mun)
        {
            Some(UpgradeLockReason::Resources)
        } else {
            None
        };
        vec![RetailUpgradeView {
            spec: RetailSquadUpgradeSpec {
                stem: stem.to_string(),
                display_name: M5_QUAD_DISPLAY_NAME.to_string(),
                icon_name: M5_QUAD_ICON.to_string(),
                ui_pos_raw: M5_QUAD_UI_POSITION,
                cost_mun,
                time_secs: crate::stats::QUAD_FIFTY_INSTALL_SECS,
                archetype: UpgradeArchetype::Other,
                weapon_stem: "m5_halftrack_quad_50_cal_m2hb_mp".to_string(),
                ..RetailSquadUpgradeSpec::default()
            },
            installed,
            in_progress,
            progress,
            locked_reason,
        }]
    }

    /// Buy the M5's Quad .50 through its kit button: the legacy upgrade does the work
    /// (passengers climb out, 90 munitions, 30 s). Returns whether it started.
    pub(crate) fn m53_buy_m5_quad(&mut self, player_id: PlayerId, squad_id: SquadId) -> bool {
        // BUG-151 (M58): the package needs supplied territory.
        if self
            .squads
            .get(&squad_id)
            .is_some_and(|s| self.upgrade_out_of_supply(s, m5_quad_stem_for(&s.retail_squad)))
        {
            return false;
        }
        let cmd = SimCommand::UpgradeSquad {
            squad_id,
            upgrade: SquadUpgrade::QuadFifty,
        };
        self.apply_command_now_inner(player_id, &cmd);
        self.squads
            .get(&squad_id)
            .is_some_and(|s| s.pending_upgrade == Some(SquadUpgrade::QuadFifty))
    }

    // -----------------------------------------------------------------------------------
    // BUG-091: commander field defenses
    // -----------------------------------------------------------------------------------

    /// Whether an unlocked retail row of `squad_id`'s construction menu builds field
    /// defense `kind` (its commander upgrade is bought, or it needs none).
    ///
    /// Milestone 54b (BUG-095): a howitzer emplacement is placed as a `Bunker` site that
    /// becomes its crewed gun ([`crate::m42::howitzer_emplacement_squad`]); unlocking one
    /// is not a bunker, so it opens no `Bunker` field tile.
    pub fn m53_retail_row_unlocks(&self, squad_id: SquadId, kind: FieldDefenseKind) -> bool {
        self.squad_retail_constructions(squad_id).iter().any(|v| {
            v.unlocked
                && crate::m42::howitzer_emplacement_squad(&v.spec.ebp).is_none()
                && construction_runtime(&v.spec.ebp) == ConstructionRuntime::Field(kind)
        })
    }

    // -----------------------------------------------------------------------------------
    // BUG-085: slot items a squad carries
    // -----------------------------------------------------------------------------------

    /// Whether `sq` carries slot item `item`: a fitted kit upgrade grants it, or the
    /// legacy flamethrower / minesweeper flag stands for it.
    pub(crate) fn m53_carries_slot_item(
        &self,
        sq: &Squad,
        kit: Option<&RetailSquadKit>,
        item: &str,
    ) -> bool {
        // Milestone 72 (BUG-373): a detector that was put away is off the soldiers' hands, so
        // the Assault Pioneers' deploy button opens again.
        if item.contains("minesweeper") {
            return sq.has_minesweeper;
        }
        let state = self.m23.squads.get(&sq.id);
        let granted = kit.is_some_and(|k| {
            k.upgrades.iter().any(|u| {
                u.grants_slot_items.iter().any(|s| s == item)
                    // Milestone 72 (BUG-345): a weapon whose carrier fell is gone, so the
                    // Assault Pioneers may buy their Panzerschreck back.
                    && (u.weapons_granted == 0
                        || self.stats.live_slot_weapons.is_none()
                        || sq.slot_weapons.iter().any(|w| w.weapon.weapon_stem == u.weapon_stem))
                    && state.is_some_and(|s| s.installed_kit_upgrades.contains(&u.stem))
            })
        });
        granted || (item.contains("flamethrower") && sq.has_flamethrower)
    }

    // -----------------------------------------------------------------------------------
    // BUG-092 / BUG-093: barrages
    // -----------------------------------------------------------------------------------

    /// Whether squad `id` is firing a barrage right now (a kit barrage walking its shells
    /// or a rocket salvo): its main weapon holds fire meanwhile.
    pub fn m53_barrage_active(&self, id: SquadId) -> bool {
        self.m23.barrages.iter().any(|b| b.squad_id == id)
            || self
                .squads
                .get(&id)
                .is_some_and(|s| s.active_barrage.is_some())
    }

    /// The retail projectile and arc of a low-arc gun barrage (`None` for other barrages).
    pub fn m53_gun_barrage_arc(&self, ability_stem: &str) -> Option<(&'static str, ArtilleryArc)> {
        let (_, projectile) = LOW_ARC_GUN_BARRAGES
            .iter()
            .find(|(a, _)| *a == ability_stem)?;
        let arc = self
            .retail_projectile_arc(projectile)
            .unwrap_or(LOW_ARC_76MM_HE);
        Some((projectile, arc))
    }

    /// Flight (s) of a gun-barrage shell over `dist` m on its retail arc.
    pub(crate) fn m53_kit_shell_flight(&self, b: &ActiveKitBarrage, dist: f32) -> Option<f32> {
        let (_, arc) = self.m53_gun_barrage_arc(&b.stem)?;
        Some(arc.flight_secs(dist).max(SIM_DT))
    }

    /// Remember a gun-barrage shell's arc for its look.
    pub(crate) fn m53_tag_shell(
        &mut self,
        grenade_id: u32,
        ability_stem: &str,
        from: (f32, f32),
        to: (f32, f32),
        flight_secs: f32,
    ) {
        let Some((projectile, arc)) = self.m53_gun_barrage_arc(ability_stem) else {
            return;
        };
        let dist = dist_sq(from.0, from.1, to.0, to.1).sqrt();
        self.m53.shell_arcs.insert(
            grenade_id,
            ShellArc {
                grenade_id,
                projectile_stem: projectile.to_string(),
                from,
                to,
                flight_secs,
                apex_m: arc_apex_m(&arc, dist),
                low_angle: !arc.high_angle,
            },
        );
    }

    /// The flight shape of gun-barrage shell `grenade_id` (an [`crate::ActiveGrenade`]),
    /// while it is in the air (BUG-093, for the shell's look).
    pub fn shell_arc(&self, grenade_id: u32) -> Option<&ShellArc> {
        self.m53.shell_arcs.get(&grenade_id)
    }

    // -----------------------------------------------------------------------------------
    // Hash
    // -----------------------------------------------------------------------------------

    pub(crate) fn m53_hash_words(&self) -> Vec<u64> {
        let mut out = Vec::new();
        for (&pid, &since) in &self.m53.ai_takeover_since {
            out.push(0x5300_0000 | u64::from(pid));
            out.push(since);
        }
        for b in &self.m53.bursts {
            out.push(u64::from(b.squad_id) << 32 | u64::from(b.model_index));
            out.push(
                u64::from(b.target_id) << 32 | u64::from(b.next_tick) << 16 | u64::from(b.ticks),
            );
            out.push(u64::from(b.rounds_in_burst) | u64::from(b.slot.unwrap_or(255)) << 32);
        }
        for (&tid, extra) in &self.m53.transport_extra {
            out.push(0x5301_0000_0000 | u64::from(tid));
            out.extend(extra.iter().map(|&p| u64::from(p)));
        }
        for (&id, arc) in &self.m53.shell_arcs {
            out.push(u64::from(id) << 32 | u64::from(arc.flight_secs.to_bits()));
        }
        out
    }
}
