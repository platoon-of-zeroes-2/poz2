//! Craters are cover: what digs one, how good it is, from where it covers, who uses it.
use poz2_map::portable_math::PortableMath;
use crate::ai_observed_field::CRATER_SEEN_M;
use crate::vehicles::bulletins_and_crush_tests::{clear_field, field, world};
use crate::*;

const AT: (f32, f32) = (40.0, 10.0);

fn blast(w: &mut SimWorld, name: &str, radius: f32, damage: f32, at: (f32, f32)) {
    let source = DamageSource::labeled(1, name, SquadRole::Mortar, false);
    let profile = stats::AoeProfile::default();
    w.apply_aoe_blast_with(at.0, at.1, radius, damage, 0.0, Some(&source), 0.0, profile);
}

fn field_world() -> SimWorld {
    let mut w = world(Faction::Soviet, Faction::Wehrmacht);
    clear_field(&mut w, &[]);
    w
}

/// The cover of a man in the middle of the crater at `at`, fired at from sixteen sides.
fn cover_all_round(w: &mut SimWorld, at: (f32, f32)) -> Vec<CoverLevel> {
    let id = field(w, 0, "conscript_squad_mp", at.0, at.1);
    let sq = w.squads.get_mut(&id).unwrap();
    sq.slot_offsets = vec![(0.0, 0.0); sq.models as usize];
    let sq = w.squads.remove(&id).unwrap();
    (0..16u8)
        .map(|k| {
            let (s, c) = (f32::from(k) * std::f32::consts::TAU / 16.0).psin_cos();
            w.effective_cover_against(&sq, at.0 + s * 30.0, at.1 + c * 30.0).0
        })
        .collect()
}

#[test]
fn medium_shells_dig_yellow_cover_from_every_side() {
    for (name, radius, damage) in [
        ("GrW 34 Mortar Team", 4.0, 80.0),
        ("M1 81mm Mortar Team", 4.0, 80.0),
        ("HM-38 120mm Mortar Squad", 6.0, 160.0),
        ("RGD-33 Grenade", 4.0, 80.0),
        ("Bundle Grenade", 3.0, 120.0),
        ("Panzer IV Medium Tank", 2.5, 160.0),
        ("ZiS-3 76mm Divisional Field Gun", 0.5, 160.0),
        ("Pack Howitzer", 4.0, 80.0),
        ("leFH 18 105mm Howitzer", 8.0, 160.0),
        ("Katyusha", 5.0, 80.0),
        ("ML-20 152mm Gun-Howitzer", 8.0, 200.0),
        ("ISU-152 Heavy Assault Gun", 5.0, 240.0),
        ("B-4 203mm Howitzer", 12.0, 400.0),
        ("Railway Artillery Support", 10.0, 300.0),
        ("Stuka zu Fuss", 6.0, 160.0),
        ("Sturmtiger", 14.0, 640.0),
        ("Churchill AVRE Petard", 7.0, 320.0),
    ] {
        let mut w = field_world();
        blast(&mut w, name, radius, damage, AT);
        let craters = w.dynamic_craters();
        assert_eq!(craters.len(), 1, "{name}");
        let c = craters[0];
        assert_eq!((c.x, c.z), AT, "{name}");
        assert_eq!(c.cover, CoverLevel::Light, "{name}");
        assert!((2.0..=3.2).contains(&c.radius), "{name}: {} m", c.radius);
        assert!(!c.is_aircraft_wreck);
        assert_eq!(w.cover_at(AT.0, AT.1), CoverLevel::Light, "{name}");
        assert_eq!(w.cover_at(AT.0 + c.radius + 0.1, AT.1), CoverLevel::Open);
        let all = cover_all_round(&mut w, AT);
        assert!(all.iter().all(|&l| l == CoverLevel::Light), "{name}: {all:?}");
    }
}

