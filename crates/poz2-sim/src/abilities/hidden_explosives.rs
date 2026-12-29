//! Enemy demolition charges a team can see and shoot, and mines that stay hidden without a sweeper.
//!
//! * demolition charges: `attrib/ebps/props/demo_charge_mp.rgd` (`health_ext.hitpoints`
//!   40, `armor` 4, a 100-weight `detonate_demolition_charge` critical for every weapon
//!   class but flame at any health, `death_actions.self_destruction_action`,
//!   `type_ext.weapon_targeting` `manual_only`), `demo_charge_usf_rangers.rgd` (40 HP,
//!   armor 35, `no_targeting`) and `avre_crew_demo_charge.rgd` (40 HP, armor 1);
//!
//! Retail numbers come from `AttribArchive.sga`, patch 4.0.24336.0.

use poz2_map::portable_math::PortableMath;
use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use crate::{
    deflection_chip_damage, det_roll, dist_sq, shot_penetrates, squad_fires_flame, DemoCharge,
    FieldDefense, MINE_SWEEP_RADIUS, OrderKind, PlayerId, SIM_DT, ShotEvent, SimWorld, Squad,
    SquadId, TeamId, TickerKind,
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
            sq.turret_yaw = (cx - sx).patan2(cz - sz);
            if !ready {
                continue;
            }
            let dist = d2.sqrt();
            let flame = squad_fires_flame(sq);
            let w = sq.weapon.clone();
            let hardpoint = Some(sq.main_hardpoint());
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
                shooter_id: Some(sid),
                hardpoint,
                from: (sx, sz),
                to: (cx, cz),
                team,
                is_cannon: w.is_cannon,
                hit,
                penetrated,
                is_sniper: false,
                sniper_kill: false,
                weapon_stem: crate::combat::weapon_stem::shot_stem(&w),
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
