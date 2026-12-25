//! Milestone 26 playtest-polish pass 1 (simulation).
//!
//! Construction cancel and assist, Conscript merge from the command card, permanent
//! craters, attacking abandoned team weapons, the super-heavy cap, the Attack Ground gate,
//! friendly-fire reduction, house breaches and rubble footprints, KV-8 weapon toggle,
//! SU-85 Focused Sight, casemate traverse arcs and smooth vehicle turning. Retail numbers
//! come from `AttribArchive.sga` (CoH2 4.0.24336.0); each constant names its source.

use super::*;

// ------------------------------------------------------------------ constants

/// Retail `construction_ext/max_engineers` (8): squads that can work one build site at once.
pub const MAX_BUILDERS_PER_SITE: usize = 8;
/// Permanent craters kept on the battlefield. A new crater past the cap replaces the oldest.
pub const MAX_CRATERS: usize = 800;
/// A new crater within this distance (m) of an equal-or-larger crater is merged into it.
pub const CRATER_MERGE_DIST_M: f32 = 0.8;
/// Demolition-charge crater radius (m): a deep bowl that gives Heavy (green) cover.
pub const DEMO_CRATER_RADIUS_M: f32 = 5.0;
/// Demolition-charge crater depth (m).
pub const DEMO_CRATER_DEPTH_M: f32 = 1.1;
/// Shell craters: radius and depth bounds (m).
pub const SHELL_CRATER_MIN_RADIUS_M: f32 = 1.8;
pub const SHELL_CRATER_MAX_RADIUS_M: f32 = 3.5;
pub const SHELL_CRATER_MIN_DEPTH_M: f32 = 0.25;
pub const SHELL_CRATER_MAX_DEPTH_M: f32 = 0.55;

/// Crater floor (Milestone 32): how much deeper than a crater's sim `depth` the renderer
/// digs its terrain mesh (`poz2-render` `terrain::CRATER_DEPTH_SCALE`).
pub const CRATER_FLOOR_DEPTH_SCALE: f32 = 1.45;
/// Height of a crater's churned-dirt lip on the rim, as a fraction of the dug depth
/// (`terrain::CRATER_LIP_FRACTION`).
pub const CRATER_FLOOR_LIP_FRACTION: f32 = 0.22;
/// Half width of the lip ridge, as a fraction of the crater radius.
pub const CRATER_FLOOR_LIP_WIDTH: f32 = 0.14;
/// Stacked craters dig linearly to this depth (m), then level off softly...
pub const CRATER_FLOOR_STACK_KNEE_M: f32 = 1.4;
/// ...and never reach this one, however many shells land in one spot (no pits).
pub const CRATER_FLOOR_MAX_DEPTH_M: f32 = 2.3;
/// Piled-up rim dirt rises linearly to this height (m), then softly...
pub const CRATER_FLOOR_RAISE_KNEE_M: f32 = 0.35;
/// ...up to this one.
pub const CRATER_FLOOR_MAX_RAISE_M: f32 = 0.6;

/// Vertical ground offset `r` metres from the centre of a crater `radius` wide dug
/// `dug_depth` deep: a bowl `-dug_depth * (1 - (r/R)^2)^1.5` with a churned lip
/// `+0.22 * dug_depth` on the rim, the profile `poz2-render` digs into the terrain mesh.
pub fn crater_floor_profile(r: f32, radius: f32, dug_depth: f32) -> f32 {
    if radius <= 1e-3 || dug_depth <= 0.0 || !r.is_finite() {
        return 0.0;
    }
    let t = r / radius;
    let bowl = if t < 1.0 {
        -dug_depth * (1.0 - t * t).powf(1.5)
    } else {
        0.0
    };
    let u = (t - 1.0) / CRATER_FLOOR_LIP_WIDTH;
    let lip = if u.abs() < 3.0 {
        CRATER_FLOOR_LIP_FRACTION * dug_depth * (-u * u).exp()
    } else {
        0.0
    };
    bowl + lip
}

/// How far past its radius a crater still moves the ground (the outer edge of its lip).
pub fn crater_floor_reach(radius: f32) -> f32 {
    radius * (1.0 + 3.0 * CRATER_FLOOR_LIP_WIDTH)
}

/// Linear up to `knee`, then easing toward `cap` (never reached).
fn crater_floor_soft_cap(x: f32, knee: f32, cap: f32) -> f32 {
    if x <= knee {
        x
    } else {
        knee + (cap - knee) * ((x - knee) / (cap - knee)).tanh()
    }
}

/// The summed displacement of every crater over one spot, levelled off the way the
/// renderer levels stacked digs: never deeper than [`CRATER_FLOOR_MAX_DEPTH_M`], never
/// higher than [`CRATER_FLOOR_MAX_RAISE_M`].
pub fn crater_floor_stack(raw: f32) -> f32 {
    if !raw.is_finite() {
        return 0.0;
    }
    // `tanh` saturates to exactly 1 in `f32` deep in a stack: keep a hair above the cap.
    if raw < 0.0 {
        -crater_floor_soft_cap(-raw, CRATER_FLOOR_STACK_KNEE_M, CRATER_FLOOR_MAX_DEPTH_M)
            .min(CRATER_FLOOR_MAX_DEPTH_M - 0.01)
    } else {
        crater_floor_soft_cap(raw, CRATER_FLOOR_RAISE_KNEE_M, CRATER_FLOOR_MAX_RAISE_M)
            .min(CRATER_FLOOR_MAX_RAISE_M - 0.01)
    }
}

/// Depth (m) of a crater saved before Milestone 26 (`depth == 0`), from its radius
/// (`terrain::legacy_crater_depth`).
pub fn legacy_crater_depth(radius: f32) -> f32 {
    let t = ((radius - SHELL_CRATER_MIN_RADIUS_M)
        / (SHELL_CRATER_MAX_RADIUS_M - SHELL_CRATER_MIN_RADIUS_M))
        .clamp(0.0, 1.0);
    SHELL_CRATER_MIN_DEPTH_M + t * (SHELL_CRATER_MAX_DEPTH_M - SHELL_CRATER_MIN_DEPTH_M)
}

/// A crater blown inside a live incendiary fire within this distance (m) of its centre
/// only scorches the ground: the renderer never dents it (`incendiary_fire_under`).
pub const CRATER_SCORCH_ONLY_FIRE_DIST_M: f32 = 0.75;

/// [`WorldBuilding::breached_faces`] bits: wall faces by the world direction they face.
pub const BREACH_NORTH: u8 = 1;
pub const BREACH_EAST: u8 = 2;
pub const BREACH_SOUTH: u8 = 4;
pub const BREACH_WEST: u8 = 8;
pub const BREACH_ROOF: u8 = 16;
/// A wall face (or the roof) blows open once a single hit deals this share of max HP, or
/// once the house is below [`BREACH_HP_FRACTION`] of its max HP.
pub const BREACH_HIT_FRACTION: f32 = 0.12;
pub const BREACH_HP_FRACTION: f32 = 0.6;
/// Extra garrison firing capacity per blown-open wall face (+15 %), roof +10 %.
pub const BREACH_FACE_FIRE_BONUS: f32 = 0.15;
pub const BREACH_ROOF_FIRE_BONUS: f32 = 0.10;
/// A house below half its max HP shelters its garrison a little less (received damage).
pub const DAMAGED_HOUSE_COVER_PENALTY: f32 = 1.15;

/// Ground-click Conscript merge picks the closest eligible squad within this radius (m).
pub const MERGE_PICK_RADIUS_M: f32 = 8.0;

/// Retail `damage_friendly` (weapon `damage_friendly`, near value) by weapon family:
/// mortars and howitzers (`m1_81mm`, `m7b1_priest`): 0.025; tank and AT cannon shells
/// (`t34_76mm`, `brummbar`): 0.5; hand grenades, satchels and demolition charges
/// (`molotov_cocktail_weapon_mp`, `engineer_demoliion_mp`): 0.25; lingering fire
/// (`molotov_cocktail_dotdamage_mp`): 0.2.
pub const FRIENDLY_FIRE_INDIRECT: f32 = 0.025;
pub const FRIENDLY_FIRE_CANNON: f32 = 0.5;
pub const FRIENDLY_FIRE_EXPLOSIVE: f32 = 0.25;
pub const FRIENDLY_FIRE_FLAME: f32 = 0.2;

/// Retail normal AP shot of every AT gun (`zis3_76mm_m1942__at_gun_mp`, `75mm_pak_40_mp`,
/// `m1_57mm_at_gun__mp`, `brit_6_pounder_at_gun_mp`, `53k_45mm_m1937_at_gun_mp`, ...):
/// `area_effect/area_info/radius` 0.5 m.
pub const AT_GUN_AP_AOE_RADIUS_M: f32 = 0.5;

/// Infantry walking under an order fire only inside a forward ±45° cone (never to the
/// sides or behind); standing still they keep the ±43° aim arc and turn to face targets.
pub const MOVING_FIRE_HALF_ARC_RAD: f32 = std::f32::consts::FRAC_PI_4;
pub const STANDING_FIRE_HALF_ARC_RAD: f32 = 0.75;
/// A tank's coaxial MG fires only within ±6° of the turret, a hull MG within ±18° of the hull.
pub const COAX_MG_HALF_ARC_RAD: f32 = 0.105;
pub const HULL_MG_HALF_ARC_RAD: f32 = 0.314;

/// Tracking (`su76_su85_zis3_53k_isu152_infantry_tracking_mp`): `sight_radius` x1.4 for 20 s.
pub const TRACKING_SIGHT_MULT: f32 = 1.4;
/// Take Aim! (`m1_atgun_take_aim_ability`): `sight_radius` x1.75 and weapon range +10 for 20 s.
pub const TAKE_AIM_SIGHT_MULT: f32 = 1.75;
pub const TAKE_AIM_RANGE_ADD_M: f32 = 10.0;
/// Vickers Take Aim (`vickers_take_aim_mp`): accuracy x1.15, range +7, reload x0.5,
/// penetration +6 for 30 s.
pub const VICKERS_TAKE_AIM_RANGE_ADD_M: f32 = 7.0;

/// SU-85 Focused Sight (`cone_los_toggle_ability_mp`): `sight_cone_angle` x0.0675 of the
/// 360° package (24.3° in all, ±12.15°), `sight_radius` +30, `speed_maximum` x0.5. The
/// retail sight package keeps all-round sight inside `cone_start_radius` 5 m.
pub const FOCUSED_SIGHT_HALF_ANGLE_RAD: f32 = 0.2121;
pub const FOCUSED_SIGHT_RANGE_ADD_M: f32 = 30.0;
pub const FOCUSED_SIGHT_SPEED_MULT: f32 = 0.5;
pub const FOCUSED_SIGHT_INNER_RADIUS_M: f32 = 5.0;
/// Retail stem of the SU-85 Focused Sight toggle.
pub const FOCUSED_SIGHT_STEM: &str = "cone_los_toggle_ability_mp";

