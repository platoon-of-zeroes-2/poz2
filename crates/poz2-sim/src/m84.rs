//! Milestone 84 (BUG-472 to BUG-478): JD's playtest fixes in the sim.
//!
//! Every number below was read from the installed retail archive (`AttribArchive.sga`,
//! patch 4.0.24336.0) unless its comment says it is a sim choice.
//!
//! * **Sandbags (BUG-472).** A sandbag wall ordered through
//!   [`crate::SimCommand::BuildFieldDefense`] took a flat 7 s whoever built it. It now costs
//!   the builder's own retail `cost_ext/time_cost/time_seconds` (Pioneers'
//!   `german_sandbag_fence` 45, Grenadiers' 60, Sappers' and Infantry Sections' 68,
//!   Riflemen's 90, Conscripts' 108) worked per man at the retail builder rate
//!   ([`crate::m58::retail_builder_rate`]): four Pioneers raise it in 11.7 s, two in 22.8 s.
//! * **Hulls (BUG-473).** No soldier stands inside a tank hull: neither a battle wreck (its
//!   own retail `wrecked_*` simbox, not the Sherman's for every hull) nor a wreck the map
//!   places (its footprint in the compiled impassability grid). [`SimWorld::m84_clear_of_hulls`]
//!   moves a spot out to [`SOLDIER_HULL_CLEARANCE_M`] beyond the hull; formation slots,
//!   cover snaps and the soldiers of every halted squad go through it.
//! * **Snares (BUG-474).** A snare whose wind-up has begun follows its target out to
//!   the cast range plus [`SNARE_LEASH_EXTRA_M`] (never less than the weapon's own reach):
//!   a vehicle that backs out of cast range during the wind-up is still hit. A target that
//!   gets beyond the leash, a dead or retreating thrower call it off unpaid.
//! * **Wrecks and mortars (BUG-475).** An indirect-fire shell (mortars, howitzers, rocket
//!   artillery, off-map shells) deals [`WRECK_INDIRECT_DAMAGE_MULT`] of its blast to a
//!   hull: a Sherman hull (270 hit points, armour 67) takes dozens of mortar shells, not two.
//! * **Infantry Sections (BUG-476).** Retail `tommy_squad_mp` (`_flame`, `_recon`,
//!   `_tank_hunter`) `squad_action_apply_ext`: out of light, heavy and garrison cover the
//!   rifle (`hardpoint_01`) cools down x1.2 and reloads x1.4; in cover the soldiers take
//!   x0.938 received accuracy (`tommy_squad_mp`, `_tank_hunter`). The Assault Section
//!   upgrade drops both. Before M84 the sim applied neither.
//! * **Universal Carrier arc (BUG-477).** The carrier's hull weapons (stock gun, Vickers K,
//!   Wasp) lay only [`UC_FORWARD_HALF_ARC_DEG`] either side of the nose; a halted carrier
//!   turns its hull onto a target outside it, one on the move holds its fire.
//! * **Crew Repair (BUG-478).** Retail `uec_self_repair` (`_improved` at Vet 3): usable only
//!   when damaged; for its 15 s the carrier stands with its guns off and heals 2 hit points
//!   a second (4 improved), 8 (16) once out of combat for 3 s; a hit no longer calls it off,
//!   a move or retreat order does. At the end it mends a destroyed engine.

use std::collections::BTreeMap;

use crate::pathing::segment_in_box;
use crate::*;

// ---------------------------------------------------------------------------------------
// BUG-472: sandbags
// ---------------------------------------------------------------------------------------

/// `german_sandbag_fence__construction__` `time_seconds` (the Pioneers'), for a builder whose
/// menu has no sandbags of its own.
pub const SANDBAG_FALLBACK_BUILDER_SECS: f32 = 45.0;

