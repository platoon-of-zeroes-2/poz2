//! The US Forces base: posts that wake with their officer, the weapon rack, the sandbag ring and its pillboxes.
//!
//! - BUG-124 / BUG-131: the USF base posts stand from the start, inactive until their officer
//!   is dispatched ([`crate::SimWorld::usf_base_structures`]); the weapon rack stands at its
//!   pad once Weapon Racks is researched ([`crate::SimWorld::usf_weapon_rack`]).
//! - BUG-126: the Major needs one post plus its mechanized unlock, or both posts
//!   ([`usf_major_requirement_met`]).
//! * **US Forces base (BUG-455).** The 17 m sandbag ring round a US Forces HQ (13 of 14
//!   slots, open toward the map centre, as the renderer draws it) is Heavy (green) cover,
//!   and three .50 cal pillboxes stand inside the ring on top of the map's base defenses
//!   ([`USF_INNER_PILLBOX_SITES`]).
//!
//! Retail numbers come from `AttribArchive.sga`, patch 4.0.24336.0.

use poz2_map::portable_math::PortableMath;
use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};
use crate::{
    dist_sq, BuildingId, BuildingKind, BuildingTech, Faction, PlayerId, SimWorld, SquadId,
    TickerKind,
};
use crate::commanders::loiter_strikes::LoiterStrike;
use crate::commanders::paradrops::ParatrooperDrop;

// ---------------------------------------------------------------------------------------
// BUG-126: the Battalion Command Post
// ---------------------------------------------------------------------------------------

/// Retail `major_dispatched_upgrade_mp` requirement (190 MP / 120 F, 60 s): any of
/// Lieutenant and Captain; Lieutenant and Mechanized Platoon (`platoon_command_unlock_mp`);
/// Captain and Mechanized Company (`company_command_unlock_mp`).
pub fn usf_major_requirement_met(has: impl Fn(BuildingTech) -> bool) -> bool {
    use BuildingTech as T;
    let lt = has(T::UsfActivatePlatoon);
    let cpt = has(T::UsfActivateCompany);
    (lt && cpt) || (lt && has(T::UsfMechanizedPlatoon)) || (cpt && has(T::UsfMechanizedCompany))
}

// ---------------------------------------------------------------------------------------
// BUG-124 / BUG-131: the USF base
// ---------------------------------------------------------------------------------------

/// The USF base's retail structures: `(building kind, ebps stem, model, hit points)`.
/// The HQ is `rifle_command_mp`; the three posts stand inactive (`physical_state`
/// `inactive`) until `lieutenant/captain/major_dispatched_upgrade_mp` turns them `active`.
pub const USF_BASE_STRUCTURES: [(BuildingKind, &str, &str, f32); 4] = [
    (
        BuildingKind::Hq,
        "rifle_command_mp",
        "data/art/armies/aef/structures/aef_base_building_1/aef_base_building_1.rgm",
        1500.0,
    ),
    (
        BuildingKind::Barracks,
        "armored_rifle_command_mp",
        "data/art/armies/aef/structures/aef_base_building_3/aef_base_building_3.rgm",
        2000.0,
    ),
    (
        BuildingKind::SupportDepot,
        "company_weapons_pool_mp",
        "data/art/armies/aef/structures/aef_base_building_2/aef_base_building_2.rgm",
        1500.0,
    ),
    (
        BuildingKind::MotorPool,
        "armor_command_mp",
        "data/art/armies/aef/structures/aef_base_building_4/aef_base_building_4.rgm",
        2000.0,
    ),
];
/// `aef_weapon_rack_bazooka_mp` / `aef_weapon_rack_browning_automatic_rifle_mp` model.
pub const USF_WEAPON_RACK_RGM: &str =
    "data/art/armies/aef/structures/aef_weapon_rack/aef_weapon_rack.rgm";
/// Slot items the USF rack hands out (`m1918_browning_automatic_rifle`, `m9_bazooka`).
pub const USF_WEAPON_RACK_ITEMS: [&str; 2] = ["bar_rack_pickup", "bazooka_rack_pickup"];

/// One USF base structure as the renderer draws it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UsfBaseStructure {
    pub owner: PlayerId,
    pub kind: BuildingKind,
    pub ebp: &'static str,
    pub rgm: &'static str,
    pub x: f32,
    pub z: f32,
    pub yaw: f32,
    /// Retail `physical_state`: `false` until its officer is dispatched (the HQ is always
    /// active).
    pub active: bool,
    pub hp: f32,
    pub max_hp: f32,
    /// The sim building behind it once active (always for the HQ).
    pub building_id: Option<BuildingId>,
}

