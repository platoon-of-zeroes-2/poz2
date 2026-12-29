//! What the AI sees of armour and artillery strikes.
//!
//! * **A barrage nobody has heard yet.** A gun or rocket launcher that is still turning,
//!   raising its rails or laying gives nothing away: its target is a danger to the AI only
//!   from the first round that leaves it, as it is to a player who hears the Walking Stuka
//!   howl. The AI used to walk off the spot the moment the order was given. Off-map strikes
//!   keep announcing themselves, with their flares and smoke, from the call.
//!
//! Retail numbers come from `AttribArchive.sga`, patch 4.0.24336.0.

use std::collections::BTreeMap;

use crate::{SimWorld, Squad};
use crate::construction::emplacement_abilities::RoundKind;

// ---- BUG-246 / BUG-241: what the AI sees of armour and artillery --------------------------

/// A squad whose weapons reach this near-range penetration can hurt a tank: a Panzerschreck,
/// bazooka, PIAT or PTRS (an MG42's 2-3 or a rifle's 1 cannot).
pub const ANTI_TANK_PEN_MIN: f32 = 50.0;
/// Seen enemy artillery zones never shrink below this radius (m).
pub const ARTILLERY_ZONE_MIN_RADIUS_M: f32 = 8.0;
/// Off-map shells landing this near the first shell of a group count as one strike (m).
const ARTILLERY_CLUSTER_M: f32 = 30.0;

/// Whether an enemy of `role` is a tank: a cannon on tracks that bare infantry cannot hurt.
pub fn is_tank_role(role: crate::SquadRole) -> bool {
    matches!(
        role,
        crate::SquadRole::AssaultGun
            | crate::SquadRole::LightTank
            | crate::SquadRole::TankDestroyer
    )
}

/// Whether `sq` can hurt armour on its own: an AT gun or armed vehicle, or a squad
/// carrying a launcher or AT rifle ([`ANTI_TANK_PEN_MIN`]).
pub fn squad_is_anti_tank(sq: &Squad) -> bool {
    use crate::SquadRole as R;
    matches!(
        sq.role,
        R::AtGun | R::AssaultGun | R::LightTank | R::TankDestroyer
    ) || sq.max_penetration() >= ANTI_TANK_PEN_MIN
}

/// An enemy artillery strike the observer's team can see land: shells will fall
/// inside `radius` of `(x, z)` for about `secs_left` more seconds (BUG-241).
#[derive(Debug, Clone, Copy, PartialEq, Default, serde::Serialize, serde::Deserialize)]
pub struct ArtilleryZone {
    pub x: f32,
    pub z: f32,
    pub radius: f32,
    pub secs_left: f32,
    /// Fired by guns on the map, which mark no target: seconds until the first of the rounds
    /// in the air bursts. Until then there is nothing but the sound of them.
    #[serde(default)]
    pub unmarked: Option<f32>,
}

impl ArtilleryZone {
    /// Whether `(x, z)` lies within `margin` of the zone.
    pub fn covers(&self, x: f32, z: f32, margin: f32) -> bool {
        crate::dist_sq(x, z, self.x, self.z) <= (self.radius + margin).powi(2)
    }
}

/// Milestone 66 observation fields ([`crate::PlayerObservation::m66`]).
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct M66Observation {
    /// Own squads that can hurt armour ([`squad_is_anti_tank`]).
    #[serde(default)]
    pub anti_tank: Vec<crate::SquadId>,
    /// Enemy artillery strikes in the team's sight: off-map barrages (commander calls and
    /// kit off-map calls), on-map kit barrages, rocket artillery salvos, emplacement
    /// barrages and strafing runs.
    #[serde(default)]
    pub artillery: Vec<ArtilleryZone>,
}

impl SimWorld {
    /// The [`M66Observation`] of `player_id`.
    pub(crate) fn m66_observation(&self, player_id: crate::PlayerId) -> M66Observation {
        let Some(player) = self.players.get(player_id as usize) else {
            return M66Observation::default();
        };
        let team = player.team;
        let anti_tank = self
            .squads
            .values()
            .filter(|s| s.owner == player_id && s.models > 0 && squad_is_anti_tank(s))
            .map(|s| s.id)
            .collect();
        M66Observation {
            anti_tank,
            artillery: self.seen_artillery_zones(team),
        }
    }

