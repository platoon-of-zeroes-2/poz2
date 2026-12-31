//! Guns mounted on structures: Bofors, flak emplacements and the OKW headquarters.

use poz2_map::portable_math::PortableMath;
use crate::*;
use crate::construction::retail_constructions::{FLAK_EMPLACEMENT_DAMAGE, FLAK_EMPLACEMENT_RANGE_M};

/// One shell burst of a gun this tick (BUG-279).
#[derive(Debug, Clone)]
pub(crate) struct CannonBlast {
    /// Impact point.
    pub x: f32,
    pub z: f32,
    pub radius: f32,
    /// Blast damage before the weapon's `area_effect.damage` bands.
    pub damage: f32,
    /// Damage to a house or other structure in the blast.
    pub structure: f32,
    pub source: DamageSource,
    /// The squad the shell struck and the shell's own damage on that soldier.
    pub direct: Option<(SquadId, f32)>,
    /// Only the first round of a burst lays the weapon's suppression with its blast.
    pub suppresses: bool,
    /// The gun that fired when it is not the squad's primary weapon (Milestone 72, BUG-347):
    /// a vehicle's secondary cannon or close-defence grenade bursts with its own profile.
    pub gun: Option<Box<stats::WeaponStats>>,
}

/// `(accuracy, damage)` multipliers on `weapon`'s fire that come from the target itself:
/// retreat (x0.4), its veterancy, the weapon's `target_suppressed` / `target_pinned` rows
/// and its `target_type_table` infantry row.
pub(crate) fn received_fire_mods(target: &Squad, weapon: &stats::WeaponStats) -> (f32, f32) {
    let vet = target.vet_mods();
    let moving = target.cur_speed > 0.4 || target.target_pos.is_some();
    let mut acc = vet.received_accuracy_mult
        * if moving {
            vet.moving_received_accuracy_mult
        } else {
            1.0
        };
    let mut dmg = vet.received_damage_mult;
    if target.retreating {
        acc *= crate::combat::situational_modifiers::retreat_received_accuracy(target);
    }
    if target.role.is_infantry() {
        acc *= weapon.infantry_acc_mult;
        dmg *= weapon.infantry_dmg_mult;
        if !target.retreating {
            let (a, d) = combat::pinned_infantry::target_suppression_mods(weapon, target.suppression_state());
            acc *= a * combat::pinned_infantry::pinned_too_long_mult(target);
            dmg *= d;
        }
    }
    (acc, dmg)
}

/// How far `target` walks while a shell is in the air for `secs`.
pub(crate) fn walked_during_flight(target: &Squad, secs: f32) -> (f32, f32) {
    let d = target.cur_speed.max(0.0) * secs.clamp(0.0, 2.0);
    (target.facing_yaw.psin() * d, target.facing_yaw.pcos() * d)
}

/// Average seconds between Bofors rounds: three bursts of 3.25 s at 2 rounds/s with
/// `0.125 + 0.375` s of aim and cooldown each, then a 1 s reload.
pub(crate) const BOFORS_ROUND_SECS: f32 = 0.61;

/// A gun that belongs to a building or emplacement, from its live weapon file:
/// `acc` and `pen` at near / mid / far `ranges`, an even blast of `aoe_radius`, the shared
/// 7.5 degree scatter cone and the shared cover rows (x0.5 accuracy in any cover, half
/// damage in heavy).
#[allow(clippy::too_many_arguments)]
fn structure_gun(
    name: &str,
    damage: f32,
    ranges: [f32; 3],
    acc: [f32; 3],
    pen: [f32; 3],
    aoe_radius: f32,
    scatter_max: f32,
    suppression: f32,
) -> stats::WeaponStats {
    let mut w = stats::WeaponStats {
        name: name.to_string(),
        damage,
        range_near: ranges[0],
        range_mid: ranges[1],
        range_far: ranges[2],
        acc_near: acc[0],
        acc_mid: acc[1],
        acc_far: acc[2],
        pen_near: pen[0],
        pen_mid: pen[1],
        pen_far: pen[2],
        aoe_radius,
        suppression_per_shot: suppression,
        is_cannon: true,
        point_blank: false,
        scatter_angle_deg: 7.5,
        scatter_distance_ratio: 1.0,
        scatter_distance_max: scatter_max,
        // `flak_shell_20mm_mp` / `flak_37mm_shell_mp` fly at 75 m/s.
        projectile_speed: 75.0,
        target_suppressed_acc_mult: 0.5,
        target_pinned_acc_mult: 0.25,
        target_suppressed_supp_mult: 0.5,
        target_pinned_supp_mult: 0.1,
        // Shared by the flak guns; `live_structure_guns_nearby_suppression_matches` checks it.
        nearby_suppression_radius: 15.0,
        nearby_suppression_mult: 0.8,
        ..Default::default()
    };
    w.aoe = stats::AoeProfile {
        near_frac: 1.0,
        mid_frac: 1.0,
        far_frac: 1.0,
        mid_mult: 1.0,
        far_mult: 1.0,
        max_members: -1,
        near_mult: 1.0,
    };
    w.cover_table.heavy = stats::CoverMods::new(0.5, 0.5, 0.1);
    w.cover_table.light = stats::CoverMods::new(0.5, 1.0, 0.5);
    w.cover_table.negative = stats::CoverMods::new(1.25, 1.25, 1.5);
    w
}

