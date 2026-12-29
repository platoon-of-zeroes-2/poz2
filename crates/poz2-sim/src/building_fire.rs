//! Milestone 20: garrisonable houses catch fire.
//!
//! Flamethrowers (ROKS-3, Pioneer and Sturmpioneer flamers, KV-8, Crocodile, the SdKfz 251
//! Flammenwerfer) and incendiary fire zones (Molotovs, incendiary grenades and barrages)
//! heat a house. Flame damage adds up toward the building's retail
//! `building_destruction_ext/fire` thresholds (Milestone 60, BUG-168): an ordinary house
//! smokes after 180 points ([`BUILDING_SMOKE_HEAT`]) and lights after 480
//! ([`BUILDING_IGNITE_HEAT`]); a burning house
//! loses hitpoints and burns the squad inside until the fire burns out, then cools back
//! through smoke to nothing. The state lives in [`SimWorld::building_fires`], keyed by
//! [`WorldBuilding::id`], so renderers read it without new `WorldBuilding` fields.

use crate::*;

/// Fire state of a garrisonable map building, for smoke plumes and flames.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum BuildingFireStage {
    #[default]
    None,
    /// Billowing dark smoke ([`BuildingFire::smoke_heat`] and up).
    Smoking,
    /// Open flames; the house and its garrison burn.
    Burning,
}

/// Heat and fire stage of one building ([`SimWorld::building_fire`]).
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct BuildingFire {
    /// `0.0 ..= 1.0`. Flame hits raise it; it cools once the flames stop.
    pub fire_heat: f32,
    pub fire_stage: BuildingFireStage,
    /// Ticks until an active fire burns out (0 unless [`BuildingFireStage::Burning`]).
    pub fire_ticks_remaining: u32,
    /// Last tick a flame weapon or fire zone touched the building.
    pub last_flame_tick: u64,
    /// Retail flame damage that lights this building and that makes it smoke
    /// ([`retail_building_fire_thresholds`]). `0.0` (a cold building, an old save): the
    /// ordinary 480 and 180.
    #[serde(default)]
    pub ignition_damage: f32,
    #[serde(default)]
    pub smoking_damage: f32,
}

impl BuildingFire {
    /// Flame damage that lights this building.
    pub fn ignition_threshold(&self) -> f32 {
        if self.ignition_damage > 0.0 {
            self.ignition_damage
        } else {
            RETAIL_BUILDING_IGNITION_DAMAGE
        }
    }

    /// Flame damage at which this building smokes.
    pub fn smoking_threshold(&self) -> f32 {
        if self.smoking_damage > 0.0 {
            self.smoking_damage
        } else {
            RETAIL_BUILDING_SMOKING_DAMAGE
        }
    }

    /// Heat at which this building smokes ([`BUILDING_SMOKE_HEAT`] for an ordinary house).
    pub fn smoke_heat(&self) -> f32 {
        BUILDING_IGNITE_HEAT * (self.smoking_threshold() / self.ignition_threshold()).min(1.0)
    }

    /// Heat this building gains per point of flame damage.
    pub fn heat_per_flame_damage(&self) -> f32 {
        BUILDING_IGNITE_HEAT / self.ignition_threshold()
    }

    /// Flame damage the building holds right now, in retail points.
    pub fn flame_damage(&self) -> f32 {
        self.fire_heat / self.heat_per_flame_damage()
    }
}

