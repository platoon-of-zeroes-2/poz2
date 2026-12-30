//! Milestone 20: retail crush tiers, hedgerow breaching and building corner scrapes.
//!
//! Every vehicle carries its retail `crush_ext/default_crush_mode` ([`Squad::crush_tier`]),
//! every map prop its `impass_ext` crush tier ([`poz2_map::CoverObject::crush_tier`]).
//! A vehicle crushes the props at or below its class; heavier ones stop it. Hedgerows
//! (`wild_hedge_*`, 350 HP) only give way to `crush_heavy` tanks, satchel charges, or
//! enough cannon fire.

use poz2_map::portable_math::PortableMath;
use crate::garrison::house_footprints::HouseBox;
use crate::*;
use crate::abilities::ability_orders::BlastArmor;
use crate::combat::structure_armor::band;
use crate::vehicles::vehicle_crush_table::retail_vehicle_crush;
use poz2_map::CrushTier;

/// A shell as the map's cover props take it: its damage before falloff, its area effect, and
/// what it does to armor.
pub(crate) struct PropBlast {
    pub damage: f32,
    pub radius: f32,
    pub aoe: stats::AoeProfile,
    pub armor: BlastArmor,
}

/// A crushing vehicle flattens props whose centre line is this close to its hull centre (m).
pub const CRUSH_PROP_RADIUS_M: f32 = 3.2;
/// A heavy tank crushes a hedgerow segment (or tank trap) when its hull centre comes this
/// close to the segment's centre line: half a heavy tank's hull width (m). Retail hedgerows
/// are about 6 m segments laid 5 m apart, so crushing one opens a passable gap of 4-5 m.
pub const HEDGEROW_CRUSH_CONTACT_M: f32 = 1.8;
/// A satchel or demolition charge blows open every prop line within this distance (m):
/// one to three hedgerow segments, a 4-14 m breach.
pub const DEMOLITION_BREACH_RADIUS_M: f32 = 3.0;
/// A tank rubbing along a house chips this much off it per scrape.
pub const BUILDING_SCRAPE_DAMAGE: f32 = 30.0;
/// One scrape per building per this many seconds.
pub const BUILDING_SCRAPE_COOLDOWN_SECS: f32 = 1.5;
/// A hull this near to a wall counts as rubbing it (m).
pub const BUILDING_SCRAPE_MARGIN_M: f32 = 0.6;
/// Cosine between the way a hull drives and the way into the house above which it presses
/// against the wall (about 5 degrees off the line of the wall or steeper).
const BUILDING_SCRAPE_MIN_PRESS: f32 = 0.08;

/// Retail `crush_ext/default_crush_mode` of a vehicle ([`RETAIL_VEHICLE_CRUSH`]).
///
/// The Goliath is `crush_off` in retail and flattens nothing. Here it keeps the lightest class:
/// path planning knows no vehicle that a garden fence stops, so it would plan through what it
/// cannot drive over.
///
/// [`RETAIL_VEHICLE_CRUSH`]: crate::vehicles::vehicle_crush_table::RETAIL_VEHICLE_CRUSH
pub fn retail_vehicle_crush_tier(retail_squad: &str, display_name: &str) -> CrushTier {
    match retail_vehicle_crush(retail_squad) {
        Some(row) => row.tier.unwrap_or(CrushTier::Light),
        None => guessed_crush_tier(retail_squad, display_name),
    }
}

/// The class of a vehicle the game does not have (a mod's, or one named by hand in a test), by
/// parts of its name.
fn guessed_crush_tier(retail_squad: &str, display_name: &str) -> CrushTier {
    // data-driven-ok: squads without a retail blueprint.
    let key = format!("{retail_squad} {display_name}")
        .to_ascii_lowercase()
        .replace(['-', ' ', '.'], "_");
    const HEAVY: &[&str] = &[
        "pershing",
        "m26_",
        "churchill",
        "comet",
        "brummbar",
        "sturmpanzer",
        "elefant",
        "panther",
        "tiger",
        "is_2",
        "isu_152",
        "isu152",
        "kv_1",
        "kv_2",
        "kv_8",
        "bulldozer",
    ];
    const MEDIUM: &[&str] = &[
        "panzer_iii",
        "panzer_iv",
        "pz_iv",
        "stug",
        "jagdpanzer",
        "hetzer",
        "ostwind",
        "t_34",
        "t34",
        "su_76",
        "su_85",
        "sherman",
        "firefly",
        "m10_",
        "m10",
        "m36",
        "jackson",
        "priest",
        "m7b1",
        "sexton",
        "cromwell",
        "centaur",
        "valentine",
    ];
    if HEAVY.iter().any(|k| key.contains(k)) {
        CrushTier::Heavy
    } else if MEDIUM.iter().any(|k| key.contains(k)) {
        CrushTier::Medium
    } else {
        CrushTier::Light
    }
}

