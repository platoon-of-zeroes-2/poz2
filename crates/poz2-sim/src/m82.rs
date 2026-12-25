//! Milestone 82 lane C (BUG-462 to BUG-468): JD's playtest fixes in the sim.
//!
//! - **British base (BUG-462).** The Platoon and Company Command Posts are the wings of the
//!   Field HQ ([`british_post_pad`]) instead of standing on pads 11.5 m out, which the
//!   13.5 m building spacing always refused, so the posts landed 16 to 30 m away in the
//!   yard. BUG-470 (M83): each post's 25-pounder stands before that post, toward the enemy;
//!   BUG-523 (M85): in the pit retail built for it.
//! - **Two racks (BUG-463).** The Bren rack and the PIAT rack are separate structures
//!   ([`crate::BaseModuleKind::BritishWeaponRack`], [`crate::BaseModuleKind::BritishPiatRack`])
//!   side by side; BUG-470 (M83) moved them from behind the HQ to its front yard, on the
//!   enemy side, between the two posts. A British squad takes a Bren or PIAT only at that
//!   weapon's own rack ([`SimWorld::british_rack_in_reach_of`]); ordering it elsewhere
//!   walks the squad to the rack first ([`SimWorld::m82_start_rack_walk`]), the US Forces
//!   rack's walk-up pickup. Neither is a field upgrade any more.
//! - **Grenades into houses (BUG-466).** Garrisoned soldiers stood on the squad's centre
//!   for blasts, so one frag at the house took every man at its `near` 80 damage. Each
//!   now takes the blast at his own place in the hold ([`blast_model_pos`]).
//! - **House entry (BUG-467).** A Garrison order whose door point could not be planned to
//!   got a straight line through the wall, stalled, re-walked once and was dropped. The
//!   squad now walks to the reachable ground beside the door, boards when it stands as
//!   close as the ground lets it, and re-walks up to [`GARRISON_REPATHS`] times.
//! - **Stragglers (BUG-468).** Weapons reach a squad through its nearest soldier
//!   ([`engage_d2`]); a shot at a squad whose centre is out of range lands only on the
//!   men in range. A squad caps only with a soldier inside the circle.
use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::m22::BaseModuleKind;
use crate::*;

// ---------------------------------------------------------------------------------------
// BUG-462: the British base layout
// ---------------------------------------------------------------------------------------

/// HQ-frame `(side, forward)` pad of the Platoon Command Post: the right wing for someone who
/// looks out of the base (`side` counts toward the left hand).
///
/// BUG-523 (M85): retail `data/art/stamps/british_base.stamp`, measured from the Field HQ.
/// The headquarters stands at the back of its yard and the two long posts run forward on
/// either side of it, 3 m clear of its walls, open toward the field.
pub const BRITISH_PLATOON_POST_PAD: (f32, f32) = (-11.97, 6.10);
/// HQ-frame pad of the Company Command Post, the other wing. It covers the ground retail
/// gives it (from 2.7 m behind the HQ's middle to 12.7 m before it) but stands the other way
/// round there, its hut in front and its gun behind at `(10.71, 8.84)`; JD wants each
/// 25-pounder on the enemy side of its post (BUG-470).
pub const BRITISH_COMPANY_POST_PAD: (f32, f32) = (11.1, 1.2);
/// HQ-frame pads of the Bren and PIAT racks: side by side in the yard between the posts, on
/// the enemy side of the HQ (BUG-470, M83), as `british_base.stamp` has them (BUG-523, M85).
pub const BRITISH_BREN_RACK_PAD: (f32, f32) = (-4.17, 9.19);
pub const BRITISH_PIAT_RACK_PAD: (f32, f32) = (3.32, 9.11);
/// Footprint radius of one British rack (m): the US Forces rack's 3.6 x 3.0 m box.
pub const BRITISH_RACK_RADIUS_M: f32 = crate::m68::USF_WEAPON_RACK_RADIUS_M;
/// A squad takes a rack's weapon when its centre, or any of its soldiers, is this close to
/// the rack's centre (m). BUG-471 (M83): 5 m on the centre alone left a squad whose men
/// were shoved round the rack (or whose walk ended against a blocked cell) just out of
/// reach, and the pickup dropped silently.
pub const BRITISH_RACK_PICKUP_M: f32 = 6.5;
/// A squad walking to a rack stops this far from its centre, on the side it came from (m).
pub const BRITISH_RACK_APPROACH_M: f32 = BRITISH_RACK_RADIUS_M + 1.4;
/// A rack walk whose squad stopped short is re-walked at most this many times.
pub const RACK_REWALKS: u8 = 3;
/// Clear ground (m) between a British pad and anything else.
pub const BRITISH_PAD_GAP_M: f32 = 1.0;
/// Shifts tried when a pad is taken: metres forward, and for a post metres further out.
const FLANK_SLIDES: [f32; 7] = [0.0, -1.5, 1.5, -3.0, 3.0, -4.5, 4.5];
const WING_SLIDES: [f32; 3] = [0.0, 1.5, 3.0];

