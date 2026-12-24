//! Milestone 47: deep retail combat audit against the live `AttribArchive.sga`
//! (patch 4.0.24336.0) and JD's playtest fixes.
//!
//! * **Mortar cadence.** Mortars fire on the full retail shell cycle
//!   ([`crate::stats::WeaponStats::mortar_shot_cycle_secs`], 10-12 s a shell), not the
//!   bare reload floored at 2.5 s.
//! * **Suppression recovery.** The live infantry `suppression` block: `recover_rate`
//!   0.008/s, cover multipliers open 0.75 / light 2.5 / heavy 5 / garrison 500, and the
//!   x50 noncombat bonus only 7 s after the last suppressing hit.
//! * **Explosives.** The RG-42 keeps its retail far-band `0.5` (other frags 0.25); a
//!   satchel deals its retail `building_damage` bands (x4 / x2 / x0.0077 of 340) to a
//!   house, blows out the wall it lies against and flattens an ordinary house outright.
//! * **Neutral field defenses.** Finished sandbags, wire, tank traps and empty slit
//!   trenches are never auto-targeted; only an explicit attack, explosives or crushing
//!   removes them.
//! * **HMG traverse and fog.** A set-up HMG swings its gun ([`Squad::turret_yaw`]) at the
//!   weapon's retail traverse rate inside its arc and fires only once within
//!   [`HMG_FIRE_ALIGN_DEG`] of the enemy; its nearby suppression never reaches squads its
//!   team cannot see.
//! * **Garrison facing.** [`crate::SimCommand::FaceGarrison`] (and a directed move onto
//!   the squad's own house) moves a garrisoned HMG or AT gun to the windows facing that
//!   way after the retail reposition time.
//! * **Firing Positions.** The Guards' `guard_hit_the_dirt_mp` lays the squad prone and
//!   pins it in place (retail `facing_only_enable` + `posture_prone_modifier`) with the
//!   retail weapon buffs (cooldown x0.75, range +2.5 m).
//! * **Conscript merge.** Merged Conscripts keep their own model, health and defensive
//!   stats (target size 1, armor 1) while shooting the receiving squad's weapons;
//!   reinforcements are the receiving squad's own soldiers ([`ModelOrigin`]).
//! * **Slot-weapon pickup.** Any infantry squad (not a team weapon or sniper) with a free
//!   hand and slot picks up a dropped LMG or launcher as one more carrier.
//! * **AI wire.** Level 10+ AIs string barbed wire along the enemy side of their sandbags.
//! * **Team start picks.** [`crate::MatchRules::team_start_assignments`] seats each player
//!   on the start their team chose for them, kept secret from the enemy team by `poz2-net`.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::protocol::FieldDefenseKind;
use crate::{
    CoverLevel, FieldDefense, PlayerId, SIM_DT, SimWorld, Squad, SquadId, SquadRole, WorldBuilding,
    dist_sq, penetration_ratio, wrap_angle,
};

// ------------------------------------------------------------------ explosives

/// Live `rg_42_mp` `area_effect/damage` far band (`1 / 0.75 / 0.5`): wider lethal reach
/// than every other hand frag's `0.25`.
pub const RG42_FAR_DAMAGE_MULT: f32 = 0.5;
/// Live `penal_troop_satchel_charge_mp` `area_effect/building_damage` near / mid / far
/// multipliers of its 340 damage, by the house's distance from the charge (`distance`
/// 1.25 / 2.5 / 3.75 m).
pub const SATCHEL_BUILDING_DAMAGE_BANDS: (f32, f32, f32) = (4.0, 2.0, 0.0077);
/// A satchel this close (m) to a wall blows that wall section out whatever the damage.
pub const SATCHEL_BREACH_REACH_M: f32 = 2.5;

/// Structural damage a satchel deals a house whose nearest wall is `gap` metres away.
pub fn satchel_structure_damage(gap: f32) -> f32 {
    let (near, mid, far) = SATCHEL_BUILDING_DAMAGE_BANDS;
    let r = crate::SATCHEL_BLAST_RADIUS;
    let mult = if gap <= r * 0.25 {
        near
    } else if gap <= r * 0.5 {
        mid
    } else if gap <= r * 0.75 {
        far
    } else {
        0.0
    };
    crate::SATCHEL_DAMAGE * mult
}

