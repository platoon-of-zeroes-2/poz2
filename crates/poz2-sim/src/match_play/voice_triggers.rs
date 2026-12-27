//! Events that make soldiers speak.
//!
//! Retail numbers come from `AttribArchive.sga`, patch 4.0.24336.0.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use crate::{
    dist_sq, BuildingKind, GrenadePayload, PlayerId, PointId, SimWorld, Squad, SquadId, SquadRole,
    TeamId,
};
use crate::vehicles::vehicle_criticals::VehicleCritical;

// ---------------------------------------------------------------------------------------
// Voice triggers (Milestone 38 contract)
// ---------------------------------------------------------------------------------------

/// The resource a refused order lacked.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ResourceDeniedKind {
    Manpower,
    Munitions,
    Fuel,
    Popcap,
}

/// One retail CoH2 speech trigger, as it happens in the simulation. Rebuilt every tick
/// ([`SimWorld::last_voice_events`]).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum VoiceTriggerEvent {
    /// An enemy grenade, Molotov or satchel is in the air toward this squad.
    GrenadeIncoming {
        team: TeamId,
        target_squad: SquadId,
        x: f32,
        z: f32,
        is_satchel: bool,
    },
    /// A soldier died in combat (not one who left to crew a weapon).
    ModelLost {
        squad_id: SquadId,
        team: TeamId,
        owner: PlayerId,
        x: f32,
        z: f32,
    },
    SquadWiped {
        team: TeamId,
        owner: PlayerId,
        display_name: String,
        role: SquadRole,
        x: f32,
        z: f32,
    },
    VetGained {
        squad_id: SquadId,
        team: TeamId,
        owner: PlayerId,
        level: u8,
        x: f32,
        z: f32,
    },
    CaptureComplete {
        team: TeamId,
        point_id: u32,
        x: f32,
        z: f32,
    },
    BuildingComplete {
        owner: PlayerId,
        team: TeamId,
        kind: BuildingKind,
        x: f32,
        z: f32,
    },
    UpgradeComplete {
        squad_id: SquadId,
        owner: PlayerId,
        team: TeamId,
        upgrade_name: String,
        x: f32,
        z: f32,
    },
    VehicleCritical {
        squad_id: SquadId,
        owner: PlayerId,
        team: TeamId,
        critical: VehicleCritical,
        x: f32,
        z: f32,
    },
    RepairStarted {
        squad_id: SquadId,
        owner: PlayerId,
        team: TeamId,
        x: f32,
        z: f32,
    },
    RepairComplete {
        squad_id: SquadId,
        owner: PlayerId,
        team: TeamId,
        x: f32,
        z: f32,
    },
    /// A squad saw an enemy its team could not see a tick ago (throttled, see
    /// [`SPOTTED_PAIR_COOLDOWN_TICKS`] and [`SPOTTED_SPOTTER_COOLDOWN_TICKS`]).
    EnemySpotted {
        spotter_id: SquadId,
        spotter_team: TeamId,
        target_role: SquadRole,
        target_is_heavy: bool,
        x: f32,
        z: f32,
    },
    EnemyKilled {
        killer_id: SquadId,
        killer_team: TeamId,
        victim_role: SquadRole,
        victim_is_vehicle: bool,
        x: f32,
        z: f32,
    },
    GarrisonEnter {
        squad_id: SquadId,
        owner: PlayerId,
        x: f32,
        z: f32,
    },
    GarrisonExit {
        squad_id: SquadId,
        owner: PlayerId,
        x: f32,
        z: f32,
    },
    /// The squad took an enemy weapon: recrewed an enemy team weapon or vehicle, or picked
    /// up an enemy's dropped weapon.
    WeaponCaptured {
        squad_id: SquadId,
        owner: PlayerId,
        x: f32,
        z: f32,
    },
    /// An order was refused for want of a resource or population.
    ResourceDenied {
        owner: PlayerId,
        kind: ResourceDeniedKind,
    },
}