/// Retail KV-8 weapon toggle (`kv-8_flame_45mm_toggle_mp`, recharge 10 s).
pub const KV8_TOGGLE_STEM: &str = "kv-8_flame_45mm_toggle_mp";

/// ZiS-3 HE barrage (`zis3_at_gun_he_shots_mp`): `distance_scatter_ratio` 0.167,
/// `distance_scatter_max` 10 m, `scatter_angle` 8°.
pub const BARRAGE_DISTANCE_SCATTER_RATIO: f32 = 0.167;
pub const BARRAGE_DISTANCE_SCATTER_MAX_M: f32 = 10.0;

/// Attack Ground on a vehicle standing at the aim point: direct-hit chance band.
pub const ATTACK_GROUND_VEHICLE_HIT_MIN: f32 = 0.65;
pub const ATTACK_GROUND_VEHICLE_HIT_MAX: f32 = 0.80;
/// A vehicle within its hull radius plus this margin (m) of the aim point can take the hit.
pub const ATTACK_GROUND_VEHICLE_REACH_M: f32 = 1.2;

/// Retail super-heavy tanks: at most one of these per player on the field (live, walking on,
/// or queued). Spec stems plus their retail `attrib/sbps` names.
pub const SUPER_HEAVY_SBPS: &[&str] = &[
    "is-2_mp",
    "isu-152_mp",
    "kv-2_mp",
    "tiger_squad_mp",
    "tiger_ace_squad_mp",
    "west_german_tiger_squad_mp",
    "elefant_tank_destroyer_squad_mp",
    "jagdtiger_squad_mp",
    "jagdtiger_td_squad_mp",
    "king_tiger_squad_mp",
    "command_king_tiger_squad_mp",
    "sturmtiger_squad_mp",
    "m26_pershing_squad_mp",
    "m26_pershing_mp",
    "churchill_crocodile_squad_mp",
    "churchill_crocodile_mp",
    "churchill_avre_squad_mp",
];

// ------------------------------------------------------------------ state

/// Milestone 26 bookkeeping kept beside the world.
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct M26State {
    /// Cover-grid cells a finished defense stamped Heavy, with their previous value, so a
    /// cancelled, scuttled, crushed or destroyed defense gives the ground back.
    pub(crate) defense_cover: BTreeMap<u32, Vec<(usize, u8)>>,
    /// What each base building cost when placed `(manpower, munitions, fuel)`.
    pub(crate) building_paid: BTreeMap<BuildingId, (f32, f32, f32)>,
    /// KV-8: the weapon not in use (the flamethrower while the 45 mm gun is up, and back).
    pub(crate) kv8_stash: BTreeMap<SquadId, WeaponStats>,
    /// KV-8s that have the 45 mm gun up.
    pub kv8_gun_up: BTreeSet<SquadId>,
    /// Squads with Focused Sight on (SU-85).
    pub focused_sight: BTreeSet<SquadId>,
    /// Friendly-fire multiplier forced by the blast being resolved.
    pub(crate) ff_override: Option<f32>,
    /// Range bonus (m) from running abilities, by squad (Take Aim!).
    pub(crate) range_bonus: BTreeMap<SquadId, f32>,
}

// ------------------------------------------------------------------ free helpers

/// Angle of an entity's local x axis from world +x toward +z (radians).
pub fn entity_footprint_yaw(ent: &poz2_map::PlacedEntity) -> f32 {
    let bx = ent.basis_x;
    if bx[0].abs() + bx[2].abs() < 1e-5 {
        0.0
    } else {
        bx[2].atan2(bx[0])
    }
}

/// Crater `(radius, depth)` a blast of `blast_radius` digs: 1.8-3.5 m wide, 0.25-0.55 m deep.
pub fn shell_crater_size(blast_radius: f32) -> (f32, f32) {
    let r = (blast_radius * 0.65).clamp(SHELL_CRATER_MIN_RADIUS_M, SHELL_CRATER_MAX_RADIUS_M);
    let t =
        (r - SHELL_CRATER_MIN_RADIUS_M) / (SHELL_CRATER_MAX_RADIUS_M - SHELL_CRATER_MIN_RADIUS_M);
    (
        r,
        SHELL_CRATER_MIN_DEPTH_M + t * (SHELL_CRATER_MAX_DEPTH_M - SHELL_CRATER_MIN_DEPTH_M),
    )
}

/// Squads that build and repair base buildings: every army's engineers (Combat Engineers,
/// Pioneers, Rear Echelon, Sturmpioneers, Royal Engineers).
pub fn squad_can_build_building(sq: &Squad) -> bool {
    if sq.models == 0 || sq.role.is_vehicle() {
        return false;
    }
    sq.role == SquadRole::Pioneer
        || sq
            .retail_squad
            .eq_ignore_ascii_case(m25_constructions::retail_builder_sbps(sq.origin_faction))
}

/// Squads that can build (or help build) a `kind` field defense: engineers build all of
/// them; line infantry (Conscripts, Grenadiers, Volksgrenadiers, Riflemen, Tommies,
/// Panzerfusiliers) the sandbags, trenches and the faction-legal items their menu has.
pub fn squad_can_build_defense(sq: &Squad, kind: FieldDefenseKind) -> bool {
    if sq.models == 0 || sq.role.is_vehicle() {
        return false;
    }
    if squad_can_build_building(sq) {
        return true;
    }
    if FieldDefenseKind::can_build(sq.origin_faction, sq.role, None, kind) {
        return true;
    }
    if sq.role == SquadRole::LineInfantry
        && matches!(
            kind,
            FieldDefenseKind::Sandbags | FieldDefenseKind::SlitTrench
        )
    {
        return true;
    }
    // BUG-276 (M69): whatever the squad's own retail menu lists (the Grenadiers' bunker).
    m25_constructions::offline_retail_constructions()
        .iter()
        .any(|r| {
            r.builder_sbps == sq.retail_squad
                && m25_constructions::construction_runtime(&r.spec.ebp).field_kind() == Some(kind)
        })
}

/// Whether `sq` may Attack Ground: cannons (tanks, assault guns, tank destroyers, AT guns),
/// mortars and rocket artillery, flamethrowers, and infantry carrying hand-held AT (PTRS,
/// Bazooka, Panzerschreck, PIAT). Small arms, machine guns and snipers may not.
pub fn squad_can_attack_ground(sq: &Squad) -> bool {
    if sq.models == 0 {
        return false;
    }
    if sq.role == SquadRole::Sniper || sq.role == SquadRole::MachineGun {
        return false;
    }
    if sq.role.is_vehicle() {
        // Scout cars and half-tracks carry only machine guns unless they mount a cannon,
        // a mortar or a flamethrower.
        return !matches!(sq.role, SquadRole::ScoutVehicle | SquadRole::Halftrack)
            || sq.weapon.is_cannon
            || sq.weapon.is_mortar
            || squad_fires_flame(sq);
    }
    if matches!(sq.role, SquadRole::AtGun | SquadRole::Mortar)
        || sq.weapon.is_mortar
        || sq.weapon.is_cannon
    {
        return true;
    }
    if squad_fires_flame(sq) || sq.has_flamethrower {
        return true;
    }
    squad_has_hand_held_at(sq)
}

/// Infantry carrying a hand-held AT weapon (PTRS, Bazooka, Panzerschreck, PIAT, Raketen).
pub fn squad_has_hand_held_at(sq: &Squad) -> bool {
    if sq.role.is_vehicle() {
        return false;
    }
    if sq.weapon.pen_near >= 60.0 {
        return true;
    }
    let at_upgrade = |u: &SquadUpgrade| {
        let n = format!("{u:?}").to_ascii_lowercase();
        [
            "ptrs",
            "bazooka",
            "schreck",
            "piat",
            "panzerfaust_launcher",
            "raketen",
        ]
        .iter()
        .any(|k| n.contains(k))
    };
    sq.squad_upgrades.iter().any(at_upgrade)
        || sq
            .commander_upgrades
            .iter()
            .any(|u| format!("{u:?}").to_ascii_lowercase().contains("ptrs"))
        || sq.slot_weapons.iter().any(|w| {
            let n = format!("{w:?}").to_ascii_lowercase();
            ["ptrs", "bazooka", "schreck", "piat"]
                .iter()
                .any(|k| n.contains(k))
        })
}

/// Whether an attack-ground shot of `sq` explodes (cannon, mortar, rocket, HE, satchel).
pub fn attack_ground_is_explosive(sq: &Squad) -> bool {
    sq.weapon.is_cannon
        || sq.weapon.is_mortar
        || sq.weapon.aoe_radius >= 1.0
        || matches!(
            sq.role,
            SquadRole::Mortar | SquadRole::RocketArtillery | SquadRole::AtGun
        )
        || (sq.role.is_vehicle()
            && !matches!(sq.role, SquadRole::ScoutVehicle | SquadRole::Halftrack))
        || squad_has_hand_held_at(sq)
}

/// Stem of a squad blueprint path or stem (`attrib/sbps/.../is-2_mp.rgd` -> `is-2_mp`).
fn sbps_stem(sbps: &str) -> String {
    let s = sbps.rsplit(['/', '\\']).next().unwrap_or(sbps);
    s.trim_end_matches(".rgd").to_ascii_lowercase()
}

/// Whether `sbps` (stem or `attrib/sbps` path) is a retail super-heavy tank.
pub fn is_super_heavy_sbps(sbps: &str) -> bool {
    let stem = sbps_stem(sbps);
    SUPER_HEAVY_SBPS.contains(&stem.as_str())
}

/// Whether a live squad is a super-heavy tank (by retail stem, else by display name).
pub fn squad_is_super_heavy(sq: &Squad) -> bool {
    if !sq.role.is_vehicle() {
        return false;
    }
    if !sq.retail_squad.is_empty() {
        return is_super_heavy_sbps(&sq.retail_squad);
    }
    let n = sq.display_name.to_ascii_lowercase();
    [
        "is-2",
        "isu-152",
        "kv-2",
        "tiger",
        "elefant",
        "pershing",
        "crocodile",
        "avre",
    ]
    .iter()
    .any(|k| n.contains(k))
}

/// The legacy commander call-in that fields a super-heavy tank.
pub fn commander_ability_super_heavy(ability: CommanderAbilityKind) -> bool {
    matches!(
        ability,
        CommanderAbilityKind::CallInIs2
            | CommanderAbilityKind::CallInTiger
            | CommanderAbilityKind::CallInKingTiger
            | CommanderAbilityKind::CallInPershing
    )
}

