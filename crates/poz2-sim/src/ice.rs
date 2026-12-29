//! Milestone 20: breakable winter ice.
//!
//! On a winter map (retail `.options` `uses_ice`, or a winter scenario) the water basins
//! the `H2OE/MARK` planes cover and the rivers the map paints as ice (`WLDI/TCVR`
//! `tp_z_ice`), where the impassability map lets units walk, are frozen:
//! [`IceCellState::SolidIce`] that infantry and vehicles cross. Explosions crack it (below
//! [`ICE_CRACK_FRACTION`] of [`ICE_CELL_HP`]) and shatter it into open water, which sinks
//! whatever stands on it and blocks pathing until it refreezes. A heavy tank (retail
//! `crush_ext/ice_damage` 170 and up) on badly cracked ice finishes it off under its weight.

use poz2_map::portable_math::PortableMath;
use crate::*;

/// Hitpoints of one 2 m ice cell.
pub const ICE_CELL_HP: f32 = 160.0;
/// Below this share of [`ICE_CELL_HP`] the ice shows cracks.
pub const ICE_CRACK_FRACTION: f32 = 0.6;
/// Cracked ice below this share of [`ICE_CELL_HP`] gives way under a heavy tank.
pub const ICE_WEIGHT_BREAK_FRACTION: f32 = 0.35;
/// Share of a vehicle's retail `ice_damage` its weight deals per second to badly cracked ice.
pub const ICE_WEIGHT_DAMAGE_PER_SEC_FRACTION: f32 = 0.25;
/// Retail `ice_damage` from which a vehicle is heavy enough to break cracked ice (heavy tanks).
pub const ICE_HEAVY_WEIGHT: f32 = 170.0;
/// Seconds an open-water hole stays open before it skins over as cracked ice.
pub const ICE_REFREEZE_SECS: f32 = 90.0;
/// Seconds for skinned-over ice to thicken back to solid (from 30% to 60% hitpoints).
pub const ICE_THICKEN_SECS: f32 = 45.0;
/// Quiet seconds after the last blast before damaged ice starts to thicken again.
pub const ICE_REGEN_DELAY_SECS: f32 = 15.0;
/// Terrain this far under the local water plane counts as a basin (m).
pub const ICE_BASIN_DEPTH_M: f32 = 0.3;

/// One cell of an [`IceGrid`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum IceCellState {
    /// Dry ground or unfrozen deep water; the ice system leaves it alone.
    #[default]
    Land,
    /// Frozen and safe: passable to infantry and vehicles.
    SolidIce,
    /// Below [`ICE_CRACK_FRACTION`]: still passable, shows dark cracks.
    CrackedIce,
    /// Shattered: anything on it sinks; impassable until it refreezes.
    OpenWater,
}

/// Frozen lakes and rivers on a winter map, on the same 2 m cells as the nav grid.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct IceGrid {
    pub width: usize,
    pub height: usize,
    pub playable_width: f32,
    pub playable_height: f32,
    pub cells: Vec<IceCellState>,
    pub hp: Vec<f32>,
    /// Open water: seconds until it skins over. Damaged ice: seconds until it thickens.
    pub refreeze_secs: Vec<f32>,
}

impl IceGrid {
    /// An all-[`IceCellState::Land`] grid of `width x height` cells over the playable area.
    pub fn new(width: usize, height: usize, playable_width: f32, playable_height: f32) -> Self {
        let n = width * height;
        Self {
            width,
            height,
            playable_width,
            playable_height,
            cells: vec![IceCellState::Land; n],
            hp: vec![0.0; n],
            refreeze_secs: vec![0.0; n],
        }
    }

    /// Cell `(cx, cz)` under `(wx, wz)`, or `None` off the map.
    pub fn cell_at_world(&self, wx: f32, wz: f32) -> Option<(usize, usize)> {
        let fx = (wx + self.playable_width * 0.5) / self.playable_width * self.width as f32;
        let fz = (wz + self.playable_height * 0.5) / self.playable_height * self.height as f32;
        if !(fx >= 0.0 && fz >= 0.0 && fx < self.width as f32 && fz < self.height as f32) {
            return None;
        }
        Some((fx as usize, fz as usize))
    }

