//! Bursts spread over their rounds, and kills credited once per squad wiped out.
//!
//! * **"Enemy killed" only for a real kill (BUG-084).** The voice event
//!   [`crate::match_play::voice_triggers::VoiceTriggerEvent::EnemyKilled`] fired whenever a squad's kill count rose,
//!   so one soldier falling spoke it. It now fires once per enemy squad wiped out (every
//!   soldier dead) or vehicle destroyed (not abandoned), credited to the squad that dealt
//!   the final blow ([`SquadWipe`]).
//! * **Burst weapons sound like bursts (BUG-087).** A soldier's whole SMG or rifle burst was
//!   one [`crate::ShotEvent`], so a Pioneer's 2 s MP40 burst cracked once every 3.4 s. The
//!   squad's fire rate already matched retail; now each burst is spread over its retail
//!   duration, one shot event per tick ([`BurstStream`]), and
//!   [`SimWorld::last_burst_rounds`] says how many rounds each event stands for.
//! * **Each round lands when it is fired.** A burst's hits are rolled as it opens, and every
//!   round then deals its damage and lays its suppression on its own tick ([`BurstLoad`]).
//!   The whole burst used to land on its first tick: a machine gun suppressed a squad before
//!   its second tracer flew, and a man fell at the start of the burst that killed him. A
//!   burst cut short (its soldier killed, pinned or retreating, its target gone) loses the
//!   rest of its rounds.
//! * **Centaur (BUG-412).** A vehicle autocannon's burst streams its rounds.
//!
//! Retail numbers come from `AttribArchive.sga`, patch 4.0.24336.0.

use std::collections::BTreeMap;

use poz2_map::portable_math::PortableMath;
use serde::{Deserialize, Serialize};
use crate::{PlayerId, SIM_DT, ShotEvent, SimWorld, Squad, SquadId, SquadRole, TeamId};
use crate::combat::weapon_stem::WeaponStem;
use crate::indirect::shell_arcs::ShellArc;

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
    /// Shells of vehicle autocannon bursts still to land (PT-17).
    #[serde(default)]
    pub late_rounds: Vec<LateRound>,
    /// Squads wiped out and vehicles destroyed this tick, with the squad that killed them.
    /// Cleared at the start of each tick.
    #[serde(skip)]
    pub wipes: Vec<SquadWipe>,
}

/// A shell of an autocannon burst that is fired, and bursts, on a later tick (PT-17). All
/// eight 20 mm rounds of the 251/17's burst used to go off at once on the first tick, one
/// grenade-sized blast followed by two seconds of tracers that did nothing.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LateRound {
    pub tick: u64,
    pub squad_id: SquadId,
    pub target_id: SquadId,
    /// Where it bursts, from the target squad's position when it does.
    pub dx: f32,
    pub dz: f32,
    pub radius: f32,
    pub damage: f32,
    pub structure: f32,
    /// The shell's own damage when it struck the man it was fired at.
    pub direct: Option<f32>,
}

/// The tick of a `rounds`-round burst over `ticks` ticks on which round `i` is fired (the
/// other side of [`burst_share`]).
pub fn burst_round_tick(rounds: u32, ticks: u32, i: u32) -> u32 {
    (u64::from(i) * u64::from(ticks) / u64::from(rounds.max(1))) as u32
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
    /// A later tick of a burst already running.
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
    /// Retail hardpoint of the gun that fires it ([`ShotEvent::hardpoint`]).
    #[serde(default)]
    pub hardpoint: Option<u8>,
    /// What its rounds still to come do when they land.
    #[serde(default)]
    pub load: BurstLoad,
    /// The opening shot event already stands for the whole burst (a vehicle's main machine
    /// gun): the later rounds land without a shot event of their own.
    #[serde(default)]
    pub unseen: bool,
    /// `model_index` names the soldier who fires it. Without it the burst is the squad's one
    /// gun (a vehicle, a crewed weapon, a weapon one man carries), which outlives its gunner.
    #[serde(default)]
    pub by_soldier: bool,
}