/// Retail `damage_friendly` share a blast or fire from `source` deals to its own side.
pub(crate) fn friendly_fire_mult(source: &DamageSource) -> f32 {
    if source.is_mortar || matches!(source.role, SquadRole::Mortar | SquadRole::RocketArtillery) {
        FRIENDLY_FIRE_INDIRECT
    } else if source.role.is_vehicle() || source.role == SquadRole::AtGun {
        FRIENDLY_FIRE_CANNON
    } else {
        FRIENDLY_FIRE_EXPLOSIVE
    }
}

/// Distance-scaled barrage scatter (m): the retail `distance_scatter_ratio` of the shot
/// distance, capped at `distance_scatter_max`, never below the weapon's base scatter.
pub fn barrage_scatter_at(base_scatter: f32, distance: f32, ratio: f32, max: f32) -> f32 {
    (distance.max(0.0) * ratio)
        .min(max)
        .max(base_scatter.min(max))
}

/// The yaw step a vehicle hull may turn this tick toward `target` (never a snap).
pub fn turn_toward(current: f32, target: f32, rate_rad_per_sec: f32) -> f32 {
    let max_step = rate_rad_per_sec.max(0.05) * SIM_DT;
    let delta = wrap_angle(target - current);
    wrap_angle(current + delta.clamp(-max_step, max_step))
}

/// Exact auto-reverse rule of [`SimWorld::step_vehicle_travel`]: a tracked vehicle given a
/// plain move to a point within 22 m that lies within 65° of straight behind it backs up
/// instead of turning around. Wheeled vehicles turn for anything but a couple of metres.
pub fn vehicle_will_auto_reverse(sq: &Squad, dest_x: f32, dest_z: f32) -> bool {
    sq.role.is_vehicle() && auto_reverse_rule(sq, dest_x, dest_z)
}

/// The rule itself, shared with the movement code: final point within
/// [`AUTO_REVERSE_MAX_DIST_M`] ([`CAR_BACKS_UP_M`] for a car) and within
/// [`AUTO_REVERSE_REAR_HALF_ARC_RAD`] of dead astern.
pub(crate) fn auto_reverse_rule(sq: &Squad, fx: f32, fz: f32) -> bool {
    let (fdx, fdz) = (fx - sq.x, fz - sq.z);
    let final_dist = (fdx * fdx + fdz * fdz).sqrt();
    let rear_delta = wrap_angle(fdx.atan2(fdz) - wrap_angle(sq.facing_yaw + std::f32::consts::PI));
    final_dist <= backs_up_m(sq) && rear_delta.abs() < AUTO_REVERSE_REAR_HALF_ARC_RAD
}

/// Auto-reverse: how far behind it (m) `sq` backs up to a place instead of turning round.
pub(crate) fn backs_up_m(sq: &Squad) -> f32 {
    if sq.uses_wheeled_drive() {
        CAR_BACKS_UP_M
    } else {
        AUTO_REVERSE_MAX_DIST_M
    }
}

/// Auto-reverse: the farthest order (m) a tracked vehicle backs up to.
pub const AUTO_REVERSE_MAX_DIST_M: f32 = 22.0;
/// ... and a car, which has no room to turn round there (BUG-585, M85: it was put there).
pub const CAR_BACKS_UP_M: f32 = 2.5;
/// Auto-reverse: half arc (rad, 65°) behind the hull an order must fall inside.
pub const AUTO_REVERSE_REAR_HALF_ARC_RAD: f32 = 65.0 * std::f32::consts::PI / 180.0;

/// Casemate vehicles: the half arc (rad) their main gun traverses either side of the hull.
/// Retail `weapon_bag/tracking/normal/max_left`/`max_right` of each main gun: SU-85,
/// Jagdpanzer IV, Elefant, Hetzer, ISU-152 15°; SU-76 5°; Jagdtiger 8°; Brummbär 25°;
/// Priest and Sexton 20°; StuG III G/E 15°; Sturmtiger 10°.
pub fn vehicle_casemate_half_arc_rad(sq: &Squad) -> Option<f32> {
    if !sq.role.is_vehicle() {
        return None;
    }
    let key = format!("{} {}", sq.retail_squad, sq.display_name)
        .to_ascii_lowercase()
        .replace(['-', ' ', '.'], "_");
    let deg = if key.contains("su_85") || key.contains("su85") {
        15.0
    } else if key.contains("su_76") || key.contains("su76") {
        5.0
    } else if key.contains("isu_152") || key.contains("isu152") {
        15.0
    } else if key.contains("jagdtiger") {
        8.0
    } else if key.contains("sturmtiger") {
        10.0
    } else if key.contains("stug") {
        15.0
    } else if key.contains("brummbar") || key.contains("sturmpanzer") {
        25.0
    } else if key.contains("elefant") || key.contains("jagdpanzer") || key.contains("hetzer") {
        15.0
    } else if key.contains("priest") || key.contains("m7b1") || key.contains("sexton") {
        20.0
    } else if crate::m84::is_universal_carrier_key(&key) {
        // BUG-477 (M84): the carrier's hull weapons lay only a few degrees off the nose.
        crate::m84::UC_FORWARD_HALF_ARC_DEG
    } else {
        return None;
    };
    Some((deg as f32).to_radians())
}

/// Whether the squad has a coaxial machine gun on its turret (tanks) as opposed to a bow
/// (hull) machine gun only (casemate vehicles with an MG).
pub fn vehicle_mg_is_hull(sq: &Squad) -> bool {
    vehicle_casemate_half_arc_rad(sq).is_some()
}

/// Whether the target bearing `yaw_to_target` is inside a tank MG's arc: coaxial ±6° of
/// the turret, hull ±18° of the hull.
pub fn tank_mg_can_bear(sq: &Squad, yaw_to_target: f32) -> bool {
    let coax_ok = wrap_angle(yaw_to_target - sq.turret_yaw).abs() <= COAX_MG_HALF_ARC_RAD;
    let hull_ok = wrap_angle(yaw_to_target - sq.facing_yaw).abs() <= HULL_MG_HALF_ARC_RAD;
    if vehicle_mg_is_hull(sq) {
        hull_ok
    } else {
        coax_ok || hull_ok
    }
}

/// Aim half arc (rad) an infantry squad fires inside: wider while walking under an order.
pub fn infantry_fire_half_arc(sq: &Squad) -> f32 {
    let moving = sq.target_pos.is_some() || !sq.waypoints.is_empty();
    if moving && !sq.retreating && !sq.weapon.disable_moving_firing {
        MOVING_FIRE_HALF_ARC_RAD
    } else {
        STANDING_FIRE_HALF_ARC_RAD
    }
}

/// Whether `sq` is eligible to receive merging Conscripts: a friendly, below-strength foot
/// squad or team weapon that is not retreating. Retail `merge_ability_mp` excludes
/// vehicles, snipers, officers and partisans.
pub fn is_m26_merge_target(sq: &Squad) -> bool {
    if sq.role.is_vehicle() || sq.role == SquadRole::Sniper {
        return false;
    }
    let key = format!("{} {}", sq.retail_squad, sq.display_name).to_ascii_lowercase();
    if [
        "officer",
        "commissar",
        "lieutenant",
        "captain",
        "major",
        "partisan",
        "commander",
    ]
    .iter()
    .any(|k| key.contains(k))
    {
        return false;
    }
    sq.models > 0 && sq.models < sq.max_models && !sq.retreating
}

impl WorldBuilding {
    /// Whether `(x, z)` lies inside the full footprint rectangle (the inscribed square of
    /// [`Self::radius`] when no extents are known).
    pub fn footprint_contains(&self, x: f32, z: f32, margin: f32) -> bool {
        let (hw, hd) = self.footprint_half_extents();
        let (dx, dz) = (x - self.x, z - self.z);
        let (c, s) = (self.footprint_yaw.cos(), self.footprint_yaw.sin());
        // Local x axis = (cos, sin) in world (x, z); local z axis = (-sin, cos).
        let lx = dx * c + dz * s;
        let lz = -dx * s + dz * c;
        lx.abs() <= hw + margin && lz.abs() <= hd + margin
    }

    /// Half extents (m) of the footprint rectangle.
    pub fn footprint_half_extents(&self) -> (f32, f32) {
        if self.half_w > 0.1 && self.half_d > 0.1 {
            (self.half_w, self.half_d)
        } else {
            let h = (self.radius / std::f32::consts::SQRT_2).max(0.5);
            (h, h)
        }
    }

    /// Wall faces (and roof) blown open.
    pub fn breach_count(&self) -> u32 {
        (self.breached_faces & 0x1f).count_ones()
    }

    /// Garrison firing capacity multiplier: every blown-open wall adds a firing port.
    pub fn garrison_fire_mult(&self) -> f32 {
        let walls = (self.breached_faces & 0x0f).count_ones() as f32;
        let roof = if self.breached_faces & BREACH_ROOF != 0 {
            1.0
        } else {
            0.0
        };
        1.0 + walls * BREACH_FACE_FIRE_BONUS + roof * BREACH_ROOF_FIRE_BONUS
    }

    /// Damage multiplier the garrison takes: a house below half HP shelters less.
    pub fn garrison_cover_mult(&self) -> f32 {
        if self.max_hp > 0.0 && self.hp < self.max_hp * 0.5 && !self.destroyed {
            DAMAGED_HOUSE_COVER_PENALTY
        } else {
            1.0
        }
    }

    /// The wall face that faces a shot coming from `(from_x, from_z)`.
    pub fn face_toward(&self, from_x: f32, from_z: f32) -> u8 {
        let (dx, dz) = (from_x - self.x, from_z - self.z);
        if dx.abs() > dz.abs() {
            if dx > 0.0 { BREACH_EAST } else { BREACH_WEST }
        } else if dz >= 0.0 {
            BREACH_NORTH
        } else {
            BREACH_SOUTH
        }
    }
}

// ------------------------------------------------------------------ world

impl SimWorld {
    // ---------------------------------------------------------------- commands

