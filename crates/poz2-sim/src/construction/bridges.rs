//! Bridges that collapse and can be repaired.
//!
//! *  **Bridges.** `bridge_25_01` and kin ([`RETAIL_BRIDGES`]): `health_ext/hitpoints` 1200
//!    (foot, rail and Bailey bridges 500, the short wooden span 800), every hit x0.2
//!    (`received_damage_modifier`), `simbox` half extents for the span. At 0 health the
//!    bridge falls (`wreck_entity` `*_wrecked`): the span's nav cells close, whoever stands
//!    on it dies. The wreck `can_repair` back to full health, which rebuilds it
//!    (`rebuilt_entity`).
//!
//! Retail numbers come from `AttribArchive.sga`, patch 4.0.24336.0.

use poz2_map::portable_math::PortableMath;
use serde::{Deserialize, Serialize};
use crate::*;
use crate::cover::cover_snapping::nearer_end;
use crate::vehicles::vehicle_wrecks::{box_distance, hull_local, SALVAGE_XP};

/// Retail bridges: `(ebp stem, simbox half-width, simbox half-length, hitpoints)`.
pub const RETAIL_BRIDGES: &[(&str, f32, f32, f32)] = &[
    ("bailey_bridge_25_01", 1.12, 15.46, 500.0),
    ("best_bridge_l_01", 4.0, 27.6, 500.0),
    ("bridge_15_01", 5.2, 10.09, 1200.0),
    ("bridge_25_01", 5.12, 15.0, 1200.0),
    ("bridge_25_stone_01", 5.18, 15.0, 1200.0),
    ("bridge_35_01", 5.39, 20.0, 1200.0),
    ("bridge_35_stavelot", 4.95, 27.45, 1200.0),
    ("bridge_35_stone_01", 5.5, 20.0, 1200.0),
    ("bridge_m6_pont_tourant", 5.15, 16.5, 1200.0),
    ("bridge_short_span_stone", 5.81, 11.63, 1200.0),
    ("bridge_short_span_wooden_w_iron_banding", 5.17, 10.2, 800.0),
    ("foot_bridge_25_01", 1.46, 15.0, 500.0),
    ("rail_bridge_25_01", 1.46, 15.0, 500.0),
    ("soviet_foot_bridge", 1.1, 6.53, 500.0),
];
/// `received_damage_modifier` every intact retail bridge carries.
pub const BRIDGE_RECEIVED_DAMAGE_MULT: f32 = 0.2;
/// Blasts below this damage do not hurt a bridge (armor 300).
pub const BRIDGE_MIN_BLAST_DAMAGE: f32 = 100.0;
/// An engineer squad repairs a bridge from this close to its bank end (m).
pub const BRIDGE_REPAIR_REACH_M: f32 = 6.0;
/// Bridge repair per soldier per second (sim rate: a 4-man squad rebuilds a 1200 hp span
/// in two minutes, like [`crate::PIONEER_REPAIR_HP_PER_SEC`] x 4 / 4).
pub const BRIDGE_REPAIR_HP_PER_MAN_SEC: f32 = 2.5;

/// The retail bridge `stem` names (`bridge_25_01`, `bridge_25_01_rebuilt`), or `None` for
/// wrecks and props.
pub fn retail_bridge(stem: &str) -> Option<(&'static str, f32, f32, f32)> {
    let s = stem.to_ascii_lowercase();
    let s = s.rsplit(['\\', '/']).next().unwrap_or(&s);
    if s.contains("wreck") {
        return None;
    }
    let s = s.strip_suffix("_rebuilt").unwrap_or(s);
    RETAIL_BRIDGES.iter().find(|b| b.0 == s).copied()
}

/// A footbridge (`foot_bridge_25_01`, `soviet_foot_bridge`): soldiers cross it, vehicles
/// do not (Milestone 62).
pub fn is_foot_bridge(stem: &str) -> bool {
    stem.to_ascii_lowercase().contains("foot_bridge")
}

// ---------------------------------------------------------------------------------------
// State
// ---------------------------------------------------------------------------------------

/// A bridge on the map ([`SimWorld::bridges`]).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MapBridge {
    pub id: u32,
    /// The scenario entity it came from (0 for scripted bridges).
    pub entity_id: u32,
    pub ebp: String,
    pub x: f32,
    pub z: f32,
    /// The span runs along `(sin yaw, cos yaw)`.
    pub yaw: f32,
    pub half_len: f32,
    pub half_width: f32,
    pub hp: f32,
    pub max_hp: f32,
    pub destroyed: bool,
}

impl MapBridge {
    /// `(along span, across span)` of a world point.
    pub fn local(&self, x: f32, z: f32) -> (f32, f32) {
        hull_local(self.x, self.z, self.yaw, x, z)
    }