impl SimWorld {
    /// BUG-472: the builder-seconds of the sandbag wall `squad_id` raises: its own retail
    /// menu's row, else its army's engineers', with the owner's bulletins.
    pub(crate) fn m84_sandbag_builder_secs(&self, player_id: PlayerId, squad_id: SquadId) -> f32 {
        use crate::m25_constructions::{ConstructionRuntime as R, construction_runtime};
        let is_sandbag = |ebp: &str| construction_runtime(ebp) == R::Field(FieldDefenseKind::Sandbags);
        let own = self
            .squad_retail_constructions(squad_id)
            .into_iter()
            .find(|v| is_sandbag(&v.spec.ebp))
            .map(|v| v.build_secs);
        if let Some(secs) = own {
            return secs;
        }
        let Some(faction) = self.players.get(player_id as usize).map(|p| p.faction) else {
            return SANDBAG_FALLBACK_BUILDER_SECS;
        };
        let builder = crate::m25_constructions::retail_builder_sbps(faction);
        self.stats
            .retail_constructions
            .iter()
            .find(|r| r.builder_sbps == builder && is_sandbag(&r.spec.ebp))
            .map(|r| self.retail_construction_terms(player_id, &r.spec).3)
            .unwrap_or_else(|| self.field_defense_terms(player_id, FieldDefenseKind::Sandbags).1)
    }
}

// ---------------------------------------------------------------------------------------
// BUG-473: soldiers stay out of tank hulls
// ---------------------------------------------------------------------------------------

/// How far beyond a hull a soldier's centre stays (m): a crouching soldier's half width
/// plus a hand's breadth (sim choice).
pub const SOLDIER_HULL_CLEARANCE_M: f32 = 0.45;
/// A map wreck's footprint is the compiled grid's blocked cells; its true edge may lie up
/// to half a cell beyond them, so a soldier keeps this much more clear of those cells (m).
pub const MAP_HULL_CELL_SLACK_M: f32 = 0.5;
/// Farthest a soldier is moved to clear a hull (m).
const HULL_PUSH_MAX_M: f32 = 6.0;
/// Step of the search for a clear spot (m).
const HULL_PUSH_STEP_M: f32 = 0.15;

/// The hull of a vehicle wreck a soldier must stay out of.
#[derive(Debug, Clone, PartialEq)]
pub enum Hull {
    /// A battle wreck, or a wreck the map places (BUG-640, M87): an oriented box,
    /// `half_len` along `yaw`'s forward.
    Box {
        x: f32,
        z: f32,
        yaw: f32,
        half_len: f32,
        half_width: f32,
    },
    /// The blocked grid cells at a wreck the map places: their centres, each `half` (m)
    /// from its edge. Two in three map wrecks block no cell at all, so the box above is
    /// what keeps soldiers out of the hull; these cells are kept clear of besides.
    Cells {
        x: f32,
        z: f32,
        half: f32,
        cells: Vec<(f32, f32)>,
    },
}

impl Hull {
    pub(crate) fn centre(&self) -> (f32, f32) {
        match self {
            Hull::Box { x, z, .. } | Hull::Cells { x, z, .. } => (*x, *z),
        }
    }

    /// The corners of the hull, `clear` (m) out from it.
    pub(crate) fn corners(&self, clear: f32) -> [(f32, f32); 4] {
        match self {
            Hull::Box {
                x,
                z,
                yaw,
                half_len,
                half_width,
            } => {
                let (s, c) = yaw.sin_cos();
                let (a, b) = (half_len + clear, half_width + clear);
                [(a, b), (a, -b), (-a, -b), (-a, b)]
                    .map(|(a, b)| (x + s * a + c * b, z + c * a - s * b))
            }
            Hull::Cells { half, cells, .. } => {
                let r = half + MAP_HULL_CELL_SLACK_M + clear;
                let far = f32::INFINITY;
                let (x0, x1, z0, z1) = cells.iter().fold((far, -far, far, -far), |b, c| {
                    (b.0.min(c.0), b.1.max(c.0), b.2.min(c.1), b.3.max(c.1))
                });
                [
                    (x1 + r, z1 + r),
                    (x1 + r, z0 - r),
                    (x0 - r, z0 - r),
                    (x0 - r, z1 + r),
                ]
            }
        }
    }

    /// Whether the straight way `a → b` leads through this hull or within `clear` of it.
    pub(crate) fn hit_by(&self, a: (f32, f32), b: (f32, f32), clear: f32) -> bool {
        match self {
            Hull::Box {
                x,
                z,
                yaw,
                half_len,
                half_width,
            } => {
                let (s, c) = yaw.sin_cos();
                let local = |p: (f32, f32)| {
                    let (dx, dz) = (p.0 - x, p.1 - z);
                    (dx * s + dz * c, dx * c - dz * s)
                };
                let half = (half_len + clear, half_width + clear);
                segment_in_box(local(a), local(b), half)
            }
            Hull::Cells { half, cells, .. } => {
                let r = half + MAP_HULL_CELL_SLACK_M + clear;
                cells.iter().any(|&(cx, cz)| {
                    segment_in_box((a.0 - cx, a.1 - cz), (b.0 - cx, b.1 - cz), (r, r))
                })
            }
        }
    }

