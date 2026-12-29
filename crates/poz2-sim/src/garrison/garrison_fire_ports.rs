//! How many soldiers of a garrison can shoot at a target.
//!
//! * **One soldier per window.** Retail seats one model in each `combat slot`, so only as
//!   many soldiers fire as there are windows and breach ports bearing on the target
//!   ([`crate::WorldBuilding::firing_ports`]); the rest wait inside. A wall without an
//!   opening lets nobody shoot. A six-man squad used to fire all six rifles through the one
//!   window of a hut.
//! * **Squads share the windows.** Several squads in one house (#123) take the windows that
//!   bear on a target in turn, one soldier each, until everybody in reach of it has one.
//!   A crewed weapon chooses before the riflemen (retail `tuning/tuning.rgd`
//!   `hold_info/team_weapon_slot_priority`).
//! * **Slot weapons first.** With fewer windows than soldiers, the men who carry an LMG, a
//!   flamethrower or a launcher take the best windows and the rifles get what is left.
//!
//! Crewed team weapons are not capped: the gun fires from the one window its crew mans
//! ([`crate::SimWorld::garrison_weapon_window`]).

use crate::garrison::garrison_windows::ports_facing;
use crate::{GarrisonWindow, SimWorld, Squad, WorldBuilding, dist_sq, slot_weapon_carriers};

/// Penetration from which a slot weapon is an anti-tank weapon that prefers vehicles.
const AT_SLOT_PENETRATION: f32 = 60.0;

/// Slot-weapon men who take their windows before the weapon being fired.
struct MannedFirst {
    men: usize,
    range: f32,
    /// The vehicle an anti-tank weapon shoots at instead of the infantry beside it.
    vehicle: Option<(f32, f32)>,
}

/// A squad that shares the windows.
struct Mate {
    /// The squad whose weapon is being fired.
    me: bool,
    /// Windows it can man: one per soldier, one for a crewed weapon.
    men: u32,
    range: f32,
    /// The enemy it was ordered to shoot: it leaves the windows that do not bear on it.
    ordered_at: Option<(f32, f32)>,
}

/// The openings of a garrisoned squad's house, as one of its weapons may use them.
pub(crate) struct GarrisonFirePorts {
    windows: Vec<GarrisonWindow>,
    first: Vec<MannedFirst>,
    /// Where the squad stands (the middle of the house).
    at: (f32, f32),
    /// The squads that share the windows, this one included, in the order they choose.
    /// Empty when it is alone.
    mates: Vec<Mate>,
}

impl GarrisonFirePorts {
    /// Windows and breach ports left for this weapon toward a target at `(tx, tz)`, `d2`
    /// (squared metres) away.
    pub(crate) fn free_toward(&self, tx: f32, tz: f32, d2: f32, vehicle: bool) -> u32 {
        let facing = self.share(ports_facing(&self.windows, tx, tz), d2);
        let mut taken = 0u32;
        for gun in &self.first {
            let other = gun.vehicle.filter(|_| !vehicle);
            let elsewhere = other.map(|(x, z)| {
                self.share(ports_facing(&self.windows, x, z), dist_sq(self.at.0, self.at.1, x, z))
            });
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

    /// Of `ports` (best first), those that fall to this squad for a target `d2` (squared
    /// metres) away: dealt one at a time round the squads that reach it.
    fn share(&self, mut ports: Vec<GarrisonWindow>, d2: f32) -> Vec<GarrisonWindow> {
        if self.mates.is_empty() {
            return ports;
        }
        let mut hands: Vec<(&Mate, u32)> = self
            .mates
            .iter()
            .filter(|m| m.me || d2 <= m.range * m.range)
            .map(|m| (m, m.men))
            .collect();
        let mut mine = Vec::new();
        loop {
            let mut dealt = false;
            for (mate, men) in hands.iter_mut().filter(|(_, men)| *men > 0) {
                let bears = |w: &GarrisonWindow| {
                    mate.me
                        || mate
                            .ordered_at
                            .is_none_or(|(x, z)| !ports_facing(&[*w], x, z).is_empty())
                };
                let Some(i) = ports.iter().position(bears) else {
                    continue;
                };
                let port = ports.remove(i);
                *men -= 1;
                dealt = true;
                if mate.me {
                    mine.push(port);
                }
            }
            if !dealt {
                return mine;
            }
        }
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
        Some(GarrisonFirePorts {
            windows,
            first,
            at: (sq.x, sq.z),
            mates: self.window_mates(house, sq),
        })
    }

    /// The squads in `house` in the order they choose their windows: crewed weapons, then
    /// the others, each in the order they went in.
    pub(crate) fn garrison_by_window_choice(&self, house: &WorldBuilding) -> Vec<&Squad> {
        let mut squads: Vec<&Squad> = self
            .squads
            .values()
            .filter(|s| s.garrisoned_in == Some(house.id) && s.models > 0)
            .collect();
        squads.sort_by_key(|s| {
            let went_in = house.occupants.iter().position(|&id| id == s.id);
            (!s.role.is_team_weapon(), went_in.unwrap_or(usize::MAX), s.id)
        });
        squads
    }

    /// Who shares the windows of `house` with `me`, a squad inside that may be a copy cut
    /// down for a volley. Squads that hold their fire need no window, unless they were told to
    /// shoot at somebody.
    fn window_mates(&self, house: &WorldBuilding, me: &Squad) -> Vec<Mate> {
        if self.house_garrison(house).all(|s| s.id == me.id) {
            return Vec::new();
        }
        self.garrison_by_window_choice(house)
            .into_iter()
            .filter(|s| {
                let told = s.focus_target.is_some_and(|t| self.squads.contains_key(&t));
                let silent = s.hold_fire && !told;
                s.id == me.id || !(s.retreating || silent)
            })
            .map(|s| Mate {
                me: s.id == me.id,
                men: match s.role.is_team_weapon() {
                    true => 1,
                    false if s.id == me.id => me.models,
                    false => s.models,
                },
                range: s
                    .slot_weapons
                    .iter()
                    .map(|sw| sw.weapon.range_far)
                    .fold(s.weapon.range_far, f32::max),
                ordered_at: s
                    .focus_target
                    .and_then(|id| self.squads.get(&id))
                    .filter(|t| t.models > 0 && t.team != s.team)
                    .map(|t| (t.x, t.z)),
            })
            .collect()
    }

    /// Whether any soldier of `sq` can shoot at `(x, z)` from where the squad is: always, but
    /// for a garrison behind a blind wall.
    pub(crate) fn garrison_bears_on(&self, sq: &Squad, x: f32, z: f32) -> bool {
        self.garrison_fire_ports(sq, Some(0))
            .is_none_or(|p| p.free_toward(x, z, dist_sq(sq.x, sq.z, x, z), false) > 0)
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