/// The same spotter does not call out the same target again inside 30 s.
pub const SPOTTED_PAIR_COOLDOWN_TICKS: u64 = 30 * crate::SIM_TICK_HZ as u64;
/// One squad calls out at most one sighting every 10 s.
pub const SPOTTED_SPOTTER_COOLDOWN_TICKS: u64 = 10 * crate::SIM_TICK_HZ as u64;
/// Squads within this distance (m) of a thrown grenade's landing spot hear the warning.
pub const GRENADE_WARNING_RADIUS_M: f32 = 8.0;
/// A heavy target for the "heavy armour" callouts: retail heavy tanks carry 1000 HP or more.
pub const HEAVY_TARGET_HP: f32 = 1000.0;

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
struct SquadSnap {
    owner: PlayerId,
    pub(crate) team: TeamId,
    pub(crate) x: f32,
    pub(crate) z: f32,
    pub(crate) models: u32,
    pub(crate) vet_level: u8,
    pub(crate) garrisoned_in: Option<u32>,
    pub(crate) role: SquadRole,
    display_name: String,
    criticals: [bool; 6],
    hp: f32,
    max_hp: f32,
    infantry_kills: u32,
    vehicle_kills: u32,
    pub(crate) upgrades: Vec<String>,
    has_quad_fifty: bool,
    pub(crate) slot_weapons: usize,
}

#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
struct TickSnap {
    pub(crate) squads: BTreeMap<SquadId, SquadSnap>,
    points: Vec<(PointId, Option<TeamId>)>,
    buildings: BTreeMap<u32, bool>,
    grenades: BTreeSet<u32>,
    visible: [BTreeSet<SquadId>; 2],
    dropped_weapons: BTreeSet<u32>,
}

/// Milestone 36 world state: the voice-trigger bookkeeping.
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct M36State {
    /// Events raised by orders between ticks; they join the next tick's list.
    pending_voice: Vec<VoiceTriggerEvent>,
    snap: Option<TickSnap>,
    spotted_pairs: BTreeMap<(SquadId, SquadId), u64>,
    spotter_last: BTreeMap<SquadId, u64>,
    repairing: BTreeMap<SquadId, u64>,
    /// What each team saw at the end of the last tick: a sighting is new against this,
    /// so an enemy that came into view between ticks (an order, a spawn) still counts.
    seen_last_tick: Option<[BTreeSet<SquadId>; 2]>,
}

fn criticals_of(s: &Squad) -> [bool; 6] {
    [
        s.engine_damaged,
        s.engine_destroyed,
        s.main_gun_destroyed,
        s.optics_damaged,
        s.crew_shocked_ticks > 0,
        s.abandoned_vehicle,
    ]
}

const CRITICAL_ORDER: [VehicleCritical; 6] = [
    VehicleCritical::EngineDamaged,
    VehicleCritical::EngineDestroyed,
    VehicleCritical::MainGunDestroyed,
    VehicleCritical::OpticsDamaged,
    VehicleCritical::CrewShocked,
    VehicleCritical::Abandoned,
];

impl SimWorld {
    /// Record that `player_id` could not pay `(mp, mun, fuel)` or lacked population for an
    /// order; the shortfall becomes a [`VoiceTriggerEvent::ResourceDenied`] on the next tick.
    pub(crate) fn note_resource_denied(
        &mut self,
        player_id: PlayerId,
        mp: f32,
        mun: f32,
        fuel: f32,
        popcap_needed: u32,
    ) {
        let Some(p) = self.players.get(player_id as usize) else {
            return;
        };
        let r = &p.resources;
        let kind = if popcap_needed > 0 && p.popcap_used + popcap_needed > p.popcap_max {
            ResourceDeniedKind::Popcap
        } else if r.manpower < mp {
            ResourceDeniedKind::Manpower
        } else if r.munitions < mun {
            ResourceDeniedKind::Munitions
        } else if r.fuel < fuel {
            ResourceDeniedKind::Fuel
        } else {
            return;
        };
        self.m36
            .pending_voice
            .push(VoiceTriggerEvent::ResourceDenied {
                owner: player_id,
                kind,
            });
    }