    /// World centre of cell `(cx, cz)`.
    pub fn cell_center(&self, cx: usize, cz: usize) -> (f32, f32) {
        (
            -self.playable_width * 0.5
                + (cx as f32 + 0.5) / self.width as f32 * self.playable_width,
            -self.playable_height * 0.5
                + (cz as f32 + 0.5) / self.height as f32 * self.playable_height,
        )
    }

    /// State of the cell under `(wx, wz)` ([`IceCellState::Land`] off the map).
    pub fn state_at_world(&self, wx: f32, wz: f32) -> IceCellState {
        self.cell_at_world(wx, wz)
            .map_or(IceCellState::Land, |(cx, cz)| {
                self.cells[cz * self.width + cx]
            })
    }

    /// Hitpoints of the cell under `(wx, wz)` (0 off the ice).
    pub fn hp_at_world(&self, wx: f32, wz: f32) -> f32 {
        self.cell_at_world(wx, wz)
            .map_or(0.0, |(cx, cz)| self.hp[cz * self.width + cx])
    }

    /// Freeze every cell whose centre lies in the rectangle (tests, scripted maps).
    pub fn freeze_rect(&mut self, x0: f32, z0: f32, x1: f32, z1: f32) {
        for cz in 0..self.height {
            for cx in 0..self.width {
                let (x, z) = self.cell_center(cx, cz);
                if x >= x0.min(x1) && x <= x0.max(x1) && z >= z0.min(z1) && z <= z0.max(z1) {
                    let i = cz * self.width + cx;
                    self.cells[i] = IceCellState::SolidIce;
                    self.hp[i] = ICE_CELL_HP;
                    self.refreeze_secs[i] = 0.0;
                }
            }
        }
    }

    /// Number of cells that are ice or open water (not land).
    pub fn frozen_cell_count(&self) -> usize {
        self.cells
            .iter()
            .filter(|&&c| c != IceCellState::Land)
            .count()
    }

    /// Number of cells in `state`.
    pub fn count(&self, state: IceCellState) -> usize {
        self.cells.iter().filter(|&&c| c == state).count()
    }

    /// The frozen basins of `map` on the nav grid's cells: terrain under a water plane
    /// that the map lets units cross. `None` unless the map is a winter map with water.
    /// Under a bridge or a pier ([`ScenarioMap::decks`]) the cells stay
    /// [`IceCellState::Land`], those its edge only touches too: what crosses there is on the
    /// deck, and ice breaking below must not drown it.
    pub fn from_map(map: &ScenarioMap, nav: &NavGrid) -> Option<Self> {
        if !map.is_winter_climate() || map.water_marks().is_empty() {
            return None;
        }
        let (w, h) = nav.dims();
        let mut grid = IceGrid::new(
            w,
            h,
            map.info.playable_width.max(32.0),
            map.info.playable_height.max(32.0),
        );
        // The basin is the flooded mask (BUG-388) and the painted ice, not every cell under the
        // nearest plane.
        let basins = map.frozen_basins();
        let bridges = construction::bridges::gather_map_bridges(&map.placed_entities);
        let decks = map.decks();
        let half = [
            grid.playable_width / w as f32,
            grid.playable_height / h as f32,
        ]
        .map(|m| m * 0.5);
        // A deck below the surface is a sunken prop, and the ice lies over it.
        let deck_over_water = |x: f32, z: f32| {
            decks
                .height_at(x, z, |_| true)
                .is_some_and(|deck| map.water_plane_at(x, z).is_none_or(|plane| deck > plane))
        };
        let under_deck = |x: f32, z: f32| {
            [-half[0], 0.0, half[0]].iter().any(|dx| {
                [-half[1], 0.0, half[1]]
                    .iter()
                    .any(|dz| deck_over_water(x + dx, z + dz))
            })
        };
        for cz in 0..h {
            for cx in 0..w {
                let (x, z) = nav.cell_center(cx, cz);
                if basins.at(x, z, ICE_BASIN_DEPTH_M)
                    && !nav.is_blocked_world(x, z)
                    && !bridges.iter().any(|b| b.contains(x, z))
                    && !under_deck(x, z)
                {
                    let i = cz * w + cx;
                    grid.cells[i] = IceCellState::SolidIce;
                    grid.hp[i] = ICE_CELL_HP;
                }
            }
        }
        (grid.frozen_cell_count() > 0).then_some(grid)
    }
}

