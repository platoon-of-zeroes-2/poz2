//! BUG-288: how hard structures are to hurt, from live 4.0.24336.0.
//!
//! Every shot and blast at a base building, field defense or base module now goes through
//! the structure's own retail armor, target size and received-damage modifier, and through
//! the weapon's accuracy, penetration, magazine and `target_type_table` structure rows.
//! Before, each shell dealt its full damage on a bare shot cycle that never reloaded: an
//! Ostwind (8 rounds of 40, then a 5 s reload, about 37 damage a second) emptied itself
//! into a base at about 84 a second.
//!
//! Live armor (`health_ext/armor`, plus `construction_ext/on_construction_actions`
//! `armor_modifier`): a headquarters has 35. A production building starts at 0 and takes
//! double damage (`action_apply_ext` `received_damage_modifier` 2.0) until it is finished,
//! which adds 35 armor and halves that back to normal.

use crate::{
    BuildingId, BuildingKind, BulletinStat, DamageSource, Faction, FieldDefense, FieldDefenseKind,
    PlacedBuilding, SimWorld, Squad, SquadId, SquadRole, building_fire::squad_fires_flame,
    building_obstacle_radius, det_roll, dist_sq, penetration_ratio, shot_penetrates, stats,
    stats::AoeProfile, stats::WeaponStats,
};
use serde::{Deserialize, Serialize};

/// `armor_modifier` a production building, bunker or trench gains when it is finished.
pub const FINISHED_ARMOR_BONUS: f32 = 35.0;
/// `received_damage_modifier` of a structure still under construction.
pub const UNFINISHED_DAMAGE_MULT: f32 = 2.0;
/// Live heavy artillery and bombs deal this to a `production_building`.
pub const HEAVY_ARTILLERY_PRODUCTION_MULT: f32 = 0.75;
/// `penetration` of every live infantry flamethrower.
pub const FLAME_PENETRATION: f32 = 2.5;
/// Share of a blast the thrower's own structures take (`area_effect/damage_friendly`).
pub const FRIENDLY_STRUCTURE_BLAST_MULT: f32 = 0.25;

/// One `target_type_table` row naming a structure type.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StructureRow {
    pub unit_type: String,
    pub accuracy: f32,
    pub damage: f32,
    pub penetration: f32,
}

/// What a weapon's blueprint says about structures ([`WeaponStats::structure`]).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StructureProfile {
    /// `area_effect/aoe_penetration` near / mid / far. All zero: not decoded.
    pub aoe_penetration: [f32; 3],
    /// `area_effect/building_damage` near / mid / far.
    pub building_damage: [f32; 3],
    pub rows: Vec<StructureRow>,
}

impl Default for StructureProfile {
    fn default() -> Self {
        Self {
            aoe_penetration: [0.0; 3],
            building_damage: [1.0; 3],
            rows: Vec::new(),
        }
    }
}

impl StructureProfile {
    pub(crate) fn is_default(&self) -> bool {
        *self == Self::default()
    }

    /// `(accuracy, damage, penetration)` against a structure of `types`, most specific type
    /// first: the first type with a row decides.
    pub fn row(&self, types: &[&str]) -> (f32, f32, f32) {
        types
            .iter()
            .find_map(|t| {
                self.rows
                    .iter()
                    .find(|r| r.unit_type.eq_ignore_ascii_case(t))
            })
            .map_or((1.0, 1.0, 1.0), |r| (r.accuracy, r.damage, r.penetration))
    }
}

/// `unit_type`s of `target_type_table` rows [`StructureProfile::rows`] keeps.
pub const STRUCTURE_TYPES: [&str; 4] = [
    "building",
    "production_building",
    "defence_building",
    "commonwealth_emplacements",
];