/// Distance (m) from `(x, z)` to the house's footprint (`0` inside it).
pub fn footprint_gap(b: &WorldBuilding, x: f32, z: f32) -> f32 {
    let (hw, hd) = b.footprint_half_extents();
    let (s, c) = b.footprint_yaw.sin_cos();
    let (dx, dz) = (x - b.x, z - b.z);
    // Local axes: x along (cos, sin), z along (-sin, cos).
    let lx = dx * c + dz * s;
    let lz = -dx * s + dz * c;
    let ox = (lx.abs() - hw).max(0.0);
    let oz = (lz.abs() - hd).max(0.0);
    (ox * ox + oz * oz).sqrt()
}

// ------------------------------------------------------------------ neutral defenses

/// Whether a field defense is neutral ground: never picked as an automatic target. Finished
/// sandbags, wire and tank traps belong to nobody in a fight; a slit trench only counts as
/// enemy while somebody fights from it. Bunkers, caches, emplacements and mines (handled
/// apart) stay enemy structures. Unfinished free blueprints stay fair game (Milestone 46).
pub fn is_neutral_defense(d: &FieldDefense, trench_manned: bool) -> bool {
    if d.build_progress < 0.999 {
        return false;
    }
    match d.kind {
        FieldDefenseKind::Sandbags | FieldDefenseKind::BarbedWire | FieldDefenseKind::TankTrap => {
            true
        }
        FieldDefenseKind::SlitTrench => !trench_manned,
        _ => false,
    }
}

// ------------------------------------------------------------------ HMG traverse

/// A set-up HMG fires only once its gun points within this many degrees of the enemy.
pub const HMG_FIRE_ALIGN_DEG: f32 = 8.0;
/// Traverse (deg/s) for a gun whose weapon authors none.
pub const HMG_DEFAULT_TRAVERSE_DEG_PER_SEC: f32 = 45.0;

/// Swing a set-up HMG's gun toward `to_target_yaw` for one tick (inside the arc of
/// `half_arc` radians round its carriage facing) and report whether it may fire.
pub fn traverse_hmg(sq: &mut Squad, to_target_yaw: f32, half_arc: f32) -> bool {
    let rate = if sq.weapon.traverse_deg_per_sec > 0.0 {
        sq.weapon.traverse_deg_per_sec
    } else {
        HMG_DEFAULT_TRAVERSE_DEG_PER_SEC
    };
    // The gun sits on the carriage: clamp the wanted line into the arc.
    let rel_want = wrap_angle(to_target_yaw - sq.facing_yaw).clamp(-half_arc, half_arc);
    let rel_now = wrap_angle(sq.turret_yaw - sq.facing_yaw).clamp(-half_arc, half_arc);
    let max_t = rate.to_radians() * SIM_DT;
    let rel_next = rel_now + (rel_want - rel_now).clamp(-max_t, max_t);
    sq.turret_yaw = wrap_angle(sq.facing_yaw + rel_next);
    wrap_angle(to_target_yaw - sq.turret_yaw).abs() <= HMG_FIRE_ALIGN_DEG.to_radians()
}

// ------------------------------------------------------------------ conscript merge

/// Where a soldier of a squad came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum ModelOrigin {
    /// The squad's own soldier (spawned, reinforced).
    #[default]
    Native,
    /// A Conscript merged in: keeps the Conscript model and defensive stats.
    MergedConscript,
}

/// Retail `base_conscript_soldier_mp` `health_ext/target_size`.
pub const CONSCRIPT_TARGET_SIZE: f32 = 1.0;
/// Retail `base_conscript_soldier_mp` `health_ext/armor`.
pub const CONSCRIPT_ARMOR: f32 = 1.0;

impl Squad {
    /// Origin of soldier `slot` (an index into [`Squad::model_hps`]).
    pub fn model_origin(&self, slot: usize) -> ModelOrigin {
        self.model_origins.get(slot).copied().unwrap_or_default()
    }

    /// Soldiers of this squad that are merged-in Conscripts.
    pub fn merged_conscript_count(&self) -> usize {
        self.model_origins
            .iter()
            .filter(|o| **o == ModelOrigin::MergedConscript)
            .count()
    }

