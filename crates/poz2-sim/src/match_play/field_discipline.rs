//! Read-only probe of how an army stands in the field: squads bunched up in their base,
//! machine guns out in front with nobody before them, and who looks before the army goes in.
//!
//! [`DisciplineProbe`] looks at the world once a second and never writes to it; the bench
//! `examples/ai_discipline.rs` plays whole matches with it.

use std::collections::{BTreeMap, BTreeSet};

use crate::doctrine::DoctrineKind;
use crate::{
    OrderKind, PlayerId, SIM_TICK_HZ, SimCommand, SimWorld, Squad, SquadId, SquadRole, dist_sq,
};

/// Within this far (m) of its headquarters a squad is at home.
const HOME_M: f32 = 45.0;
/// Squads this near (m) to each other stand in one bunch.
const BUNCH_M: f32 = 15.0;
/// So many squads make a bunch.
const BUNCH: usize = 3;
/// A squad that moved less than this (m) in a second stands.
const STANDS_M: f32 = 1.5;
/// A healthy squad that stood at home for longer than this (s) lingered there.
const LINGERS_SECS: u32 = 10;
/// A machine gun has a screen when somebody who can fight stands this near (m) ...
const SCREEN_M: f32 = 35.0;
/// ... and is not further from the enemy than the gun by more than this (m).
const SCREEN_BEHIND_M: f32 = 6.0;
/// The share of the way to the enemy's headquarters from which on the ground is contested.
const CONTESTED: f32 = 0.33;
/// The outer third of the field on either side of the line between the headquarters is a flank.
const FLANK: f32 = 0.33;
const LANES_FROM_SECS: u64 = 120;
/// A gun walking on alone for so many seconds is one push without a screen.
const PUSH_SECS: u32 = 3;

/// Who saw an enemy machine gun or anti-tank gun first ([`Discipline::spotted`]).
pub const SPOTTERS: [&str; 6] = [
    "engineers",
    "recon",
    "line",
    "weapon crew",
    "vehicle",
    "from above",
];

/// Why a squad on foot stands at home ([`Discipline::at_home`]).
pub const AT_HOME: [&str; 5] = ["short of men", "wounded", "at work", "crew", "fit"];