/// What a structure is to the gun that shoots at it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StructureTarget {
    pub armor: f32,
    /// Retail `target_size`: multiplies accuracy.
    pub target_size: f32,
    /// Received-damage multiplier (2 under construction).
    pub received_damage: f32,
    /// Retail unit types, most specific first.
    pub types: &'static [&'static str],
    pub x: f32,
    pub z: f32,
    /// Radius (m) of its footprint.
    pub radius: f32,
}

/// What one volley did.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct StructureVolley {
    pub damage: f32,
    pub hit: bool,
    pub penetrated: bool,
}

/// A weapon's own shell in flight to [`SimWorld::blast_structures`].
#[derive(Debug, Clone, Default)]
pub(crate) struct BlastShell {
    pub damage: f32,
    pub profile: StructureProfile,
}

const PRODUCTION: &[&str] = &["production_building", "building"];
const DEFENCE: &[&str] = &["defence_building", "building"];
const EMPLACEMENT: &[&str] = &["commonwealth_emplacements", "defence_building", "building"];
const PLAIN: &[&str] = &["building"];
const NO_TYPE: &[&str] = &[];

/// `(armor, target size, received damage, types)` of a base building of `faction`.
pub fn building_stats(
    faction: Faction,
    kind: BuildingKind,
    finished: bool,
) -> (f32, f32, f32, &'static [&'static str]) {
    let usf = faction == Faction::UsForces;
    match kind {
        // `british_hq_truck_mp` carries no `production_building`.
        BuildingKind::Hq if faction == Faction::British => (35.0, 5.0, 1.0, PLAIN),
        // `rifle_command_mp` is a production building: 35, and 35 more once it stands.
        BuildingKind::Hq if usf => (70.0, 26.0, 1.0, PRODUCTION),
        BuildingKind::Hq => (35.0, 5.0, 1.0, PRODUCTION),
        BuildingKind::BaseBunker => match faction {
            Faction::Wehrmacht | Faction::British => (35.0, 26.0, 1.0, DEFENCE),
            _ => (35.0, 2.0, 1.0, DEFENCE),
        },
        _ => {
            let base = if usf { 35.0 } else { 0.0 };
            if finished {
                (base + FINISHED_ARMOR_BONUS, 26.0, 1.0, PRODUCTION)
            } else {
                (base, 26.0, UNFINISHED_DAMAGE_MULT, PRODUCTION)
            }
        }
    }
}

/// `(armor, target size, types)` of a field defense. Its received damage is in
/// [`defense_received_damage`].
pub fn defense_stats(
    faction: Faction,
    kind: FieldDefenseKind,
    finished: bool,
) -> (f32, f32, &'static [&'static str]) {
    use FieldDefenseKind as K;
    let british = faction == Faction::British;
    let (base, bonus, size, types) = match kind {
        K::Sandbags => (0.0, 35.0, if british { 1.0 } else { 20.0 }, PLAIN),
        K::BarbedWire => (0.0, 35.0, 1.0, NO_TYPE),
        K::TankTrap => (0.0, 50.0, 26.0, PLAIN),
        // `fighting_position_mp` 2 + 20; every bunker and nest 0 + 35.
        K::Bunker if faction == Faction::UsForces => (2.0, 20.0, 26.0, DEFENCE),
        K::Bunker => (0.0, 35.0, 26.0, DEFENCE),
        K::MortarPit | K::Bofors | K::SeventeenPounder => (5.0, 0.0, 40.0, EMPLACEMENT),
        K::Pak43 => (70.0, 0.0, 20.0, NO_TYPE),
        K::SlitTrench => (0.0, 35.0, if british { 2.0 } else { 17.0 }, DEFENCE),
        K::FuelCache | K::MunitionsCache => (
            0.0,
            crate::construction::resource_caches::RESOURCE_CACHE_BUILT_ARMOR,
            22.0,
            PRODUCTION,
        ),
        K::LandMine | K::TellerMine | K::SMineField => (0.0, 0.0, 1.0, NO_TYPE),
    };
    (if finished { base + bonus } else { base }, size, types)
}

