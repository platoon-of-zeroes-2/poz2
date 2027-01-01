//! Milestone 85: indirect fire on its retail blueprints. Every mortar, howitzer, rocket
//! rack, gun barrage and off-map call-in of the five armies fires the salvos, cadence,
//! scatter, flight and blast its `attrib/weapon` and `attrib/abilities` files author
//! (live `AttribArchive.sga`, patch 4.0.24336.0).
//!
//! * [`IndirectBook`] holds every fielded barrage and the shell of every weapon that fires
//!   one: read from the installed archive, else the embedded `retail_indirect.json`.
//! * [`FirePlan`] is one barrage under way: when each shell leaves and from which tube. The
//!   plan waits until the gun is set up and bears on the target (`facing_angle`, BUG-502).
//! * A shell in the air remembers its weapon ([`M85State::shells`]) and bursts with that
//!   weapon's own radius, falloff, penetration, friendly-fire bands, cover rows and
//!   suppression (BUG-503), whatever happened to the gun meanwhile.
//!
//! What the archive does not say is an assumption, named where it is used: that a rack
//! needs `elevation / tracking speed_vertical` to rise, that `distance_scatter_offset`
//! shortens the short side of the depth scatter, and that a creeping barrage's sections
//! take equal slices of its box from the click along the drag.

use poz2_map::portable_math::PortableMath;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::{Arc, Mutex, OnceLock};

use poz2_rgd::{RgdTable, RgdValue, rgd_key_hash};
use poz2_vfs::Vfs;
use serde::{Deserialize, Serialize};

use crate::match_play::queued_orders::mix_u64;
use crate::indirect::retail_barrages::{
    blueprint_stem, read_barrage_actions, read_shell, RetailBarrage, RetailBurn, RetailShell,
    SLOT_ITEM_WEAPON,
};
use crate::construction::emplacement_abilities::{EmplacementAbility, EmplacementRound, RoundKind};
use crate::squad_kits::{AbilityArchetype, RetailSquadKit};
use crate::stats::{AoeProfile, RgdPathIndex, WeaponStats, read_rgd};
use crate::{
    dist_sq, wrap_angle, ActiveGrenade, DamageSource, FieldDefenseKind, GARRISON_EXPLOSIVE_MULT,
    GrenadePayload, PlayerId, SIM_DT, SIM_TICK_HZ, ShotEvent, SimWorld, Squad, SquadId, SquadRole,
    TeamId,
};

/// A projectile that falls slower than this (m/s²) is a parachute flare or a stand-in whose
/// arc would hang for minutes: it keeps the sim's old flight rule.
pub const ARC_MIN_GRAVITY: f32 = 1.5;
/// `facing_angle` from which the hull stays where it is and only the turret turns.
pub const TURRET_ONLY_FACING_DEG: f32 = 180.0;
/// How closely a gun is laid when its ability asks for less than this (degrees).
const LAID_MIN_DEG: f32 = 1.0;

// ------------------------------------------------------------------ the book

/// Every fielded barrage and the shells it fires.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct IndirectBook {
    /// The shell of each indirect weapon, by `attrib/weapon` stem.
    pub shells: BTreeMap<String, RetailShell>,
    /// Barrages by `"<squad or emplacement stem>/<ability stem>"`; every group names its
    /// weapon's stem, whose shell is in [`Self::shells`].
    pub barrages: BTreeMap<String, RetailBarrage>,
    /// Off-map strikes of the commanders, by `attrib/commander_ability` path.
    #[serde(default)]
    pub strikes: BTreeMap<String, RetailBarrage>,
}

impl IndirectBook {
    /// The barrage `ability` as the unit `unit` (squad or emplacement stem) fires it.
    pub fn barrage(&self, unit: &str, ability: &str) -> Option<&RetailBarrage> {
        self.barrages.get(&format!("{unit}/{ability}"))
    }

    pub fn is_empty(&self) -> bool {
        self.shells.is_empty()
    }

    /// Read weapon `stem` into the book; `false` when the archive has none.
    fn learn(&mut self, vfs: &Vfs, idx: &RgdPathIndex, stem: &str) -> bool {
        if self.shells.contains_key(stem) {
            return true;
        }
        let Some(shell) = idx
            .weapons
            .get(stem)
            .and_then(|path| read_shell(vfs, stem, path))
        else {
            return false;
        };
        self.shells.insert(stem.to_string(), shell);
        true
    }

    /// Take in the commander strikes `read` elsewhere, and their shells.
    pub(crate) fn learn_strikes(&mut self, read: &BTreeMap<String, RetailBarrage>) {
        for (path, b) in read {
            let mut b = b.clone();
            for g in &mut b.groups {
                if let Some(shell) = g.shell.take() {
                    self.shells.entry(g.weapon.clone()).or_insert(shell);
                }
            }
            self.strikes.insert(path.clone(), b);
        }
    }

    /// `b` with the shell of every salvo.
    fn loaded(&self, b: &RetailBarrage) -> RetailBarrage {
        let mut b = b.clone();
        for g in &mut b.groups {
            g.shell = self.shells.get(&g.weapon).cloned();
        }
        b
    }

    /// Off-map barrages squads call, by ability stem
    /// ([`crate::ArmyStatsDb::retail_kit_barrages`]).
    pub(crate) fn offmap_calls(&self) -> BTreeMap<String, RetailBarrage> {
        (self.barrages.values())
            .filter(|b| is_offmap(b))
            .map(|b| (b.ability.clone(), self.loaded(b)))
            .collect()
    }

    /// The commanders' off-map strikes ([`crate::ArmyStatsDb::retail_barrages`]).
    pub(crate) fn offmap_strikes(&self) -> BTreeMap<String, RetailBarrage> {
        (self.strikes.iter())
            .map(|(path, b)| (path.clone(), self.loaded(b)))
            .collect()
    }
}

/// Whether every shell of `b` comes from beyond the map.
pub fn is_offmap(b: &RetailBarrage) -> bool {
    !b.groups.is_empty() && b.groups.iter().all(|g| g.action == "off_map_artillery")
}

/// The book embedded for worlds with no installed game.
pub fn offline_book() -> Arc<IndirectBook> {
    static BOOK: OnceLock<Arc<IndirectBook>> = OnceLock::new();
    BOOK.get_or_init(|| {
        Arc::new(serde_json::from_str(include_str!("../retail_indirect.json")).unwrap_or_default())
    })
    .clone()
}

/// [`IndirectBook`] as the JSON `retail_indirect.json` holds: one entry a line.
pub fn offline_book_json(book: &IndirectBook) -> String {
    fn lines<T: Serialize>(map: &BTreeMap<String, T>) -> String {
        map.iter()
            .map(|(k, v)| {
                format!(
                    "{}:{}",
                    serde_json::to_string(k).unwrap_or_default(),
                    serde_json::to_string(v).unwrap_or_default()
                )
            })
            .collect::<Vec<_>>()
            .join(",\n")
    }
    format!(
        "{{\"shells\":{{\n{}\n}},\"barrages\":{{\n{}\n}},\"strikes\":{{\n{}\n}}}}\n",
        lines(&book.shells),
        lines(&book.barrages),
        lines(&book.strikes)
    )
}