    /// Whether a soldier at `(px, pz)` stands in this hull or within `clear` of it.
    pub fn clips(&self, px: f32, pz: f32, clear: f32) -> bool {
        match self {
            Hull::Box {
                x,
                z,
                yaw,
                half_len,
                half_width,
            } => {
                let (dx, dz) = (px - x, pz - z);
                let (s, c) = yaw.sin_cos();
                let a = dx * s + dz * c;
                let b = dx * c - dz * s;
                a.abs() < half_len + clear && b.abs() < half_width + clear
            }
            Hull::Cells { half, cells, .. } => {
                let r = half + MAP_HULL_CELL_SLACK_M + clear;
                cells
                    .iter()
                    .any(|&(cx, cz)| (px - cx).abs() < r && (pz - cz).abs() < r)
            }
        }
    }
}

/// Half extents `(along the hull, across it)` of a battle wreck: its retail `wrecked_*`
/// simbox, the Sherman's for a hull the table does not know.
pub fn wreck_hull_half_extents(w: &TankWreck) -> (f32, f32) {
    let profile = crate::m44::wreck_profile(&w.retail_squad, &w.display_name);
    poz2_map::retail_vehicle_prop(profile.wreck_ebp)
        .map(|p| (p.half_len, p.half_width))
        .unwrap_or((
            crate::m44::WRECK_HULL_HALF_LEN_M,
            crate::m44::WRECK_HULL_HALF_WIDTH_M,
        ))
}

/// BUG-473: `(px, pz)`, or the nearest spot outside every hull in `hulls` (with
/// [`SOLDIER_HULL_CLEARANCE_M`]) that a soldier may stand on. The search starts straight
/// away from the hull's centre and widens round it.
pub(crate) fn clear_of(nav: &NavGrid, hulls: &[Hull], px: f32, pz: f32) -> (f32, f32) {
    clear_of_where(nav, hulls, (px, pz), |_| true)
}

/// [`clear_of`] among the spots where a soldier may `stand`.
pub(crate) fn clear_of_where(
    nav: &NavGrid,
    hulls: &[Hull],
    (px, pz): (f32, f32),
    stand: impl Fn((f32, f32)) -> bool,
) -> (f32, f32) {
    let clear = SOLDIER_HULL_CLEARANCE_M;
    let Some(hit) = hulls.iter().find(|h| h.clips(px, pz, clear)) else {
        return (px, pz);
    };
    let free = |(x, z): (f32, f32)| {
        !hulls.iter().any(|h| h.clips(x, z, clear))
            && !nav.is_blocked_world_for(x, z, NavAgent::Infantry)
            && stand((x, z))
    };
    nearest_free(hit, (px, pz), free)
        .or_else(|| crate::m87::out_of_hulls(nav, hulls, (px, pz)))
        .unwrap_or((px, pz))
}

/// The nearest spot to `(px, pz)` that is `free`: straight away from the middle of `hull`
/// first, then farther and farther round to either side.
pub(crate) fn nearest_free(
    hull: &Hull,
    (px, pz): (f32, f32),
    free: impl Fn((f32, f32)) -> bool,
) -> Option<(f32, f32)> {
    let (hx, hz) = hull.centre();
    let away = if dist_sq(px, pz, hx, hz) > 1e-6 {
        (px - hx).atan2(pz - hz)
    } else {
        0.0
    };
    let steps = (HULL_PUSH_MAX_M / HULL_PUSH_STEP_M) as i32;
    for k in 1..=steps {
        let d = k as f32 * HULL_PUSH_STEP_M;
        for turn in [
            0.0f32,
            0.4,
            -0.4,
            0.8,
            -0.8,
            1.2,
            -1.2,
            1.6,
            -1.6,
            2.2,
            -2.2,
            std::f32::consts::PI,
        ] {
            let (s, c) = (away + turn).sin_cos();
            let at = (px + s * d, pz + c * d);
            if free(at) {
                return Some(at);
            }
        }
    }
    None
}