/// HQ-frame `(side, forward)` pad of a British command post: a wing of the HQ.
pub fn british_post_pad(kind: BaseModuleKind) -> (f32, f32) {
    match kind {
        BaseModuleKind::BritishCompanyPost => BRITISH_COMPANY_POST_PAD,
        _ => BRITISH_PLATOON_POST_PAD,
    }
}

/// How far a British structure is turned from the front of its base (radians). The racks as
/// `british_base.stamp` has them, back to back across the yard; the posts straight, their
/// models drawn half round (BUG-480).
pub fn british_pad_turn(kind: BaseModuleKind) -> f32 {
    let degrees: f32 = match kind {
        BaseModuleKind::BritishWeaponRack => -90.9,
        BaseModuleKind::BritishPiatRack => 88.8,
        _ => 0.0,
    };
    degrees.to_radians()
}

/// Footprint radius (m) of a British base module.
pub fn british_module_radius(kind: BaseModuleKind) -> f32 {
    kind.building()
        .map_or(BRITISH_RACK_RADIUS_M, crate::building_obstacle_radius)
}

/// The rack that hands out `upgrade`, for the British.
pub fn british_rack_kind(upgrade: SquadUpgrade) -> Option<BaseModuleKind> {
    match upgrade {
        SquadUpgrade::Bren => Some(BaseModuleKind::BritishWeaponRack),
        SquadUpgrade::Piat => Some(BaseModuleKind::BritishPiatRack),
        _ => None,
    }
}

/// One British weapon rack, for the renderer and the UI.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BritishRackView {
    pub module_id: u32,
    pub kind: BaseModuleKind,
    /// The weapon it hands out (`Bren` or `Piat`).
    pub weapon: SquadUpgrade,
    pub x: f32,
    pub z: f32,
    pub yaw: f32,
    /// Standing and whole: squads may take its weapon.
    pub built: bool,
    pub progress: f32,
    /// Retail entity blueprint.
    pub ebp: &'static str,
}

/// Milestone 82 sim state.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct M82State {
    /// BUG-463: squads walking to a British rack, the weapon they take there, and how often
    /// their walk was renewed.
    #[serde(default)]
    pub(crate) rack_walks: BTreeMap<SquadId, (SquadUpgrade, u8)>,
    /// BUG-467: how often each pending Garrison order re-walked to its door.
    #[serde(default)]
    pub(crate) garrison_repaths: BTreeMap<SquadId, u8>,
    /// BUG-468: `(attacker, target)` shots this tick that reach the target only through
    /// soldiers away from its centre: the attacker's position and reach.
    #[serde(skip)]
    pub(crate) straggler_fire: BTreeMap<(SquadId, SquadId), (f32, f32, f32)>,
}