/// Received-damage multiplier of a field defense: bunkers, trenches, emplacements and caches
/// take double until they are finished.
pub fn defense_received_damage(kind: FieldDefenseKind, finished: bool) -> f32 {
    use FieldDefenseKind as K;
    let fragile = matches!(
        kind,
        K::Bunker
            | K::MortarPit
            | K::Bofors
            | K::SeventeenPounder
            | K::SlitTrench
            | K::FuelCache
            | K::MunitionsCache
    );
    if fragile && !finished {
        UNFINISHED_DAMAGE_MULT
    } else {
        1.0
    }
}

/// Live `target_type_table` says these shells deal three quarters to production buildings:
/// Priest, leFH 18, 240 mm, off-map 105 and 155 mm, Calliope, Land Mattress, Stuka bombs,
/// tactical bombers and the OKW rocket barrage.
fn heavy_artillery(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    [
        "priest",
        "lefh",
        "240mm",
        "240 mm",
        "105mm",
        "105 mm",
        "155mm",
        "155 mm",
        "calliope",
        "mattress",
        "stuka dive",
        "500 lb",
        "500lb",
        "tactical bomb",
        "rocket barrage",
    ]
    .iter()
    .any(|k| n.contains(k))
}

/// Blast penetration of a shell whose weapon is not at hand, by live class: off-map and
/// howitzer shells, satchels, demolitions and bombs 1000; rocket artillery 50; mortar shells
/// 35; hand and rifle grenades 35 at the centre and 25 beyond.
pub(crate) fn class_penetration(source: Option<&DamageSource>, damage: f32) -> [f32; 3] {
    if damage >= 150.0 {
        [1000.0; 3]
    } else if source.is_some_and(|s| s.role == SquadRole::RocketArtillery) {
        [50.0; 3]
    } else if source.is_some_and(|s| s.is_mortar) {
        [35.0; 3]
    } else {
        [35.0, 25.0, 25.0]
    }
}

/// `v` near, mid or far of `aoe`'s bands, linear between, `d` metres from the impact.
pub(crate) fn band(v: [f32; 3], aoe: &AoeProfile, d: f32, radius: f32) -> f32 {
    let f = d / radius.max(0.01);
    let (n, m, r) = (
        aoe.near_frac,
        aoe.mid_frac.max(aoe.near_frac),
        aoe.far_frac.max(aoe.mid_frac),
    );
    if f <= n {
        v[0]
    } else if f <= m {
        v[0] + (v[1] - v[0]) * (f - n) / (m - n).max(1e-4)
    } else if f <= r {
        v[1] + (v[2] - v[1]) * (f - m) / (r - m).max(1e-4)
    } else {
        v[2]
    }
}

/// Blast penetration of `w`, or half its shell's where the blueprint was not decoded.
pub(crate) fn weapon_aoe_penetration(w: &WeaponStats) -> [f32; 3] {
    let p = w.structure.aoe_penetration;
    if p.iter().any(|v| *v > 0.0) {
        p
    } else {
        [w.pen_near * 0.5, w.pen_mid * 0.5, w.pen_far * 0.5]
    }
}

impl SimWorld {
    /// The base building `id` as a target.
    pub fn building_target(&self, id: BuildingId) -> Option<StructureTarget> {
        self.buildings
            .iter()
            .find(|b| b.id == id)
            .map(|b| self.target_of_building(b))
    }

    fn target_of_building(&self, b: &PlacedBuilding) -> StructureTarget {
        let faction = self
            .players
            .get(b.owner as usize)
            .map_or(Faction::Soviet, |p| p.faction);
        let (armor, target_size, received_damage, types) =
            building_stats(faction, b.kind, b.build_progress >= 0.999);
        StructureTarget {
            armor,
            target_size,
            received_damage,
            types,
            x: b.x,
            z: b.z,
            radius: building_obstacle_radius(b.kind),
        }
    }