    /// Milestone 26 command gate: Attack Ground needs a weapon that can, super-heavy call-ins
    /// and production stop at one per player. `None` drops the command.
    pub(crate) fn m26_gate_command(
        &mut self,
        player_id: PlayerId,
        cmd: &SimCommand,
    ) -> Option<SimCommand> {
        match cmd {
            SimCommand::Queued(inner) => {
                return self
                    .m26_gate_command(player_id, inner)
                    .map(|c| SimCommand::Queued(Box::new(c)));
            }
            SimCommand::AttackGround { squad_id, x, z } => {
                let sq = self.squads.get(squad_id)?;
                if sq.owner == player_id && !squad_can_attack_ground(sq) {
                    self.push_ticker(*x, *z, "CANNOT ATTACK GROUND", TickerKind::Bounce);
                    return None;
                }
            }
            // BUG-278 (M69): a retail commander's base-building unit is trained, never called in
            // through the legacy ability of the same slot.
            SimCommand::UseCommanderAbility { ability, .. }
                if self.legacy_ability_unlocks_base_unit(player_id, *ability) =>
            {
                return None;
            }
            SimCommand::UseCommanderAbility { ability, x, z }
                if commander_ability_super_heavy(*ability) =>
            {
                if self.player_at_super_heavy_cap(player_id) {
                    self.push_ticker(*x, *z, "ONLY ONE SUPER-HEAVY TANK!", TickerKind::Bounce);
                    return None;
                }
            }
            SimCommand::UseRetailCommanderAbility { slot, x, z } => {
                if self.retail_slot_calls_super_heavy(player_id, *slot)
                    && self.player_at_super_heavy_cap(player_id)
                {
                    self.push_ticker(*x, *z, "ONLY ONE SUPER-HEAVY TANK!", TickerKind::Bounce);
                    return None;
                }
            }
            SimCommand::ProduceRetail { sbps }
                if is_super_heavy_sbps(sbps) && self.player_at_super_heavy_cap(player_id) =>
            {
                let (x, z) = self
                    .players
                    .get(player_id as usize)
                    .map(|p| (p.hq_x, p.hq_z))
                    .unwrap_or_default();
                self.push_ticker(x, z, "ONLY ONE SUPER-HEAVY TANK!", TickerKind::Bounce);
                return None;
            }
            _ => {}
        }
        Some(cmd.clone())
    }

    fn retail_slot_calls_super_heavy(&self, player_id: PlayerId, slot: u8) -> bool {
        let Some(commander) = self.active_retail_commander(player_id) else {
            return false;
        };
        let doctrine = commander.doctrine();
        let Some(row) = doctrine.get(slot as usize) else {
            return false;
        };
        match row.effect() {
            DoctrineEffect::CallIn { squads, .. } => squads.iter().any(|s| is_super_heavy_sbps(s)),
            _ => false,
        }
    }

    /// The Milestone 26 commands.
    pub(crate) fn m26_apply_command(&mut self, player_id: PlayerId, cmd: &SimCommand) {
        match *cmd {
            SimCommand::CancelBuilding { building_id } => {
                self.cancel_building(player_id, building_id);
            }
            SimCommand::ConstructDefense {
                squad_id,
                defense_id,
            } => {
                self.order_construct_defense(player_id, squad_id, defense_id);
            }
            SimCommand::AttackAbandonedWeapon {
                squad_id,
                weapon_id,
            } => {
                self.order_attack_abandoned_weapon(player_id, squad_id, weapon_id);
            }
            SimCommand::CallInEmergencyEngineers => {
                self.call_in_emergency_engineers(player_id);
            }
            _ => {}
        }
    }

    /// Point `(x, z)` pulled 2 m inside the playable rect.
    pub fn clamp_to_playable(&self, x: f32, z: f32) -> (f32, f32) {
        let hw = (self.playable_width * 0.5 - m21::COMMAND_CLAMP_INSET_M).max(0.0);
        let hh = (self.playable_height * 0.5 - m21::COMMAND_CLAMP_INSET_M).max(0.0);
        let cx = if x.is_finite() { x.clamp(-hw, hw) } else { x };
        let cz = if z.is_finite() { z.clamp(-hh, hh) } else { z };
        (cx, cz)
    }

    // ---------------------------------------------------------------- 1. cancel

    /// Note what a base building cost when it was placed (for a full cancel refund).
    pub(crate) fn note_building_paid(&mut self, building_id: BuildingId, paid: (f32, f32, f32)) {
        self.m26.building_paid.insert(building_id, paid);
    }

    /// Whether `player_id` may cancel `building_id` now: their own base building, still
    /// under construction and standing (not an HQ ruin, not an sWS truck setting up).
    pub fn can_cancel_building(&self, player_id: PlayerId, building_id: BuildingId) -> bool {
        self.buildings.iter().any(|b| {
            b.id == building_id
                && b.owner == player_id
                && b.kind != BuildingKind::Hq
                && !b.is_complete()
                && b.hp > 0.0
                && !self.m22.wrecked.contains(&b.id)
                && !self.sws_setups.contains(&b.id)
        })
    }

    /// [`SimCommand::CancelBuilding`]: refund the full price, remove the site, free its
    /// footprint and stop its builders.
    pub fn cancel_building(&mut self, player_id: PlayerId, building_id: BuildingId) {
        if !self.can_cancel_building(player_id, building_id) {
            return;
        }
        let Some(idx) = self.buildings.iter().position(|b| b.id == building_id) else {
            return;
        };
        let b = self.buildings.remove(idx);
        let faction = self
            .players
            .get(player_id as usize)
            .map(|p| p.faction)
            .unwrap_or(Faction::Soviet);
        let (mp, mun, fuel) = self
            .m26
            .building_paid
            .remove(&building_id)
            .unwrap_or_else(|| {
                let (mp, fuel) = building_cost_for_faction(faction, b.kind);
                (mp, 0.0, fuel)
            });
        if let Some(p) = self.players.get_mut(player_id as usize) {
            p.resources.manpower += mp;
            p.resources.munitions += mun;
            p.resources.fuel += fuel;
        }
        self.nav
            .set_obstacle_disc(b.x, b.z, building_obstacle_radius(b.kind), false);
        for sq in self.squads.values_mut() {
            if sq.order == OrderKind::ConstructBuilding(building_id) {
                sq.order = OrderKind::None;
                sq.waypoints.clear();
                sq.target_pos = None;
                sq.cur_speed = 0.0;
            }
        }
        self.push_ticker(b.x, b.z, refund_label(mp, mun, fuel), TickerKind::Bounce);
    }

    /// Cancel (or scuttle) an owned field defense. Unfinished: the full price comes back
    /// (a retail construction its exact retail terms). Finished sandbags or wire: scuttled
    /// for nothing. Either way the placement goes and its cover with it.
    pub(crate) fn m26_cancel_field_defense(&mut self, player_id: PlayerId, defense_id: u32) {
        let Some(d) = self
            .field_defenses
            .iter()
            .find(|d| d.id == defense_id && d.owner == player_id && !d.destroyed)
        else {
            return;
        };
        let finished = d.build_progress >= 0.999;
        let (kind, x, z) = (d.kind, d.x, d.z);
        if finished
            && !matches!(
                kind,
                FieldDefenseKind::Sandbags | FieldDefenseKind::BarbedWire
            )
        {
            return;
        }
        let refund = if finished {
            (0.0, 0.0, 0.0)
        } else if let Some(p) = self.retail_placed.get(&defense_id) {
            p.paid
        } else {
            self.field_defense_terms(player_id, kind).0
        };
        if let Some(d) = self.field_defenses.iter_mut().find(|d| d.id == defense_id) {
            d.destroyed = true;
            d.hp = 0.0;
        }
        self.retail_placed.remove(&defense_id);
        self.restore_defense_cover(defense_id);
        let (mp, mun, fuel) = refund;
        if let Some(p) = self.players.get_mut(player_id as usize) {
            p.resources.manpower += mp;
            p.resources.munitions += mun;
            p.resources.fuel += fuel;
        }
        for sq in self.squads.values_mut() {
            if sq.owner == player_id && sq.order == OrderKind::ConstructDefense(defense_id) {
                sq.order = OrderKind::None;
                sq.waypoints.clear();
                sq.target_pos = None;
                sq.cur_speed = 0.0;
            }
        }
        let label = if finished {
            "SCUTTLED".to_string()
        } else {
            refund_label(mp, mun, fuel)
        };
        self.push_ticker(x, z, label, TickerKind::Bounce);
    }

    /// Record the cover cells a finished defense stamped Heavy (`cells` with old values).
    pub(crate) fn note_defense_cover(&mut self, defense_id: u32, cells: Vec<(usize, u8)>) {
        if !cells.is_empty() {
            self.m26
                .defense_cover
                .entry(defense_id)
                .or_default()
                .extend(cells);
        }
    }

    /// Give back the ground a defense's cover stamp took.
    pub(crate) fn restore_defense_cover(&mut self, defense_id: u32) {
        let Some(cells) = self.m26.defense_cover.remove(&defense_id) else {
            return;
        };
        // Another standing defense may share a cell: leave those Heavy.
        let shared: BTreeSet<usize> = self
            .m26
            .defense_cover
            .values()
            .flatten()
            .map(|(i, _)| *i)
            .collect();
        let map = self.map_mut();
        for (idx, old) in cells.into_iter().rev() {
            if !shared.contains(&idx) && idx < map.cover.cells.len() {
                map.cover.cells[idx] = old;
            }
        }
    }

    /// Defenses that are gone (destroyed, crushed, removed) give their cover back.
    fn restore_dead_defense_cover(&mut self) {
        if self.m26.defense_cover.is_empty() {
            return;
        }
        let gone: Vec<u32> = self
            .m26
            .defense_cover
            .keys()
            .copied()
            .filter(|id| {
                !self
                    .field_defenses
                    .iter()
                    .any(|d| d.id == *id && !d.destroyed)
            })
            .collect();
        for id in gone {
            self.restore_defense_cover(id);
        }
    }

    // ---------------------------------------------------------------- 2. assist

    /// [`SimCommand::ConstructDefense`]: send a squad to build, help build or repair one of
    /// its side's field defenses.
    pub fn order_construct_defense(
        &mut self,
        player_id: PlayerId,
        squad_id: SquadId,
        defense_id: u32,
    ) {
        let Some(sq) = self.squads.get(&squad_id) else {
            return;
        };
        if sq.owner != player_id || sq.models == 0 || sq.retreating {
            return;
        }
        let team = sq.team;
        let Some(d) = self
            .field_defenses
            .iter()
            .find(|d| d.id == defense_id && !d.destroyed)
        else {
            return;
        };
        if d.team != team {
            return;
        }
        let unfinished = d.build_progress < 0.999;
        let damaged = !unfinished && d.hp < d.max_hp - 0.5;
        if !unfinished && !damaged {
            return;
        }
        let allowed = if unfinished {
            squad_can_build_defense(sq, d.kind)
        } else {
            // Repairs are engineers' work.
            squad_can_build_building(sq)
        };
        if !allowed {
            return;
        }
        self.release_garrison_for_order(player_id, squad_id);
        if let Some(sq) = self.squads.get_mut(&squad_id) {
            sq.order = OrderKind::ConstructDefense(defense_id);
            sq.capturing_point = None;
            sq.desired_facing = None;
        }
        self.approach_marker_site(squad_id, crate::m27_markers::WorkSite::Defense(defense_id));
    }