    /// Enemy artillery zones `team` can see ([`ArtilleryZone`]).
    pub fn seen_artillery_zones(&self, team: crate::TeamId) -> Vec<ArtilleryZone> {
        let seen = |x: f32, z: f32| self.is_point_visible_to_team(team, x, z);
        let mut zones: Vec<ArtilleryZone> = Vec::new();
        let first_burst = |squad: crate::SquadId| {
            (self.grenades.iter())
                .filter(|g| g.source_squad == Some(squad) && g.fuse_remaining > 0.0)
                .map(|g| g.fuse_remaining)
                .min_by(f32::total_cmp)
                .unwrap_or(0.0)
        };

        // Off-map shells (commander barrages and kit off-map calls): no firing squad.
        // Grouped by caller and call name, then by distance to the group's first shell.
        struct Cluster<'a> {
            key: (crate::PlayerId, &'a str),
            first: (f32, f32),
            shells: Vec<(f32, f32, f32, f32)>,
        }
        let mut clusters: Vec<Cluster> = Vec::new();
        for g in self.grenades.iter().filter(|g| {
            g.owner_team != team
                && g.source_mortar
                && g.source_squad.is_none()
                && g.fuse_remaining > 0.0
        }) {
            let key = (g.source_player, g.source_name.as_str());
            let shell = (
                g.target_x,
                g.target_z,
                g.payload.blast().0,
                g.fuse_remaining,
            );
            match clusters.iter_mut().find(|c| {
                c.key == key
                    && crate::dist_sq(c.first.0, c.first.1, g.target_x, g.target_z)
                        <= ARTILLERY_CLUSTER_M.powi(2)
            }) {
                Some(c) => c.shells.push(shell),
                None => clusters.push(Cluster {
                    key,
                    first: (g.target_x, g.target_z),
                    shells: vec![shell],
                }),
            }
        }
        for c in &clusters {
            if !c.shells.iter().any(|s| seen(s.0, s.1)) {
                continue;
            }
            zones.push(zone_of(&c.shells));
        }

        // On-map kit barrages (mortar and howitzer barrage abilities).
        for b in self
            .m23
            .barrages
            .iter()
            .filter(|b| b.team != team && b.shells_remaining > 0)
            // Nothing is in the air yet.
            .filter(|b| b.shells_remaining < b.shells_total)
        {
            let secs = b.next_shell_secs.max(0.0)
                + b.interval_secs * (b.shells_remaining.saturating_sub(1)) as f32;
            if let Some(mut z) = line_zone(b.target, b.creep_end, b.radius + b.scatter, secs + 2.0)
                && (seen(b.target.0, b.target.1) || b.creep_end.is_some_and(|e| seen(e.0, e.1)))
            {
                z.unmarked = Some(first_burst(b.squad_id));
                zones.push(z);
            }
        }

        // Rocket artillery salvos.
        for sq in self
            .squads
            .values()
            .filter(|s| s.team != team && s.models > 0)
        {
            let Some(b) = sq.active_barrage.as_ref() else {
                continue;
            };
            if b.rockets_remaining == 0 || b.rockets_remaining >= b.rockets_total {
                continue;
            }
            let secs = b.windup_remaining.max(0.0)
                + b.next_rocket_secs.max(0.0)
                + b.interval_secs * (b.rockets_remaining.saturating_sub(1)) as f32;
            let target = (b.target_x, b.target_z);
            if let Some(mut z) = line_zone(target, b.creep_end, b.radius + b.scatter, secs + 2.0)
                && (seen(target.0, target.1) || b.creep_end.is_some_and(|e| seen(e.0, e.1)))
            {
                z.unmarked = Some(first_burst(sq.id));
                zones.push(z);
            }
        }

        // Emplacement barrages (BUG-239): high-explosive and suppressive rounds, per gun.
        let mut by_gun: BTreeMap<u32, Vec<(f32, f32, f32, f32)>> = BTreeMap::new();
        let mut heard: BTreeMap<u32, f32> = BTreeMap::new();
        for r in self.m66.rounds.iter().filter(|r| r.team != team) {
            let harmless = matches!(r.kind, RoundKind::MortarSmoke | RoundKind::MortarAutoHe);
            let Some(blast) = r
                .kind
                .weapon()
                .filter(|_| !harmless)
                .and_then(|w| self.indirect_shell(w))
                .map(|s| s.aoe_radius)
            else {
                continue;
            };
            // In the air: what is left of its delay is all flight.
            if r.delay_secs <= r.flight_secs {
                let first = heard.entry(r.defense_id).or_insert(r.delay_secs);
                *first = first.min(r.delay_secs);
            }
            by_gun
                .entry(r.defense_id)
                .or_default()
                .push((r.x, r.z, blast, r.delay_secs));
        }
        for (gun, shells) in &by_gun {
            if let Some(&first) = heard.get(gun)
                && shells.iter().any(|s| seen(s.0, s.1))
            {
                zones.push(ArtilleryZone {
                    unmarked: Some(first.max(0.0)),
                    ..zone_of(shells)
                });
            }
        }

        // Milestone 85 (BUG-517): the red signal smoke of a British base barrage stands on
        // its target from the call to the last shell. No one read it.
        for s in &self.m84.signal_smokes {
            let hostile = self
                .players
                .get(s.owner as usize)
                .is_some_and(|p| p.team != team);
            if hostile && seen(s.x, s.z) {
                zones.push(ArtilleryZone {
                    x: s.x,
                    z: s.z,
                    radius: crate::indirect::base_artillery::SIGNAL_SMOKE_ZONE_M,
                    secs_left: s.secs_left,
                    unmarked: None,
                });
            }
        }

        // Strafing runs and bombing corridors (BUG-096): a row of discs along the corridor.
        for s in self
            .m55
            .strikes
            .iter()
            .filter(|s| s.team != team && s.elapsed_secs < s.last_impact_secs)
        {
            let (a, b) = (s.corridor_start(), s.corridor_end());
            if !(seen(a.0, a.1) || seen(b.0, b.1) || seen(s.x, s.z)) {
                continue;
            }
            let len = crate::dist_sq(a.0, a.1, b.0, b.1).sqrt();
            let hw = s.corridor_half_width_m.max(1.0);
            let n = ((len / (2.0 * hw)).ceil() as usize).clamp(1, 8);
            let radius = (len / (2.0 * n as f32)).max(hw) * 1.1;
            let secs = s.last_impact_secs - s.elapsed_secs;
            for i in 0..n {
                let t = (i as f32 + 0.5) / n as f32;
                zones.push(ArtilleryZone {
                    x: a.0 + (b.0 - a.0) * t,
                    z: a.1 + (b.1 - a.1) * t,
                    radius: radius.max(ARTILLERY_ZONE_MIN_RADIUS_M),
                    secs_left: secs,
                    unmarked: None,
                });
            }
        }
        zones
    }
}

