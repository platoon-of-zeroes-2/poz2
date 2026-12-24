//! Milestone 39 lane A: enemy demolition charges you can see and shoot, mines that stay
//! hidden without a sweeper, the fixed 4×3 retail command card, the retail camera
//! constants, shorter off-map walk-ons and the per-player AI takeover switch.
//!
//! Retail sources (patch 4.0.24336.0):
//!
//! * demolition charges: `attrib/ebps/props/demo_charge_mp.rgd` (`health_ext.hitpoints`
//!   40, `armor` 4, a 100-weight `detonate_demolition_charge` critical for every weapon
//!   class but flame at any health, `death_actions.self_destruction_action`,
//!   `type_ext.weapon_targeting` `manual_only`), `demo_charge_usf_rangers.rgd` (40 HP,
//!   armor 35, `no_targeting`) and `avre_crew_demo_charge.rgd` (40 HP, armor 1);
//! * the command card: `ability_bag.ui_position` of every playable squad's abilities is
//!   `row * 10 + column` with rows 2-3 and columns 1-4 only, under the core-order row;
//! * the camera: `data/camera.lua` (there is no `attrib/camera` blueprint in the
//!   archives): `DistMax=38`, `DistMin=1`, `DistMinGround=2`, `FieldOfView=59`,
//!   `DefaultHeight=38`, `DefaultDeclination=40`, `DeclAbove=80`, `DeclBelow=1`,
//!   `DefaultAngle=-45`.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::m23::AbilityLockReason;
use crate::squad_kits::AbilityArchetype;
use crate::{
    DemoCharge, FieldDefense, MINE_SWEEP_RADIUS, OrderKind, PlayerId, SIM_DT, ShotEvent, SimWorld,
    Squad, SquadId, SquadRole, TeamId, TickerKind, deflection_chip_damage, det_roll, dist_sq,
    is_conscript_squad, is_merge_target, shot_penetrates, squad_can_attack_ground,
    squad_can_build_building, squad_can_build_defense, squad_can_manually_retreat,
    squad_fires_flame,
};

// ---------------------------------------------------------------------------------------
// 1. Demolition charges
// ---------------------------------------------------------------------------------------

/// `demo_charge_mp` `health_ext.hitpoints` (every retail demolition-charge entity has 40).
pub const DEMO_CHARGE_HP: f32 = 40.0;
/// `demo_charge_mp` `health_ext.armor`.
pub const DEMO_CHARGE_ARMOR: f32 = 4.0;
/// `demo_charge_usf_rangers` `health_ext.armor`.
pub const RANGER_DEMO_CHARGE_ARMOR: f32 = 35.0;
/// `avre_crew_demo_charge` `health_ext.armor`.
pub const AVRE_DEMO_CHARGE_ARMOR: f32 = 1.0;
/// `demo_charge_mp` `camouflage_ext.detection_radius`: in retail an enemy charge shows
/// only to units this close. JD chose plain sight instead (any friendly vision outside fog
/// of war), so the sim does not use it; it stays here as the retail reference.
pub const RETAIL_DEMO_CHARGE_DETECTION_RADIUS_M: f32 = 13.0;
/// Shortest re-fire interval at a charge (s), for weapons with a tiny cooldown.
pub const DEMO_CHARGE_MIN_SHOT_SECS: f32 = 0.6;
/// An Attack Ground aimed this close to an enemy charge the player can see shoots the
/// charge instead (m).
pub const DEMO_CHARGE_ATTACK_GROUND_PICK_M: f32 = 2.5;

/// The retail entity an ability's charge spawns, with its health block.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RetailDemoChargeProfile {
    /// `attrib/ebps/props/**/<ebps>.rgd` stem.
    pub ebps: &'static str,
    pub hp: f32,
    pub armor: f32,
    /// `type_ext.weapon_targeting` is not `no_targeting`: enemies can order an attack on it.
    pub targetable: bool,
}

/// The retail demolition-charge entity behind the ability that planted it. Engineers,
/// Combat Engineers, Commandos and Paratrooper timed charges plant `demo_charge_mp`;
/// Rangers plant the untargetable `demo_charge_usf_rangers`; AVRE crews their own.
pub fn retail_demo_charge_profile(ability_stem: &str) -> RetailDemoChargeProfile {
    let s = ability_stem.to_ascii_lowercase();
    if s.contains("ranger") {
        RetailDemoChargeProfile {
            ebps: "demo_charge_usf_rangers",
            hp: DEMO_CHARGE_HP,
            armor: RANGER_DEMO_CHARGE_ARMOR,
            targetable: false,
        }
    } else if s.contains("avre") {
        RetailDemoChargeProfile {
            ebps: "avre_crew_demo_charge",
            hp: DEMO_CHARGE_HP,
            armor: AVRE_DEMO_CHARGE_ARMOR,
            targetable: true,
        }
    } else {
        RetailDemoChargeProfile {
            ebps: "demo_charge_mp",
            hp: DEMO_CHARGE_HP,
            armor: DEMO_CHARGE_ARMOR,
            targetable: true,
        }
    }
}