    /// The Guards' "Firing Positions" is on: render lays the squad prone.
    pub fn is_prone_firing_positions(&self) -> bool {
        self.firing_positions_active
    }

    /// Keep [`Squad::model_origins`] slot for slot with [`Squad::model_hps`]: new soldiers
    /// (reinforcements) are native, and a squad with no merged soldier left drops the list.
    pub(crate) fn sync_model_origins(&mut self) {
        if self.model_origins.is_empty() {
            return;
        }
        self.model_origins
            .resize(self.model_hps.len(), ModelOrigin::Native);
        if !self.model_origins.contains(&ModelOrigin::MergedConscript) {
            self.model_origins.clear();
        }
    }

    /// Whether this is a Conscript squad (its soldiers merge as Conscripts).
    pub fn is_conscript_squad(&self) -> bool {
        let name = self.display_name.to_ascii_lowercase();
        let stem = self.retail_squad.to_ascii_lowercase();
        stem.contains("conscript") || (stem.is_empty() && name.contains("conscript"))
    }
}

/// Damage multiplier on a hit that lands on a merged Conscript instead of one of the
/// squad's own soldiers: the shot was rolled against the squad's target size and armor, so
/// scale it by the Conscript's odds over the squad's (`hit x penetration`).
pub fn merged_conscript_hit_mult(
    hit_chance: f32,
    size_mult: f32,
    pen: f32,
    squad_armor: f32,
) -> f32 {
    let squad_hit = hit_chance.clamp(0.0, 1.0);
    let squad_pen = penetration_ratio(pen, squad_armor);
    if squad_hit <= 0.0 || squad_pen <= 0.0 {
        return 1.0;
    }
    let conscript_hit =
        (hit_chance / size_mult.max(0.05) * CONSCRIPT_TARGET_SIZE.max(0.5)).clamp(0.0, 1.0);
    let conscript_pen = penetration_ratio(pen, CONSCRIPT_ARMOR);
    (conscript_hit * conscript_pen) / (squad_hit * squad_pen)
}

// ------------------------------------------------------------------ slot pickups

/// Handheld weapons a squad may carry when its retail `max_weapon_slots` is unknown.
pub const DEFAULT_PICKUP_SLOT_CAP: u32 = 2;

/// Slot weapons the squad's soldiers hold (carriers of every slot weapon).
pub fn held_slot_carriers(sq: &Squad) -> u32 {
    sq.slot_weapons.iter().map(|s| s.carriers).sum()
}

/// Whether `sq` can pick up a dropped `upgrade` weapon: an infantry squad (not a team
/// weapon, sniper or passenger) with a soldier whose hands are free and a slot left.
pub fn can_pick_up_slot_item(sq: &Squad, upgrade: crate::SquadUpgrade) -> bool {
    if !sq.role.is_infantry()
        || sq.role.is_team_weapon()
        || sq.role == SquadRole::Sniper
        || sq.boarded_in.is_some()
        || sq.models == 0
    {
        return false;
    }
    if upgrade == crate::SquadUpgrade::Flamethrower {
        return !sq.has_flamethrower && !sq.has_minesweeper && sq.has_free_weapon_slot();
    }
    let cap = if sq.weapon_slots_max > 0 {
        u32::from(sq.weapon_slots_max)
    } else {
        DEFAULT_PICKUP_SLOT_CAP
    };
    let held = held_slot_carriers(sq);
    // Milestone 63: a weapon the squad is fielded with and never drops fills its retail
    // `slot_size` (the Jaeger Command G43s none, the two FG 42 one), not one slot a carrier.
    let slots: u32 = sq
        .slot_weapons
        .iter()
        .map(|s| {
            if s.fixed {
                u32::from(s.item_slots)
            } else {
                s.carriers
            }
        })
        .sum();
    slots < cap && held < sq.models
}

// ------------------------------------------------------------------ AI wire