/// A map wreck or parked vehicle that gives cover, as BUG-473 needs it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MapHullProp {
    pub entity_id: u32,
    pub x: f32,
    pub z: f32,
    /// Heading of the hull (BUG-640): `half_len` lies along it.
    pub yaw: f32,
    pub half_len: f32,
    pub half_width: f32,
}

impl SimWorld {
    fn m84_scan_map_hull_props(&self) -> Vec<MapHullProp> {
        self.map
            .map_vehicle_props()
            .into_iter()
            .filter(|p| p.cover_level > 0)
            .map(|p| MapHullProp {
                entity_id: p.entity_id,
                x: p.x,
                z: p.z,
                yaw: p.yaw,
                half_len: p.half_len,
                half_width: p.half_width,
            })
            .collect()
    }

    /// The map's cover-giving vehicle props (scanned once, then kept).
    pub(crate) fn m84_map_hull_props(&self) -> std::sync::Arc<Vec<MapHullProp>> {
        match &self.m84.map_hull_props {
            Some(p) => p.clone(),
            None => std::sync::Arc::new(self.m84_scan_map_hull_props()),
        }
    }

    /// BUG-473: hull `(half along, half across)` of battle wreck `wreck_id`.
    pub fn wreck_hull_extents(&self, wreck_id: u32) -> Option<(f32, f32)> {
        self.wrecks
            .iter()
            .find(|w| w.id == wreck_id)
            .map(wreck_hull_half_extents)
    }

    /// The hulls of the wrecks within `reach` (m) of `(x, z)`: battle wrecks, which the nav
    /// grid knows nothing of, and the ones the map places, most of which block no cell of
    /// it either (BUG-640, M87).
    pub(crate) fn m84_wreck_hulls_near(&self, x: f32, z: f32, reach: f32) -> Vec<Hull> {
        let mut out = self.m87_map_wreck_boxes_near(x, z, reach);
        out.extend(self.battle_wreck_boxes_near(x, z, reach));
        out
    }

    fn battle_wreck_boxes_near(
        &self,
        x: f32,
        z: f32,
        reach: f32,
    ) -> impl Iterator<Item = Hull> + '_ {
        self.wrecks
            .iter()
            .filter_map(move |w| {
                let (half_len, half_width) = wreck_hull_half_extents(w);
                let r = reach + half_len.hypot(half_width);
                (dist_sq(x, z, w.x, w.z) <= r * r).then_some(Hull::Box {
                    x: w.x,
                    z: w.z,
                    yaw: w.yaw,
                    half_len,
                    half_width,
                })
            })
    }

    /// BUG-473: every vehicle hull within `reach` (m) of `(x, z)`.
    pub fn m84_hulls_near(&self, x: f32, z: f32, reach: f32) -> Vec<Hull> {
        let mut out = self.m84_wreck_hulls_near(x, z, reach);
        let (gw, _) = self.nav.dims();
        let cell = (self.playable_width / gw.max(1) as f32).max(0.25);
        let props = self.m84_map_hull_props();
        for p in props.iter() {
            if self.destroyed_props.contains(&p.entity_id) {
                continue;
            }
            let span = p.half_len.hypot(p.half_width) + cell;
            let r = reach + span;
            if dist_sq(x, z, p.x, p.z) > r * r {
                continue;
            }
            let (c0, r0) = self.nav.cell_at(p.x - span, p.z - span);
            let (c1, r1) = self.nav.cell_at(p.x + span, p.z + span);
            let mut cells = Vec::new();
            for cz in r0..=r1 {
                for cx in c0..=c1 {
                    let (wx, wz) = self.nav.cell_center(cx, cz);
                    if dist_sq(wx, wz, p.x, p.z) <= span * span
                        && self.nav.is_blocked_world_for(wx, wz, NavAgent::Infantry)
                    {
                        cells.push((wx, wz));
                    }
                }
            }
            if !cells.is_empty() {
                out.push(Hull::Cells {
                    x: p.x,
                    z: p.z,
                    half: cell * 0.5,
                    cells,
                });
            }
        }
        out
    }

    /// BUG-473: [`clear_of`] on this world's ground.
    pub(crate) fn m84_clear_of(&self, hulls: &[Hull], px: f32, pz: f32) -> (f32, f32) {
        clear_of(&self.nav, hulls, px, pz)
    }

    /// BUG-473: [`Self::m84_clear_of`] against every hull near `(px, pz)`.
    pub fn m84_clear_of_hulls(&self, px: f32, pz: f32) -> (f32, f32) {
        let hulls = self.m84_hulls_near(px, pz, SOLDIER_HULL_CLEARANCE_M + 1.0);
        self.m84_clear_of(&hulls, px, pz)
    }

    /// BUG-473: formation slots moved out of hulls.
    pub(crate) fn m84_slots_clear_of_hulls(
        &self,
        x: f32,
        z: f32,
        mut slots: Vec<FormationSlot>,
    ) -> Vec<FormationSlot> {
        let reach = slots
            .iter()
            .map(|s| dist_sq(s.x, s.z, x, z).sqrt())
            .fold(0.0f32, f32::max)
            + 2.0;
        let hulls = self.m84_hulls_near(x, z, reach);
        if hulls.is_empty() {
            return slots;
        }
        let mut spots: Vec<_> = slots.iter().map(|s| (s.x, s.z)).collect();
        crate::m87::spots_clear_of_hulls(&self.nav, &hulls, &mut spots);
        for (s, at) in slots.iter_mut().zip(spots) {
            (s.x, s.z) = at;
        }
        slots
    }

    /// BUG-473: the map's vehicle props, found on the first tick and kept.
    pub(crate) fn m84_know_map_hulls(&mut self) {
        if self.m84.map_hull_props.is_none() {
            self.m84.map_hull_props = Some(std::sync::Arc::new(self.m84_scan_map_hull_props()));
        }
    }
}

