//! The decks units walk on: bridges and the piers that reach a bank.
//!
//! Retail gives such a prop a `walkable_surface_ext` with a small mesh of its own
//! ([`crate::decks_table`]) and stands units on that instead of on the ground, which under a
//! bridge is the bed of a canal ten metres down. [`MapDecks`] lays those meshes over a map.
//! They say how high a unit stands and whether it is out of the water; who may cross is the
//! passability grid's to say.

use std::collections::HashMap;
use std::sync::{Arc, OnceLock, RwLock};

use crate::decks_table::RETAIL_WALK_DECKS;
use crate::portable_math::PortableMath;
use crate::{PlacedEntity, ScenarioMap};

/// The walkable mesh of one blueprint.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RetailWalkDeck {
    pub stem: &'static str,
    pub vertices: &'static [[f32; 3]],
    pub indices: &'static [u16],
}

/// How far a deck's corner may stand over what lies just past it and still be a way onto the
/// deck: a kerb, not a drop.
const STEP_ON_M: f32 = 0.75;
/// Where "just past it" is: this far out over the end or over the side.
const PAST_THE_END_M: f32 = 1.0;
/// Corners that have to meet something: one end of the deck.
const END_CORNERS: usize = 2;

/// The walkable mesh of the blueprint `ebp_name`, if it is a bridge or a pier.
pub fn retail_walk_deck(ebp_name: &str) -> Option<&'static RetailWalkDeck> {
    let stem = crate::walls::prop_stem(ebp_name);
    let i = RETAIL_WALK_DECKS.binary_search_by(|row| row.stem.cmp(stem.as_str()));
    i.ok().map(|i| &RETAIL_WALK_DECKS[i])
}

/// One placed deck, in the world.
#[derive(Debug, Clone, PartialEq)]
struct PlacedDeck {
    entity_id: u32,
    corners: Vec<[f32; 3]>,
    indices: &'static [u16],
    /// `[x, z]` of its lowest and highest corner.
    min: [f32; 2],
    max: [f32; 2],
    /// Along its span and across it: unit vectors on the ground, `[x, z]`.
    axes: [[f32; 2]; 2],
}

impl PlacedDeck {
    fn of(ent: &PlacedEntity) -> Option<Self> {
        let mesh = retail_walk_deck(&ent.ebp_name)?;
        // The model's x axis is mirrored like every retail mesh ([`crate::relic_entity_to_engine`]).
        let place = |v: &[f32; 3]| {
            [0, 1, 2].map(|k| {
                -v[0] * ent.basis_x[k] + v[1] * ent.basis_y[k] + v[2] * ent.basis_z[k] + ent.pos[k]
            })
        };
        let corners: Vec<[f32; 3]> = mesh.vertices.iter().map(place).collect();
        let edge = |k: usize, pick: fn(f32, f32) -> f32, from: f32| {
            corners.iter().map(|c| c[k]).fold(from, pick)
        };
        let flat = |v: [f32; 3]| {
            let n = v[0].phypot(v[2]).max(1.0e-3);
            [v[0] / n, v[2] / n]
        };
        Some(Self {
            entity_id: ent.id,
            axes: [flat(ent.basis_x), flat(ent.basis_z)],
            min: [
                edge(0, f32::min, f32::INFINITY),
                edge(2, f32::min, f32::INFINITY),
            ],
            max: [
                edge(0, f32::max, f32::NEG_INFINITY),
                edge(2, f32::max, f32::NEG_INFINITY),
            ],
            corners,
            indices: mesh.indices,
        })
    }

    fn height_at(&self, x: f32, z: f32) -> Option<f32> {
        if !(x >= self.min[0] && x <= self.max[0] && z >= self.min[1] && z <= self.max[1]) {
            return None;
        }
        self.indices
            .as_chunks::<3>()
            .0
            .iter()
            .filter_map(|t| height_on(t.map(|i| self.corners[i as usize]), x, z))
            .reduce(f32::max)
    }

    /// Whether one end of the deck meets the ground or a deck of `beside`.
    fn can_be_stepped_on(&self, ground: impl Fn(f32, f32) -> f32, beside: &[PlacedDeck]) -> bool {
        let n = self.corners.len() as f32;
        let middle = |k: usize| self.corners.iter().map(|c| c[k]).sum::<f32>() / n;
        let (mx, mz) = (middle(0), middle(2));
        let meets = |c: &&[f32; 3]| {
            self.axes.iter().any(|&[ax, az]| {
                let out = (c[0] - mx) * ax + (c[2] - mz) * az;
                let out = PAST_THE_END_M.copysign(out);
                let (x, z) = (c[0] + ax * out, c[2] + az * out);
                let past = beside
                    .iter()
                    .filter_map(|d| d.height_at(x, z))
                    .fold(ground(x, z), f32::max);
                c[1] - past <= STEP_ON_M
            })
        };
        self.corners.iter().filter(meets).count() >= END_CORNERS
    }
}