/// Metres from a sandbag wall's centre line to its enemy face: the deepest retail wall's
/// simbox half depth (Soviet and US walls, 0.9 m). BUG-229 (M66): the wire goes tight
/// against that face (it stood 2.8 m out, leaving a lane where enemy infantry took the
/// wall's cover from the wired side).
pub const AI_WIRE_OFFSET_M: f32 = 0.9;
/// Wire half depth ([`crate::m66::WIRE_HALF_DEPTH_M`]) plus a 0.2 m gap, so the wire's
/// footprint just clears the sandbags' own.
pub const AI_WIRE_CLEARANCE_M: f32 = 0.7;

/// Where the AI lays wire for a sandbag wall at `(x, z)` whose cover faces the unit vector
/// `(ax, az)` toward the enemy: the same yaw, on the enemy side.
pub fn ai_wire_spot(x: f32, z: f32, ax: f32, az: f32) -> (f32, f32) {
    let off = AI_WIRE_OFFSET_M + AI_WIRE_CLEARANCE_M;
    (x + ax * off, z + az * off)
}

// ------------------------------------------------------------------ team start picks

/// Start slot (index into the side's start list) for every player of `players`
/// (`(team, ...)` in setup order): the team's pick where it made one, else the lowest free
/// slot of that side. Picks out of range or claimed twice fall back to the free slots.
pub fn resolve_team_start_slots(
    teams: &[u8],
    side_sizes: [usize; 2],
    picks: &[(PlayerId, usize)],
) -> Vec<usize> {
    let pick_of: BTreeMap<PlayerId, usize> = picks.iter().copied().collect();
    let mut out = vec![usize::MAX; teams.len()];
    let mut taken: [Vec<bool>; 2] = [
        vec![false; side_sizes[0].max(1)],
        vec![false; side_sizes[1].max(1)],
    ];
    for (i, &t) in teams.iter().enumerate() {
        let side = usize::from(t.min(1));
        if let Some(&want) = pick_of.get(&(i as PlayerId))
            && want < side_sizes[side]
            && !taken[side][want]
        {
            taken[side][want] = true;
            out[i] = want;
        }
    }
    let mut overflow = [0usize; 2];
    for (i, &t) in teams.iter().enumerate() {
        if out[i] != usize::MAX {
            continue;
        }
        let side = usize::from(t.min(1));
        let free = taken[side].iter().take(side_sizes[side]).position(|t| !t);
        match free {
            Some(k) => {
                taken[side][k] = true;
                out[i] = k;
            }
            // More players than starts: the extra bases beside the side's starts, as the
            // seat order does.
            None => {
                out[i] = side_sizes[side] + overflow[side];
                overflow[side] += 1;
            }
        }
    }
    out
}

// ------------------------------------------------------------------ state

/// Milestone 47 bookkeeping.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct M47State {
    /// Garrisoned HMGs and AT guns ordered to face a direction: squad -> yaw.
    #[serde(default)]
    pub garrison_facing: BTreeMap<SquadId, f32>,
}

impl SimWorld {
    /// `SimCommand::FaceGarrison`: a garrisoned HMG or AT gun moves to the windows facing
    /// `yaw` (after [`crate::m44::GARRISON_WINDOW_REPOSITION_SECS`]). Returns whether the
    /// order was taken.
    pub(crate) fn order_face_garrison(
        &mut self,
        player_id: PlayerId,
        squad_id: SquadId,
        yaw: f32,
    ) -> bool {
        let ok = self.squads.get(&squad_id).is_some_and(|s| {
            s.owner == player_id
                && s.models > 0
                && s.garrisoned_in.is_some()
                && matches!(s.role, SquadRole::MachineGun | SquadRole::AtGun)
        });
        if ok {
            self.m47.garrison_facing.insert(squad_id, wrap_angle(yaw));
        }
        ok
    }

    /// The yaw a garrisoned gun was ordered to face, if any.
    pub fn garrison_facing_order(&self, squad_id: SquadId) -> Option<f32> {
        self.m47.garrison_facing.get(&squad_id).copied()
    }

    /// The window yaw a faced garrison gun wants: the window of house `bid` that looks
    /// most nearly along the ordered yaw.
    pub(crate) fn m47_faced_window_yaw(&self, squad_id: SquadId, bid: u32) -> Option<f32> {
        let yaw = *self.m47.garrison_facing.get(&squad_id)?;
        let b = self
            .world_buildings
            .iter()
            .find(|b| b.id == bid && !b.destroyed)?;
        let (tx, tz) = (b.x + yaw.sin() * 60.0, b.z + yaw.cos() * 60.0);
        b.windows_facing(tx, tz)
            .first()
            .map(|w| w.yaw)
            .or(Some(yaw))
    }