// ---------------------------------------------------------------------------------------
// BUG-474: snare leash
// ---------------------------------------------------------------------------------------

/// How far past its cast range a snare whose wind-up has begun still reaches its target
/// (m; sim reading of retail's wind-up, which no backing vehicle escapes).
pub const SNARE_LEASH_EXTRA_M: f32 = 12.0;

/// The snare being released this tick: its locked target and leash (m).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SnareRelease {
    pub target: Option<SquadId>,
    pub leash_m: f32,
}

impl SimWorld {
    /// BUG-474: the leash (m) of the snare `squad_id` winds up: cast range (the kit
    /// ability's `range_max`, else the squad's retail snare's, with bulletins) plus
    /// [`SNARE_LEASH_EXTRA_M`], never short of the snare weapon's own reach.
    pub fn snare_leash_m(
        &self,
        squad_id: SquadId,
        kit: Option<&crate::squad_kits::RetailAbilitySpec>,
    ) -> f32 {
        let Some(sq) = self.squads.get(&squad_id) else {
            return SNARE_LEASH_EXTRA_M;
        };
        let faction = self
            .players
            .get(sq.owner as usize)
            .map_or(sq.origin_faction, |p| p.faction);
        let snare = kit
            .and_then(|k| crate::stats::retail_at_snare(&k.stem))
            .copied()
            .unwrap_or(*crate::stats::retail_at_snare_for_squad(
                faction,
                &sq.retail_squad,
            ));
        let cast = kit
            .map(|k| k.range_max)
            .filter(|r| *r > 0.0)
            .unwrap_or_else(|| {
                snare.range
                    * self.bulletin_target_mult(
                        sq.owner,
                        snare.ability,
                        BulletinStat::AbilityRange,
                    )
            });
        (cast + SNARE_LEASH_EXTRA_M).max(snare.weapon_range)
    }

    /// BUG-474: whether a wound-up snare of `thrower` still reaches `target` (alive, a
    /// vehicle, inside the leash).
    pub(crate) fn m84_snare_in_leash(
        &self,
        thrower: SquadId,
        target: SquadId,
        leash: f32,
    ) -> bool {
        let (Some(a), Some(t)) = (self.squads.get(&thrower), self.squads.get(&target)) else {
            return false;
        };
        t.models > 0 && t.role.is_vehicle() && dist_sq(a.x, a.z, t.x, t.z) <= leash * leash
    }
}

// ---------------------------------------------------------------------------------------
// BUG-475: wrecks shrug off indirect fire
// ---------------------------------------------------------------------------------------

/// Share of an indirect-fire blast a wreck's hull takes (sim reading of retail's armour 67
/// against mortar and artillery HE, whose penetration is a fraction of it).
pub const WRECK_INDIRECT_DAMAGE_MULT: f32 = 0.1;

/// BUG-475: the damage a hull takes from a blast of `damage`, `indirect` for mortars and
/// artillery.
pub fn wreck_blast_damage(damage: f32, indirect: bool) -> f32 {
    if indirect {
        damage * WRECK_INDIRECT_DAMAGE_MULT
    } else {
        damage
    }
}