/// One entity of a unit: the abilities it owns and its gun tubes, hardpoint 1 first.
struct Gunner {
    abilities: BTreeSet<String>,
    tubes: Vec<String>,
}

impl Gunner {
    fn read(vfs: &Vfs, path: &str) -> Option<Self> {
        let ebps = read_rgd(vfs, path)?;
        let tubes = ebps
            .root
            .get_path(&["combat_ext", "hardpoints"])
            .and_then(RgdValue::as_table)
            .map(|h| {
                h.get_all("hardpoint")
                    .filter_map(RgdValue::as_table)
                    .filter_map(|row| row.get("weapon_table")?.as_table())
                    .map(|t| first_named(t, rgd_key_hash("weapon")).unwrap_or_default())
                    .collect()
            })
            .unwrap_or_default();
        Some(Self {
            abilities: names_under(ebps.root.get_path(&["ability_ext", "abilities"])),
            tubes,
        })
    }
}

/// The blueprint stems named anywhere under `v`.
fn names_under(v: Option<&RgdValue>) -> BTreeSet<String> {
    fn walk(v: &RgdValue, out: &mut BTreeSet<String>) {
        if let Some(s) = v.as_str() {
            if !s.is_empty() {
                out.insert(blueprint_stem(s));
            }
        } else if let Some(t) = v.as_table() {
            t.entries.iter().for_each(|e| walk(&e.value, out));
        }
    }
    let mut out = BTreeSet::new();
    if let Some(v) = v {
        walk(v, &mut out);
    }
    out
}

/// The first blueprint named by a field `key` under `t`.
fn first_named(t: &RgdTable, key: u32) -> Option<String> {
    t.entries.iter().find_map(|e| {
        match e
            .value
            .as_str()
            .filter(|s| e.key_hash == key && !s.is_empty())
        {
            Some(s) => Some(blueprint_stem(s)),
            None => e.value.as_table().and_then(|sub| first_named(sub, key)),
        }
    })
}

/// The weapon group `g` fires: the slot item's, the one it names, or the hardpoint's of the
/// first of `gunners` that has it.
fn weapon_of(
    vfs: &Vfs,
    idx: &RgdPathIndex,
    g: &crate::indirect::retail_barrages::RetailSalvoGroup,
    gunners: &[&Gunner],
) -> Option<String> {
    if let Some(item) = g.weapon.strip_prefix(SLOT_ITEM_WEAPON) {
        let item = read_rgd(vfs, idx.slot_items.get(item)?)?;
        let weapon = item
            .root
            .get_path(&["slot_item_bag", "weapon", "weapon"])
            .and_then(RgdValue::as_str)?;
        return Some(blueprint_stem(weapon)).filter(|w| !w.is_empty());
    }
    if !g.weapon.is_empty() {
        return Some(g.weapon.clone());
    }
    let tube = usize::from(g.use_hardpoint?).checked_sub(1)?;
    gunners
        .iter()
        .find_map(|c| c.tubes.get(tube).filter(|w| !w.is_empty()).cloned())
}

/// [`read_indirect_book`], once per install directory for the life of the process, or anew with a
/// mod's files over it.
pub(crate) fn live_book(
    vfs: &Vfs,
    idx: &RgdPathIndex,
    kits: &HashMap<String, RetailSquadKit>,
) -> IndirectBook {
    static CACHE: Mutex<BTreeMap<std::path::PathBuf, IndirectBook>> = Mutex::new(BTreeMap::new());
    if vfs.is_overlaid() {
        return read_indirect_book(vfs, idx, kits);
    }
    if let Some(hit) = CACHE
        .lock()
        .ok()
        .and_then(|c| c.get(&vfs.root_dir).cloned())
    {
        return hit;
    }
    let book = read_indirect_book(vfs, idx, kits);
    if !book.is_empty()
        && let Ok(mut c) = CACHE.lock()
    {
        c.insert(vfs.root_dir.clone(), book.clone());
    }
    book
}

/// Emplacements that own a barrage (`attrib/ebps` stems). The mortar pit's belong to its
/// crew's squad, [`PIT_CREW`].
pub const BARRAGE_EMPLACEMENTS: [&str; 1] = [BOFORS_GUN];
const BOFORS_GUN: &str = "brit_bofors_40mm_autocannon_mp";
pub(crate) const PIT_CREW: &str = "brit_3_inch_mortar_team_mp";

/// Every barrage of `kits` and [`BARRAGE_EMPLACEMENTS`] and the shells they fire, plus the
/// ordinary shells of guns that only lob.
pub(crate) fn read_indirect_book(
    vfs: &Vfs,
    idx: &RgdPathIndex,
    kits: &HashMap<String, RetailSquadKit>,
) -> IndirectBook {
    let mut book = IndirectBook::default();
    let mut names: Vec<&String> = kits.keys().collect();
    names.sort();
    for name in names {
        let kit = &kits[name];
        let Some(squad) = idx.sbps.get(name).and_then(|p| read_rgd(vfs, p)) else {
            continue;
        };
        let own = names_under(squad.root.get_path(&["squad_ability_ext", "abilities"]));
        let gunners: Vec<Gunner> = squad
            .root
            .get_path(&["squad_loadout_ext", "unit_list"])
            .and_then(RgdValue::as_table)
            .map(|list| {
                list.entries
                    .iter()
                    .filter_map(|e| e.value.as_table()?.get("type")?.as_str())
                    .filter_map(|e| Gunner::read(vfs, idx.ebps.get(&blueprint_stem(e))?))
                    .collect()
            })
            .unwrap_or_default();
        for a in kit
            .abilities
            .iter()
            .filter(|a| a.archetype.is_barrage() && !a.stem.ends_with("interrogation"))
        {
            // The squad's own ability may use any gun, an entity's only its own.
            let casters: Vec<&Gunner> = gunners
                .iter()
                .filter(|g| own.contains(&a.stem) || g.abilities.contains(&a.stem))
                .collect();
            read_unit_barrage(vfs, idx, &mut book, name, &kit.faction, &a.stem, &casters);
        }
        learn_lobbed(vfs, idx, &mut book, &gunners);
    }
    for unit in BARRAGE_EMPLACEMENTS {
        let Some(gun) = idx.ebps.get(unit).and_then(|p| Gunner::read(vfs, p)) else {
            continue;
        };
        for ability in &gun.abilities {
            read_unit_barrage(vfs, idx, &mut book, unit, "british", ability, &[&gun]);
        }
        learn_lobbed(vfs, idx, &mut book, &[gun]);
    }
    book
}