impl SimWorld {
    /// BUG-462: whether a British structure that covers `discs` ([`Self::m85_post_discs`])
    /// has room: on the map, on clear ground and [`BRITISH_PAD_GAP_M`] clear of everything
    /// else (buildings, rubble, houses, the discs in `taken` and every other module pad but
    /// `exclude`).
    pub(crate) fn m82_british_pad_clear(
        &self,
        discs: &[(f32, f32, f32)],
        taken: &[(f32, f32, f32)],
        exclude: Option<u32>,
    ) -> bool {
        let (hw, hh) = (self.playable_width * 0.5, self.playable_height * 0.5);
        let on_open_ground = discs.iter().all(|&(x, z, r)| {
            let margin = r + crate::protocol::BUILDING_EDGE_MARGIN_M;
            x.is_finite()
                && z.is_finite()
                && x.abs() <= hw - margin
                && z.abs() <= hh - margin
                && !self.nav.is_blocked_world(x, z)
                && self.ground_clear_round(x, z, r)
        });
        let clear = |ox: f32, oz: f32, or: f32, gap: f32| {
            discs.iter().all(|&(x, z, r)| {
                let min = or + r + gap;
                dist_sq(x, z, ox, oz) >= min * min - 1e-3
            })
        };
        let gap = BRITISH_PAD_GAP_M;
        // BUG-632 (M86): the post that raises itself on its pad has closed that ground.
        let own_pad = self.base_modules.iter().any(|m| {
            Some(m.id) == exclude
                && m.state == crate::m22::BaseModuleState::Constructing
                && discs
                    .first()
                    .is_some_and(|d| dist_sq(d.0, d.1, m.x, m.z) < 1e-3)
        });
        (own_pad || on_open_ground)
            && self
                .buildings
                .iter()
                .filter(|b| b.hp > 0.0 || b.kind == BuildingKind::Hq)
                .filter(|b| exclude.is_none_or(|own| self.module_building_of(own) != Some(b.id)))
                .all(|b| {
                    clear(b.x, b.z, building_obstacle_radius(b.kind), gap)
                        && self
                            .m85_post_wings(b)
                            .all(|(ox, oz, or)| clear(ox, oz, or, gap))
                })
            && self
                .building_rubbles
                .iter()
                .all(|rb| clear(rb.x, rb.z, rb.radius, gap))
            && self
                .world_buildings
                .iter()
                .filter(|wb| !wb.destroyed)
                .all(|wb| clear(wb.x, wb.z, wb.radius, 0.5))
            && taken.iter().all(|&(tx, tz, tr)| clear(tx, tz, tr, gap))
            && self
                .base_modules
                .iter()
                .filter(|m| Some(m.id) != exclude && m.building_id.is_none())
                .flat_map(|m| Self::m85_post_discs(m.kind, (m.x, m.z), self.base_front(m.owner)))
                .all(|(ox, oz, or)| clear(ox, oz, or, gap))
    }

    fn module_building_of(&self, module_id: u32) -> Option<BuildingId> {
        self.base_modules
            .iter()
            .find(|m| m.id == module_id)
            .and_then(|m| m.building_id)
    }

    /// BUG-462: where `pid`'s British module `kind` stands: its own pad (posts on the HQ's
    /// wings, racks between them), else slid along that wing, further out or along the
    /// yard, else the mirrored side. `None` when none of those fits (the caller falls back
    /// to the old alternates).
    pub(crate) fn m82_british_pad_site(
        &self,
        pid: PlayerId,
        kind: BaseModuleKind,
        at: &dyn Fn(f32, f32) -> (f32, f32),
        taken: &[(f32, f32, f32)],
    ) -> Option<(f32, f32)> {
        let (side, fwd) = kind.pad_offset();
        let front = self.base_front(pid);
        let tries: Vec<(f32, f32)> = if kind.building().is_some() {
            [side, -side]
                .into_iter()
                .flat_map(|side| WING_SLIDES.map(|out| side + out * side.signum()))
                .flat_map(|side| FLANK_SLIDES.map(|s| (side, fwd + s)))
                .collect()
        } else {
            // BUG-470 (M83): a rack slides away from the HQ, further into the yard.
            FLANK_SLIDES
                .iter()
                .map(|&s| (side + s * 0.5, fwd + s.abs()))
                .chain(FLANK_SLIDES.iter().map(|&s| (-side, fwd + s)))
                .collect()
        };
        tries.into_iter().map(|(sd, fw)| at(sd, fw)).find(|&site| {
            self.m82_british_pad_clear(&Self::m85_post_discs(kind, site, front), taken, None)
        })
    }

    // -----------------------------------------------------------------------------------
    // BUG-463: the two British racks
    // -----------------------------------------------------------------------------------

    /// `pid`'s British racks (Bren, then PIAT), standing or not.
    pub fn british_weapon_racks(&self, pid: PlayerId) -> Vec<BritishRackView> {
        [SquadUpgrade::Bren, SquadUpgrade::Piat]
            .into_iter()
            .filter_map(|w| self.british_weapon_rack(pid, w))
            .collect()
    }