/// Retail `building_destruction_ext/fire/ignition_threshold` of an ordinary house
/// (255 of the 356 retail buildings that can burn): flame damage that sets it alight.
pub const RETAIL_BUILDING_IGNITION_DAMAGE: f32 = 480.0;
/// Retail `building_destruction_ext/fire/smoking_threshold` of an ordinary house: flame
/// damage at which it starts to smoke.
pub const RETAIL_BUILDING_SMOKING_DAMAGE: f32 = 180.0;
/// Retail flamethrower `target_table` row `ambient_building` (`roks_3_flamethrower_mp`,
/// `pioneer_flammenwerfer_42_mp`): the damage multiplier of a flame burst on a map house.
pub const FLAME_AMBIENT_BUILDING_MULT: f32 = 2.0;
/// Retail handheld flamethrower (`flamethrower_roks3_mp`, `pioneer_flamethrower_mp`):
/// damage per burst, and seconds per burst. One burst is wind-up 0.25 + burst 1.0 +
/// wind-down 0.125 + cooldown 1.25..1.75, with a 2..3 s reload every 5..6 bursts.
pub const RETAIL_FLAMETHROWER_BURST_DAMAGE: f32 = 16.0;
pub const RETAIL_FLAMETHROWER_CYCLE_SECS: f32 = 0.25 + 1.0 + 0.125 + 1.5 + 2.5 / 5.5;
/// Flame damage per second one flame squad lays on the house it is burning out: a retail
/// burst (16) at the `ambient_building` multiplier (2.0) every cycle, about 9.6. A lone
/// flamethrower has an ordinary house smoking in about 19 s and alight in about 50 s.
/// Retail vehicle flamers land in the same band (flame half-track 11.5, KV-8 7.8).
pub const FLAME_HOUSE_DPS: f32 =
    RETAIL_FLAMETHROWER_BURST_DAMAGE * FLAME_AMBIENT_BUILDING_MULT / RETAIL_FLAMETHROWER_CYCLE_SECS;
/// Retail `molotov_cocktail_dotdamage_mp` `target_table` row `building`: ground fire burns
/// a house at 1.25 times what it burns a soldier.
pub const FIRE_ZONE_BUILDING_MULT: f32 = 1.25;

/// Heat at which every building bursts into flames: its retail ignition threshold.
pub const BUILDING_IGNITE_HEAT: f32 = 0.75;
/// Heat at which an ordinary house starts to smoke (retail 180 of 480 flame damage).
/// Wooden cottages smoke sooner and brick blocks later: [`BuildingFire::smoke_heat`].
pub const BUILDING_SMOKE_HEAT: f32 =
    BUILDING_IGNITE_HEAT * RETAIL_BUILDING_SMOKING_DAMAGE / RETAIL_BUILDING_IGNITION_DAMAGE;
/// Heat an ordinary house gains per point of flame damage: 480 damage lights it.
/// Before Milestone 60 (BUG-168) this was `0.006`, so a house lit after 125 damage, a
/// quarter of the retail figure.
pub const BUILDING_HEAT_PER_FLAME_DAMAGE: f32 =
    BUILDING_IGNITE_HEAT / RETAIL_BUILDING_IGNITION_DAMAGE;
/// Damage multiplier of ground fire (Molotov, incendiary shells) on a house it touches:
/// the retail `building` row. One Molotov (7.5 DPS for 20 s) lays 187.5 flame damage on a
/// house: it smokes at the very end and never burns. Before Milestone 60 this was
/// `16 / 7.5`, and one Molotov lit the house in 8 s.
pub const FIRE_ZONE_HOUSE_HEAT_MULT: f32 = FIRE_ZONE_BUILDING_MULT;
/// Heat lost per second once no flame has touched the building for
/// [`BUILDING_COOL_DELAY_SECS`]. The archive has no cooling figure, so these two are a
/// choice: a flamethrower's bursts (one every 2.25 to 2.75 s) never let a house cool, and
/// a house left alone forgets a Molotov in about half a minute.
pub const BUILDING_COOL_PER_SEC: f32 = 0.0125;
pub const BUILDING_COOL_DELAY_SECS: f32 = 5.0;
/// How long a fire burns once lit (s).
pub const BUILDING_BURN_SECS: f32 = 25.0;
/// Structural damage a burning building takes per second, in thousandths of its strength
/// (none on stone, whose panels are immune to flame: BUG-301).
pub const BUILDING_FIRE_DPS: f32 = 8.0;
/// Damage per second to the squad garrisoned in a burning building.
pub const BUILDING_FIRE_OCCUPANT_DPS: f32 = 4.0;
/// Heat a burnt-out building keeps (smouldering smoke).
const BUILDING_BURNT_OUT_HEAT: f32 = 0.6;