fn read_unit_barrage(
    vfs: &Vfs,
    idx: &RgdPathIndex,
    book: &mut IndirectBook,
    unit: &str,
    race: &str,
    ability: &str,
    casters: &[&Gunner],
) {
    let Some(mut b) = idx
        .ability(ability, race)
        .and_then(|path| read_barrage_actions(vfs, path, true))
    else {
        return;
    };
    b.groups.retain_mut(|g| {
        let Some(weapon) = weapon_of(vfs, idx, g, casters) else {
            return false;
        };
        g.weapon = weapon;
        book.learn(vfs, idx, &g.weapon)
    });
    if !b.groups.is_empty() {
        book.barrages.insert(format!("{unit}/{ability}"), b);
    }
}

/// Learn the ordinary weapons of `gunners` that lob their shells. (Not by their accuracy: the
/// pack howitzer's own fire authors 1.0.)
fn learn_lobbed(vfs: &Vfs, idx: &RgdPathIndex, book: &mut IndirectBook, gunners: &[Gunner]) {
    for tube in gunners.iter().flat_map(|g| &g.tubes) {
        if tube.is_empty() || book.shells.contains_key(tube) {
            continue;
        }
        if book.learn(vfs, idx, tube)
            && !book
                .shells
                .get(tube)
                .is_some_and(|s| s.cycle.damage > 0.0 && s.arc.is_some())
        {
            book.shells.remove(tube);
        }
    }
}

// ------------------------------------------------------------------ the shell

impl RetailShell {
    /// The blast's falloff, bands as shares of its radius ([`AoeProfile`]).
    pub fn profile(&self) -> AoeProfile {
        let r = self.aoe_radius.max(0.05);
        let near = (self.aoe_distance.near / r).clamp(0.0, 1.0);
        let mid = (self.aoe_distance.mid / r).clamp(near, 1.0);
        let centre = self.aoe_damage.near.max(0.0);
        let share = |v: f32| {
            if centre > 1e-4 {
                (v / centre).clamp(0.0, 1.0)
            } else {
                1.0
            }
        };
        AoeProfile {
            near_frac: near,
            mid_frac: mid,
            far_frac: (self.aoe_distance.far / r).max(mid),
            mid_mult: share(self.aoe_damage.mid),
            far_mult: share(self.aoe_damage.far),
            max_members: self.aoe_max_members,
            near_mult: centre,
        }
    }

    /// How far a shell aimed at a point `dist` m away may land from it (m): to either side,
    /// short and long. `angle_scatter` is the whole cone, depth grows by
    /// `distance_scatter_ratio` a metre up to `distance_scatter_max`, both widen by the fog
    /// multipliers at a point the firer's side does not see, and `distance_scatter_offset`
    /// takes that share off the short side.
    pub fn scatter(&self, dist: f32, seen: bool) -> (f32, f32, f32) {
        let fog = |m: f32| if seen || m <= 0.0 { 1.0 } else { m };
        let half = (self.scatter_angle_deg.max(0.0) * fog(self.fow_angle_mult)).to_radians() * 0.5;
        let depth = (dist * self.scatter_distance_ratio.max(0.0))
            .min(self.scatter_distance_max.max(0.0))
            * fog(self.fow_distance_mult);
        let short = (1.0 - self.scatter_distance_offset).clamp(0.0, 1.0);
        (dist * half.ptan(), depth * short, depth)
    }

    /// Seconds the round flies to a point `dist` m away on its retail arc; `None` when it has
    /// none worth flying ([`ARC_MIN_GRAVITY`]).
    pub fn flight_secs(&self, dist: f32) -> Option<f32> {
        self.arc
            .filter(|a| a.gravity >= ARC_MIN_GRAVITY)
            .map(|a| a.flight_secs(dist).max(SIM_DT))
    }

    /// Seconds from one round leaving the tube to the next, `n` rounds (from 1) gone: a burst
    /// runs at its rate of fire, then the shot that empties the clip is followed by the
    /// reload, which takes the cooldown's place.
    fn rest_secs(&self, n: u32) -> f32 {
        let c = &self.cycle;
        let burst = self.rounds_per_salvo() as u32;
        if !n.is_multiple_of(burst) {
            return 1.0 / c.burst_rate_of_fire.max(0.1);
        }
        let reload = c.reload_duration > 0.0 && (n / burst).is_multiple_of(c.shots_per_clip());
        c.wind_down
            + if reload {
                c.reload_duration
            } else {
                c.cooldown
            }
            + c.fire_aim
            + c.wind_up
    }

    /// Seconds from taking the target to the first round leaving: `ready_aim_time`, or as
    /// long as the rack needs to rise to the arc's angle, then the shot's own aim and wind-up.
    fn first_shot_secs(&self, dist: f32, rack: bool) -> f32 {
        let c = &self.cycle;
        let rise = match self.arc {
            Some(a) if rack && self.elevate_deg_per_sec > 0.0 => {
                crate::indirect::shell_arcs::arc_solution(&a, dist).1.to_degrees() / self.elevate_deg_per_sec
            }
            _ => 0.0,
        };
        c.ready_aim.max(rise) + c.fire_aim + c.wind_up
    }
}

// ------------------------------------------------------------------ the fire plan

/// One shell of a [`FirePlan`].
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct PlannedShell {
    /// Seconds after the gun was laid that it leaves.
    pub at: f32,
    /// The tube: an index into [`FirePlan::weapons`].
    pub tube: u8,
    /// The part of a creeping box it falls in: shares of the box's length.
    pub slice: Option<(f32, f32)>,
}

/// The box a creeping barrage walks along.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct CreepLane {
    pub start: (f32, f32),
    /// Unit direction of the walk.
    pub dir: (f32, f32),
    pub length: f32,
    pub width: f32,
}

impl CreepLane {
    /// A lane of `length` x `width` from `start` toward `end`; away from the gun at `gun`
    /// when the player dragged nowhere.
    fn new(
        start: (f32, f32),
        end: Option<(f32, f32)>,
        gun: (f32, f32),
        (length, width): (f32, f32),
    ) -> Self {
        let toward = |a: (f32, f32), b: (f32, f32)| {
            let (dx, dz) = (b.0 - a.0, b.1 - a.1);
            let len = (dx * dx + dz * dz).sqrt();
            if len > 0.05 {
                Some((dx / len, dz / len))
            } else {
                None
            }
        };
        Self {
            start,
            dir: end
                .and_then(|e| toward(start, e))
                .or_else(|| toward(gun, start))
                .unwrap_or((0.0, 1.0)),
            length,
            width,
        }
    }

    pub fn end(&self) -> (f32, f32) {
        self.at(1.0, 0.0)
    }

    /// The point `along` (0 to 1) the lane and `side` (-1 to 1) of its half width across.
    fn at(&self, along: f32, side: f32) -> (f32, f32) {
        let (l, s) = (along * self.length, side * self.width * 0.5);
        (
            self.start.0 + self.dir.0 * l + self.dir.1 * s,
            self.start.1 + self.dir.1 * l - self.dir.0 * s,
        )
    }
}