/// Retail `crush_ext/ice_damage`: what a vehicle's weight deals to ice it stands on. For a
/// vehicle the game does not have, the usual value of its crush class.
pub fn retail_vehicle_ice_damage(retail_squad: &str, display_name: &str) -> f32 {
    if let Some(row) = retail_vehicle_crush(retail_squad) {
        return row.ice_damage;
    }
    match guessed_crush_tier(retail_squad, display_name) {
        CrushTier::Heavy | CrushTier::Uncrushable => 170.0,
        CrushTier::Medium => 110.0,
        CrushTier::Light => 55.0,
    }
}

impl Squad {
    /// Retail crush class of a vehicle ([`retail_vehicle_crush_tier`]); `None` for infantry
    /// and team weapons.
    pub fn crush_tier(&self) -> Option<CrushTier> {
        self.role
            .is_vehicle()
            .then(|| retail_vehicle_crush_tier(&self.retail_squad, &self.display_name))
    }

    /// Retail `crush_ext/ice_damage` of a vehicle, 0 for infantry.
    pub fn ice_weight_damage(&self) -> f32 {
        if self.role.is_vehicle() {
            retail_vehicle_ice_damage(&self.retail_squad, &self.display_name)
        } else {
            0.0
        }
    }
}

/// How a blast treats map props ([`SimWorld::terrain_blast`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TerrainBlastKind {
    /// Grenades, mortars, artillery, tank HE and cannon shells: light and medium props
    /// break, hedgerows and heavy walls lose hitpoints.
    Explosive,
    /// Satchel and demolition charges: everything within [`DEMOLITION_BREACH_RADIUS_M`]
    /// is blown open, hedgerows included.
    Demolition,
}

impl SimWorld {
    /// A vehicle of class `crusher` rolls over `(x, z)`: flatten the props it crushes and
    /// re-open the nav cells under them. Returns the destroyed entity ids.
    #[cfg(test)]
    pub(crate) fn crush_props_under(&mut self, x: f32, z: f32, crusher: CrushTier) -> Vec<u32> {
        let mut crushed = self.crush_props_within(x, z, crusher, CRUSH_PROP_RADIUS_M);
        // Milestone 64c (BUG-219): retail solid props (barbed wire, lamps, campfires) go
        // under any hull heavy enough for them.
        crushed.extend(self.crush_solids_under(x, z, crusher));
        crushed
    }

    /// The cover props a hull of class `crusher` centred on `(x, z)` flattens: light and
    /// medium ones within `radius`, hedgerows where the tracks roll into them. Re-opens the
    /// nav cells under them and returns their entity ids.
    pub(crate) fn crush_props_within(
        &mut self,
        x: f32,
        z: f32,
        crusher: CrushTier,
        radius: f32,
    ) -> Vec<u32> {
        let (pw, ph) = (self.playable_width, self.playable_height);
        // Fences, bushes, walls and sandbags go under the hull's whole footprint; heavy
        // props (hedgerows, tank traps) only where the tracks actually roll into them.
        // Read-only first: the map is shared with replay keyframes, so only a real crush
        // takes the copy-on-write path.
        if !self.cover_objects_within(x, z, radius.max(HEDGEROW_CRUSH_CONTACT_M)) {
            return Vec::new();
        }
        let mut crushed = self.map_mut().cover.crush_objects_near(
            x,
            z,
            radius,
            crusher.min(CrushTier::Medium),
            pw,
            ph,
        );
        let hedges_before = self.count_hedgerows_near(x, z, radius);
        if crusher >= CrushTier::Heavy {
            crushed.extend(self.map_mut().cover.crush_objects_near(
                x,
                z,
                HEDGEROW_CRUSH_CONTACT_M,
                crusher,
                pw,
                ph,
            ));
        }
        if !crushed.is_empty() {
            self.nav
                .restamp_cover_near(&self.map.cover.objects, x, z, radius);
            if hedges_before > self.count_hedgerows_near(x, z, radius) {
                self.push_ticker(x, z, "HEDGEROW CRUSHED!", TickerKind::Critical);
            }
            self.destroyed_props.extend(crushed.iter().copied());
        }
        crushed
    }