/// Retail buildings whose `building_destruction_ext/fire` thresholds differ from the
/// ordinary 480 / 180: `(blueprint stem, ignition_threshold, smoking_threshold)`, sorted
/// by stem. Read from `AttribArchive.sga` 4.0.24336.0; the live test
/// `live_building_fire_thresholds_match_the_archive` keeps it honest.
pub const RETAIL_BUILDING_FIRE_EXCEPTIONS: &[(&str, f32, f32)] = &[
    ("brick01_1x1_01", 480.0, 240.0),
    ("brick01_2x1_01", 480.0, 240.0),
    ("brick01_2x2_notchroof_01", 480.0, 240.0),
    ("brick01_2x2_slant_01", 480.0, 240.0),
    ("brick01_2x4_notchroof_01", 480.0, 240.0),
    ("brick01_3x1_01", 480.0, 240.0),
    ("brick01_3x1_02", 480.0, 240.0),
    ("brick01_3x1_hangar_01", 480.0, 240.0),
    ("brick01_3x1_hangar_01_tankwars", 480.0, 240.0),
    ("brick01_3x1_hangar_01_tankwars_left", 480.0, 240.0),
    ("brick01_3x1_hangar_01_tankwars_right", 480.0, 240.0),
    ("brick01_3x2_loadock_01", 480.0, 240.0),
    ("brick01_3x2_train_01", 480.0, 240.0),
    ("brick01_3x2_tripleroof_01", 480.0, 240.0),
    ("brick01_3x3x3_residential", 480.0, 240.0),
    ("brick01_3x3x3_residential_02", 480.0, 240.0),
    ("brick01_3x3x4_residential", 480.0, 240.0),
    ("brick01_3x3x4_residential_02", 480.0, 240.0),
    ("brick01_4x4_stepped_01", 480.0, 240.0),
    ("brick01_4x5_01", 480.0, 240.0),
    ("brick01_5x3x3_residential", 480.0, 240.0),
    ("brick01_5x3x3_residential_02", 480.0, 240.0),
    ("brick01_5x3x3_residential_03", 480.0, 240.0),
    ("brick01_5x3x3_residential_04", 480.0, 240.0),
    ("brick01_5x3x4_residential", 480.0, 240.0),
    ("brick01_5x3x4_residential_02", 480.0, 240.0),
    ("brick01_5x4_roundroof_01", 480.0, 240.0),
    ("brick01_6x3_01", 480.0, 240.0),
    ("brick_01_2x3_control_tower", 480.0, 240.0),
    ("bricktile01_2x1_01", 480.0, 240.0),
    ("bricktile01_2x2_01", 480.0, 240.0),
    ("bricktile01_2x2_tower_01", 480.0, 240.0),
    ("bricktile01_2x3_01", 480.0, 240.0),
    ("bricktile01_2x3_roundroof_01", 480.0, 240.0),
    ("bricktile01_3x1_01", 480.0, 240.0),
    ("bricktile01_3x3_01", 480.0, 240.0),
    ("bricktile01_3x3_02", 480.0, 240.0),
    ("bricktile01_3x3_mine_01", 480.0, 240.0),
    ("bricktile01_4x1_roundroof_01", 480.0, 240.0),
    ("bricktile01_4x3_train_01", 480.0, 240.0),
    ("concrete_1x2_tower_01", 480.0, 240.0),
    ("concrete_1x2_tower_01_sp_m07", 480.0, 240.0),
    ("concrete_1x2_tower_02", 480.0, 240.0),
    ("concrete_1x2_tower_02_los", 480.0, 240.0),
    ("concrete_1x2_tower_02_sp_m07", 480.0, 240.0),
    ("concrete_2x1_tower_01", 480.0, 240.0),
    ("concrete_2x1_tower_01_push_hq_allies", 480.0, 240.0),
    ("concrete_2x1_tower_01_push_hq_axis", 480.0, 240.0),
    ("concrete_2x2_tower_01", 480.0, 240.0),
    ("demo_log_wooden_2x2x1_cottage_01", 480.0, 15.0),
    ("demo_log_wooden_2x3x1_cottage_01", 480.0, 20.0),
    ("demo_log_wooden_2x3x1_cottage_01_handsoff", 480.0, 35.0),
    ("demo_plank_wooden_2x4x1_church_01", 480.0, 20.0),
    ("fortress_spotter_tower", 100.0, 50.0),
    ("forward_hq", 240.0, 120.0),
    ("log_thatched_1x2x1_shed_01", 480.0, 120.0),
    ("log_thatched_2x2x1_cottage_01", 480.0, 120.0),
    ("log_thatched_2x3x1_cottage_01", 480.0, 120.0),
    ("log_thatched_2x3x1_cottage_02", 480.0, 120.0),
    ("log_wooden_1x2x1_cottage_01", 480.0, 120.0),
    ("log_wooden_1x2x1_cottage_01_m02", 480.0, 25.0),
    ("log_wooden_1x2x1_shed_01", 480.0, 120.0),
    ("log_wooden_2x2x1_cottage_01", 480.0, 120.0),
    ("log_wooden_2x2x1_cottage_01_m02", 480.0, 60.0),
    ("log_wooden_2x3x1_cottage_01", 480.0, 120.0),
    ("log_wooden_2x3x2_church_01", 480.0, 120.0),
    ("metals_2x1_shelter_01", 480.0, 375.0),
    ("metals_2x2_silo_01", 480.0, 375.0),
    ("plank_wooden_1x2x1_shed_01", 480.0, 120.0),
    ("plank_wooden_2x3x1_cottage_01", 480.0, 120.0),
    ("plank_wooden_2x3x1_cottage_02", 480.0, 120.0),
    ("plank_wooden_2x3x1_cottage_03", 480.0, 120.0),
    ("plank_wooden_2x3x1_cottage_03_m02", 480.0, 60.0),
    ("plank_wooden_2x4x1_church_01", 480.0, 120.0),
    ("plaster_wooden_2x3x1_cottage_01", 480.0, 120.0),
    ("plaster_wooden_5x6x2_church_01", 480.0, 120.0),
    ("plaster_wooden_5x6x2_church_02", 480.0, 120.0),
    ("sp_hq", 100.0, 50.0),
    ("stone01_4x3x2_01", 360.0, 180.0),
    ("stone01_4x3x2_02", 360.0, 180.0),
    ("stone02_2x2x2_01", 360.0, 180.0),
    ("stone02_barn_3x3x2_01", 360.0, 180.0),
    ("stone02_church_3x4x3_01", 360.0, 180.0),
    ("stone02_church_3x4x3_02", 360.0, 180.0),
    ("stone02_church_3x4x3_03", 360.0, 180.0),
    ("stone02_church_4x5x3_01", 360.0, 180.0),
    ("stone02_church_4x5x3_02", 360.0, 180.0),
    ("stone02_church_4x5x3_03", 360.0, 180.0),
    ("stone02_church_6x8x7_01", 360.0, 180.0),
    ("wood_3x1_barracks_01", 480.0, 120.0),
    ("wood_3x1_barracks_02", 480.0, 120.0),
    ("wood_3x1_barracks_03", 480.0, 120.0),
    ("wood_3x2_barracks_01", 480.0, 120.0),
    ("wood_3x2_barracks_02", 480.0, 120.0),
    ("wood_3x2_barracks_03", 480.0, 120.0),
    ("wood_3x2_barracks_m11_unique", 480.0, 120.0),
    ("wood_3x3x2_warehouse_01", 480.0, 240.0),
    ("wood_3x3x2_warehouse_02", 480.0, 240.0),
    ("wood_3x3x2_warehouse_03", 480.0, 240.0),
    ("wooden_guardpost_01_nis", 240.0, 120.0),
    ("wooden_guardpost_large_los", 240.0, 120.0),
];