/// The USF weapon rack at the base.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UsfWeaponRackView {
    pub owner: PlayerId,
    pub x: f32,
    pub z: f32,
    pub yaw: f32,
    /// Standing (Weapon Racks researched): squads within [`crate::WEAPON_RACK_RADIUS_M`] pick up.
    pub built: bool,
    /// 0 .. 1 while the research runs.
    pub progress: f32,
    pub rgm: &'static str,
}

// ---------------------------------------------------------------------------------------
// State
// ---------------------------------------------------------------------------------------

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct M57State {
    pub drops: Vec<ParatrooperDrop>,
    /// Transports on their way with paratroopers.
    #[serde(default)]
    pub troop_planes: Vec<crate::commanders::aircraft_in_flight::TroopPlane>,
    pub loiters: Vec<LoiterStrike>,
    /// Grenade ids that are P-47 rockets (for their look).
    pub loiter_rockets: BTreeSet<u32>,
    /// Ambulances whose heal area was on last tick.
    pub healing_ambulances: BTreeSet<SquadId>,
    pub next_loiter_id: u32,
    /// Milestone 85 (BUG-617): where the men under parachutes are sent, put aside while the
    /// others move; empty between two ticks.
    #[serde(skip)]
    held: Vec<HeldRoute>,
}

/// A squad, its `target_pos` and its `waypoints`.
type HeldRoute = (SquadId, Option<(f32, f32)>, Vec<(f32, f32)>);

impl SimWorld {
    // ---- BUG-124 / BUG-131 -------------------------------------------------------------

    /// The USF base of `player_id`: the HQ and the three command posts, which stand from the
    /// start and turn active when their officer is dispatched. Empty for other armies.
    pub fn usf_base_structures(&self, player_id: PlayerId) -> Vec<UsfBaseStructure> {
        let Some(p) = self
            .players
            .get(player_id as usize)
            .filter(|p| p.faction == Faction::UsForces)
        else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for (kind, ebp, rgm, retail_hp) in USF_BASE_STRUCTURES {
            let building = self
                .buildings
                .iter()
                .find(|b| b.owner == player_id && b.kind == kind);
            if kind == BuildingKind::Hq {
                let (x, z, yaw, hp, max_hp, id) = building
                    .map(|b| (b.x, b.z, b.yaw, b.hp, b.max_hp, Some(b.id)))
                    .unwrap_or((p.hq_x, p.hq_z, 0.0, 0.0, retail_hp, None));
                out.push(UsfBaseStructure {
                    owner: player_id,
                    kind,
                    ebp,
                    rgm,
                    x,
                    z,
                    yaw,
                    active: id.is_some() && hp > 0.0,
                    hp,
                    max_hp,
                    building_id: id,
                });
                continue;
            }
            let module = self.base_modules.iter().find(|m| {
                m.owner == player_id
                    && m.kind.building() == Some(kind)
                    && m.kind.faction() == Faction::UsForces
            });
            let Some(m) = module else { continue };
            let (x, z, yaw) = building
                .map(|b| (b.x, b.z, b.yaw))
                .unwrap_or((m.x, m.z, m.yaw));
            let active = building.is_some_and(|b| b.is_complete() && b.hp > 0.0);
            out.push(UsfBaseStructure {
                owner: player_id,
                kind,
                ebp,
                rgm,
                x,
                z,
                yaw,
                active,
                hp: building.map_or(retail_hp, |b| b.hp),
                max_hp: building.map_or(retail_hp, |b| b.max_hp),
                building_id: building.map(|b| b.id),
            });
        }
        out
    }

    /// The USF weapon rack of `player_id` (its pad beside the HQ), standing once Weapon
    /// Racks is researched.
    pub fn usf_weapon_rack(&self, player_id: PlayerId) -> Option<UsfWeaponRackView> {
        let m = self.base_modules.iter().find(|m| {
            m.owner == player_id && m.kind == crate::base::base_modules::BaseModuleKind::UsfWeaponRack
        })?;
        Some(UsfWeaponRackView {
            owner: player_id,
            x: m.x,
            z: m.z,
            yaw: m.yaw,
            built: m.is_functional(),
            progress: m.progress,
            rgm: USF_WEAPON_RACK_RGM,
        })
    }