    /// A vehicle of class `crusher` rolls over `(x, z)`: flatten the retail solid props it
    /// is heavy enough for ([`crate::NavGrid::crush_solids_near`]) and tell the renderer.
    /// Unlike fences, these go under a wheeled car too: every retail vehicle is at least
    /// `crush_light`, and map barbed wire carries no crush flag at all.
    #[cfg(test)]
    pub(crate) fn crush_solids_under(&mut self, x: f32, z: f32, crusher: CrushTier) -> Vec<u32> {
        let flattened = self.nav.crush_solids_near(x, z, crusher);
        self.destroyed_props.extend(flattened.iter().copied());
        flattened
    }

    /// The map for writing. Clones it first when a replay keyframe still shares it.
    pub(crate) fn map_mut(&mut self) -> &mut ScenarioMap {
        std::sync::Arc::make_mut(&mut self.map)
    }

    /// Whether any cover object's footprint lies within `radius` of `(x, z)`.
    fn cover_objects_within(&self, x: f32, z: f32, radius: f32) -> bool {
        self.map
            .cover
            .objects
            .iter()
            .any(|o| o.distance_to_box(x, z) <= radius)
    }

    fn count_hedgerows_near(&self, x: f32, z: f32, radius: f32) -> usize {
        self.map
            .cover
            .objects
            .iter()
            .filter(|o| o.is_heavy_hedgerow() && o.distance_to_line(x, z) <= radius)
            .count()
    }

    /// Wear the map's cover props down with `shell` going off at `(x, z)`: each takes the
    /// shell's damage at its own distance, against its own retail armor, and goes at the
    /// share of its hitpoints where retail's `world_object_destroy` critical kills it.
    fn shell_map_cover(
        &mut self,
        x: f32,
        z: f32,
        shell: &PropBlast,
    ) -> poz2_map::CoverDamageReport {
        let near: BTreeSet<u32> = self
            .map
            .cover
            .objects
            .iter()
            .filter(|o| o.destructible && o.distance_to_box(x, z) <= shell.radius)
            .map(|o| o.entity_id)
            .collect();
        if near.is_empty() {
            return Default::default();
        }
        let traits: BTreeMap<u32, poz2_map::PropDurability> = self
            .map
            .placed_entities
            .iter()
            .filter(|e| near.contains(&e.id))
            .filter_map(|e| Some((e.id, poz2_map::retail_prop_durability(&e.ebp_name)?)))
            .collect();
        let (tick, pw, ph) = (self.tick, self.playable_width, self.playable_height);
        let salt = 0x7600_0000 ^ x.to_bits() ^ z.to_bits().rotate_left(13);
        self.map_mut()
            .cover
            .wear_objects_near(x, z, shell.radius, pw, ph, |o, gap| {
                let prop = traits.get(&o.entity_id).copied().unwrap_or_default();
                let pen = band(shell.armor.pen, &shell.aoe, gap, shell.radius);
                let ratio = penetration_ratio(pen, prop.armor);
                let through = shot_penetrates(det_roll(tick, o.entity_id, salt), ratio);
                let share = if through { 1.0 } else { shell.armor.chip };
                let dealt = shell.damage * shell.aoe.falloff(gap, shell.radius) * share;
                if dealt > 0.0 && o.hp - dealt <= o.max_hp * prop.break_share {
                    o.hp
                } else {
                    dealt
                }
            })
    }

    /// A blast at `(x, z)` hits the terrain: map props ([`TerrainBlastKind`]) and, on
    /// winter maps, the ice ([`SimWorld::damage_ice_near`]). `damage` is the blast's
    /// full damage; hedgerows and heavy walls lose that many hitpoints.
    pub(crate) fn terrain_blast(
        &mut self,
        x: f32,
        z: f32,
        radius: f32,
        damage: f32,
        kind: TerrainBlastKind,
        source: Option<&DamageSource>,
    ) {
        self.terrain_blast_with(x, z, radius, damage, kind, source, None);
    }