#[test]
fn heavy_shells_dig_green_cover_from_every_side() {
    for (name, radius, damage) in [
        ("Heavy Bombing Run", 9.0, 200.0),
        ("IL-2 Precision Bombing Strike", 8.0, 320.0),
        ("Stuka Dive Bomb (500kg)", 9.0, 320.0),
        ("Demolition Charge", 8.0, 200.0),
    ] {
        let mut w = field_world();
        blast(&mut w, name, radius, damage, AT);
        let craters = w.dynamic_craters();
        assert_eq!(craters.len(), 1, "{name}");
        assert_eq!(craters[0].cover, CoverLevel::Heavy, "{name}");
        let r = craters[0].radius;
        assert!((3.5..=5.5).contains(&r), "{name}: {r} m");
        assert_eq!(w.cover_at(AT.0 + r - 0.1, AT.1), CoverLevel::Heavy, "{name}");
        let all = cover_all_round(&mut w, AT);
        assert!(all.iter().all(|&l| l == CoverLevel::Heavy), "{name}: {all:?}");
    }
    let mut w = field_world();
    w.add_demolition_crater(AT.0, AT.1);
    let all = cover_all_round(&mut w, AT);
    assert!(all.iter().all(|&l| l == CoverLevel::Heavy), "{all:?}");
}

#[test]
fn a_plane_shot_down_leaves_green_cover_marked_as_its_wreck() {
    let mut w = field_world();
    w.step();
    let plane = w.launch_smoke_run(0, (30.0, 10.0), (50.0, 10.0), "Smoke Bombs".into());
    w.step();
    let site = w.shoot_down_aircraft(plane).expect("shot down");
    let craters = w.dynamic_craters();
    let pit = craters.iter().find(|c| Some(c.id) == site.crater_id);
    let pit = *pit.expect("a pit");
    assert!(pit.is_aircraft_wreck);
    assert_eq!(u64::from(pit.created_tick), w.tick);
    assert!((3.5..=5.5).contains(&pit.radius));
    let all = cover_all_round(&mut w, (pit.x, pit.z));
    assert!(all.iter().all(|&l| l == CoverLevel::Heavy), "{all:?}");
    // A shell into the wreck changes nothing about it.
    blast(&mut w, "GrW 34 Mortar Team", 4.0, 80.0, (pit.x, pit.z));
    assert_eq!(w.dynamic_craters(), craters);
}

#[test]
fn bullets_autocannons_fire_and_smoke_dig_nothing() {
    let mut w = field_world();
    for (name, radius, damage) in [
        ("Panzer II Ausf. L 'Luchs' Light Tank", 1.0, 16.0),
        ("SdKfz 222 Scout Car", 1.0, 20.0),
        ("Bofors 40mm", 1.5, 40.0),
        ("IL-2 Sturmovik Strafing Run", 4.0, 17.0),
        ("Volksgrenadiers (StG44)", 4.0, 10.0),
        ("Smoke Grenade", 6.0, 0.0),
    ] {
        blast(&mut w, name, radius, damage, AT);
        assert!(w.craters.is_empty(), "{name}");
    }
}

/// Green cover stays green, whatever lands on it, and a heavy shell turns a yellow crater
/// green.
#[test]
fn craters_only_ever_better_the_cover() {
    let mut w = field_world();
    let cells = w.stamp_heavy_cover(AT.0, AT.1, 2.8);
    assert!(!cells.is_empty());
    blast(&mut w, "GrW 34 Mortar Team", 4.0, 80.0, AT);
    assert_eq!(w.cover_at(AT.0, AT.1), CoverLevel::Heavy, "sandbags");

    let mut w = field_world();
    w.add_demolition_crater(AT.0, AT.1);
    for k in 0..12u8 {
        let k = f32::from(k);
        let at = (AT.0 + (k * 0.9).psin() * k * 0.4, AT.1 + (k * 0.9).pcos() * k * 0.4);
        blast(&mut w, "GrW 34 Mortar Team", 4.0, 80.0, at);
        assert_eq!(w.cover_at(AT.0, AT.1), CoverLevel::Heavy);
        assert_eq!(w.cover_at(AT.0 + 4.9, AT.1), CoverLevel::Heavy, "to its rim");
    }

    let mut w = field_world();
    blast(&mut w, "GrW 34 Mortar Team", 4.0, 80.0, AT);
    let light = w.dynamic_craters()[0];
    blast(&mut w, "Heavy Bombing Run", 9.0, 200.0, (AT.0 + 0.4, AT.1));
    let now = w.dynamic_craters();
    assert_eq!(now.len(), 1, "one crater, deeper: {now:?}");
    assert_eq!(now[0].cover, CoverLevel::Heavy);
    assert!(now[0].id != light.id && now[0].radius > light.radius);
}