    /// The first [`MAX_BUILDERS_PER_SITE`] squads (by id) working each site may add work.
    pub(crate) fn builder_allowed(order_counts: &mut BTreeMap<u32, usize>, site: u32) -> bool {
        let n = order_counts.entry(site).or_insert(0);
        *n += 1;
        *n <= MAX_BUILDERS_PER_SITE
    }

    // ---------------------------------------------------------------- 4. merge

    /// The Conscript Merge command-card ability: into `target_squad`, or the closest
    /// eligible friendly squad within [`MERGE_PICK_RADIUS_M`] of the clicked point.
    pub(crate) fn m26_merge_ability(
        &mut self,
        player_id: PlayerId,
        squad_id: SquadId,
        target: (f32, f32),
        target_squad: Option<SquadId>,
    ) -> bool {
        let pick = target_squad
            .filter(|t| *t != squad_id)
            .filter(|t| {
                self.squads
                    .get(t)
                    .is_some_and(|s| s.owner == player_id && is_m26_merge_target(s))
            })
            .or_else(|| self.closest_merge_target(player_id, squad_id, target));
        let Some(tid) = pick else {
            return false;
        };
        self.order_merge_into(player_id, squad_id, tid)
    }

    fn closest_merge_target(
        &self,
        player_id: PlayerId,
        squad_id: SquadId,
        (x, z): (f32, f32),
    ) -> Option<SquadId> {
        let r2 = MERGE_PICK_RADIUS_M * MERGE_PICK_RADIUS_M;
        self.squads
            .values()
            .filter(|s| s.id != squad_id && s.owner == player_id && is_m26_merge_target(s))
            .map(|s| (dist_sq(s.x, s.z, x, z), s.id))
            .filter(|(d, _)| *d <= r2)
            .min_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)))
            .map(|(_, id)| id)
    }

    /// Walk `squad_id` to `target` and merge into it ([`OrderKind::Merge`]).
    pub(crate) fn order_merge_into(
        &mut self,
        player_id: PlayerId,
        squad_id: SquadId,
        target: SquadId,
    ) -> bool {
        if squad_id == target {
            return false;
        }
        let Some((sx, sz, agent)) = self
            .squads
            .get(&squad_id)
            .filter(|s| {
                s.owner == player_id && s.models > 0 && !s.retreating && !s.role.is_vehicle()
            })
            .map(|s| (s.x, s.z, s.nav_agent()))
        else {
            return false;
        };
        let Some((tx, tz)) = self
            .squads
            .get(&target)
            .filter(|t| t.owner == player_id && is_m26_merge_target(t))
            .map(|t| (t.x, t.z))
        else {
            return false;
        };
        self.release_garrison_for_order(player_id, squad_id);
        let path = self.nav.find_path_for(sx, sz, tx, tz, agent);
        if let Some(sq) = self.squads.get_mut(&squad_id) {
            sq.order = OrderKind::Merge(target);
            sq.capturing_point = None;
            sq.desired_facing = None;
            sq.waypoints = if path.is_empty() {
                vec![(tx, tz)]
            } else {
                path
            };
            sq.target_pos = sq.waypoints.first().copied();
        }
        true
    }

    // ---------------------------------------------------------------- 10. emergency engineers

    /// Whether `player_id` may call in emergency engineers: their HQ is a ruin and no
    /// engineer squad of theirs lives (nor walks on, nor trains).
    pub fn can_call_emergency_engineers(&self, player_id: PlayerId) -> bool {
        let hq_ruined = self.buildings.iter().any(|b| {
            b.owner == player_id && b.kind == BuildingKind::Hq && (b.hp <= 0.0 || !b.is_complete())
        });
        if !hq_ruined {
            return false;
        }
        let has_engineers = self
            .squads
            .values()
            .any(|s| s.owner == player_id && s.models > 0 && squad_can_build_building(s));
        let training = self.buildings.iter().any(|b| {
            b.owner == player_id
                && b.production_queue
                    .iter()
                    .any(|p| p.role == SquadRole::Pioneer)
        });
        !has_engineers && !training
    }

    /// Manpower the emergency engineers cost: the faction's normal engineer price.
    pub fn emergency_engineers_cost(&self, player_id: PlayerId) -> f32 {
        let Some(p) = self.players.get(player_id as usize) else {
            return 0.0;
        };
        self.stats
            .get_for_faction(p.faction, SquadRole::Pioneer)
            .cost_mp
    }

    /// [`SimCommand::CallInEmergencyEngineers`]: one engineer squad walks on from the map
    /// edge and heads for the HQ ruin to rebuild it.
    pub fn call_in_emergency_engineers(&mut self, player_id: PlayerId) -> Option<SquadId> {
        if !self.can_call_emergency_engineers(player_id) {
            return None;
        }
        let faction = self.players.get(player_id as usize)?.faction;
        let cost = self.emergency_engineers_cost(player_id);
        if self.players[player_id as usize].resources.manpower < cost {
            let (x, z) = (
                self.players[player_id as usize].hq_x,
                self.players[player_id as usize].hq_z,
            );
            self.push_ticker(x, z, "NOT ENOUGH MANPOWER", TickerKind::Bounce);
            return None;
        }
        self.players[player_id as usize].resources.manpower -= cost;
        let bp = self
            .stats
            .get_for_faction(faction, SquadRole::Pioneer)
            .clone();
        let hq = self
            .buildings
            .iter()
            .find(|b| b.owner == player_id && b.kind == BuildingKind::Hq)
            .map(|b| (b.id, b.x, b.z));
        let dest = hq
            .map(|(_, x, z)| (x, z))
            .unwrap_or_else(|| self.default_call_in_rally(player_id, false));
        let sid = self.deploy_call_in(player_id, bp, "EMERGENCY ENGINEERS ARRIVING", dest)?;
        if let Some((hq_id, _, _)) = hq {
            // Rebuilding starts once the squad is on the map; the order rides the queue.
            if let Some(sq) = self.squads.get_mut(&sid) {
                sq.order_queue.push_back(SimCommand::ConstructBuilding {
                    squad_id: sid,
                    building_id: hq_id,
                });
            }
        }
        Some(sid)
    }

    // ---------------------------------------------------------------- 11. craters

    /// Add a permanent crater (never heals). Within [`CRATER_MERGE_DIST_M`] of an
    /// equal-or-larger crater the new one merges into it (deepening a little); past
    /// [`MAX_CRATERS`] the oldest crater goes.
    pub fn add_crater(&mut self, x: f32, z: f32, radius: f32, depth: f32, heavy_cover: bool) {
        let merge2 = CRATER_MERGE_DIST_M * CRATER_MERGE_DIST_M;
        if let Some(c) = self
            .craters
            .iter_mut()
            .find(|c| dist_sq(c.x, c.z, x, z) <= merge2 && c.radius >= radius - 1e-3)
        {
            c.depth = c.depth.max(depth);
            c.heavy_cover |= heavy_cover;
            return;
        }
        // A bigger blast on top of a smaller crater swallows it.
        self.craters.retain(|c| {
            !(dist_sq(c.x, c.z, x, z) <= merge2 && c.radius < radius && !c.heavy_cover)
        });
        let live: std::collections::BTreeSet<u32> = self.craters.iter().map(|c| c.id).collect();
        self.scorch_only_craters.retain(|id| live.contains(id));
        while self.craters.len() >= MAX_CRATERS {
            let gone = self.craters.remove(0);
            self.scorch_only_craters.remove(&gone.id);
        }
        let id = self.next_fx_id;
        self.next_fx_id += 1;
        let fire2 = CRATER_SCORCH_ONLY_FIRE_DIST_M * CRATER_SCORCH_ONLY_FIRE_DIST_M;
        if self
            .fire_zones
            .iter()
            .any(|f| dist_sq(f.x, f.z, x, z) <= fire2)
        {
            self.scorch_only_craters.insert(id);
        }
        self.craters.push(ShellCrater {
            id,
            x,
            z,
            radius,
            heavy_cover,
            depth,
        });
    }

    /// A demolition charge's deep crater: Heavy cover, [`DEMO_CRATER_RADIUS_M`] wide.
    pub fn add_demolition_crater(&mut self, x: f32, z: f32) {
        self.add_crater(x, z, DEMO_CRATER_RADIUS_M, DEMO_CRATER_DEPTH_M, true);
    }

    /// [`SimCommand::AttackAbandonedWeapon`]: walk into range of a dropped team weapon and
    /// shoot it until it breaks.
    pub fn order_attack_abandoned_weapon(
        &mut self,
        player_id: PlayerId,
        squad_id: SquadId,
        weapon_id: u32,
    ) {
        let Some((dx, dz)) = self
            .dropped_weapons
            .iter()
            .find(|d| d.id == weapon_id)
            .map(|d| (d.x, d.z))
        else {
            return;
        };
        let Some((sx, sz, agent)) = self
            .squads
            .get(&squad_id)
            .filter(|s| s.owner == player_id && !s.retreating && s.models > 0 && s.weapon_online())
            .map(|s| (s.x, s.z, s.nav_agent()))
        else {
            return;
        };
        self.release_garrison_for_order(player_id, squad_id);
        let range = self
            .squads
            .get(&squad_id)
            .map(abandoned_weapon_attack_range)
            .unwrap_or(25.0);
        let in_range = dist_sq(sx, sz, dx, dz) <= range * range;
        let path = if in_range {
            Vec::new()
        } else {
            self.nav.find_path_for(sx, sz, dx, dz, agent)
        };
        if let Some(sq) = self.squads.get_mut(&squad_id) {
            sq.order = OrderKind::AttackAbandonedWeapon(weapon_id);
            sq.capturing_point = None;
            if in_range {
                sq.waypoints.clear();
                sq.target_pos = None;
            } else {
                sq.waypoints = if path.is_empty() {
                    vec![(dx, dz)]
                } else {
                    path
                };
                sq.target_pos = sq.waypoints.first().copied();
            }
        }
    }

    // ---------------------------------------------------------------- 16. super-heavy cap

    /// Whether `player_id` already fields a super-heavy tank: a live one (walk-ons
    /// included) or one training in a production queue.
    pub fn player_at_super_heavy_cap(&self, player_id: PlayerId) -> bool {
        let live = self
            .squads
            .values()
            .any(|s| s.owner == player_id && s.models > 0 && squad_is_super_heavy(s));
        let queued = self.buildings.iter().any(|b| {
            b.owner == player_id
                && b.production_queue
                    .iter()
                    .any(|p| p.retail_sbps.as_deref().is_some_and(is_super_heavy_sbps))
        });
        live || queued
    }

    // ---------------------------------------------------------------- per tick

    /// Milestone 26 per-tick work before movement: Focused Sight upkeep, emergency
    /// engineer AI.
    pub(crate) fn step_m26_before_movement(&mut self) {
        self.arm_new_kv8s();
        self.m26
            .focused_sight
            .retain(|id| self.squads.get(id).is_some_and(|s| s.models > 0));
        self.m26
            .kv8_gun_up
            .retain(|id| self.squads.contains_key(id));
        self.m26
            .kv8_stash
            .retain(|id, _| self.squads.contains_key(id));
        self.m26
            .range_bonus
            .retain(|id, _| self.squads.contains_key(id));
    }

    /// Milestone 26 per-tick work after movement: crushing sandbags and wire, settling team
    /// weapons, cover of dead defenses.
    pub(crate) fn step_m26_after_movement(&mut self) {
        self.crush_built_defenses();
        self.settle_team_weapons();
        self.restore_dead_defense_cover();
    }

    /// Team weapons that have arrived stay put: no walking target and no creeping speed, so
    /// an MG behind a wall does not dance.
    ///
    /// Milestone 85 (BUG-483): their crews used to be put on their places in the same tick,
    /// so every order that gave a standing crew a new layout (a facing, a step to the side)
    /// moved three men by three to ten metres at once. They walk there now, like anyone.
    fn settle_team_weapons(&mut self) {
        for sq in self.squads.values_mut() {
            if !sq.role.is_team_weapon() || sq.models == 0 || sq.retreating {
                continue;
            }
            if sq.waypoints.is_empty() {
                if let Some((tx, tz)) = sq.target_pos
                    && dist_sq(sq.x, sq.z, tx, tz) <= 0.6 * 0.6
                {
                    sq.target_pos = None;
                }
                if sq.target_pos.is_none() {
                    sq.cur_speed = 0.0;
                }
            }
        }
    }
}