    /// `pid`'s British rack of `weapon` (`Bren` or `Piat`).
    pub fn british_weapon_rack(
        &self,
        pid: PlayerId,
        weapon: SquadUpgrade,
    ) -> Option<BritishRackView> {
        let kind = british_rack_kind(weapon)?;
        let m = self
            .base_modules
            .iter()
            .find(|m| m.owner == pid && m.kind == kind)?;
        let researched = self
            .players
            .get(pid as usize)
            .is_some_and(|p| p.unlocked_weapon_racks);
        Some(BritishRackView {
            module_id: m.id,
            kind,
            weapon,
            x: m.x,
            z: m.z,
            yaw: m.yaw,
            built: researched && m.is_functional(),
            progress: m.progress,
            ebp: match weapon {
                SquadUpgrade::Bren => "brit_weapon_rack_bren_lmg_mp",
                _ => "brit_weapon_rack_piat_launcher_mp",
            },
        })
    }

    /// Whether `(x, z)` is within pickup reach of `pid`'s standing rack of `weapon`.
    pub fn british_rack_in_reach(
        &self,
        pid: PlayerId,
        weapon: SquadUpgrade,
        x: f32,
        z: f32,
    ) -> bool {
        self.british_weapon_rack(pid, weapon).is_some_and(|r| {
            r.built && dist_sq(r.x, r.z, x, z) <= BRITISH_RACK_PICKUP_M * BRITISH_RACK_PICKUP_M
        })
    }

    /// BUG-471 (M83): whether squad `sq` stands within pickup reach of its owner's standing
    /// rack of `weapon`: its centre, or any one of its soldiers.
    pub fn british_rack_in_reach_of(&self, sq: &Squad, weapon: SquadUpgrade) -> bool {
        let Some(r) = self
            .british_weapon_rack(sq.owner, weapon)
            .filter(|r| r.built)
        else {
            return false;
        };
        let r2 = BRITISH_RACK_PICKUP_M * BRITISH_RACK_PICKUP_M;
        dist_sq(r.x, r.z, sq.x, sq.z) <= r2
            || (models_spread(sq)
                && (0..sq.models as usize).any(|i| {
                    let (mx, mz) = crate::model_world_pos(sq, i);
                    dist_sq(r.x, r.z, mx, mz) <= r2
                }))
    }

    /// Whether `pid` is a British player whose base has racks (any state).
    pub(crate) fn has_british_racks(&self, pid: PlayerId) -> bool {
        self.players
            .get(pid as usize)
            .is_some_and(|p| p.faction == Faction::British)
            && self.base_modules.iter().any(|m| {
                m.owner == pid
                    && matches!(
                        m.kind,
                        BaseModuleKind::BritishWeaponRack | BaseModuleKind::BritishPiatRack
                    )
            })
    }

    /// Whether squad `sq` could take `weapon` once it stands at the rack: an Infantry
    /// Section or Royal Engineers with a free slot. BUG-471 (M83): a squad already carrying
    /// one Bren (or PIAT) may take a second while a slot is free, as retail sections do.
    pub(crate) fn rack_weapon_wanted(sq: &Squad, weapon: SquadUpgrade) -> bool {
        matches!(sq.role, SquadRole::LineInfantry | SquadRole::Pioneer)
            && sq.models > 0
            && !sq.retreating
            && sq.pending_upgrade.is_none()
            && sq.has_free_weapon_slot()
            && !(sq.role == SquadRole::Pioneer
                && sq.has_flamethrower
                && weapon == SquadUpgrade::Piat)
    }

