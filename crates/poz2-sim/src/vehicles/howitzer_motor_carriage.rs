//! The M8A1 HMC's lobbed howitzer shell.
//!
//! - BUG-129: the M8A1 HMC lobs HE shells on its retail arc at its retail cycle.
//!
//! Retail numbers come from `AttribArchive.sga`, patch 4.0.24336.0.

use crate::{dist_sq, ActiveGrenade, GrenadePayload, SimWorld, Squad, SquadId, WeaponStats};

// ---------------------------------------------------------------------------------------
// BUG-129: M8A1 HMC
// ---------------------------------------------------------------------------------------

/// `m8a1_hmc_m3_75mm_direct_mp`: the M8A1's auto-fire howitzer (reload 3.5-3.65 s, wind-up
/// 0.6, wind-down 1.0, damage 100, AoE 3 m, range 10-50 m).
pub const M8_HOWITZER_WEAPON_STEM: &str = "m8a1_hmc_m3_75mm_direct_mp";
/// `m8a1_hmc_he_75mm_shell_mp`: speed 29 m/s, fall 40 m/s², +0.2 m/s per metre of range.
pub const M8_SHELL_PROJECTILE: &str = "m8a1_hmc_he_75mm_shell_mp";

/// Whether `w` is the M8A1's auto-fire howitzer.
pub fn is_m8_howitzer_weapon(w: &WeaponStats) -> bool {
    w.weapon_stem == M8_HOWITZER_WEAPON_STEM
        || w.projectile_stem.eq_ignore_ascii_case(M8_SHELL_PROJECTILE)
        || w.name
            .to_ascii_lowercase()
            .contains("howitzer auto-fire (hmc)")
}

/// The M8A1 shell's arc when the archive is not at hand (the projectile's retail values).
const M8_ARC_OFFLINE: crate::indirect::shell_flight::ArtilleryArc = crate::indirect::shell_flight::ArtilleryArc {
    speed: 29.0,
    gravity: 40.0,
    speed_per_m: 0.2,
    speed_increment: 1.0,
    high_angle: true,
};

impl SimWorld {
    // ---- BUG-129 -----------------------------------------------------------------------

    /// The M8A1 lobs one HE shell at `(tx, tz)`: retail scatter, retail arc, burst on landing.
    pub(crate) fn m57_fire_howitzer_shell(
        &mut self,
        attacker: &Squad,
        attacker_id: SquadId,
        tx: f32,
        tz: f32,
    ) {
        let (u_lat, u_depth) = (self.next_rand_f32(), self.next_rand_f32());
        let (land_x, land_z) = attacker
            .weapon
            .scatter_point(attacker.x, attacker.z, tx, tz, u_lat, u_depth)
            .map(|(px, pz)| {
                (
                    tx + (px - tx) * attacker.bulletin_mods.scatter,
                    tz + (pz - tz) * attacker.bulletin_mods.scatter,
                )
            })
            .unwrap_or((tx + (u_lat - 0.5) * 3.0, tz + (u_depth - 0.5) * 3.0));
        let dist = dist_sq(attacker.x, attacker.z, land_x, land_z).sqrt();
        let mut arc = self
            .retail_projectile_arc(M8_SHELL_PROJECTILE)
            .unwrap_or(M8_ARC_OFFLINE);
        // Retail `firing_angle_type` 2 lobs the shell over cover: the high solution.
        arc.high_angle = true;
        let flight = arc.flight_secs(dist).clamp(0.4, 4.0);
        let id = self.next_fx_id;
        self.next_fx_id += 1;
        let damage = attacker.weapon.damage.max(1.0);
        let radius = attacker.weapon.aoe_radius.max(1.0);
        self.grenades.push(ActiveGrenade {
            id,
            owner_team: attacker.team,
            start_x: attacker.x,
            start_z: attacker.z,
            target_x: land_x,
            target_z: land_z,
            fuse_total: flight,
            fuse_remaining: flight,
            payload: GrenadePayload::Shell {
                radius_dm: (radius * 10.0).round() as u16,
                damage: damage.round().min(f32::from(u16::MAX)) as u16,
            },
            source_player: attacker.owner,
            source_name: attacker.display_name.clone(),
            source_role: attacker.role,
            source_mortar: true,
            source_squad: Some(attacker_id),
        });
        self.m53.shell_arcs.insert(
            id,
            crate::indirect::shell_arcs::ShellArc {
                grenade_id: id,
                projectile_stem: M8_SHELL_PROJECTILE.to_string(),
                from: (attacker.x, attacker.z),
                to: (land_x, land_z),
                flight_secs: flight,
                apex_m: crate::indirect::shell_arcs::arc_apex_m(&arc, dist),
                low_angle: false,
            },
        );
        if let Some(a) = self.squads.get_mut(&attacker_id) {
            a.last_combat_tick = Some(self.tick);
        }
    }
}