/// Range (m) a squad shoots an abandoned team weapon from.
pub fn abandoned_weapon_attack_range(sq: &Squad) -> f32 {
    sq.weapon.range_far.max(sq.weapon.range_mid).max(12.0)
}

fn refund_label(mp: f32, mun: f32, fuel: f32) -> String {
    let mut parts = Vec::new();
    if mp > 0.0 {
        parts.push(format!("+{mp:.0} MP"));
    }
    if mun > 0.0 {
        parts.push(format!("+{mun:.0} MUN"));
    }
    if fuel > 0.0 {
        parts.push(format!("+{fuel:.0} F"));
    }
    if parts.is_empty() {
        "CONSTRUCTION CANCELLED".to_string()
    } else {
        format!("CANCELLED {}", parts.join(" "))
    }
}

impl SimWorld {
    /// An OKW forward HQ (Battlegroup, Mechanized, Schwerer Panzer) destroyed in place:
    /// the sWS truck it was set up from stays as a wreck.
    pub(crate) fn leave_okw_truck_wreck(&mut self, x: f32, z: f32, yaw: f32, kind: BuildingKind) {
        let display_name = match kind {
            BuildingKind::Barracks => "Battlegroup Headquarters",
            BuildingKind::SupportDepot => "Mechanized Regiment Headquarters",
            BuildingKind::MotorPool | BuildingKind::TankDepot => "Schwerer Panzer Headquarters",
            _ => "sWS Halftrack",
        };
        let id = self.next_fx_id;
        self.next_fx_id += 1;
        self.wrecks.push(TankWreck {
            id,
            faction: Faction::Okw,
            role: SquadRole::Halftrack,
            display_name: display_name.to_string(),
            x,
            z,
            yaw,
            retail_squad: "sws_halftrack_squad_mp".to_string(),
        });
    }
}

// ------------------------------------------------------------------ aiming

/// Turn `sq` toward bearing `yaw`: a vehicle hull at its retail rotation rate (never a
/// snap), anything else at once.
pub(crate) fn face_or_turn(sq: &mut Squad, yaw: f32) {
    if sq.role.is_vehicle() {
        sq.facing_yaw = turn_toward(sq.facing_yaw, yaw, sq.rotation_rate_rad);
        if let Some(half) = vehicle_casemate_half_arc_rad(sq) {
            let rel = wrap_angle(sq.turret_yaw - sq.facing_yaw).clamp(-half, half);
            sq.turret_yaw = wrap_angle(sq.facing_yaw + rel);
        }
    } else {
        sq.facing_yaw = yaw;
    }
}

/// Lay a vehicle's main gun on bearing `yaw`; returns whether it is on target (±12.5°).
/// Turreted vehicles traverse the turret. Casemate vehicles traverse the gun only inside
/// [`vehicle_casemate_half_arc_rad`] and, standing still, pivot the hull at its rotation
/// rate until the target is inside that arc.
pub(crate) fn aim_vehicle_gun(sq: &mut Squad, yaw: f32) -> bool {
    let traverse = sq.turret_traverse_rad_per_sec();
    if let Some(half) = vehicle_casemate_half_arc_rad(sq) {
        let rel = wrap_angle(yaw - sq.facing_yaw);
        if rel.abs() > half && sq.target_pos.is_none() && sq.waypoints.is_empty() {
            sq.facing_yaw = turn_toward(sq.facing_yaw, yaw, sq.rotation_rate_rad);
        }
        let want_rel = wrap_angle(yaw - sq.facing_yaw).clamp(-half, half);
        let want = wrap_angle(sq.facing_yaw + want_rel);
        let turret = turn_toward(sq.turret_yaw, want, traverse);
        let tr = wrap_angle(turret - sq.facing_yaw).clamp(-half, half);
        sq.turret_yaw = wrap_angle(sq.facing_yaw + tr);
        // BUG-449 (M79): a casemate fires only with the target inside its gun's retail
        // `fire_cone_angle` (5°), never sideways out of the hull: the old 12.6° tolerance let
        // a 15° casemate shoot 27° off its nose.
        wrap_angle(yaw - sq.turret_yaw).abs() <= crate::m79::casemate_fire_cone_rad()
    } else {
        let delta = wrap_angle(yaw - sq.turret_yaw);
        let max_trav = traverse * SIM_DT;
        sq.turret_yaw = wrap_angle(sq.turret_yaw + delta.clamp(-max_trav, max_trav));
        delta.abs() <= 0.22
    }
}

/// Group per-round damage into one packet per firing soldier: rounds `i` belong to
/// shooter `i / rounds_per_burst`, so one soldier's burst lands on one enemy soldier and
/// damage past that soldier's health is lost.
pub(crate) fn group_hits_per_shooter(hits: &[(u32, f32)], rounds_per_burst: u32) -> Vec<f32> {
    let per = rounds_per_burst.max(1);
    let mut out: BTreeMap<u32, f32> = BTreeMap::new();
    for &(shot, d) in hits {
        *out.entry(shot / per).or_insert(0.0) += d;
    }
    out.into_values().filter(|d| *d > 0.0).collect()
}

impl SimWorld {
    /// Free Fire AT gun: an enemy base building, finished field defense (mines excluded) or
    /// base module it can see and reach.
    pub(crate) fn at_gun_structure_in_reach(&self, sq: &Squad, range: f32) -> bool {
        let r2 = range * range;
        let ok = |x: f32, z: f32| {
            dist_sq(sq.x, sq.z, x, z) <= r2
                && !self.line_blocked_by_smoke(sq.x, sq.z, x, z)
                && !self.hedgerow_blocks_direct_fire(sq, x, z)
                && self.is_point_visible_to_team(sq.team, x, z)
        };
        self.buildings
            .iter()
            .any(|b| b.team != sq.team && b.hp > 0.0 && ok(b.x, b.z))
            || self.field_defenses.iter().any(|d| {
                !d.destroyed
                    && d.team != sq.team
                    && d.build_progress >= 0.999
                    && !d.kind.is_mine()
                    // Milestone 47: neutral sandbags, wire and tank traps are no target.
                    && !crate::m47::is_neutral_defense(d, d.kind == FieldDefenseKind::SlitTrench)
                    && ok(d.x, d.z)
            })
            || self
                .nearest_enemy_base_module(sq.team, sq.x, sq.z, range)
                .is_some_and(|(_, _, mx, mz)| ok(mx, mz))
    }
}

impl SimWorld {
    /// Record a breach on house `id` from a hit of `amount` landing at `(x, z)`: indirect
    /// fire (mortars, howitzers, rockets) opens the roof, anything else the wall facing the
    /// blast. A face opens on a heavy single hit or once the house is badly damaged.
    pub(crate) fn note_house_breach(
        &mut self,
        id: u32,
        x: f32,
        z: f32,
        amount: f32,
        source: Option<&DamageSource>,
    ) {
        let indirect = source.is_some_and(|s| {
            s.is_mortar || matches!(s.role, SquadRole::Mortar | SquadRole::RocketArtillery)
        });
        // A blast centred on the house: the wall toward the firer.
        let from = source
            .and_then(|s| s.squad_id)
            .and_then(|id| self.squads.get(&id))
            .map(|s| (s.x, s.z));
        let Some(b) = self.world_buildings.iter_mut().find(|b| b.id == id) else {
            return;
        };
        if b.destroyed || b.max_hp <= 0.0 {
            return;
        }
        let heavy_hit = amount >= b.max_hp * BREACH_HIT_FRACTION;
        let worn = b.hp - amount <= b.max_hp * BREACH_HP_FRACTION;
        if !(heavy_hit || worn) {
            return;
        }
        let face = if indirect {
            BREACH_ROOF
        } else {
            let (fx, fz) = if dist_sq(x, z, b.x, b.z) > 1.0 {
                (x, z)
            } else {
                from.unwrap_or((x, z + 1.0))
            };
            b.face_toward(fx, fz)
        };
        b.breached_faces |= face;
    }

    /// A vehicle crushing into house `id` from `(x, z)` caves in the wall it hit.
    pub fn breach_house_wall(&mut self, id: u32, from_x: f32, from_z: f32) {
        if let Some(b) = self
            .world_buildings
            .iter_mut()
            .find(|b| b.id == id && !b.destroyed)
        {
            b.breached_faces |= b.face_toward(from_x, from_z);
        }
    }

    /// Garrison firing capacity of house `id` ([`WorldBuilding::garrison_fire_mult`]).
    pub fn house_fire_mult(&self, id: Option<u32>) -> f32 {
        id.and_then(|id| self.world_buildings.iter().find(|b| b.id == id))
            .map_or(1.0, WorldBuilding::garrison_fire_mult)
    }

