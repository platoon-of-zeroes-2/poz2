//! Milestone 24 lane A: negative cover on open roads, spread-out squads that line up
//! tightly behind cover, and soldiers who walk around things instead of through them.
use poz2_map::portable_math::PortableMath;
use crate::*;
use poz2_map::{COVER_CELL_HEAVY, TerrainSpline, TerrainSplinePoint};

// ---- helpers ------------------------------------------------------------------------

fn live_vfs() -> Option<poz2_vfs::Vfs> {
    let dir = poz2_vfs::discover_coh2_install(None).ok()?;
    poz2_vfs::Vfs::mount(&dir, "english").ok()
}

fn setup() -> MatchSetup {
    MatchSetup {
        seed: 2424,
        players: vec![(0, Faction::Soviet), (1, Faction::Wehrmacht)],
    }
}

/// The synthetic 256 m map with a 2 m cover grid (128 x 128 cells).
fn fine_map() -> ScenarioMap {
    let mut map = gameplay_tests::test_map(false);
    map.cover.width = 128;
    map.cover.height = 128;
    map.cover.cells = vec![0; 128 * 128];
    map
}

fn world_on(map: ScenarioMap) -> SimWorld {
    let mut w = SimWorld::from_map_with_setup(map, ArmyStatsDb::defaults(), &setup());
    for p in &mut w.players {
        p.resources.manpower = 5000.0;
        p.resources.munitions = 2000.0;
        p.resources.fuel = 2000.0;
        p.popcap_max = 500;
    }
    w
}

fn road(stem: &str, from: (f32, f32), to: (f32, f32), width: f32) -> TerrainSpline {
    TerrainSpline {
        texture_stem: stem.into(),
        tex_scale: 1.0,
        points: [from, to]
            .into_iter()
            .map(|(x, z)| TerrainSplinePoint {
                x,
                z,
                width,
                y_offset: 0.0,
            })
            .collect(),
    }
}

fn put(w: &mut SimWorld, id: SquadId, x: f32, z: f32) {
    gameplay_tests::place(w, id, x, z);
    let sq = w.squads.get_mut(&id).unwrap();
    sq.order = OrderKind::None;
}

fn steps(w: &mut SimWorld, secs: f32) {
    for _ in 0..(secs * SIM_TICK_HZ as f32).round() as u32 {
        w.step();
    }
}

fn soldier_positions(sq: &Squad) -> Vec<(f32, f32)> {
    sq.slot_offsets
        .iter()
        .take(sq.models as usize)
        .map(|o| (sq.x + o.0, sq.z + o.1))
        .collect()
}

fn nearest_neighbour_gaps(pts: &[(f32, f32)]) -> Vec<f32> {
    (0..pts.len())
        .map(|i| {
            (0..pts.len())
                .filter(|&j| j != i)
                .map(|j| dist_sq(pts[i].0, pts[i].1, pts[j].0, pts[j].1).sqrt())
                .fold(f32::MAX, f32::min)
        })
        .collect()
}

fn hp_total(sq: &Squad) -> f32 {
    sq.model_hps.iter().sum::<f32>()
}

fn sandbag(id: u32, x: f32, z: f32, yaw: f32) -> FieldDefense {
    FieldDefense {
        id,
        owner: 0,
        team: 0,
        faction: Faction::Soviet,
        kind: FieldDefenseKind::Sandbags,
        x,
        z,
        yaw,
        hp: 220.0,
        max_hp: 220.0,
        build_progress: 1.0,
        build_time_secs: 0.0,
        fire_cd: 0.0,
        destroyed: false,
        bunker_upgrade: BunkerUpgrade::None,
        point_index: None,
        squares_built: 0,
        squares_target: 0,
        square_mines: Vec::new(),
    }
}

fn stone_wall(id: u32, x: f32, z: f32) -> CoverObject {
    CoverObject {
        entity_id: id,
        destructible: true,
        x,
        z,
        tangent_x: 1.0,
        tangent_z: 0.0,
        normal_x: 0.0,
        normal_z: 1.0,
        half_len: 2.8,
        half_depth: 0.7,
        level: 2,
        crush_tier: CrushTier::Heavy,
        hp: 600.0,
        max_hp: 600.0,
        blocks_infantry: false,
        ..Default::default()
    }
}

fn set_models(w: &mut SimWorld, id: SquadId, n: u32) {
    let sq = w.squads.get_mut(&id).unwrap();
    let hp = sq.hp_per_model;
    sq.models = n;
    sq.max_models = n;
    sq.model_hps = vec![hp; n as usize];
    sq.slot_offsets = open_skirmish_world(n as usize, sq.facing_yaw);
    sq.slot_goal_offsets = sq.slot_offsets.clone();
}

// ---- 1. negative cover on open roads ------------------------------------------------