/// Milestone 39 bookkeeping.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct M39State {
    /// The ability that planted each demolition charge, by charge id (its retail entity).
    #[serde(default)]
    pub demo_charge_stems: BTreeMap<u32, String>,
    /// Damage each charge has taken, by charge id. A charge missing here is unhurt.
    #[serde(default)]
    pub demo_charge_damage: BTreeMap<u32, f32>,
    /// Seconds until each squad attacking a charge may fire at it again.
    #[serde(default)]
    pub demo_attack_cooldowns: BTreeMap<SquadId, f32>,
}

impl SimWorld {
    /// Record which ability planted charge `id` (called when the charge is placed).
    pub(crate) fn m39_note_demo_charge(&mut self, id: u32, ability_stem: &str) {
        self.m39
            .demo_charge_stems
            .insert(id, ability_stem.to_string());
    }

    /// The retail entity profile of charge `charge_id`.
    pub fn demo_charge_profile(&self, charge_id: u32) -> RetailDemoChargeProfile {
        retail_demo_charge_profile(
            self.m39
                .demo_charge_stems
                .get(&charge_id)
                .map_or("", String::as_str),
        )
    }

    /// `(hp, max_hp)` of charge `charge_id`, `None` when there is no such charge.
    pub fn demo_charge_hp(&self, charge_id: u32) -> Option<(f32, f32)> {
        self.demo_charges.iter().find(|c| c.id == charge_id)?;
        let max = self.demo_charge_profile(charge_id).hp;
        let taken = self
            .m39
            .demo_charge_damage
            .get(&charge_id)
            .copied()
            .unwrap_or(0.0);
        Some(((max - taken).max(0.0), max))
    }

    /// Whether `team` sees `charge`. Its own team always does. An enemy sees a charge being
    /// planted or planted (armed, counting down, or going off) whenever the spot is in its
    /// sight ([`SimWorld::is_point_visible_to_team`]): no mine sweeper needed, never under
    /// fog of war (JD's rule for Milestone 39; retail's own camouflage would hide it beyond
    /// [`RETAIL_DEMO_CHARGE_DETECTION_RADIUS_M`]).
    pub fn is_demo_charge_visible_to_team(&self, team: TeamId, charge: &DemoCharge) -> bool {
        if charge.team == team {
            return true;
        }
        self.is_point_visible_to_team(team, charge.x, charge.z)
    }

    /// Whether `team` may order an attack on `charge`: an enemy charge it sees whose retail
    /// entity takes manual targeting (Ranger charges do not).
    pub fn demo_charge_is_targetable_by(&self, team: TeamId, charge: &DemoCharge) -> bool {
        charge.team != team
            && !charge.detonating
            && self.demo_charge_profile(charge.id).targetable
            && self.is_demo_charge_visible_to_team(team, charge)
    }

    /// The enemy charge `team` can target nearest `(x, z)` within `reach` metres.
    pub fn targetable_demo_charge_near(
        &self,
        team: TeamId,
        x: f32,
        z: f32,
        reach: f32,
    ) -> Option<u32> {
        self.demo_charges
            .iter()
            .filter(|c| {
                dist_sq(c.x, c.z, x, z) <= reach * reach
                    && self.demo_charge_is_targetable_by(team, c)
            })
            .min_by(|a, b| dist_sq(a.x, a.z, x, z).total_cmp(&dist_sq(b.x, b.z, x, z)))
            .map(|c| c.id)
    }

    /// Whether `team` sees mine `d`: its own team always; an enemy only within
    /// [`MINE_SWEEP_RADIUS`] of one of its own working mine sweepers. Sight alone never
    /// shows a mine. Non-mine defenses follow ordinary sight.
    pub fn is_field_defense_visible_to_team(&self, team: TeamId, d: &FieldDefense) -> bool {
        if d.team == team {
            return true;
        }
        if !d.kind.is_mine() {
            return self.is_point_visible_to_team(team, d.x, d.z);
        }
        let r2 = MINE_SWEEP_RADIUS * MINE_SWEEP_RADIUS;
        self.squads.values().any(|s| {
            s.team == team
                && s.models > 0
                && s.has_minesweeper
                && s.boarded_in.is_none()
                && dist_sq(s.x, s.z, d.x, d.z) <= r2
        })
    }

    /// The range a squad shoots a charge from (m).
    fn demo_attack_range(sq: &Squad) -> f32 {
        sq.weapon.range_far.clamp(6.0, 45.0)
    }

    /// [`crate::SimCommand::AttackDemoCharge`]: walk into weapon range of an enemy charge
    /// the squad's team can see and shoot it. Returns whether the order was taken.
    pub fn order_attack_demo_charge(
        &mut self,
        player_id: PlayerId,
        squad_id: SquadId,
        charge_id: u32,
    ) -> bool {
        let Some((sx, sz, team, agent, range)) = self
            .squads
            .get(&squad_id)
            .filter(|s| {
                s.owner == player_id
                    && s.models > 0
                    && !s.retreating
                    && s.weapon_online()
                    && s.weapon.damage > 0.0
                    && s.boarded_in.is_none()
            })
            .map(|s| (s.x, s.z, s.team, s.nav_agent(), Self::demo_attack_range(s)))
        else {
            return false;
        };
        let Some((cx, cz)) = self
            .demo_charges
            .iter()
            .find(|c| c.id == charge_id && self.demo_charge_is_targetable_by(team, c))
            .map(|c| (c.x, c.z))
        else {
            return false;
        };
        self.release_garrison_for_order(player_id, squad_id);
        let in_range = dist_sq(sx, sz, cx, cz) <= range * range;
        let path = if in_range {
            Vec::new()
        } else {
            self.nav.find_path_for(sx, sz, cx, cz, agent)
        };
        if let Some(sq) = self.squads.get_mut(&squad_id) {
            sq.order = OrderKind::AttackDemoCharge(charge_id);
            sq.capturing_point = None;
            sq.focus_target = None;
            sq.focus_building = None;
            if in_range {
                sq.waypoints.clear();
                sq.target_pos = None;
            } else {
                sq.waypoints = if path.is_empty() {
                    vec![(cx, cz)]
                } else {
                    path
                };
                sq.target_pos = sq.waypoints.first().copied();
            }
        }
        true
    }