#[test]
fn no_crater_in_ice_water_or_a_house() {
    for damage in [0.0, 80.0, 900.0] {
        let mut w = field_world();
        let mut grid = w.blank_ice_grid();
        grid.freeze_rect(AT.0 - 20.0, AT.1 - 20.0, AT.0 + 20.0, AT.1 + 20.0);
        w.set_ice_grid(Some(grid));
        if damage > 0.0 {
            w.damage_ice_near(AT.0, AT.1, 12.0, damage, None);
        }
        blast(&mut w, "GrW 34 Mortar Team", 4.0, 80.0, AT);
        blast(&mut w, "B-4 203mm Howitzer", 12.0, 400.0, AT);
        w.add_demolition_crater(AT.0, AT.1);
        assert!(w.craters.is_empty(), "ice hit for {damage}");
        blast(&mut w, "GrW 34 Mortar Team", 4.0, 80.0, (AT.0 - 40.0, AT.1));
        assert_eq!(w.craters.len(), 1, "but ashore");
    }

    // A ford, and the deep river behind it.
    let mut w = crate::movement::water_and_snares_tests::ford_world();
    for at in [(0.0, -50.0), (0.0, -90.0)] {
        blast(&mut w, "B-4 203mm Howitzer", 12.0, 400.0, at);
        assert!(w.craters.is_empty(), "in the water at {at:?}");
    }

    let mut w = field_world();
    w.nav.set_obstacle_disc(AT.0, AT.1, 6.0, true);
    blast(&mut w, "B-4 203mm Howitzer", 12.0, 400.0, AT);
    assert!(w.craters.is_empty(), "on closed ground");
}

/// The cap drops the oldest yellow craters first and never grows.
#[test]
fn the_oldest_yellow_craters_go_first() {
    let mut w = field_world();
    w.add_demolition_crater(-100.0, -100.0);
    for i in 0..MAX_CRATERS + 20 {
        let (x, z) = ((i % 60) as f32 * 2.0 - 60.0, (i / 60) as f32 * 2.0 - 60.0);
        w.dig_crater(x, z, 2.0, 0.25, false);
    }
    assert_eq!(w.craters.len(), MAX_CRATERS);
    let craters = w.dynamic_craters();
    assert_eq!(craters[0].cover, CoverLevel::Heavy, "the old pit stays");
    let ids: Vec<u32> = craters.iter().map(|c| c.id).collect();
    assert!(ids.is_sorted(), "oldest first");
    assert_eq!(w.crater_records.len(), MAX_CRATERS, "nothing is kept of the others");
}

/// Two matches shelled alike are alike, and so is one saved and loaded in between.
#[test]
fn craters_replay_and_survive_a_snapshot() {
    let shell = |w: &mut SimWorld, n: u8| {
        let k = f32::from(n);
        let at = (AT.0 + (k * 2.1).psin() * 14.0, AT.1 + (k * 1.7).pcos() * 14.0);
        let (name, radius, damage) = if n.is_multiple_of(5) {
            ("ML-20 152mm Gun-Howitzer", 8.0, 200.0)
        } else {
            ("GrW 34 Mortar Team", 4.0, 80.0)
        };
        blast(w, name, radius, damage, at);
        w.step();
    };
    let start = || {
        let mut w = field_world();
        field(&mut w, 0, "conscript_squad_mp", AT.0, AT.1 - 30.0);
        w
    };
    let (mut a, mut b) = (start(), start());
    for k in 0..20 {
        shell(&mut a, k);
        shell(&mut b, k);
        assert_eq!(a.state_hash(), b.state_hash());
    }
    let saved = a.snapshot_bytes().expect("saved");
    let mut c = SimWorld::from_snapshot_bytes(&saved).expect("loaded");
    assert_eq!(a.dynamic_craters(), c.dynamic_craters());
    assert_eq!(a.state_hash(), c.state_hash());
    for k in 20..40 {
        shell(&mut a, k);
        shell(&mut c, k);
        assert_eq!(a.state_hash(), c.state_hash());
    }
    // The hash knows a crater from none.
    let before = b.state_hash();
    b.add_demolition_crater(AT.0 - 40.0, AT.1);
    assert_ne!(b.state_hash(), before);
}

