//! Shooting field defenses: what is neutral, what may be attacked and the attack order.
//!
//! * **Neutral field defenses.** Finished sandbags, wire, tank traps and empty slit
//!   trenches are never auto-targeted; only an explicit attack, explosives or crushing
//!   removes them.
//! * **BUG-106** [`crate::SimCommand::AttackFieldDefense`] shoots a neutral buildable apart.
//!
//! Retail numbers come from `AttribArchive.sga`, patch 4.0.24336.0.

use poz2_map::portable_math::PortableMath;
use crate::{
    dist_sq, FieldDefense, PlayerId, SIM_DT, ShotEvent, SimWorld, Squad, SquadId, TeamId,
    TickerKind,
};
use crate::protocol::FieldDefenseKind;

// ------------------------------------------------------------------ neutral defenses

/// Whether a field defense is neutral ground: never picked as an automatic target. Finished
/// sandbags, wire and tank traps belong to nobody in a fight; a slit trench only counts as
/// enemy while somebody fights from it. Bunkers, caches, emplacements and mines (handled
/// apart) stay enemy structures. Unfinished free blueprints stay fair game (Milestone 46).
pub fn is_neutral_defense(d: &FieldDefense, trench_manned: bool) -> bool {
    if d.build_progress < 0.999 {
        return false;
    }
    match d.kind {
        FieldDefenseKind::Sandbags | FieldDefenseKind::BarbedWire | FieldDefenseKind::TankTrap => {
            true
        }
        FieldDefenseKind::SlitTrench => !trench_manned,
        _ => false,
    }
}

impl SimWorld {
    // -----------------------------------------------------------------------------------
    // BUG-106
    // -----------------------------------------------------------------------------------

    /// Whether field defense `defense_id` may be shot at on purpose by `team`: a standing
    /// neutral buildable (sandbags, wire, tank traps, a slit trench) of any side, or any
    /// other enemy defense but a mine, while the team sees it.
    pub fn field_defense_attackable_by(&self, team: TeamId, defense_id: u32) -> bool {
        self.field_defenses.iter().any(|d| {
            d.id == defense_id
                && !d.destroyed
                && !d.kind.is_mine()
                && (d.team != team
                    || matches!(
                        d.kind,
                        FieldDefenseKind::Sandbags
                            | FieldDefenseKind::BarbedWire
                            | FieldDefenseKind::TankTrap
                            | FieldDefenseKind::SlitTrench
                    ))
                && self.is_point_visible_to_team(team, d.x, d.z)
        })
    }

    /// The defense `squad_id` was ordered to destroy.
    pub fn squad_field_defense_target(&self, squad_id: SquadId) -> Option<u32> {
        self.m55.defense_attacks.get(&squad_id).copied()
    }

    pub(crate) fn defense_attack_range(sq: &Squad) -> f32 {
        sq.weapon.range_far.max(6.0)
    }

    /// [`crate::SimCommand::AttackFieldDefense`]: walk into range of the defense and shoot
    /// it until it breaks. Returns whether the order was taken.
    pub fn order_attack_field_defense(
        &mut self,
        player_id: PlayerId,
        squad_id: SquadId,
        defense_id: u32,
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
            .map(|s| {
                (
                    s.x,
                    s.z,
                    s.team,
                    s.nav_agent(),
                    Self::defense_attack_range(s),
                )
            })
        else {
            return false;
        };
        if !self.field_defense_attackable_by(team, defense_id) {
            return false;
        }
        let Some((dx, dz)) = self
            .field_defenses
            .iter()
            .find(|d| d.id == defense_id)
            .map(|d| (d.x, d.z))
        else {
            return false;
        };
        self.release_garrison_for_order(player_id, squad_id);
        self.m55_cancel_for_order(squad_id);
        self.m23_cancel_for_order(squad_id);
        // A rack in mid-salvo stops: its plan went with that.
        if let Some(sq) = self.squads.get_mut(&squad_id) {
            sq.pending_barrage = None;
            sq.active_barrage = None;
            sq.pending_creep_end = None;
        }
        let in_range = dist_sq(sx, sz, dx, dz) <= range * range;
        let path = if in_range {
            Vec::new()
        } else {
            self.nav.find_path_for(sx, sz, dx, dz, agent)
        };
        if let Some(sq) = self.squads.get_mut(&squad_id) {
            sq.order = crate::OrderKind::None;
            sq.capturing_point = None;
            sq.focus_target = None;
            sq.focus_building = None;
            if in_range {
                sq.waypoints.clear();
                sq.target_pos = None;
            } else {
                sq.waypoints = if path.is_empty() {
                    vec![(dx, dz)]
                } else {
                    path
                };
                sq.target_pos = sq.waypoints.first().copied();
            }
        }
        self.m55.defense_attacks.insert(squad_id, defense_id);
        true
    }