    /// Set charge `charge_id` off where it lies: a hit set off its retail
    /// `detonate_demolition_charge` critical, or its health ran out (`self_destruction`).
    /// It blows up on the next tick's demolition step, hurting whoever stands near it.
    pub fn destroy_demo_charge(&mut self, charge_id: u32) -> bool {
        let Some(c) = self.demo_charges.iter_mut().find(|c| c.id == charge_id) else {
            return false;
        };
        if c.detonating && c.fuse_secs <= SIM_DT {
            return false;
        }
        c.arm_secs = 0.0;
        c.detonating = true;
        c.fuse_secs = SIM_DT;
        let (x, z) = (c.x, c.z);
        self.push_ticker(x, z, "DEMO CHARGE DESTROYED!", TickerKind::Critical);
        true
    }

    /// Squads attacking a charge walk into range, stop and shoot it; the first penetrating
    /// non-flame hit sets it off (retail critical weight 100 at any health), and any damage
    /// that takes it to zero health does too.
    pub(crate) fn step_m39(&mut self) {
        // Forget charges that are gone.
        let live: std::collections::BTreeSet<u32> =
            self.demo_charges.iter().map(|c| c.id).collect();
        self.m39
            .demo_charge_damage
            .retain(|id, _| live.contains(id));
        self.m39.demo_charge_stems.retain(|id, _| live.contains(id));
        for cd in self.m39.demo_attack_cooldowns.values_mut() {
            *cd = (*cd - SIM_DT).max(0.0);
        }
        let attackers: Vec<(SquadId, u32)> = self
            .squads
            .values()
            .filter_map(|s| match s.order {
                OrderKind::AttackDemoCharge(cid) => Some((s.id, cid)),
                _ => None,
            })
            .collect();
        self.m39
            .demo_attack_cooldowns
            .retain(|id, cd| *cd > 0.0 || attackers.iter().any(|(a, _)| a == id));
        for (sid, cid) in attackers {
            let Some(sq) = self.squads.get(&sid) else {
                continue;
            };
            let (team, sx, sz, range, agent) = (
                sq.team,
                sq.x,
                sq.z,
                Self::demo_attack_range(sq),
                sq.nav_agent(),
            );
            let able =
                sq.models > 0 && !sq.retreating && sq.weapon_online() && sq.boarded_in.is_none();
            let target = self
                .demo_charges
                .iter()
                .find(|c| c.id == cid && self.demo_charge_is_targetable_by(team, c))
                .map(|c| (c.x, c.z));
            let Some((cx, cz)) = target.filter(|_| able) else {
                if let Some(sq) = self.squads.get_mut(&sid) {
                    sq.order = OrderKind::None;
                }
                continue;
            };
            let d2 = dist_sq(sx, sz, cx, cz);
            if d2 > range * range {
                let idle = self
                    .squads
                    .get(&sid)
                    .is_some_and(|s| s.waypoints.is_empty() && s.target_pos.is_none());
                if idle {
                    let path = self.nav.find_path_for(sx, sz, cx, cz, agent);
                    if let Some(sq) = self.squads.get_mut(&sid) {
                        sq.waypoints = if path.is_empty() {
                            vec![(cx, cz)]
                        } else {
                            path
                        };
                        sq.target_pos = sq.waypoints.first().copied();
                    }
                }
                continue;
            }
            // In range: hold and fire.
            let ready = self
                .m39
                .demo_attack_cooldowns
                .get(&sid)
                .copied()
                .unwrap_or(0.0)
                <= 0.0;
            let Some(sq) = self.squads.get_mut(&sid) else {
                continue;
            };
            sq.waypoints.clear();
            sq.target_pos = None;
            sq.cur_speed = 0.0;
            sq.turret_yaw = (cx - sx).atan2(cz - sz);
            if !ready {
                continue;
            }
            let dist = d2.sqrt();
            let flame = squad_fires_flame(sq);
            let w = sq.weapon.clone();
            let reload_share = if w.mag_size > 1 {
                w.reload_secs / w.mag_size as f32
            } else {
                w.reload_secs
            };
            let cycle = (w.cooldown_secs + w.aim_time_secs + reload_share.max(0.0))
                .max(DEMO_CHARGE_MIN_SHOT_SECS);
            self.m39.demo_attack_cooldowns.insert(sid, cycle);
            let armor = self.demo_charge_profile(cid).armor.max(0.1);
            // Retail `target_size` 1: the weapon's own accuracy at this range.
            let acc = if flame {
                1.0
            } else {
                w.interp_accuracy(dist).clamp(0.05, 1.0)
            };
            let hit = det_roll(self.tick, sid, 0xdc39 ^ cid) <= acc;
            let pen_ratio = w.interp_penetration(dist) / armor;
            let penetrated =
                hit && shot_penetrates(det_roll(self.tick, sid, 0xdc3a ^ cid), pen_ratio);
            self.last_shots.push(ShotEvent {
                from: (sx, sz),
                to: (cx, cz),
                team,
                is_cannon: w.is_cannon,
                hit,
                penetrated,
                is_sniper: false,
                sniper_kill: false,
                weapon_stem: crate::m36::shot_stem(&w),
            });
            if !hit {
                continue;
            }
            let dealt = if penetrated {
                w.damage
            } else {
                deflection_chip_damage(w.damage, w.deflection_damage_multiplier)
            };
            let taken = self.m39.demo_charge_damage.entry(cid).or_insert(0.0);
            *taken += dealt.max(0.0);
            let dead = *taken >= self.demo_charge_profile(cid).hp;
            if (penetrated && !flame) || dead {
                self.destroy_demo_charge(cid);
            }
        }
    }