// ---------------------------------------------------------------------------------------
// BUG-476: the Infantry Section's cover rule
// ---------------------------------------------------------------------------------------

/// `tommy_squad_mp` `squad_action_apply_ext`: `cooldown_weapon_modifier` on `hardpoint_01`
/// out of cover.
pub const SECTION_OPEN_COOLDOWN_MULT: f32 = 1.2;
/// ... and `reload_weapon_modifier`.
pub const SECTION_OPEN_RELOAD_MULT: f32 = 1.4;
/// `tommy_squad_mp` `received_accuracy_modifier` in light, heavy, garrison or trench cover.
pub const SECTION_COVER_RECEIVED_ACCURACY: f32 = 0.938;
/// The Assault Section package lifts both.
pub const SECTION_ASSAULT_PACKAGE: &str = "tommy_assault_package_upgrade_mp";

/// Retail squads with the out-of-cover fire penalty.
const SECTION_OPEN_PENALTY: [&str; 4] = [
    "tommy_squad_mp",
    "tommy_squad_flame_mp",
    "tommy_squad_recon_mp",
    "tommy_squad_tank_hunter_mp",
];
/// Retail squads with the in-cover received accuracy.
const SECTION_COVER_ARMOUR: [&str; 2] = ["tommy_squad_mp", "tommy_squad_tank_hunter_mp"];

impl SimWorld {
    fn m84_section_stem<'a>(&self, sq: &'a Squad) -> Option<&'a str> {
        if !sq.role.is_infantry() || sq.role.is_team_weapon() {
            return None;
        }
        let stem = if sq.retail_squad.is_empty() {
            let british = self
                .players
                .get(sq.owner as usize)
                .is_some_and(|p| p.faction == Faction::British);
            if british && sq.role == SquadRole::LineInfantry {
                "tommy_squad_mp"
            } else {
                return None;
            }
        } else {
            sq.retail_squad.as_str()
        };
        let assault = self
            .m23
            .squads
            .get(&sq.id)
            .is_some_and(|s| s.installed_kit_upgrades.contains(SECTION_ASSAULT_PACKAGE));
        (!assault).then_some(stem)
    }

    /// Whether `sq` counts as in cover for the Section rule: light, heavy or garrisoned.
    fn m84_in_cover(sq: &Squad) -> bool {
        sq.cover != CoverLevel::Open || sq.garrisoned_in.is_some()
    }

    /// BUG-476: `(cooldown, reload)` multipliers of `sq`'s primary weapon from the Infantry
    /// Section's retail cover rule (1.0 for everyone else, and in cover).
    pub fn section_fire_mults(&self, sq: &Squad) -> (f32, f32) {
        match self.m84_section_stem(sq) {
            Some(stem) if SECTION_OPEN_PENALTY.contains(&stem) && !Self::m84_in_cover(sq) => {
                (SECTION_OPEN_COOLDOWN_MULT, SECTION_OPEN_RELOAD_MULT)
            }
            _ => (1.0, 1.0),
        }
    }

    /// BUG-476: received accuracy of `sq` from the Section's cover rule.
    pub fn section_received_accuracy(&self, sq: &Squad) -> f32 {
        match self.m84_section_stem(sq) {
            Some(stem) if SECTION_COVER_ARMOUR.contains(&stem) && Self::m84_in_cover(sq) => {
                SECTION_COVER_RECEIVED_ACCURACY
            }
            _ => 1.0,
        }
    }
}

// ---------------------------------------------------------------------------------------
// BUG-477: the Universal Carrier fires ahead only
// ---------------------------------------------------------------------------------------

/// Half the arc (deg) either side of the nose in which the Universal Carrier lays its hull
/// weapons (sim choice at JD's word: retail tracks the Vickers K 45°, which reads as
/// firing sideways). The gun fires within the casemate fire cone of that, 20° in all.
pub const UC_FORWARD_HALF_ARC_DEG: f32 = 15.0;

/// BUG-477: whether `key` (lower-case `retail_squad display_name`, `_` for spaces) names a
/// Universal Carrier.
pub fn is_universal_carrier_key(key: &str) -> bool {
    key.contains("universal_carrier") || key.contains("bren_carrier")
}

