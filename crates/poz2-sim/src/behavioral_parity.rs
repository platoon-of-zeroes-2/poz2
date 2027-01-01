//! Retail behavior the audit of v0.88.0 found missing or wrong, against `AttribArchive.sga`
//! (patch 4.0.24336.0): squads that follow a vehicle they are to snare, the buildings and
//! upgrades that unlock a snare, direct fire stopped by houses, and what the army's area
//! abilities do to the units inside them.

use poz2_map::CrushTier;

use crate::combat::structure_guns::CannonBlast;
use crate::protocol::{BuildingKind, BuildingTech, SquadRole};
use crate::{
    DamageSource, Faction, FieldDefense, FieldDefenseKind, OrderKind, PlayerId, SIM_DT, ShotEvent,
    SimWorld, Squad, SquadId, TeamId, dist_sq,
};

// ------------------------------------------------------------------ BUG-671: the chase

/// How often a squad walking up to a unit plans its walk again (s).
pub(crate) const CHASE_REPLAN_SECS: f32 = 0.5;
/// How far the unit must have moved from where the last walk was aimed (m).
const CHASE_REPLAN_MOVED_M: f32 = 1.5;
/// Walks in a row that ended out of reach and no nearer: the order is given up.
pub(crate) const CHASE_MAX_STALLS: u8 = 4;
/// A snare clicked this near a visible enemy vehicle means that vehicle (m).
const SNARE_CLICK_REACH_M: f32 = 5.0;

impl SimWorld {
    /// The visible enemy vehicle nearest a click at `at`, within [`SNARE_CLICK_REACH_M`].
    pub(crate) fn enemy_vehicle_under_click(
        &self,
        team: TeamId,
        at: (f32, f32),
    ) -> Option<SquadId> {
        self.squads
            .values()
            .filter(|t| t.team != team && t.models > 0 && t.role.is_vehicle())
            .map(|t| (t.id, dist_sq(at.0, at.1, t.x, t.z)))
            .filter(|&(id, d)| {
                d <= SNARE_CLICK_REACH_M * SNARE_CLICK_REACH_M
                    && self.is_squad_visible_to_team(id, team)
            })
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(id, _)| id)
    }

    /// Squad `id` walks toward the target of its pending ability and is not in reach yet:
    /// plan again after a unit that drove on, and give the order up when its walks end
    /// without coming nearer, or its target is dead or out of sight at the end of the walk.
    pub(crate) fn chase_ability_target(&mut self, id: SquadId) {
        let Some(mut p) = self.m23.pending_abilities.remove(&id) else {
            return;
        };
        let Some((x, z, team, halted)) = self.squads.get(&id).map(|s| {
            let halted = s.waypoints.is_empty() && s.target_pos.is_none();
            (s.x, s.z, s.team, halted)
        }) else {
            return;
        };
        let unit = match p.target_squad {
            None => None,
            Some(t) => match self.squads.get(&t).filter(|t| t.models > 0) {
                Some(t) => Some((t.x, t.z, self.is_squad_visible_to_team(t.id, team))),
                // Dead: nothing left to walk to.
                None => {
                    self.halt(id);
                    return;
                }
            },
        };
        let Some((tx, tz, true)) = unit else {
            // A point on the ground, or a unit lost from sight: the walk goes on to where it
            // was aimed and ends there.
            if !halted {
                self.m23.pending_abilities.insert(id, p);
            }
            return;
        };
        p.replan_secs = (p.replan_secs - SIM_DT).max(0.0);
        let moved = dist_sq(tx, tz, p.target.0, p.target.1).sqrt() > CHASE_REPLAN_MOVED_M;
        if halted {
            let d = dist_sq(x, z, tx, tz);
            let nearer = p.nearest_sq <= 0.0 || d.sqrt() < p.nearest_sq.sqrt() - 0.5;
            p.stalls = if nearer || moved { 0 } else { p.stalls + 1 };
            p.nearest_sq = d;
            if p.stalls >= CHASE_MAX_STALLS {
                return;
            }
        }
        if p.replan_secs <= 0.0 && (moved || halted) {
            p.replan_secs = CHASE_REPLAN_SECS;
            p.target = (tx, tz);
            self.walk_into_range(id, p.target, p.range);
        }
        self.m23.pending_abilities.insert(id, p);
    }

    fn halt(&mut self, id: SquadId) {
        if let Some(sq) = self.squads.get_mut(&id) {
            sq.waypoints.clear();
            sq.target_pos = None;
            sq.cur_speed = 0.0;
            sq.order = OrderKind::None;
        }
    }
}

// ------------------------------------------------------------------ BUG-672: snare gates

