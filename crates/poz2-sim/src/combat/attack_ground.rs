//! Attack Ground: who may, how far, and what the shot does.
//!
//! * **Attack Ground (BUG-631).** A shell strikes the hedgerow it flies into.
//!
//! Retail numbers come from `AttribArchive.sga`, patch 4.0.24336.0.

use poz2_map::portable_math::PortableMath;
use crate::{*, SimWorld, Squad};
use crate::vehicles::vehicle_facing::aim_vehicle_gun;

/// ZiS-3 HE barrage (`zis3_at_gun_he_shots_mp`): `distance_scatter_ratio` 0.167,
/// `distance_scatter_max` 10 m, `scatter_angle` 8°.
pub const BARRAGE_DISTANCE_SCATTER_RATIO: f32 = 0.167;
pub const BARRAGE_DISTANCE_SCATTER_MAX_M: f32 = 10.0;

/// Attack Ground on a vehicle standing at the aim point: direct-hit chance band.
pub const ATTACK_GROUND_VEHICLE_HIT_MIN: f32 = 0.65;
pub const ATTACK_GROUND_VEHICLE_HIT_MAX: f32 = 0.80;
/// A vehicle within its hull radius plus this margin (m) of the aim point can take the hit.
pub const ATTACK_GROUND_VEHICLE_REACH_M: f32 = 1.2;

/// Whether `sq` may Attack Ground: cannons (tanks, assault guns, tank destroyers, AT guns),
/// mortars, flamethrowers, and infantry carrying hand-held AT (PTRS,
/// Bazooka, Panzerschreck, PIAT). Small arms, machine guns and snipers may not. A mortar may
/// whatever its role says: the HM-38 was listed among the machine guns and refused.
///
/// A vehicle or a crewed gun also asks its weapon file (`behaviour/attack_ground_type`): the
/// weapon a rocket launcher, Priest, Sexton or AVRE lays with is a dummy that takes no such
/// order. They used to fire a made-up shell at the ground, for nothing and without end.
pub fn squad_can_attack_ground(sq: &Squad) -> bool {
    if sq.models == 0 {
        return false;
    }
    if sq.role == SquadRole::Sniper
        || (sq.role == SquadRole::MachineGun && !sq.weapon.is_mortar)
    {
        return false;
    }
    if sq.weapon.attack_ground == Some(false) && (sq.role.is_vehicle() || sq.role.is_team_weapon()) {
        return squad_fires_flame(sq);
    }
    if sq.role.is_vehicle() {
        // Scout cars and half-tracks carry only machine guns unless they mount a cannon,
        // a mortar or a flamethrower.
        return !matches!(sq.role, SquadRole::ScoutVehicle | SquadRole::Halftrack)
            || sq.weapon.is_cannon
            || sq.weapon.is_mortar
            || squad_fires_flame(sq);
    }
    if matches!(sq.role, SquadRole::AtGun | SquadRole::Mortar)
        || sq.weapon.is_mortar
        || sq.weapon.is_cannon
    {
        return true;
    }
    if squad_fires_flame(sq) || sq.has_flamethrower {
        return true;
    }
    squad_has_hand_held_at(sq)
}

/// Infantry carrying a hand-held AT weapon (PTRS, Bazooka, Panzerschreck, PIAT, Raketen).
pub fn squad_has_hand_held_at(sq: &Squad) -> bool {
    if sq.role.is_vehicle() {
        return false;
    }
    if sq.weapon.pen_near >= 60.0 {
        return true;
    }
    let at_upgrade = |u: &SquadUpgrade| {
        let n = format!("{u:?}").to_ascii_lowercase();
        [
            "ptrs",
            "bazooka",
            "schreck",
            "piat",
            "panzerfaust_launcher",
            "raketen",
        ]
        .iter()
        .any(|k| n.contains(k))
    };
    sq.squad_upgrades.iter().any(at_upgrade)
        || sq
            .commander_upgrades
            .iter()
            .any(|u| format!("{u:?}").to_ascii_lowercase().contains("ptrs"))
        || sq.slot_weapons.iter().any(|w| {
            let n = format!("{w:?}").to_ascii_lowercase();
            ["ptrs", "bazooka", "schreck", "piat"]
                .iter()
                .any(|k| n.contains(k))
        })
}