// ---------------------------------------------------------------------------------------
// BUG-478: the Universal Carrier's Crew Repair
// ---------------------------------------------------------------------------------------

/// `uec_self_repair` `duration_time`.
pub const CREW_REPAIR_SECS: f32 = 15.0;
/// `uec_self_repair` `heal_action/amount` (per second) always, and the further amount once
/// out of combat (`required_not in_combat_since 3`).
pub const CREW_REPAIR_HP_PER_SEC: f32 = 2.0;
pub const CREW_REPAIR_CALM_HP_PER_SEC: f32 = 6.0;
/// `uec_self_repair_improved`: 4 and 12.
pub const CREW_REPAIR_IMPROVED_HP_PER_SEC: f32 = 4.0;
pub const CREW_REPAIR_IMPROVED_CALM_HP_PER_SEC: f32 = 12.0;
/// `in_combat_since` of the calm heal (s).
pub const CREW_REPAIR_CALM_SECS: f32 = 3.0;

/// BUG-478: whether `stem` is the Universal Carrier's Crew Repair.
pub fn is_crew_repair_stem(stem: &str) -> bool {
    matches!(stem, "uec_self_repair" | "uec_self_repair_improved")
}

/// A Crew Repair under way.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct CrewRepair {
    pub secs_left: f32,
    pub improved: bool,
}

impl SimWorld {
    /// BUG-478: Crew Repair seconds left on `squad_id`, while it repairs.
    pub fn crew_repair_secs_left(&self, squad_id: SquadId) -> Option<f32> {
        self.m84.crew_repairs.get(&squad_id).map(|r| r.secs_left)
    }

    /// BUG-478: retail requirement `required_in_state injured`: the hull is damaged.
    pub(crate) fn m84_crew_repair_allowed(&mut self, squad_id: SquadId) -> bool {
        let Some(sq) = self.squads.get(&squad_id) else {
            return false;
        };
        if sq.models == 0 || sq.retreating || self.m84.crew_repairs.contains_key(&squad_id) {
            return false;
        }
        if sq.total_hp() >= sq.max_hp() - 0.5 {
            let (x, z) = (sq.x, sq.z);
            self.push_ticker(x, z, "NO DAMAGE TO REPAIR", TickerKind::Bounce);
            return false;
        }
        true
    }

    /// BUG-478: begin Crew Repair (paid already): the carrier stops where it is.
    pub(crate) fn m84_start_crew_repair(&mut self, squad_id: SquadId, stem: &str) {
        let Some(sq) = self.squads.get_mut(&squad_id) else {
            return;
        };
        sq.waypoints.clear();
        sq.target_pos = None;
        sq.cur_speed = 0.0;
        sq.order = OrderKind::None;
        let (x, z) = (sq.x, sq.z);
        self.m84.crew_repairs.insert(
            squad_id,
            CrewRepair {
                secs_left: CREW_REPAIR_SECS,
                improved: stem.ends_with("_improved"),
            },
        );
        self.push_ticker(x, z, "CREW REPAIRING", TickerKind::Xp);
    }

    /// BUG-478: an order that moves the carrier (`can_interrupt`) ends its Crew Repair.
    pub(crate) fn m84_cancel_repair_on_order(&mut self, player_id: PlayerId, cmd: &SimCommand) {
        use SimCommand as C;
        let id = match cmd {
            C::Move { squad_id, .. }
            | C::AttackMove { squad_id, .. }
            | C::Retreat { squad_id }
            | C::Capture { squad_id, .. }
            | C::Stop { squad_id } => *squad_id,
            _ => return,
        };
        if self.squads.get(&id).is_some_and(|s| s.owner == player_id)
            && self.m84.crew_repairs.remove(&id).is_some()
            && let Some(sq) = self.squads.get(&id)
        {
            let (x, z) = (sq.x, sq.z);
            self.push_ticker(x, z, "REPAIR STOPPED", TickerKind::Bounce);
        }
    }