/// The sim building a retail `required_structure` names.
pub(crate) fn retail_structure_kind(ebps: &str) -> Option<BuildingKind> {
    Some(match ebps {
        "bereich_festung_mp" | "british_building_1_mp" => BuildingKind::Barracks,
        "dolch_aktionen_mp" | "light_armor_support_mp" => BuildingKind::SupportDepot,
        "infantry_support_mp" => BuildingKind::MotorPool,
        _ => return None,
    })
}

impl SimWorld {
    /// Whether `player_id` has Grenadiers in the field. They come out of an Infanterie
    /// Kompanie, so one has stood and their Panzerfaust is open; a match that starts with
    /// them, or a Kompanie lost since, does not take it away (a choice of the sim).
    pub(crate) fn fields_grenadiers(&self, player_id: PlayerId) -> bool {
        self.squads.values().any(|s| {
            s.owner == player_id
                && s.models > 0
                && self
                    .squad_kit(s)
                    .is_some_and(|k| k.sbps == "grenadier_squad_mp")
        })
    }

    /// Player upgrades the Oberkommando West's headquarters grant: `building_1` from a
    /// Mechanized Regiment HQ, `building_2` from Panzer Authorization, `building_3` from
    /// Mechanized Battlegroup Support, and `panzerschreck_unlocked` from the Mechanized or
    /// Schwerer HQ or that same research.
    pub(crate) fn okw_headquarters_upgrades(&self, player_id: PlayerId) -> Vec<&'static str> {
        let okw = |p: &crate::PlayerState| p.faction == Faction::Okw;
        if !self.players.get(player_id as usize).is_some_and(okw) {
            return Vec::new();
        }
        let mechanized = self.has_building(player_id, BuildingKind::SupportDepot);
        let schwerer = self.has_building(player_id, BuildingKind::MotorPool);
        let support = self.has_building_tech(player_id, BuildingTech::OkwBattlegroupMechanized);
        let panzer = self.has_building_tech(player_id, BuildingTech::OkwPanzerAuthorization);
        [
            (mechanized, "building_1"),
            (panzer, "building_2"),
            (support, "building_3"),
            (mechanized || schwerer || support, "panzerschreck_unlocked"),
        ]
        .into_iter()
        .filter_map(|(on, upgrade)| on.then_some(upgrade))
        .collect()
    }
}

// ------------------------------------------------------------------ BUG-675: OKW wire

/// `reinforced_barbed_wire_fence_mp` `health_ext.hitpoints`; every other fence has 110.
pub(crate) const REINFORCED_WIRE_HP: f32 = 200.0;
/// Its `construction_ext.construction_time` 36 against the common fence's 12.
pub(crate) const REINFORCED_WIRE_WORK_MULT: f32 = 3.0;

impl FieldDefense {
    /// Whether this is the Sturmpioneers' "Reinforced Steel Barricade", which light vehicles
    /// cannot crush (`impass_ext.light_crush true`).
    pub fn is_reinforced_wire(&self) -> bool {
        self.kind == FieldDefenseKind::BarbedWire
            && self.faction == Faction::Okw
            && self.max_hp >= REINFORCED_WIRE_HP
    }

    /// The lightest vehicle class that drives over it (retail `impass_ext`): the
    /// Volksgrenadiers' Razor Wire (0,0,0) goes under anything on wheels or tracks.
    pub fn crush_tier(&self) -> Option<CrushTier> {
        if self.kind == FieldDefenseKind::BarbedWire && !self.is_reinforced_wire() {
            return Some(CrushTier::Light);
        }
        crate::vehicles::vehicle_crush::built_defense_crush_tier(self.kind, self.faction)
    }
}

// ------------------------------------------------------------------ BUG-676: houses stop shells

/// How deep in a house's footprint a target may stand and still be shot at past its wall (m):
/// a man pressed to the plaster, not one on the far side of the room.
const WALL_HUG_M: f32 = 1.5;
/// How far behind the face of the wall a stopped shell bursts (m).
const WALL_BURST_DEPTH_M: f32 = 0.1;

/// Whether `gun`'s shell is stopped by a house: a flat-shooting cannon whose retail weapon is
/// not `piercing`. Flames, mortars and rockets are no shells of that kind.
fn stopped_by_houses(gun: &Squad) -> bool {
    gun.weapon.is_cannon
        && !gun.weapon.is_mortar
        && !matches!(gun.role, SquadRole::Mortar | SquadRole::RocketArtillery)
        && !crate::squad_fires_flame(gun)
        && !crate::combat::shot_blockers::shell_pierces(gun)
}