    /// Whether a click at `(x, z)` lands on the house squad `squad_id` is garrisoned in.
    pub(crate) fn m47_click_on_own_house(&self, squad_id: SquadId, x: f32, z: f32) -> bool {
        let Some(bid) = self.squads.get(&squad_id).and_then(|s| s.garrisoned_in) else {
            return false;
        };
        self.world_buildings
            .iter()
            .find(|b| b.id == bid && !b.destroyed)
            .is_some_and(|b| footprint_gap(b, x, z) <= 1.5)
    }

    /// Per-tick Milestone 47 upkeep: forget facing orders of guns that left their house,
    /// keep model origins in step, and hold Firing Positions squads in place.
    pub(crate) fn step_m47(&mut self) {
        let squads = &self.squads;
        self.m47.garrison_facing.retain(|id, _| {
            squads
                .get(id)
                .is_some_and(|s| s.models > 0 && s.garrisoned_in.is_some())
        });
        for sq in self.squads.values_mut() {
            sq.sync_model_origins();
        }
    }

    /// A satchel that went off at `(gx, gz)`: each house in reach takes the retail
    /// `building_damage` band of the charge on every panel it reaches (BUG-301), and the
    /// wall section it lay against is blown out.
    pub(crate) fn m47_satchel_vs_houses(
        &mut self,
        gx: f32,
        gz: f32,
        source: Option<&crate::DamageSource>,
    ) {
        let reach = crate::SATCHEL_BLAST_RADIUS * 0.75;
        let hits: Vec<(u32, f32)> = self
            .world_buildings
            .iter()
            .filter(|b| !b.destroyed)
            .map(|b| (b.id, footprint_gap(b, gx, gz)))
            .filter(|&(_, gap)| gap <= reach)
            .collect();
        for (id, gap) in hits {
            if gap <= SATCHEL_BREACH_REACH_M
                && let Some(b) = self.world_buildings.iter_mut().find(|b| b.id == id)
            {
                // The wall the charge lay against (the roof only if it was set inside).
                let face = if dist_sq(gx, gz, b.x, b.z) > 0.25 {
                    b.face_toward(gx, gz)
                } else {
                    crate::m26::BREACH_ROOF
                };
                b.breached_faces |= face;
            }
        }
        self.satchel_on_houses(gx, gz, source);
    }
}

/// Recovery multiplier for a squad in `cover` (re-exported for tests and tools).
pub fn suppression_recover_mult(cover: CoverLevel, garrisoned: bool) -> f32 {
    crate::suppression_cover_recover_mult(cover, garrisoned)
}

// ------------------------------------------------------------------ Firing Positions

/// Live `guard_hit_the_dirt_mp` `cooldown_weapon_modifier` (multiplication).
pub const FIRING_POSITIONS_COOLDOWN_MULT: f32 = 0.75;
/// Live `guard_hit_the_dirt_mp` `range_weapon_modifier` (addition, m).
pub const FIRING_POSITIONS_RANGE_ADD_M: f32 = 2.5;

/// Whether an ability stem / name key is the Guards' "Firing Positions" stance.
pub fn is_firing_positions_key(key: &str) -> bool {
    let k = key.to_ascii_lowercase();
    k.contains("hit_the_dirt") || k.contains("firing_position") || k.contains("firing position")
}

/// A Firing Positions squad given a move: it stays put and turns to face where it was sent.
pub fn hold_prone_squad(sq: &mut Squad) {
    let dest = sq.waypoints.last().copied().or(sq.target_pos);
    if let Some((x, z)) = dest
        && dist_sq(sq.x, sq.z, x, z) > 0.25
    {
        let yaw = (x - sq.x).atan2(z - sq.z);
        sq.facing_yaw = yaw;
        sq.turret_yaw = yaw;
    }
    sq.waypoints.clear();
    sq.target_pos = None;
    sq.cur_speed = 0.0;
}