#[test]
fn negative_cover_row_is_the_retail_red_cover_multipliers() {
    let db = ArmyStatsDb::defaults();
    let w = db.get(0, SquadRole::LineInfantry).weapon.clone();
    let neg = w.cover_table.negative.as_tuple();
    assert!(
        neg.0 > 1.0 && neg.1 > 1.0 && neg.2 > 1.0,
        "negative row {neg:?}"
    );
    assert_eq!(w.received_cover_mods_on(false, CoverLevel::Open, true), neg);
    assert_eq!(
        w.received_cover_mods_on(false, CoverLevel::Open, false),
        (1.0, 1.0, 1.0)
    );
    // Positive cover and garrisons ignore the road under them.
    assert_eq!(
        w.received_cover_mods_on(false, CoverLevel::Heavy, true),
        w.received_cover_mods(false, CoverLevel::Heavy)
    );
    assert_eq!(
        w.received_cover_mods_on(true, CoverLevel::Open, true),
        w.received_cover_mods(true, CoverLevel::Open)
    );
}

#[test]
fn squads_on_an_open_road_stand_in_negative_cover() {
    let mut w = world_on(fine_map());
    let stamped = w.map_mut().cover.stamp_negative_road_cover(
        &[road(
            "road_asphalt\\rural_highway_01",
            (-60.0, 0.0),
            (60.0, 0.0),
            8.0,
        )],
        256.0,
        256.0,
    );
    assert!(stamped > 100);
    // A sandbag halo sits on the road at x = 30.
    for gx in 78..=81 {
        for gz in 62..=65 {
            w.map_mut().cover.cells[gz * 128 + gx] = COVER_CELL_HEAVY;
        }
    }
    assert!(w.negative_cover_at(0.0, 0.5));
    assert_eq!(w.cover_state_at(0.0, 0.5), (CoverLevel::Open, true));
    assert_eq!(w.cover_state_at(0.0, 20.0), (CoverLevel::Open, false));
    assert_eq!(w.cover_state_at(30.0, 0.0), (CoverLevel::Heavy, false));

    let on_road = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    let on_grass = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    let on_bags = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    put(&mut w, on_road, -20.0, 0.0);
    put(&mut w, on_grass, -20.0, 30.0);
    put(&mut w, on_bags, 30.0, 0.0);
    steps(&mut w, 2.0);
    let r = &w.squads[&on_road];
    assert_eq!(r.cover, CoverLevel::Open);
    assert!(
        r.negative_cover,
        "infantry on the open road takes red cover"
    );
    assert!(!w.squads[&on_grass].negative_cover);
    let b = &w.squads[&on_bags];
    assert_ne!(
        b.cover,
        CoverLevel::Open,
        "sandbags on the road still give cover"
    );
    assert!(!b.negative_cover);

    // A shell crater on the road is Light cover, not red.
    w.craters.push(ShellCrater {
        id: 99,
        x: -20.0,
        z: 0.0,
        radius: 3.0,
        heavy_cover: false,
        depth: 0.0,
    });
    assert_eq!(w.cover_state_at(-20.0, 0.0), (CoverLevel::Light, false));
}

/// One duel's record: hp lost and suppression one second in, seconds until the target
/// is wiped out (`secs` when it survives), and whether it stood in red cover.
#[derive(Debug, Clone, Copy)]
struct Duel {
    lost_1s: f32,
    supp_1s: f32,
    wipe_secs: f32,
    negative: bool,
}

/// Fire the same machine gun at a held rifle squad for `secs`. Only the ground under the
/// target differs between calls, so both runs draw the same dice.
fn road_duel(
    map: ScenarioMap,
    role: SquadRole,
    attacker: (f32, f32),
    target: (f32, f32),
    secs: f32,
) -> Duel {
    let mut w = world_on(map);
    let a = w.spawn_squad(0, role).unwrap();
    let t = w.spawn_squad(1, SquadRole::LineInfantry).unwrap();
    put(&mut w, a, attacker.0, attacker.1);
    put(&mut w, t, target.0, target.1);
    w.squads.get_mut(&t).unwrap().hold_fire = true;
    let full = w.squads[&t].hp_per_model * w.squads[&t].max_models as f32;
    let mut duel = Duel {
        lost_1s: 0.0,
        supp_1s: 0.0,
        wipe_secs: secs,
        negative: false,
    };
    let one_sec = SIM_TICK_HZ;
    for tick in 1..=(secs * SIM_TICK_HZ as f32) as u32 {
        w.step();
        let Some(sq) = w.squads.get(&t) else {
            duel.wipe_secs = tick as f32 * SIM_DT;
            if tick <= one_sec {
                duel.lost_1s = full;
            }
            return duel;
        };
        duel.negative |= sq.negative_cover;
        if tick == one_sec {
            duel.lost_1s = full - hp_total(sq);
            duel.supp_1s = sq.suppression;
        }
        if sq.models == 0 {
            duel.wipe_secs = tick as f32 * SIM_DT;
            return duel;
        }
        if let Some(sq) = w.squads.get_mut(&t) {
            sq.x = target.0;
            sq.z = target.1;
            sq.target_pos = None;
            sq.waypoints.clear();
            sq.retreating = false;
        }
    }
    duel
}

