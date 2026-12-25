//! Off-map guns that watch an area (BUG-681): Anti-Tank Overwatch, Zeroing Artillery, Sector
//! Artillery, Perimeter Overwatch and Close the Pocket.
//!
//! Retail wraps their `off_map_artillery` action in an `overwatch_action`: for `duration` it
//! looks over an area, a circle round the click or a territory sector, for an enemy its
//! player sees. While there is one a salvo goes out at **that unit**, then the next after
//! `interval`, each wait `interval_multiplier` times the last down to `interval_min`; with
//! nothing seen for `interval_reset_delay` the wait is whole again. Nothing is seen, nothing
//! is fired. The sim used to drop every salvo blindly round the clicked point.
//!
//! With several units in the area the guns take the one they have fired at least, so fire
//! goes round all of them.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::indirect::retail_barrages::{RetailBarrage, RetailSalvoGroup};
use crate::{FieldDefenseKind, PlayerId, SIM_DT, SimWorld, SquadId, TeamId, dist_sq};

/// What ground an `overwatch_action` looks over.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum WatchedGround {
    /// `area_type "circle"` round the click (radius, m).
    Circle(f32),
    /// `area_type "sector"`: the clicked territory sector.
    Sector,
    /// Every sector of the player's own side (`filter_action` over allied strategic nodes).
    OwnSectors,
    /// Every enemy sector cut off from its base (`required_not/required_in_territory`).
    CutOffSectors,
    /// Every enemy sector next to one of the player's (`is_frontline_sector`).
    FrontlineSectors,
}

/// Targets `target_info` names.
pub const WATCH_INFANTRY: u8 = 1;
pub const WATCH_VEHICLES: u8 = 2;
pub const WATCH_BUILDINGS: u8 = 4;
const WATCH_ALL: u8 = WATCH_INFANTRY | WATCH_VEHICLES | WATCH_BUILDINGS;

/// One retail `overwatch_action` round an `off_map_artillery` of [`RetailBarrage`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct OverwatchRow {
    /// Stem of the ability file.
    pub ability: &'static str,
    /// Which of the barrage's groups it wraps.
    pub group: usize,
    pub ground: WatchedGround,
    pub targets: u8,
    pub interval_min: f32,
    pub interval_multiplier: f32,
    pub interval_reset_delay: f32,
    /// Seconds of the group's prep delay that lie inside the action: the wait from each
    /// trigger to its shells (the Stuka bomb's 8 s of warning).
    pub trigger_delay: f32,
}

#[allow(clippy::too_many_arguments)]
const fn row(
    ability: &'static str,
    group: usize,
    ground: WatchedGround,
    targets: u8,
    interval_min: f32,
    interval_multiplier: f32,
    interval_reset_delay: f32,
    trigger_delay: f32,
) -> OverwatchRow {
    OverwatchRow {
        ability,
        group,
        ground,
        targets,
        interval_min,
        interval_multiplier,
        interval_reset_delay,
        trigger_delay,
    }
}

use WatchedGround::{Circle, CutOffSectors, FrontlineSectors, OwnSectors, Sector};

/// Every overwatch strike a multiplayer commander brings, from
/// `ability_bag/action_list/**/overwatch_action`. Interval and duration are the group's
/// [`RetailSalvoGroup::repeat`].
#[rustfmt::skip]
pub const RETAIL_OVERWATCH: &[OverwatchRow] = &[
    row("anti_tank_overwatch", 0, Circle(50.0), WATCH_VEHICLES, 0.5, 0.85, 2.0, 0.0),
    row("zeroing_artillery", 0, Circle(30.0), WATCH_ALL, 0.5, 0.85, 2.0, 0.0),
    row("sector_artillery", 0, Sector, WATCH_ALL, 1.0, 0.85, 8.0, 0.0),
    row("super_overwatch_test", 0, OwnSectors, WATCH_ALL, 8.0, 0.85, 1.0, 0.0),
    row("super_overwatch_test", 1, OwnSectors, WATCH_ALL, 16.0, 1.0, 1.0, 0.0),
    row("crush_the_pocket", 0, CutOffSectors, WATCH_ALL, 5.0, 1.0, 8.0, 0.0),
    row("crush_the_pocket", 1, CutOffSectors, WATCH_ALL, 5.0, 1.0, 8.0, 0.0),
    row("crush_the_pocket", 2, CutOffSectors, WATCH_ALL, 16.0, 1.0, 8.0, 8.0),
    row("crush_the_pocket", 3, FrontlineSectors, WATCH_ALL, 10.0, 1.0, 8.0, 0.0),
];