    /// The field defense `id` as a target, its owner's armor bulletins included.
    pub fn defense_target(&self, id: u32) -> Option<StructureTarget> {
        self.field_defenses
            .iter()
            .find(|d| d.id == id && !d.destroyed)
            .map(|d| self.target_of_defense(d))
    }

    fn target_of_defense(&self, d: &FieldDefense) -> StructureTarget {
        let finished = d.build_progress >= 0.999;
        let (armor, target_size, types) = defense_stats(d.faction, d.kind, finished);
        StructureTarget {
            armor: armor * self.defense_bulletin_mult(d.owner, d.kind, BulletinStat::Armor),
            target_size,
            received_damage: defense_received_damage(d.kind, finished),
            types,
            x: d.x,
            z: d.z,
            radius: if d.kind.is_weapon_emplacement() {
                2.5
            } else {
                1.5
            },
        }
    }

    /// The British weapon rack (`brit_weapon_rack_*_mp`: 600 HP, armor 0, size 2), the only
    /// base module with health of its own.
    pub(crate) fn module_target(&self, id: u32) -> Option<StructureTarget> {
        self.base_modules
            .iter()
            .find(|m| m.id == id)
            .map(|m| StructureTarget {
                armor: 0.0,
                target_size: 2.0,
                received_damage: 1.0,
                types: NO_TYPE,
                x: m.x,
                z: m.z,
                radius: 1.5,
            })
    }

    /// A seeded roll for structure fire. It keeps its own counter, so a shell at a wall
    /// never shifts the rolls of the infantry fight beside it.
    pub(crate) fn structure_roll(&mut self, salt: u32) -> f32 {
        self.m70.structure_rolls = self.m70.structure_rolls.wrapping_add(1);
        det_roll(self.tick, salt, 0x7000_0000 ^ self.m70.structure_rolls)
    }

    /// One trigger pull of `attacker` (with the weapon that fires in `attacker.weapon`, a
    /// `slot` weapon with its carriers in `attacker.models`) at a structure `dist` metres away: every round rolls accuracy times target size, then
    /// penetration against armor. A shell that misses bursts in the gun's scatter cone and
    /// may still catch the structure with its blast.
    pub(crate) fn structure_volley(
        &mut self,
        attacker: &Squad,
        slot: bool,
        target: &StructureTarget,
        dist: f32,
    ) -> StructureVolley {
        let w = &attacker.weapon;
        let vet = attacker.vet_mods();
        let moving = attacker.cur_speed > 0.4 || attacker.target_pos.is_some();
        let flame = squad_fires_flame(attacker) && !w.is_cannon;
        // Every live flamethrower: penetration 2.5, x4 against buildings, damage x1.25
        // (x1.5 on bunkers and nests). A profile built in code has no rows of its own.
        let (row_acc, row_dmg, row_pen) =
            if flame && w.structure.rows.is_empty() && !target.types.is_empty() {
                (1.0, if target.types == DEFENCE { 1.5 } else { 1.25 }, 4.0)
            } else {
                w.structure.row(target.types)
            };
        let pen = w
            .interp_penetration(dist)
            .max(if flame { FLAME_PENETRATION } else { 0.0 });
        let accuracy = if flame {
            1.0
        } else {
            w.interp_accuracy(dist)
                * row_acc
                * target.target_size
                * vet.accuracy_mult
                * attacker.state_fire().accuracy
                * if moving { w.moving_acc_mult } else { 1.0 }
        };
        let ratio = penetration_ratio(pen * row_pen * vet.penetration_mult, target.armor);
        let damage = w.damage * row_dmg * target.received_damage;
        let single = attacker.role.is_vehicle()
            || matches!(attacker.role, SquadRole::MachineGun | SquadRole::AtGun);
        let shooters = match (slot, single) {
            (true, _) => attacker.models.max(1),
            (_, true) => 1,
            _ => attacker
                .models
                .saturating_sub(crate::slot_weapon_carriers(attacker))
                .max(1),
        };
        let shell = w.is_cannon && w.aoe_radius > 0.0;
        let aoe_pen = weapon_aoe_penetration(w);
        let mut out = StructureVolley::default();
        let burst_roll = self.structure_roll(attacker.id);
        for _ in 0..shooters * w.rounds_this_burst(dist, moving, burst_roll) {
            if self.structure_roll(attacker.id) <= accuracy {
                out.hit = true;
                if shot_penetrates(self.structure_roll(attacker.id), ratio) {
                    out.penetrated = true;
                    out.damage += damage;
                } else {
                    out.damage +=
                        crate::deflection_chip_damage(damage, w.deflection_damage_multiplier);
                }
            } else if shell {
                let (a, b) = (
                    self.structure_roll(attacker.id),
                    self.structure_roll(attacker.id),
                );
                let (x, z) = w
                    .scatter_point(attacker.x, attacker.z, target.x, target.z, a, b)
                    .unwrap_or((target.x + (a - 0.5) * 6.0, target.z + (b - 0.5) * 6.0));
                let gap = (dist_sq(x, z, target.x, target.z).sqrt() - target.radius).max(0.0);
                let share = w.aoe.falloff(gap, w.aoe_radius)
                    * band(w.structure.building_damage, &w.aoe, gap, w.aoe_radius);
                let ratio = penetration_ratio(
                    band(aoe_pen, &w.aoe, gap, w.aoe_radius) * row_pen,
                    target.armor,
                );
                if share > 0.0 && shot_penetrates(self.structure_roll(attacker.id), ratio) {
                    out.hit = true;
                    out.penetrated = true;
                    out.damage += damage * share;
                }
            }
        }
        out
    }