#[test]
fn infantry_on_a_road_take_more_damage_and_suppression_than_on_grass() {
    let grass = fine_map();
    let mut paved = fine_map();
    paved.cover.stamp_negative_road_cover(
        &[road(
            "stone_road\\bia_stone_road_rough",
            (-60.0, 0.0),
            (60.0, 0.0),
            10.0,
        )],
        256.0,
        256.0,
    );
    let g = road_duel(grass, SquadRole::MachineGun, (0.0, -22.0), (0.0, 0.0), 12.0);
    let r = road_duel(paved, SquadRole::MachineGun, (0.0, -22.0), (0.0, 0.0), 12.0);
    assert!(!g.negative && r.negative, "{g:?} {r:?}");
    assert!(g.lost_1s > 0.0, "the gun must hit at all: {g:?}");
    assert!(
        r.lost_1s > g.lost_1s,
        "road damage {r:?} should beat grass {g:?}"
    );
    assert!(
        r.supp_1s > g.supp_1s,
        "road suppression {r:?} should beat grass {g:?}"
    );
    assert!(
        r.wipe_secs < g.wipe_secs,
        "the road squad should fall first: {r:?} vs {g:?}"
    );
}

/// Live Langres and City 17 (M75 BUG-401): a road is red only where retail paints it
/// (`WLDI/TCVR`): nowhere on Langres, on about a fifth of City 17's road centres. A heavy
/// prop beside a road stays heavy.
#[test]
fn live_langres_and_city_17_roads_are_red_only_where_retail_paints_them() {
    let Some(vfs) = live_vfs() else {
        return;
    };
    for query in ["(2-4)_langres/langres", "8p_coh2_city_17_spring_frontline"] {
        let map = ScenarioMap::load_from_vfs(&vfs, query).unwrap();
        let (pw, ph) = (map.info.playable_width, map.info.playable_height);
        let w = SimWorld::from_map_with_setup(map.clone(), ArmyStatsDb::defaults(), &setup());
        let (mut road, mut red) = (0usize, 0usize);
        let mut heavy_by_road = None;
        for sp in map
            .terrain_splines
            .iter()
            .filter(|s| poz2_map::is_negative_cover_road_stem(&s.texture_stem))
        {
            for p in &sp.points {
                if p.x.abs() > pw * 0.4 || p.z.abs() > ph * 0.4 {
                    continue;
                }
                road += 1;
                let is_red = w.cover_state_at(p.x, p.z).1;
                assert_eq!(
                    is_red,
                    map.cover.is_negative_cover_at_world(p.x, p.z, pw, ph),
                    "{query}: road centre ({}, {})",
                    p.x,
                    p.z
                );
                red += usize::from(is_red);
                if heavy_by_road.is_none() {
                    heavy_by_road = map
                        .cover
                        .objects
                        .iter()
                        .find(|o| o.level == 2 && dist_sq(o.x, o.z, p.x, p.z) <= 36.0)
                        .map(|o| (o.x, o.z));
                }
            }
        }
        assert!(road > 20, "{query}: {road} road points");
        let city = query.contains("city_17");
        assert!(
            if city { red > 0 && red * 3 < road } else { red == 0 },
            "{query}: {red} of {road} road centres are red cover"
        );
        let (hx, hz) = heavy_by_road.unwrap_or_else(|| panic!("{query}: no heavy prop by a road"));
        assert_eq!(w.cover_at(hx, hz), CoverLevel::Heavy, "{query} prop by the road");
    }
}

// ---- 2. spread out in the open, a tight line behind cover ---------------------------

#[test]
fn skirmish_offsets_keep_about_two_metres_between_men() {
    for n in 2..=8usize {
        for (lat, trail) in [
            (OPEN_SKIRMISH_LATERAL_M, OPEN_SKIRMISH_TRAIL_M),
            (MOVING_SKIRMISH_LATERAL_M, MOVING_SKIRMISH_TRAIL_M),
        ] {
            let offs = skirmish_offsets(n, lat, trail);
            assert_eq!(offs.len(), n);
            let gaps = nearest_neighbour_gaps(&offs);
            for g in &gaps {
                assert!(
                    (1.8..=2.2).contains(g),
                    "{n} men: gap {g:.2} ({lat}, {trail})"
                );
            }
            let cx = offs.iter().map(|o| o.0).sum::<f32>() / n as f32;
            let cz = offs.iter().map(|o| o.1).sum::<f32>() / n as f32;
            assert!(cx.abs() < 1e-4 && cz.abs() < 1e-4, "centroid ({cx}, {cz})");
        }
    }
}

#[test]
fn squads_fan_out_in_the_open_at_rest_and_on_the_move() {
    for n in [4u32, 5, 6, 7] {
        let mut w = world_on(fine_map());
        let id = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
        put(&mut w, id, -40.0, -40.0);
        set_models(&mut w, id, n);
        w.apply_commands(
            0,
            &[SimCommand::Move {
                squad_id: id,
                x: 20.0,
                z: 30.0,
                facing: None,
            }],
        );
        // Mid-route the moving wedge has had time to form.
        steps(&mut w, 6.0);
        let sq = &w.squads[&id];
        assert!(sq.target_pos.is_some(), "{n} men still walking");
        let gaps = nearest_neighbour_gaps(&soldier_positions(sq));
        let min = gaps.iter().copied().fold(f32::MAX, f32::min);
        assert!(min >= 1.6, "{n} men moving: closest pair {min:.2} m");
        steps(&mut w, 40.0);
        let sq = &w.squads[&id];
        assert!(sq.target_pos.is_none(), "{n} men arrived");
        let gaps = nearest_neighbour_gaps(&soldier_positions(sq));
        for g in &gaps {
            assert!((1.8..=2.25).contains(g), "{n} men at rest: gap {g:.2}");
        }
    }
}