    /// Whether `player_id` can pay; records a [`VoiceTriggerEvent::ResourceDenied`] if not.
    pub(crate) fn afford_or_deny(
        &mut self,
        player_id: PlayerId,
        mp: f32,
        mun: f32,
        fuel: f32,
        popcap_needed: u32,
    ) -> bool {
        let Some(p) = self.players.get(player_id as usize) else {
            return false;
        };
        let r = &p.resources;
        let ok = r.manpower >= mp
            && r.munitions >= mun
            && r.fuel >= fuel
            && (popcap_needed == 0 || p.popcap_used + popcap_needed <= p.popcap_max);
        if !ok {
            self.note_resource_denied(player_id, mp, mun, fuel, popcap_needed);
        }
        ok
    }

    fn m36_snapshot(&self) -> TickSnap {
        let mut snap = TickSnap::default();
        for (&id, s) in &self.squads {
            let max_hp = s.hp_per_model * s.max_models.max(1) as f32;
            let mut upgrades: Vec<String> = s.installed_upgrades.clone();
            upgrades.extend(s.squad_upgrades.iter().map(|u| format!("{u:?}")));
            upgrades.extend(s.commander_upgrades.iter().map(|u| format!("{u:?}")));
            if let Some(m) = self.m23.squads.get(&id) {
                upgrades.extend(m.installed_kit_upgrades.iter().cloned());
            }
            upgrades.sort();
            upgrades.dedup();
            snap.squads.insert(
                id,
                SquadSnap {
                    owner: s.owner,
                    team: s.team,
                    x: s.x,
                    z: s.z,
                    models: s.models,
                    vet_level: s.vet_level,
                    garrisoned_in: s.garrisoned_in,
                    role: s.role,
                    display_name: s.display_name.clone(),
                    criticals: criticals_of(s),
                    hp: s.total_hp(),
                    max_hp,
                    infantry_kills: s.infantry_kills,
                    vehicle_kills: s.vehicle_kills,
                    upgrades,
                    has_quad_fifty: s.has_quad_fifty,
                    slot_weapons: s.slot_weapons.len(),
                },
            );
        }
        snap.points = self.points.iter().map(|p| (p.id, p.owner_team)).collect();
        snap.buildings = self
            .buildings
            .iter()
            .map(|b| (b.id, b.is_complete()))
            .collect();
        snap.grenades = self.grenades.iter().map(|g| g.id).collect();
        snap.dropped_weapons = self.dropped_weapons.iter().map(|d| d.id).collect();
        for team in 0..2u8 {
            snap.visible[team as usize] = self
                .squads
                .values()
                .filter(|s| s.team != team && s.models > 0 && s.boarded_in.is_none())
                .filter(|s| self.is_squad_visible_to_team(s.id, team))
                .map(|s| s.id)
                .collect();
        }
        snap
    }

    /// Start of a tick: last tick's speech goes, orders' speech since then comes in, and
    /// the state the end-of-tick diff compares against is taken.
    pub(crate) fn m36_begin_tick(&mut self) {
        self.last_voice_events.clear();
        self.last_voice_events.append(&mut self.m36.pending_voice);
        self.m36.snap = Some(self.m36_snapshot());
    }