    /// [`Self::terrain_blast`], with the `shell` as cover props take it. Without one every
    /// prop in reach loses the full `damage`.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn terrain_blast_with(
        &mut self,
        x: f32,
        z: f32,
        radius: f32,
        damage: f32,
        kind: TerrainBlastKind,
        source: Option<&DamageSource>,
        shell: Option<PropBlast>,
    ) {
        let (pw, ph) = (self.playable_width, self.playable_height);
        let reach = (radius * 0.9)
            .max(DEMOLITION_BREACH_RADIUS_M)
            .max(shell.as_ref().map_or(0.0, |s| s.radius));
        let hedges: BTreeSet<u32> = self
            .map
            .cover
            .objects
            .iter()
            .filter(|o| o.is_heavy_hedgerow() && o.distance_to_box(x, z) <= reach)
            .map(|o| o.entity_id)
            .collect();
        let worn = match &shell {
            Some(shell) => self.shell_map_cover(x, z, shell),
            None if self.cover_objects_within(x, z, radius * 0.9) => self
                .map_mut()
                .cover
                .damage_objects_near(x, z, radius * 0.9, damage, pw, ph),
            None => Default::default(),
        };
        let mut gone = worn.destroyed;
        if kind == TerrainBlastKind::Demolition && self.cover_objects_within(x, z, reach) {
            gone.extend(self.map_mut().cover.breach_objects_near(
                x,
                z,
                DEMOLITION_BREACH_RADIUS_M.max(radius * 0.9),
                pw,
                ph,
            ));
        }
        if !gone.is_empty() {
            let reach = radius.max(DEMOLITION_BREACH_RADIUS_M).max(worn.reach);
            self.nav
                .restamp_cover_near(&self.map.cover.objects, x, z, reach);
            if gone.iter().any(|id| hedges.contains(id)) {
                self.push_ticker(x, z, "HEDGEROW BREACHED!", TickerKind::Critical);
            }
            self.destroyed_props.extend(gone);
        }
        // Milestone 64c (BUG-219): solid props with retail hitpoints (barbed wire, ruins,
        // campfires) lose them to the blast and open the ground once they are gone.
        let breach = kind == TerrainBlastKind::Demolition;
        let solid_reach = if breach {
            DEMOLITION_BREACH_RADIUS_M.max(radius * 0.9)
        } else {
            radius * 0.9
        };
        let solids_gone = self
            .nav
            .blast_solids_near(x, z, solid_reach, damage, breach);
        self.destroyed_props.extend(solids_gone);
        // A demolition charge rides on its own area blast, which already hit the ice.
        if kind == TerrainBlastKind::Explosive {
            self.damage_ice_near(x, z, radius, damage, source);
        }
    }

    /// Medium and heavy tanks that rub along a garrisonable house as they drive chip it
    /// ([`BUILDING_SCRAPE_DAMAGE`] every [`BUILDING_SCRAPE_COOLDOWN_SECS`] per house).
    ///
    /// Milestone 85 (BUG-599): with their hull, at its walls. The rim of the circle that keeps
    /// vehicles off the house counted as its wall, metres away from its long sides; and a tank
    /// that had it before its nose was slid along it, 0.3 m a tick, driving or not. One that
    /// turned on the spot glided off sideways at 2.4 m/s: an SU-85 a metre from its goal went
    /// 28 m round two houses. Hulls find their own way along a wall now ([`vehicle_drive`]).
    pub(crate) fn step_building_scrapes(&mut self) {
        let houses: Vec<HouseBox> = self
            .world_buildings
            .iter()
            .filter(|b| !b.destroyed && b.radius > 0.0)
            .map(HouseBox::of)
            .collect();
        if houses.is_empty() {
            return;
        }
        let cooldown_ticks = (BUILDING_SCRAPE_COOLDOWN_SECS * SIM_TICK_HZ as f32).round() as u64;
        let tick = self.tick;
        let mut scrapes: Vec<(u32, SquadId, f32, f32)> = Vec::new();
        for sq in self.squads.values() {
            if sq.models == 0
                || sq.garrisoned_in.is_some()
                || sq.boarded_in.is_some()
                || sq.cur_speed < 0.5
                || sq.hull_pivoting
                || !sq.crush_tier().is_some_and(|t| t >= CrushTier::Medium)
            {
                continue;
            }
            let at = (sq.x, sq.z);
            let hull = self.m85_hull_of(sq);
            let (half_width, half_len) = self.vehicle_hull_half(sq);
            let reach = half_width.phypot(half_len) + BUILDING_SCRAPE_MARGIN_M;
            let way = if vehicles::vehicle_facing::drives_reversed(sq) { -1.0 } else { 1.0 };
            let (fx, fz) = (sq.facing_yaw.psin() * way, sq.facing_yaw.pcos() * way);
            let touched = houses.iter().filter(|h| h.near(at, reach)).find(|h| {
                let into = h.away(at);
                // One that drives along the wall, or away from it, does not rub.
                -(fx * into.0 + fz * into.1) >= BUILDING_SCRAPE_MIN_PRESS
                    && (hull
                        .corners(0.0)
                        .iter()
                        .any(|p| h.gap(*p) <= BUILDING_SCRAPE_MARGIN_M)
                        || h.walls()
                            .iter()
                            .any(|p| hull.clips(p.0, p.1, BUILDING_SCRAPE_MARGIN_M)))
            });
            let Some(house) = touched else { continue };
            let ready = self
                .building_scrape_ready
                .get(&house.id)
                .is_none_or(|&t| tick >= t);
            if ready && !scrapes.iter().any(|s| s.0 == house.id) {
                scrapes.push((house.id, sq.id, sq.x, sq.z));
            }
        }
        for (bid, sid, x, z) in scrapes {
            self.building_scrape_ready
                .insert(bid, tick + cooldown_ticks);
            let source = self.squads.get(&sid).map(DamageSource::from_squad);
            // A heavy hull grinding into a wall caves that wall in (Milestone 26 breach).
            if self.squads.get(&sid).and_then(|s| s.crush_tier()) == Some(CrushTier::Heavy) {
                self.breach_house_wall(bid, x, z);
            }
            self.wear_house(bid, BUILDING_SCRAPE_DAMAGE, source.as_ref());
            self.push_ticker(x, z, "SCRAPE!", TickerKind::Bounce);
        }
    }
}

