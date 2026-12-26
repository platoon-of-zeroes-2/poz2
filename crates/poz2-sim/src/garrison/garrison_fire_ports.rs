//! How many soldiers of a garrison can shoot at a target.
//!
//! * **One soldier per window.** Retail seats one model in each `combat slot`, so only as
//!   many soldiers fire as there are windows and breach ports bearing on the target
//!   ([`crate::WorldBuilding::firing_ports`]); the rest wait inside. A wall without an
//!   opening lets nobody shoot. A six-man squad used to fire all six rifles through the one
//!   window of a hut.
//! * **Slot weapons first.** With fewer windows than soldiers, the men who carry an LMG, a
//!   flamethrower or a launcher take the best windows and the rifles get what is left.
//!
//! Crewed team weapons are not capped: the gun fires from the one window its crew mans
//! ([`crate::SimWorld::garrison_weapon_window`]).

use crate::garrison::garrison_windows::ports_facing;
use crate::{GarrisonWindow, SimWorld, Squad, dist_sq, slot_weapon_carriers};

/// Penetration from which a slot weapon is an anti-tank weapon that prefers vehicles.
const AT_SLOT_PENETRATION: f32 = 60.0;

/// Slot-weapon men who take their windows before the weapon being fired.
struct MannedFirst {
    men: usize,
    range: f32,
    /// The vehicle an anti-tank weapon shoots at instead of the infantry beside it.
    vehicle: Option<(f32, f32)>,
}

/// The openings of a garrisoned squad's house, as one of its weapons may use them.
pub(crate) struct GarrisonFirePorts {
    windows: Vec<GarrisonWindow>,
    first: Vec<MannedFirst>,
}

impl GarrisonFirePorts {
    /// Windows and breach ports left for this weapon toward a target at `(tx, tz)`, `d2`
    /// (squared metres) away.
    pub(crate) fn free_toward(&self, tx: f32, tz: f32, d2: f32, vehicle: bool) -> u32 {
        let facing = ports_facing(&self.windows, tx, tz);
        let mut taken = 0u32;
        for gun in &self.first {
            let other = gun.vehicle.filter(|_| !vehicle);
            let elsewhere = other.map(|(x, z)| ports_facing(&self.windows, x, z));
            let ports = match &elsewhere {
                Some(ports) => ports,
                None if d2 <= gun.range * gun.range => &facing,
                None => continue,
            };
            let mut men = gun.men;
            for w in ports {
                let bit = 1u32 << w.slot;
                if men > 0 && taken & bit == 0 {
                    taken |= bit;
                    men -= 1;
                }
            }
        }
        facing.iter().filter(|w| taken & (1u32 << w.slot) == 0).count() as u32
    }
}

/// Leave in `shooter` (the copy a volley is rolled from) only the soldiers who have one of
/// `ports` windows for weapon `slot`. `false` when nobody does.
pub(crate) fn man_ports(shooter: &mut Squad, slot: Option<usize>, ports: u32) -> bool {
    // A slot weapon's copy counts its carriers only; the squad weapon's counts them on top.
    let carriers = match slot {
        Some(_) => 0,
        None => slot_weapon_carriers(shooter).min(shooter.models),
    };
    shooter.models = carriers + (shooter.models - carriers).min(ports);
    ports > 0
}

impl SimWorld {
    /// The openings weapon `slot` (`None`: the squad weapon) of `sq` may fire through.
    /// `None` when no window limits it: not in a house, or a crewed team weapon.
    pub(crate) fn garrison_fire_ports(
        &self,
        sq: &Squad,
        slot: Option<usize>,
    ) -> Option<GarrisonFirePorts> {
        let bid = sq.garrisoned_in?;
        if sq.role.is_vehicle() || sq.role.is_team_weapon() {
            return None;
        }
        let house = self.world_buildings.iter().find(|b| b.id == bid && !b.destroyed)?;
        let windows = house.window_slots();
        let mut left = sq.models as usize;
        let first = sq
            .slot_weapons
            .iter()
            .take(slot.unwrap_or(usize::MAX))
            .map(|sw| {
                let men = (sw.carriers as usize).min(left);
                left -= men;
                let range = sw.weapon.range_far;
                // An ordered target is everybody's.
                let hunts = sq.focus_target.is_none()
                    && !sw.weapon.is_cannon
                    && sw.weapon.pen_near >= AT_SLOT_PENETRATION;
                let vehicle = hunts.then(|| self.vehicle_in_reach(sq, range, &windows)).flatten();
                MannedFirst { men, range, vehicle }
            })
            .collect();
        Some(GarrisonFirePorts { windows, first })
    }

    /// Whether any soldier of `sq` can shoot at `(x, z)` from where the squad is: always, but
    /// for a garrison behind a blind wall.
    pub(crate) fn garrison_bears_on(&self, sq: &Squad, x: f32, z: f32) -> bool {
        self.garrison_fire_ports(sq, Some(0))
            .is_none_or(|p| p.free_toward(x, z, 0.0, false) > 0)
    }

    /// The nearest enemy vehicle an anti-tank soldier of garrisoned `sq` would shoot at.
    fn vehicle_in_reach(
        &self,
        sq: &Squad,
        range: f32,
        windows: &[GarrisonWindow],
    ) -> Option<(f32, f32)> {
        self.squads
            .values()
            .filter(|t| {
                t.team != sq.team
                    && t.models > 0
                    && t.role.is_vehicle()
                    && !t.abandoned_vehicle
                    && t.boarded_in.is_none()
                    && self.is_squad_visible_to_team(t.id, sq.team)
            })
            .map(|t| (dist_sq(sq.x, sq.z, t.x, t.z), t))
            .filter(|(d2, t)| {
                *d2 <= range * range && !ports_facing(windows, t.x, t.z).is_empty()
            })
            .min_by(|a, b| a.0.total_cmp(&b.0).then(a.1.id.cmp(&b.1.id)))
            .map(|(_, t)| (t.x, t.z))
    }
}
