//! Milestone 85 (BUG-521 to BUG-524): the bases stand as retail lays them.
//!
//! Retail keeps the whole yard of the US Forces and of the British in one file each,
//! `data/art/stamps/aefbasestamp.stamp` and `british_base.stamp`, which
//! `{aef,british}_base_stamper` lays at the player's starting position, turned to its heading:
//! every building, rack, sandbag wall and machine-gun nest with its place and heading. The
//! numbers here and in [`crate::abilities::radio_beacons`], [`crate::cover::cover_seats`] and [`crate::base::british_base`] are read off those
//! two files (`live_the_yards_are_the_retail_stamps` holds them to it).
//!
//! **Which way a base looks (BUG-521).** Its headquarters looked at the middle of the map and
//! every building placed later along one of two fixed headings, 46° and -132°, whatever the
//! map. Retail turns a base to its start's own heading ([`poz2_map::ScenarioMap::start_front`]):
//! 92 of the 224 ranked starts look 30° to 107° away from the middle.
//!
//! **US Forces (BUG-522).** The three posts and the weapon racks stood mirror-inverted and the
//! three machine-gun nests in the middle of the yard. Retail's headquarters stands in the
//! front corner of the ring; here it stays in its middle, where the ring is drawn round it,
//! and everything else stands on the side of the yard where retail has it. For someone who
//! looks out of the base: the Captain's post left in front, the Major's left behind, the
//! Lieutenant's right behind, each at its retail heading, the racks to the right of the front
//! gate, and a nest in the left and in the right gate looking out
//! ([`crate::base::usf_base::usf_pad_turn`], [`crate::base::usf_base::USF_INNER_PILLBOX_SITES`]).
//!
//! **British (BUG-523).** The base was mirror-inverted too, and laid out in one line: a post on
//! either side of the headquarters, the two 25-pounders in the open 9.5 m before them, beside
//! the pits modelled for them, and the racks 13.5 m out. Retail's is a yard: the headquarters
//! at its back, the two long posts running forward on either side of it, each with its
//! 25-pounder in its own pit, and the two racks between them ([`crate::base::british_base::british_post_pad`]).
//!
//! **Walls are walls (BUG-524).** Soldiers walked through the two ends of a British post, which
//! is 15 m long and was one disc of 4 m, and through the US Forces posts until their officer
//! was called, though those stand from the start.

use poz2_map::portable_math::PortableMath;
use crate::base::base_modules::{BaseModule, BaseModuleKind, BaseModuleState};
use crate::{
    BuildingKind, Faction, PlacedBuilding, PlayerId, SimWorld, building_obstacle_radius,
    formation::rotate_local, base::spawn_exits::DOOR_PLAY_M, wrap_angle,
};

/// What a British command post covers besides the disc round its middle: discs
/// `(side, forward, radius)` in its own frame. Retail `entity_blueprint_ext/simbox`: the
/// Platoon Post 7.4 by 15.3 m round `(0.23, -0.81)`, the Company Post 6.8 by 15.4 m round
/// `(-0.05, 3.84)` (both turned half round, BUG-480).
const PLATOON_POST_WINGS: [(f32, f32, f32); 2] = [(0.23, -4.7, 3.75), (0.23, 3.1, 3.75)];
const COMPANY_POST_WINGS: [(f32, f32, f32); 2] = [(-0.05, 3.9, 3.7), (-0.05, 7.7, 3.8)];

impl SimWorld {
    /// The way `pid`'s base looks (radians, `0` toward `+Z`): out of its yard, to the field.
    pub fn base_front(&self, pid: PlayerId) -> f32 {
        if let Some(hq) = self
            .buildings
            .iter()
            .find(|b| b.owner == pid && b.kind == BuildingKind::Hq)
        {
            return hq.yaw;
        }
        self.players
            .get(pid as usize)
            .map_or(0.0, |p| self.m85_front_of_start(p.hq_x, p.hq_z))
    }

    /// BUG-521: the way a base founded at `(x, z)` looks: as its start on the map does, or to
    /// the middle of a map whose starts say nothing.
    pub(crate) fn m85_front_of_start(&self, x: f32, z: f32) -> f32 {
        self.map.start_front(x, z).unwrap_or_else(|| (-x).patan2(-z))
    }

    fn is_british_post(&self, b: &PlacedBuilding) -> bool {
        matches!(b.kind, BuildingKind::Barracks | BuildingKind::MotorPool)
            && self
                .players
                .get(b.owner as usize)
                .is_some_and(|p| p.faction == Faction::British)
    }