/// Retail `(ignition_threshold, smoking_threshold)` in flame damage of the building
/// blueprint `ebp_name` (a path or a bare stem, any case).
pub fn retail_building_fire_thresholds(ebp_name: &str) -> (f32, f32) {
    let stem = poz2_map::walls::prop_stem(ebp_name);
    match RETAIL_BUILDING_FIRE_EXCEPTIONS.binary_search_by(|row| row.0.cmp(stem.as_str())) {
        Ok(i) => {
            let row = RETAIL_BUILDING_FIRE_EXCEPTIONS[i];
            (row.1, row.2)
        }
        Err(_) => (
            RETAIL_BUILDING_IGNITION_DAMAGE,
            RETAIL_BUILDING_SMOKING_DAMAGE,
        ),
    }
}

/// What a renderer needs to draw a house's damage and fire ([`SimWorld::building_damage_state`]).
///
/// Fire and structural damage are separate things: a house shelled down to a sliver of
/// health is not on fire, and a house at full health can be. Draw smoke and flames from
/// [`Self::fire_stage`] alone, and cracks, holes and rubble from [`Self::health_frac`],
/// [`Self::breached_faces`] and [`Self::destroyed`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BuildingDamageState {
    pub hp: f32,
    pub max_hp: f32,
    /// `hp / max_hp`, `0.0 ..= 1.0` (`0.0` for rubble).
    pub health_frac: f32,
    pub destroyed: bool,
    /// [`WorldBuilding::breached_faces`].
    pub breached_faces: u8,
    pub fire_stage: BuildingFireStage,
    /// `0.0 ..= 1.0`; [`BUILDING_IGNITE_HEAT`] lights the house.
    pub fire_heat: f32,
    /// Flame damage the house holds right now (it cools), in retail points.
    pub flame_damage: f32,
    /// Retail flame damage at which this house smokes and at which it lights.
    pub smoking_damage: f32,
    pub ignition_damage: f32,
    /// `0.0 ..= 1.0`: how far the house is toward catching fire (`1.0` while it burns).
    pub ignition_progress: f32,
    /// Seconds of open fire left (`0.0` unless [`BuildingFireStage::Burning`]).
    pub burn_secs_left: f32,
}