    /// Start the cycle after a shot at a structure: the shot cycle, or the reload when that
    /// was the magazine's last round.
    pub(crate) fn structure_shot_fired(
        &mut self,
        squad_id: SquadId,
        slot: Option<usize>,
        dist: f32,
    ) {
        let tick = self.tick;
        let Some(sq) = self.squads.get_mut(&squad_id) else {
            return;
        };
        let (vet, state) = (sq.vet_mods(), sq.state_fire());
        let (cooldown_mult, reload_mult) = (vet.cooldown_mult * state.cooldown, vet.reload_mult * state.reload);
        let moving = sq.cur_speed > 0.4 || sq.target_pos.is_some();
        match slot.and_then(|i| sq.slot_weapons.get_mut(i)) {
            Some(sw) => {
                sw.cooldown_secs = crate::combat::weapon_cycle::next_secondary_cycle(
                    &sw.weapon,
                    &mut sw.mag_remaining,
                    dist,
                    moving,
                    cooldown_mult,
                    reload_mult,
                );
            }
            None => {
                sq.shot_cooldown = crate::combat::weapon_cycle::next_secondary_cycle(
                    &sq.weapon,
                    &mut sq.mag_remaining,
                    dist,
                    moving,
                    cooldown_mult,
                    reload_mult,
                );
            }
        }
        sq.last_combat_tick = Some(tick);
        sq.firing_reveal_ticks = crate::FIRING_REVEAL_TICKS;
        self.launchers_fired_at_structure(squad_id, slot);
    }

    /// Damage a blast of `radius` at `(x, z)` deals a structure, measured to its wall.
    #[allow(clippy::too_many_arguments, reason = "one blast, flat")]
    fn blast_on_structure(
        &mut self,
        id: u32,
        t: &StructureTarget,
        x: f32,
        z: f32,
        radius: f32,
        damage: f32,
        aoe: &AoeProfile,
        shell: &StructureProfile,
        heavy: bool,
    ) -> f32 {
        let gap = (dist_sq(x, z, t.x, t.z).sqrt() - t.radius).max(0.0);
        if gap > radius {
            return 0.0;
        }
        let (_, mut row_dmg, row_pen) = shell.row(t.types);
        if heavy && row_dmg == 1.0 && t.types.first() == Some(&"production_building") {
            row_dmg = HEAVY_ARTILLERY_PRODUCTION_MULT;
        }
        let ratio = penetration_ratio(
            band(shell.aoe_penetration, aoe, gap, radius) * row_pen,
            t.armor,
        );
        if !shot_penetrates(self.structure_roll(id), ratio) {
            return 0.0;
        }
        damage
            * aoe.falloff(gap, radius)
            * band(shell.building_damage, aoe, gap, radius)
            * row_dmg
            * t.received_damage
    }