/// A barrage under way: the shells still to leave each tube.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FirePlan {
    pub ability: String,
    pub archetype: AbilityArchetype,
    pub target: (f32, f32),
    pub lane: Option<CreepLane>,
    /// `attrib/weapon` stem of each tube.
    pub weapons: Vec<String>,
    /// In the order they leave.
    pub shells: Vec<PlannedShell>,
    /// Shells already gone.
    pub next: usize,
    /// Seconds since the gun was laid.
    pub clock: f32,
    /// The gun is set up and bears on the target within [`Self::facing_deg`].
    pub laid: bool,
    pub facing_deg: f32,
    /// Bulletins' share of the scatter.
    pub scatter_mult: f32,
    /// Farthest a shell may land from the target, or from a creeping lane's middle line (m).
    pub spread_m: f32,
}

impl FirePlan {
    /// The shells of `b` as a gun of veterancy `vet`, `dist` m from the target, fires them.
    /// A rack (`rack`) rises before its first rocket; `pace` stretches the time between
    /// shots. `None` when nothing in it fires.
    pub fn new(
        b: &RetailBarrage,
        book: &IndirectBook,
        vet: u8,
        dist: f32,
        rack: bool,
        pace: f32,
    ) -> Option<Self> {
        let mut weapons: Vec<String> = Vec::new();
        let mut shells: Vec<PlannedShell> = Vec::new();
        // When the salvo before this one was over, for the steps of a sequence.
        let mut over = 0.0f32;
        for g in &b.groups {
            if g.gate.is_some_and(|k| !k.open_at_order(vet)) {
                continue;
            }
            let Some(shell) = book.shells.get(&g.weapon) else {
                continue;
            };
            let tube = weapons.len() as u8;
            weapons.push(g.weapon.clone());
            let start = if g.after_previous {
                over
            } else {
                g.prep_delay_secs
            };
            let mut at = start + shell.first_shot_secs(dist, rack);
            let mut fired = 0u32;
            let mut push = |at: &mut f32, slice: Option<(f32, f32)>| {
                shells.push(PlannedShell {
                    at: *at,
                    tube,
                    slice,
                });
                over = *at + shell.cycle.wind_down;
                fired += 1;
                *at += shell.rest_secs(fired) * pace;
            };
            match &g.creep {
                Some(creep) => {
                    let n = creep.sections.len().max(1) as f32;
                    let mut opens = start;
                    for (i, (shots, secs)) in creep.sections.iter().enumerate() {
                        at = at.max(opens + shell.cycle.fire_aim + shell.cycle.wind_up);
                        let slice = (i as f32 / n, (i + 1) as f32 / n);
                        for _ in 0..*shots {
                            push(&mut at, Some(slice));
                        }
                        opens += secs * pace;
                    }
                }
                None => {
                    for _ in 0..g.num_salvo.round().max(0.0) as u32 {
                        push(&mut at, None);
                    }
                }
            }
        }
        shells.sort_by(|a, b| a.at.total_cmp(&b.at).then(a.tube.cmp(&b.tube)));
        (!shells.is_empty()).then(|| Self {
            ability: b.ability.clone(),
            archetype: AbilityArchetype::BarrageHe,
            target: (0.0, 0.0),
            lane: None,
            weapons,
            shells,
            next: 0,
            clock: 0.0,
            laid: false,
            facing_deg: b.facing_deg,
            scatter_mult: 1.0,
            spread_m: 0.0,
        })
    }

    pub fn total(&self) -> u32 {
        self.shells.len() as u32
    }

    pub fn left(&self) -> u32 {
        (self.shells.len() - self.next.min(self.shells.len())) as u32
    }

    /// Seconds until the next shell leaves.
    pub fn next_in(&self) -> f32 {
        self.shells
            .get(self.next)
            .map_or(0.0, |s| (s.at - self.clock).max(0.0))
    }

    /// Mean seconds between the shells still to come.
    pub fn mean_gap(&self) -> f32 {
        let rest = &self.shells[self.next.min(self.shells.len())..];
        match (rest.first(), rest.last()) {
            (Some(a), Some(b)) if rest.len() > 1 => (b.at - a.at) / (rest.len() - 1) as f32,
            _ => 0.0,
        }
    }

    /// The clock runs one tick once the gun is laid: the shells that leave now.
    fn advance(&mut self) -> Vec<PlannedShell> {
        if !self.laid {
            return Vec::new();
        }
        self.clock += SIM_DT;
        let from = self.next;
        while self
            .shells
            .get(self.next)
            .is_some_and(|s| s.at <= self.clock + 1e-3)
        {
            self.next += 1;
        }
        self.shells[from..self.next].to_vec()
    }
}

// ------------------------------------------------------------------ state

/// Off-map shells that only come if the player still holds `munitions` when they are due
/// (`required_resource`, OKW's 105 mm barrage).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GatedWave {
    pub secs: f32,
    pub player: PlayerId,
    pub munitions: f32,
    /// The wave's grenades.
    pub ids: Vec<u32>,
}

/// Milestone 85 per-match state.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct M85State {
    /// Barrages under way, by firing squad.
    #[serde(default)]
    pub plans: BTreeMap<SquadId, FirePlan>,
    /// Shells in the air (grenade id) and the weapon each left.
    #[serde(default)]
    pub shells: BTreeMap<u32, String>,
    #[serde(default)]
    pub gated: Vec<GatedWave>,
    /// Smoke, flare and fire rounds on their way down ([`crate::KitImpact`]): where each
    /// lands and the weapon it left.
    #[serde(default)]
    pub rounds: Vec<(f32, f32, String)>,
    /// The blast being laid is a tagged shell's: its damage share by target type.
    #[serde(skip)]
    pub(crate) blast_rows: Option<Vec<crate::combat::structure_armor::StructureRow>>,
    /// ...and the ground it sets alight.
    #[serde(skip)]
    pub(crate) blast_burn: Option<RetailBurn>,
}

/// The damage share of a shell with `rows` on squad `sq` (`target_type_table`): the first
/// row that names what it is.
pub(crate) fn row_damage(rows: &[crate::combat::structure_armor::StructureRow], sq: &Squad) -> f32 {
    let types: &[&str] = if sq.role.is_vehicle() {
        &["vehicle"]
    } else if sq.role.is_team_weapon() {
        &["team_weapon", "infantry"]
    } else {
        &["infantry"]
    };
    types
        .iter()
        .find_map(|t| rows.iter().find(|r| r.unit_type == *t))
        .map_or(1.0, |r| r.damage)
}

/// Who fires a shell.
struct Gun {
    squad: SquadId,
    owner: PlayerId,
    team: TeamId,
    name: String,
    role: SquadRole,
    lobs: bool,
    from: (f32, f32),
}

impl SimWorld {
    /// Retail numbers of the weapon `stem`'s shell, when it is an indirect one.
    pub fn indirect_shell(&self, stem: &str) -> Option<&RetailShell> {
        self.stats.indirect.shells.get(stem)
    }