    /// Where a squad at `(sx, sz)` stands to take its weapon from `rack`.
    fn rack_approach(&self, rack: &BritishRackView, sx: f32, sz: f32) -> (f32, f32) {
        let (dx, dz) = (sx - rack.x, sz - rack.z);
        let l = dx.hypot(dz);
        let (ux, uz) = if l > 0.1 {
            (dx / l, dz / l)
        } else {
            // Straight out of the rack's front.
            (rack.yaw.sin(), rack.yaw.cos())
        };
        let spot = (
            rack.x + ux * BRITISH_RACK_APPROACH_M,
            rack.z + uz * BRITISH_RACK_APPROACH_M,
        );
        if self.nav.is_blocked_world(spot.0, spot.1) {
            // Round the rack to the first open side.
            for k in 1..8 {
                let a = uz.atan2(ux) + k as f32 * std::f32::consts::FRAC_PI_4;
                let p = (
                    rack.x + a.cos() * BRITISH_RACK_APPROACH_M,
                    rack.z + a.sin() * BRITISH_RACK_APPROACH_M,
                );
                if !self.nav.is_blocked_world(p.0, p.1) {
                    return p;
                }
            }
        }
        spot
    }

    /// BUG-463: a British `UpgradeSquad` for a Bren or PIAT given away from that weapon's
    /// rack walks the squad to the rack; the weapon is taken (and paid) when it gets there.
    /// Returns whether the order was taken this way (the caller then does nothing more).
    pub(crate) fn m82_start_rack_walk(
        &mut self,
        player_id: PlayerId,
        squad_id: SquadId,
        weapon: SquadUpgrade,
    ) -> bool {
        if british_rack_kind(weapon).is_none() || !self.has_british_racks(player_id) {
            return false;
        }
        let Some(rack) = self
            .british_weapon_rack(player_id, weapon)
            .filter(|r| r.built)
        else {
            return false;
        };
        let Some(sq) = self
            .squads
            .get(&squad_id)
            .filter(|s| s.owner == player_id && Self::rack_weapon_wanted(s, weapon))
        else {
            return false;
        };
        let (sx, sz) = (sq.x, sq.z);
        if self.british_rack_in_reach_of(sq, weapon) {
            return false;
        }
        // BUG-471 (M83): an order the player cannot pay for is refused where it is given,
        // with the "not enough munitions" call, instead of a walk that ends in nothing.
        let (mp, mun, fuel, _) = self.squad_upgrade_price(player_id, weapon);
        let r = &self.players[player_id as usize].resources;
        if r.manpower < mp || r.munitions < mun || r.fuel < fuel {
            self.note_resource_denied(player_id, mp, mun, fuel, 0);
            return true;
        }
        let (ax, az) = self.rack_approach(&rack, sx, sz);
        self.m23_cancel_for_order(squad_id);
        self.order_move_toward(player_id, squad_id, ax, az, OrderKind::None, false);
        let label = match weapon {
            SquadUpgrade::Bren => "TO THE BREN RACK",
            _ => "TO THE PIAT RACK",
        };
        self.push_ticker(sx, sz, label, TickerKind::Xp);
        self.m82.rack_walks.insert(squad_id, (weapon, 0));
        true
    }

    /// BUG-463: squads walking to a rack take its weapon on arrival; a walk that stopped
    /// short is renewed, and one whose squad, rack or need is gone is dropped.
    pub(crate) fn m82_step_rack_walks(&mut self) {
        if self.m82.rack_walks.is_empty() {
            return;
        }
        let walks: Vec<(SquadId, SquadUpgrade, u8)> = self
            .m82
            .rack_walks
            .iter()
            .map(|(&id, &(w, n))| (id, w, n))
            .collect();
        for (id, weapon, renewed) in walks {
            let Some(sq) = self.squads.get(&id) else {
                self.m82.rack_walks.remove(&id);
                continue;
            };
            let (owner, x, z) = (sq.owner, sq.x, sq.z);
            let stopped = sq.target_pos.is_none() && sq.waypoints.is_empty();
            let rack = self.british_weapon_rack(owner, weapon).filter(|r| r.built);
            if rack.is_none()
                || sq.garrisoned_in.is_some()
                || sq.boarded_in.is_some()
                || !Self::rack_weapon_wanted(sq, weapon)
            {
                self.m82.rack_walks.remove(&id);
                continue;
            }
            if self.british_rack_in_reach_of(sq, weapon) {
                self.m82.rack_walks.remove(&id);
                self.apply_each_command(
                    owner,
                    &[SimCommand::UpgradeSquad {
                        squad_id: id,
                        upgrade: weapon,
                    }],
                );
                continue;
            }
            if stopped {
                if renewed >= RACK_REWALKS {
                    // BUG-471 (M83): the player hears why nothing was taken.
                    self.m82.rack_walks.remove(&id);
                    self.push_ticker(x, z, "CAN'T REACH THE RACK", TickerKind::Critical);
                    continue;
                }
                let rack = rack.expect("checked above");
                let (ax, az) = self.rack_approach(&rack, x, z);
                self.order_move_toward(owner, id, ax, az, OrderKind::None, false);
                self.m82.rack_walks.insert(id, (weapon, renewed + 1));
            }
        }
    }

