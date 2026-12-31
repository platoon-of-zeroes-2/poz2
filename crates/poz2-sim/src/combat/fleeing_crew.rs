//! Decrewed team weapons: how many men a gun needs, and the survivors who run for it.
//!
//! - Retail `team_weapon_ext/role_list` marks the seats a gun cannot do without
//!   ([`required_crew`]). While that many men live the squad keeps its gun; one man fewer and
//!   it is dropped where it stands ([`SimWorld::step_team_weapon_decrew`]).
//! - The survivors take the retail `on_abandon_action` (`retreat_action`, `withdraw_to_edge`):
//!   each runs for the nearest border of the playable area as a [`FleeingCrewman`]. Until he
//!   is there he has the health he fell back with, the enemy may shoot him, and he sees
//!   [`FLEEING_CREW_SIGHT_M`] around him for his team.
//!
//! Retail numbers come from `AttribArchive.sga`, patch 4.0.24336.0.

use poz2_map::portable_math::PortableMath;
use serde::{Deserialize, Serialize};

use crate::protocol::SquadRole;
use crate::retail_mechanics::{FLEEING_CREW_MAX_SECS, FLEEING_CREW_SPEED, FleeingCrewman};
use crate::{
    DamageSource, RETREAT_RECEIVED_ACCURACY_MULT, SIM_DT, SimWorld, Squad,
    SquadId, TeamId, TickerKind, dist_sq, stats,
};

/// Men a team weapon cannot do without, where it is neither the one of a machine gun nor the
/// two of every other gun: a part of the squad's retail stem, and the count of
/// `role_list/role/required` seats of its gun.
///
/// The emplaced British guns (17-pounder, Bofors, 3-inch mortar pit) have no `role_list`:
/// their crews never leave them.
pub const REQUIRED_CREW_EXCEPTIONS: &[(&str, u32)] = &[
    ("hm-120_38", 1),
    ("75mm_pack_howitzer", 3),
    ("203mm_b-4", 3),
    ("brit_17_pounder", 1),
    ("brit_bofors", 1),
    ("brit_3_inch_mortar", 1),
];

/// Men who must live for the squad to keep its gun (`team_weapon_ext/role_list`, the roles
/// with `required true`): 1 for every machine gun and the HM-38 120 mm mortar, 3 for the
/// 75 mm pack howitzer and the B-4, 2 for every other gun and mortar.
pub fn required_crew(sq: &Squad) -> u32 {
    required_crew_of(&sq.retail_squad, sq.role, sq.weapon.is_mortar)
}

/// [`required_crew`] of the team weapon `retail_squad` fields.
pub fn required_crew_of(retail_squad: &str, role: SquadRole, is_mortar: bool) -> u32 {
    if let Some(&(_, men)) = REQUIRED_CREW_EXCEPTIONS
        .iter()
        .find(|(stem, _)| retail_squad.contains(stem))
    {
        return men;
    }
    if role == SquadRole::MachineGun && !is_mortar { 1 } else { 2 }
}

/// Whether a crew of soldiers serves the gun of `sq` and leaves it behind when too few are
/// left: every team weapon, and the Land Mattress, a towed launcher under the sim's
/// rocket-artillery role.
pub fn crew_serves_gun(sq: &Squad) -> bool {
    sq.role.is_team_weapon() || sq.retail_squad.contains("land_mattress")
}

/// How far a fleeing crewman sees (m): about what a dying man on the ground does.
pub const FLEEING_CREW_SIGHT_M: f32 = 7.0;
/// Hit points of a crewman nothing else is known of (retail team-weapon crews: 80).
pub const FLEEING_CREW_HP: f32 = 80.0;
/// Step (m) along the border, and how far each way, when the nearest spot is shut.
const BORDER_SEARCH_STEP_M: f32 = 4.0;
const BORDER_SEARCH_STEPS: i32 = 12;

/// The body of a [`FleeingCrewman`], by his id ([`SimWorld::fleeing_crew_vitals`]).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FleeingCrewVitals {
    pub hp: f32,
    /// Retail `target_size` of the crew he ran from.
    pub target_size: f32,
    /// Experience each hit point of his is worth to the man who shoots it off.
    pub xp_per_hp: f32,
    /// The squad he belonged to, for the scorecards.
    pub squad_name: String,
    pub role: SquadRole,
    pub is_mortar: bool,
}

impl Default for FleeingCrewVitals {
    fn default() -> Self {
        Self {
            hp: FLEEING_CREW_HP,
            target_size: 1.0,
            xp_per_hp: 0.0,
            squad_name: String::new(),
            role: SquadRole::MachineGun,
            is_mortar: false,
        }
    }
}