    /// Whether `(x, z)` stands on the span.
    pub fn contains(&self, x: f32, z: f32) -> bool {
        let (a, c) = self.local(x, z);
        a.abs() <= self.half_len && c.abs() <= self.half_width
    }

    /// The two bank ends of the span.
    pub fn ends(&self) -> [(f32, f32); 2] {
        let (s, c) = self.yaw.psin_cos();
        [
            (self.x + s * self.half_len, self.z + c * self.half_len),
            (self.x - s * self.half_len, self.z - c * self.half_len),
        ]
    }
}

// ---------------------------------------------------------------------------------------
// SimWorld
// ---------------------------------------------------------------------------------------

/// Bridges of the scenario's placed props.
///
/// Milestone 62 (BUG-179): the deck runs along the prop's local **x** axis. Every retail
/// bridge's `simbox/scale/x` is its half length and `scale/z` its half width
/// (`bridge_15_01` 10.09 x 5.2, `bridge_m6_pont_tourant` 16.5 x 5.15), and on the ranked
/// maps the ground the scenario leaves passable under each bridge lies along local x
/// (Trois Ponts, Port of Hamburg, Rostov). The span used to be laid along local z, a
/// quarter turn off. Both half extents follow the placement's scale.
pub(crate) fn gather_map_bridges(placed: &[poz2_map::PlacedEntity]) -> Vec<MapBridge> {
    let mut out = Vec::new();
    for ent in placed {
        let Some((stem, half_width, half_len, hp)) = retail_bridge(&ent.ebp_name) else {
            continue;
        };
        let flat_len = |v: [f32; 3]| (v[0] * v[0] + v[2] * v[2]).sqrt();
        let (along, across) = (flat_len(ent.basis_x), flat_len(ent.basis_z));
        let yaw = ent.basis_x[0].patan2(ent.basis_x[2]);
        out.push(MapBridge {
            id: out.len() as u32 + 1,
            entity_id: ent.id,
            ebp: stem.to_string(),
            x: ent.pos[0],
            z: ent.pos[2],
            yaw: if yaw.is_finite() && along > 0.01 {
                yaw
            } else {
                0.0
            },
            half_len: half_len * if along > 0.01 { along } else { 1.0 },
            half_width: half_width * if across > 0.01 { across } else { 1.0 },
            hp,
            max_hp: hp,
            destroyed: false,
        });
    }
    out
}

impl SimWorld {
    // ------------------------------------------------------------- 5. bridges

    /// Add a bridge (scripted maps and tests); scenario bridges are read at load.
    pub fn add_bridge(
        &mut self,
        x: f32,
        z: f32,
        yaw: f32,
        half_len: f32,
        half_width: f32,
        hp: f32,
    ) -> u32 {
        let id = self
            .bridges
            .iter()
            .map(|b| b.id)
            .max()
            .unwrap_or(0)
            .max(self.m44.next_bridge_id)
            + 1;
        self.m44.next_bridge_id = id;
        self.bridges.push(MapBridge {
            id,
            entity_id: 0,
            ebp: String::new(),
            x,
            z,
            yaw,
            half_len,
            half_width,
            hp,
            max_hp: hp,
            destroyed: false,
        });
        id
    }

    /// Damage bridges whose span lies within `radius` of `(x, z)`; each takes
    /// `damage` x [`BRIDGE_RECEIVED_DAMAGE_MULT`]. A bridge at 0 health collapses.
    pub fn damage_bridges_near(&mut self, x: f32, z: f32, radius: f32, damage: f32) {
        let mut fallen = Vec::new();
        for b in &mut self.bridges {
            if b.destroyed {
                continue;
            }
            let (a, c) = b.local(x, z);
            if box_distance(a, c, b.half_len, b.half_width) > radius {
                continue;
            }
            b.hp -= damage * BRIDGE_RECEIVED_DAMAGE_MULT;
            if b.hp <= 0.0 {
                fallen.push(b.id);
            }
        }
        for id in fallen {
            self.collapse_bridge(id);
        }
    }