/// What a shot is aimed at, when that is itself a structure: its own walls do not stop it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum AimedAt {
    #[default]
    Open,
    /// The garrison of a map house, or the house.
    House(u32),
    /// A base building.
    Building(crate::BuildingId),
}

impl AimedAt {
    /// The house `target` sits in, if any.
    pub(crate) fn squad(target: &Squad) -> Self {
        target.garrisoned_in.map_or(Self::Open, Self::House)
    }
}

impl SimWorld {
    /// Where a shell of `gun` at `target` strikes the first standing building in its way.
    /// `None`: a clear line to the target's middle, or a gun no house stops.
    pub(crate) fn house_wall_before(&self, gun: &Squad, target: &Squad) -> Option<(f32, f32)> {
        self.house_wall_on_line(gun, (target.x, target.z), AimedAt::squad(target))
    }

    /// The wall of the first standing building (a map house or a finished base building of
    /// either side, retail `is_shot_blocking`) on the line from `gun` to `at`, a hand's breadth
    /// inside it. What the gun stands in, what it is `aimed_at`, and a wall `at` is pressed
    /// against from outside do not count.
    pub(crate) fn house_wall_on_line(
        &self,
        gun: &Squad,
        at: (f32, f32),
        aimed_at: AimedAt,
    ) -> Option<(f32, f32)> {
        if !stopped_by_houses(gun) {
            return None;
        }
        self.wall_between((gun.x, gun.z), gun.garrisoned_in, at, aimed_at)
    }

    /// [`Self::house_wall_on_line`] from any point, for the guns of emplacements.
    pub(crate) fn wall_between(
        &self,
        from: (f32, f32),
        own_house: Option<u32>,
        at: (f32, f32),
        aimed_at: AimedAt,
    ) -> Option<(f32, f32)> {
        self.wall_on_line(from, own_house, at, aimed_at, true)
    }

    /// The same; `map_houses` false: the houses of the map do not stop it, the buildings of
    /// either side do.
    pub(crate) fn wall_on_line(
        &self,
        from: (f32, f32),
        own_house: Option<u32>,
        at: (f32, f32),
        aimed_at: AimedAt,
        map_houses: bool,
    ) -> Option<(f32, f32)> {
        let (gx, gz) = from;
        let (dx, dz) = (at.0 - gx, at.1 - gz);
        let len = (dx * dx + dz * dz).sqrt();
        if len < 0.5 {
            return None;
        }
        // First point of the line, in metres from the gun, that `inside` holds.
        let steps = (len / 0.25).ceil() as u32;
        let entry = |inside: &dyn Fn(f32, f32) -> bool| {
            (0..=steps)
                .map(|i| i as f32 / steps as f32)
                .find(|f| inside(gx + dx * f, gz + dz * f))
                .map(|f| f * len)
        };
        let mut first = f32::MAX;
        for b in self.world_buildings.iter().filter(|_| map_houses) {
            if b.destroyed
                || aimed_at == AimedAt::House(b.id)
                || Some(b.id) == own_house
                || !crate::garrison::house_breaches::segment_crosses_footprint(
                    b, gx, gz, at.0, at.1,
                )
                || b.footprint_contains(gx, gz, 0.0)
            {
                continue;
            }
            let Some(hit) = entry(&|x, z| b.footprint_contains(x, z, 0.0)) else {
                continue;
            };
            if b.footprint_contains(at.0, at.1, 0.0) && len - hit <= WALL_HUG_M {
                continue;
            }
            first = first.min(hit);
        }
        for b in &self.buildings {
            let r = crate::building_obstacle_radius(b.kind);
            if b.hp <= 0.0
                || !b.is_complete()
                || aimed_at == AimedAt::Building(b.id)
                || crate::dist_sq(b.x, b.z, gx, gz) <= r * r
            {
                continue;
            }
            // The disc's near edge on the line.
            let along = ((b.x - gx) * dx + (b.z - gz) * dz) / len;
            let off2 = crate::dist_sq(b.x, b.z, gx, gz) - along * along;
            if off2 >= r * r {
                continue;
            }
            let hit = along - (r * r - off2).sqrt();
            let hugs = crate::dist_sq(b.x, b.z, at.0, at.1) <= r * r && len - hit <= WALL_HUG_M;
            if hit < 0.0 || hit >= len || hugs {
                continue;
            }
            first = first.min(hit);
        }
        (first < f32::MAX).then(|| {
            let f = (first + WALL_BURST_DEPTH_M) / len;
            (gx + dx * f, gz + dz * f)
        })
    }

    /// Where a shell of `gun` that flies toward `at` comes down: there, or on the first
    /// standing building in between.
    pub(crate) fn shell_stops_at(
        &self,
        gun: &Squad,
        at: (f32, f32),
        aimed_at: AimedAt,
    ) -> (f32, f32) {
        self.house_wall_on_line(gun, at, aimed_at).unwrap_or(at)
    }