/// A squad whose primary weapon throws flame.
pub fn squad_fires_flame(sq: &Squad) -> bool {
    if sq.has_flamethrower {
        return true;
    }
    let w = sq.weapon.name.to_ascii_lowercase();
    let n = sq.display_name.to_ascii_lowercase();
    ["flame", "flamm", "roks", "crocodile", "incendiary"]
        .iter()
        .any(|k| w.contains(k))
        // A KV-8 with its 45 mm gun up (`kv-8_flame_45mm_toggle_mp`) fires shells, not flame.
        || (["kv-8", "kv_8", "crocodile", "flamm", "flame"].iter().any(|k| n.contains(k))
            && w != crate::vehicles::kv8_weapons::KV8_GUN_WEAPON_NAME.to_ascii_lowercase())
}

impl SimWorld {
    /// Fire state of world building `building_id` (default: cold).
    pub fn building_fire(&self, building_id: u32) -> BuildingFire {
        self.building_fires
            .get(&building_id)
            .copied()
            .unwrap_or_default()
    }

    /// Fire stage of world building `building_id`.
    pub fn building_fire_stage(&self, building_id: u32) -> BuildingFireStage {
        self.building_fire(building_id).fire_stage
    }

    /// Retail `(ignition_threshold, smoking_threshold)` in flame damage of world building
    /// `building_id`, by its map blueprint (the ordinary 480 / 180 for a hand-built house).
    pub fn building_fire_thresholds(&self, building_id: u32) -> (f32, f32) {
        if let Some(fire) = self.building_fires.get(&building_id) {
            return (fire.ignition_threshold(), fire.smoking_threshold());
        }
        self.world_buildings
            .iter()
            .find(|b| b.id == building_id)
            .and_then(|b| {
                self.map
                    .placed_entities
                    .iter()
                    .find(|e| e.id == b.entity_id)
            })
            .map_or(
                (
                    RETAIL_BUILDING_IGNITION_DAMAGE,
                    RETAIL_BUILDING_SMOKING_DAMAGE,
                ),
                |e| retail_building_fire_thresholds(&e.ebp_name),
            )
    }