    /// Bring bridge `bridge_id` down: its span closes and whoever stands on it dies.
    pub fn collapse_bridge(&mut self, bridge_id: u32) {
        let Some(b) = self
            .bridges
            .iter_mut()
            .find(|b| b.id == bridge_id && !b.destroyed)
        else {
            return;
        };
        b.hp = 0.0;
        b.destroyed = true;
        let b = b.clone();
        let saved = self
            .nav
            .close_box_saving(b.x, b.z, b.yaw, b.half_len, b.half_width);
        self.m44.bridge_nav.insert(bridge_id, saved);
        let dead: Vec<SquadId> = self
            .squads
            .values()
            .filter(|s| {
                s.models > 0
                    && s.garrisoned_in.is_none()
                    && s.boarded_in.is_none()
                    && b.contains(s.x, s.z)
            })
            .map(|s| s.id)
            .collect();
        for id in &dead {
            if let Some(s) = self.squads.get_mut(id) {
                s.models = 0;
            }
        }
        if !dead.is_empty() {
            self.cleanup_dead_squads(dead);
        }
        // Hulls (old and new) on the span go into the river.
        let gone: Vec<u32> = self
            .wrecks
            .iter()
            .filter(|w| b.contains(w.x, w.z))
            .map(|w| w.id)
            .collect();
        for id in gone {
            self.remove_wreck(id, "WRECK LOST");
        }
        for k in [-0.6f32, 0.0, 0.6] {
            let (s, c) = b.yaw.psin_cos();
            self.explosions.push(ExplosionEvent {
                x: b.x + s * b.half_len * k,
                z: b.z + c * b.half_len * k,
                radius: 6.0,
                remaining_secs: 0.9,
            });
        }
        self.push_ticker(b.x, b.z, "BRIDGE DESTROYED!", TickerKind::Critical);
    }

    pub(crate) fn order_repair_bridge(&mut self, player_id: PlayerId, squad_id: SquadId, bridge_id: u32) {
        let Some(sq) = self.squads.get(&squad_id).filter(|s| {
            s.owner == player_id && s.models > 0 && !s.retreating && s.role == SquadRole::Pioneer
        }) else {
            return;
        };
        let Some(b) = self
            .bridges
            .iter()
            .find(|b| b.id == bridge_id && b.hp < b.max_hp)
        else {
            return;
        };
        let (ex, ez) = nearer_end(b, (sq.x, sq.z));
        self.release_garrison_toward(player_id, squad_id, (ex, ez));
        self.m44.bridge_repairs.insert(squad_id, bridge_id);
        self.m44_walk_to(squad_id, ex, ez);
    }

    pub(crate) fn step_bridge_repairs(&mut self) {
        let jobs: Vec<(SquadId, u32)> = self
            .m44
            .bridge_repairs
            .iter()
            .map(|(k, v)| (*k, *v))
            .collect();
        for (sid, bid) in jobs {
            let Some(sq) = self
                .squads
                .get(&sid)
                .filter(|s| s.models > 0 && !s.retreating)
            else {
                self.m44.bridge_repairs.remove(&sid);
                continue;
            };
            let Some(b) = self.bridges.iter().find(|b| b.id == bid) else {
                self.m44.bridge_repairs.remove(&sid);
                continue;
            };
            if b.hp >= b.max_hp {
                self.m44.bridge_repairs.remove(&sid);
                continue;
            }
            let (ex, ez) = nearer_end(b, (sq.x, sq.z));
            if dist_sq(ex, ez, sq.x, sq.z) > BRIDGE_REPAIR_REACH_M * BRIDGE_REPAIR_REACH_M {
                if sq.target_pos.is_none() && sq.waypoints.is_empty() {
                    self.m44_walk_to(sid, ex, ez);
                }
                continue;
            }
            let models = sq.models as f32;
            if sq.target_pos.is_some() || !sq.waypoints.is_empty() {
                self.m44_stop_walking(sid);
            }
            self.m86_note_work(sid, crate::combat::situational_modifiers::Work::Repair);
            let rebuilt = {
                let b = self
                    .bridges
                    .iter_mut()
                    .find(|b| b.id == bid)
                    .expect("bridge");
                b.hp = (b.hp + BRIDGE_REPAIR_HP_PER_MAN_SEC * models * SIM_DT).min(b.max_hp);
                if b.hp >= b.max_hp {
                    let was_down = b.destroyed;
                    b.destroyed = false;
                    Some((was_down, b.x, b.z))
                } else {
                    None
                }
            };
            if let Some((was_down, x, z)) = rebuilt {
                self.m44.bridge_repairs.remove(&sid);
                if was_down {
                    if let Some(saved) = self.m44.bridge_nav.remove(&bid) {
                        self.nav.restore_cells(&saved);
                    }
                    self.push_ticker(x, z, "BRIDGE REBUILT!", TickerKind::Xp);
                } else {
                    self.push_ticker(x, z, "BRIDGE REPAIRED", TickerKind::Xp);
                }
                self.award_squad_vet_xp(sid, SALVAGE_XP);
            }
        }
    }

    /// Bridge `bridge_id`'s health: `(hp, max_hp, collapsed)`.
    pub fn bridge_state(&self, bridge_id: u32) -> Option<(f32, f32, bool)> {
        self.bridges
            .iter()
            .find(|b| b.id == bridge_id)
            .map(|b| (b.hp, b.max_hp, b.destroyed))
    }
}