/// The overwatch action round group `group` of ability `ability`.
pub fn retail_overwatch(ability: &str, group: usize) -> Option<&'static OverwatchRow> {
    RETAIL_OVERWATCH
        .iter()
        .find(|r| r.group == group && r.ability == ability)
}

/// Radius (m) that stands in for a sector on a map without territory.
const SECTOR_STAND_IN_M: f32 = 30.0;

/// Guns watching a piece of ground.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OverwatchZone {
    pub player: PlayerId,
    pub team: TeamId,
    pub name: String,
    pub x: f32,
    pub z: f32,
    pub ground: WatchedGround,
    /// The sector it watches, for every kind of ground but a circle.
    pub sector: Option<u8>,
    targets: u8,
    /// Seconds before the guns are ready.
    pub ready_in: f32,
    /// Seconds they still watch once ready.
    pub left: f32,
    /// Seconds to the next salvo.
    next_in: f32,
    /// The wait after the next salvo, shrinking while targets last.
    wait: f32,
    interval: f32,
    interval_min: f32,
    interval_multiplier: f32,
    reset_delay: f32,
    /// Seconds without a target.
    idle: f32,
    salvo: RetailSalvoGroup,
    /// Salvos fired at each unit, so that fire goes round.
    fired_at: BTreeMap<SquadId, u32>,
}

impl OverwatchZone {
    /// Radius (m) of the circle it watches; `None` for a territory sector.
    pub fn radius(&self) -> Option<f32> {
        match self.ground {
            Circle(r) => Some(r),
            _ if self.sector.is_none() => Some(SECTOR_STAND_IN_M),
            _ => None,
        }
    }
}