    /// Whether `(x, z)` is within pickup reach of `player_id`'s standing weapon rack.
    pub(crate) fn near_usf_weapon_rack(&self, player_id: PlayerId, x: f32, z: f32) -> bool {
        let r2 = crate::WEAPON_RACK_RADIUS_M * crate::WEAPON_RACK_RADIUS_M;
        self.base_modules.iter().any(|m| {
            m.owner == player_id
                && matches!(
                    m.kind,
                    crate::base::base_modules::BaseModuleKind::UsfWeaponRack
                        | crate::base::base_modules::BaseModuleKind::BritishWeaponRack
                )
                && m.is_functional()
                && dist_sq(m.x, m.z, x, z) <= r2
        })
    }

    // ---- per tick ----------------------------------------------------------------------

    /// Before movement: an ambulance ordered to move switches its heal area off, and
    /// paratroopers under their parachutes hold.
    pub(crate) fn m57_step_before_movement(&mut self) {
        let mut switched_off = Vec::new();
        for sq in self.squads.values_mut() {
            if !crate::is_ambulance(sq) || sq.models == 0 {
                continue;
            }
            let moving = sq.target_pos.is_some() || !sq.waypoints.is_empty();
            if sq.ambulance_heal_active && moving && self.m57.healing_ambulances.contains(&sq.id) {
                sq.ambulance_heal_active = false;
                switched_off.push((sq.x, sq.z));
            }
        }
        // BUG-538 (M85): one that has yet to stand still has not healed yet. A new ambulance
        // drives in from the edge of the map, which is no order to move: it arrived with its
        // heal area switched off and healed nobody until its owner noticed.
        self.m57.healing_ambulances = self
            .squads
            .values()
            .filter(|s| s.models > 0 && s.ambulance_heal_active && crate::is_ambulance(s))
            .filter(|s| s.target_pos.is_none() && s.waypoints.is_empty())
            .map(|s| s.id)
            .collect();
        for (x, z) in switched_off {
            self.push_ticker(x, z, "HEALING AREA OFF", TickerKind::Xp);
        }
        let dropping: Vec<(SquadId, f32)> = self
            .m57
            .drops
            .iter()
            .map(|d| {
                (
                    d.squad_id,
                    d.models
                        .iter()
                        .map(|m| m.fall_secs - d.elapsed_secs)
                        .fold(0.0, f32::max),
                )
            })
            .collect();
        for (sid, left) in dropping {
            if let Some(sq) = self.squads.get_mut(&sid) {
                let way = (sq.target_pos.take(), std::mem::take(&mut sq.waypoints));
                self.m57.held.push((sid, way.0, way.1));
                sq.cur_speed = 0.0;
                // Milestone 85 (BUG-617): they stand still because they hang in the air, not
                // because there is no getting nearer to where they are sent.
                sq.gait.set_out = (0, 0);
                sq.shot_cooldown = sq.shot_cooldown.max(left);
            }
        }
    }

    /// Milestone 85 (BUG-617): men under parachutes keep the way they are sent; they set out
    /// on it when they are down. An order given in the air was forgotten, and a squad called
    /// home there stood where it landed, "retreating", for half a minute.
    pub(crate) fn m57_step_after_movement(&mut self) {
        for (sid, target, way) in std::mem::take(&mut self.m57.held) {
            if let Some(sq) = self.squads.get_mut(&sid) {
                (sq.target_pos, sq.waypoints) = (target, way);
            }
        }
    }

    /// After combat: parachutes come down and loitering planes hunt.
    pub(crate) fn step_m57(&mut self) {
        self.step_m57_paradrops();
        self.step_troop_planes();
        self.step_m57_loiters();
    }
}

// ---------------------------------------------------------------------------------------
// BUG-251: US Forces posts inside the base sandbag ring
// ---------------------------------------------------------------------------------------