    /// The weapon that fired the shell `grenade_id` in the air.
    pub fn shell_weapon(&self, grenade_id: u32) -> Option<&str> {
        self.m85.shells.get(&grenade_id).map(String::as_str)
    }

    /// The retail barrage squad `sq` fires with kit ability `ability`, from its own tubes.
    pub fn squad_barrage(&self, sq: &Squad, ability: &str) -> Option<&RetailBarrage> {
        let kit = self.squad_kit(sq)?;
        self.stats
            .indirect
            .barrage(&kit.sbps, ability)
            .filter(|b| !is_offmap(b))
    }

    /// The box a creeping `ability` of `sq` walks along (length, width), m.
    pub fn creep_box(&self, sq: &Squad, ability: &str) -> Option<(f32, f32)> {
        self.squad_barrage(sq, ability)?
            .groups
            .iter()
            .find_map(|g| g.creep.as_ref())
            .map(|c| (c.length, c.width))
    }

    /// Plan the barrage squad `id` just paid for. `None` when its ability is not in the book.
    pub(crate) fn m85_plan(
        &self,
        id: SquadId,
        ability: &str,
        archetype: AbilityArchetype,
        target: (f32, f32),
        end: Option<(f32, f32)>,
    ) -> Option<FirePlan> {
        let sq = self.squads.get(&id)?;
        let b = self.squad_barrage(sq, ability)?;
        let dist = dist_sq(sq.x, sq.z, target.0, target.1).sqrt();
        let mut plan = FirePlan::new(
            b,
            &self.stats.indirect,
            sq.vet_level,
            dist,
            // A tank's gun lies level like a rack does: the Brummbär's first bunker buster
            // left the barrel the tick it was ordered.
            sq.role == SquadRole::RocketArtillery || sq.role.is_vehicle() && !sq.weapon.is_mortar,
            sq.bulletin_mods.barrage_reload.max(0.05),
        )?;
        plan.archetype = archetype;
        plan.target = target;
        plan.scatter_mult = sq.bulletin_mods.barrage_scatter.max(0.0);
        plan.lane = self
            .creep_box(sq, ability)
            .map(|dims| CreepLane::new(target, end, (sq.x, sq.z), dims));
        let widest = plan
            .weapons
            .iter()
            .filter_map(|w| self.indirect_shell(w))
            .map(|s| s.scatter(dist, true))
            .fold(0.0f32, |a, (side, _, long)| a.max(side).max(long));
        plan.spread_m = widest * plan.scatter_mult + plan.lane.map_or(0.0, |lane| lane.width * 0.5);
        Some(plan)
    }

    /// Run the barrage of squad `id` for one tick: it stands, turns its gun and fires what
    /// is due. Returns how many shells left the tubes and how many are still to come (none
    /// once the squad runs or is gone); `None` when it has no plan.
    pub(crate) fn m85_step_plan(&mut self, id: SquadId) -> Option<(u32, u32)> {
        let mut plan = self.m85.plans.remove(&id)?;
        let Some(sq) = self
            .squads
            .get_mut(&id)
            .filter(|s| s.models > 0 && !s.retreating)
        else {
            return Some((0, 0));
        };
        sq.waypoints.clear();
        sq.target_pos = None;
        sq.cur_speed = 0.0;
        let on = lay_gun(sq, plan.target, plan.facing_deg);
        plan.laid |= on && sq.is_deployed() && sq.packup_timer_secs <= 0.0;
        let due = plan.advance();
        let fired = due.len() as u32;
        if fired > 0 {
            let gun = Gun {
                squad: id,
                owner: sq.owner,
                team: sq.team,
                name: sq.display_name.clone(),
                role: sq.role,
                lobs: sq.weapon.is_mortar
                    || matches!(sq.role, SquadRole::Mortar | SquadRole::AtGun),
                from: (sq.x, sq.z),
            };
            for s in due {
                self.m85_fire(&gun, &plan, s);
            }
        }
        let left = plan.left();
        if left > 0 {
            self.m85.plans.insert(id, plan);
        } else if let Some(sq) = self.squads.get_mut(&id) {
            // BUG-685: the tube that dropped the last shell reloads first. It used to fire its
            // own aimed shot in the very same tick, a free extra round.
            let reload = sq.weapon.effective_reload_cycle_secs(0.0, 1.0);
            sq.shot_cooldown = sq.shot_cooldown.max(reload);
        }
        Some((fired, left))
    }

    /// What the HUD, the AI and the renderer read of a rocket rack's running `plan`.
    pub(crate) fn m85_rack_state(&self, plan: &FirePlan) -> crate::ActiveRocketBarrage {
        let shell = plan.weapons.first().and_then(|w| self.indirect_shell(w));
        let started = plan.next > 0;
        crate::ActiveRocketBarrage {
            target_x: plan.target.0,
            target_z: plan.target.1,
            windup_remaining: if started { 0.0 } else { plan.next_in() },
            rockets_remaining: plan.left(),
            rockets_total: plan.total(),
            next_rocket_secs: if started { plan.next_in() } else { 0.0 },
            interval_secs: plan.mean_gap(),
            damage: shell.map_or(0.0, |s| s.cycle.damage),
            radius: shell.map_or(0.0, |s| s.aoe_radius),
            scatter: plan.spread_m,
            creep_end: plan.lane.map(|l| l.end()),
        }
    }