    pub(crate) fn hash_m39(&self, h: &mut u64) {
        let mut mix = |v: u64| {
            *h ^= v;
            *h = h.wrapping_mul(0x0000_0100_0000_01b3);
        };
        for (id, dmg) in &self.m39.demo_charge_damage {
            mix(u64::from(*id));
            mix(u64::from(dmg.to_bits()));
        }
        for (id, stem) in &self.m39.demo_charge_stems {
            mix(u64::from(*id));
            mix(crate::fnv1a(stem.as_bytes()));
        }
        for (id, cd) in &self.m39.demo_attack_cooldowns {
            mix(u64::from(*id) | 1 << 40);
            mix(u64::from(cd.to_bits()));
        }
        for p in &self.players {
            mix(u64::from(p.ai_takeover) | (u64::from(p.id) << 8));
        }
    }
}

// ---------------------------------------------------------------------------------------
// 2. The fixed 4×3 command card
// ---------------------------------------------------------------------------------------

/// Columns of the retail command card.
pub const COMMAND_CARD_COLUMNS: usize = 4;
/// Rows of the retail command card.
pub const COMMAND_CARD_ROWS: usize = 3;
/// Slots of the retail command card (`[Option<CommandCardAction>; 12]`).
pub const COMMAND_CARD_SLOTS: usize = COMMAND_CARD_COLUMNS * COMMAND_CARD_ROWS;
/// The retail grid hotkeys, slot by slot: `Q W E R` / `A S D F` / `Z X C V`.
pub const COMMAND_CARD_HOTKEYS: [&str; COMMAND_CARD_SLOTS] =
    ["Q", "W", "E", "R", "A", "S", "D", "F", "Z", "X", "C", "V"];

/// Slots of the core-order row.
pub const SLOT_ATTACK_MOVE: usize = 0;
pub const SLOT_STOP: usize = 1;
/// Attack Ground for weapons that can (cannons, mortars, AT, rockets, flamers); Reverse
/// for vehicles.
pub const SLOT_GROUND_OR_REVERSE: usize = 2;
pub const SLOT_RETREAT: usize = 3;

/// What a command-card slot does.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum CommandCardActionKind {
    AttackMove,
    Stop,
    AttackGround,
    ReverseMove,
    Retreat,
    /// Buy one soldier back (infantry and team weapons).
    Reinforce,
    /// Conscripts: merge into an under-strength friendly squad.
    Merge,
    /// Transport with a squad aboard: let it out.
    Unload,
    /// Engineers and line infantry: open the construction menu.
    BuildMenu,
    /// Engineers and crews without a retail repair ability: repair a friendly vehicle.
    RepairVehicle,
    /// Hold fire for a squad without a retail kit (snipers, AT guns, mortars).
    HoldFire,
    /// Prioritize Vehicles for a squad without a retail kit (AT guns, armour).
    PrioritizeVehicles,
    /// One button of the squad's retail kit (`SimCommand::ActivateSquadAbility`).
    Ability {
        /// The variant the button fires now.
        stem: String,
        archetype: AbilityArchetype,
        /// `ability_bag.ui_position` of that variant.
        ui_pos_raw: u32,
    },
}

/// One occupied slot of a squad's command card.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CommandCardAction {
    /// `0..12`: row-major, `slot / 4` is the row, `slot % 4` the column.
    pub slot: usize,
    pub kind: CommandCardActionKind,
    pub enabled: bool,
    /// Why the button is greyed out (`None` when enabled).
    pub disabled_reason: Option<&'static str>,
}

impl CommandCardAction {
    fn new(slot: usize, kind: CommandCardActionKind, reason: Option<&'static str>) -> Self {
        Self {
            slot,
            kind,
            enabled: reason.is_none(),
            disabled_reason: reason,
        }
    }

    /// The slot's grid hotkey (`Q`..`V`).
    pub fn hotkey(&self) -> &'static str {
        COMMAND_CARD_HOTKEYS[self.slot.min(COMMAND_CARD_SLOTS - 1)]
    }
}

/// The grid slot of a retail `ui_position` (`row * 10 + column`, rows 2-3, columns 1-4):
/// row 2 is `A S D F`, row 3 `Z X C V`. `None` outside the ability rows.
pub fn retail_ui_pos_slot(ui_pos_raw: u32) -> Option<usize> {
    let (row, col) = (ui_pos_raw / 10, ui_pos_raw % 10);
    if !(2..=3).contains(&row) || !(1..=4).contains(&col) {
        return None;
    }
    Some((row as usize - 1) * COMMAND_CARD_COLUMNS + col as usize - 1)
}