/// A squad sent into a crater on bare ground arranges itself in it and has its cover.
#[test]
fn a_squad_sent_into_a_crater_kneels_inside_it() {
    for (name, radius, damage, cover) in [
        ("GrW 34 Mortar Team", 4.0, 80.0, CoverLevel::Light),
        ("B-4 203mm Howitzer", 12.0, 400.0, CoverLevel::Light),
        ("Stuka Dive Bomb", 12.0, 400.0, CoverLevel::Heavy),
    ] {
        let mut w = field_world();
        blast(&mut w, name, radius, damage, AT);
        let id = field(&mut w, 0, "conscript_squad_mp", AT.0, AT.1 - 15.0);
        let order = SimCommand::Move {
            squad_id: id,
            x: AT.0,
            z: AT.1,
            facing: None,
        };
        w.apply_commands(0, &[order]);
        for _ in 0..12 * SIM_TICK_HZ {
            w.step();
        }
        let c = w.dynamic_craters()[0];
        let sq = &w.squads[&id];
        let men = sq.slot_offsets.iter().take(sq.models as usize);
        let men: Vec<(f32, f32)> = men.map(|o| (sq.x + o.0, sq.z + o.1)).collect();
        for m in &men {
            let off = (m.0 - c.x).phypot(m.1 - c.z);
            assert!(off <= c.radius + 0.05, "{name}: a man {off:.1} m out: {men:?}");
        }
        assert_eq!(sq.cover, cover, "{name}");
    }
}

/// The AI knows the craters round its squads, no others, and picks one where the ground is
/// bare.
#[test]
fn the_ai_takes_cover_in_craters() {
    let mut w = field_world();
    let id = field(&mut w, 1, "grenadier_squad_mp", AT.0, AT.1);
    blast(&mut w, "GrW 34 Mortar Team", 4.0, 80.0, (AT.0 + 8.0, AT.1));
    blast(&mut w, "Stuka Dive Bomb", 12.0, 400.0, (AT.0 - 10.0, AT.1));
    blast(&mut w, "Stuka Dive Bomb", 12.0, 400.0, (AT.0 - 10.0, AT.1 + CRATER_SEEN_M + 5.0));
    let seen = w.observe(1).m60.craters;
    assert_eq!(seen.len(), 2, "{seen:?}");
    let mut ai = TacticalAiController::new("OST", 0.85);
    let spot = |ai: &TacticalAiController, reach| ai.best_cover(AT.0, AT.1, reach, None, None, &[]);
    assert_eq!(spot(&ai, 14.0), None, "bare ground");
    ai.decide(&w.observe(1));
    let (x, z, level) = spot(&ai, 14.0).expect("a crater");
    assert_eq!(level, 2, "the green one, though it is farther off");
    assert!(dist_sq(x, z, AT.0 - 10.0, AT.1) < 4.5 * 4.5);
    assert_eq!(spot(&ai, 8.5).map(|s| s.2), Some(1), "the yellow one at hand");
    assert!(w.squads.contains_key(&id));
}

/// Half in, half beside the strip of a sandbag wall: the better of the two everywhere.
#[test]
fn a_crater_beside_a_wall_takes_nothing_from_it() {
    let mut w = field_world();
    let strip = w.stamp_heavy_cover_strip(AT.0, AT.1, 0.0, 2.46, 1.8);
    assert!(!strip.is_empty());
    let around: Vec<(f32, f32)> = (-8..=8)
        .flat_map(|i| (-8..=8).map(move |k| (AT.0 + i as f32 * 0.5, AT.1 + k as f32 * 0.5)))
        .collect();
    let before: Vec<u8> = around.iter().map(|p| cover_rank(w.cover_at(p.0, p.1))).collect();
    w.add_crater(AT.0, AT.1 + 2.0, 2.6, 0.4, false);
    for (p, was) in around.iter().zip(before) {
        assert!(cover_rank(w.cover_at(p.0, p.1)) >= was, "worse at {p:?}");
    }
}