/// Radius of the sandbag ring the renderer draws round a US Forces HQ (m).
pub const USF_BASE_RING_RADIUS_M: f32 = 17.0;
/// Clear ground the renderer keeps between a pad and the ring (m).
pub const USF_BASE_RING_CLEARANCE_M: f32 = 2.4;
/// The renderer's pad half size is the post's footprint radius times this.
pub const USF_PAD_HALF_FRACTION: f32 = 0.85;
/// Clear ground between two US Forces base footprints (m): a soldier walks between them.
pub const USF_PAD_GAP_M: f32 = 1.0;
/// Footprint radius of the weapon rack pad (m): half the diagonal of its 3.6 x 3.0 m box.
pub const USF_WEAPON_RACK_RADIUS_M: f32 = 2.4;
/// Pad offsets `(side, forward)` from the HQ in its frame (forward looks out of the base).
///
/// BUG-522 (M85): each stands on the side of the yard where retail
/// `data/art/stamps/aefbasestamp.stamp` has it, as near its place there as the HQ allows,
/// which retail stands in the ring's left front corner and the sim in its middle. Retail
/// `(side, forward)` from the ring's middle: `armored_rifle_command_mp` (Lieutenant)
/// `(-3.8, -4.8)`, `company_weapons_pool_mp` (Captain) `(5.5, 3.0)`, `armor_command_mp`
/// (Major) `(5.6, -5.1)`, the BAR and bazooka racks `(-14.2, 4.3)` and `(-8.9, 11.9)`.
pub const USF_PLATOON_PAD: (f32, f32) = (-6.3, -8.0);
pub const USF_COMPANY_PAD: (f32, f32) = (7.58, 6.36);
pub const USF_BATTALION_PAD: (f32, f32) = (7.45, -6.95);
pub const USF_WEAPON_RACK_PAD: (f32, f32) = (-10.24, 7.17);

/// BUG-522 (M85): how far a US Forces structure is turned from the front of its base
/// (radians), as `aefbasestamp.stamp` has it; the rack halfway between its BAR and bazooka
/// racks, which stand side by side.
pub fn usf_pad_turn(kind: crate::base::base_modules::BaseModuleKind) -> f32 {
    use crate::base::base_modules::BaseModuleKind as K;
    let degrees: f32 = match kind {
        K::UsfPlatoonPost => -41.3,
        K::UsfCompanyPost => -89.7,
        K::UsfBattalionPost => 3.7,
        K::UsfWeaponRack => -54.7,
        _ => 0.0,
    };
    degrees.to_radians()
}

/// Radius of the inner fallback pads round the HQ (m).
pub const USF_INNER_PAD_RADIUS_M: f32 = 10.2;

/// Footprint radius (m) of a US Forces base module.
pub fn usf_module_radius(kind: crate::base::base_modules::BaseModuleKind) -> f32 {
    kind.building()
        .map_or(USF_WEAPON_RACK_RADIUS_M, crate::building_obstacle_radius)
}

/// Inner-ring fallback pads `(side, forward)`, every 30 degrees from the HQ's right.
pub fn usf_inner_pad_alternates() -> impl Iterator<Item = (f32, f32)> {
    (0..12).map(|k| {
        let a = k as f32 * std::f32::consts::PI / 6.0;
        (
            USF_INNER_PAD_RADIUS_M * a.pcos(),
            USF_INNER_PAD_RADIUS_M * a.psin(),
        )
    })
}

/// Whether a pad of footprint radius `radius` centred `d` m from the HQ sits inside the ring
/// with the renderer's clearance.
pub fn usf_pad_inside_ring(d: f32, radius: f32) -> bool {
    d + radius * USF_PAD_HALF_FRACTION + USF_BASE_RING_CLEARANCE_M <= USF_BASE_RING_RADIUS_M + 1e-3
}