/// Ability-row slots a displaced button or a context action may take, in order.
const FALLBACK_SLOTS: [usize; 8] = [4, 7, 5, 6, 8, 11, 9, 10];

/// Plain-language text of an ability lock.
pub fn ability_lock_text(r: AbilityLockReason) -> &'static str {
    match r {
        AbilityLockReason::Vet(1) => "Requires Veterancy 1",
        AbilityLockReason::Vet(2) => "Requires Veterancy 2",
        AbilityLockReason::Vet(_) => "Requires Veterancy 3",
        AbilityLockReason::Commander => "Requires a commander unlock",
        AbilityLockReason::Tech => "Requires research or an upgrade",
        AbilityLockReason::Resources => "Not enough resources",
        AbilityLockReason::Cooldown => "Recharging",
        AbilityLockReason::AlreadyUsed => "Already used",
    }
}

/// How visible a locked ability button stays when two share a slot: usable first, then
/// ones only waiting (recharge, price, veterancy), then the research- and commander-gated.
fn lock_rank(r: Option<AbilityLockReason>) -> u8 {
    match r {
        None => 0,
        Some(
            AbilityLockReason::Cooldown
            | AbilityLockReason::Resources
            | AbilityLockReason::AlreadyUsed,
        ) => 1,
        Some(AbilityLockReason::Vet(_)) => 2,
        Some(AbilityLockReason::Tech) => 3,
        Some(AbilityLockReason::Commander) => 4,
    }
}