/// Sandbags: a crisp line 1.2 m apart, 0.62 m behind the bags on the click's side, facing
/// over them, and the preview dots are exactly where the men end up.
#[test]
fn squads_line_up_shoulder_to_shoulder_hugging_sandbags() {
    let mut w = world_on(fine_map());
    // The 4.92 m x 1.44 m German fence piece: the Soviet wall is 6 m x 1.8 m.
    w.field_defenses.push(FieldDefense {
        faction: Faction::Wehrmacht,
        ..sandbag(1, 40.0, 40.0, 0.0)
    });
    assert!((w.sandbag_half_depth(1) - FIELD_SANDBAG_HALF_DEPTH_M).abs() < 1e-3);
    let face_z = 40.0 + FIELD_SANDBAG_HALF_DEPTH_M;
    let line_z = face_z + COVER_HUG_GAP_M;
    for (click_z, facing) in [(42.0, None), (43.0, Some(std::f32::consts::PI))] {
        let slots = w.preview_formation(
            40.3,
            click_z,
            facing.unwrap_or(std::f32::consts::PI),
            facing.is_some(),
            5,
        );
        assert_eq!(slots.len(), 5);
        let mut xs: Vec<f32> = slots.iter().map(|s| s.x).collect();
        xs.sort_by(f32::total_cmp);
        for s in &slots {
            assert!(
                (s.z - line_z).abs() < 0.05,
                "slot z {} should hug at {line_z}",
                s.z
            );
            assert_eq!(s.level, 2);
            let face = s.cover_facing.expect("faces over the bags");
            assert!(
                wrap_angle(face - std::f32::consts::PI).abs() < 0.05,
                "facing {face}"
            );
        }
        for pair in xs.windows(2) {
            let gap = pair[1] - pair[0];
            assert!((1.1..=1.3).contains(&gap), "line gap {gap:.2}");
        }
    }

    // A drag facing north puts the men on the south side, looking north over the bags.
    let south = w.preview_formation(40.0, 42.0, 0.0, true, 4);
    for s in &south {
        assert!(
            (s.z - (40.0 - FIELD_SANDBAG_HALF_DEPTH_M - COVER_HUG_GAP_M)).abs() < 0.05,
            "z {}",
            s.z
        );
        assert!(s.cover_facing.unwrap().abs() < 0.05);
    }

    // Seven men: five on the 4.92 m fence, two kneel one rank behind.
    let seven = w.preview_formation(40.0, 42.0, std::f32::consts::PI, false, 7);
    assert_eq!(seven.len(), 7);
    let on_line = seven.iter().filter(|s| (s.z - line_z).abs() < 0.05).count();
    let behind = seven
        .iter()
        .filter(|s| (s.z - (line_z + COVER_SECOND_RANK_M)).abs() < 0.05)
        .count();
    assert_eq!((on_line, behind), (5, 2), "{seven:?}");

    // The order lands every man on his preview dot.
    let id = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    put(&mut w, id, 40.0, 70.0);
    set_models(&mut w, id, 5);
    let preview = w.preview_formation(40.3, 42.0, std::f32::consts::PI, false, 5);
    w.apply_commands(
        0,
        &[SimCommand::Move {
            squad_id: id,
            x: 40.3,
            z: 42.0,
            facing: None,
        }],
    );
    steps(&mut w, 25.0);
    let sq = &w.squads[&id];
    assert!(sq.target_pos.is_none());
    assert_eq!(sq.cover, CoverLevel::Heavy);
    let men = soldier_positions(sq);
    for dot in &preview {
        let nearest = men
            .iter()
            .map(|m| dist_sq(m.0, m.1, dot.x, dot.z).sqrt())
            .fold(f32::MAX, f32::min);
        assert!(
            nearest < 0.05,
            "no soldier on preview dot ({}, {}): {men:?}",
            dot.x,
            dot.z
        );
    }
}

#[test]
fn squads_hug_a_stone_wall_on_the_side_they_come_from() {
    let mut map = fine_map();
    map.cover.objects.push(stone_wall(7001, 0.0, 10.0));
    map.cover.objects.push(stone_wall(7002, 5.6, 10.0));
    let w = world_on(map);
    let near_face = 10.0 - 0.7 - COVER_HUG_GAP_M;
    let slots = w.preview_formation(2.0, 7.5, 0.0, false, 6);
    let mut xs = Vec::new();
    for s in &slots {
        assert!(
            (s.z - near_face).abs() < 0.05,
            "z {} should hug at {near_face}",
            s.z
        );
        assert_eq!(s.level, 2);
        assert!(
            s.cover_facing.unwrap().abs() < 0.05,
            "looks north over the wall"
        );
        xs.push(s.x);
    }
    xs.sort_by(f32::total_cmp);
    for pair in xs.windows(2) {
        assert!(
            (1.1..=1.3).contains(&(pair[1] - pair[0])),
            "gap {}",
            pair[1] - pair[0]
        );
    }
    // From the far side the same click distance hugs the far face.
    let far = w.preview_formation(2.0, 12.5, std::f32::consts::PI, false, 4);
    for s in &far {
        assert!(
            (s.z - (10.0 + 0.7 + COVER_HUG_GAP_M)).abs() < 0.05,
            "z {}",
            s.z
        );
    }
    // Deterministic.
    let again = w.preview_formation(2.0, 7.5, 0.0, false, 6);
    for (a, b) in slots.iter().zip(&again) {
        assert_eq!(
            (a.x, a.z, a.level, a.cover_facing),
            (b.x, b.z, b.level, b.cover_facing)
        );
    }
}