impl SimWorld {
    /// BUG-251: whether a US Forces post or rack of footprint radius `r` (`footprint` for
    /// the ground check) fits at `(x, z)`: on the map, on clear passable ground, and
    /// [`USF_PAD_GAP_M`] clear of every base building, rubble, world building, the pads in
    /// `taken` and (raising, `exclude` its own pad) every other module pad.
    pub(crate) fn usf_pad_clear(
        &self,
        x: f32,
        z: f32,
        footprint: crate::BuildingKind,
        r: f32,
        taken: &[(f32, f32, f32)],
        exclude: Option<u32>,
    ) -> bool {
        let margin = r + crate::protocol::BUILDING_EDGE_MARGIN_M;
        let gaps = self.playable_bounds().edges_from(x, z);
        if !x.is_finite() || !z.is_finite() || gaps.iter().any(|(gap, _)| *gap < margin) {
            return false;
        }
        // A post stands on its pad from the start (BUG-524): the ground it is raised on was
        // looked at when the pad was laid.
        if exclude.is_none()
            && (self.nav.is_blocked_world(x, z) || !self.build_site_ground_clear(x, z, footprint))
        {
            return false;
        }
        let clear = |ox: f32, oz: f32, or: f32| {
            let min = or + r + USF_PAD_GAP_M;
            crate::dist_sq(x, z, ox, oz) >= min * min
        };
        self.buildings
            .iter()
            .filter(|b| b.hp > 0.0 || b.kind == crate::BuildingKind::Hq)
            .all(|b| clear(b.x, b.z, crate::building_obstacle_radius(b.kind)))
            && self
                .building_rubbles
                .iter()
                .all(|rb| clear(rb.x, rb.z, rb.radius))
            && self
                .world_buildings
                .iter()
                .filter(|wb| !wb.destroyed)
                .all(|wb| clear(wb.x, wb.z, wb.radius - USF_PAD_GAP_M + 0.5))
            && taken.iter().all(|&(tx, tz, tr)| clear(tx, tz, tr))
            && exclude.is_none_or(|own| {
                self.base_modules
                    .iter()
                    .filter(|m| m.id != own && m.building_id.is_none())
                    .all(|m| clear(m.x, m.z, usf_module_radius(m.kind)))
            })
    }
}

/// BUG-455: slots of the US Forces base ring (the renderer's `USF_BASE_WALL_SLOTS`); slot 0,
/// facing the map centre, is the gate.
pub const USF_BASE_RING_SLOTS: usize = 14;
/// BUG-455: half the ring wall's depth (m) the cover stamp covers either side of the radius.
pub const USF_BASE_RING_HALF_DEPTH_M: f32 = 1.0;
/// BUG-455: pillbox sites `(side, forward)` from the HQ in its frame (forward looks out of
/// the base), tried in order until three fit clear of the HQ and the module pads.
///
/// BUG-522 (M85): in the ring, not in the yard. Retail `aefbasestamp.stamp` stands two nests
/// in its left and right gates, at `(-14.4, -3.8)` and `(14.7, 3.8)`, looking out; the third,
/// JD's, guards the front gate beside the Captain's post. The rest are for bases with no
/// ground there.
pub const USF_INNER_PILLBOX_SITES: &[(f32, f32)] = &[
    (-14.41, -3.76),
    (14.52, 3.33),
    (5.62, 13.9),
    (-5.62, 13.9),
    (14.7, -2.5),
    (-14.7, 1.0),
    (0.6, -14.9),
    (9.2, 11.8),
    (-13.4, -6.6),
    (0.0, 12.2),
];
/// BUG-455: pillboxes inside the US Forces ring.
pub const USF_INNER_PILLBOXES: usize = 3;
/// The first so many of [`USF_INNER_PILLBOX_SITES`] are the stamp's own nests; the map
/// author laid his markers out round them.
pub const USF_STAMPED_PILLBOXES: usize = 2;

/// BUG-455: `(side, forward)` lies on the ring wall (not in its gate).
pub fn on_usf_base_ring(side: f32, forward: f32) -> bool {
    let r = (side * side + forward * forward).sqrt();
    if (r - crate::base::usf_base::USF_BASE_RING_RADIUS_M).abs() > USF_BASE_RING_HALF_DEPTH_M {
        return false;
    }
    // Slot k spans k ± half a slot round from the forward axis; slot 0 is the gate.
    let theta = side.patan2(forward);
    let slot = std::f32::consts::TAU / USF_BASE_RING_SLOTS as f32;
    theta.abs() > slot * 0.5
}