impl SimWorld {
    /// Why squad `sq` cannot reinforce right now (`None` when it can), mirroring
    /// [`crate::SimCommand::Reinforce`].
    pub fn reinforce_block_reason(&self, sq: &Squad) -> Option<&'static str> {
        if sq.role.is_vehicle() {
            return Some("Vehicles cannot reinforce");
        }
        if sq.retreating {
            return Some("Retreating");
        }
        if sq.models + sq.reinforce_queue as u32 + 1 > sq.max_models {
            return Some("Squad at full strength");
        }
        if !self.can_reinforce_squad_at(sq.id) {
            return Some("Move near a base building, half-track or reinforcement point");
        }
        let faction = self
            .players
            .get(sq.owner as usize)
            .map_or(sq.origin_faction, |p| p.faction);
        let (cost, _) = self.reinforce_cost_and_time(faction, sq.id);
        let mp = self
            .players
            .get(sq.owner as usize)
            .map_or(0.0, |p| p.resources.manpower);
        (mp < cost).then_some("Not enough manpower")
    }

    /// The squad's command card as the retail fixed 4×3 grid. Every button keeps its slot
    /// whatever else the squad can do, so the card never changes size:
    ///
    /// * row 0 (`Q W E R`): Attack Move, Stop, Attack Ground (any weapon that may) or
    ///   Reverse (vehicles), Retreat (everything but vehicles, wheeled AT guns and towed
    ///   howitzers: retail `withdraw_only`);
    /// * rows 1-2 (`A S D F`, `Z X C V`): the retail kit's ability buttons at their
    ///   `ability_bag.ui_position` (row 2 / row 3, columns 1-4). Two retail buttons that
    ///   share a position are alternatives gated by different requirements: the usable one
    ///   keeps the slot and a second usable one moves to a free slot;
    /// * context actions in the free ability slots (`A` and `F` first): Reinforce,
    ///   Merge (Conscripts), Unload (transports), the build menu (engineers, line
    ///   infantry), Repair (vehicle repairers without a retail repair button), a vehicle's
    ///   Attack Ground, and Hold Fire / Prioritize Vehicles for squads without a kit.
    ///
    /// `None` slots are empty (drawn as blank tiles). Squad upgrades stay in their own
    /// column (retail `upgrade_bag.ui_position` is a separate panel).
    pub fn audit_command_card_slots(
        &self,
        squad_id: SquadId,
    ) -> [Option<CommandCardAction>; COMMAND_CARD_SLOTS] {
        self.command_card_layout(squad_id).0
    }

    /// [`Self::audit_command_card_slots`] and how many buttons found no free slot (always
    /// zero for the retail roster; the 163-squad audit test pins it).
    pub fn command_card_layout(
        &self,
        squad_id: SquadId,
    ) -> ([Option<CommandCardAction>; COMMAND_CARD_SLOTS], usize) {
        let mut overflow = 0usize;
        let mut card: [Option<CommandCardAction>; COMMAND_CARD_SLOTS] = Default::default();
        let Some(sq) = self.squads.get(&squad_id) else {
            return (card, 0);
        };
        let arriving = self
            .is_entering_battlefield(sq)
            .then_some("Arriving on the battlefield");
        let vehicle = sq.role.is_vehicle();

        // Row 0: core orders.
        if sq.weapon.damage > 0.0 {
            let reason =
                arriving.or_else(|| (!sq.weapon_online()).then_some("Weapon out of action"));
            card[SLOT_ATTACK_MOVE] = Some(CommandCardAction::new(
                SLOT_ATTACK_MOVE,
                CommandCardActionKind::AttackMove,
                reason,
            ));
        }
        card[SLOT_STOP] = Some(CommandCardAction::new(
            SLOT_STOP,
            CommandCardActionKind::Stop,
            arriving,
        ));
        let can_ground = squad_can_attack_ground(sq);
        if vehicle {
            let reason = arriving
                .or_else(|| sq.engine_destroyed.then_some("Engine destroyed"))
                .or_else(|| sq.retreating.then_some("Retreating"));
            card[SLOT_GROUND_OR_REVERSE] = Some(CommandCardAction::new(
                SLOT_GROUND_OR_REVERSE,
                CommandCardActionKind::ReverseMove,
                reason,
            ));
        } else if can_ground {
            let reason = arriving
                .or_else(|| sq.retreating.then_some("Retreating"))
                .or_else(|| (!sq.weapon_online()).then_some("Weapon out of action"));
            card[SLOT_GROUND_OR_REVERSE] = Some(CommandCardAction::new(
                SLOT_GROUND_OR_REVERSE,
                CommandCardActionKind::AttackGround,
                reason,
            ));
        }
        if squad_can_manually_retreat(sq) {
            let reason = arriving.or_else(|| sq.retreating.then_some("Already retreating"));
            card[SLOT_RETREAT] = Some(CommandCardAction::new(
                SLOT_RETREAT,
                CommandCardActionKind::Retreat,
                reason,
            ));
        }

        // Rows 1-2: the retail kit at its retail positions. A button behind an unmet
        // `usage_and_display` requirement is not on the card; of the buttons that share one
        // retail position (alternatives gated by different requirements) one shows: the
        // usable one, else the least locked, else the most specific (most gates met).
        let mut by_slot: BTreeMap<usize, Vec<(u8, usize, usize, CommandCardAction)>> =
            BTreeMap::new();
        let mut unplaced = Vec::new();
        if let Some(kit) = self.squad_kit(sq) {
            for (i, v) in self
                .squad_retail_abilities(squad_id)
                .into_iter()
                .enumerate()
            {
                let shown = kit
                    .buttons()
                    .into_iter()
                    .find(|b| b.iter().any(|a| a.stem == v.spec.stem))
                    .is_none_or(|b| b.iter().any(|a| self.ability_displayed(sq, a)));
                if !shown {
                    continue;
                }
                let reason = arriving
                    .or_else(|| {
                        (sq.retreating && v.spec.target_mode.replaces_order())
                            .then_some("Retreating")
                    })
                    .or_else(|| v.locked_reason.map(ability_lock_text));
                let action = CommandCardAction::new(
                    0,
                    CommandCardActionKind::Ability {
                        stem: v.spec.stem.clone(),
                        archetype: v.spec.archetype,
                        ui_pos_raw: v.spec.ui_pos_raw,
                    },
                    reason,
                );
                let rank = lock_rank(v.locked_reason);
                match retail_ui_pos_slot(v.spec.ui_pos_raw) {
                    Some(slot) => by_slot.entry(slot).or_default().push((
                        rank,
                        usize::MAX - v.spec.gates.len(),
                        i,
                        action,
                    )),
                    None => unplaced.push(action),
                }
            }
        }
        for (slot, mut rivals) in by_slot {
            rivals.sort_by_key(|r| (r.0, r.1, r.2));
            let (_, _, _, a) = rivals.swap_remove(0);
            card[slot] = Some(CommandCardAction { slot, ..a });
        }
        let mut place = |card: &mut [Option<CommandCardAction>; COMMAND_CARD_SLOTS],
                         a: CommandCardAction| {
            match FALLBACK_SLOTS.iter().copied().find(|s| card[*s].is_none()) {
                Some(slot) => card[slot] = Some(CommandCardAction { slot, ..a }),
                None => overflow += 1,
            }
        };
        for a in unplaced {
            place(&mut card, a);
        }

        // Context actions in the free ability slots.
        let kit = self.squad_kit(sq);
        if !vehicle {
            let reason = arriving.or_else(|| self.reinforce_block_reason(sq));
            place(
                &mut card,
                CommandCardAction::new(0, CommandCardActionKind::Reinforce, reason),
            );
        }
        let faction = self
            .players
            .get(sq.owner as usize)
            .map(|p| p.faction)
            .unwrap_or(sq.origin_faction);
        let kit_merges = kit.is_some_and(|k| k.abilities.iter().any(|a| a.stem.contains("merge")));
        if !kit_merges && is_conscript_squad(faction, sq.role, &sq.display_name) {
            let target = self
                .squads
                .values()
                .any(|t| t.id != sq.id && t.owner == sq.owner && is_merge_target(t));
            let reason = arriving
                .or_else(|| sq.retreating.then_some("Retreating"))
                .or_else(|| (!target).then_some("No under-strength squad to merge into"));
            place(
                &mut card,
                CommandCardAction::new(0, CommandCardActionKind::Merge, reason),
            );
        }
        if sq.is_transport_capable() {
            let reason = arriving.or_else(|| {
                sq.transport_occupant
                    .is_none()
                    .then_some("No passengers aboard")
            });
            place(
                &mut card,
                CommandCardAction::new(0, CommandCardActionKind::Unload, reason),
            );
        }
        let builds = squad_can_build_building(sq)
            || squad_can_build_defense(sq, crate::FieldDefenseKind::Sandbags)
            || squad_can_build_defense(sq, crate::FieldDefenseKind::SlitTrench);
        if builds {
            let reason = arriving.or_else(|| sq.retreating.then_some("Retreating"));
            place(
                &mut card,
                CommandCardAction::new(0, CommandCardActionKind::BuildMenu, reason),
            );
        }
        let kit_repairs = kit.is_some_and(|k| k.has_archetype(AbilityArchetype::Repair));
        if !vehicle && !kit_repairs && self.can_squad_repair_vehicles(sq.id) {
            let reason = arriving.or_else(|| sq.retreating.then_some("Retreating"));
            place(
                &mut card,
                CommandCardAction::new(0, CommandCardActionKind::RepairVehicle, reason),
            );
        }
        if vehicle && can_ground {
            let reason = arriving
                .or_else(|| sq.retreating.then_some("Retreating"))
                .or_else(|| (!sq.weapon_online()).then_some("Weapon out of action"));
            place(
                &mut card,
                CommandCardAction::new(0, CommandCardActionKind::AttackGround, reason),
            );
        }
        if kit.is_none() {
            if matches!(
                sq.role,
                SquadRole::Sniper | SquadRole::AtGun | SquadRole::Mortar
            ) {
                place(
                    &mut card,
                    CommandCardAction::new(0, CommandCardActionKind::HoldFire, arriving),
                );
            }
            if sq.role == SquadRole::AtGun || sq.role.is_heavy_armor() {
                place(
                    &mut card,
                    CommandCardAction::new(0, CommandCardActionKind::PrioritizeVehicles, arriving),
                );
            }
        }
        (card, overflow)
    }
}