/// Live City 17: a squad sent next to a concrete wall lines up along it.
#[test]
fn live_city_17_squad_lines_up_along_a_concrete_wall() {
    let Some(vfs) = live_vfs() else {
        return;
    };
    let map = ScenarioMap::load_from_vfs(&vfs, "8p_coh2_city_17_spring_frontline").unwrap();
    let w = SimWorld::from_map_with_setup(map, ArmyStatsDb::defaults(), &setup());
    let mut checked = 0;
    let walls: Vec<CoverObject> = w
        .map()
        .cover
        .objects
        .iter()
        .filter(|o| o.level == 2 && o.half_len >= 2.0 && o.half_depth < 1.2)
        .cloned()
        .collect();
    for wall in walls.iter().step_by(7).take(40) {
        let (cx, cz) = (
            wall.x + wall.normal_x * (wall.half_depth + 1.5),
            wall.z + wall.normal_z * (wall.half_depth + 1.5),
        );
        if w.nav.is_blocked_world_for(cx, cz, NavAgent::Infantry) {
            continue;
        }
        let slots = w.preview_formation(cx, cz, (-wall.normal_x).patan2(-wall.normal_z), false, 4);
        let hugging = slots
            .iter()
            .filter(|s| s.level > 0 && s.cover_facing.is_some())
            .count();
        assert!(hugging >= 3, "wall #{}: {slots:?}", wall.entity_id);
        for s in &slots {
            assert!(
                !w.nav.is_blocked_world_for(s.x, s.z, NavAgent::Infantry),
                "slot in a building"
            );
        }
        let gaps = nearest_neighbour_gaps(&slots.iter().map(|s| (s.x, s.z)).collect::<Vec<_>>());
        assert!(gaps.iter().all(|g| *g >= 1.15), "{gaps:?}");
        checked += 1;
    }
    assert!(checked >= 10, "only {checked} walls checked");
}

// ---- 3. walk around things, never through them -------------------------------------

/// A non-destructible cottage: solid in the nav grid.
fn cottage(id: u32, x: f32, z: f32) -> CoverObject {
    CoverObject {
        entity_id: id,
        destructible: false,
        x,
        z,
        half_len: 5.0,
        half_depth: 3.5,
        level: 2,
        crush_tier: CrushTier::Uncrushable,
        hp: 1000.0,
        max_hp: 1000.0,
        ..CoverObject::default()
    }
}

#[test]
fn formation_slots_never_sit_inside_a_building_or_across_it() {
    let mut map = fine_map();
    map.cover.objects.push(cottage(8001, 0.0, 0.0));
    let w = world_on(map);
    let blocked = |x: f32, z: f32| w.nav.is_blocked_world_for(x, z, NavAgent::Infantry);
    assert!(blocked(0.0, 0.0), "the cottage is solid");
    // Clicks around the cottage, open-ground orders and orders hugging its walls.
    for (cx, cz, yaw) in [
        (0.0, -6.5, 0.0),
        (0.0, 6.5, std::f32::consts::PI),
        (8.0, 0.0, -std::f32::consts::FRAC_PI_2),
        (-9.0, 3.0, 1.0),
        (7.0, 6.0, 2.5),
    ] {
        for n in [4usize, 6, 7] {
            let slots = w.preview_formation(cx, cz, yaw, false, n);
            assert_eq!(slots.len(), n);
            for s in &slots {
                assert!(
                    !blocked(s.x, s.z),
                    "slot ({}, {}) inside the cottage",
                    s.x,
                    s.z
                );
                assert!(
                    !formation::ray_crosses_blocked((cx, cz), (s.x, s.z), blocked),
                    "slot ({}, {}) across the cottage from ({cx}, {cz})",
                    s.x,
                    s.z
                );
            }
        }
    }
}

#[test]
fn soldiers_walk_around_a_building_and_never_warp() {
    let mut map = fine_map();
    map.cover.objects.push(cottage(8001, 0.0, 0.0));
    let mut w = world_on(map);
    let id = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    put(&mut w, id, -2.0, -25.0);
    set_models(&mut w, id, 6);
    w.apply_commands(
        0,
        &[SimCommand::Move {
            squad_id: id,
            x: 2.0,
            z: 25.0,
            facing: None,
        }],
    );
    let speed = w.squads[&id].speed;
    let max_step = speed * 2.2 * SIM_DT + 0.05;
    let mut prev = soldier_positions(&w.squads[&id]);
    let mut prev_c = (w.squads[&id].x, w.squads[&id].z);
    for tick in 0..(40 * SIM_TICK_HZ) {
        w.step();
        let sq = &w.squads[&id];
        let men = soldier_positions(sq);
        let cstep = dist_sq(sq.x, sq.z, prev_c.0, prev_c.1).sqrt();
        assert!(
            cstep <= speed * 1.6 * SIM_DT + 0.02,
            "tick {tick}: centre jumped {cstep:.2} m"
        );
        for (i, (m, p)) in men.iter().zip(&prev).enumerate() {
            let step = dist_sq(m.0, m.1, p.0, p.1).sqrt();
            assert!(
                step <= max_step,
                "tick {tick}: soldier {i} warped {step:.2} m"
            );
            assert!(
                !w.nav.is_blocked_world_for(m.0, m.1, NavAgent::Infantry),
                "tick {tick}: soldier {i} inside the cottage at {m:?}"
            );
        }
        prev = men;
        prev_c = (sq.x, sq.z);
    }
    let sq = &w.squads[&id];
    assert!(sq.target_pos.is_none(), "the squad got around the cottage");
    assert!(dist_sq(sq.x, sq.z, 2.0, 25.0) < 1.0);
}