/// The height of the triangle `t` over `(x, z)`, `None` beside it.
fn height_on(t: [[f32; 3]; 3], x: f32, z: f32) -> Option<f32> {
    let [a, b, c] = t;
    let (abx, abz, acx, acz) = (b[0] - a[0], b[2] - a[2], c[0] - a[0], c[2] - a[2]);
    let area = abx * acz - acx * abz;
    if area.abs() < 1.0e-6 {
        return None;
    }
    let (px, pz) = (x - a[0], z - a[2]);
    let u = (px * acz - acx * pz) / area;
    let v = (abx * pz - px * abz) / area;
    // Two triangles share an edge: neither leaves a gap along it.
    let slack = -1.0e-4;
    (u >= slack && v >= slack && u + v <= 1.0 - slack)
        .then(|| a[1] + u * (b[1] - a[1]) + v * (c[1] - a[1]))
}

/// The decks of a map that can be walked onto. A pier that stands metres over its ground on
/// every side is scenery, and what walks there walks under it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MapDecks {
    decks: Vec<PlacedDeck>,
}

impl MapDecks {
    pub fn build(map: &ScenarioMap) -> Self {
        let mut waiting: Vec<PlacedDeck> = map
            .placed_entities
            .iter()
            .filter_map(PlacedDeck::of)
            .collect();
        let ground = |x: f32, z: f32| map.heightfield.sample_world(x, z);
        let mut decks: Vec<PlacedDeck> = Vec::new();
        // A pier may start from another: each round adds those that meet what the last added.
        loop {
            let (met, apart): (Vec<_>, Vec<_>) = waiting
                .into_iter()
                .partition(|d| d.can_be_stepped_on(ground, &decks));
            if met.is_empty() {
                return Self { decks };
            }
            decks.extend(met);
            waiting = apart;
        }
    }

    /// The entities whose decks count.
    pub fn entity_ids(&self) -> impl Iterator<Item = u32> + '_ {
        self.decks.iter().map(|d| d.entity_id)
    }

    /// The height of the highest deck over `(x, z)` whose entity `standing` accepts.
    pub fn height_at(&self, x: f32, z: f32, standing: impl Fn(u32) -> bool) -> Option<f32> {
        self.decks
            .iter()
            .filter_map(|d| {
                d.height_at(x, z)
                    .filter(|y| y.is_finite() && standing(d.entity_id))
            })
            .reduce(f32::max)
    }
}

/// What tells one version of a map from another of the same name: how many props and heights
/// it has, and where the last prop stands. A mod may replace a map.
type MapPrint = (usize, usize, Option<(u32, [u32; 3])>);

/// The decks of every scenario loaded so far, by `vfs_base`.
type DecksByMap = HashMap<String, (MapPrint, Arc<MapDecks>)>;

fn print_of(map: &ScenarioMap) -> MapPrint {
    let last = map
        .placed_entities
        .last()
        .map(|e| (e.id, e.pos.map(f32::to_bits)));
    (
        map.placed_entities.len(),
        map.heightfield.heights.len(),
        last,
    )
}