// ---------------------------------------------------------------------------------------
// 3. Retail camera
// ---------------------------------------------------------------------------------------

/// `data/camera.lua` `DistMin`: the closest zoom (m) when focused on an entity.
pub const RETAIL_CAMERA_DIST_MIN_M: f32 = 1.0;
/// `DistMinGround`: the closest zoom (m) when focused on the terrain.
pub const RETAIL_CAMERA_DIST_MIN_GROUND_M: f32 = 2.0;
/// `DistMax`: the retail default maximum zoom distance (m), eye to focus point.
pub const RETAIL_CAMERA_DIST_MAX_M: f32 = 38.0;
/// `DefaultHeight`: the zoom a match starts at (m), the same as the maximum.
pub const RETAIL_CAMERA_DEFAULT_DIST_M: f32 = 38.0;
/// `FieldOfView` (degrees; read as the vertical angle).
pub const RETAIL_CAMERA_FOV_DEG: f32 = 59.0;
/// `DefaultDeclination`: degrees above the ground the camera looks down from at start.
pub const RETAIL_CAMERA_DEFAULT_DECLINATION_DEG: f32 = 40.0;
/// `DeclAbove`: the steepest declination the player can tilt to (degrees).
pub const RETAIL_CAMERA_DECL_ABOVE_DEG: f32 = 80.0;
/// `DeclBelow`: the flattest declination (degrees).
pub const RETAIL_CAMERA_DECL_BELOW_DEG: f32 = 1.0;
/// `DefaultAngle`: the starting heading (degrees).
pub const RETAIL_CAMERA_DEFAULT_HEADING_DEG: f32 = -45.0;
/// The maximum zoom with Options → "Extended Camera Zoom" on (m, at the retail field of
/// view): 68 m frames the same ground as poz2's old 92 m ceiling at a 45° lens, so
/// players used to the old height keep it.
pub const EXTENDED_CAMERA_DIST_MAX_M: f32 = 68.0;

/// The camera keys of `data/camera.lua` that the constants above pin.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RetailCameraConfig {
    pub dist_min: f32,
    pub dist_min_ground: f32,
    pub dist_max: f32,
    pub default_height: f32,
    pub fov_deg: f32,
    pub default_declination_deg: f32,
    pub decl_above_deg: f32,
    pub decl_below_deg: f32,
    pub default_heading_deg: f32,
}

impl RetailCameraConfig {
    /// The constants above.
    pub const RETAIL: RetailCameraConfig = RetailCameraConfig {
        dist_min: RETAIL_CAMERA_DIST_MIN_M,
        dist_min_ground: RETAIL_CAMERA_DIST_MIN_GROUND_M,
        dist_max: RETAIL_CAMERA_DIST_MAX_M,
        default_height: RETAIL_CAMERA_DEFAULT_DIST_M,
        fov_deg: RETAIL_CAMERA_FOV_DEG,
        default_declination_deg: RETAIL_CAMERA_DEFAULT_DECLINATION_DEG,
        decl_above_deg: RETAIL_CAMERA_DECL_ABOVE_DEG,
        decl_below_deg: RETAIL_CAMERA_DECL_BELOW_DEG,
        default_heading_deg: RETAIL_CAMERA_DEFAULT_HEADING_DEG,
    };

    /// Read `key=value` lines of a retail camera Lua file (comments after `--` ignored).
    /// `None` when a key is missing.
    pub fn parse_lua(text: &str) -> Option<Self> {
        let mut vals: BTreeMap<String, f32> = BTreeMap::new();
        for line in text.lines() {
            let line = line.split("--").next().unwrap_or("").trim();
            let Some((k, v)) = line.split_once('=') else {
                continue;
            };
            if let Ok(v) = v.trim().parse::<f32>() {
                vals.insert(k.trim().to_string(), v);
            }
        }
        let g = |k: &str| vals.get(k).copied();
        Some(Self {
            dist_min: g("DistMin")?,
            dist_min_ground: g("DistMinGround")?,
            dist_max: g("DistMax")?,
            default_height: g("DefaultHeight")?,
            fov_deg: g("FieldOfView")?,
            default_declination_deg: g("DefaultDeclination")?,
            decl_above_deg: g("DeclAbove")?,
            decl_below_deg: g("DeclBelow")?,
            default_heading_deg: g("DefaultAngle")?,
        })
    }