    /// Damage a garrison takes in house `id` ([`WorldBuilding::garrison_cover_mult`]).
    pub fn house_cover_mult(&self, id: Option<u32>) -> f32 {
        id.and_then(|id| self.world_buildings.iter().find(|b| b.id == id))
            .map_or(1.0, WorldBuilding::garrison_cover_mult)
    }

    /// Whether the rubble of a collapsed house lies across the line `(x0, z0)`-`(x1, z1)`:
    /// it stops direct fire (indirect fire arcs over). Rubble the shooter or the target
    /// stands in does not count.
    pub fn rubble_blocks_direct_fire(&self, x0: f32, z0: f32, x1: f32, z1: f32) -> bool {
        self.world_buildings.iter().any(|b| {
            if !b.destroyed
                || b.footprint_contains(x0, z0, 0.5)
                || b.footprint_contains(x1, z1, 0.5)
            {
                return false;
            }
            segment_crosses_footprint(b, x0, z0, x1, z1)
        })
    }
}

/// Whether the segment passes through house `b`'s footprint rectangle (sampled every 0.5 m).
fn segment_crosses_footprint(b: &WorldBuilding, x0: f32, z0: f32, x1: f32, z1: f32) -> bool {
    let (hw, hd) = b.footprint_half_extents();
    let reach = (hw * hw + hd * hd).sqrt();
    // Quick reject: the segment's closest approach to the centre.
    let (dx, dz) = (x1 - x0, z1 - z0);
    let len2 = dx * dx + dz * dz;
    let t = if len2 > 1e-6 {
        (((b.x - x0) * dx + (b.z - z0) * dz) / len2).clamp(0.0, 1.0)
    } else {
        0.0
    };
    if dist_sq(x0 + dx * t, z0 + dz * t, b.x, b.z) > reach * reach {
        return false;
    }
    let steps = (len2.sqrt() / 0.5).ceil().max(1.0) as u32;
    (0..=steps).any(|i| {
        let f = i as f32 / steps as f32;
        b.footprint_contains(x0 + dx * f, z0 + dz * f, 0.0)
    })
}

// ------------------------------------------------------------------ attack ground

/// How far beyond its range a squad still fires at the ground (m): it stops at the edge.
pub(crate) const ATTACK_GROUND_RANGE_SLACK_M: f32 = 1.0;

/// How near the aim point a squad must be for Attack Ground (m): the range of the weapon it
/// fires with, veterancy included for its own gun.
pub fn attack_ground_range(sq: &Squad) -> f32 {
    let far = attack_ground_weapon(sq).range_far;
    if far == sq.weapon.range_far {
        sq.vet_weapon_range_far()
    } else {
        far
    }
}

/// Weapon an attack-ground shot uses: a hand-held AT slot weapon when the squad carries
/// one (its rifles do not shoot the ground), else the primary weapon.
pub(crate) fn attack_ground_weapon(sq: &Squad) -> WeaponStats {
    if !sq.role.is_vehicle()
        && sq.weapon.pen_near < 60.0
        && let Some(sw) = sq
            .slot_weapons
            .iter()
            .find(|w| w.weapon.pen_near >= 60.0 && w.carriers > 0)
    {
        return sw.weapon.clone();
    }
    sq.weapon.clone()
}

impl SimWorld {
    /// One Attack Ground shot of `attacker` at `(x, z)` (Milestone 26). Only squads that
    /// pass [`squad_can_attack_ground`] fire. A vehicle on the aim point takes a direct hit
    /// on a 65-80 % roll with the normal penetration roll (smoke and fog do not matter: the
    /// gun fires at the ground). Base buildings, field defenses and houses on the aim point
    /// take the full shell. Only explosive weapons blast, crater and flash; flamethrowers
    /// leave a short fire patch.
    pub(crate) fn m26_fire_attack_ground(&mut self, attacker: &Squad, x: f32, z: f32) {
        let aid = attacker.id;
        if !squad_can_attack_ground(attacker) {
            if let Some(sq) = self.squads.get_mut(&aid) {
                sq.order = OrderKind::None;
                sq.desired_facing = None;
            }
            return;
        }
        // BUG-631 (M86): the gun reaches no farther here than anywhere else. The squad walks
        // into range first (`prepare_special_orders`).
        if dist_sq(attacker.x, attacker.z, x, z).sqrt()
            > attack_ground_weapon(attacker).range_far + ATTACK_GROUND_RANGE_SLACK_M
        {
            return;
        }
        // BUG-631 (M86): and its shell bursts on the first hedgerow in its way, which opens it
        // after a few, instead of flying through it.
        let (x, z) = if !squad_fires_flame(attacker) && attack_ground_is_explosive(attacker) {
            self.hedgerow_burst(attacker, x, z).unwrap_or((x, z))
        } else {
            (x, z)
        };
        let yaw = (x - attacker.x).atan2(z - attacker.z);
        // Vehicles lay the gun first (turret traverse, casemate pivot); nothing snaps.
        if attacker.role.is_vehicle() {
            let aimed = self
                .squads
                .get_mut(&aid)
                .is_some_and(|sq| aim_vehicle_gun(sq, yaw));
            if !aimed {
                return;
            }
        } else if let Some(sq) = self.squads.get_mut(&aid) {
            sq.facing_yaw = yaw;
            sq.turret_yaw = yaw;
        }
        let weapon = attack_ground_weapon(attacker);
        let flame = squad_fires_flame(attacker);
        let explosive = !flame && attack_ground_is_explosive(attacker);
        let shot_dist = dist_sq(attacker.x, attacker.z, x, z).sqrt();
        // Milestone 47: a mortar's ground barrage keeps the full retail shell cycle.
        let reload = if weapon.is_mortar {
            let v = attacker.vet_mods();
            weapon
                .mortar_shot_cycle_secs(shot_dist, v.cooldown_mult, v.reload_mult)
                .max(2.5)
        } else {
            weapon
                .effective_shot_cycle_secs(shot_dist, false, 1.0)
                .max(weapon.effective_reload_secs(shot_dist, 1.0))
                .max(0.8)
        };
        let team = attacker.team;
        let source = DamageSource::from_squad(attacker);
        if let Some(sq) = self.squads.get_mut(&aid) {
            sq.shot_cooldown = reload;
            sq.last_combat_tick = Some(self.tick);
            sq.firing_reveal_ticks = FIRING_REVEAL_TICKS;
        }
        let dmg = if weapon.is_cannon || weapon.is_mortar || weapon.pen_near >= 60.0 {
            weapon.damage
        } else {
            weapon.damage * attacker.models.max(1) as f32 * 0.65
        };
        let radius = if flame {
            3.0
        } else if weapon.aoe_radius > 0.0 {
            weapon
                .aoe_radius
                .max(if weapon.is_mortar || weapon.aoe_radius >= 1.0 {
                    4.5
                } else {
                    2.0
                })
        } else {
            2.0
        };

        // A vehicle on the aim point: a direct hit with the normal penetration roll.
        let pen = weapon.interp_penetration(shot_dist.min(weapon.range_far.max(1.0)));
        let direct = self
            .squads
            .values()
            .filter(|s| {
                s.team != team && s.models > 0 && s.role.is_vehicle() && s.boarded_in.is_none()
            })
            .map(|s| (s.id, dist_sq(s.x, s.z, x, z)))
            .filter(|&(id, d2)| {
                let reach =
                    self.squads[&id].target_size.sqrt().max(1.5) + ATTACK_GROUND_VEHICLE_REACH_M;
                d2 <= reach * reach
            })
            .min_by(|a, b| a.1.total_cmp(&b.1).then(a.0.cmp(&b.0)))
            .map(|(id, _)| id);
        let mut hit_vehicle = None;
        if let Some(vid) = direct.filter(|_| !flame) {
            let range = weapon.range_far.max(1.0);
            let chance = (ATTACK_GROUND_VEHICLE_HIT_MAX
                - (shot_dist / range).clamp(0.0, 1.0)
                    * (ATTACK_GROUND_VEHICLE_HIT_MAX - ATTACK_GROUND_VEHICLE_HIT_MIN))
                .clamp(ATTACK_GROUND_VEHICLE_HIT_MIN, ATTACK_GROUND_VEHICLE_HIT_MAX);
            if self.next_rand_f32() <= chance {
                let v = &self.squads[&vid];
                let rear = is_rear_armor_hit(attacker.x, attacker.z, v.x, v.z, v.facing_yaw);
                let armor = if rear { v.armor_rear } else { v.armor_front };
                let (vx, vz) = (v.x, v.z);
                let ratio = penetration_ratio(pen, armor);
                let penetrated = shot_penetrates(self.next_rand_f32(), ratio);
                let applied = if penetrated {
                    weapon.damage
                } else {
                    deflection_chip_damage(weapon.damage, weapon.deflection_damage_multiplier)
                };
                if applied > 0.0 && self.hurt_and_record(vid, applied, &source) {
                    self.cleanup_dead_squads(vec![vid]);
                }
                self.note_under_attack(vid);
                self.push_ticker(
                    vx,
                    vz,
                    if penetrated {
                        "DIRECT HIT!"
                    } else {
                        "DEFLECTED!"
                    },
                    if penetrated {
                        TickerKind::Penetration
                    } else {
                        TickerKind::Bounce
                    },
                );
                self.last_shots.push(ShotEvent {
                    from: (attacker.x, attacker.z),
                    to: (vx, vz),
                    team,
                    is_cannon: weapon.is_cannon,
                    hit: true,
                    penetrated,
                    is_sniper: false,
                    sniper_kill: false,
                    weapon_stem: crate::m36::WeaponStem::EMPTY,
                });
                hit_vehicle = Some(vid);
            }
        }
        if hit_vehicle.is_none() {
            self.last_shots.push(ShotEvent {
                from: (attacker.x, attacker.z),
                to: (x, z),
                team,
                is_cannon: weapon.is_cannon && explosive,
                hit: false,
                penetrated: false,
                is_sniper: false,
                sniper_kill: false,
                weapon_stem: crate::m36::WeaponStem::EMPTY,
            });
        }

        // A mine on the aim point goes whatever hits it.
        let mines: Vec<u32> = self
            .field_defenses
            .iter()
            .filter(|d| {
                !d.destroyed
                    && d.team != team
                    && d.kind.is_mine()
                    && dist_sq(d.x, d.z, x, z) <= (radius.min(2.0) + 1.5).powi(2)
            })
            .map(|d| d.id)
            .collect();
        for id in mines {
            self.damage_field_defense(id, dmg);
        }
        // Structures at the aim point take the shell's blast against their own armor, or the
        // flamethrower's and machine gun's burst (Milestone 70, BUG-288).
        if explosive {
            self.note_blast_shell(&weapon);
            self.blast_structures(
                x,
                z,
                weapon.aoe_radius.max(0.5),
                weapon.damage,
                &weapon.aoe,
                Some(&source),
            );
        } else {
            let mut gunner = attacker.clone();
            gunner.weapon = weapon.clone();
            let at = |tx: f32, tz: f32, r: f32| dist_sq(tx, tz, x, z) <= (r + 2.0).powi(2);
            let buildings: Vec<BuildingId> = self
                .buildings
                .iter()
                .filter(|b| {
                    b.team != team && b.hp > 0.0 && at(b.x, b.z, building_obstacle_radius(b.kind))
                })
                .map(|b| b.id)
                .collect();
            for id in buildings {
                if let Some(t) = self.building_target(id) {
                    let dealt = self.structure_volley(&gunner, false, &t, shot_dist).damage;
                    self.apply_building_damage(&[(id, dealt)]);
                }
            }
            let defenses: Vec<u32> = self
                .field_defenses
                .iter()
                .filter(|d| {
                    !d.destroyed && d.team != team && !d.kind.is_mine() && at(d.x, d.z, 1.5)
                })
                .map(|d| d.id)
                .collect();
            for id in defenses {
                if let Some(t) = self.defense_target(id) {
                    let dealt = self.structure_volley(&gunner, false, &t, shot_dist).damage;
                    self.damage_field_defense(id, dealt);
                }
            }
        }
        // Map houses: the shell on their panels, or the flame on the wall (BUG-301).
        if explosive {
            self.note_blast_shell(&weapon);
            let shell = self.m70.blast_shell.take();
            self.blast_houses(
                x,
                z,
                weapon.aoe_radius,
                weapon.damage,
                &weapon.aoe,
                shell,
                Some(&source),
            );
        } else if flame
            && let Some(hid) = self
                .world_buildings
                .iter()
                .find(|b| !b.destroyed && b.footprint_contains(x, z, 1.0))
                .map(|b| b.id)
        {
            let burnt = self.flame_on_house(hid, dmg);
            self.note_house_breach(hid, attacker.x, attacker.z, burnt, Some(&source));
            self.apply_world_structure_damage(hid, burnt, Some(&source));
        }

        if flame {
            let ttl = (MOLOTOV_FIRE_TICKS / 2).max(8);
            self.spawn_fire_zone(x, z, radius, team, ttl, MOLOTOV_FIRE_DPS, &source);
            return;
        }
        if !explosive {
            return;
        }
        // Splash on everything else near the impact (the hit vehicle already took its shell).
        let ids: Vec<(SquadId, f32)> = self
            .squads
            .values()
            .filter(|s| {
                s.team != team
                    && s.models > 0
                    && Some(s.id) != hit_vehicle
                    && s.boarded_in.is_none()
            })
            .filter(|s| dist_sq(s.x, s.z, x, z) <= radius * radius)
            .map(|s| {
                let scale = if s.role.is_vehicle() {
                    0.25
                } else {
                    1.0
                };
                (s.id, dmg * scale)
            })
            .collect();
        let mut dead = Vec::new();
        for (id, applied) in ids {
            if self.hurt_and_record(id, applied, &source) {
                dead.push(id);
            }
        }
        self.cleanup_dead_squads(dead);
        self.blast_attendants(x, z, radius, dmg, Some(team));
        // Shells chip hedgerows and walls open and crack winter ice; big ones crater.
        self.terrain_blast(
            x,
            z,
            radius,
            dmg,
            TerrainBlastKind::Explosive,
            Some(&source),
        );
        if radius >= 2.2 {
            self.spawn_crater(x, z, radius);
        }
        let boom = ExplosionEvent {
            x,
            z,
            radius,
            remaining_secs: 0.5,
        };
        self.explosions.push(boom);
        self.last_explosions.push(boom);
    }
}

