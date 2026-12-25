//! What a right-click picks up or repairs.
//!
//! [`SimWorld::dropped_weapon_at`] is the nearest dropped *slot* weapon (right-click pickup is
//! [`crate::SimCommand::PickupSlotItem`], distinct from [`crate::SimCommand::RecrewWeapon`]).
//! [`SimWorld::engineer_right_click_repair_target`] is the right-click repair gate.

use crate::{dist_sq, Squad, SquadId, SquadRole};

impl crate::SimWorld {
    /// Nearest dropped slot weapon within `radius` of `(x, z)`, as its id.
    ///
    /// This is a handheld slot item ([`crate::DroppedSlotItem`]), not a decrewed team
    /// weapon. Lane C sends [`crate::SimCommand::PickupSlotItem`] with this id. Recrewing
    /// a team weapon stays [`crate::SimCommand::RecrewWeapon`].
    pub fn dropped_weapon_at(&self, x: f32, z: f32, radius: f32) -> Option<u32> {
        let r2 = radius * radius;
        self.dropped_slot_items
            .iter()
            .filter(|i| i.ttl_ticks > 0 && dist_sq(i.x, i.z, x, z) <= r2)
            .min_by(|a, b| dist_sq(a.x, a.z, x, z).total_cmp(&dist_sq(b.x, b.z, x, z)))
            .map(|i| i.id)
    }

    /// Whether a right click on `target_vehicle_id` should repair instead of doing anything
    /// else (boarding, following, moving). True when some selected squad can repair
    /// ([`Self::can_squad_repair_vehicles`]: engineers, US vehicle crews, repair-kit
    /// Volksgrenadiers, trained conscripts and penals) and the target is a damaged friendly
    /// vehicle, or a damaged friendly building when no squad has that id. A full-health
    /// transport returns false, so boarding wins. Field defenses have no repair command
    /// and always return false. [`Self::engineer_right_click_repair_commands`] gives the
    /// orders to send.
    pub fn engineer_right_click_repair_target(
        &self,
        squad_ids: &[SquadId],
        target_vehicle_id: SquadId,
    ) -> bool {
        !self
            .engineer_right_click_repair_commands(squad_ids, target_vehicle_id)
            .is_empty()
    }

    /// The orders a right-click repair sends: one [`crate::SimCommand::RepairVehicle`] per
    /// selected squad that can repair, for a damaged friendly vehicle; or one
    /// [`crate::SimCommand::ConstructBuilding`] per engineer (`SquadRole::Pioneer`), for a
    /// damaged friendly building. Empty when the click should not repair.
    pub fn engineer_right_click_repair_commands(
        &self,
        squad_ids: &[SquadId],
        target_vehicle_id: SquadId,
    ) -> Vec<crate::SimCommand> {
        let repairers: Vec<&Squad> = squad_ids
            .iter()
            .filter(|&&id| id != target_vehicle_id)
            .filter_map(|id| self.squads.get(id))
            .filter(|s| s.models > 0 && !s.retreating && s.garrisoned_in.is_none())
            .filter(|s| self.can_squad_repair_vehicles(s.id))
            .collect();
        let Some(team) = repairers.first().map(|s| s.team) else {
            return Vec::new();
        };
        if let Some(target) = self.squads.get(&target_vehicle_id) {
            let damaged = target.team == team
                && target.models > 0
                && target.role.is_vehicle()
                && target.total_hp() + 0.5 < target.max_hp();
            if !damaged {
                return Vec::new();
            }
            return repairers
                .iter()
                .filter(|s| s.team == team)
                .map(|s| crate::SimCommand::RepairVehicle {
                    squad_id: s.id,
                    target_squad_id: target_vehicle_id,
                })
                .collect();
        }
        let building = self.buildings.iter().find(|b| {
            b.id == target_vehicle_id && b.team == team && b.hp > 0.0 && b.hp + 0.5 < b.max_hp
        });
        if building.is_none() {
            return Vec::new();
        }
        repairers
            .iter()
            .filter(|s| s.team == team && s.role == SquadRole::Pioneer)
            .map(|s| crate::SimCommand::ConstructBuilding {
                squad_id: s.id,
                building_id: target_vehicle_id,
            })
            .collect()
    }
}