    /// `data/camera.lua` from the mounted archives.
    pub fn load_from_vfs(vfs: &poz2_vfs::Vfs) -> Option<Self> {
        let bytes = vfs.read("data/camera.lua").ok()?;
        Self::parse_lua(&String::from_utf8_lossy(&bytes))
    }
}

/// The eye distance at a `render_vfov_deg` lens that frames the same ground as
/// `retail_dist_m` at the retail [`RETAIL_CAMERA_FOV_DEG`] (38 m retail is about 52 m at
/// a 45° lens).
pub fn camera_distance_for_fov(retail_dist_m: f32, render_vfov_deg: f32) -> f32 {
    let half = |deg: f32| (deg.to_radians() * 0.5).tan().max(1e-4);
    retail_dist_m * half(RETAIL_CAMERA_FOV_DEG) / half(render_vfov_deg)
}

// ---------------------------------------------------------------------------------------
// 4. Off-map walk-ons
// ---------------------------------------------------------------------------------------

/// A walk-on starts this many seconds of its own speed outside the playable edge (clamped
/// to [`crate::m21::WALK_ON_MIN_OUTSIDE_M`]..[`crate::m21::WALK_ON_MAX_OUTSIDE_M`]).
/// Milestone 39: 3 s (was 4.5 s, and up to 16 m out): JD found call-ins slow to arrive.
pub const WALK_ON_LEAD_SECS: f32 = 3.0;

/// Metres outside the playable edge a walk-on of `speed` m/s starts.
pub fn walk_on_outside_m(speed: f32) -> f32 {
    (speed * WALK_ON_LEAD_SECS).clamp(
        crate::m21::WALK_ON_MIN_OUTSIDE_M,
        crate::m21::WALK_ON_MAX_OUTSIDE_M,
    )
}

// ---------------------------------------------------------------------------------------
// 5. AI takeover
// ---------------------------------------------------------------------------------------

/// The default idle time before AI takes over an AFK player's army (s): JD's "more than 1
/// minute". The renderer's Options offer [`AI_TAKEOVER_AFK_SHORT_SECS`] too.
pub const AI_TAKEOVER_AFK_DEFAULT_SECS: f32 = 60.0;
/// The shorter AFK option (s).
pub const AI_TAKEOVER_AFK_SHORT_SECS: f32 = 30.0;

impl SimWorld {
    /// [`crate::SimCommand::SetAiTakeover`]: hand `player_id`'s army to the AI controller
    /// (or take it back). Part of the lockstep state (`state_hash`), so every peer agrees
    /// who commands an army after a toggle, an AFK takeover or a reconnect.
    pub fn set_ai_takeover(&mut self, player_id: PlayerId, enabled: bool) {
        let Some(p) = self.players.get_mut(player_id as usize) else {
            return;
        };
        if p.ai_takeover == enabled {
            return;
        }
        p.ai_takeover = enabled;
        let (x, z) = (p.hq_x, p.hq_z);
        // Milestone 53 (BUG-083): the continuous takeover clock restarts on every toggle.
        if enabled {
            self.m53.ai_takeover_since.insert(player_id, self.tick);
        } else {
            self.m53.ai_takeover_since.remove(&player_id);
        }
        let text = if enabled {
            "AI TAKEOVER ON"
        } else {
            "AI TAKEOVER OFF"
        };
        self.push_ticker(x, z, text, TickerKind::Xp);
    }

    /// Whether the AI commands `player_id`'s army right now.
    pub fn is_ai_takeover(&self, player_id: PlayerId) -> bool {
        self.players
            .get(player_id as usize)
            .is_some_and(|p| p.ai_takeover)
    }

    /// Players whose army the AI commands right now, by id.
    pub fn ai_takeover_players(&self) -> Vec<PlayerId> {
        self.players
            .iter()
            .filter(|p| p.ai_takeover)
            .map(|p| p.id)
            .collect()
    }
}

impl SimWorld {
    /// Attack Ground aimed within [`DEMO_CHARGE_ATTACK_GROUND_PICK_M`] of an enemy
    /// demolition charge the player's team can target becomes an attack on the charge.
    pub(crate) fn m39_gate_command(
        &self,
        player_id: PlayerId,
        cmd: crate::SimCommand,
    ) -> crate::SimCommand {
        if let crate::SimCommand::AttackGround { squad_id, x, z } = cmd {
            let team = self
                .squads
                .get(&squad_id)
                .filter(|s| s.owner == player_id)
                .map(|s| s.team);
            if let Some(charge_id) = team.and_then(|t| {
                self.targetable_demo_charge_near(t, x, z, DEMO_CHARGE_ATTACK_GROUND_PICK_M)
            }) {
                return crate::SimCommand::AttackDemoCharge {
                    squad_id,
                    charge_id,
                };
            }
        }
        cmd
    }
}