    /// The rack `squad_id` is walking to, and the weapon it takes there (UI).
    pub fn rack_walk_of(&self, squad_id: SquadId) -> Option<SquadUpgrade> {
        self.m82.rack_walks.get(&squad_id).map(|w| w.0)
    }

    // -----------------------------------------------------------------------------------
    // BUG-467: house entry
    // -----------------------------------------------------------------------------------

    /// BUG-467: the reachable ground a squad at `from` boards house `bid` from (beside a
    /// door, else against a wall).
    pub(crate) fn m82_garrison_ground_from(
        &self,
        bid: u32,
        from: (f32, f32),
    ) -> Option<(f32, f32)> {
        let b = self.world_buildings.iter().find(|b| b.id == bid)?;
        let reach = self.nav.reach_from_for(from.0, from.1, NavAgent::Infantry);
        self.garrison_ground(b, &reach, from).map(|(_, g)| g)
    }

    /// BUG-467: a stalled Garrison order of `sid` into `bid` boards when the squad already
    /// stands on (or next to) the closest ground it can reach beside the house.
    pub(crate) fn m82_garrison_close_enough(&self, sid: SquadId, bid: u32) -> bool {
        let Some((x, z)) = self.squads.get(&sid).map(|s| (s.x, s.z)) else {
            return false;
        };
        self.m82_garrison_ground_from(bid, (x, z)).is_some_and(|g| {
            let r = crate::m62::GARRISON_BOARD_ARRIVE_M + 1.0;
            dist_sq(x, z, g.0, g.1) <= r * r
        })
    }
}

/// A pending Garrison order re-walks to its door at most this many times before it is
/// given up (BUG-467; it used to be once).
pub const GARRISON_REPATHS: u8 = 3;
/// A squad whose walks all stopped short boards anyway when it stands this close to the
/// house's walls (m), instead of having its order dropped beside the house (BUG-467).
pub const GARRISON_LAST_RESORT_WALL_M: f32 = 6.0;

// ---------------------------------------------------------------------------------------
// BUG-466: soldiers in a house take a blast at their own places
// ---------------------------------------------------------------------------------------

/// Nearest place in the hold (m from the squad's centre) a garrisoned soldier stands for a
/// blast; each further man is [`GARRISON_BLAST_STEP_M`] further out, repeating every four.
pub const GARRISON_BLAST_NEAR_M: f32 = 0.9;
pub const GARRISON_BLAST_STEP_M: f32 = 0.5;

/// Where soldier `i` of `sq` takes a blast. Outside a house it is his own place
/// (`slot_offsets`); in a house too, the places he held in the squad's formation, and when
/// those are bunched (under [`GARRISON_BLAST_NEAR_M`] from the centre for every man) a ring
/// round the hold at 0.9 to 2.4 m from its centre. Before, every man stood on the centre
/// (BUG-466: one frag at the house took every man at full `near` damage); a frag on the
/// hold's centre now kills at most the nearest men and wounds the rest.
pub(crate) fn blast_model_pos(sq: &Squad, i: usize) -> (f32, f32) {
    if sq.garrisoned_in.is_some() && sq.boarded_in.is_none() {
        let spread = sq
            .slot_offsets
            .iter()
            .take(sq.model_hps.len())
            .any(|&(ox, oz)| ox.hypot(oz) >= GARRISON_BLAST_NEAR_M);
        if spread && sq.slot_offsets.len() >= sq.model_hps.len() {
            let (ox, oz) = sq.slot_offsets[i];
            return (sq.x + ox, sq.z + oz);
        }
        let n = sq.model_hps.len().max(1) as f32;
        let a = i as f32 * std::f32::consts::TAU / n + 0.37;
        let r = GARRISON_BLAST_NEAR_M + GARRISON_BLAST_STEP_M * (i % 4) as f32;
        return (sq.x + a.sin() * r, sq.z + a.cos() * r);
    }
    crate::model_world_pos(sq, i)
}