    /// One shell of `plan` leaves `gun`: scattered, on its arc, tagged with its weapon.
    fn m85_fire(&mut self, gun: &Gun, plan: &FirePlan, s: PlannedShell) {
        use AbilityArchetype as A;
        let Some(weapon) = plan.weapons.get(usize::from(s.tube)) else {
            return;
        };
        let Some(shell) = self.stats.indirect.shells.get(weapon).cloned() else {
            return;
        };
        let aim = match (plan.lane, s.slice) {
            (Some(lane), Some((from, to))) => {
                let along = from + (to - from) * self.next_rand_f32();
                let side = self.next_rand_f32() * 2.0 - 1.0;
                lane.at(along, side)
            }
            _ => plan.target,
        };
        let impact = self.m85_scatter(&shell, gun.team, gun.from, aim, plan.scatter_mult);
        let dist = dist_sq(gun.from.0, gun.from.1, impact.0, impact.1).sqrt();
        let rocket = gun.role == SquadRole::RocketArtillery;
        let flight = shell.flight_secs(dist).unwrap_or(if rocket {
            (dist / 52.0).clamp(0.9, 2.4)
        } else {
            (dist / 25.0).clamp(
                crate::abilities::squad_kit_barrages::KIT_SHELL_FLIGHT_MIN_SECS,
                crate::abilities::squad_kit_barrages::KIT_SHELL_FLIGHT_MAX_SECS,
            )
        });
        let fuse = flight + shell.fuse_secs;
        let harmless = matches!(plan.archetype, A::BarrageSmoke | A::BarrageFlare);
        if shell.cycle.damage > 0.0 && shell.aoe_radius > 0.0 && !harmless {
            let id = self.next_fx_id;
            self.next_fx_id += 1;
            self.grenades.push(ActiveGrenade {
                id,
                owner_team: gun.team,
                start_x: gun.from.0,
                start_z: gun.from.1,
                target_x: impact.0,
                target_z: impact.1,
                fuse_total: fuse,
                fuse_remaining: fuse,
                payload: shell_payload(&shell),
                source_player: gun.owner,
                source_name: gun.name.clone(),
                source_role: gun.role,
                source_mortar: gun.lobs,
                source_squad: Some(gun.squad),
            });
            self.m85.shells.insert(id, weapon.clone());
            self.m53_tag_shell(id, &plan.ability, gun.from, impact, flight);
        }
        if matches!(
            plan.archetype,
            A::BarrageSmoke | A::BarrageFlare | A::BarrageWhitePhosphorus | A::BarrageIncendiary
        ) {
            self.m23.impacts.push(crate::abilities::squad_kit_barrages::KitImpact {
                x: impact.0,
                z: impact.1,
                secs: fuse,
                team: gun.team,
                owner: gun.owner,
                archetype: plan.archetype,
                squad_id: gun.squad,
            });
            self.m85.rounds.push((impact.0, impact.1, weapon.clone()));
        }
        if rocket {
            self.last_shots.push(ShotEvent {
                shooter_id: Some(gun.squad),
                hardpoint: None,
                from: gun.from,
                to: impact,
                team: gun.team,
                is_cannon: true,
                hit: false,
                penetrated: false,
                is_sniper: false,
                sniper_kill: false,
                weapon_stem: crate::combat::weapon_stem::WeaponStem::EMPTY,
            });
        }
    }

    /// Where a shell fired from `from` at `aim` comes down.
    fn m85_scatter(
        &mut self,
        shell: &RetailShell,
        team: TeamId,
        from: (f32, f32),
        aim: (f32, f32),
        mult: f32,
    ) -> (f32, f32) {
        let (u, v) = (self.next_rand_f32(), self.next_rand_f32());
        let (dx, dz) = (aim.0 - from.0, aim.1 - from.1);
        let dist = (dx * dx + dz * dz).sqrt();
        if dist < 0.05 {
            return aim;
        }
        let (fx, fz) = (dx / dist, dz / dist);
        let seen = self.is_point_visible_to_team(team, aim.0, aim.1);
        let (side, short, long) = shell.scatter(dist, seen);
        let l = (u * 2.0 - 1.0) * side * mult;
        let d = (v * (short + long) - short) * mult;
        (aim.0 + fx * d + fz * l, aim.1 + fz * d - fx * l)
    }

    /// The shell of the smoke, flare or fire round that comes down at `(x, z)`.
    pub(crate) fn m85_round_down(&mut self, x: f32, z: f32) -> Option<RetailShell> {
        let i = self.m85.rounds.iter().position(|r| (r.0, r.1) == (x, z))?;
        let (_, _, weapon) = self.m85.rounds.remove(i);
        self.indirect_shell(&weapon).cloned()
    }

    /// Light the fires of `burn` round the impact `at` (BUG-515): each burns every soldier in
    /// it, so they add up where they overlap.
    pub(crate) fn m85_light(
        &mut self,
        at: (f32, f32),
        burn: &RetailBurn,
        team: TeamId,
        source: &DamageSource,
    ) {
        // Fires on one spot are one fire.
        let (fires, dps) = if burn.scatter > 0.0 {
            (burn.dots, burn.dps)
        } else {
            (1, burn.dps * burn.dots as f32)
        };
        let ticks = (burn.secs * SIM_TICK_HZ as f32).round() as u32;
        for _ in 0..fires {
            let r = burn.scatter * self.next_rand_f32().sqrt();
            let a = self.next_rand_f32() * std::f32::consts::TAU;
            let (x, z) = (at.0 + r * a.psin(), at.1 + r * a.pcos());
            self.spawn_fire_zone(x, z, burn.radius, team, ticks, dps, source);
        }
    }

    /// Shell `gid` is about to burst: hand the blast its weapon's own numbers. Returns its
    /// radius, damage and falloff, or `None` when no indirect weapon fired it.
    pub(crate) fn m85_arm_blast(&mut self, gid: u32) -> Option<(f32, f32, AoeProfile)> {
        let weapon = self.m85.shells.remove(&gid)?;
        self.m85_arm_shell(&weapon)
    }

    /// [`Self::m85_arm_blast`] for a round of the weapon `stem`.
    pub(crate) fn m85_arm_shell(&mut self, stem: &str) -> Option<(f32, f32, AoeProfile)> {
        let s = self.stats.indirect.shells.get(stem)?;
        let bands = |n: &crate::combat::weapon_cycle::Nmf, k: f32| [n.near * k, n.mid * k, n.far * k];
        self.m55.blast_ff = Some(crate::combat::friendly_fire::FriendlyFireBands {
            near: s.friendly.near,
            mid: s.friendly.mid,
            far: s.friendly.far,
        });
        self.m52.blast_suppression = (s.suppression > 0.0).then(|| {
            Box::new(WeaponStats {
                aoe_suppression: bands(&s.aoe_suppression, s.suppression),
                cover_table: s.cover,
                target_suppressed_supp_mult: s.state_suppression.0,
                target_pinned_supp_mult: s.state_suppression.1,
                ..WeaponStats::default()
            })
        });
        self.m72.blast_armor = Some(crate::abilities::ability_orders::BlastArmor {
            pen: bands(&s.aoe_pen, 1.0),
            chip: s.cycle.deflection_damage_multiplier,
        });
        self.m70.blast_cover = Some(s.cover);
        self.m70.blast_shell = Some(crate::combat::structure_armor::BlastShell {
            damage: s.cycle.damage,
            profile: crate::combat::structure_armor::StructureProfile {
                aoe_penetration: bands(&s.aoe_pen, 1.0),
                building_damage: bands(&s.building_damage, 1.0),
                rows: s.rows.clone(),
            },
        });
        self.m85.blast_rows = Some(s.rows.clone());
        self.m85.blast_burn = s.burn;
        Some((s.aoe_radius, s.cycle.damage, s.profile()))
    }

    /// A round of the weapon `stem` bursts at `at` for `source`; `false` when the book has no
    /// such weapon.
    pub(crate) fn m85_burst(&mut self, stem: &str, at: (f32, f32), source: &DamageSource) -> bool {
        let Some((radius, damage, shape)) = self.m85_arm_shell(stem) else {
            return false;
        };
        self.m55.blast_class = Some(crate::combat::ordnance_classes::classify_ordnance(
            &source.name,
            Some(GrenadePayload::Blast),
            damage,
            radius,
        ));
        let structure = damage * GARRISON_EXPLOSIVE_MULT;
        self.apply_aoe_blast_hit(
            at.0,
            at.1,
            radius,
            damage,
            0.0,
            Some(source),
            structure,
            shape,
            None,
        );
        self.m85_disarm();
        self.m55.blast_class = None;
        true
    }