#[test]
fn a_moving_squad_steps_around_another_squad_instead_of_through_it() {
    let mut w = world_on(fine_map());
    let idle = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    let mover = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    put(&mut w, idle, 0.0, 0.0);
    put(&mut w, mover, 0.2, -30.0);
    w.apply_commands(
        0,
        &[SimCommand::Move {
            squad_id: mover,
            x: 0.2,
            z: 30.0,
            facing: None,
        }],
    );
    let speed = w.squads[&mover].speed;
    let mut closest = f32::MAX;
    let mut prev = (w.squads[&mover].x, w.squads[&mover].z);
    let mut prev_yaw_dir: Option<(f32, f32)> = None;
    for tick in 0..(30 * SIM_TICK_HZ) {
        w.step();
        let m = &w.squads[&mover];
        let i = &w.squads[&idle];
        closest = closest.min(dist_sq(m.x, m.z, i.x, i.z).sqrt());
        let step = (m.x - prev.0, m.z - prev.1);
        let len = (step.0 * step.0 + step.1 * step.1).sqrt();
        assert!(
            len <= speed * 1.6 * SIM_DT + 0.02,
            "tick {tick}: jumped {len:.2} m"
        );
        // Heading changes smoothly: no reversal from one tick to the next.
        if len > 1e-3 {
            let dir = (step.0 / len, step.1 / len);
            if let Some(pd) = prev_yaw_dir {
                assert!(
                    dir.0 * pd.0 + dir.1 * pd.1 > 0.5,
                    "tick {tick}: heading snapped"
                );
            }
            prev_yaw_dir = Some(dir);
        }
        prev = (m.x, m.z);
    }
    let m = &w.squads[&mover];
    assert!(
        dist_sq(m.x, m.z, 0.2, 30.0) < 1.0,
        "mover arrived at ({}, {})",
        m.x,
        m.z
    );
    assert!(
        closest >= 2.0,
        "mover passed {closest:.2} m from the idle squad's centre"
    );
}

#[test]
fn infantry_step_around_a_parked_vehicle() {
    let mut w = world_on(fine_map());
    let truck = w.spawn_squad(1, SquadRole::LightTank).unwrap();
    let mover = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    put(&mut w, truck, 0.0, 0.0);
    put(&mut w, mover, 0.0, -25.0);
    for sq in w.squads.values_mut() {
        sq.hold_fire = true;
    }
    w.apply_commands(
        0,
        &[SimCommand::Move {
            squad_id: mover,
            x: 0.0,
            z: 25.0,
            facing: None,
        }],
    );
    let mut closest = f32::MAX;
    for _ in 0..(30 * SIM_TICK_HZ) {
        w.step();
        let (m, t) = (&w.squads[&mover], &w.squads[&truck]);
        closest = closest.min(dist_sq(m.x, m.z, t.x, t.z).sqrt());
    }
    assert!(
        closest >= 2.8,
        "infantry brushed the vehicle at {closest:.2} m"
    );
    let m = &w.squads[&mover];
    assert!(dist_sq(m.x, m.z, 0.0, 25.0) < 1.5);
}

#[test]
fn pulled_paths_never_clip_a_building_corner() {
    let mut map = fine_map();
    for (i, (x, z)) in [(-6.0, 0.0), (10.0, 14.0), (-14.0, -18.0), (20.0, -10.0)]
        .into_iter()
        .enumerate()
    {
        map.cover.objects.push(cottage(8100 + i as u32, x, z));
    }
    let w = world_on(map);
    let blocked = |x: f32, z: f32| w.nav.is_blocked_world_for(x, z, NavAgent::Infantry);
    let mut checked = 0;
    for (sx, sz, gx, gz) in [
        (-30.0, -30.0, 30.0, 30.0),
        (-30.0, 20.0, 30.0, -20.0),
        (0.0, -30.0, 0.0, 30.0),
        (-25.0, 0.0, 25.0, 5.0),
        (12.0, -30.0, -12.0, 30.0),
    ] {
        let path = w.nav.find_path(sx, sz, gx, gz);
        let mut from = (sx, sz);
        for &to in &path {
            let (dx, dz) = (to.0 - from.0, to.1 - from.1);
            let len = (dx * dx + dz * dz).sqrt();
            let n = (len / 0.1).ceil() as i32;
            for k in 1..n {
                let t = k as f32 / n as f32;
                let (x, z) = (from.0 + dx * t, from.1 + dz * t);
                assert!(
                    !blocked(x, z),
                    "leg {from:?} -> {to:?} clips a building at ({x}, {z})"
                );
            }
            from = to;
            checked += 1;
        }
    }
    assert!(checked > 5);
}