/// A Kübelwagen hides behind standing cover. The hole of a shell that just missed it is none,
/// or a gun would lose the car it fires at.
#[test]
fn a_shell_hole_does_not_hide_a_car() {
    let mut w = field_world();
    let car = field(&mut w, 1, "kubelwagen_squad_mp", AT.0, AT.1);
    let parked = |w: &mut SimWorld| {
        let sq = w.squads.get_mut(&car).unwrap();
        (sq.vehicle_camo, sq.stealth_reveal_ticks) = (true, 0);
        w.step_vehicle_camo();
        w.squads[&car].stealthed
    };
    blast(&mut w, "ZiS-3 76mm Divisional Field Gun", 0.5, 160.0, (AT.0 + 0.8, AT.1));
    assert_eq!(w.cover_at(AT.0, AT.1), CoverLevel::Light);
    assert!(!parked(&mut w), "hidden by a shell hole");
    w.stamp_heavy_cover_strip(AT.0, AT.1, 0.0, 2.46, 1.8);
    assert!(parked(&mut w), "a wall hides it");
}

/// #136: a barrage on one spot digs a hole, never a pit with walls of dirt around it.
#[test]
fn ten_bombs_in_one_spot_dig_no_pit() {
    let mut w = field_world();
    for i in 0..10 {
        let a = i as f32 * std::f32::consts::TAU / 10.0;
        let at = (AT.0 + a.pcos() * 2.0, AT.1 + a.psin() * 2.0);
        blast(&mut w, "Stuka Dive Bomb", 12.0, 400.0, at);
    }
    assert!(w.craters.len() > 5, "{} craters", w.craters.len());
    let one = indirect::craters::HEAVY_CRATER_DEPTH_M;
    let middle = w.crater_depth_offset_at(AT.0, AT.1);
    assert!(middle < -one, "deeper than one bomb digs: {middle}");
    for i in -40..=40 {
        for k in -40..=40 {
            let o = w.crater_depth_offset_at(AT.0 + i as f32 * 0.25, AT.1 + k as f32 * 0.25);
            assert!((-0.9..=0.3).contains(&o), "{o} at {i}, {k}");
        }
    }
}

/// #136: the pedestal of a capture point keeps its ground.
#[test]
fn a_bomb_on_a_victory_point_leaves_its_pedestal_level() {
    let mut w = field_world();
    let point = CapturePoint {
        id: 77,
        kind: PointKind::Victory,
        x: AT.0,
        z: AT.1,
        sector_id: 0,
        owner_team: None,
        capture_progress: 0.0,
        capturing_team: None,
        contested: false,
    };
    w.dig_crater(AT.0 + 2.5, AT.1, 5.0, 0.51, true);
    let open = w.crater_depth_offset_at(AT.0 + 1.0, AT.1);
    assert!(open < -0.3, "bare ground sinks there: {open}");
    let beside = w.crater_depth_offset_at(AT.0 + 4.0, AT.1);
    w.points.push(point);
    let radius = indirect::craters::pedestal_radius_m(PointKind::Victory);
    for k in 0..16 {
        let (s, c) = (k as f32 * std::f32::consts::TAU / 16.0).psin_cos();
        for r in [0.0, radius * 0.5, radius * 0.99] {
            assert_eq!(w.crater_depth_offset_at(AT.0 + s * r, AT.1 + c * r), 0.0);
        }
    }
    let eased = w.crater_depth_offset_at(AT.0 + radius + 0.7, AT.1);
    assert!(eased < 0.0 && eased > beside, "no step at the edge: {eased}");
    assert_eq!(w.crater_depth_offset_at(AT.0 + 4.0, AT.1), beside, "a bowl past it");
}

/// Levels a deform map's lowest red texel lies under its neutral 128: an uncompressed TGA.
fn deform_levels(vfs: &poz2_vfs::Vfs, name: &str) -> f32 {
    let tga = vfs
        .read(&format!("data/simulation/deformdata/{name}.tga"))
        .unwrap_or_else(|e| panic!("{name}: {e}"));
    assert_eq!(tga[2], 2, "{name}: an uncompressed true-colour TGA");
    let size = |i: usize| usize::from(u16::from_le_bytes([tga[i], tga[i + 1]]));
    let texel = usize::from(tga[16] / 8);
    let first = 18 + usize::from(tga[0]);
    let lowest = tga[first..first + size(12) * size(14) * texel]
        .chunks_exact(texel)
        .map(|bgr| bgr[2])
        .min();
    128.0 - f32::from(lowest.expect("texels"))
}