// ---------------------------------------------------------------------------------------
// BUG-468: stragglers and capture circles
// ---------------------------------------------------------------------------------------

/// Whether `sq`'s soldiers stand at their own places (infantry and teams on foot, out of
/// houses and vehicles, with a place for every man).
pub(crate) fn models_spread(sq: &Squad) -> bool {
    sq.models > 1
        && !sq.role.is_vehicle()
        && sq.garrisoned_in.is_none()
        && sq.boarded_in.is_none()
        && sq.slot_offsets.len() >= sq.models as usize
}

/// Squared distance from `(x, z)` at which a weapon reaches `target`: its centre or its
/// nearest living soldier, whichever is closer (BUG-468).
pub(crate) fn engage_d2(x: f32, z: f32, target: &Squad) -> f32 {
    let centre = dist_sq(x, z, target.x, target.z);
    if !models_spread(target) {
        return centre;
    }
    (0..target.models as usize)
        .map(|i| {
            let (mx, mz) = crate::model_world_pos(target, i);
            dist_sq(x, z, mx, mz)
        })
        .fold(centre, f32::min)
}

/// Squared distance a weapon of range `max_range` at `(x, z)` fights `target` at: its centre
/// when that is in range (accuracy and target choice as before), else its nearest soldier
/// (BUG-468: a straggler in range can be shot while the rest of his squad stands beyond).
pub(crate) fn reach_d2(x: f32, z: f32, target: &Squad, max_range: f32) -> f32 {
    let centre = dist_sq(x, z, target.x, target.z);
    if centre <= max_range * max_range {
        centre
    } else {
        engage_d2(x, z, target)
    }
}

/// Soldiers of `sq` within `reach` of `(x, z)`.
pub(crate) fn models_within(sq: &Squad, x: f32, z: f32, reach: f32) -> Vec<usize> {
    let r2 = reach * reach;
    (0..sq.model_hps.len())
        .filter(|&i| {
            let (mx, mz) = crate::model_world_pos(sq, i);
            dist_sq(x, z, mx, mz) <= r2
        })
        .collect()
}

/// BUG-468: hits of a shot that reaches `sq` only through soldiers within `reach` of the
/// shooter at `(ax, az)` land on those soldiers only (the most wounded of them first, as
/// [`crate::focused_hit_model_index`] picks). Returns the health removed.
pub(crate) fn apply_hits_to_reachable_models(
    sq: &mut Squad,
    hits: &[f32],
    rolls: &[f32],
    (ax, az, reach): (f32, f32, f32),
) -> f32 {
    let mut removed = 0.0;
    for (&dmg, &roll) in hits.iter().zip(rolls) {
        let near = models_within(sq, ax, az, reach + 0.5);
        if near.is_empty() || dmg <= 0.0 {
            continue;
        }
        let hps: Vec<f32> = near.iter().map(|&i| sq.model_hps[i]).collect();
        let i = near[crate::focused_hit_model_index(&hps, roll).min(near.len() - 1)];
        let hp = sq.model_hps[i];
        removed += dmg.min(hp);
        if dmg >= hp {
            crate::kill_model_at(sq, i);
        } else {
            sq.model_hps[i] = hp - dmg;
        }
    }
    sq.models = sq.model_hps.len() as u32;
    sq.current_model_hp = sq.model_hps.last().copied().unwrap_or(0.0);
    removed
}

/// BUG-468: whether `sq` stands in the capture circle of radius `radius` round `(px, pz)`:
/// a squad of soldiers needs one of its men inside, never only its centre (a squad split
/// across a sandbag wall used to cap with nobody on the point); a vehicle or a squad
/// without places for its men counts by its centre.
pub(crate) fn squad_in_circle(sq: &Squad, px: f32, pz: f32, radius: f32) -> bool {
    let r2 = radius * radius;
    if !models_spread(sq) {
        return dist_sq(sq.x, sq.z, px, pz) <= r2;
    }
    (0..sq.models as usize).any(|i| {
        let (mx, mz) = crate::model_world_pos(sq, i);
        dist_sq(mx, mz, px, pz) <= r2
    })
}