/// What the rounds of a burst do as they land.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct BurstLoad {
    /// `(round of the burst, damage)` of every round that hits, in firing order.
    pub hits: Vec<(u32, f32)>,
    /// Suppression of one round after the shooter's own modifiers, before anybody's cover.
    pub suppression: f32,
    /// Damage scale on a hit that lands on a merged Conscript.
    pub merged_mult: f32,
    /// The weapon's sniped critical ([`crate::stats::WeaponStats::snipe_health_frac`]).
    pub snipe: f32,
    /// `(x, z, reach)` of a shot that reaches its target only through its nearest men
    /// ([`crate::combat::model_reach`]).
    pub straggler: Option<(f32, f32, f32)>,
    /// Every round finds its own soldier (a vehicle's coaxial, hull or pintle gun), instead
    /// of the whole burst flying at one.
    pub scattered: bool,
    /// The burst has felled its man: the rest of its hits are lost on him.
    pub spent: bool,
}

/// Which burst a hit belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct BurstKey {
    pub squad_id: SquadId,
    pub model_index: u32,
    pub slot: Option<u8>,
    pub hardpoint: Option<u8>,
    /// [`BurstStream::by_soldier`].
    pub by_soldier: bool,
    /// A hit of the burst's opening rounds, not of a later tick: a soldier may open a burst on
    /// the tick his last one ends.
    pub opening: bool,
}

/// Where soldier `at` stands after soldier `gone` fell: `None` when it was him.
fn after_a_death(at: u32, gone: u32) -> Option<u32> {
    (at != gone).then_some(at - u32::from(at > gone))
}

/// What one burst's rounds of one tick do: a later slice of a burst opened before.
pub(crate) struct BurstSlice {
    pub squad_id: SquadId,
    pub target_id: SquadId,
    pub rounds: u32,
    /// Damage of the rounds that hit, one entry per soldier struck.
    pub hits: Vec<f32>,
    /// The burst's load without its hits.
    pub load: BurstLoad,
    pub weapon: Box<crate::stats::WeaponStats>,
    /// Its shot event in the list the caller keeps; `None` for an unseen slice.
    pub shot_index: Option<usize>,
    pub key: BurstKey,
}

/// The rounds of a `rounds`-round burst over `ticks` ticks fired on tick `k`.
pub fn burst_span(rounds: u32, ticks: u32, k: u32) -> std::ops::Range<u32> {
    let first: u32 = (0..k).map(|i| burst_share(rounds, ticks, i)).sum();
    first..first + burst_share(rounds, ticks, k)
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
        hardpoint: Option<u8>,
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
            hardpoint,
            load: BurstLoad::default(),
            unseen: false,
            by_soldier: false,
        });
        (first, stream)
    }
}

impl SimWorld {
    // -----------------------------------------------------------------------------------
    // BUG-087: burst streams
    // -----------------------------------------------------------------------------------