// ------------------------------------------------------------------ sight

/// Retail buff of a sight / aim ability by stem (Milestone 26), when it has one:
/// Tracking, Take Aim! and the Vickers' Take Aim.
pub(crate) fn retail_aim_buff(stem: &str) -> Option<KitBuffProfile> {
    let n = KitBuffProfile::NEUTRAL;
    let key = stem.to_ascii_lowercase();
    if key.contains("tracking") && !key.contains("p47") {
        Some(KitBuffProfile {
            vision_mult: TRACKING_SIGHT_MULT,
            ..n
        })
    } else if key.contains("vickers_take_aim") {
        Some(KitBuffProfile {
            accuracy: 1.15,
            cooldown: 0.5,
            range_add: VICKERS_TAKE_AIM_RANGE_ADD_M,
            ..n
        })
    } else if key.contains("take_aim") {
        Some(KitBuffProfile {
            vision_mult: TAKE_AIM_SIGHT_MULT,
            range_add: TAKE_AIM_RANGE_ADD_M,
            ..n
        })
    } else {
        None
    }
}

impl SimWorld {
    /// SU-85 Focused Sight cone while it is on: `(facing yaw, half angle, range)` (rad, m).
    /// Outside the cone the vehicle sees only [`FOCUSED_SIGHT_INNER_RADIUS_M`] around it.
    pub fn squad_focused_sight_cone(&self, sq: &Squad) -> Option<(f32, f32, f32)> {
        self.m26.focused_sight.contains(&sq.id).then_some((
            sq.facing_yaw,
            FOCUSED_SIGHT_HALF_ANGLE_RAD,
            sq.vision_radius,
        ))
    }

    /// Whether squad `s` sees the ground at `(x, z)` by distance and Focused Sight cone
    /// (line-of-sight blockers are the caller's).
    pub fn squad_sight_reaches(&self, s: &Squad, x: f32, z: f32) -> bool {
        let d2 = dist_sq(s.x, s.z, x, z);
        if d2 <= self.effective_sight_radius(s).powi(2) {
            return true;
        }
        self.squad_focused_sight_cone(s)
            .is_some_and(|(yaw, half, range)| {
                d2 <= range * range && wrap_angle((x - s.x).atan2(z - s.z) - yaw).abs() <= half
            })
    }

    /// Turn Focused Sight on: speed x0.5, sight +30 m in a ±12° cone, 5 m elsewhere.
    pub(crate) fn start_focused_sight(&mut self, squad_id: SquadId) {
        self.m26.focused_sight.insert(squad_id);
    }

    pub(crate) fn stop_focused_sight(&mut self, squad_id: SquadId) {
        self.m26.focused_sight.remove(&squad_id);
    }
}

// ------------------------------------------------------------------ KV-8

/// Display name of the KV-8's flamethrower ([`kv8_flamethrower_weapon`]).
pub const KV8_FLAME_WEAPON_NAME: &str = "ATO-41 Flamethrower";
/// Display name of the KV-8's 45 mm gun ([`kv8_45mm_weapon`]).
pub const KV8_GUN_WEAPON_NAME: &str = "45 mm Main Gun";

/// Whether `sq` is a KV-8.
pub fn is_kv8(sq: &Squad) -> bool {
    let key = format!("{} {}", sq.retail_squad, sq.display_name).to_ascii_lowercase();
    sq.role.is_vehicle() && (key.contains("kv-8") || key.contains("kv_8") || key.contains("kv8"))
}

/// Retail weapon file of the KV-8's flamethrower.
const KV8_FLAME_STEM: &str = "kv8_ato-41_flamethrower_mp";
/// Retail weapon file of the KV-8's 45 mm gun.
const KV8_GUN_STEM: &str = "kv-8_45mm_mp";

/// A KV-8 gun exactly as its retail file says (the embedded slot weapon table, checked
/// against the installed game), under the name the toggle goes by. Until Milestone 72
/// (BUG-348) both guns were typed in by hand: no weapon stem (no retail sound, structure or
/// cover rows) and a flame that penetrated 1 where retail has 2.5.
fn kv8_gun(stem: &str, name: &str) -> WeaponStats {
    let mut w = crate::stats::retail_slot_weapon(stem).unwrap_or_default();
    w.name = name.into();
    // The table decodes by file; whether a gun fires shells is the mount's to say.
    w.is_cannon = stem == KV8_GUN_STEM;
    w
}

/// Retail `kv8_ato-41_flamethrower_mp`: range 30, damage 10, accuracy 1, `area_effect` 3 m.
pub fn kv8_flamethrower_weapon() -> WeaponStats {
    kv8_gun(KV8_FLAME_STEM, KV8_FLAME_WEAPON_NAME)
}

/// Retail `kv-8_45mm_mp`: range 40, damage 80, penetration 140 / 80 / 60, turret 48°/s.
pub fn kv8_45mm_weapon() -> WeaponStats {
    kv8_gun(KV8_GUN_STEM, KV8_GUN_WEAPON_NAME)
}

impl SimWorld {
    /// KV-8s enter the field with the ATO-41 flamethrower up (retail hardpoint order).
    pub(crate) fn arm_new_kv8s(&mut self) {
        let gun_up = &self.m26.kv8_gun_up;
        for sq in self.squads.values_mut() {
            if is_kv8(sq) && !gun_up.contains(&sq.id) && sq.weapon.name != KV8_FLAME_WEAPON_NAME {
                sq.weapon = kv8_flamethrower_weapon();
                sq.mag_remaining = sq.weapon.mag_size;
            }
        }
    }

    /// Whether KV-8 `squad_id` has its 45 mm gun up (else the flamethrower).
    pub fn kv8_gun_active(&self, squad_id: SquadId) -> bool {
        self.m26.kv8_gun_up.contains(&squad_id)
    }

    /// `kv-8_flame_45mm_toggle_mp`: swap the KV-8 between flamethrower and 45 mm gun.
    pub(crate) fn toggle_kv8_weapon(&mut self, squad_id: SquadId) {
        let Some(sq) = self.squads.get_mut(&squad_id) else {
            return;
        };
        if !is_kv8(sq) {
            return;
        }
        let gun_up = self.m26.kv8_gun_up.contains(&squad_id);
        let next = if gun_up {
            self.m26
                .kv8_stash
                .remove(&squad_id)
                .unwrap_or_else(kv8_flamethrower_weapon)
        } else {
            self.m26
                .kv8_stash
                .remove(&squad_id)
                .unwrap_or_else(kv8_45mm_weapon)
        };
        let prev = std::mem::replace(&mut sq.weapon, next);
        sq.mag_remaining = sq.weapon.mag_size;
        sq.shot_cooldown = sq.shot_cooldown.max(1.0);
        self.m26.kv8_stash.insert(squad_id, prev);
        if gun_up {
            self.m26.kv8_gun_up.remove(&squad_id);
        } else {
            self.m26.kv8_gun_up.insert(squad_id);
        }
    }
}
