//! The PaK 40's Target Weak Point shot.
//!
//! Retail numbers come from `AttribArchive.sga`, patch 4.0.24336.0.

use crate::{dist_sq, DamageSource, PlayerId, SIM_DT, SimWorld, Squad, SquadId, TickerKind};

/// `pak40_target_weak_point_mp`: 30 munitions, 45 m, 30 s recharge, veterancy 1, 2 s aim,
/// penetration x10, `vehicle_crew_shocked` for 5 s.
pub const TARGET_WEAK_POINT_COST_MUN: f32 = 30.0;
pub const TARGET_WEAK_POINT_RANGE_M: f32 = 45.0;
pub const TARGET_WEAK_POINT_RECHARGE_SECS: f32 = 30.0;
pub const TARGET_WEAK_POINT_AIM_SECS: f32 = 2.0;
pub const TARGET_WEAK_POINT_STUN_SECS: f32 = 5.0;

/// A PaK 40 crew (`pak40_75mm_at_gun_squad_mp`).
pub fn is_pak40_squad(sq: &Squad) -> bool {
    let key = format!("{} {}", sq.retail_squad, sq.display_name).to_ascii_lowercase();
    key.contains("pak40") || key.contains("pak 40") || key.contains("pak_40")
}

impl SimWorld {
    pub(crate) fn order_target_weak_point(
        &mut self,
        player_id: PlayerId,
        squad_id: SquadId,
        target_id: SquadId,
    ) {
        let Some(sq) = self.squads.get(&squad_id) else {
            return;
        };
        let Some(t) = self.squads.get(&target_id) else {
            return;
        };
        let ok = sq.owner == player_id
            && is_pak40_squad(sq)
            && sq.vet_level >= 1
            && sq.models > 0
            && !sq.retreating
            && t.team != sq.team
            && t.models > 0
            && t.role.is_vehicle()
            && self.is_squad_visible_to_team(target_id, sq.team)
            && dist_sq(sq.x, sq.z, t.x, t.z) <= TARGET_WEAK_POINT_RANGE_M.powi(2)
            && self
                .m21
                .weak_point_recharge
                .get(&squad_id)
                .copied()
                .unwrap_or(0.0)
                <= 0.0
            && !self.m21.weak_point_aim.contains_key(&squad_id)
            && self.players[player_id as usize].resources.munitions >= TARGET_WEAK_POINT_COST_MUN;
        if !ok {
            return;
        }
        self.players[player_id as usize].resources.munitions -= TARGET_WEAK_POINT_COST_MUN;
        self.m21
            .weak_point_recharge
            .insert(squad_id, TARGET_WEAK_POINT_RECHARGE_SECS);
        self.m21
            .weak_point_aim
            .insert(squad_id, (target_id, TARGET_WEAK_POINT_AIM_SECS));
        if let Some(sq) = self.squads.get_mut(&squad_id) {
            sq.focus_target = Some(target_id);
        }
    }

    pub(crate) fn step_weak_points(&mut self) {
        let aims: Vec<(SquadId, (SquadId, f32))> = self
            .m21
            .weak_point_aim
            .iter()
            .map(|(&k, &v)| (k, v))
            .collect();
        let mut dead = Vec::new();
        for (sid, (tid, left)) in aims {
            let shooter = self
                .squads
                .get(&sid)
                .filter(|s| s.models > 0 && !s.retreating);
            let target = self.squads.get(&tid).filter(|t| t.models > 0);
            let (Some(s), Some(t)) = (shooter, target) else {
                self.m21.weak_point_aim.remove(&sid);
                continue;
            };
            if dist_sq(s.x, s.z, t.x, t.z) > (TARGET_WEAK_POINT_RANGE_M * 1.15).powi(2) {
                self.m21.weak_point_aim.remove(&sid);
                continue;
            }
            let left = left - SIM_DT;
            if left > 0.0 {
                self.m21.weak_point_aim.insert(sid, (tid, left));
                continue;
            }
            self.m21.weak_point_aim.remove(&sid);
            // Penetration x10: the shell always goes in.
            let dmg = s.weapon.damage.max(120.0);
            let source = DamageSource::from_squad(s);
            let (from, to, team) = ((s.x, s.z), (t.x, t.z), s.team);
            let hardpoint = Some(s.main_hardpoint());
            if let Some(t) = self.squads.get_mut(&tid) {
                t.crew_shocked_ticks = t
                    .crew_shocked_ticks
                    .max((TARGET_WEAK_POINT_STUN_SECS / SIM_DT).round() as u32);
            }
            self.last_shots.push(crate::ShotEvent {
                shooter_id: Some(sid),
                hardpoint,
                from,
                to,
                team,
                is_cannon: true,
                hit: true,
                penetrated: true,
                is_sniper: false,
                sniper_kill: false,
                weapon_stem: crate::combat::weapon_stem::WeaponStem::EMPTY,
            });
            if let Some(s) = self.squads.get_mut(&sid) {
                s.firing_reveal_ticks = crate::FIRING_REVEAL_TICKS;
                s.last_combat_tick = Some(self.tick);
            }
            if self.hurt_and_record(tid, dmg, &source) {
                dead.push(tid);
            }
            self.push_ticker(to.0, to.1, "STUNNED!", TickerKind::Critical);
        }
        if !dead.is_empty() {
            self.cleanup_dead_squads(dead);
        }
    }
}