/// The disc around a group of shells `(x, z, blast radius, secs left)`.
fn zone_of(shells: &[(f32, f32, f32, f32)]) -> ArtilleryZone {
    let n = shells.len().max(1) as f32;
    let cx = shells.iter().map(|s| s.0).sum::<f32>() / n;
    let cz = shells.iter().map(|s| s.1).sum::<f32>() / n;
    let radius = shells
        .iter()
        .map(|s| crate::dist_sq(cx, cz, s.0, s.1).sqrt() + s.2)
        .fold(0.0f32, f32::max);
    let secs_left = shells.iter().map(|s| s.3).fold(0.0f32, f32::max);
    ArtilleryZone {
        x: cx,
        z: cz,
        radius: radius.max(ARTILLERY_ZONE_MIN_RADIUS_M),
        secs_left,
        unmarked: None,
    }
}

/// The disc over a barrage aimed at `target`, walking to `creep_end` when it creeps.
fn line_zone(
    target: (f32, f32),
    creep_end: Option<(f32, f32)>,
    spread: f32,
    secs_left: f32,
) -> Option<ArtilleryZone> {
    let (x, z, half) = match creep_end {
        Some(e) => {
            let half = crate::dist_sq(target.0, target.1, e.0, e.1).sqrt() / 2.0;
            ((target.0 + e.0) / 2.0, (target.1 + e.1) / 2.0, half)
        }
        None => (target.0, target.1, 0.0),
    };
    (x.is_finite() && z.is_finite()).then_some(ArtilleryZone {
        x,
        z,
        radius: (half + spread).max(ARTILLERY_ZONE_MIN_RADIUS_M),
        secs_left,
        unmarked: None,
    })
}