fn ice_state_for_hp(hp: f32) -> IceCellState {
    if hp <= 0.0 {
        IceCellState::OpenWater
    } else if hp < ICE_CELL_HP * ICE_CRACK_FRACTION {
        IceCellState::CrackedIce
    } else {
        IceCellState::SolidIce
    }
}

impl SimWorld {
    /// An all-land ice grid on this world's nav cells, for [`Self::set_ice_grid`].
    pub fn blank_ice_grid(&self) -> IceGrid {
        let (w, h) = self.nav.dims();
        IceGrid::new(
            w,
            h,
            self.playable_width.max(32.0),
            self.playable_height.max(32.0),
        )
    }

    /// Replace the ice (or remove it with `None`), resyncing the nav grid's water holes.
    pub fn set_ice_grid(&mut self, grid: Option<IceGrid>) {
        let (w, h) = self.nav.dims();
        for cz in 0..h {
            for cx in 0..w {
                self.nav.set_water_hole(cx, cz, false);
            }
        }
        if let Some(g) = &grid {
            for cz in 0..g.height.min(h) {
                for cx in 0..g.width.min(w) {
                    if g.cells[cz * g.width + cx] == IceCellState::OpenWater {
                        self.nav.set_water_hole(cx, cz, true);
                    }
                }
            }
        }
        self.ice = grid;
        self.ice_breakers.clear();
    }

    /// Ice state under `(x, z)`.
    pub fn ice_state_at(&self, x: f32, z: f32) -> IceCellState {
        self.ice
            .as_ref()
            .map_or(IceCellState::Land, |g| g.state_at_world(x, z))
    }

    /// Whether any of the ground within `radius` metres of `(x, z)` is a frozen lake or river:
    /// solid, cracked or broken open. Nothing is built there (retail `construction_ext`
    /// `materials` `icywater`). `radius` 0 asks about the point alone.
    pub fn site_on_ice(&self, x: f32, z: f32, radius: f32) -> bool {
        let Some(ice) = &self.ice else {
            return false;
        };
        let icy = |x: f32, z: f32| ice.state_at_world(x, z) != IceCellState::Land;
        // Rings no wider apart than a cell.
        let rings = (radius / 2.0).ceil().max(0.0) as usize;
        icy(x, z)
            || (1..=rings).any(|k| {
                let r = radius * k as f32 / rings as f32;
                let n = ((r * std::f32::consts::TAU / 2.0).ceil() as usize).max(6);
                (0..n).any(|i| {
                    let a = i as f32 * std::f32::consts::TAU / n as f32;
                    icy(x + a.psin() * r, z + a.pcos() * r)
                })
            })
    }

    /// A blast of `damage` with `radius` at `(x, z)` cracks and shatters the ice under it
    /// (full damage at the centre, 30% at the rim). Units on ice that shatters sink.
    pub(crate) fn damage_ice_near(
        &mut self,
        x: f32,
        z: f32,
        radius: f32,
        damage: f32,
        source: Option<&DamageSource>,
    ) {
        let Some(grid) = self.ice.as_mut() else {
            return;
        };
        if damage <= 0.0 || radius <= 0.0 {
            return;
        }
        let cell_m = (grid.playable_width / grid.width as f32).max(0.5);
        let reach = radius + cell_m * 0.5;
        let Some((cx, cz)) = grid.cell_at_world(x, z).or_else(|| {
            grid.cell_at_world(
                x.clamp(-grid.playable_width * 0.5, grid.playable_width * 0.5 - 0.01),
                z.clamp(
                    -grid.playable_height * 0.5,
                    grid.playable_height * 0.5 - 0.01,
                ),
            )
        }) else {
            return;
        };
        let r = (reach / cell_m).ceil() as isize;
        let mut opened = Vec::new();
        for dz in -r..=r {
            for dx in -r..=r {
                let nx = cx as isize + dx;
                let nz = cz as isize + dz;
                if nx < 0 || nz < 0 || nx as usize >= grid.width || nz as usize >= grid.height {
                    continue;
                }
                let i = nz as usize * grid.width + nx as usize;
                if grid.cells[i] == IceCellState::Land {
                    continue;
                }
                let (px, pz) = grid.cell_center(nx as usize, nz as usize);
                let d = ((px - x).powi(2) + (pz - z).powi(2)).sqrt();
                if d > reach {
                    continue;
                }
                grid.refreeze_secs[i] = if grid.cells[i] == IceCellState::OpenWater {
                    ICE_REFREEZE_SECS
                } else {
                    ICE_REGEN_DELAY_SECS
                };
                if grid.cells[i] == IceCellState::OpenWater {
                    continue;
                }
                // Full damage on the cells under the blast, falling to 30% at its rim.
                let d_eff = (d - cell_m * 0.75).max(0.0);
                let falloff = (1.0 - d_eff / radius.max(0.5)).clamp(0.3, 1.0);
                grid.hp[i] = (grid.hp[i] - damage * falloff).max(0.0);
                grid.cells[i] = ice_state_for_hp(grid.hp[i]);
                if grid.cells[i] == IceCellState::OpenWater {
                    grid.refreeze_secs[i] = ICE_REFREEZE_SECS;
                    opened.push((nx as usize, nz as usize));
                }
            }
        }
        if !opened.is_empty() {
            self.open_water_holes(&opened, source);
            self.push_ticker(x, z, "ICE SHATTERED!", TickerKind::Critical);
            self.sink_units_on_open_water();
        }
    }