impl ScenarioMap {
    /// The decks of this map. Built once for a loaded scenario and kept by its `vfs_base`; a
    /// map without one is laid out anew on every call.
    pub fn decks(&self) -> Arc<MapDecks> {
        static BUILT: OnceLock<RwLock<DecksByMap>> = OnceLock::new();
        if self.placed_entities.is_empty() {
            return Arc::default();
        }
        if self.vfs_base.is_empty() {
            return Arc::new(MapDecks::build(self));
        }
        let built = BUILT.get_or_init(RwLock::default);
        let print = print_of(self);
        if let Some((of, decks)) = built
            .read()
            .unwrap_or_else(|err| err.into_inner())
            .get(&self.vfs_base)
            && *of == print
        {
            return decks.clone();
        }
        let decks = Arc::new(MapDecks::build(self));
        built
            .write()
            .unwrap_or_else(|err| err.into_inner())
            .insert(self.vfs_base.clone(), (print, decks.clone()));
        decks
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{CoverGrid, Heightfield, ScenarioInfo};

    /// 128 m square: ground at 10 m with a canal 30 m wide, 5 m deep, along `z = 0`.
    fn canal(placed: Vec<PlacedEntity>) -> ScenarioMap {
        let n = 129usize;
        let bank = |i: usize| ((i / n) as f32 - 64.0).abs() >= 15.0;
        ScenarioMap {
            vfs_base: String::new(),
            info: ScenarioInfo {
                scenario_name: "canal".into(),
                max_players: 2,
                playable_width: 128.0,
                playable_height: 128.0,
                points: Vec::new(),
            },
            heightfield: Heightfield {
                width: n,
                height: n,
                cell_size: 1.0,
                heights: (0..n * n)
                    .map(|i| if bank(i) { 10.0 } else { 5.0 })
                    .collect(),
                min_height: 5.0,
                max_height: 10.0,
            },
            impass: None,
            territory: None,
            cover: CoverGrid {
                width: 0,
                height: 0,
                cells: Vec::new(),
                objects: Vec::new(),
            },
            placed_entities: placed,
            terrain_layers: Vec::new(),
            terrain_decals: Vec::new(),
            terrain_splines: Vec::new(),
        }
    }

    /// `stem` with its long axis along world z, so that its deck lies at `deck_y`.
    fn across(id: u32, stem: &str, x: f32, z: f32, deck_y: f32) -> PlacedEntity {
        let top = retail_walk_deck(stem).expect("a deck").vertices[0][1];
        PlacedEntity {
            id,
            ebp_name: stem.into(),
            basis_x: [0.0, 0.0, 1.0],
            basis_y: [0.0, 1.0, 0.0],
            basis_z: [-1.0, 0.0, 0.0],
            pos: [x, deck_y - top, z],
        }
    }

    #[test]
    fn the_deck_table_is_sorted_and_every_triangle_has_its_corners() {
        for pair in RETAIL_WALK_DECKS.windows(2) {
            assert!(pair[0].stem < pair[1].stem, "{}", pair[1].stem);
        }
        for row in RETAIL_WALK_DECKS {
            assert_eq!(row.indices.len() % 3, 0, "{}", row.stem);
            assert!(
                row.indices
                    .iter()
                    .all(|&i| (i as usize) < row.vertices.len()),
                "{}",
                row.stem
            );
        }
    }

    #[test]
    fn a_deck_carries_between_its_banks_and_ends_at_its_edge() {
        let map = canal(vec![across(7, "bridge_35_01", 0.0, 0.0, 10.1)]);
        let decks = map.decks();
        assert_eq!(decks.entity_ids().collect::<Vec<_>>(), [7]);
        for z in [-19.0, -8.0, 0.0, 14.0, 19.0] {
            for x in [-5.0, 0.0, 5.0] {
                let y = decks.height_at(x, z, |_| true);
                assert!(
                    y.is_some_and(|y| (y - 10.1).abs() < 1e-3),
                    "{y:?} at {x} {z}"
                );
            }
        }
        assert_eq!(decks.height_at(6.0, 0.0, |_| true), None, "beside it");
        assert_eq!(decks.height_at(0.0, 21.0, |_| true), None, "past its end");
        assert_eq!(decks.height_at(0.0, 0.0, |id| id != 7), None, "fallen");
    }

    #[test]
    fn a_wrecked_bridge_has_its_gap() {
        let map = canal(vec![across(7, "bridge_35_01_wrecked", 0.0, 0.0, 10.1)]);
        let decks = map.decks();
        assert!(decks.height_at(0.0, 18.0, |_| true).is_some());
        assert_eq!(decks.height_at(0.0, 0.0, |_| true), None);
    }

    #[test]
    fn a_pier_high_over_flat_ground_carries_nobody() {
        let high = canal(vec![across(1, "wooden_pier", 0.0, 40.0, 13.0)]);
        assert_eq!(*high.decks(), MapDecks::default());
        // Two piers out over the water: the first meets the bank, the second the first.
        let row = canal(vec![
            across(2, "wooden_pier", 0.0, -4.0, 10.2),
            across(1, "wooden_pier", 0.0, 9.2, 10.2),
        ]);
        assert_eq!(row.decks().entity_ids().collect::<Vec<_>>(), [1, 2]);
        // Without the first, nothing leads onto the second.
        let alone = canal(vec![across(2, "wooden_pier", 0.0, -4.0, 10.2)]);
        assert_eq!(*alone.decks(), MapDecks::default());
    }
}