    /// Fire the next tick of every burst still running: one follow-up shot event each into
    /// `shots`, and what its rounds do.
    pub(crate) fn m53_step_bursts(
        &mut self,
        shots: &mut Vec<ShotEvent>,
        shooters: &mut Vec<crate::combat::soldier_fire_cycles::ShotShooter>,
        rows: &mut Vec<BurstRound>,
    ) -> Vec<BurstSlice> {
        let mut slices = Vec::new();
        let lost_men: Vec<SquadId> =
            self.squads.values().filter(|s| !s.fallen.is_empty()).map(|s| s.id).collect();
        for id in lost_men {
            self.settle_fallen(id, &mut Vec::new(), &mut BTreeMap::new());
        }
        let mut bursts = std::mem::take(&mut self.m53.bursts);
        for b in &mut bursts {
            let k = b.next_tick;
            b.next_tick += 1;
            let Some(sq) = self.squads.get(&b.squad_id) else {
                b.next_tick = b.ticks;
                continue;
            };
            let target = self
                .squads
                .get(&b.target_id)
                .filter(|t| t.models > 0 && t.boarded_in.is_none());
            let silenced = sq.state_fire().silent;
            // Hold Fire keeps a squad from picking targets, not from the one it was given.
            let firing = sq.models > 0
                && !sq.retreating
                && !silenced
                && (!sq.hold_fire || sq.focus_target == Some(b.target_id))
                && b.model_index < sq.models;
            let Some(target) = target.filter(|_| firing) else {
                b.next_tick = b.ticks;
                continue;
            };
            // A coaxial, hull or pintle gun falls silent with its crew, and when its target
            // leaves its arc.
            let secondary = b
                .hardpoint
                .filter(|_| b.slot.is_none())
                .and_then(|h| sq.secondary_weapons.iter().find(|g| g.hardpoint == h));
            if let Some(gun) = secondary {
                let yaw = (target.x - sq.x).patan2(target.z - sq.z);
                if sq.abandoned_vehicle
                    || sq.crew_shocked_ticks > 0
                    || sq.secondaries_disarmed()
                    || !sq.secondary_bears(gun, yaw)
                {
                    b.next_tick = b.ticks;
                    continue;
                }
            } else if !self.burst_gun_works(sq, b.slot) {
                b.next_tick = b.ticks;
                continue;
            }
            if self.guns_off(sq) {
                b.next_tick = b.ticks;
                continue;
            }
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
            let span = burst_span(b.rounds_in_burst, b.ticks, k);
            let landed = b.load.hits.iter().filter(|(round, _)| span.contains(round)).map(|h| h.1);
            let hits: Vec<f32> = if b.load.spent {
                Vec::new()
            } else if b.load.scattered {
                landed.collect()
            } else {
                Some(landed.sum::<f32>()).filter(|d| *d > 0.0).into_iter().collect()
            };
            let struck = !hits.is_empty();
            let weapon = match (secondary, b.slot) {
                (Some(gun), _) => &gun.weapon,
                (None, Some(i)) => sq
                    .slot_weapons
                    .get(i as usize)
                    .map_or(&sq.weapon, |s| &s.weapon),
                (None, None) => &sq.weapon,
            };
            let shot_index = shots.len();
            slices.push(BurstSlice {
                squad_id: b.squad_id,
                target_id: b.target_id,
                rounds,
                hits,
                load: BurstLoad {
                    hits: Vec::new(),
                    ..b.load.clone()
                },
                weapon: Box::new(weapon.clone()),
                shot_index: (!b.unseen).then_some(shot_index),
                key: BurstKey {
                    squad_id: b.squad_id,
                    model_index: b.model_index,
                    slot: b.slot,
                    hardpoint: b.hardpoint,
                    by_soldier: b.by_soldier,
                    opening: false,
                },
            });
            if b.unseen {
                continue;
            }
            shots.push(ShotEvent {
                shooter_id: Some(b.squad_id),
                hardpoint: b.hardpoint,
                from,
                to,
                team: b.team,
                is_cannon: false,
                hit: struck,
                penetrated: struck,
                is_sniper: false,
                sniper_kill: false,
                weapon_stem: b.weapon_stem,
            });
            // The named soldier's (or main gun's) weapon; a secondary is named by its hardpoint.
            if secondary.is_none() {
                shooters.push(crate::combat::soldier_fire_cycles::ShotShooter {
                    shot_index,
                    squad_id: b.squad_id,
                    model_index: b.model_index,
                    slot: b.slot,
                });
            }
            rows.push(BurstRound {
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
        slices
    }

    /// The men of squad `id` who fell since it last fired are gone from its bursts and clocks: a
    /// soldier's burst dies with him, and the men behind him each move up a place with their
    /// own bursts and clocks. `opened` are the bursts opened earlier this tick, `hits` what is
    /// noted of whose burst struck. It runs before the squad fires again, because from then on
    /// its new bursts carry the new places.
    pub(crate) fn settle_fallen(
        &mut self,
        id: SquadId,
        opened: &mut Vec<BurstStream>,
        hits: &mut BTreeMap<usize, Vec<BurstKey>>,
    ) {
        let Some(sq) = self.squads.get_mut(&id).filter(|s| !s.fallen.is_empty()) else {
            return;
        };
        let fallen = std::mem::take(&mut sq.fallen);
        let sq = &self.squads[&id];
        for gone in fallen {
            for list in [&mut self.m53.bursts, &mut *opened] {
                list.retain_mut(|b| {
                    if b.squad_id != id || !b.by_soldier {
                        return true;
                    }
                    let now = after_a_death(b.model_index, gone);
                    b.model_index = now.unwrap_or(0);
                    now.is_some()
                });
            }
            for key in hits.values_mut().flatten() {
                if key.squad_id == id && key.by_soldier {
                    // Nobody's burst has the last index.
                    key.model_index = after_a_death(key.model_index, gone).unwrap_or(u32::MAX);
                }
            }
            for slot in std::iter::once(None).chain((0..sq.slot_weapons.len()).map(Some)) {
                self.m52.drop_soldier(sq, slot, gone);
            }
        }
    }

    /// Whether everything `sq` carries is switched off: it rides in a closed hold, its men have
    /// their hands full, white phosphorus blinds it, or its crew is out repairing.
    pub(crate) fn guns_off(&self, sq: &Squad) -> bool {
        !self.hold_lets_fire(sq)
            || sq.m86.hands_full()
            || self.m50.wp_guns_off.contains_key(&sq.id)
            || self.m84.crew_repairs.contains_key(&sq.id)
    }

    /// Boarded passengers can fire only if their transport is open-topped, and a mortar or
    /// machine gun carried in an M5 is packed up. BUG-403: retail `enable_trigger_attack_in_hold`
    /// is false on every multiplayer transport: riders do not fire.
    pub(crate) fn hold_lets_fire(&self, sq: &Squad) -> bool {
        sq.boarded_in.is_none_or(|tid| {
            !sq.role.is_team_weapon()
                && self.squads.get(&tid).is_some_and(|t| {
                    t.models > 0
                        && t.is_open_topped_transport()
                        && crate::vehicles::transports::riders_fire_from_hold(t)
                })
        })
    }

    /// Whether the squad's own weapon, or the one in `slot`, still fires the burst it opened: a
    /// crewed gun that is packed up, a crew that is shocked or has bailed out, a gun switched
    /// off and one that needs its man to stand still all stop.
    fn burst_gun_works(&self, sq: &Squad, slot: Option<u8>) -> bool {
        let gun = match slot {
            Some(i) => sq.slot_weapons.get(i as usize).map(|s| &s.weapon),
            None => Some(&sq.weapon),
        };
        let moving = sq.cur_speed > 0.4 || sq.target_pos.is_some();
        sq.is_deployed()
            && sq.weapon_online()
            && sq.crew_shocked_ticks == 0
            && !sq.is_disarmed()
            && gun.is_some_and(|w| {
                !(w.is_cannon && sq.main_gun_destroyed) && !(moving && w.disable_moving_firing)
            })
    }

    /// The crew of `vehicle` has bailed out: its own bursts stop, and so do the ones that were
    /// flying at it, since nobody shoots at an empty hull without an order to.
    pub(crate) fn m53_drop_bursts_of(&mut self, vehicle: SquadId) {
        self.m53.bursts.retain(|b| b.squad_id != vehicle && b.target_id != vehicle);
        self.m53.late_rounds.retain(|r| r.squad_id != vehicle && r.target_id != vehicle);
    }

    /// The burst `key` has felled its man: the rest of its hits are lost.
    pub(crate) fn m53_spend_burst(&mut self, key: BurstKey) {
        for b in &mut self.m53.bursts {
            let same = (b.squad_id, b.model_index, b.slot, b.hardpoint)
                == (key.squad_id, key.model_index, key.slot, key.hardpoint);
            if !b.load.scattered && same && key.opening == (b.next_tick == 1) {
                b.load.spent = true;
            }
        }
    }

    /// The autocannon shells that burst this tick. The rest of a burst is lost with the gun
    /// or with its target, and when the gun stops as [`Self::m53_step_bursts`] has it.
    pub(crate) fn late_rounds_due(&mut self) -> Vec<crate::combat::structure_guns::CannonBlast> {
        let mut rounds = std::mem::take(&mut self.m53.late_rounds);
        let (tick, squads) = (self.tick, &self.squads);
        let mut due = Vec::new();
        rounds.retain(|r| {
            let gun = squads.get(&r.squad_id).filter(|s| {
                s.models > 0
                    && (!s.hold_fire || s.focus_target == Some(r.target_id))
                    && self.burst_gun_works(s, None)
                    && !self.guns_off(s)
            });
            let target = squads.get(&r.target_id).filter(|s| s.models > 0);
            let (Some(gun), Some(target)) = (gun, target) else {
                return false;
            };
            if r.tick > tick {
                return true;
            }
            due.push(crate::combat::structure_guns::CannonBlast {
                x: target.x + r.dx,
                z: target.z + r.dz,
                radius: r.radius,
                damage: r.damage,
                structure: r.structure,
                source: crate::DamageSource::from_squad(gun),
                direct: r.direct.map(|d| (r.target_id, d)),
                suppresses: false,
                gun: None,
            });
            false
        });
        self.m53.late_rounds = rounds;
        // A round that flies at a target gone behind a house bursts on the house.
        for b in &mut due {
            let at = crate::behavioral_parity::AimedAt::Open;
            let wall = b
                .source
                .squad_id
                .and_then(|id| self.squads.get(&id))
                .and_then(|gun| self.house_wall_on_line(gun, (b.x, b.z), at));
            if let Some((x, z)) = wall {
                (b.x, b.z, b.direct) = (x, z, None);
            }
        }
        due
    }

    /// Start this tick's new bursts (a soldier's new burst replaces his old one).
    pub(crate) fn m53_open_bursts(&mut self, new: Vec<BurstStream>) {
        for b in new {
            self.m53.bursts.retain(|o| {
                !(o.squad_id == b.squad_id
                    && o.model_index == b.model_index
                    && o.slot == b.slot
                    && o.hardpoint == b.hardpoint)
            });
            self.m53.bursts.push(b);
        }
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
            out.push(
                u64::from(b.rounds_in_burst)
                    | u64::from(b.slot.unwrap_or(255)) << 32
                    | u64::from(b.hardpoint.unwrap_or(0)) << 40,
            );
            out.push(
                u64::from(b.load.suppression.to_bits()) << 4
                    | u64::from(b.load.spent)
                    | u64::from(b.load.scattered) << 1
                    | u64::from(b.unseen) << 2
                    | u64::from(b.by_soldier) << 3,
            );
            out.push(
                u64::from(b.load.merged_mult.to_bits()) << 32 | u64::from(b.load.snipe.to_bits()),
            );
            for v in b.load.straggler.iter().flat_map(|&(x, z, reach)| [x, z, reach]) {
                out.push(u64::from(v.to_bits()));
            }
            for &(round, damage) in &b.load.hits {
                out.push(u64::from(round) << 32 | u64::from(damage.to_bits()));
            }
        }
        for (&id, sq) in &self.squads {
            out.extend(sq.fallen.iter().map(|&i| 0x5302_0000_0000_0000 | u64::from(id) << 8 | u64::from(i)));
        }
        for r in &self.m53.late_rounds {
            out.push(r.tick << 32 | u64::from(r.squad_id));
            out.push(u64::from(r.dx.to_bits()) << 32 | u64::from(r.dz.to_bits()));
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

/// BUG-412: rounds a vehicle cannon's burst streams over its retail burst duration, or
/// `None` for a single-shot gun (or an MG, whose shot event already stands for a burst). The
/// M5's Quad .50 streams its 35 rounds too: four barrels firing for two seconds. So does the
/// jet of a flame tank, a round a second for as long as it plays.
pub fn vehicle_burst(attacker: &Squad, rounds: u32) -> Option<u32> {
    (attacker.role.is_vehicle()
        && (attacker.weapon.is_cannon
            || crate::combat::flamethrowers::fires_tank_flame(attacker)
            || attacker.weapon.weapon_stem == crate::combat::situational_modifiers::QUAD_FIFTY)
        && !attacker.weapon.is_mortar
        && attacker.weapon.rounds_per_burst > 1
        && attacker.weapon.burst_duration_secs > SIM_DT
        && rounds > 1)
        .then_some(rounds)
}