    /// BUG-478: Crew Repairs heal; one ends after its 15 s, when the hull is whole (retail
    /// `injured` again), or when the carrier moves or retreats.
    pub(crate) fn m84_step_crew_repairs(&mut self) {
        if self.m84.crew_repairs.is_empty() {
            return;
        }
        let calm_ticks = (CREW_REPAIR_CALM_SECS * SIM_TICK_HZ as f32) as u64;
        let tick = self.tick;
        let ids: Vec<SquadId> = self.m84.crew_repairs.keys().copied().collect();
        for id in ids {
            let Some(rep) = self.m84.crew_repairs.get(&id).copied() else {
                continue;
            };
            let Some(sq) = self.squads.get_mut(&id) else {
                self.m84.crew_repairs.remove(&id);
                continue;
            };
            let moving = sq.target_pos.is_some() || !sq.waypoints.is_empty();
            if sq.models == 0 || sq.retreating || moving {
                let (x, z) = (sq.x, sq.z);
                self.m84.crew_repairs.remove(&id);
                if sq.models > 0 {
                    self.push_ticker(x, z, "REPAIR STOPPED", TickerKind::Bounce);
                }
                continue;
            }
            sq.cur_speed = 0.0;
            let calm = sq
                .last_combat_tick
                .is_none_or(|t| tick.saturating_sub(t) >= calm_ticks);
            let rate = match (rep.improved, calm) {
                (false, false) => CREW_REPAIR_HP_PER_SEC,
                (false, true) => CREW_REPAIR_HP_PER_SEC + CREW_REPAIR_CALM_HP_PER_SEC,
                (true, false) => CREW_REPAIR_IMPROVED_HP_PER_SEC,
                (true, true) => {
                    CREW_REPAIR_IMPROVED_HP_PER_SEC + CREW_REPAIR_IMPROVED_CALM_HP_PER_SEC
                }
            };
            let full = sq.hp_per_model;
            let mut left = rate * SIM_DT;
            for hp in &mut sq.model_hps {
                let add = (full - *hp).clamp(0.0, left);
                *hp += add;
                left -= add;
            }
            sq.current_model_hp = sq.model_hps.last().copied().unwrap_or(0.0);
            let whole = sq.model_hps.iter().all(|h| *h >= full - 0.01);
            let secs_left = rep.secs_left - SIM_DT;
            if whole || secs_left <= 0.0 {
                // `end_self_actions`: remove one critical, a destroyed engine first.
                if sq.engine_destroyed {
                    sq.engine_destroyed = false;
                } else if sq.engine_damaged {
                    sq.engine_damaged = false;
                    sq.engine_damaged_ticks = 0;
                }
                let (x, z) = (sq.x, sq.z);
                self.m84.crew_repairs.remove(&id);
                self.push_ticker(x, z, "CREW REPAIR DONE", TickerKind::Xp);
            } else if let Some(r) = self.m84.crew_repairs.get_mut(&id) {
                r.secs_left = secs_left;
            }
        }
    }
}

// ---------------------------------------------------------------------------------------
// State
// ---------------------------------------------------------------------------------------

/// Milestone 84 state.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct M84State {
    /// BUG-478: Crew Repairs under way.
    #[serde(default)]
    pub(crate) crew_repairs: BTreeMap<SquadId, CrewRepair>,
    /// BUG-479: the yard spot each squad retreating to its own HQ runs for.
    #[serde(default)]
    pub(crate) musters: BTreeMap<SquadId, (f32, f32)>,
    /// BUG-481: 25-pounder barrage rounds not fired yet.
    #[serde(default)]
    pub(crate) base_rounds: Vec<crate::m84b::BaseRound>,
    /// BUG-481: red signal smoke on 25-pounder targets.
    #[serde(default)]
    pub(crate) signal_smokes: Vec<crate::m84b::SignalSmoke>,
    /// BUG-474: the snare being released this tick.
    #[serde(skip)]
    pub(crate) release: Option<SnareRelease>,
    /// BUG-473: the map's vehicle props, scanned on the first tick.
    #[serde(skip)]
    pub(crate) map_hull_props: Option<std::sync::Arc<Vec<MapHullProp>>>,
}

impl SimWorld {
    /// Milestone 84 per-tick work.
    pub(crate) fn step_m84(&mut self) {
        self.m84_step_crew_repairs();
        self.m84_step_retreat_arrivals();
        self.m84_step_barrages();
    }

    /// Milestone 84 state hash.
    pub(crate) fn m84_hash(&self, h: &mut u64) {
        for (id, r) in &self.m84.crew_repairs {
            crate::m44::mix_u64(h, u64::from(*id));
            crate::m44::mix_u64(h, u64::from(r.secs_left.to_bits()) | (u64::from(r.improved) << 32));
        }
        self.m84b_hash(h);
    }
}