    /// BUG-524: discs `(x, z, radius)` that `b` covers besides the one round its middle.
    pub(crate) fn m85_post_wings(
        &self,
        b: &PlacedBuilding,
    ) -> impl Iterator<Item = (f32, f32, f32)> + use<> {
        let wings: &'static [(f32, f32, f32)] = match b.kind {
            _ if !self.is_british_post(b) => &[],
            BuildingKind::Barracks => &PLATOON_POST_WINGS,
            _ => &COMPANY_POST_WINGS,
        };
        let (x, z, yaw) = (b.x, b.z, b.yaw);
        wings.iter().map(move |&(side, fwd, r)| {
            let (dx, dz) = rotate_local((side, fwd), yaw);
            (x + dx, z + dz, r)
        })
    }

    /// Discs a British post of `kind` would cover on the pad `(x, z)` of a base that looks
    /// along `front`, the one round its middle first.
    pub(crate) fn m85_post_discs(
        kind: BaseModuleKind,
        (x, z): (f32, f32),
        front: f32,
    ) -> Vec<(f32, f32, f32)> {
        let wings: &[(f32, f32, f32)] = match kind {
            BaseModuleKind::BritishPlatoonPost => &PLATOON_POST_WINGS,
            BaseModuleKind::BritishCompanyPost => &COMPANY_POST_WINGS,
            _ => &[],
        };
        let r = crate::base::british_base::british_module_radius(kind);
        std::iter::once((0.0, 0.0, r))
            .chain(wings.iter().copied())
            .map(|(side, fwd, r)| {
                let (dx, dz) = rotate_local((side, fwd), front);
                (x + dx, z + dz, r)
            })
            .collect()
    }

    /// BUG-616: whether the British post `pid` raises as a `kind` has room at `at` for its whole
    /// length, not only for the disc round its middle: one took the other's pad when its own was
    /// taken.
    pub(crate) fn m85_post_fits(&self, pid: PlayerId, kind: BuildingKind, at: (f32, f32)) -> bool {
        let mut modules = self.base_modules.iter();
        let Some(m) = modules.find(|m| m.owner == pid && m.kind.building() == Some(kind)) else {
            return true;
        };
        let discs = Self::m85_post_discs(m.kind, at, self.base_front(pid));
        self.m82_british_pad_clear(&discs, &[], Some(m.id))
    }

    /// BUG-524: the US Forces posts whose officer has not been called yet. They stand from the
    /// start (retail `physical_state` `inactive`), so nobody walks through them.
    ///
    /// BUG-632 (M86): nor through a British post that raises itself, or a weapon rack of either
    /// army from the moment it is bought.
    pub(crate) fn m85_standing_posts(&self) -> impl Iterator<Item = (f32, f32, f32)> + '_ {
        let posts = self
            .base_modules
            .iter()
            .filter(|m| m.building_id.is_none() && m.kind.faction() == Faction::UsForces)
            .filter_map(|m| Some((m.x, m.z, building_obstacle_radius(m.kind.building()?))));
        let raised = self
            .base_modules
            .iter()
            .filter(|m| Self::m86_module_raised(m))
            .flat_map(|m| self.m86_module_discs(m));
        posts.chain(raised)
    }

    /// BUG-632: whether `m` is under way or stands as nothing but a base module: a post that
    /// is a building of its own is solid as that, a US Forces post from the start.
    fn m86_module_raised(m: &BaseModule) -> bool {
        m.state != BaseModuleState::Pad
            && m.building_id.is_none()
            && (m.kind.building().is_none() || m.kind.faction() == Faction::British)
    }

    /// The ground module `m` covers.
    fn m86_module_discs(&self, m: &BaseModule) -> Vec<(f32, f32, f32)> {
        match m.kind.faction() {
            Faction::British => {
                Self::m85_post_discs(m.kind, (m.x, m.z), self.base_front(m.owner))
            }
            _ => vec![(m.x, m.z, crate::base::usf_base::usf_module_radius(m.kind))],
        }
    }

    /// BUG-632: the base modules that are solid now, for [`Self::m86_stamp_modules`].
    pub(crate) fn m86_solid_modules(&self) -> Vec<u32> {
        self.base_modules
            .iter()
            .filter(|m| Self::m86_module_raised(m))
            .map(|m| m.id)
            .collect()
    }

    /// BUG-632: close the ground of the modules that went up since `was`, and open that of
    /// those cancelled or raised somewhere else.
    pub(crate) fn m86_stamp_modules(&mut self, was: &[u32]) {
        let now = self.m86_solid_modules();
        if now == was {
            return;
        }
        let mut stamps: Vec<((f32, f32, f32), bool)> = Vec::new();
        for m in &self.base_modules {
            let (before, after) = (was.contains(&m.id), now.contains(&m.id));
            let moved = m.building_id.is_some_and(|id| {
                self.buildings
                    .iter()
                    .any(|b| b.id == id && crate::dist_sq(b.x, b.z, m.x, m.z) > 0.25)
            });
            if after && !before {
                stamps.extend(self.m86_module_discs(m).into_iter().map(|d| (d, true)));
            } else if before && !after && (m.building_id.is_none() || moved) {
                stamps.extend(self.m86_module_discs(m).into_iter().map(|d| (d, false)));
            }
        }
        for ((x, z, r), shut) in stamps {
            self.nav.set_obstacle_disc(x, z, r, shut);
        }
    }

    /// The way out of `b` and how far to either side of it a squad may come out: ahead of the
    /// building, and out of the wings of a British base into the yard between them.
    pub(crate) fn m85_door(&self, b: &PlacedBuilding) -> (f32, f32) {
        let ahead = (b.yaw, DOOR_PLAY_M);
        if !self.is_british_post(b) {
            return ahead;
        }
        let Some(p) = self.players.get(b.owner as usize) else {
            return ahead;
        };
        let front = self.base_front(b.owner);
        let side = (b.x - p.hq_x) * front.pcos() - (b.z - p.hq_z) * front.psin();
        // Straight across from the Platoon Post; from the Company Post past the corner of the
        // headquarters, which stands beside its door.
        let (turn, play) = match b.kind {
            BuildingKind::Barracks => (std::f32::consts::FRAC_PI_2, DOOR_PLAY_M),
            _ => (std::f32::consts::FRAC_PI_3, 0.0),
        };
        (wrap_angle(front - side.signum() * turn), play)
    }
}