impl SimWorld {
    /// Post the guns of group `group` of `live` over the ground its `overwatch_action` names,
    /// `duration` stretching the watch. `false`: the group is no overwatch strike.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn post_overwatch(
        &mut self,
        player: PlayerId,
        team: TeamId,
        name: &str,
        live: &RetailBarrage,
        group: usize,
        (x, z): (f32, f32),
        duration: f32,
    ) -> bool {
        let Some(row) = retail_overwatch(&live.ability, group) else {
            return false;
        };
        let Some(g) = live.groups.get(group) else {
            return false;
        };
        let Some((interval, watch)) = g.repeat else {
            return false;
        };
        let sectors: Vec<Option<u8>> = match row.ground {
            Circle(_) => vec![None],
            Sector => vec![self.sector_at(x, z).filter(|s| *s != 0)],
            // Sectors change hands under the guns, so every one of the map is posted and
            // asked each time whether it counts.
            _ if self.map.territory.is_some() => {
                let ids: std::collections::BTreeSet<u8> = self
                    .points
                    .iter()
                    .map(|p| p.sector_id)
                    .chain(self.sector_adj.keys().copied())
                    .filter(|s| *s != 0)
                    .collect();
                ids.into_iter().map(Some).collect()
            }
            _ => vec![None],
        };
        let mut salvo = g.clone();
        salvo.repeat = None;
        salvo.prep_delay_secs = row.trigger_delay;
        for sector in sectors {
            self.overwatch_zones.push(OverwatchZone {
                player,
                team,
                name: name.to_string(),
                x,
                z,
                ground: row.ground,
                sector,
                targets: row.targets,
                ready_in: (g.prep_delay_secs - row.trigger_delay).max(0.0),
                left: watch * duration,
                next_in: 0.0,
                wait: interval,
                interval,
                interval_min: row.interval_min.min(interval),
                interval_multiplier: row.interval_multiplier,
                reset_delay: row.interval_reset_delay,
                idle: 0.0,
                salvo: salvo.clone(),
                fired_at: BTreeMap::new(),
            });
        }
        true
    }

    /// Whether the ground of `zone` counts for it now.
    fn overwatch_ground_open(&self, zone: &OverwatchZone) -> bool {
        let Some(sector) = zone.sector else {
            return true;
        };
        let owner = self.sector_owner(sector);
        let foe = 1 - zone.team;
        match zone.ground {
            Circle(_) | Sector => true,
            OwnSectors => owner == Some(zone.team),
            CutOffSectors => owner == Some(foe) && !self.is_sector_supplied(foe, sector),
            FrontlineSectors => {
                owner == Some(foe)
                    && self.sector_adj.get(&sector).is_some_and(|next| {
                        next.iter()
                            .any(|&n| self.sector_owner(n) == Some(zone.team))
                    })
            }
        }
    }

    fn overwatch_covers(&self, zone: &OverwatchZone, x: f32, z: f32) -> bool {
        match zone.radius() {
            Some(r) => dist_sq(x, z, zone.x, zone.z) <= r * r,
            None => self.sector_at(x, z) == zone.sector,
        }
    }

    /// Whom the guns of `zone` fire at now: among the enemies its side sees on its ground the
    /// one fired at least so far, else a bunker there. `(unit, where)`.
    pub(crate) fn overwatch_target(
        &self,
        zone: &OverwatchZone,
    ) -> Option<(Option<SquadId>, (f32, f32))> {
        if !self.overwatch_ground_open(zone) {
            return None;
        }
        let unit = self
            .squads
            .values()
            .filter(|s| s.team != zone.team && s.models > 0 && s.boarded_in.is_none())
            .filter(|s| {
                let class = if s.role.is_vehicle() {
                    WATCH_VEHICLES
                } else {
                    WATCH_INFANTRY
                };
                zone.targets & class != 0
            })
            .filter(|s| self.overwatch_covers(zone, s.x, s.z))
            .filter(|s| self.is_squad_visible_to_team(s.id, zone.team))
            .min_by_key(|s| (zone.fired_at.get(&s.id).copied().unwrap_or(0), s.id));
        if let Some(s) = unit {
            return Some((Some(s.id), (s.x, s.z)));
        }
        if zone.targets & WATCH_BUILDINGS == 0 {
            return None;
        }
        self.field_defenses
            .iter()
            .filter(|d| {
                use FieldDefenseKind as K;
                let stands = [
                    K::Bunker,
                    K::MortarPit,
                    K::Pak43,
                    K::Bofors,
                    K::SeventeenPounder,
                ];
                d.team != zone.team && !d.destroyed && stands.contains(&d.kind)
            })
            .filter(|d| self.overwatch_covers(zone, d.x, d.z))
            .find(|d| self.is_field_defense_visible_to_team(zone.team, d))
            .map(|d| (None, (d.x, d.z)))
    }

    /// Every posted gun looks for a target and fires when its wait is over.
    pub(crate) fn step_overwatch_zones(&mut self) {
        if self.overwatch_zones.is_empty() {
            return;
        }
        let mut zones = std::mem::take(&mut self.overwatch_zones);
        for zone in &mut zones {
            if zone.ready_in > 0.0 {
                zone.ready_in -= SIM_DT;
                continue;
            }
            zone.left -= SIM_DT;
            zone.next_in = (zone.next_in - SIM_DT).max(0.0);
            let Some((unit, at)) = self.overwatch_target(zone) else {
                zone.idle += SIM_DT;
                if zone.idle >= zone.reset_delay {
                    zone.wait = zone.interval;
                }
                continue;
            };
            zone.idle = 0.0;
            if zone.next_in > 0.0 {
                continue;
            }
            zone.next_in = zone.wait;
            zone.wait = (zone.wait * zone.interval_multiplier).max(zone.interval_min);
            if let Some(id) = unit {
                *zone.fired_at.entry(id).or_default() += 1;
            }
            let once = RetailBarrage {
                groups: vec![zone.salvo.clone()],
                ..Default::default()
            };
            self.m48_fire_barrage_groups(
                zone.player,
                zone.team,
                &zone.name,
                &once,
                at.0,
                at.1,
                1.0,
                false,
                0,
            );
        }
        zones.retain(|zone| zone.left > 0.0);
        // Nothing posts guns while they fire; a later order in the tick would.
        zones.append(&mut self.overwatch_zones);
        self.overwatch_zones = zones;
    }

    pub(crate) fn hash_overwatch(&self, h: &mut u64) {
        use crate::match_play::queued_orders::mix_u64;
        for zone in &self.overwatch_zones {
            mix_u64(h, u64::from(zone.player) ^ 0x6810_0000);
            mix_u64(h, u64::from(zone.sector.unwrap_or(0)));
            mix_u64(
                h,
                u64::from(zone.left.to_bits()) ^ u64::from(zone.next_in.to_bits()) << 32,
            );
            mix_u64(h, u64::from(zone.fired_at.values().sum::<u32>()));
        }
    }
}