// ---- engineers touch what they build ------------------------------------------------

/// Every soldier's distance to `shape`'s rim, and the gaps to his nearest neighbour.
fn rim_report(w: &SimWorld, sid: SquadId, shape: &WorkShape) -> (Vec<f32>, Vec<f32>) {
    let pts = soldier_positions(&w.squads[&sid]);
    let rims = pts.iter().map(|p| shape.rim_distance(p.0, p.1)).collect();
    (rims, nearest_neighbour_gaps(&pts))
}

fn assert_hands_on_rim(w: &SimWorld, sid: SquadId, shape: &WorkShape, what: &str) {
    let (rims, gaps) = rim_report(w, sid, shape);
    assert!(rims.len() >= 3, "{what}: a full engineer squad ({rims:?})");
    for r in &rims {
        assert!(
            (0.25..=0.95).contains(r),
            "{what}: each engineer stands with hands on the rim, got {r:.2} m off it ({rims:?})"
        );
    }
    for g in &gaps {
        assert!(
            (0.8..=1.6).contains(g),
            "{what}: engineers fan tightly along the edge, gap {g:.2} m ({gaps:?})"
        );
    }
    let sq = &w.squads[&sid];
    assert!(
        shape.rim_distance(sq.x, sq.z) <= ENGINEER_CENTRE_REACH_M,
        "{what}: squad centre within the retail 2 m work reach"
    );
}

/// Milestone 27: every man of `sid` stands on the retail `build_sync` marker he claimed on
/// `site`, no two on the same one.
fn assert_on_markers(w: &SimWorld, sid: SquadId, site: WorkSite, what: &str) {
    let claim = w
        .m27
        .claims
        .get(&sid)
        .unwrap_or_else(|| panic!("{what}: the squad claimed markers"));
    assert_eq!(claim.site, site, "{what}");
    let slots = w.site_slots(site).expect("site slots");
    let men = SimWorld::model_positions(&w.squads[&sid]);
    assert!(men.len() >= 3, "{what}: a full engineer squad ({men:?})");
    let mut held = Vec::new();
    for (p, k) in men.iter().zip(claim.slots.iter()) {
        let k = k.unwrap_or_else(|| panic!("{what}: every man holds a marker"));
        let m = slots.slots[k];
        let d = dist_sq(p.0, p.1, m.0, m.1).sqrt();
        assert!(
            d <= MARKER_ARRIVAL_M,
            "{what}: engineer {d:.2} m off his marker"
        );
        held.push(k);
    }
    held.sort();
    held.dedup();
    assert_eq!(held.len(), men.len(), "{what}: one marker per man");
}

#[test]
fn work_layout_spreads_men_along_the_rim_facing_in() {
    let disc = WorkShape::Disc {
        x: 10.0,
        z: -5.0,
        r: 3.8,
    };
    let lay = work_layout(&disc, (10.0, 20.0), 5, 1.3);
    assert!((lay.stand.0 - 10.0).abs() < 1e-3 && (lay.stand.1 - (-5.0 + 3.8 + 1.3)).abs() < 1e-3);
    let pts: Vec<(f32, f32)> = lay
        .offsets
        .iter()
        .map(|o| (lay.stand.0 + o.0, lay.stand.1 + o.1))
        .collect();
    for p in &pts {
        assert!((disc.rim_distance(p.0, p.1) - ENGINEER_TOUCH_GAP_M).abs() < 1e-3);
        assert!(p.1 > -5.0, "men stay on the near side");
    }
    for g in nearest_neighbour_gaps(&pts) {
        assert!((g - ENGINEER_RIM_SPACING_M).abs() < 0.05, "gap {g}");
    }
    assert!(
        lay.facing.abs() > 3.0,
        "facing back toward the building (yaw {})",
        lay.facing
    );

    // A 4.8 m sandbag line: men along its long face on the approach side.
    let bags = WorkShape::Box {
        x: 0.0,
        z: 0.0,
        t: (1.0, 0.0),
        n: (0.0, 1.0),
        half_len: 2.4,
        half_depth: 0.45,
    };
    let lay = work_layout(&bags, (0.5, -9.0), 4, 1.0);
    for o in &lay.offsets {
        let p = (lay.stand.0 + o.0, lay.stand.1 + o.1);
        assert!(
            (p.1 - (-0.45 - ENGINEER_TOUCH_GAP_M)).abs() < 1e-3,
            "on the near face: {p:?}"
        );
    }
}

#[test]
fn engineers_stand_at_the_rim_of_the_building_they_build() {
    for models in [4, 6] {
        engineers_build_a_depot_at_its_rim(models);
    }
}