    pub(crate) fn m55_step_defense_attacks(&mut self) {
        let tick = self.tick;
        for cd in self.m55.defense_attack_cd.values_mut() {
            *cd = (*cd - SIM_DT).max(0.0);
        }
        let orders: Vec<(SquadId, u32)> = self
            .m55
            .defense_attacks
            .iter()
            .map(|(k, v)| (*k, *v))
            .collect();
        for (sid, did) in orders {
            let Some(sq) = self.squads.get(&sid) else {
                self.m55.defense_attacks.remove(&sid);
                continue;
            };
            let (team, sx, sz, range, agent) = (
                sq.team,
                sq.x,
                sq.z,
                Self::defense_attack_range(sq),
                sq.nav_agent(),
            );
            let able =
                sq.models > 0 && !sq.retreating && sq.weapon_online() && sq.boarded_in.is_none();
            let target = self
                .field_defenses
                .iter()
                .find(|d| d.id == did && !d.destroyed)
                .map(|d| (d.x, d.z));
            let Some((dx, dz)) = target.filter(|_| able) else {
                self.m55.defense_attacks.remove(&sid);
                self.m55.defense_attack_cd.remove(&sid);
                continue;
            };
            let d2 = dist_sq(sx, sz, dx, dz);
            if d2 > range * range {
                let idle = sq.waypoints.is_empty() && sq.target_pos.is_none();
                if idle {
                    let path = self.nav.find_path_for(sx, sz, dx, dz, agent);
                    if let Some(sq) = self.squads.get_mut(&sid) {
                        sq.waypoints = if path.is_empty() {
                            vec![(dx, dz)]
                        } else {
                            path
                        };
                        sq.target_pos = sq.waypoints.first().copied();
                    }
                }
                continue;
            }
            let ready = self.m55.defense_attack_cd.get(&sid).copied().unwrap_or(0.0) <= 0.0;
            let Some(sq) = self.squads.get_mut(&sid) else {
                continue;
            };
            sq.waypoints.clear();
            sq.target_pos = None;
            sq.cur_speed = 0.0;
            // The gun comes round first: a casemate turns its hull, an anti-tank gun its trails.
            let yaw = (dx - sx).patan2(dz - sz);
            let laid = sq.garrisoned_in.is_some()
                || crate::vehicles::vehicle_facing::lay_main_gun_on(sq, yaw, tick);
            // Ordering it again clears this order's own wait; the gun still has to load.
            let loaded = ready && sq.shot_cooldown <= 0.0;
            if !laid || !loaded || !crate::vehicles::vehicle_facing::main_gun_works(sq) {
                continue;
            }
            let mut gunner = sq.clone();
            // Pinned men, and men in a closed hold or with their hands full, shoot at nothing.
            if gunner.state_fire().silent || self.guns_off(&gunner) {
                continue;
            }
            let w = &gunner.weapon;
            let dist = d2.sqrt();
            let Some(target) = self.defense_target(did) else {
                continue;
            };
            if w.is_mortar {
                if !self.mortar_lays_on(sid, target.x, target.z) {
                    continue;
                }
                self.lob_shell_at(&gunner, sid, target.x, target.z);
                let cycle = self.squads.get(&sid).map_or(2.5, |s| s.shot_cooldown);
                self.m55.defense_attack_cd.insert(sid, cycle);
                continue;
            }
            // One soldier of a garrison fires per window that bears on the target.
            if let Some(p) = self.garrison_fire_ports(&gunner, None) {
                let ports = p.free_toward(dx, dz, d2, false);
                if !crate::garrison::garrison_fire_ports::man_ports(&mut gunner, None, ports) {
                    continue;
                }
            }
            // A gun that lobs drops its shell on it, as a mortar does.
            let at = (target.x, target.z);
            if self
                .fire_main_gun_lob(&gunner, sid, at, crate::indirect::shell_flight::LobAim::Scatter)
                .is_some()
            {
                self.structure_shot_fired(sid, None, dist);
                let cycle = self.squads.get(&sid).map_or(0.5, |s| s.shot_cooldown);
                self.m55.defense_attack_cd.insert(sid, cycle);
                continue;
            }
            let w = &gunner.weapon;
            // The same volley a squad puts into an enemy structure (`step_combat`).
            let volley = self.structure_volley(&gunner, false, &target, dist);
            self.structure_shot_fired(sid, None, dist);
            let cycle = self.squads.get(&sid).map_or(0.5, |s| s.shot_cooldown);
            self.m55.defense_attack_cd.insert(sid, cycle);
            self.last_shots.push(ShotEvent {
                shooter_id: Some(sid),
                hardpoint: Some(gunner.main_hardpoint()),
                from: (sx, sz),
                to: (dx, dz),
                team,
                is_cannon: w.is_cannon,
                hit: volley.hit,
                penetrated: volley.penetrated,
                is_sniper: false,
                sniper_kill: false,
                weapon_stem: crate::combat::weapon_stem::shot_stem(w),
            });
            if volley.damage > 0.0 {
                self.damage_field_defense(did, volley.damage);
                let broken = self
                    .field_defenses
                    .iter()
                    .any(|d| d.id == did && d.destroyed);
                if broken {
                    self.push_ticker(dx, dz, "DEFENSE DESTROYED", TickerKind::Critical);
                    self.m55.defense_attacks.remove(&sid);
                    self.m55.defense_attack_cd.remove(&sid);
                }
            }
        }
    }
}