// ---- M25: heavy hedgerows block sight and direct fire ------------------------------

/// Each hedgerow segment counts this much longer at both ends for sight, so the joints
/// between neighbouring segments (laid end to end about 5 m apart) leave no see-through
/// seam (m).
pub const HEDGEROW_LOS_SEAM_M: f32 = 0.35;

/// One intact heavy hedgerow segment as a sight line: its centre line `a → b` and the
/// bounding box used to reject rays quickly.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub(crate) struct HedgeSeg {
    pub entity_id: u32,
    pub ax: f32,
    pub az: f32,
    pub bx: f32,
    pub bz: f32,
}

impl HedgeSeg {
    fn from_object(o: &poz2_map::CoverObject) -> Self {
        let h = o.half_len + HEDGEROW_LOS_SEAM_M;
        Self {
            entity_id: o.entity_id,
            ax: o.x - o.tangent_x * h,
            az: o.z - o.tangent_z * h,
            bx: o.x + o.tangent_x * h,
            bz: o.z + o.tangent_z * h,
        }
    }

    /// Whether the segment `(x0, z0) → (x1, z1)` crosses this hedge's centre line.
    fn crosses(&self, x0: f32, z0: f32, x1: f32, z1: f32) -> bool {
        if x0.max(x1) < self.ax.min(self.bx)
            || x0.min(x1) > self.ax.max(self.bx)
            || z0.max(z1) < self.az.min(self.bz)
            || z0.min(z1) > self.az.max(self.bz)
        {
            return false;
        }
        segments_cross((x0, z0), (x1, z1), (self.ax, self.az), (self.bx, self.bz))
    }
}

/// Proper or touching intersection of segments `p0 → p1` and `q0 → q1` in the plane.
pub(crate) fn segments_cross(
    p0: (f32, f32),
    p1: (f32, f32),
    q0: (f32, f32),
    q1: (f32, f32),
) -> bool {
    let r = (p1.0 - p0.0, p1.1 - p0.1);
    let s = (q1.0 - q0.0, q1.1 - q0.1);
    let denom = r.0 * s.1 - r.1 * s.0;
    if denom.abs() < 1e-9 {
        // Parallel: a ray running along a hedge never passes through it.
        return false;
    }
    let qp = (q0.0 - p0.0, q0.1 - p0.1);
    let t = (qp.0 * s.1 - qp.1 * s.0) / denom;
    let u = (qp.0 * r.1 - qp.1 * r.0) / denom;
    (0.0..=1.0).contains(&t) && (0.0..=1.0).contains(&u)
}

/// Cached [`HedgeSeg`]s with the map state they were built from. A stale cache (props
/// crushed or added since the last tick) is never used: [`SimWorld::hedgerow_blocks_los`]
/// scans the live props instead until the next refresh.
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub(crate) struct HedgerowLosCache {
    segs: Vec<HedgeSeg>,
    fingerprint: Option<(usize, usize, usize)>,
}