fn engineers_build_a_depot_at_its_rim(models: u32) {
    let mut w = world_on(fine_map());
    // Only this squad works on the depot.
    w.squads.retain(|_, s| s.role != SquadRole::Pioneer);
    let eng = w.spawn_squad(0, SquadRole::Pioneer).unwrap();
    put(&mut w, eng, -60.0, 45.0);
    set_models(&mut w, eng, models);
    w.apply_commands(
        0,
        &[SimCommand::BuildStructure {
            kind: BuildingKind::SupportDepot,
            x: -60.0,
            z: 12.0,
        }],
    );
    let bid = w
        .buildings
        .iter()
        .find(|b| b.owner == 0 && b.kind == BuildingKind::SupportDepot)
        .expect("depot placed")
        .id;
    w.apply_commands(
        0,
        &[SimCommand::ConstructBuilding {
            squad_id: eng,
            building_id: bid,
        }],
    );
    let shape = w.building_work_shape(bid).unwrap();
    // Walking in from 30 m: no work until the squad reaches the rim.
    let progress = |w: &SimWorld| {
        w.buildings
            .iter()
            .find(|b| b.id == bid)
            .unwrap()
            .build_progress
    };
    let mut started_at = None;
    for tick in 0..(20 * SIM_TICK_HZ) {
        let rim = shape.rim_distance(w.squads[&eng].x, w.squads[&eng].z);
        let far = rim > ENGINEER_CENTRE_REACH_M + 0.5;
        let before = progress(&w);
        w.step();
        if far {
            assert!(
                progress(&w) <= before + 1e-6,
                "no hammering from {rim:.1} m off the rim"
            );
        } else if progress(&w) > before {
            started_at = Some(tick);
            break;
        }
    }
    assert!(
        started_at.is_some(),
        "construction starts once the squad is at the rim"
    );
    // The men finish walking onto their rim spots while the work goes on.
    steps(&mut w, 3.0);
    assert!(progress(&w) < 0.999, "still building ({})", progress(&w));
    assert_on_markers(
        &w,
        eng,
        WorkSite::Building(bid),
        &format!("support depot, {models} men"),
    );
    let before = progress(&w);
    steps(&mut w, 0.5);
    assert!(progress(&w) > before, "construction advances at the rim");
}

#[test]
fn engineers_touch_the_sandbags_and_wire_they_lay() {
    // Soviet sandbags come from Conscripts, wire from Combat Engineers.
    for (kind, role) in [
        (FieldDefenseKind::Sandbags, SquadRole::LineInfantry),
        (FieldDefenseKind::BarbedWire, SquadRole::Pioneer),
    ] {
        let mut w = world_on(fine_map());
        let eng = w.spawn_squad(0, role).unwrap();
        put(&mut w, eng, -30.0, 40.0);
        w.apply_commands(
            0,
            &[SimCommand::BuildFieldDefense {
                squad_id: eng,
                kind,
                x: -30.0,
                z: 20.0,
                yaw: 0.0,
            }],
        );
        let did = w.field_defenses.last().unwrap().id;
        assert_eq!(
            w.squads[&eng].order,
            OrderKind::ConstructDefense(did),
            "{kind:?}"
        );
        let shape = w.defense_work_shape(did).unwrap();
        steps(&mut w, 9.0);
        let d = w.field_defenses.iter().find(|d| d.id == did).unwrap();
        if d.build_progress < 0.999 {
            assert_on_markers(&w, eng, WorkSite::Defense(did), &format!("{kind:?}"));
            // Retail markers hug the work: at most about a metre off its face.
            for p in soldier_positions(&w.squads[&eng]) {
                assert!(
                    shape.rim_distance(p.0, p.1) <= 1.2 + MARKER_ARRIVAL_M,
                    "{kind:?}: man at {p:?}"
                );
            }
        }
        assert!(d.build_progress > 0.0, "{kind:?} gets built");
        // The near side first: men fill the markers between the line and where the squad
        // came from, and only take far-side markers once those are all held (retail wire has
        // three a side).
        let (cx, cz) = shape.centre();
        let near_slots = w
            .site_slots(WorkSite::Defense(did))
            .unwrap()
            .slots
            .iter()
            .filter(|m| m.1 > cz)
            .count();
        let men = soldier_positions(&w.squads[&eng]);
        let near_men = men
            .iter()
            .filter(|p| p.1 > cz - 0.2 || (p.0 - cx).abs() > 1.0)
            .count();
        assert!(
            near_men >= men.len().min(near_slots),
            "{kind:?}: {near_men} of {men:?} on the near side"
        );
    }
}

#[test]
fn engineers_ring_the_hull_of_the_tank_they_repair() {
    let mut w = world_on(fine_map());
    let eng = w.spawn_squad(0, SquadRole::Pioneer).unwrap();
    let tank = w.spawn_squad(0, SquadRole::LightTank).unwrap();
    put(&mut w, eng, 20.0, 40.0);
    put(&mut w, tank, 20.0, 15.0);
    {
        let t = w.squads.get_mut(&tank).unwrap();
        t.current_model_hp = t.hp_per_model * 0.3;
        if let Some(last) = t.model_hps.last_mut() {
            *last = t.current_model_hp;
        }
    }
    let hp0 = w.squads[&tank].current_model_hp;
    w.apply_commands(
        0,
        &[SimCommand::RepairVehicle {
            squad_id: eng,
            target_squad_id: tank,
        }],
    );
    assert_eq!(w.squads[&eng].order, OrderKind::RepairVehicle(tank));
    steps(&mut w, 12.0);
    // Milestone 27: the men line the hull's simbox box, within retail 2 m of its edge.
    let shape = w.vehicle_work_shape(&w.squads[&tank]);
    assert_hands_on_rim(&w, eng, &shape, "tank repair");
    assert!(
        w.squads[&tank].current_model_hp > hp0,
        "the tank is repaired"
    );
}