    /// The blast is over.
    pub(crate) fn m85_disarm(&mut self) {
        self.m55.blast_ff = None;
        self.m52.blast_suppression = None;
        self.m72.blast_armor = None;
        self.m70.blast_cover = None;
        self.m70.blast_shell = None;
        self.m85.blast_rows = None;
        self.m85.blast_burn = None;
    }

    /// Off-map waves whose player no longer holds the munitions they ask for do not come.
    pub(crate) fn step_m85(&mut self) {
        let mut off: BTreeSet<u32> = BTreeSet::new();
        let players = &self.players;
        self.m85.gated.retain_mut(|w| {
            w.secs -= SIM_DT;
            if w.secs > 1e-3 {
                return true;
            }
            let held = players
                .get(w.player as usize)
                .map_or(0.0, |p| p.resources.munitions);
            if held < w.munitions {
                off.extend(w.ids.iter().copied());
            }
            false
        });
        if !off.is_empty() {
            self.grenades.retain(|g| !off.contains(&g.id));
            self.m85.shells.retain(|id, _| !off.contains(id));
        }
        let squads = &self.squads;
        self.m85.plans.retain(|id, _| squads.contains_key(id));
    }

    pub(crate) fn m85_hash(&self, h: &mut u64) {
        let f = |v: f32| u64::from(v.to_bits());
        for (id, p) in &self.m85.plans {
            mix_u64(h, 0x8500_0000_0000 ^ u64::from(*id) ^ (p.next as u64) << 32);
            mix_u64(
                h,
                f(p.clock) ^ (u64::from(p.laid) << 40) ^ (p.shells.len() as u64) << 48,
            );
        }
        for (id, weapon) in &self.m85.shells {
            let name = weapon
                .bytes()
                .fold(0u64, |a, b| a.rotate_left(5) ^ u64::from(b));
            mix_u64(h, u64::from(*id) << 24 ^ name);
        }
        for w in &self.m85.gated {
            mix_u64(h, f(w.secs) ^ (w.ids.len() as u64) << 40);
        }
        // Where every man stands and the step he took last: two machines whose soldiers stand
        // apart hear of it at once, not when a shell hits one of them.
        let at = |(x, z): (f32, f32)| f(x) << 32 | f(z);
        for sq in self.squads.values() {
            for &man in sq.slot_offsets.iter().chain(&sq.gait.steps) {
                mix_u64(h, at(man));
            }
            for &secs in &sq.gait.waits {
                mix_u64(h, f(secs));
            }
            mix_u64(
                h,
                at((sq.facing_yaw, sq.gait.veer)) ^ u64::from(sq.gait.backs),
            );
            for held in [sq.reverse_latch, sq.nav_progress.forward] {
                mix_u64(h, held.map_or(0, at));
            }
            mix_u64(h, at(sq.gait.behind));
            // Where a gun that carries another one is laid decides what the other can fire at.
            for gun in &sq.secondary_weapons {
                if let Some(yaw) = gun.laid_yaw {
                    mix_u64(h, u64::from(gun.hardpoint) << 32 | f(yaw));
                }
            }
        }
    }
}

// ------------------------------------------------------------------ emplacements

impl EmplacementAbility {
    /// The unit and ability stem that hold the barrage's numbers, with `tubes` mortars manned.
    pub fn retail_barrage(self, tubes: u32) -> Option<(&'static str, &'static str)> {
        let twin = tubes > 1;
        Some(match self {
            Self::MortarBarrage if twin => (PIT_CREW, "brit_3_inch_mortar_emplacement_barrage_mp"),
            Self::MortarBarrage => (PIT_CREW, "brit_3_inch_mortar_emplacement_barrage_single_mp"),
            Self::MortarHeavyBarrage if twin => (
                PIT_CREW,
                "brit_3_inch_mortar_emplacement_barrage_heavy_twin_mp",
            ),
            Self::MortarHeavyBarrage => (
                PIT_CREW,
                "brit_3_inch_mortar_emplacement_barrage_heavy_single_mp",
            ),
            Self::MortarSmokeBarrage => {
                (PIT_CREW, "brit_3_inch_mortar_emplacement_smoke_barrage_mp")
            }
            Self::BoforsSuppressionBarrage => (BOFORS_GUN, "bofors_suppressive_barrage_ability_mp"),
            Self::MortarPhosphorusBarrage if twin => (
                PIT_CREW,
                "brit_3_inch_mortar_emplacement_barrage_white_phos_twin_mp",
            ),
            Self::MortarPhosphorusBarrage => (
                PIT_CREW,
                "brit_3_inch_mortar_emplacement_barrage_white_phos_single_mp",
            ),
            Self::PiercingShot => return None,
        })
    }
}

impl RoundKind {
    /// `attrib/weapon` stem of the round; a tank's smoke shell has none in the book.
    pub fn weapon(self) -> Option<&'static str> {
        Some(match self {
            Self::MortarHe => "brit_3_inch_mortar_1_barrage_light_he_mp",
            Self::MortarHeavyHe => "brit_3_inch_mortar_1_heavy_barrage_10lb_he_mp",
            Self::MortarSmoke => "brit_3_inch_mortar_1_barrage_smoke_mp",
            // The first tube's own, but for how long it aims.
            Self::MortarAutoHe => "brit_3_inch_mortar_2_auto_light_he_mp",
            Self::BoforsSuppressive => "bofor_emplacement_40mm_autocannon_barrage",
            // The second tube's differs in its stem alone.
            Self::MortarPhosphorus => "brit_3_inch_mortar_1_barrage_white_phos_smoke_mp",
            Self::TankSmoke => return None,
        })
    }
}

impl SimWorld {
    fn emplacement_barrage(
        &self,
        defense_id: u32,
        a: EmplacementAbility,
    ) -> Option<&RetailBarrage> {
        let (unit, ability) = a.retail_barrage(self.mortar_pit_tubes(defense_id))?;
        self.stats.indirect.barrage(unit, ability)
    }

    /// `weapon_bag/range/min` of the guns that fire `ability` of emplacement `defense_id` (m).
    pub fn m85_emplacement_min_range(&self, defense_id: u32, ability: EmplacementAbility) -> f32 {
        self.emplacement_barrage(defense_id, ability)
            .into_iter()
            .flat_map(|b| &b.groups)
            .filter_map(|g| self.indirect_shell(&g.weapon))
            .map(|s| s.range_min)
            .fold(0.0, f32::max)
    }