    fn open_water_holes(&mut self, cells: &[(usize, usize)], source: Option<&DamageSource>) {
        let width = self.ice.as_ref().map_or(0, |g| g.width);
        for &(cx, cz) in cells {
            self.nav.set_water_hole(cx, cz, true);
            if let Some(src) = source {
                self.ice_breakers.insert(cz * width + cx, src.clone());
            }
        }
    }

    /// Per tick: heavy tanks finish off badly cracked ice, units on open water sink, and
    /// holes refreeze.
    pub(crate) fn step_ice(&mut self) {
        if self.ice.is_none() {
            return;
        }
        // 1. A heavy tank's weight on badly cracked ice.
        let heavy: Vec<(f32, f32, f32)> = self
            .squads
            .values()
            .filter(|s| s.models > 0 && s.boarded_in.is_none() && s.role.is_vehicle())
            .map(|s| (s.x, s.z, s.ice_weight_damage()))
            .filter(|&(_, _, w)| w >= ICE_HEAVY_WEIGHT)
            .collect();
        let mut opened = Vec::new();
        if let Some(grid) = self.ice.as_mut() {
            for (x, z, weight) in heavy {
                let Some((cx, cz)) = grid.cell_at_world(x, z) else {
                    continue;
                };
                let i = cz * grid.width + cx;
                if grid.cells[i] != IceCellState::CrackedIce
                    || grid.hp[i] >= ICE_CELL_HP * ICE_WEIGHT_BREAK_FRACTION
                {
                    continue;
                }
                grid.hp[i] =
                    (grid.hp[i] - weight * ICE_WEIGHT_DAMAGE_PER_SEC_FRACTION * SIM_DT).max(0.0);
                grid.refreeze_secs[i] = ICE_REGEN_DELAY_SECS;
                grid.cells[i] = ice_state_for_hp(grid.hp[i]);
                if grid.cells[i] == IceCellState::OpenWater {
                    grid.refreeze_secs[i] = ICE_REFREEZE_SECS;
                    opened.push((cx, cz, x, z));
                }
            }
        }
        for &(cx, cz, x, z) in &opened {
            self.open_water_holes(&[(cx, cz)], None);
            self.push_ticker(x, z, "ICE GAVE WAY!", TickerKind::Critical);
        }
        // 2. Anything standing on open water goes under.
        self.sink_units_on_open_water();
        // 3. Holes skin over and damaged ice thickens.
        let mut closed = Vec::new();
        if let Some(grid) = self.ice.as_mut() {
            for i in 0..grid.cells.len() {
                match grid.cells[i] {
                    IceCellState::Land => {}
                    IceCellState::OpenWater => {
                        grid.refreeze_secs[i] = (grid.refreeze_secs[i] - SIM_DT).max(0.0);
                        if grid.refreeze_secs[i] <= 0.0 {
                            grid.hp[i] = ICE_CELL_HP * 0.3;
                            grid.cells[i] = IceCellState::CrackedIce;
                            closed.push((i % grid.width, i / grid.width));
                        }
                    }
                    IceCellState::CrackedIce | IceCellState::SolidIce => {
                        if grid.hp[i] >= ICE_CELL_HP {
                            continue;
                        }
                        if grid.refreeze_secs[i] > 0.0 {
                            grid.refreeze_secs[i] = (grid.refreeze_secs[i] - SIM_DT).max(0.0);
                            continue;
                        }
                        let rate = ICE_CELL_HP * (ICE_CRACK_FRACTION - 0.3) / ICE_THICKEN_SECS;
                        grid.hp[i] = (grid.hp[i] + rate * SIM_DT).min(ICE_CELL_HP);
                        grid.cells[i] = ice_state_for_hp(grid.hp[i]);
                    }
                }
            }
        }
        let width = self.ice.as_ref().map_or(0, |g| g.width);
        for (cx, cz) in closed {
            self.nav.set_water_hole(cx, cz, false);
            self.ice_breakers.remove(&(cz * width + cx));
        }
    }

