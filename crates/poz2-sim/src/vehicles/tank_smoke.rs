//! Smoke shells and smoke dischargers of tanks.
//!
//! Retail numbers come from `AttribArchive.sga`, patch 4.0.24336.0.

use poz2_map::portable_math::PortableMath;
use crate::{*, SimWorld};
use crate::construction::emplacement_abilities::{EmplacementRound, RoundKind};

impl SimWorld {
    /// [`SimCommand::PopVehicleSmoke`]: the legacy Panzer Tactician pop when it applies,
    /// else the vehicle's own retail smoke ability from its command card.
    pub(crate) fn m44_pop_vehicle_smoke(&mut self, player_id: PlayerId, squad_id: SquadId) {
        if self.has_commander_smoke(player_id, squad_id) {
            self.pop_vehicle_smoke(player_id, squad_id);
            return;
        }
        let Some(sq) = self
            .squads
            .get(&squad_id)
            .filter(|s| s.owner == player_id && s.models > 0)
        else {
            return;
        };
        let stem = self.squad_kit(sq).and_then(|kit| {
            kit.abilities_of(crate::squad_kits::AbilityArchetype::VehicleSmoke)
                .find(|a| self.ability_lock(sq, a).is_none())
                .map(|a| a.stem.clone())
        });
        let Some(ability_stem) = stem else {
            return;
        };
        let (x, z) = (sq.x, sq.z);
        self.m23_apply_command(
            player_id,
            &SimCommand::ActivateSquadAbility {
                squad_id,
                ability_stem,
                target_x: x,
                target_z: z,
                target_squad: None,
                end_x: None,
                end_z: None,
            },
        );
    }
}

// ---- BUG-242: the Cromwell's smoke is a main-gun shell ------------------------------------

/// Flight of a tank's smoke shell before the cloud blooms.
pub const TANK_SMOKE_SHELL_FLIGHT_SECS: f32 = 0.5;

impl SimWorld {
    /// Fire a smoke shell from `squad_id`'s main gun at `aim` (clamped to `range_m`): the
    /// turret turns, the gun fires (a cannon [`crate::ShotEvent`]) and smoke blooms where
    /// the shell lands, not on the tank (retail `cromwell_smoke_shell_shot_mp`: 20 MU,
    /// range 45, 15 s recharge, BUG-242).
    pub(crate) fn fire_tank_smoke_shell(
        &mut self,
        squad_id: crate::SquadId,
        aim: (f32, f32),
        range_m: f32,
    ) {
        let Some(sq) = self.squads.get_mut(&squad_id) else {
            return;
        };
        let (sx, sz, owner, team) = (sq.x, sq.z, sq.owner, sq.team);
        let d = crate::dist_sq(sx, sz, aim.0, aim.1).sqrt();
        let aim = if range_m > 0.0 && d > range_m {
            (
                sx + (aim.0 - sx) / d * range_m,
                sz + (aim.1 - sz) / d * range_m,
            )
        } else {
            aim
        };
        sq.turret_yaw = (aim.0 - sx).patan2(aim.1 - sz);
        self.m66.rounds.push(EmplacementRound {
            defense_id: 0,
            owner,
            team,
            x: aim.0,
            z: aim.1,
            delay_secs: TANK_SMOKE_SHELL_FLIGHT_SECS,
            flight_secs: TANK_SMOKE_SHELL_FLIGHT_SECS,
            kind: RoundKind::TankSmoke,
            shot_from: Some((sx, sz)),
        });
    }
}