    /// Structural damage and fire of world building `building_id`, for renderers. Fire
    /// comes only from flame (flamethrowers, Molotovs, incendiary shells): losing health to
    /// shells and bullets never lights a house.
    pub fn building_damage_state(&self, building_id: u32) -> Option<BuildingDamageState> {
        let b = self.world_buildings.iter().find(|b| b.id == building_id)?;
        let fire = self.building_fire(building_id);
        let (ignition_damage, smoking_damage) = self.building_fire_thresholds(building_id);
        let burning = fire.fire_stage == BuildingFireStage::Burning;
        Some(BuildingDamageState {
            hp: b.hp.max(0.0),
            max_hp: b.max_hp,
            health_frac: if b.destroyed || b.max_hp <= 0.0 {
                0.0
            } else {
                (b.hp / b.max_hp).clamp(0.0, 1.0)
            },
            destroyed: b.destroyed,
            breached_faces: b.breached_faces,
            fire_stage: fire.fire_stage,
            fire_heat: fire.fire_heat,
            flame_damage: fire.fire_heat * ignition_damage / BUILDING_IGNITE_HEAT,
            smoking_damage,
            ignition_damage,
            ignition_progress: if burning {
                1.0
            } else {
                (fire.fire_heat / BUILDING_IGNITE_HEAT).clamp(0.0, 1.0)
            },
            burn_secs_left: fire.fire_ticks_remaining as f32 * SIM_DT,
        })
    }

    /// Flame aimed at building `building_id` (or its garrison) for `flame_damage`: retail
    /// points of flame damage on the house, after the weapon's building multiplier.
    pub(crate) fn heat_building(
        &mut self,
        building_id: u32,
        flame_damage: f32,
        source: Option<&DamageSource>,
    ) {
        if flame_damage <= 0.0 || !flame_damage.is_finite() {
            return;
        }
        let Some((x, z)) = self
            .world_buildings
            .iter()
            .find(|b| b.id == building_id && !b.destroyed)
            .map(|b| (b.x, b.z))
        else {
            return;
        };
        let tick = self.tick;
        let thresholds = (!self.building_fires.contains_key(&building_id))
            .then(|| self.building_fire_thresholds(building_id));
        let fire = self.building_fires.entry(building_id).or_default();
        if let Some((ignition, smoking)) = thresholds {
            fire.ignition_damage = ignition;
            fire.smoking_damage = smoking;
        }
        let before = fire.fire_stage;
        fire.fire_heat = (fire.fire_heat + flame_damage * fire.heat_per_flame_damage()).min(1.0);
        fire.last_flame_tick = tick;
        let ignite = fire.fire_heat >= BUILDING_IGNITE_HEAT && fire.fire_ticks_remaining == 0;
        if ignite {
            fire.fire_ticks_remaining = (BUILDING_BURN_SECS * SIM_TICK_HZ as f32).round() as u32;
        }
        fire.fire_stage = stage_of(fire);
        let after = fire.fire_stage;
        if let Some(src) = source {
            self.building_fire_sources.insert(building_id, src.clone());
        }
        if after != before {
            match after {
                BuildingFireStage::Burning => {
                    self.push_ticker(x, z, "BUILDING ON FIRE!", TickerKind::Critical)
                }
                BuildingFireStage::Smoking => {
                    self.push_ticker(x, z, "SMOKING!", TickerKind::Bounce)
                }
                BuildingFireStage::None => {}
            }
        }
    }