    /// An explosion hurts the base buildings and field defenses it reaches. Mines have
    /// their own rule (`m60_blast_on_mines`). Returns the teams that lost something.
    #[allow(clippy::too_many_arguments, reason = "one blast, flat")]
    pub(crate) fn blast_structures(
        &mut self,
        x: f32,
        z: f32,
        radius: f32,
        max_dmg: f32,
        aoe: &AoeProfile,
        source: Option<&DamageSource>,
    ) -> std::collections::BTreeSet<crate::TeamId> {
        let mut hurt = std::collections::BTreeSet::new();
        let (damage, shell) = match self.m70.blast_shell.take() {
            Some(s) => (s.damage, s.profile),
            None => (
                max_dmg,
                StructureProfile {
                    aoe_penetration: class_penetration(source, max_dmg),
                    ..Default::default()
                },
            ),
        };
        if damage <= 0.0 {
            return hurt;
        }
        let heavy = source.is_some_and(|s| heavy_artillery(&s.name));
        let team = source.and_then(|s| self.players.get(s.player as usize).map(|p| p.team));
        let share = |t| {
            if Some(t) == team {
                FRIENDLY_STRUCTURE_BLAST_MULT
            } else {
                1.0
            }
        };
        let near = |t: &StructureTarget| dist_sq(x, z, t.x, t.z) <= (radius + t.radius).powi(2);
        let buildings: Vec<_> = self
            .buildings
            .iter()
            .filter(|b| b.hp > 0.0)
            .map(|b| (b.id, b.team, self.target_of_building(b)))
            .filter(|(_, _, t)| near(t))
            .collect();
        let hits: Vec<(BuildingId, f32)> = buildings
            .iter()
            .map(|(id, owner, t)| {
                (
                    *id,
                    share(*owner) * self.blast_on_structure(*id, t, x, z, radius, damage, aoe, &shell, heavy),
                )
            })
            .collect();
        hurt.extend(
            hits.iter()
                .zip(&buildings)
                .filter(|(h, _)| h.1 > 0.0)
                .map(|(_, b)| b.1),
        );
        self.apply_building_damage(&hits);
        let defenses: Vec<_> = self
            .field_defenses
            .iter()
            .filter(|d| !d.destroyed && !d.kind.is_mine())
            .map(|d| (d.id, d.team, self.target_of_defense(d)))
            .filter(|(_, _, t)| near(t))
            .collect();
        for (id, owner, t) in defenses {
            let dmg = share(owner)
                * self.blast_on_structure(id, &t, x, z, radius, damage, aoe, &shell, heavy);
            if dmg > 0.0 {
                hurt.insert(owner);
            }
            self.damage_field_defense(id, dmg);
        }
        hurt
    }