/// Whether an attack-ground shot of `sq` explodes (cannon, mortar, rocket, HE, satchel).
pub fn attack_ground_is_explosive(sq: &Squad) -> bool {
    sq.weapon.is_cannon
        || sq.weapon.is_mortar
        || sq.weapon.aoe_radius >= 1.0
        || matches!(
            sq.role,
            SquadRole::Mortar | SquadRole::RocketArtillery | SquadRole::AtGun
        )
        || (sq.role.is_vehicle()
            && !matches!(sq.role, SquadRole::ScoutVehicle | SquadRole::Halftrack))
        || squad_has_hand_held_at(sq)
}

/// Distance-scaled barrage scatter (m): the retail `distance_scatter_ratio` of the shot
/// distance, capped at `distance_scatter_max`, never below the weapon's base scatter.
pub fn barrage_scatter_at(base_scatter: f32, distance: f32, ratio: f32, max: f32) -> f32 {
    (distance.max(0.0) * ratio)
        .min(max)
        .max(base_scatter.min(max))
}

// ------------------------------------------------------------------ attack ground

/// How far from its squad's centre a man may stand and still be looked for in a blast (m).
const SQUAD_SPREAD_M: f32 = 6.0;

/// How far beyond its range a squad still fires at the ground (m): it stops at the edge.
pub(crate) const ATTACK_GROUND_RANGE_SLACK_M: f32 = 1.0;

/// How near the aim point a squad must be for Attack Ground (m): the range of the weapon it
/// fires with, veterancy included for its own gun.
pub fn attack_ground_range(sq: &Squad) -> f32 {
    let far = attack_ground_weapon(sq).range_far;
    if far == sq.weapon.range_far {
        sq.vet_weapon_range_far()
    } else {
        far
    }
}

/// Weapon an attack-ground shot uses: the flamethrower or a hand-held AT slot weapon when the
/// squad carries one (its rifles do not shoot the ground), else the primary weapon.
pub(crate) fn attack_ground_weapon(sq: &Squad) -> WeaponStats {
    if let Some(w) = crate::combat::flamethrowers::portable_flamethrower(sq) {
        return w.clone();
    }
    if !sq.role.is_vehicle()
        && sq.weapon.pen_near < 60.0
        && let Some(sw) = sq
            .slot_weapons
            .iter()
            .find(|w| w.weapon.pen_near >= 60.0 && w.carriers > 0)
    {
        return sw.weapon.clone();
    }
    sq.weapon.clone()
}