    /// Queue the rounds of a paid emplacement barrage from `gun` at `target`: every manned
    /// tube at its own cadence, each round scattered and flying as its weapon's (BUG-516).
    pub(crate) fn m85_emplacement_barrage(
        &mut self,
        owner: PlayerId,
        team: TeamId,
        defense_id: u32,
        ability: EmplacementAbility,
        gun: (f32, f32),
        target: (f32, f32),
    ) {
        let kind = match ability {
            EmplacementAbility::MortarBarrage => RoundKind::MortarHe,
            EmplacementAbility::MortarHeavyBarrage => RoundKind::MortarHeavyHe,
            EmplacementAbility::MortarSmokeBarrage => RoundKind::MortarSmoke,
            EmplacementAbility::BoforsSuppressionBarrage => RoundKind::BoforsSuppressive,
            EmplacementAbility::MortarPhosphorusBarrage => RoundKind::MortarPhosphorus,
            EmplacementAbility::PiercingShot => return,
        };
        let dist = dist_sq(gun.0, gun.1, target.0, target.1).sqrt();
        let Some(b) = self.emplacement_barrage(defense_id, ability).cloned() else {
            return;
        };
        let Some(plan) = FirePlan::new(&b, &self.stats.indirect, 0, dist, false, 1.0) else {
            return;
        };
        // The smoke's box has no drag here: its middle is the click, and it walks away.
        let lane = b.groups.iter().find_map(|g| g.creep.as_ref()).map(|c| {
            let back = c.length * 0.5 / dist.max(0.01);
            let start = (
                target.0 - (target.0 - gun.0) * back,
                target.1 - (target.1 - gun.1) * back,
            );
            CreepLane::new(start, Some(target), gun, (c.length, c.width))
        });
        for s in &plan.shells {
            let weapon = &plan.weapons[usize::from(s.tube)];
            let Some(shell) = self.indirect_shell(weapon).cloned() else {
                continue;
            };
            let aim = match (lane, s.slice) {
                (Some(lane), Some((from, to))) => {
                    let along = from + (to - from) * self.next_rand_f32();
                    let side = self.next_rand_f32() * 2.0 - 1.0;
                    lane.at(along, side)
                }
                _ => target,
            };
            let at = self.m85_scatter(&shell, team, gun, aim, 1.0);
            let dist = dist_sq(gun.0, gun.1, at.0, at.1).sqrt();
            let flight_secs = shell.flight_secs(dist).unwrap_or(SIM_DT);
            self.m66.rounds.push(EmplacementRound {
                defense_id,
                owner,
                team,
                x: at.0,
                z: at.1,
                delay_secs: s.at + flight_secs,
                flight_secs,
                kind,
                shot_from: None,
            });
        }
    }

    /// A high-explosive or suppressive emplacement round bursts.
    pub(crate) fn m85_land_emplacement_shell(&mut self, round: &EmplacementRound) {
        let Some(weapon) = round.kind.weapon() else {
            return;
        };
        let source = self.emplacement_shell_source(round);
        let bofors = round.kind == RoundKind::BoforsSuppressive;
        self.m70.shelling = (!bofors).then_some(
            crate::indirect::shelling_reveal::ShellPiece::Emplacement(round.defense_id),
        );
        self.m85_burst(weapon, (round.x, round.z), &source);
        self.m70.shelling = None;
    }

    /// Who gets the kills of `round`.
    fn emplacement_shell_source(&self, round: &EmplacementRound) -> DamageSource {
        let faction = self
            .players
            .get(round.owner as usize)
            .map_or(crate::Faction::British, |p| p.faction);
        let bofors = round.kind == RoundKind::BoforsSuppressive;
        let (gun, role) = if bofors {
            (FieldDefenseKind::Bofors, SquadRole::AtGun)
        } else {
            (FieldDefenseKind::MortarPit, SquadRole::LineInfantry)
        };
        DamageSource::labeled(round.owner, gun.display_name(faction), role, !bofors)
    }

    /// A pit's white phosphorus shell bursts (#54): its smoke and its burning ground. Retail
    /// gives it no blast damage and no suppression of its own.
    pub(crate) fn land_pit_phosphorus(&mut self, round: &EmplacementRound) {
        let Some(shell) = round.kind.weapon().and_then(|w| self.indirect_shell(w)) else {
            return;
        };
        let (smoke_secs, burn) = (shell.smoke_secs, shell.burn);
        let source = self.emplacement_shell_source(round);
        let radius = crate::commanders::offmap_screens::SMOKE_ROUND_RADIUS_M;
        self.push_kit_smoke(round.x, round.z, radius, smoke_secs);
        if let Some(burn) = burn {
            self.m50_light_phosphorus(round.x, round.z, round.team, burn.dps, &source);
        }
    }
}

impl SimWorld {
    /// How long (s) round `id` of [`SimWorld::grenades`] lies where it fell before it bursts,
    /// when a retail gun fired it with a delayed fuse. [`ActiveGrenade::flight_secs`] does not
    /// know the weapon and counts that time as flight.
    pub fn shell_ground_secs(&self, id: u32) -> f32 {
        let weapon = self.m85.shells.get(&id);
        weapon
            .and_then(|w| self.indirect_shell(w))
            .map_or(0.0, |s| s.fuse_secs)
    }
}

/// A shell's payload, for what draws and counts it: the blast itself comes from the weapon.
pub(crate) fn shell_payload(shell: &RetailShell) -> GrenadePayload {
    GrenadePayload::Shell {
        radius_dm: (shell.aoe_radius * 10.0).round().clamp(0.0, 65535.0) as u16,
        damage: shell.cycle.damage.round().clamp(0.0, 65535.0) as u16,
    }
}

/// Turn the gun of `sq` onto `target`; whether it points there within `facing_deg`.
///
/// A turret (`facing_angle` 360) turns alone. A hull turns at its retail rate, a crew swings
/// its gun round as `step_movement` does ([`crate::team_weapon_pivot_rad`]).
pub(crate) fn lay_gun(sq: &mut Squad, target: (f32, f32), facing_deg: f32) -> bool {
    let yaw = (target.0 - sq.x).patan2(target.1 - sq.z);
    if sq.role.is_vehicle() {
        if facing_deg >= TURRET_ONLY_FACING_DEG && sq.turret_traverse_rad_per_sec() > 0.0 {
            return crate::vehicles::vehicle_facing::aim_vehicle_gun(sq, yaw);
        }
        crate::vehicles::vehicle_facing::face_or_turn(sq, yaw);
        sq.turret_yaw = sq.facing_yaw;
    } else if sq.role == SquadRole::AtGun {
        let off = wrap_angle(yaw - sq.facing_yaw).abs();
        sq.desired_facing = (off > facing_deg.max(LAID_MIN_DEG).to_radians()).then_some(yaw);
        return sq.desired_facing.is_none();
    } else {
        crate::vehicles::vehicle_facing::face_or_turn(sq, yaw);
        sq.turret_yaw = sq.facing_yaw;
    }
    wrap_angle(yaw - sq.facing_yaw).abs() <= facing_deg.max(LAID_MIN_DEG).to_radians()
}