    /// `(heavy cover, hold)`: what an indirect shell of `source` deals soldiers behind green
    /// cover and inside a house (BUG-289), from the firing weapon's `cover_table`.
    ///
    /// Live: field guns, rocket artillery and off-map shells ignore heavy cover (1.0) and
    /// reach a garrison at 0.25; mortars, the 75 mm light howitzers, the Calliope, the Land
    /// Mattress and the 155 mm pinpoint strike are halved by heavy cover.
    pub(crate) fn shell_cover_mults(
        &self,
        source: &DamageSource,
        shell: bool,
    ) -> Option<(f32, f32)> {
        if !shell && !source.is_mortar {
            return None;
        }
        match source.squad_id.and_then(|id| self.squads.get(&id)) {
            Some(s)
                if !s.weapon.weapon_stem.is_empty()
                    && (s.weapon.is_mortar
                        || s.weapon.is_cannon
                        || s.role == SquadRole::RocketArtillery) =>
            {
                let row = &s.weapon.cover_table;
                // These two carry a stand-in gun that says 0.5; what they fire says 1.0.
                let stand_in = ["panzerwerfer", "152mm_m-30"]
                    .iter()
                    .any(|p| s.weapon.weapon_stem.starts_with(p));
                let heavy = if stand_in {
                    1.0
                } else {
                    row.heavy.damage_multiplier
                };
                Some((heavy, row.garrison.damage_multiplier))
            }
            _ if source.is_mortar || source.squad_id.is_some() => None,
            _ => Some((
                if source.name.contains("155") {
                    crate::HEAVY_COVER_GRENADE_MULT
                } else {
                    1.0
                },
                0.25,
            )),
        }
    }

    /// The cover rows of an indirect shell of `source`: its weapon's own `cover_table`, with
    /// the shares of [`Self::shell_cover_mults`]. `None` for a grenade or a tank's shell.
    pub(crate) fn shell_cover_rows(
        &self,
        source: &DamageSource,
        shell: bool,
    ) -> Option<crate::stats::WeaponCoverTable> {
        let (heavy, hold) = self.shell_cover_mults(source, shell)?;
        let mut rows = source
            .squad_id
            .and_then(|id| self.squads.get(&id))
            .map_or_else(crate::stats::WeaponCoverTable::default, |s| s.weapon.cover_table);
        rows.heavy.damage_multiplier = heavy;
        rows.garrison.damage_multiplier = hold;
        rows.light.damage_multiplier = 1.0;
        Some(rows)
    }

    /// Hand the next blast its firing weapon's own structure profile and shell damage.
    pub(crate) fn note_blast_shell(&mut self, w: &WeaponStats) {
        self.m70.blast_shell = Some(BlastShell {
            damage: w.damage,
            profile: StructureProfile {
                aoe_penetration: weapon_aoe_penetration(w),
                ..w.structure.clone()
            },
        });
    }

    /// Hand the next blast the numbers of the gun `w` that fired it: its shell against
    /// structures and hulls, what cover does to it (`cover_table`, red cover included) and what
    /// it deals its own side.
    pub(crate) fn arm_gun_blast(&mut self, w: &WeaponStats) {
        self.note_blast_shell(w);
        self.m72.blast_armor = Some(crate::abilities::ability_orders::BlastArmor {
            pen: weapon_aoe_penetration(w),
            chip: w.deflection_damage_multiplier,
        });
        self.m70.blast_cover = (!w.weapon_stem.is_empty()).then_some(w.cover_table);
        self.m55.blast_ff = w.aoe_friendly.map(Into::into);
    }

    pub(crate) fn disarm_gun_blast(&mut self) {
        self.m70.blast_cover = None;
        self.m55.blast_ff = None;
    }

    /// Expected damage a second of `w` against `target` at `dist`, over whole magazines.
    /// Missed shells count nothing here, so for a cannon this is a floor.
    pub fn structure_dps(w: &WeaponStats, target: &StructureTarget, dist: f32) -> f32 {
        let (acc, dmg, pen) = w.structure.row(target.types);
        let per_round = (w.interp_accuracy(dist) * acc * target.target_size).min(1.0)
            * penetration_ratio(w.interp_penetration(dist) * pen, target.armor)
            * w.damage
            * dmg
            * target.received_damage;
        let mag = w.mag_size.max(1) as f32;
        let clip = (mag - 1.0) * w.effective_shot_cycle_secs(dist, false, 1.0)
            + w.effective_reload_cycle_secs(dist, 1.0);
        per_round * w.burst_rounds_exact(dist, false) * mag / clip.max(stats::MIN_CYCLE_SECS)
    }
}