/// The depths the sim digs by class, against `terrain_hit/deformation` of the blueprints they
/// stand for.
#[test]
fn live_crater_depths_match_the_retail_deform_maps() {
    use crate::commanders::anti_aircraft::PLANE_CRASH_PIT_DEPTH_M;
    use crate::indirect::craters::*;
    let Some(lv) = crate::combat::veterancy_and_ballistics_tests::live() else {
        return;
    };
    let depth = |blueprint: &str| {
        let bytes = lv.vfs.read(&format!("attrib/ebps/{blueprint}.rgd"));
        let bytes = bytes.unwrap_or_else(|e| panic!("{blueprint}: {e}"));
        let root = poz2_rgd::RgdFile::parse(&bytes).expect("an RGD file").root;
        let dig = |field: &str| {
            root.get_path(&["explosion_ext", "terrain_hit", "deformation", field])
                .unwrap_or_else(|| panic!("{blueprint}: no {field}"))
        };
        assert_eq!(dig("limited").as_bool(), Some(true), "{blueprint}");
        let scale = dig("vertical_scale").as_f32().expect("a scale");
        scale * deform_levels(&lv.vfs, dig("deform_decal_file").as_str().expect("a map"))
    };
    let near = |ours: f32, blueprint: &str| {
        let theirs = depth(blueprint);
        assert!((ours - theirs).abs() < 0.01, "{blueprint} digs {theirs}, we {ours}");
    };
    near(HEAVY_CRATER_DEPTH_M, "projectile/stuka_airstrike_bomb");
    near(DEMO_CRATER_DEPTH_M, "props/commando_demo_charge");
    near(DEMO_CRATER_DEPTH_M, "props/demo_charge_usf_assault_engineers");
    near(DEMO_CRATER_DEPTH_M, "props/avre_crew_demo_charge");
    near(
        PLANE_CRASH_PIT_DEPTH_M,
        "races/german/vehicles/stuka_aircraft/stuka_fragementation_bomb_mp",
    );
    near(
        SHELL_CRATER_MIN_DEPTH_M,
        "projectile/aef_m43a1_light_he_81mm_mortar_round_mp",
    );
    let shells = SHELL_CRATER_MIN_DEPTH_M..=SHELL_CRATER_MAX_DEPTH_M;
    for blueprint in [
        "projectile/m7b1_priest_he_105mm_shell_mp",
        "projectile/203mm_b-4_projectile_mp",
        "projectile/offmap_rocket_280mm_mp",
        "projectile/sturmtiger_rw_61_380mm_rocket",
    ] {
        let d = depth(blueprint);
        assert!(shells.contains(&d), "{blueprint} digs {d}");
    }
    // Stacks level off past the deepest single crater, not before it.
    const {
        assert!(CRATER_FLOOR_STACK_KNEE_M > DEMO_CRATER_DEPTH_M);
        assert!(CRATER_FLOOR_STACK_KNEE_M < CRATER_FLOOR_MAX_DEPTH_M);
    }
}

/// A pedestal is as wide as the blueprint's own box.
#[test]
fn live_pedestals_are_as_wide_as_the_points_boxes() {
    use crate::indirect::craters::pedestal_radius_m;
    let Some(lv) = crate::combat::veterancy_and_ballistics_tests::live() else {
        return;
    };
    for (kind, blueprint) in [
        (PointKind::Victory, "victory_point"),
        (PointKind::Fuel, "territory_fuel_point_mp"),
        (PointKind::Munition, "territory_munitions_point_mp"),
        (PointKind::Strategic, "territory_point_mp"),
    ] {
        let path = format!("attrib/ebps/gameplay/{blueprint}.rgd");
        let bytes = lv.vfs.read(&path).unwrap_or_else(|e| panic!("{path}: {e}"));
        let root = poz2_rgd::RgdFile::parse(&bytes).expect("an RGD file").root;
        for axis in ["x", "z"] {
            let half = root
                .get_path(&["entity_blueprint_ext", "simbox", "scale", axis])
                .and_then(poz2_rgd::RgdValue::as_f32)
                .unwrap_or_else(|| panic!("{path}: no simbox"));
            assert!((half - pedestal_radius_m(kind)).abs() < 1e-4, "{path} {axis}: {half}");
        }
    }
}