    /// Vehicles whose hull centre, and soldiers whose own position, is on open water sink:
    /// destroyed outright, with kill credit to whoever broke the ice.
    pub(crate) fn sink_units_on_open_water(&mut self) {
        let Some(grid) = self.ice.as_ref() else {
            return;
        };
        if !grid.cells.contains(&IceCellState::OpenWater) {
            return;
        }
        let on_water = |x: f32, z: f32| {
            grid.cell_at_world(x, z)
                .map(|(cx, cz)| (cz * grid.width + cx, grid.cells[cz * grid.width + cx]))
                .filter(|&(_, s)| s == IceCellState::OpenWater)
                .map(|(i, _)| i)
        };
        // (squad, cell of the breaker credit, soldiers under, whole squad)
        let mut victims: Vec<(SquadId, usize, Vec<usize>, bool)> = Vec::new();
        for sq in self.squads.values() {
            if sq.models == 0 || sq.garrisoned_in.is_some() || sq.boarded_in.is_some() {
                continue;
            }
            if sq.role.is_vehicle() {
                if let Some(cell) = on_water(sq.x, sq.z) {
                    victims.push((sq.id, cell, Vec::new(), true));
                }
                continue;
            }
            let mut drowned = Vec::new();
            let mut cell_hit = None;
            for i in 0..sq.model_hps.len() {
                let (mx, mz) = model_world_pos(sq, i);
                if let Some(cell) = on_water(mx, mz) {
                    drowned.push(i);
                    cell_hit.get_or_insert(cell);
                }
            }
            if let Some(cell) = cell_hit {
                let whole = drowned.len() >= sq.model_hps.len();
                victims.push((sq.id, cell, drowned, whole));
            }
        }
        if victims.is_empty() {
            return;
        }
        let mut dead = Vec::new();
        for (sid, cell, drowned, whole) in victims {
            let source = self.ice_breakers.get(&cell).cloned();
            let Some((x, z, total)) = self.squads.get(&sid).map(|s| (s.x, s.z, s.total_hp()))
            else {
                continue;
            };
            let wiped = if whole {
                match source.as_ref() {
                    Some(src) => self.hurt_and_record(sid, total + 1.0, src),
                    None => self.squads.get_mut(&sid).is_some_and(|sq| {
                        apply_damage_to_squad(sq, total + 1.0);
                        sq.models == 0
                    }),
                }
            } else {
                let snap = self.squads.get_mut(&sid).map(|sq| {
                    let before = sq.models;
                    let removed = apply_damage_to_models(sq, &drowned, 1.0e6);
                    (
                        sq.owner,
                        sq.display_name.clone(),
                        sq.role,
                        sq.weapon.is_mortar,
                        removed,
                        before.saturating_sub(sq.models),
                        sq.models == 0,
                    )
                });
                match snap {
                    Some((owner, name, role, mortar, removed, killed, wiped)) => {
                        if let Some(src) = source.as_ref() {
                            self.record_enemy_hit(
                                Some(src),
                                owner,
                                &name,
                                role,
                                mortar,
                                removed,
                                killed,
                                wiped,
                            );
                        }
                        wiped
                    }
                    None => false,
                }
            };
            self.push_ticker(x, z, "SUNK!", TickerKind::Critical);
            if wiped {
                dead.push(sid);
            }
        }
        if !dead.is_empty() {
            self.cleanup_dead_squads(dead);
        }
    }
}