    /// Burst a shell of `gun` on the building wall at `wall` at once (an ability's shot).
    pub(crate) fn burst_on_wall(&mut self, gun: &Squad, wall: (f32, f32)) {
        let (shot, blast) = shell_on_wall(gun, wall);
        self.last_shots.push(shot);
        self.arm_gun_blast(&gun.weapon);
        self.apply_aoe_blast_hit(
            blast.x,
            blast.z,
            blast.radius,
            blast.damage,
            0.0,
            Some(&blast.source),
            blast.structure,
            gun.weapon.aoe,
            None,
        );
        self.disarm_gun_blast();
    }
}

/// The shot of `gun` and its burst on a house wall at `at`: the house takes the shell, men
/// beside the wall its splash.
pub(crate) fn shell_on_wall(gun: &Squad, at: (f32, f32)) -> (ShotEvent, CannonBlast) {
    let w = &gun.weapon;
    let shot = ShotEvent {
        shooter_id: Some(gun.id),
        hardpoint: Some(gun.main_hardpoint()),
        from: (gun.x, gun.z),
        to: at,
        team: gun.team,
        is_cannon: true,
        hit: false,
        penetrated: false,
        is_sniper: false,
        sniper_kill: false,
        weapon_stem: crate::combat::weapon_stem::shot_stem(w),
    };
    let blast = CannonBlast {
        x: at.0,
        z: at.1,
        radius: w.aoe_radius.max(1.0),
        damage: w.damage * w.infantry_dmg_mult,
        structure: w.damage * crate::GARRISON_CANNON_STRUCTURE_MULT,
        source: DamageSource::from_squad(gun),
        direct: None,
        suppresses: false,
        gun: None,
    };
    (shot, blast)
}

// ------------------------------------------------------------------ BUG-678: garrisons

impl SimWorld {
    /// Whether garrisoned squad `id` reaches its ordered target from where it stands.
    fn garrison_target_in_reach(&self, id: SquadId) -> bool {
        self.squads
            .get(&id)
            .and_then(|sq| self.attack_target_gap(sq))
            .is_some_and(|(dist, engage, ..)| dist <= engage)
    }

    /// An attack order for a squad in a house: with the target seen and in range it stays
    /// inside and makes it its target before all others; an MG carries its gun to the window
    /// that looks that way. `false`: not in a house, or the target is out of reach (the squad
    /// comes out after it).
    pub(crate) fn garrison_takes_target(&mut self, id: SquadId, target: SquadId) -> bool {
        let Some(sq) = self.squads.get_mut(&id) else {
            return false;
        };
        if sq.garrisoned_in.is_none() || sq.retreating {
            return false;
        }
        let before = std::mem::replace(&mut sq.order, OrderKind::AttackSquad(target));
        if !self.garrison_target_in_reach(id) {
            if let Some(sq) = self.squads.get_mut(&id) {
                sq.order = before;
            }
            return false;
        }
        self.pending_garrison.remove(&id);
        if let Some(sq) = self.squads.get_mut(&id) {
            sq.focus_target = Some(target);
            sq.focus_building = None;
            sq.capturing_point = None;
            sq.waypoints.clear();
            sq.target_pos = None;
        }
        true
    }

    /// The ordered target of a squad in a house died, left its range or was lost from sight:
    /// the squad stays where it is and picks its own targets again.
    pub(crate) fn step_garrison_target(&mut self, id: SquadId) {
        if self.garrison_target_in_reach(id) {
            return;
        }
        if let Some(sq) = self.squads.get_mut(&id) {
            sq.order = OrderKind::None;
            sq.focus_target = None;
        }
    }
}

// ------------------------------------------------------------------ BUG-686: guns on wheels

/// Howitzers and heavy mortars that are no anti-tank guns and still roll on a carriage
/// (`moving_ext` `speed_max` 3.6, `acceleration` 3, `rotation_rate` 75 deg/s).
const ROLLING_MORTARS: [&str; 4] = [
    "le_ig_18",
    "75mm_pack_howitzer",
    "hm-120_38",
    "land_mattress",
];

/// Whether the squad pushes a carriage: it gathers speed and turns at the gun's retail rates
/// and swings the trail round before it rolls, where a squad on foot simply walks off.
pub(crate) fn rolls_on_carriage(sq: &Squad) -> bool {
    sq.role == SquadRole::AtGun
        || sq.role.is_team_weapon()
            && sq.acceleration > 0.0
            && ROLLING_MORTARS.iter().any(|g| sq.retail_squad.contains(g))
}
