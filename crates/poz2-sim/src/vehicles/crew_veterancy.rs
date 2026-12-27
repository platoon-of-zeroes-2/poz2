//! Whose veterancy a vehicle's is: its crew's.
//!
//! * Any vehicle that loses its crew loses its veterancy, XP and kill count with it. Ordinary
//!   infantry that climbs in starts at rank 0 with 0 XP.
//! * A US Forces crew that climbs out takes all three along ([`US_VEHICLE_CREW_SQUAD`], or
//!   the medics of a WC54), and brings them to whichever vehicle it boards next, the same
//!   one or a new one.
//!
//! [`US_VEHICLE_CREW_SQUAD`]: crate::US_VEHICLE_CREW_SQUAD

use crate::Squad;
use crate::sandbox::set_veterancy;

/// What a crew has earned: rank, exact XP and the kill counts.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct CrewVeterancy {
    pub level: u8,
    pub xp: f32,
    pub infantry_kills: u32,
    pub vehicle_kills: u32,
    pub building_kills: u32,
}

impl CrewVeterancy {
    /// What `sq` has earned.
    pub fn of(sq: &Squad) -> Self {
        Self {
            level: sq.vet_level,
            xp: sq.vet_xp,
            infantry_kills: sq.infantry_kills,
            vehicle_kills: sq.vehicle_kills,
            building_kills: sq.building_kills,
        }
    }

    /// Make this `sq`'s record in place of its own: the body bonuses of the ranks (speed,
    /// sight, health) come and go with them. The rank is capped at the highest `sq` has.
    pub fn give_to(self, sq: &mut Squad) {
        set_veterancy(sq, self.level);
        sq.vet_xp = self.xp;
        sq.infantry_kills = self.infantry_kills;
        sq.vehicle_kills = self.vehicle_kills;
        sq.building_kills = self.building_kills;
    }

    /// Take the record off `sq`, which is left at rank 0 with no XP and no kills.
    pub fn take_from(sq: &mut Squad) -> Self {
        let earned = Self::of(sq);
        Self::default().give_to(sq);
        earned
    }
}