impl SimWorld {
    /// One Attack Ground shot of `attacker` at `(x, z)` (Milestone 26). Only squads that
    /// pass [`squad_can_attack_ground`] fire. A vehicle on the aim point takes a direct hit
    /// on a 65-80 % roll with the normal penetration roll (smoke and fog do not matter: the
    /// gun fires at the ground). Base buildings, field defenses and houses on the aim point
    /// take the full shell. Only explosive weapons blast, crater and flash; flamethrowers
    /// leave a short fire patch.
    pub(crate) fn m26_fire_attack_ground(&mut self, attacker: &Squad, x: f32, z: f32) {
        let aid = attacker.id;
        if !squad_can_attack_ground(attacker) {
            if let Some(sq) = self.squads.get_mut(&aid) {
                sq.order = OrderKind::None;
                sq.desired_facing = None;
            }
            return;
        }
        // BUG-631 (M86): the gun reaches no farther here than anywhere else. The squad walks
        // into range first (`prepare_special_orders`).
        if dist_sq(attacker.x, attacker.z, x, z).sqrt()
            > attack_ground_weapon(attacker).range_far + ATTACK_GROUND_RANGE_SLACK_M
        {
            return;
        }
        // A tube lays, aims and lobs a shell that flies and scatters, as it does at a squad. It
        // used to burst on the very point the tick it was told to, however near.
        if attacker.weapon.is_mortar {
            if self.m55_refuse_inside_min_range(aid, None, x, z) {
                if let Some(sq) = self.squads.get_mut(&aid) {
                    sq.order = OrderKind::None;
                    sq.desired_facing = None;
                }
            } else if self.mortar_lays_on(aid, x, z) {
                self.lob_shell_at(attacker, aid, x, z);
            }
            return;
        }
        // A Bazooka, Panzerschreck or PIAT is loaded and aimed before it fires at the ground too,
        // on the same clock as its shots at a target.
        let slot = crate::combat::handheld_at::ground_slot(attacker);
        if !self.ground_launcher_ready(attacker)
            || !self.launcher_takes_aim(aid, slot, &attack_ground_weapon(attacker))
        {
            return;
        }
        // BUG-631 (M86): and its shell bursts on the first hedgerow in its way, which opens it
        // after a few, instead of flying through it.
        let ordered = (x, z);
        let (x, z) = if !squad_fires_flame(attacker) && attack_ground_is_explosive(attacker) {
            let (x, z) = self.hedgerow_burst(attacker, x, z).unwrap_or((x, z));
            // BUG-676: ... or on the first standing house.
            self.shell_stops_at(attacker, (x, z), crate::behavioral_parity::AimedAt::Open)
        } else {
            (x, z)
        };
        let yaw = (x - attacker.x).patan2(z - attacker.z);
        // Vehicles lay the gun first (turret traverse, casemate pivot); nothing snaps.
        if attacker.role.is_vehicle() {
            let aimed = self
                .squads
                .get_mut(&aid)
                .is_some_and(|sq| aim_vehicle_gun(sq, yaw));
            if !aimed {
                return;
            }
        } else if let Some(sq) = self.squads.get_mut(&aid) {
            let half_arc = crate::crewed_weapon_half_arc(sq);
            match sq.role {
                // A gun that is down does not slew round on its trails or tripod: the crew has
                // turned it (`prepare_special_orders`), or walls keep it from looking there.
                SquadRole::MachineGun | SquadRole::AtGun
                    if !sq.weapon.is_mortar && sq.garrisoned_in.is_none() =>
                {
                    let laid = if sq.role == SquadRole::AtGun {
                        crate::combat::at_gun_handling::traverse_at_gun_barrel(sq, yaw, half_arc)
                    } else {
                        crate::combat::hmg_traverse::traverse_hmg(sq, yaw, half_arc)
                    };
                    if !laid {
                        return;
                    }
                }
                _ => {
                    sq.facing_yaw = yaw;
                    sq.turret_yaw = yaw;
                }
            }
        }
        let weapon = attack_ground_weapon(attacker);
        let flame = squad_fires_flame(attacker);
        let explosive = !flame && attack_ground_is_explosive(attacker);
        let shot_dist = dist_sq(attacker.x, attacker.z, x, z).sqrt();
        // Milestone 47: a mortar's ground barrage keeps the full retail shell cycle.
        let (v, state) = (attacker.vet_mods(), attacker.state_fire());
        let (cooldown_mult, reload_mult) = (v.cooldown_mult * state.cooldown, v.reload_mult * state.reload);
        let reload = if weapon.is_mortar {
            weapon.mortar_shot_cycle_secs(shot_dist, cooldown_mult, reload_mult).max(2.5)
        } else {
            weapon
                .effective_shot_cycle_secs(shot_dist, false, cooldown_mult)
                .max(weapon.effective_reload_secs(shot_dist, reload_mult))
                .max(0.8)
        };
        let team = attacker.team;
        let source = DamageSource::from_squad(attacker);
        if let Some(sq) = self.squads.get_mut(&aid) {
            sq.shot_cooldown = reload;
            sq.last_combat_tick = Some(self.tick);
            // A mortar's own fire does not give it away, wherever it is told to drop it.
            if !weapon.is_mortar {
                sq.firing_reveal_ticks = FIRING_REVEAL_TICKS;
            }
        }
        self.ground_launcher_fired(aid, reload);
        // A Brummbär, bulldozer, StuG III E or M8 lobs at the ground as it does at a squad: the
        // shell flies, scatters, and bursts where it lands (or on what stood in its way).
        if slot.is_none() && !flame {
            let aim = if (x, z) == ordered {
                crate::indirect::shell_flight::LobAim::Scatter
            } else {
                crate::indirect::shell_flight::LobAim::Exact
            };
            if self.fire_main_gun_lob(attacker, aid, (x, z), aim).is_some() {
                return;
            }
        }
        // Nobody aims at a point his side cannot see: the shell scatters round it by the gun's
        // `scatter` with its `fow_*` multipliers, and bursts on what stands in its new way.
        let blind = explosive && !self.is_point_visible_to_team(team, ordered.0, ordered.1);
        let (x, z) = if blind {
            let mut gun = weapon.clone();
            if slot.is_some() {
                // The caller has widened the squad's own weapon only.
                gun.aim_into_fog();
            }
            let (side, long) = (self.next_rand_f32(), self.next_rand_f32());
            let (fx, fz) = gun
                .scatter_point(attacker.x, attacker.z, ordered.0, ordered.1, side, long)
                .unwrap_or(ordered);
            let at = self.hedgerow_burst(attacker, fx, fz).unwrap_or((fx, fz));
            self.shell_stops_at(attacker, at, crate::behavioral_parity::AimedAt::Open)
        } else {
            (x, z)
        };
        self.shred_cover_on_the_way(
            attacker,
            (x, z),
            crate::combat::cover_shredding::blast_reach(attacker),
        );
        // One man works the flamethrower, whatever the squad's rifles are.
        let portable = crate::combat::flamethrowers::is_portable_flamethrower(attacker, &weapon);
        let dmg = if portable || weapon.is_cannon || weapon.is_mortar || weapon.pen_near >= 60.0 {
            weapon.damage
        } else {
            weapon.damage * attacker.models.max(1) as f32 * 0.65
        };
        // The hardpoint it leaves from: a launcher or flamethrower a man carries has none.
        let carried = attacker
            .slot_weapons
            .iter()
            .position(|s| {
                portable
                    && s.carriers > 0
                    && crate::combat::flamethrowers::is_portable_flamethrower(attacker, &s.weapon)
            })
            .or(slot);
        let hardpoint = attacker.slot_hardpoint(carried);
        let radius = if flame {
            3.0
        } else if weapon.aoe_radius > 0.0 {
            weapon
                .aoe_radius
                .max(if weapon.is_mortar || weapon.aoe_radius >= 1.0 {
                    4.5
                } else {
                    2.0
                })
        } else {
            2.0
        };

        // A vehicle on the aim point: a direct hit with the normal penetration roll.
        let pen = weapon.interp_penetration(shot_dist.min(weapon.range_far.max(1.0)));
        let direct = self
            .squads
            .values()
            .filter(|s| {
                s.team != team && s.models > 0 && s.role.is_vehicle() && s.boarded_in.is_none()
            })
            .map(|s| (s.id, dist_sq(s.x, s.z, x, z)))
            .filter(|&(id, d2)| {
                let reach =
                    self.squads[&id].target_size.sqrt().max(1.5) + ATTACK_GROUND_VEHICLE_REACH_M;
                d2 <= reach * reach
            })
            .min_by(|a, b| a.1.total_cmp(&b.1).then(a.0.cmp(&b.0)))
            .map(|(id, _)| id);
        let mut hit_vehicle = None;
        if let Some(vid) = direct.filter(|_| !flame) {
            let range = weapon.range_far.max(1.0);
            let chance = (ATTACK_GROUND_VEHICLE_HIT_MAX
                - (shot_dist / range).clamp(0.0, 1.0)
                    * (ATTACK_GROUND_VEHICLE_HIT_MAX - ATTACK_GROUND_VEHICLE_HIT_MIN))
                .clamp(ATTACK_GROUND_VEHICLE_HIT_MIN, ATTACK_GROUND_VEHICLE_HIT_MAX);
            if self.next_rand_f32() <= chance {
                let v = &self.squads[&vid];
                let rear = is_rear_armor_hit(attacker.x, attacker.z, v.x, v.z, v.facing_yaw);
                let armor = if rear { v.armor_rear } else { v.armor_front };
                let (vx, vz) = (v.x, v.z);
                let ratio = penetration_ratio(pen, armor);
                let penetrated = shot_penetrates(self.next_rand_f32(), ratio);
                let applied = if penetrated {
                    weapon.damage
                } else {
                    deflection_chip_damage(weapon.damage, weapon.deflection_damage_multiplier)
                };
                if applied > 0.0 && self.hurt_and_record(vid, applied, &source) {
                    self.cleanup_dead_squads(vec![vid]);
                }
                self.note_under_attack(vid);
                self.push_ticker(
                    vx,
                    vz,
                    if penetrated {
                        "DIRECT HIT!"
                    } else {
                        "DEFLECTED!"
                    },
                    if penetrated {
                        TickerKind::Penetration
                    } else {
                        TickerKind::Bounce
                    },
                );
                self.last_shots.push(ShotEvent {
                    shooter_id: Some(attacker.id),
                    hardpoint,
                    from: (attacker.x, attacker.z),
                    to: (vx, vz),
                    team,
                    is_cannon: weapon.is_cannon,
                    hit: true,
                    penetrated,
                    is_sniper: false,
                    sniper_kill: false,
                    weapon_stem: crate::combat::weapon_stem::WeaponStem::EMPTY,
                });
                hit_vehicle = Some(vid);
            }
        }
        if hit_vehicle.is_none() {
            self.last_shots.push(ShotEvent {
                shooter_id: Some(attacker.id),
                hardpoint,
                from: (attacker.x, attacker.z),
                to: (x, z),
                team,
                is_cannon: weapon.is_cannon && explosive,
                hit: false,
                penetrated: false,
                is_sniper: false,
                sniper_kill: false,
                // The jet is drawn from the weapon's own effects.
                weapon_stem: if flame {
                    crate::combat::weapon_stem::shot_stem(&weapon)
                } else {
                    crate::combat::weapon_stem::WeaponStem::EMPTY
                },
            });
        }

        // A mine on the aim point goes whatever hits it.
        let mines: Vec<u32> = self
            .field_defenses
            .iter()
            .filter(|d| {
                !d.destroyed
                    && d.team != team
                    && d.kind.is_mine()
                    && dist_sq(d.x, d.z, x, z) <= (radius.min(2.0) + 1.5).powi(2)
            })
            .map(|d| d.id)
            .collect();
        for id in mines {
            self.damage_field_defense(id, dmg);
        }
        // Structures at the aim point take the shell's blast against their own armor, or the
        // flamethrower's and machine gun's burst (Milestone 70, BUG-288).
        if explosive {
            self.note_blast_shell(&weapon);
            self.blast_structures(
                x,
                z,
                weapon.aoe_radius.max(0.5),
                weapon.damage,
                &weapon.aoe,
                Some(&source),
            );
        } else {
            let mut gunner = attacker.clone();
            gunner.weapon = weapon.clone();
            let at = |tx: f32, tz: f32, r: f32| dist_sq(tx, tz, x, z) <= (r + 2.0).powi(2);
            let buildings: Vec<BuildingId> = self
                .buildings
                .iter()
                .filter(|b| {
                    b.team != team && b.hp > 0.0 && at(b.x, b.z, building_obstacle_radius(b.kind))
                })
                .map(|b| b.id)
                .collect();
            for id in buildings {
                if let Some(t) = self.building_target(id) {
                    let dealt = self.structure_volley(&gunner, false, &t, shot_dist).damage;
                    self.apply_building_damage(&[(id, dealt)]);
                }
            }
            let defenses: Vec<u32> = self
                .field_defenses
                .iter()
                .filter(|d| {
                    !d.destroyed && d.team != team && !d.kind.is_mine() && at(d.x, d.z, 1.5)
                })
                .map(|d| d.id)
                .collect();
            for id in defenses {
                if let Some(t) = self.defense_target(id) {
                    let dealt = self.structure_volley(&gunner, false, &t, shot_dist).damage;
                    self.damage_field_defense(id, dealt);
                }
            }
        }
        // Map houses: the shell on their panels, or the flame on the wall (BUG-301).
        if explosive {
            self.note_blast_shell(&weapon);
            let shell = self.m70.blast_shell.take();
            self.blast_houses(
                x,
                z,
                weapon.aoe_radius,
                weapon.damage,
                &weapon.aoe,
                shell,
                Some(&source),
            );
        } else if flame
            && let Some(hid) = self
                .world_buildings
                .iter()
                .find(|b| !b.destroyed && b.footprint_contains(x, z, 1.0))
                .map(|b| b.id)
        {
            let burnt = self.flame_on_house(hid, dmg);
            self.note_house_breach(hid, attacker.x, attacker.z, burnt, Some(&source));
            self.apply_world_structure_damage(hid, burnt, Some(&source));
            // A portable one leaves no burning ground to light the house: its bursts do.
            if portable {
                let heat = self.m60_flame_volley_on_house(aid, hid);
                self.heat_building(hid, heat, Some(&source));
            }
        }

        // A burst on the ground suppresses like one at a squad there: whoever has a man inside
        // the shell's blast takes it all, the squads beside the point their share (issue #78).
        if !flame {
            let burst = crate::combat::suppression::SuppressionBurst {
                weapon: &weapon,
                per_round: weapon.suppression_per_shot * attacker.vet_mods().suppression_mult,
                rounds: weapon.rounds_this_burst(shot_dist, false, crate::det_roll(self.tick, aid, 0xb125_7300)),
                team,
                from: (attacker.x, attacker.z),
            };
            if burst.per_round > 0.0 {
                let reach = weapon.aoe_radius.max(1.0);
                let struck: Vec<(SquadId, f32)> = self
                    .squads
                    .values()
                    .filter(|s| {
                        s.team != team
                            && s.models > 0
                            && s.boarded_in.is_none()
                            && !s.role.is_vehicle()
                            && (0..s.models as usize).any(|i| {
                                let (mx, mz) = crate::combat::model_reach::blast_model_pos(s, i);
                                dist_sq(mx, mz, x, z) <= reach * reach
                            })
                    })
                    .map(|s| (s.id, self.suppression_share_on(&burst, s, 1.0)))
                    .collect();
                let skip: Vec<SquadId> = struck.iter().map(|s| s.0).collect();
                let mut hits = self.nearby_suppression(&burst, (x, z), &skip);
                hits.extend(struck);
                self.receive_suppression_hits(hits);
            }
        }

        if portable {
            self.flame_bursts_at((x, z), &weapon, weapon.damage, &source);
            return;
        }
        if flame {
            let ttl = (MOLOTOV_FIRE_TICKS / 2).max(8);
            self.spawn_fire_zone(x, z, radius, team, ttl, MOLOTOV_FIRE_DPS, &source);
            return;
        }
        if !explosive {
            return;
        }
        // Splash on everything else near the impact (the hit vehicle already took its shell).
        // Every man takes it at his own distance through the shell's own bands, as he does
        // from a shell meant for somebody: the whole squad used to take the full damage
        // anywhere in the blast, so any tank gun killed a sniper 4 m from where it burst.
        let bands = if weapon.aoe_radius > 0.0 { weapon.aoe_radius } else { radius };
        let ids: Vec<(SquadId, bool)> = self
            .squads
            .values()
            .filter(|s| {
                s.team != team
                    && s.models > 0
                    && Some(s.id) != hit_vehicle
                    && s.boarded_in.is_none()
            })
            .map(|s| (s, s.role.is_vehicle()))
            .filter(|(s, hull)| {
                let reach = if *hull { radius } else { radius + SQUAD_SPREAD_M };
                dist_sq(s.x, s.z, x, z) <= reach * reach
            })
            .map(|(s, hull)| (s.id, hull))
            .collect();
        let mut dead = Vec::new();
        for (id, hull) in ids {
            let wiped = if hull {
                self.hurt_and_record(id, dmg * 0.25, &source)
            } else {
                self.blast_and_record(id, x, z, bands, dmg, &weapon.aoe, &source)
            };
            if wiped {
                dead.push(id);
            }
        }
        self.cleanup_dead_squads(dead);
        self.blast_attendants((x, z), bands, dmg, &weapon.aoe, Some(team));
        self.blast_fleeing_crew((x, z), bands, dmg, &weapon.aoe, Some(team), Some(&source));
        // Shells chip hedgerows and walls open and crack winter ice; big ones crater.
        let shell = crate::battlefield_terrain::PropBlast {
            damage: weapon.damage,
            radius: bands,
            aoe: weapon.aoe,
            armor: crate::abilities::ability_orders::BlastArmor {
                pen: crate::combat::structure_armor::weapon_aoe_penetration(&weapon),
                chip: weapon.deflection_damage_multiplier,
            },
        };
        self.terrain_blast_with(
            x,
            z,
            radius,
            dmg,
            TerrainBlastKind::Explosive,
            Some(&source),
            Some(shell),
        );
        self.blast_crater(x, z, radius, dmg, &source.name);
        let boom = ExplosionEvent {
            x,
            z,
            radius,
            remaining_secs: 0.5,
        };
        self.explosions.push(boom);
        self.last_explosions.push(boom);
    }
}

impl SimWorld {
    /// BUG-631: where a direct-fire shell of `gun` aimed at the ground at `(x, z)` bursts when
    /// a standing hedgerow is in its way: on the first one it meets (`is_shot_blocking`, and
    /// `hit_object_ext` lets no shell through). `None`: nothing in the way, or a gun that
    /// lobs its shells over or (the PaK 43) shoots through.
    pub fn hedgerow_burst(&self, gun: &Squad, x: f32, z: f32) -> Option<(f32, f32)> {
        if gun.weapon.is_mortar
            || matches!(
                gun.role,
                crate::SquadRole::Mortar | crate::SquadRole::RocketArtillery
            )
            || crate::combat::shot_blockers::ignores_shot_blocking(gun)
        {
            return None;
        }
        self.first_hedgerow_crossed(gun.x, gun.z, x, z)
    }
}