impl SimWorld {
    /// A crewed team weapon with fewer men than [`required_crew`]: the gun drops where it
    /// stands as a neutral recrewable weapon (keeping its army, role and retail squad), the
    /// survivors run off the map, and the squad counts as wiped (popcap freed).
    pub(crate) fn step_team_weapon_decrew(&mut self) {
        let doomed: Vec<SquadId> = self
            .squads
            .values()
            .filter(|sq| {
                let needed = required_crew(sq);
                crew_serves_gun(sq)
                    && sq.models > 0
                    && sq.models < needed
                    && sq.max_models >= needed
                    && sq.garrisoned_in.is_none()
                    && sq.boarded_in.is_none()
            })
            .map(|sq| sq.id)
            .collect();
        for sid in doomed {
            let Some(sq) = self.squads.get(&sid).cloned() else {
                continue;
            };
            for i in 0..sq.models as usize {
                self.flee_from_gun(&sq, i);
            }
            if let Some(sq) = self.squads.get_mut(&sid) {
                sq.models = 0;
                sq.model_hps.clear();
                sq.current_model_hp = 0.0;
            }
            self.push_ticker(sq.x, sq.z, "WEAPON ABANDONED!", TickerKind::Critical);
            // Drops the gun (with its retail squad) and frees the popcap.
            self.cleanup_dead_squads(vec![sid]);
        }
    }

    /// Man `i` of the gun crew `sq` gets up and runs for the nearest border.
    fn flee_from_gun(&mut self, sq: &Squad, i: usize) {
        let (mut x, mut z) = crate::model_world_pos(sq, i);
        // A seat against a wall is no place to run from; the gun stands on open ground.
        if !(x.is_finite() && z.is_finite()) || self.nav.is_blocked_world(x, z) {
            (x, z) = (sq.x, sq.z);
        }
        let ((exit_x, exit_z), waypoints) = self.nearest_border_run(x, z);
        let id = self.next_fx_id;
        self.next_fx_id += 1;
        self.fleeing_crew.push(FleeingCrewman {
            id,
            owner: sq.owner,
            team: sq.team,
            faction: sq.origin_faction,
            x,
            z,
            yaw: sq.facing_yaw,
            exit_x,
            exit_z,
            waypoints,
            remaining_secs: FLEEING_CREW_MAX_SECS,
        });
        self.fleeing_crew_vitals.insert(
            id,
            FleeingCrewVitals {
                hp: sq.model_hps.get(i).copied().filter(|h| *h > 0.0).unwrap_or(sq.hp_per_model),
                target_size: sq.target_size,
                xp_per_hp: sq.xp_value_per_hp(&self.stats.tuning),
                squad_name: sq.display_name.clone(),
                role: sq.role,
                is_mortar: sq.weapon.is_mortar,
            },
        );
    }

    /// The nearest spot on the playable border a man at `(x, z)` can run to, and his way
    /// there. The four sides are tried nearest first, each from the spot level with him
    /// outwards; on ground that is shut in all round he makes straight for the nearest side.
    pub fn nearest_border_run(&self, x: f32, z: f32) -> ((f32, f32), Vec<(f32, f32)>) {
        let b = self.playable_bounds().inset(crate::movement::map_border::BORDER_INSET_M);
        // (distance, whether x is the fixed coordinate, its value)
        let mut sides = [
            (x - b.min_x, true, b.min_x),
            (b.max_x - x, true, b.max_x),
            (z - b.min_z, false, b.min_z),
            (b.max_z - z, false, b.max_z),
        ];
        sides.sort_by(|a, b| a.0.total_cmp(&b.0));
        let spot = |fixed_x: bool, at: f32, along: f32| {
            if fixed_x {
                b.clamp(at, z + along)
            } else {
                b.clamp(x + along, at)
            }
        };
        for (_, fixed_x, at) in sides {
            for k in 0..=2 * BORDER_SEARCH_STEPS {
                let n = ((k + 1) / 2) as f32 * if k % 2 == 1 { 1.0 } else { -1.0 };
                let to = spot(fixed_x, at, n * BORDER_SEARCH_STEP_M);
                if self.nav.is_blocked_world(to.0, to.1) {
                    continue;
                }
                let path = self.nav.find_path_for(x, z, to.0, to.1, false);
                if path.last().is_some_and(|p| dist_sq(p.0, p.1, to.0, to.1) < 1.0) {
                    return (to, path);
                }
                // This side is cut off from him: its next spot is no better.
                break;
            }
        }
        let (_, fixed_x, at) = sides[0];
        (spot(fixed_x, at, 0.0), Vec::new())
    }

    /// The fleeing crewmen run on; one who gets to the border is gone.
    pub(crate) fn step_fleeing_crew(&mut self) {
        for c in &mut self.fleeing_crew {
            c.remaining_secs -= SIM_DT;
            let mut budget = FLEEING_CREW_SPEED * SIM_DT;
            while budget > 0.0 {
                let (tx, tz) = c.waypoints.first().copied().unwrap_or((c.exit_x, c.exit_z));
                let (dx, dz) = (tx - c.x, tz - c.z);
                let d = (dx * dx + dz * dz).sqrt();
                if d <= budget {
                    c.x = tx;
                    c.z = tz;
                    budget -= d;
                    if c.waypoints.is_empty() {
                        c.remaining_secs = 0.0;
                        break;
                    }
                    c.waypoints.remove(0);
                } else {
                    c.x += dx / d * budget;
                    c.z += dz / d * budget;
                    c.yaw = dx.patan2(dz);
                    budget = 0.0;
                }
            }
        }
        self.fleeing_crew.retain(|c| c.remaining_secs > 0.0);
        let running = &self.fleeing_crew;
        self.fleeing_crew_vitals.retain(|id, _| running.iter().any(|c| c.id == *id));
    }