    /// Per tick: fire zones heat the houses they touch, burning houses lose hitpoints and
    /// burn their garrison, and cold houses cool.
    pub(crate) fn step_building_fires(&mut self) {
        // Incendiary fire zones lying on or against a house heat it.
        let zone_heat: Vec<(u32, f32)> = self
            .fire_zones
            .iter()
            .flat_map(|zone| {
                self.world_buildings
                    .iter()
                    .filter(move |b| {
                        !b.destroyed
                            && dist_sq(b.x, b.z, zone.x, zone.z) <= (zone.radius + b.radius).powi(2)
                    })
                    .map(move |b| (b.id, zone.dps * FIRE_ZONE_HOUSE_HEAT_MULT * SIM_DT))
            })
            .collect();
        for (bid, dmg) in zone_heat {
            self.heat_building(bid, dmg, None);
        }
        if self.building_fires.is_empty() {
            return;
        }
        let tick = self.tick;
        let cool_delay = (BUILDING_COOL_DELAY_SECS * SIM_TICK_HZ as f32).round() as u64;
        let mut burn: Vec<u32> = Vec::new();
        let mut burnt_out: Vec<(f32, f32)> = Vec::new();
        let live: BTreeMap<u32, (f32, f32)> = self
            .world_buildings
            .iter()
            .filter(|b| !b.destroyed)
            .map(|b| (b.id, (b.x, b.z)))
            .collect();
        self.building_fires.retain(|bid, _| live.contains_key(bid));
        for (&bid, fire) in self.building_fires.iter_mut() {
            if fire.fire_ticks_remaining > 0 {
                fire.fire_ticks_remaining -= 1;
                fire.fire_heat = fire.fire_heat.max(BUILDING_IGNITE_HEAT);
                burn.push(bid);
                if fire.fire_ticks_remaining == 0 {
                    fire.fire_heat = BUILDING_BURNT_OUT_HEAT;
                    if let Some(&(x, z)) = live.get(&bid) {
                        burnt_out.push((x, z));
                    }
                }
            } else if tick.saturating_sub(fire.last_flame_tick) >= cool_delay {
                fire.fire_heat = (fire.fire_heat - BUILDING_COOL_PER_SEC * SIM_DT).max(0.0);
            }
            fire.fire_stage = stage_of(fire);
        }
        self.building_fires
            .retain(|_, f| f.fire_heat > 0.0 || f.fire_ticks_remaining > 0);
        for (x, z) in burnt_out {
            self.push_ticker(x, z, "FIRE BURNT OUT", TickerKind::Bounce);
        }
        let mut dead = Vec::new();
        for bid in burn {
            let house = self.world_buildings.iter().find(|b| b.id == bid);
            let inside: Vec<SquadId> = house
                .map(|b| self.house_garrison(b).map(|sq| sq.id).collect())
                .unwrap_or_default();
            let source = self.building_fire_sources.get(&bid).cloned();
            let worn = self.flame_on_house(bid, BUILDING_FIRE_DPS * SIM_DT);
            self.wear_house(bid, worn, source.as_ref());
            let dmg = BUILDING_FIRE_OCCUPANT_DPS * SIM_DT;
            for sid in inside {
                let wiped = match source.as_ref() {
                    Some(src) => self.hurt_and_record(sid, dmg, src),
                    None => self.squads.get_mut(&sid).is_some_and(|sq| {
                        apply_damage_to_squad(sq, dmg);
                        sq.models == 0
                    }),
                };
                if wiped {
                    dead.push(sid);
                }
            }
        }
        if !dead.is_empty() {
            self.cleanup_dead_squads(dead);
        }
        let cold: Vec<u32> = self
            .building_fire_sources
            .keys()
            .copied()
            .filter(|bid| !self.building_fires.contains_key(bid))
            .collect();
        for bid in cold {
            self.building_fire_sources.remove(&bid);
        }
    }
}

/// Ticks in one retail flamethrower burst cycle ([`RETAIL_FLAMETHROWER_CYCLE_SECS`]).
pub(crate) fn flame_cycle_ticks() -> u64 {
    (RETAIL_FLAMETHROWER_CYCLE_SECS * SIM_TICK_HZ as f32).round() as u64
}

fn stage_of(fire: &BuildingFire) -> BuildingFireStage {
    if fire.fire_ticks_remaining > 0 {
        BuildingFireStage::Burning
    } else if fire.fire_heat >= fire.smoke_heat() {
        BuildingFireStage::Smoking
    } else {
        BuildingFireStage::None
    }
}