/// What one player did in one match; add them up with [`Self::add`].
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Discipline {
    pub seats: u32,
    /// Squad-seconds of infantry fit to fight, those spent standing about at home, and those
    /// in a bunch of three and more there.
    pub fit_secs: u64,
    pub home_secs: u64,
    pub bunch_secs: u64,
    /// Seconds with a bunch of three and more squads on foot standing at home, fit or not.
    pub crowded_secs: u64,
    /// The longest such spell (s), and when it ended (s).
    pub longest_crowd: u32,
    pub crowd_ended: u32,
    /// Squad-seconds of every squad on foot, crews too, and those spent standing at home by
    /// [`AT_HOME`].
    pub foot_secs: u64,
    pub at_home: [u64; AT_HOME.len()],
    /// Times a fit squad stood at home for more than ten seconds on end, and the longest.
    pub lingers: u32,
    pub longest: u32,
    /// Squad-seconds in the field, and those with two and more own squads on top.
    pub field_secs: u64,
    pub field_bunch_secs: u64,
    /// Squad-seconds of machine guns on contested ground outside houses, and those with
    /// nobody before them.
    pub gun_secs: u64,
    pub gun_alone_secs: u64,
    /// Walks of a machine gun toward the enemy on contested ground with no screen.
    pub gun_pushes: u32,
    pub guns_built: u32,
    pub guns_lost: u32,
    pub guns_ran: u32,
    /// Orders carried out: recon planes, flares, smoke, Anti-Tank Overwatch, all other cards that
    /// cost munitions.
    pub recon_planes: u32,
    pub flares: u32,
    pub overwatch: u32,
    pub other_cards: u32,
    /// Enemy machine guns and anti-tank guns seen for the first time, by [`SPOTTERS`].
    pub spotted: [u32; SPOTTERS.len()],
    /// Times the forward retreat point was switched.
    pub retreat_switches: u32,
    /// Seconds after the first two minutes, and in how many of them the team had somebody who
    /// can fight on contested ground on the left, in the middle and on the right.
    pub lane_secs: u64,
    pub lanes_held: [u64; 3],
    /// Squads fielded, by the army and the squad's own name.
    pub fielded: BTreeMap<(&'static str, String), u32>,
}

impl Discipline {
    pub fn add(&mut self, o: &Self) {
        self.seats += o.seats;
        self.fit_secs += o.fit_secs;
        self.home_secs += o.home_secs;
        self.bunch_secs += o.bunch_secs;
        self.crowded_secs += o.crowded_secs;
        if o.longest_crowd > self.longest_crowd {
            self.longest_crowd = o.longest_crowd;
            self.crowd_ended = o.crowd_ended;
        }
        self.foot_secs += o.foot_secs;
        for (n, m) in self.at_home.iter_mut().zip(o.at_home) {
            *n += m;
        }
        self.lingers += o.lingers;
        self.longest = self.longest.max(o.longest);
        self.field_secs += o.field_secs;
        self.field_bunch_secs += o.field_bunch_secs;
        self.gun_secs += o.gun_secs;
        self.gun_alone_secs += o.gun_alone_secs;
        self.gun_pushes += o.gun_pushes;
        self.guns_built += o.guns_built;
        self.guns_lost += o.guns_lost;
        self.guns_ran += o.guns_ran;
        self.recon_planes += o.recon_planes;
        self.flares += o.flares;
        self.overwatch += o.overwatch;
        self.other_cards += o.other_cards;
        for (n, m) in self.spotted.iter_mut().zip(o.spotted) {
            *n += m;
        }
        self.retreat_switches += o.retreat_switches;
        self.lane_secs += o.lane_secs;
        for (n, m) in self.lanes_held.iter_mut().zip(o.lanes_held) {
            *n += m;
        }
        for (k, n) in &o.fielded {
            *self.fielded.entry(k.clone()).or_default() += n;
        }
    }

    /// `(name, value a player and match, or a share in per cent)`.
    pub fn rows(&self) -> Vec<(String, f64)> {
        let seats = f64::from(self.seats.max(1));
        let each = |n: u32| f64::from(n) / seats;
        let share = |n: u64, of: u64| 100.0 * n as f64 / of.max(1) as f64;
        let mut out = vec![
            (
                "fit infantry idle at home, %".into(),
                share(self.home_secs, self.fit_secs),
            ),
            (
                "fit infantry bunched at home, %".into(),
                share(self.bunch_secs, self.fit_secs),
            ),
            (
                "seconds with a bunch at home".into(),
                self.crowded_secs as f64 / seats,
            ),
            (
                "longest spell of a bunch at home (s)".into(),
                f64::from(self.longest_crowd),
            ),
            ("fit squads lingering > 10 s".into(), each(self.lingers)),
            ("longest linger (s)".into(), f64::from(self.longest)),
            (
                "bunched in the field, %".into(),
                share(self.field_bunch_secs, self.field_secs),
            ),
            (
                "HMG with no screen, %".into(),
                share(self.gun_alone_secs, self.gun_secs),
            ),
            ("HMG out front (s)".into(), self.gun_secs as f64 / seats),
            ("HMG pushes with no screen".into(), each(self.gun_pushes)),
            ("HMGs fielded".into(), each(self.guns_built)),
            ("HMGs lost".into(), each(self.guns_lost)),
            ("HMG retreats".into(), each(self.guns_ran)),
            ("recon planes".into(), each(self.recon_planes)),
            ("flares".into(), each(self.flares)),
            ("Anti-Tank Overwatch".into(), each(self.overwatch)),
            ("other cards for munitions".into(), each(self.other_cards)),
            (
                "forward retreat switched".into(),
                each(self.retreat_switches),
            ),
        ];
        let [left, middle, right] = self.lanes_held;
        out.push((
            "both flanks covered, % of the time each".into(),
            share(left + right, 2 * self.lane_secs),
        ));
        out.push((
            "middle covered, % of the time".into(),
            share(middle, self.lane_secs),
        ));
        for (name, n) in AT_HOME.iter().zip(self.at_home) {
            out.push((
                format!("squads on foot at home: {name}, %"),
                share(n, self.foot_secs),
            ));
        }
        let all: u32 = self.spotted.iter().sum();
        for (name, n) in SPOTTERS.iter().zip(self.spotted) {
            out.push((
                format!("enemy guns first seen by {name}, %"),
                share(u64::from(n), u64::from(all)),
            ));
        }
        out
    }
}

#[derive(Debug, Clone, Copy, Default)]
struct Track {
    owner: PlayerId,
    gun: bool,
    at: (f32, f32),
    running: bool,
    home_for: u32,
    alone_for: u32,
}

/// Follows every player's squads ([module docs](self)).
#[derive(Debug, Clone, Default)]
pub struct DisciplineProbe {
    pub players: Vec<Discipline>,
    tracks: BTreeMap<SquadId, Track>,
    /// Since when (s) each player has a bunch at home.
    crowded: BTreeMap<PlayerId, u32>,
    /// `(team, squad)`: the guns a team has seen.
    known: BTreeSet<(u8, SquadId)>,
}

/// Whether `s` can stand before a machine gun.
fn screens(s: &Squad) -> bool {
    s.models > 0
        && !s.retreating
        && s.boarded_in.is_none()
        && !matches!(
            s.role,
            SquadRole::MachineGun
                | SquadRole::Mortar
                | SquadRole::AtGun
                | SquadRole::Sniper
                | SquadRole::RocketArtillery
        )
}

fn sbps_is_recon(s: &Squad) -> bool {
    [
        "pathfinder",
        "kubelwagen",
        "jaeger_light",
        "sniper",
        "scout_car",
        "dodge",
    ]
    .iter()
    .any(|w| s.retail_squad.contains(w))
}

impl DisciplineProbe {
    pub fn new(world: &SimWorld) -> Self {
        Self {
            players: vec![
                Discipline {
                    seats: 1,
                    ..Default::default()
                };
                world.players.len()
            ],
            ..Default::default()
        }
    }

    /// Note an order of `player` that took `munitions` out of its bank. Call it after the
    /// order was applied.
    pub fn note_order(
        &mut self,
        world: &SimWorld,
        player: PlayerId,
        cmd: &SimCommand,
        munitions: f32,
    ) {
        let Some(c) = self.players.get_mut(player as usize) else {
            return;
        };
        match cmd {
            SimCommand::SetForwardRetreat { .. } => c.retreat_switches += 1,
            // A mortar's flare is paid for when it leaves the tube.
            SimCommand::ActivateSquadAbility {
                squad_id,
                ability_stem,
                ..
            } if (munitions > 0.0 || world.is_squad_barraging(*squad_id))
                && ability_stem.contains("flare")
                && !ability_stem.contains("trap")
                && !ability_stem.contains("trip") =>
            {
                c.flares += 1;
            }
            SimCommand::UseRetailCommanderAbility { slot, .. }
            | SimCommand::CallOffMapDirectional { slot, .. }
                if munitions > 0.0 =>
            {
                let card = world
                    .active_retail_commander(player)
                    .and_then(|r| r.doctrine().get(usize::from(*slot)).copied());
                match card {
                    Some(a) if a.play_kind() == DoctrineKind::Recon => c.recon_planes += 1,
                    Some(a) if a.key() == "anti_tank_overwatch" => c.overwatch += 1,
                    _ => c.other_cards += 1,
                }
            }
            _ => {}
        }
    }

    /// Call it after every [`SimWorld::step`].
    pub fn on_tick(&mut self, world: &SimWorld) {
        self.watch_first_sight(world);
        if !world.tick.is_multiple_of(u64::from(SIM_TICK_HZ)) {
            return;
        }
        let gone: Vec<SquadId> = (self.tracks.keys().copied())
            .filter(|id| !world.squads.contains_key(id))
            .collect();
        for id in gone {
            let t = self.tracks.remove(&id).unwrap_or_default();
            if t.gun
                && !world.last_recrewed_donor_ids.contains(&id)
                && let Some(c) = self.players.get_mut(usize::from(t.owner))
            {
                c.guns_lost += 1;
            }
        }
        // Who stands at home, where, and whether he is fit to fight.
        let mut waiting: Vec<(PlayerId, (f32, f32), bool)> = Vec::new();
        for s in world.squads.values().filter(|s| s.models > 0) {
            let (Some(p), Some(c)) = (
                world.players.get(usize::from(s.owner)),
                self.players.get_mut(usize::from(s.owner)),
            ) else {
                continue;
            };
            let here = (s.x, s.z);
            let hq = (p.hq_x, p.hq_z);
            let gun = s.role == SquadRole::MachineGun;
            let fresh = !self.tracks.contains_key(&s.id);
            let t = self.tracks.entry(s.id).or_insert(Track {
                owner: s.owner,
                gun,
                at: here,
                ..Default::default()
            });
            if fresh && gun {
                c.guns_built += 1;
            }
            if fresh {
                *c.fielded
                    .entry((p.faction.code(), s.retail_squad.to_string()))
                    .or_default() += 1;
            }
            let was = std::mem::replace(&mut t.at, here);
            let stood = !fresh && gap(was, here) < STANDS_M;
            if s.retreating && !t.running && gun {
                c.guns_ran += 1;
            }
            t.running = s.retreating;
            let foe = world
                .players
                .iter()
                .filter(|o| o.team != p.team)
                .map(|o| gap((o.hq_x, o.hq_z), here))
                .fold(f32::MAX, f32::min);

            if !s.role.is_vehicle() && s.boarded_in.is_none() {
                c.foot_secs += 1;
                if !s.retreating && stood && s.garrisoned_in.is_none() && gap(here, hq) <= HOME_M {
                    let why = if s.models < s.max_models {
                        0
                    } else if s.hp_ratio() < 0.88 {
                        1
                    } else if !matches!(s.order, OrderKind::None | OrderKind::AttackMove { .. }) {
                        2
                    } else if s.role.is_team_weapon() {
                        3
                    } else {
                        4
                    };
                    c.at_home[why] += 1;
                    waiting.push((s.owner, here, why == 4));
                }
            }
            if matches!(
                s.role,
                SquadRole::LineInfantry | SquadRole::EliteInfantry | SquadRole::Pioneer
            ) && !s.retreating
                && s.boarded_in.is_none()
            {
                let fit = s.models == s.max_models && s.hp_ratio() >= 0.88;
                let works = !matches!(s.order, OrderKind::None | OrderKind::AttackMove { .. });
                let home = gap(here, hq) <= HOME_M;
                c.fit_secs += u64::from(fit);
                let idles = home && fit && stood && !works && s.garrisoned_in.is_none();
                if idles {
                    c.home_secs += 1;
                    t.home_for += 1;
                    c.longest = c.longest.max(t.home_for);
                    c.lingers += u32::from(t.home_for == LINGERS_SECS + 1);
                } else {
                    t.home_for = 0;
                }
                if !home {
                    c.field_secs += 1;
                    let near = world.squads.values().filter(|o| {
                        o.id != s.id
                            && o.owner == s.owner
                            && o.models > 0
                            && !o.retreating
                            && o.role.is_infantry()
                            && dist_sq(o.x, o.z, s.x, s.z) <= 12.0 * 12.0
                    });
                    c.field_bunch_secs += u64::from(near.count() + 1 >= BUNCH);
                }
            }

            let own = gap(here, hq);
            let contested = own / (own + foe).max(1.0) >= CONTESTED;
            if gun && !s.retreating && s.garrisoned_in.is_none() && contested {
                let alone = !world.squads.values().any(|o| {
                    o.team == s.team
                        && screens(o)
                        && dist_sq(o.x, o.z, s.x, s.z) <= SCREEN_M * SCREEN_M
                        && world
                            .players
                            .iter()
                            .filter(|q| q.team != p.team)
                            .map(|q| gap((q.hq_x, q.hq_z), (o.x, o.z)))
                            .fold(f32::MAX, f32::min)
                            <= foe + SCREEN_BEHIND_M
                });
                c.gun_secs += 1;
                c.gun_alone_secs += u64::from(alone);
                let was_from_foe = world
                    .players
                    .iter()
                    .filter(|q| q.team != p.team)
                    .map(|q| gap((q.hq_x, q.hq_z), was))
                    .fold(f32::MAX, f32::min);
                if alone && was_from_foe - foe >= 1.0 {
                    t.alone_for += 1;
                    c.gun_pushes += u32::from(t.alone_for == PUSH_SECS);
                } else if !stood || !alone {
                    t.alone_for = 0;
                }
            } else {
                t.alone_for = 0;
            }
        }
        self.watch_the_lanes(world);
        let mut crowded: BTreeSet<PlayerId> = BTreeSet::new();
        for (owner, at, fit) in &waiting {
            let bunch = waiting
                .iter()
                .filter(|(o, w, _)| o == owner && gap(*at, *w) <= BUNCH_M);
            if bunch.count() >= BUNCH {
                self.players[usize::from(*owner)].bunch_secs += u64::from(*fit);
                crowded.insert(*owner);
            }
        }
        self.crowded.retain(|p, _| crowded.contains(p));
        let now = (world.tick / u64::from(SIM_TICK_HZ)) as u32;
        for p in crowded {
            let since = *self.crowded.entry(p).or_insert(now);
            let c = &mut self.players[usize::from(p)];
            c.crowded_secs += 1;
            if now - since + 1 > c.longest_crowd {
                c.longest_crowd = now - since + 1;
                c.crowd_ended = now;
            }
        }
    }

    /// Which of the three lanes between the headquarters each team has somebody in.
    fn watch_the_lanes(&mut self, world: &SimWorld) {
        if world.tick < LANES_FROM_SECS * u64::from(SIM_TICK_HZ) {
            return;
        }
        for team in 0..2u8 {
            let mean = |own: bool| {
                let hqs = (world.players.iter()).filter(|p| (p.team == team) == own);
                let (n, x, z) = hqs.fold((0.0f32, 0.0, 0.0), |(n, x, z), p| {
                    (n + 1.0, x + p.hq_x, z + p.hq_z)
                });
                (x / n.max(1.0), z / n.max(1.0))
            };
            let (home, foe) = (mean(true), mean(false));
            let long = gap(home, foe).max(1.0);
            let on = ((foe.0 - home.0) / long, (foe.1 - home.1) / long);
            // The field is as wide as its points lie apart.
            let aside = |x: f32, z: f32| (x - home.0) * on.1 - (z - home.1) * on.0;
            let wide = (world.points.iter())
                .map(|p| aside(p.x, p.z).abs())
                .fold(1.0, f32::max);
            let mut held = [false; 3];
            for s in world.squads.values().filter(|s| {
                s.team == team && s.models > 0 && !s.retreating && s.boarded_in.is_none()
            }) {
                let along = (s.x - home.0) * on.0 + (s.z - home.1) * on.1;
                if along / long < CONTESTED {
                    continue;
                }
                let side = aside(s.x, s.z) / wide;
                let lane = if side < -FLANK {
                    0
                } else {
                    1 + usize::from(side > FLANK)
                };
                held[lane] = true;
            }
            for p in world.players.iter().filter(|p| p.team == team) {
                if let Some(c) = self.players.get_mut(usize::from(p.id)) {
                    c.lane_secs += 1;
                    for (n, h) in c.lanes_held.iter_mut().zip(held) {
                        *n += u64::from(h);
                    }
                }
            }
        }
    }

    /// Whose eyes an enemy machine gun or anti-tank gun came into first.
    fn watch_first_sight(&mut self, world: &SimWorld) {
        for g in world
            .squads
            .values()
            .filter(|s| s.models > 0 && matches!(s.role, SquadRole::MachineGun | SquadRole::AtGun))
        {
            let team = 1 - g.team.min(1);
            if self.known.contains(&(team, g.id)) || !world.is_squad_visible_to_team(g.id, team) {
                continue;
            }
            self.known.insert((team, g.id));
            let Some(s) = world
                .squads
                .values()
                .filter(|s| s.team == team && s.models > 0 && s.boarded_in.is_none())
                .min_by(|a, b| {
                    let over =
                        |s: &Squad| gap((s.x, s.z), (g.x, g.z)) - world.effective_sight_radius(s);
                    over(a).total_cmp(&over(b)).then(a.id.cmp(&b.id))
                })
            else {
                continue;
            };
            let sees = gap((s.x, s.z), (g.x, g.z)) <= world.effective_sight_radius(s) + 1.0;
            let who = match s.role {
                _ if !sees => 5,
                _ if sbps_is_recon(s) => 1,
                SquadRole::Pioneer => 0,
                SquadRole::LineInfantry | SquadRole::EliteInfantry => 2,
                r if r.is_team_weapon() => 3,
                SquadRole::Sniper => 1,
                _ => 4,
            };
            if let Some(c) = self.players.get_mut(usize::from(s.owner)) {
                c.spotted[who] += 1;
            }
        }
    }
}

fn gap(a: (f32, f32), b: (f32, f32)) -> f32 {
    dist_sq(a.0, a.1, b.0, b.1).sqrt()
}