    /// Hit points of fleeing crewman `id`; 0 when there is none.
    pub fn fleeing_crewman_hp(&self, id: u32) -> f32 {
        if !self.fleeing_crew.iter().any(|c| c.id == id) {
            return 0.0;
        }
        self.fleeing_crew_vitals.get(&id).map_or(FLEEING_CREW_HP, |v| v.hp)
    }

    /// Take `dmg` off fleeing crewman `id`. The shooter gets the damage, the kill and the
    /// experience a man of that crew is worth. Returns whether it killed him.
    pub(crate) fn hurt_fleeing_crewman(
        &mut self,
        id: u32,
        dmg: f32,
        source: Option<&DamageSource>,
    ) -> bool {
        let Some(at) = self.fleeing_crew.iter().position(|c| c.id == id) else {
            return false;
        };
        if dmg <= 0.0 {
            return false;
        }
        let v = self.fleeing_crew_vitals.entry(id).or_default();
        let taken = dmg.min(v.hp);
        v.hp -= taken;
        let dead = v.hp <= 0.0;
        let v = v.clone();
        let owner = self.fleeing_crew[at].owner;
        self.record_enemy_hit(
            source,
            owner,
            &v.squad_name,
            v.role,
            v.is_mortar,
            taken,
            u32::from(dead),
            false,
        );
        if let Some(shooter) = source.and_then(|s| s.squad_id) {
            self.award_squad_vet_xp(shooter, taken * v.xp_per_hp * self.stats.tuning.deal_damage_xp);
            if dead && let Some(sq) = self.squads.get_mut(&shooter) {
                sq.infantry_kills = sq.infantry_kills.saturating_add(1);
            }
        }
        if dead {
            let man = self.fleeing_crew.remove(at);
            self.fleeing_crew_vitals.remove(&id);
            self.last_fleeing_crew_deaths.push(man);
        }
        dead
    }

    /// A blast among fleeing crewmen, each at his own distance through `profile`.
    /// `source_team` spares the firing team's own.
    pub(crate) fn blast_fleeing_crew(
        &mut self,
        (bx, bz): (f32, f32),
        radius: f32,
        max_dmg: f32,
        profile: &stats::AoeProfile,
        source_team: Option<TeamId>,
        source: Option<&DamageSource>,
    ) {
        if radius <= 0.0 || max_dmg <= 0.0 || self.fleeing_crew.is_empty() {
            return;
        }
        let hit: Vec<(u32, f32)> = self
            .fleeing_crew
            .iter()
            .filter(|c| source_team != Some(c.team))
            .map(|c| (c.id, dist_sq(c.x, c.z, bx, bz).sqrt()))
            .filter(|&(_, d)| d <= radius)
            .map(|(id, d)| (id, max_dmg * profile.falloff(d, radius)))
            .collect();
        for (id, dmg) in hit {
            self.hurt_fleeing_crewman(id, dmg, source);
        }
    }

    /// Enemy squads with nothing better to shoot fire on the fleeing crewmen they see. A
    /// running man is as hard to hit as a retreating one.
    pub(crate) fn fire_at_fleeing_crew(&mut self) {
        if self.fleeing_crew.is_empty() {
            return;
        }
        let men: Vec<(u32, TeamId, f32, f32)> =
            self.fleeing_crew.iter().map(|c| (c.id, c.team, c.x, c.z)).collect();
        let targets: Vec<(TeamId, f32, f32)> = men.iter().map(|m| (m.1, m.2, m.3)).collect();
        for hit in self.fire_at_lone_men(&targets) {
            self.last_shots.extend(hit.shot);
            let id = men[hit.target].0;
            let size = self.fleeing_crew_vitals.get(&id).map_or(1.0, |v| v.target_size);
            let Some(source) = self.squads.get(&hit.shooter).map(DamageSource::from_squad) else {
                continue;
            };
            let dmg = hit.damage * size * RETREAT_RECEIVED_ACCURACY_MULT;
            self.hurt_fleeing_crewman(id, dmg, Some(&source));
        }
    }

    /// Whether a fleeing crewman of `team` sees `(x, z)`: [`FLEEING_CREW_SIGHT_M`] around
    /// him, cut by smoke and terrain like any soldier's sight.
    pub(crate) fn fleeing_crew_sees(&self, team: TeamId, x: f32, z: f32) -> bool {
        self.fleeing_crew.iter().any(|c| {
            c.team == team
                && dist_sq(c.x, c.z, x, z) <= FLEEING_CREW_SIGHT_M * FLEEING_CREW_SIGHT_M
                && !self.line_blocked_by_smoke(c.x, c.z, x, z)
                && !self.terrain_blocks_sight(c.x, c.z, x, z)
        })
    }
}