impl SimWorld {
    fn hedgerow_fingerprint(&self) -> (usize, usize, usize) {
        (
            std::sync::Arc::as_ptr(&self.map) as usize,
            self.map.cover.objects.len(),
            self.destroyed_props.len(),
        )
    }

    fn intact_heavy_hedgerows(&self) -> impl Iterator<Item = &poz2_map::CoverObject> + '_ {
        self.map
            .cover
            .objects
            .iter()
            .filter(|o| o.is_heavy_hedgerow() && !self.destroyed_props.contains(&o.entity_id))
    }

    /// Rebuild the hedgerow sight cache when the props changed (called once per tick).
    pub(crate) fn refresh_hedgerow_los_cache(&mut self) {
        let fp = self.hedgerow_fingerprint();
        if self.hedgerow_los.fingerprint == Some(fp) {
            return;
        }
        let segs = self
            .intact_heavy_hedgerows()
            .map(HedgeSeg::from_object)
            .collect();
        self.hedgerow_los = HedgerowLosCache {
            segs,
            fingerprint: Some(fp),
        };
    }

    /// Whether an intact heavy hedgerow (`wild_hedge_*`: infantry cannot cross it, only
    /// `crush_heavy` tanks, satchels, demolitions and cannon fire open it) stands between
    /// `(x0, z0)` and `(x1, z1)`. Retail hedgerows are sight blockers: nobody sees or
    /// shoots straight through one. Crushed or breached segments no longer block, so a
    /// gap opens sight and direct fire at once. Indirect fire (mortars, artillery,
    /// barrages, grenades) arcs over and ignores this.
    pub fn hedgerow_blocks_los(&self, x0: f32, z0: f32, x1: f32, z1: f32) -> bool {
        if self.hedgerow_los.fingerprint == Some(self.hedgerow_fingerprint()) {
            return self
                .hedgerow_los
                .segs
                .iter()
                .any(|h| h.crosses(x0, z0, x1, z1));
        }
        self.intact_heavy_hedgerows()
            .any(|o| HedgeSeg::from_object(o).crosses(x0, z0, x1, z1))
    }

    /// Where the line from `(x0, z0)` to `(x1, z1)` first meets a standing hedgerow.
    pub(crate) fn first_hedgerow_crossed(
        &self,
        x0: f32,
        z0: f32,
        x1: f32,
        z1: f32,
    ) -> Option<(f32, f32)> {
        let (rx, rz) = (x1 - x0, z1 - z0);
        self.intact_heavy_hedgerows()
            .map(HedgeSeg::from_object)
            .filter(|h| h.crosses(x0, z0, x1, z1))
            .map(|h| {
                let (sx, sz) = (h.bx - h.ax, h.bz - h.az);
                ((h.ax - x0) * sz - (h.az - z0) * sx) / (rx * sz - rz * sx)
            })
            .min_by(f32::total_cmp)
            .map(|t| (x0 + rx * t, z0 + rz * t))
    }

    /// Whether `shooter`'s weapon is blocked by a hedgerow, rubble or (BUG-267) a
    /// shot-blocking prop or wall piece on the line to `(x1, z1)`: direct fire only (mortars
    /// lob over), and never the PaK 43, whose retail weapon ignores shot blocking.
    pub fn hedgerow_blocks_direct_fire(&self, shooter: &Squad, x1: f32, z1: f32) -> bool {
        self.flat_shot_blocked(shooter, (x1, z1), || (x1, z1))
    }

    /// [`Self::hedgerow_blocks_direct_fire`] at a squad: a target that leans on a wall is on
    /// the side its men are on ([`Self::side_of_wall`]).
    pub fn direct_fire_blocked_at(&self, shooter: &Squad, target: &Squad) -> bool {
        self.flat_shot_blocked(shooter, (target.x, target.z), || self.side_of_wall(target))
    }

    /// `stand`: where what is at `at` stands against the shot-blocking props.
    fn flat_shot_blocked(
        &self,
        shooter: &Squad,
        at: (f32, f32),
        stand: impl Fn() -> (f32, f32),
    ) -> bool {
        !shooter.weapon.is_mortar
            && !crate::combat::shot_blockers::ignores_shot_blocking(shooter)
            && (self.hedgerow_blocks_los(shooter.x, shooter.z, at.0, at.1)
                || self.rubble_blocks_direct_fire(shooter.x, shooter.z, at.0, at.1)
                || {
                    let (from, to) = (self.side_of_wall(shooter), stand());
                    self.shot_blocker_between(from.0, from.1, to.0, to.1)
                })
    }
}