/// British Bofors emplacement: live `bofor_emplacement_40mm_autocannon`.
pub(crate) fn bofors_gun() -> stats::WeaponStats {
    let mut w = structure_gun(
        "40mm Bofors",
        30.0,
        [0.0, 22.5, 45.0],
        [0.775, 0.46, 0.36],
        [30.0, 25.0, 20.0],
        1.5,
        5.15,
        0.15,
    );
    w.cover_table.heavy = stats::CoverMods::new(0.5, 0.5, 0.5);
    w.cover_table.light = stats::CoverMods::new(0.5, 1.0, 1.0);
    w.cover_table.garrison = stats::CoverMods::new(0.4, 0.2, 0.0);
    w.target_suppressed_supp_mult = 1.0;
    w.nearby_suppression_mult = 1.0;
    w
}

/// OKW Schwerer Panzer Headquarters flak: live `base_building_flak_20mm_flak38` (its range
/// bands are unset, so near / mid / far fall at the engine defaults).
pub(crate) fn okw_hq_flak_gun() -> stats::WeaponStats {
    let mut w = structure_gun(
        "2 cm Flak 38",
        40.0,
        [-1.0, -1.0, OKW_HQ_FLAK_RANGE_M],
        [0.82, 0.715, 0.63],
        [45.0; 3],
        1.0,
        4.15,
        0.3,
    );
    w.cover_table.garrison = stats::CoverMods::new(0.4, 0.25, 0.0);
    w
}

/// OKW buildable Flak Emplacement: live `flak_emplacement_20mm`.
pub(crate) fn flak_emplacement_gun() -> stats::WeaponStats {
    let mut w = structure_gun(
        "2 cm Flak Emplacement",
        FLAK_EMPLACEMENT_DAMAGE,
        [3.0, 24.0, FLAK_EMPLACEMENT_RANGE_M],
        [0.775, 0.56, 0.46],
        [30.0; 3],
        1.0,
        4.15,
        0.3,
    );
    w.cover_table.garrison = stats::CoverMods::new(0.5, 0.35, 0.0);
    w
}

impl SimWorld {
    /// Fire `rounds` shells of a building's or emplacement's `gun` at squad `tid`, by the
    /// same rules as a vehicle's autocannon: each round rolls the gun's accuracy against the
    /// squad's size, cover and state, strikes one soldier or bursts in the scatter cone
    /// around him. Returns whether any round hit and penetrated.
    pub(crate) fn fire_structure_gun(
        &mut self,
        gun: &stats::WeaponStats,
        rounds: u32,
        from: (f32, f32),
        tid: SquadId,
        source: &DamageSource,
    ) -> (bool, bool) {
        let Some(target) = self.squads.get(&tid).cloned() else {
            return (false, false);
        };
        let dist = dist_sq(from.0, from.1, target.x, target.z).sqrt();
        let garrisoned = target.garrisoned_in.is_some();
        let (cover, negative) = self.cover_against_shot(&target, from.0, from.1, gun.point_blank);
        let (cov_acc, cov_dmg, cov_supp) = gun.received_cover_mods_on(garrisoned, cover, negative);
        let (recv_acc, recv_dmg) = received_fire_mods(&target, gun);
        let hit_chance =
            gun.interp_accuracy(dist) * target.target_size.max(0.5) * cov_acc * recv_acc;
        let soft = !target.role.is_vehicle();
        let armor = if is_rear_armor_hit(from.0, from.1, target.x, target.z, target.facing_yaw) {
            target.armor_rear
        } else {
            target.armor_front
        };
        let pen_chance = penetration_ratio(gun.interp_penetration(dist), armor);
        if soft {
            let supp = combat::suppression::burst_suppression_on(
                &target,
                gun,
                gun.suppression_per_shot * cov_supp,
                rounds,
            );
            let tick = self.tick;
            if let Some(sq) = self.squads.get_mut(&tid) {
                sq.receive_suppression(supp, tick);
            }
        }
        if let Some(team) = self.players.get(source.player as usize).map(|p| p.team) {
            let burst = combat::suppression::SuppressionBurst {
                weapon: gun,
                per_round: gun.suppression_per_shot,
                rounds,
                team,
                from,
            };
            let beside = self.nearby_suppression(&burst, (target.x, target.z), &[tid]);
            self.receive_suppression_hits(beside);
        }
        let roll = self.next_rand_f32();
        let aimed_at = model_world_pos(&target, focused_hit_model_index(&target.model_hps, roll));
        let (mut any_hit, mut any_pen) = (false, false);
        for _ in 0..rounds {
            let hit = self.next_rand_f32() <= hit_chance;
            let penetrated = hit && (soft || shot_penetrates(self.next_rand_f32(), pen_chance));
            any_hit |= hit;
            any_pen |= penetrated;
            let direct = gun.damage * cov_dmg * recv_dmg;
            if hit && (!soft || garrisoned) {
                // Armour and walls: the shell's own damage, no splash.
                if penetrated && self.hurt_and_record(tid, direct / target.m86.work_damage, source) {
                    self.cleanup_dead_squads(vec![tid]);
                }
                continue;
            }
            let (x, z) = if hit {
                aimed_at
            } else {
                let (u_lat, u_depth) = (self.next_rand_f32(), self.next_rand_f32());
                let (sx, sz) = gun
                    .scatter_point(from.0, from.1, aimed_at.0, aimed_at.1, u_lat, u_depth)
                    .unwrap_or(aimed_at);
                let (lx, lz) = walked_during_flight(&target, gun.flight_secs(dist));
                (sx - lx, sz - lz)
            };
            self.arm_gun_blast(gun);
            self.apply_aoe_blast_hit(
                x,
                z,
                gun.aoe_radius,
                gun.damage,
                0.0,
                Some(source),
                gun.damage * GARRISON_EXPLOSIVE_MULT,
                gun.aoe,
                hit.then_some((tid, direct)),
            );
            self.disarm_gun_blast();
        }
        (any_hit, any_pen)
    }
}