impl SimWorld {
    /// BUG-455: lay a US Forces player's base ring cover and its three inner pillboxes.
    /// No-op for every other army or a player with no HQ.
    pub(crate) fn m79_lay_usf_base(&mut self, pid: crate::PlayerId) {
        let Some((hx, hz, team, faction)) = self
            .players
            .get(pid as usize)
            .map(|p| (p.hq_x, p.hq_z, p.team, p.faction))
        else {
            return;
        };
        if faction != crate::Faction::UsForces {
            return;
        }
        let Some(hq_yaw) = self
            .buildings
            .iter()
            .find(|b| b.owner == pid && b.kind == crate::BuildingKind::Hq)
            .map(|b| b.yaw)
        else {
            return;
        };
        let (fx, fz) = (hq_yaw.psin(), hq_yaw.pcos());
        let (rx, rz) = (fz, -fx);
        // 1. The ring is Heavy cover where it stands: every cover cell the wall passes
        //    through, sampled along the arc and across its depth.
        let (pw, ph) = (self.playable_width, self.playable_height);
        let (gw, gh) = (self.map.cover.width, self.map.cover.height);
        if gw > 0 && gh > 0 && self.map.cover.cells.len() >= gw * gh {
            let r = crate::base::usf_base::USF_BASE_RING_RADIUS_M;
            let cells: std::collections::BTreeSet<usize> = (0..720)
                .flat_map(|k| {
                    let theta = k as f32 * std::f32::consts::TAU / 720.0;
                    [-1.0f32, -0.5, 0.0, 0.5, 1.0].map(move |d| {
                        let rr = r + d * USF_BASE_RING_HALF_DEPTH_M * 0.95;
                        (rr * theta.psin(), rr * theta.pcos())
                    })
                })
                .filter(|&(side, fwd)| on_usf_base_ring(side, fwd))
                .filter_map(|(side, fwd)| {
                    let (x, z) = (hx + rx * side + fx * fwd, hz + rz * side + fz * fwd);
                    self.map.cover.cell_index_at_world(x, z, pw, ph)
                })
                .collect();
            let map = std::sync::Arc::make_mut(&mut self.map);
            for i in cells {
                map.cover.cells[i] = poz2_map::COVER_CELL_HEAVY;
            }
        }
        // 2. Three .50 cal pillboxes in the ring, clear of the pads (the posts on them stand
        //    from the start).
        let r = crate::building_obstacle_radius(crate::BuildingKind::BaseBunker);
        let mut taken: Vec<(f32, f32, f32)> = self
            .base_modules
            .iter()
            .filter(|m| m.kind.faction() == faction)
            .map(|m| (m.x, m.z, crate::base::usf_base::usf_module_radius(m.kind)))
            .collect();
        let mut sites: Vec<(f32, f32, f32)> = Vec::new();
        for (i, &(side, fwd)) in USF_INNER_PILLBOX_SITES.iter().enumerate() {
            if sites.len() >= USF_INNER_PILLBOXES {
                break;
            }
            let (x, z) = (hx + rx * side + fx * fwd, hz + rz * side + fz * fwd);
            if !self.usf_pad_clear(x, z, crate::BuildingKind::BaseBunker, r, &taken, None) {
                continue;
            }
            // Facing out of the base, over the ring.
            let yaw = (x - hx).patan2(z - hz);
            // Issue #88: one of ours never aims into an emplacement on a marker.
            let into_a_neighbour = self.buildings.iter().any(|b| {
                b.team == team
                    && b.kind == crate::BuildingKind::BaseBunker
                    && crate::base::base_bunkers::emplacements_face_each_other(
                        (x, z, yaw),
                        (b.x, b.z, b.yaw),
                    )
            });
            if i >= USF_STAMPED_PILLBOXES && into_a_neighbour {
                continue;
            }
            taken.push((x, z, r));
            sites.push((x, z, yaw));
        }
        for site in sites {
            self.push_base_defense(pid, site);
        }
    }

    /// BUG-455: `b` is one of the pillboxes inside a US Forces base ring (not a map base
    /// defense).
    pub fn m79_is_usf_inner_pillbox(&self, b: &crate::PlacedBuilding) -> bool {
        b.kind == crate::BuildingKind::BaseBunker
            && self.players.get(b.owner as usize).is_some_and(|p| {
                p.faction == crate::Faction::UsForces
                    && crate::dist_sq(p.hq_x, p.hq_z, b.x, b.z)
                        < crate::base::usf_base::USF_BASE_RING_RADIUS_M.powi(2)
            })
    }
}

#[cfg(test)]
mod major_requirement_tests {
    use super::*;

    #[test]
    fn major_rule_is_the_retail_any_of_three() {
        use BuildingTech as T;
        let with = |set: &[T]| usf_major_requirement_met(|t| set.contains(&t));
        assert!(!with(&[]));
        assert!(!with(&[T::UsfActivatePlatoon]));
        assert!(!with(&[T::UsfActivateCompany]));
        assert!(with(&[T::UsfActivatePlatoon, T::UsfActivateCompany]));
        assert!(with(&[T::UsfActivatePlatoon, T::UsfMechanizedPlatoon]));
        assert!(with(&[T::UsfActivateCompany, T::UsfMechanizedCompany]));
        assert!(!with(&[T::UsfActivatePlatoon, T::UsfMechanizedCompany]));
    }
}