    /// End of a tick: every speech trigger the tick produced, in a fixed order.
    pub(crate) fn m36_end_tick(&mut self) {
        let Some(before) = self.m36.snap.take() else {
            return;
        };
        let after = self.m36_snapshot();
        let tick = self.tick;
        let mut out: Vec<VoiceTriggerEvent> = Vec::new();

        // Grenades thrown this tick.
        for g in &self.grenades {
            if before.grenades.contains(&g.id) || g.source_mortar {
                continue;
            }
            let thrown = matches!(
                g.payload,
                GrenadePayload::Blast
                    | GrenadePayload::Molotov
                    | GrenadePayload::SatchelCharge
                    | GrenadePayload::RifleGrenade
                    | GrenadePayload::BundleGrenade
                    | GrenadePayload::IncendiaryGrenade
            );
            if !thrown {
                continue;
            }
            for s in self.squads.values() {
                if s.team == g.owner_team || s.models == 0 {
                    continue;
                }
                if dist_sq(s.x, s.z, g.target_x, g.target_z)
                    <= GRENADE_WARNING_RADIUS_M * GRENADE_WARNING_RADIUS_M
                {
                    out.push(VoiceTriggerEvent::GrenadeIncoming {
                        team: s.team,
                        target_squad: s.id,
                        x: g.target_x,
                        z: g.target_z,
                        is_satchel: g.payload == GrenadePayload::SatchelCharge,
                    });
                }
            }
        }

        let recrewed: BTreeSet<SquadId> = self.last_recrewed_donor_ids.iter().copied().collect();
        // Losses and wipes; remember the wipes for the kill callouts.
        // Milestone 53 (BUG-084): the squads wiped out and the vehicles destroyed this
        // tick, the only victims the "enemy killed" line is spoken for.
        let mut wiped_now: Vec<(SquadId, TeamId, SquadRole, bool, f32, f32)> = Vec::new();
        for (&id, b) in &before.squads {
            let now = self.squads.get(&id);
            let models_now = now.map_or(0, |s| s.models);
            if models_now >= b.models || recrewed.contains(&id) {
                continue;
            }
            let hit = now.is_none_or(|s| s.last_damaged_tick.is_some_and(|t| t + 1 >= tick));
            let vehicle = b.role.is_vehicle();
            let crew_left = now.is_some_and(|s| s.abandoned_vehicle) && !b.criticals[5];
            if !hit || crew_left {
                continue;
            }
            if models_now == 0 {
                wiped_now.push((id, b.team, b.role, vehicle, b.x, b.z));
                out.push(VoiceTriggerEvent::SquadWiped {
                    team: b.team,
                    owner: b.owner,
                    display_name: b.display_name.clone(),
                    role: b.role,
                    x: b.x,
                    z: b.z,
                });
            } else if !vehicle {
                for _ in 0..(b.models - models_now) {
                    out.push(VoiceTriggerEvent::ModelLost {
                        squad_id: id,
                        team: b.team,
                        owner: b.owner,
                        x: b.x,
                        z: b.z,
                    });
                }
            }
        }

        for (&id, s) in &self.squads {
            let Some(b) = before.squads.get(&id) else {
                // A new squad that fields another army's weapon took it from the enemy.
                let own = self.players.get(s.owner as usize).map(|p| p.faction);
                if s.models > 0
                    && own.is_some_and(|f| f != s.origin_faction)
                    && s.role.is_team_weapon()
                {
                    out.push(VoiceTriggerEvent::WeaponCaptured {
                        squad_id: id,
                        owner: s.owner,
                        x: s.x,
                        z: s.z,
                    });
                }
                continue;
            };
            if s.models == 0 {
                continue;
            }
            if s.owner != b.owner {
                out.push(VoiceTriggerEvent::WeaponCaptured {
                    squad_id: id,
                    owner: s.owner,
                    x: s.x,
                    z: s.z,
                });
            }
            // A veteran crew climbing into an empty vehicle brings its rank, it earns none.
            if s.vet_level > b.vet_level && !b.criticals[5] {
                out.push(VoiceTriggerEvent::VetGained {
                    squad_id: id,
                    team: s.team,
                    owner: s.owner,
                    level: s.vet_level,
                    x: s.x,
                    z: s.z,
                });
            }
            let snap_now = &after.squads[&id];
            for u in &snap_now.upgrades {
                if !b.upgrades.contains(u) {
                    out.push(VoiceTriggerEvent::UpgradeComplete {
                        squad_id: id,
                        owner: s.owner,
                        team: s.team,
                        upgrade_name: u.clone(),
                        x: s.x,
                        z: s.z,
                    });
                }
            }
            if s.has_quad_fifty && !b.has_quad_fifty {
                out.push(VoiceTriggerEvent::UpgradeComplete {
                    squad_id: id,
                    owner: s.owner,
                    team: s.team,
                    upgrade_name: "m5_halftrack_72k_aa_gun_package_mp".to_string(),
                    x: s.x,
                    z: s.z,
                });
            }
            let crit = criticals_of(s);
            for (k, kind) in CRITICAL_ORDER.iter().enumerate() {
                if crit[k] && !b.criticals[k] {
                    out.push(VoiceTriggerEvent::VehicleCritical {
                        squad_id: id,
                        owner: s.owner,
                        team: s.team,
                        critical: *kind,
                        x: s.x,
                        z: s.z,
                    });
                }
            }
            match (b.garrisoned_in, s.garrisoned_in) {
                (None, Some(_)) => out.push(VoiceTriggerEvent::GarrisonEnter {
                    squad_id: id,
                    owner: s.owner,
                    x: s.x,
                    z: s.z,
                }),
                (Some(_), None) => out.push(VoiceTriggerEvent::GarrisonExit {
                    squad_id: id,
                    owner: s.owner,
                    x: s.x,
                    z: s.z,
                }),
                _ => {}
            }
            // A weapon off the ground: a dropped weapon vanished and this squad holds one more.
            if s.slot_weapons.len() > b.slot_weapons
                && b.upgrades == snap_now.upgrades
                && before
                    .dropped_weapons
                    .iter()
                    .any(|d| !after.dropped_weapons.contains(d))
            {
                out.push(VoiceTriggerEvent::WeaponCaptured {
                    squad_id: id,
                    owner: s.owner,
                    x: s.x,
                    z: s.z,
                });
            }
            // Repairs: hull points rising on a damaged vehicle.
            if s.role.is_vehicle() {
                let hp = snap_now.hp;
                let max = snap_now.max_hp;
                if hp > b.hp + 1e-3 && b.hp < max - 1e-3 {
                    if !self.m36.repairing.contains_key(&id) {
                        out.push(VoiceTriggerEvent::RepairStarted {
                            squad_id: id,
                            owner: s.owner,
                            team: s.team,
                            x: s.x,
                            z: s.z,
                        });
                    }
                    if hp >= max - 1e-3 {
                        out.push(VoiceTriggerEvent::RepairComplete {
                            squad_id: id,
                            owner: s.owner,
                            team: s.team,
                            x: s.x,
                            z: s.z,
                        });
                    }
                }
            }
        }
        // Milestone 53 (BUG-084): "enemy killed" only for a whole squad wiped out or a
        // vehicle destroyed, credited to the squad that dealt the final blow
        // ([`crate::combat::burst_fire::SquadWipe`]), else to the nearest enemy squad whose kill count rose
        // this tick. A single soldier falling never speaks it.
        for &(victim_id, victim_team, role, vehicle, x, z) in &wiped_now {
            let credited = self
                .m53
                .wipes
                .iter()
                .find(|w| w.victim_id == victim_id)
                .and_then(|w| self.squads.get(&w.killer_id))
                .filter(|k| k.team != victim_team)
                .map(|k| (k.id, k.team));
            let killer = credited.or_else(|| {
                self.squads
                    .iter()
                    .filter(|(kid, k)| {
                        k.team != victim_team
                            && before.squads.get(kid).is_some_and(|b| {
                                !b.criticals[5]
                                    && (k.infantry_kills > b.infantry_kills
                                        || k.vehicle_kills > b.vehicle_kills)
                            })
                    })
                    .min_by(|a, b| {
                        dist_sq(a.1.x, a.1.z, x, z).total_cmp(&dist_sq(b.1.x, b.1.z, x, z))
                    })
                    .map(|(&kid, k)| (kid, k.team))
            });
            if let Some((killer_id, killer_team)) = killer {
                out.push(VoiceTriggerEvent::EnemyKilled {
                    killer_id,
                    killer_team,
                    victim_role: role,
                    victim_is_vehicle: vehicle,
                    x,
                    z,
                });
            }
        }

        // Repair bookkeeping (after the loop: it borrows the squads).
        let mut repairing = std::mem::take(&mut self.m36.repairing);
        for (&id, s) in &self.squads {
            let Some(b) = before.squads.get(&id) else {
                continue;
            };
            let now = &after.squads[&id];
            if s.role.is_vehicle() && now.hp > b.hp + 1e-3 && b.hp < now.max_hp - 1e-3 {
                if now.hp >= now.max_hp - 1e-3 {
                    repairing.remove(&id);
                } else {
                    repairing.insert(id, tick);
                }
            }
        }
        // A repair that stalls for 4 s is over without finishing.
        repairing.retain(|id, last| {
            self.squads.contains_key(id)
                && tick.saturating_sub(*last) <= 4 * crate::SIM_TICK_HZ as u64
        });
        self.m36.repairing = repairing;

        // Points captured.
        for (pid, owner) in &after.points {
            let was = before
                .points
                .iter()
                .find(|(p, _)| p == pid)
                .and_then(|(_, o)| *o);
            if let (Some(t), true) = (owner, *owner != was)
                && let Some(pt) = self.points.iter().find(|p| p.id == *pid)
            {
                out.push(VoiceTriggerEvent::CaptureComplete {
                    team: *t,
                    point_id: *pid,
                    x: pt.x,
                    z: pt.z,
                });
            }
        }
        // Buildings finished.
        for b in &self.buildings {
            let was = before.buildings.get(&b.id).copied();
            if b.is_complete() && was != Some(true) {
                out.push(VoiceTriggerEvent::BuildingComplete {
                    owner: b.owner,
                    team: b.team,
                    kind: b.kind,
                    x: b.x,
                    z: b.z,
                });
            }
        }
        // Sightings: enemies a team sees now and did not a tick ago, called by the nearest
        // friendly squad that sees them.
        let seen_before = self
            .m36
            .seen_last_tick
            .take()
            .unwrap_or_else(|| before.visible.clone());
        for team in 0..2u8 {
            for &tid in after.visible[team as usize].difference(&seen_before[team as usize]) {
                let Some(t) = self.squads.get(&tid) else {
                    continue;
                };
                let spotter = self
                    .squads
                    .values()
                    .filter(|s| s.team == team && s.models > 0 && s.boarded_in.is_none())
                    .filter(|s| dist_sq(s.x, s.z, t.x, t.z) <= s.vision_radius * s.vision_radius)
                    .min_by(|a, b| {
                        dist_sq(a.x, a.z, t.x, t.z).total_cmp(&dist_sq(b.x, b.z, t.x, t.z))
                    });
                let Some(spotter) = spotter else { continue };
                let pair_ok = self
                    .m36
                    .spotted_pairs
                    .get(&(spotter.id, tid))
                    .is_none_or(|&last| tick.saturating_sub(last) >= SPOTTED_PAIR_COOLDOWN_TICKS);
                let spotter_ok = self.m36.spotter_last.get(&spotter.id).is_none_or(|&last| {
                    tick.saturating_sub(last) >= SPOTTED_SPOTTER_COOLDOWN_TICKS
                });
                if !pair_ok || !spotter_ok {
                    continue;
                }
                out.push(VoiceTriggerEvent::EnemySpotted {
                    spotter_id: spotter.id,
                    spotter_team: team,
                    target_role: t.role,
                    target_is_heavy: t.role.is_vehicle() && t.hp_per_model >= HEAVY_TARGET_HP,
                    x: t.x,
                    z: t.z,
                });
                let sid = spotter.id;
                self.m36.spotted_pairs.insert((sid, tid), tick);
                self.m36.spotter_last.insert(sid, tick);
            }
        }
        // Forget sightings older than the pair cooldown and squads that are gone.
        let squads = &self.squads;
        self.m36.spotted_pairs.retain(|(s, t), last| {
            tick.saturating_sub(*last) < SPOTTED_PAIR_COOLDOWN_TICKS
                && squads.contains_key(s)
                && squads.contains_key(t)
        });
        self.m36.spotter_last.retain(|s, last| {
            tick.saturating_sub(*last) < SPOTTED_PAIR_COOLDOWN_TICKS && squads.contains_key(s)
        });
        self.m36.seen_last_tick = Some(after.visible.clone());

        self.last_voice_events.extend(out);
    }
}
