//! Milestone 31 lane A: garrison doors, window firing positions, glass, the under-attack
//! tick, the Maxim's bursts, grenade ground fuses and the stock M5 Half-track.
use poz2_map::portable_math::PortableMath;
use crate::*;
use crate::garrison::house_breaches::{BREACH_NORTH, BREACH_SOUTH};

fn duel(f0: Faction, f1: Faction) -> SimWorld {
    let mut w = SimWorld::from_map_with_setup(
        gameplay_tests::test_map(false),
        ArmyStatsDb::defaults(),
        &MatchSetup {
            seed: 31,
            players: vec![(0, f0), (1, f1)],
        },
    );
    for p in &mut w.players {
        p.resources.manpower = 5000.0;
        p.resources.munitions = 2000.0;
        p.resources.fuel = 2000.0;
        p.popcap_max = 500;
    }
    w
}

fn put(w: &mut SimWorld, id: SquadId, x: f32, z: f32) {
    gameplay_tests::place(w, id, x, z);
    w.squads.get_mut(&id).unwrap().order = OrderKind::None;
}

/// An 8 x 6 m house (long walls north and south) with procedural doors and windows.
fn house(w: &mut SimWorld, id: u32, x: f32, z: f32) {
    w.world_buildings.push(WorldBuilding {
        id,
        entity_id: id,
        x,
        z,
        radius: 5.0,
        hp: 1000.0,
        max_hp: 1000.0,
        num_slots: 12,
        num_squad_slots: 1,
        half_w: 4.0,
        half_d: 3.0,
        ..Default::default()
    });
}

fn wb(w: &SimWorld, id: u32) -> &WorldBuilding {
    w.world_buildings.iter().find(|b| b.id == id).unwrap()
}

fn garrison_now(w: &mut SimWorld, player: PlayerId, squad: SquadId, bid: u32) {
    let (x, z) = (wb(w, bid).x, wb(w, bid).z);
    put(w, squad, x, z);
    w.apply_commands(
        player,
        &[SimCommand::Garrison {
            squad_id: squad,
            building_id: bid,
        }],
    );
    assert_eq!(
        w.squads[&squad].garrisoned_in,
        Some(bid),
        "boarded from inside the walls"
    );
}

// ---- 1. Retail doors and windows ---------------------------------------------------------

#[test]
fn procedural_doors_sit_on_the_long_walls_and_windows_ring_the_house() {
    let mut w = duel(Faction::Soviet, Faction::Wehrmacht);
    house(&mut w, 9100, 10.0, -40.0);
    let b = wb(&w, 9100);
    let doors = b.door_positions();
    assert_eq!(doors.len(), 2);
    for (x, z) in &doors {
        assert!((x - 10.0).abs() < 1e-4, "centred on the wall");
        assert!(
            ((z + 40.0).abs() - 3.0).abs() < 1e-4,
            "on the long north/south wall"
        );
    }
    for (x, z) in b.door_approach_points() {
        assert!(
            !b.footprint_contains(x, z, 0.0),
            "approach point outside the walls"
        );
        assert!(((z + 40.0).abs() - (3.0 + GARRISON_DOOR_STANDOFF_M)).abs() < 1e-4);
        let _ = x;
    }
    let windows = b.window_slots();
    assert!(windows.len() >= 8, "{}", windows.len());
    for face in [
        BREACH_NORTH,
        garrison::house_breaches::BREACH_EAST,
        BREACH_SOUTH,
        garrison::house_breaches::BREACH_WEST,
    ] {
        assert!(
            windows.iter().any(|w| w.face == face),
            "a window on face {face}"
        );
    }
    assert!(
        windows.iter().any(|w| w.y_offset >= 2.9),
        "12-slot house: an upper floor"
    );
    for win in &windows {
        let (nx, nz) = win.normal();
        assert!(
            (win.x - 10.0) * nx + (win.z + 40.0) * nz > 0.0,
            "normals point outward"
        );
    }
    let slots: BTreeSet<u8> = windows.iter().map(|w| w.slot).collect();
    assert_eq!(slots.len(), windows.len(), "one glass bit per window");

    // A blown-open wall adds a firing port with a fixed bit.
    w.world_buildings
        .iter_mut()
        .find(|b| b.id == 9100)
        .unwrap()
        .breached_faces |= garrison::house_breaches::BREACH_EAST;
    let more = wb(&w, 9100).window_slots();
    assert_eq!(more.len(), windows.len() + 1);
    let port = more
        .iter()
        .find(|w| w.slot as usize >= BREACH_WINDOW_FIRST_SLOT)
        .unwrap();
    assert_eq!(port.face, garrison::house_breaches::BREACH_EAST);
    assert_eq!(port.slot as usize, BREACH_WINDOW_FIRST_SLOT + 1);

    // A turned house turns its doors with it.
    let mut turned = wb(&w, 9100).clone();
    turned.footprint_yaw = std::f32::consts::FRAC_PI_2;
    for (x, z) in turned.door_positions() {
        assert!(
            ((x - 10.0).abs() - 3.0).abs() < 1e-3 && (z + 40.0).abs() < 1e-3,
            "({x}, {z})"
        );
    }
}

/// The live archive: the eastern-rural 2x2 cottage has two `doorway` combat slots and ten
/// `medium` window slots, two of them upstairs; placed on the map they become its doors.
#[test]
fn installed_cottage_markers_become_doors_and_windows() {
    let Some(vfs) = poz2_vfs::discover_coh2_install(None)
        .ok()
        .and_then(|d| poz2_vfs::Vfs::mount(&d, "english").ok())
    else {
        return;
    };
    let path = "attrib/ebps/environment/art_ambient/buildings/eastern_rural/log_wooden_2x2x1_cottage_01.rgd";
    let bytes = vfs.read(path).expect("cottage");
    let rgd = poz2_rgd::RgdFile::parse(&bytes).expect("rgd");
    let m = decode_garrison_markers(&rgd.root);
    assert_eq!(m.doors.len(), 2, "{:?}", m.doors);
    assert_eq!(m.windows.len(), 10, "{:?}", m.windows);
    assert_eq!(
        m.windows.iter().filter(|p| p.pos[1] > 2.5).count(),
        2,
        "two attic windows"
    );
    // `S_x` mirrored: slot_marker018 (raw x -1.70) and slot_marker025 (raw x 1.86).
    assert!(
        m.doors
            .iter()
            .any(|&(x, z)| (x - 1.70).abs() < 0.02 && (z - 3.0).abs() < 0.02),
        "{:?}",
        m.doors
    );
    assert!(
        m.doors
            .iter()
            .any(|&(x, z)| (x + 1.86).abs() < 0.02 && (z + 3.19).abs() < 0.02),
        "{:?}",
        m.doors
    );

    let mut w = duel(Faction::Soviet, Faction::Wehrmacht);
    std::sync::Arc::make_mut(&mut w.map)
        .placed_entities
        .push(poz2_map::PlacedEntity {
            id: 4242,
            ebp_name: "environment/art_ambient/buildings/eastern_rural/log_wooden_2x2x1_cottage_01"
                .into(),
            pos: [20.0, 0.0, -30.0],
            basis_x: [1.0, 0.0, 0.0],
            basis_y: [0.0, 1.0, 0.0],
            basis_z: [0.0, 0.0, 1.0],
        });
    w.enrich_world_buildings_from_vfs(&vfs);
    let b = w
        .world_buildings
        .iter()
        .find(|b| b.entity_id == 4242)
        .expect("garrisonable");
    assert_eq!(b.door_markers.len(), 2);
    let doors = b.door_positions();
    assert!(
        doors
            .iter()
            .any(|&(x, z)| (x - 21.70).abs() < 0.05 && (z + 27.0).abs() < 0.05),
        "{doors:?}"
    );
    assert_eq!(b.window_slots().len(), 10);
}

// ---- 2. Door entry and exit -------------------------------------------------------------

#[test]
fn a_squad_walks_to_a_door_before_boarding_and_steps_out_of_one() {
    let mut w = duel(Faction::Soviet, Faction::Wehrmacht);
    house(&mut w, 9101, 0.0, -60.0);
    let con = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    // 6.5 m from the centre, 2.5 m off the blank east wall, 7 m from either door.
    put(&mut w, con, 6.5, -60.0);
    w.apply_commands(
        0,
        &[SimCommand::Garrison {
            squad_id: con,
            building_id: 9101,
        }],
    );
    assert!(
        w.squads[&con].garrisoned_in.is_none(),
        "no boarding through the east wall"
    );
    let goal = *w.squads[&con].waypoints.last().expect("walks somewhere");
    let approaches = wb(&w, 9101).door_approach_points();
    assert!(
        approaches
            .iter()
            .any(|&(x, z)| dist_sq(x, z, goal.0, goal.1) < 1e-4),
        "heads for a door"
    );

    let mut last = (6.5, -60.0);
    let mut boarded = false;
    for _ in 0..(20 * SIM_TICK_HZ) {
        w.step();
        let sq = &w.squads[&con];
        if sq.garrisoned_in == Some(9101) {
            boarded = true;
            break;
        }
        assert!(
            !wb(&w, 9101).footprint_contains(sq.x, sq.z, -0.2),
            "walked through the wall at ({}, {})",
            sq.x,
            sq.z
        );
        last = (sq.x, sq.z);
    }
    assert!(boarded, "boarded at last");
    let doors = wb(&w, 9101).door_positions();
    let d = doors
        .iter()
        .map(|&(x, z)| dist_sq(x, z, last.0, last.1).sqrt())
        .fold(f32::MAX, f32::min);
    assert!(
        d <= GARRISON_DOOR_REACH_M + GARRISON_DOOR_STANDOFF_M + 0.3,
        "boarded {d:.2} m from a door"
    );

    // Out through the door nearest the move order.
    w.apply_commands(
        0,
        &[SimCommand::Move {
            squad_id: con,
            x: 0.0,
            z: -90.0,
            facing: None,
        }],
    );
    let sq = &w.squads[&con];
    assert!(sq.garrisoned_in.is_none());
    let south = *approaches
        .iter()
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .unwrap();
    // On the south door's line, at its approach point or up to 2 m further out: the
    // doorstep moves out to the first spot off the house's nav cells (BUG-190).
    assert!(
        (sq.x - south.0).abs() < 0.1 && sq.z <= south.1 + 0.1 && sq.z >= south.1 - 2.1,
        "south door ({}, {}), approach {south:?}",
        sq.x,
        sq.z
    );
    assert!(!wb(&w, 9101).footprint_contains(sq.x, sq.z, 0.0));
}

// ---- 3. Window shots and glass ----------------------------------------------------------

fn collect_team_shots(
    w: &mut SimWorld,
    team: TeamId,
    secs: u32,
) -> (Vec<ShotEvent>, Vec<GlassBreakEvent>) {
    let mut shots = Vec::new();
    let mut glass = Vec::new();
    for _ in 0..(secs * SIM_TICK_HZ) {
        w.step();
        shots.extend(w.last_shots.iter().copied().filter(|s| s.team == team));
        glass.extend(w.last_glass_breaks.iter().copied());
    }
    (shots, glass)
}

#[test]
fn garrison_shots_leave_through_facing_windows_and_break_each_pane_once() {
    let mut w = duel(Faction::Soviet, Faction::Wehrmacht);
    house(&mut w, 9102, 0.0, -60.0);
    let con = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    garrison_now(&mut w, 0, con, 9102);
    let foe = w.spawn_squad(1, SquadRole::LineInfantry).unwrap();
    put(&mut w, foe, 0.0, -35.0);
    w.squads.get_mut(&foe).unwrap().hold_fire = true;

    let (shots, glass) = collect_team_shots(&mut w, 0, 12);
    assert!(!shots.is_empty(), "the garrison fired");
    let b = wb(&w, 9102).clone();
    let windows = b.window_slots();
    let limit = GARRISON_WINDOW_FACING_DEG.to_radians();
    for s in &shots {
        assert!(
            dist_sq(s.from.0, s.from.1, 0.0, -60.0) > 1.0,
            "not from the house centre"
        );
        let win = windows
            .iter()
            .find(|w| dist_sq(w.x, w.z, s.from.0, s.from.1) < 1e-4)
            .expect("from a window");
        let bearing = (s.to.0 - win.x).patan2(s.to.1 - win.z);
        assert!(
            garrison::garrison_windows::angle_gap(bearing, win.yaw) <= limit + 1e-3,
            "window faces the target"
        );
        assert!(win.is_broken(&b), "the window it fired through is broken");
    }
    // One glass event per pane, however many shots went through it.
    let mut seen = BTreeSet::new();
    for g in &glass {
        assert_eq!(g.building_id, 9102);
        let win = windows
            .iter()
            .find(|w| dist_sq(w.x, w.z, g.x, g.z) < 1e-4)
            .expect("a window's pane");
        assert!(seen.insert(win.slot), "pane {} broke twice", win.slot);
        assert!((g.y_offset - (win.y_offset + GARRISON_WINDOW_PANE_HEIGHT_M)).abs() < 1e-4);
    }
    assert_eq!(seen.len() as u32, b.broken_windows.count_ones());
    assert!(shots.len() > seen.len(), "many shots, few panes");
    assert!(
        w.last_glass_breaks.iter().all(|g| g.building_id == 9102),
        "cleared every tick"
    );
}

#[test]
fn garrisoned_hmg_fires_from_a_window() {
    let mut w = duel(Faction::Soviet, Faction::Wehrmacht);
    house(&mut w, 9103, 0.0, -60.0);
    let mg = w.spawn_squad(0, SquadRole::MachineGun).unwrap();
    garrison_now(&mut w, 0, mg, 9103);
    let foe = w.spawn_squad(1, SquadRole::LineInfantry).unwrap();
    put(&mut w, foe, 25.0, -60.0);
    w.squads.get_mut(&foe).unwrap().hold_fire = true;
    let windows = wb(&w, 9103).window_slots();
    let mut fired = 0;
    let mut glass = 0;
    for _ in 0..(12 * SIM_TICK_HZ) {
        w.step();
        glass += w.last_glass_breaks.len();
        let shots: Vec<ShotEvent> = w
            .last_shots
            .iter()
            .copied()
            .filter(|s| s.team == 0)
            .collect();
        for s in &shots {
            let win = windows
                .iter()
                .find(|w| dist_sq(w.x, w.z, s.from.0, s.from.1) < 1e-4)
                .expect("from a window");
            assert_eq!(
                win.face,
                garrison::house_breaches::BREACH_EAST,
                "the east windows face the target"
            );
        }
        if !shots.is_empty() && fired == 0 {
            // The window-occupant view puts the gunner at the east window he fires from.
            let occ = w.garrison_window_occupants(9103);
            assert!(!occ.is_empty());
            assert_eq!(occ[0].0, mg);
            assert_eq!(occ[0].1.face, garrison::house_breaches::BREACH_EAST);
            assert!(occ[0].2, "the gunner is firing");
            assert!(
                occ[1..].iter().all(|o| o.0 == mg),
                "the crew at the other windows"
            );
        }
        fired += shots.len();
    }
    assert!(fired > 0, "the garrisoned MG fired");
    assert!(glass > 0);
}

#[test]
fn a_blast_shatters_the_windows_facing_it() {
    let mut w = duel(Faction::Soviet, Faction::Wehrmacht);
    house(&mut w, 9104, 0.0, -60.0);
    // A shell bursting 4 m off the south wall.
    w.damage_world_buildings_near(0.0, -67.0, 60.0, None);
    let b = wb(&w, 9104).clone();
    assert!(!w.last_glass_breaks.is_empty(), "glass flew");
    let windows = b.window_slots();
    for win in windows.iter().filter(|w| w.is_broken(&b)) {
        let (nx, nz) = win.normal();
        assert!(
            (0.0 - win.x) * nx + (-67.0 - win.z) * nz > 0.0,
            "slot {} faces the blast",
            win.slot
        );
    }
    assert!(
        windows
            .iter()
            .any(|w| w.face == BREACH_SOUTH && w.is_broken(&b))
    );
    assert!(
        windows
            .iter()
            .filter(|w| w.face == BREACH_NORTH)
            .all(|w| !w.is_broken(&b)),
        "the far wall's glass holds"
    );
    // The same panes never break twice.
    let before = w.last_glass_breaks.len();
    w.damage_world_buildings_near(0.0, -67.0, 60.0, None);
    assert_eq!(w.last_glass_breaks.len(), before);

    // A real grenade through the whole tick.
    house(&mut w, 9105, 40.0, -60.0);
    w.grenades.push(ActiveGrenade {
        id: 77,
        owner_team: 1,
        start_x: 40.0,
        start_z: -45.0,
        target_x: 40.0,
        target_z: -55.5,
        fuse_total: 0.5,
        fuse_remaining: 0.5,
        payload: GrenadePayload::Blast,
        source_player: 1,
        source_name: "test".into(),
        source_role: SquadRole::LineInfantry,
        source_mortar: false,
        source_squad: None,
    });
    let mut glass = Vec::new();
    for _ in 0..(2 * SIM_TICK_HZ) {
        w.step();
        glass.extend(
            w.last_glass_breaks
                .iter()
                .copied()
                .filter(|g| g.building_id == 9105),
        );
    }
    assert!(!glass.is_empty(), "the grenade broke glass");
    assert!(
        glass.iter().all(|g| g.z > -60.0),
        "on the north side it landed on"
    );
}

#[test]
fn window_occupants_spread_rifles_over_visible_windows() {
    let mut w = duel(Faction::Soviet, Faction::Wehrmacht);
    house(&mut w, 9106, 0.0, -60.0);
    let con = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    garrison_now(&mut w, 0, con, 9106);
    let models = w.squads[&con].models as usize;
    let occ = w.garrison_window_occupants(9106);
    let windows = wb(&w, 9106).window_slots();
    assert_eq!(occ.len(), models.min(windows.len()));
    let slots: BTreeSet<u8> = occ.iter().map(|o| o.1.slot).collect();
    assert_eq!(slots.len(), occ.len(), "one soldier per window");
    assert!(occ.iter().all(|o| o.0 == con && !o.2), "nobody fires yet");
    let faces: BTreeSet<u8> = occ.iter().map(|o| o.1.face).collect();
    assert!(faces.len() >= 3, "spread around the walls: {faces:?}");

    // An enemy to the north pulls the first soldiers to the north windows.
    let foe = w.spawn_squad(1, SquadRole::LineInfantry).unwrap();
    put(&mut w, foe, 0.0, -30.0);
    let occ = w.garrison_window_occupants(9106);
    assert_eq!(occ[0].1.face, BREACH_NORTH);
    assert!(
        w.garrison_window_occupants(4040).is_empty(),
        "unknown house"
    );
}

// ---- 4. Under attack --------------------------------------------------------------------

#[test]
fn last_damaged_tick_marks_only_hostile_fire() {
    let mut w = duel(Faction::Soviet, Faction::Wehrmacht);
    let shooter = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    let target = w.spawn_squad(1, SquadRole::LineInfantry).unwrap();
    put(&mut w, shooter, 0.0, -60.0);
    put(&mut w, target, 0.0, -40.0);
    w.squads.get_mut(&target).unwrap().hold_fire = true;
    let hp0 = w.squads[&target].total_hp();
    for _ in 0..(10 * SIM_TICK_HZ) {
        w.step();
    }
    assert!(w.squads[&target].total_hp() < hp0, "the shooter hit");
    assert!(
        w.squads[&shooter].last_combat_tick.is_some(),
        "the shooter is in combat"
    );
    assert_eq!(
        w.squad_last_damaged_tick(shooter),
        None,
        "firing unopposed is not being attacked"
    );
    let hit = w
        .squad_last_damaged_tick(target)
        .expect("the target was attacked");
    assert!(hit <= w.tick && hit > 0);
    assert_eq!(w.squad_last_damaged_tick(987_654), None);
}

// ---- 5. Maxim bursts --------------------------------------------------------------------

/// JD: the Maxim looked silent. A set-up Maxim on an enemy squad in its arc fires a burst
/// every cycle, every round from its own position.
#[test]
fn set_up_maxim_fires_every_burst_cycle_from_its_position() {
    let mut w = duel(Faction::Soviet, Faction::Wehrmacht);
    let maxim = w.spawn_squad(0, SquadRole::MachineGun).unwrap();
    {
        let sq = w.squads.get_mut(&maxim).unwrap();
        sq.retail_squad = "m1910_maxim_heavy_machine_gun_squad_mp".into();
    }
    put(&mut w, maxim, 0.0, -60.0);
    {
        let sq = w.squads.get_mut(&maxim).unwrap();
        sq.facing_yaw = 0.0;
        sq.turret_yaw = 0.0;
        sq.setup_progress = 1.0;
    }
    let foe = w.spawn_squad(1, SquadRole::LineInfantry).unwrap();
    put(&mut w, foe, 0.0, -32.0);
    {
        let sq = w.squads.get_mut(&foe).unwrap();
        sq.hold_fire = true;
        sq.max_models = 50;
    }
    let weapon = w.squads[&maxim].weapon.clone();
    let mut fire_ticks = Vec::new();
    for _ in 0..(30 * SIM_TICK_HZ) {
        w.step();
        let (mx, mz) = (w.squads[&maxim].x, w.squads[&maxim].z);
        // Spare crewmen's sidearm shots (Milestone 35) leave their own soldiers.
        let crew: Vec<usize> = w.last_crew_shots.iter().map(|c| c.shot_index).collect();
        let gun_shots = || {
            w.last_shots
                .iter()
                .enumerate()
                .filter(|(i, s)| s.team == 0 && !crew.contains(i))
                .map(|(_, s)| s)
        };
        let mine: Vec<&ShotEvent> = gun_shots()
            .filter(|s| dist_sq(s.from.0, s.from.1, mx, mz) < 0.05 * 0.05)
            .collect();
        assert!(
            gun_shots().all(|s| dist_sq(s.from.0, s.from.1, mx, mz) < 0.05 * 0.05),
            "every round leaves the Maxim itself"
        );
        if !mine.is_empty() {
            fire_ticks.push(w.tick);
        }
        if w.squads.get(&foe).is_none_or(|s| s.models == 0) {
            break;
        }
    }
    assert!(!fire_ticks.is_empty(), "the Maxim fired");
    // Bursts: runs of firing ticks split by the cooldown/reload gap.
    let mut bursts = 1;
    let mut longest_gap = 0u64;
    for pair in fire_ticks.windows(2) {
        let gap = pair[1] - pair[0];
        if gap > 2 {
            bursts += 1;
            longest_gap = longest_gap.max(gap);
        }
    }
    let cycle = weapon.aim_time_secs
        + weapon.cooldown_secs
        + weapon.reload_secs
        + weapon.wind_up_secs
        + 2.0;
    assert!(
        bursts >= 3,
        "several bursts ({bursts}) in {} firing ticks",
        fire_ticks.len()
    );
    assert!(
        (longest_gap as f32) * SIM_DT <= cycle,
        "no silent stretch longer than a reload cycle ({longest_gap} ticks > {cycle:.1} s)"
    );
}

// ---- 6. Grenade ground fuses ------------------------------------------------------------

fn thrown(payload: GrenadePayload, fuse: f32) -> ActiveGrenade {
    ActiveGrenade {
        id: 900,
        owner_team: 1,
        start_x: 0.0,
        start_z: -50.0,
        target_x: 0.0,
        target_z: -62.0,
        fuse_total: fuse,
        fuse_remaining: fuse,
        payload,
        source_player: 1,
        source_name: "test".into(),
        source_role: SquadRole::LineInfantry,
        source_mortar: false,
        source_squad: None,
    }
}

#[test]
fn frags_land_then_tick_their_ground_fuse_while_molotovs_and_rifle_grenades_burst_on_impact() {
    let frag = thrown(GrenadePayload::Blast, FRAG_GRENADE_FUSE_SECS);
    assert!((frag.ground_fuse_secs() - FRAG_GRENADE_DELAY_SECS).abs() < 1e-4);
    assert!((frag.flight_secs() - 0.97).abs() < 1e-3);
    let rg42 = thrown(GrenadePayload::Blast, SOVIET_FRAG_FUSE_SECS);
    assert!((rg42.ground_fuse_secs() - SOVIET_FRAG_DELAY_SECS).abs() < 1e-4);
    let bundle = thrown(GrenadePayload::BundleGrenade, FRAG_GRENADE_FUSE_SECS);
    assert!((bundle.ground_fuse_secs() - 1.25).abs() < 1e-4);
    let satchel = thrown(
        GrenadePayload::SatchelCharge,
        SATCHEL_FLIGHT_SECS + SATCHEL_FUSE_SECS,
    );
    assert!((satchel.ground_fuse_secs() - SATCHEL_FUSE_SECS).abs() < 1e-4);
    for g in [
        thrown(GrenadePayload::Molotov, MOLOTOV_FLIGHT_SECS),
        thrown(GrenadePayload::RifleGrenade, RIFLE_GRENADE_FLIGHT_SECS),
        thrown(GrenadePayload::IncendiaryShell, 1.4),
        thrown(
            GrenadePayload::Shell {
                radius_dm: 40,
                damage: 80,
            },
            1.4,
        ),
    ] {
        assert_eq!(
            g.ground_fuse_secs(),
            0.0,
            "{:?} bursts on impact",
            g.payload
        );
        assert_eq!(g.flight_secs(), g.fuse_total);
    }
    let mut mortar = thrown(GrenadePayload::Blast, FRAG_GRENADE_FUSE_SECS);
    mortar.source_mortar = true;
    assert_eq!(mortar.ground_fuse_secs(), 0.0, "a mortar shell is no frag");

    // Through the tick: in the air for the flight, then lying live on the ground.
    let mut w = duel(Faction::Soviet, Faction::Wehrmacht);
    w.grenades.push(frag);
    w.grenades.push(ActiveGrenade {
        id: 901,
        ..thrown(GrenadePayload::Molotov, MOLOTOV_FLIGHT_SECS)
    });
    let mut landed_frag_ticks = 0;
    let mut airborne_frag_ticks = 0;
    let mut molotov_landed_alive = 0;
    let mut frag_gone_at = None;
    let mut molotov_gone_at = None;
    for t in 1..=(4 * SIM_TICK_HZ) {
        w.step();
        match w.grenades.iter().find(|g| g.id == 900) {
            Some(g) if g.is_landed() => {
                landed_frag_ticks += 1;
                assert_eq!(g.flight_remaining_secs(), 0.0);
            }
            Some(g) => {
                airborne_frag_ticks += 1;
                assert!(g.flight_remaining_secs() > 0.0);
            }
            None if frag_gone_at.is_none() => frag_gone_at = Some(t),
            None => {}
        }
        match w.grenades.iter().find(|g| g.id == 901) {
            Some(g) if g.is_landed() => molotov_landed_alive += 1,
            Some(_) => {}
            None if molotov_gone_at.is_none() => molotov_gone_at = Some(t),
            None => {}
        }
    }
    let hz = SIM_TICK_HZ as f32;
    assert!(
        (airborne_frag_ticks as f32 / hz - 0.97).abs() <= 0.2,
        "airborne {airborne_frag_ticks} ticks"
    );
    assert!(
        (landed_frag_ticks as f32 / hz - FRAG_GRENADE_DELAY_SECS).abs() <= 0.2,
        "on the ground {landed_frag_ticks} ticks"
    );
    let boom = frag_gone_at.expect("the frag went off") as f32 / hz;
    assert!(
        (boom - FRAG_GRENADE_FUSE_SECS).abs() <= 0.2,
        "frag at {boom:.2} s"
    );
    assert!(
        molotov_landed_alive <= 1,
        "a Molotov does not lie on the ground ({molotov_landed_alive})"
    );
    let splash = molotov_gone_at.expect("the Molotov burst") as f32 / hz;
    assert!(
        (splash - MOLOTOV_FLIGHT_SECS).abs() <= 0.2,
        "Molotov at {splash:.2} s"
    );
}

// ---- 7. The stock M5 Half-track -----------------------------------------------------------

/// Retail `m5_halftrack_mp` mounts `m5_halftrack_m2hb_hmg_mp` on `hardpoint_01` from the
/// factory; `m5_halftrack_72k_aa_gun_package_mp` (90 MU) changes it to the quad. Milestone
/// 48 (BUG-007): `receives_attack_commands false` does not switch a hardpoint off (every
/// auto-firing hardpoint carries it), so the fresh M5 fires its M2HB.
#[test]
fn a_fresh_m5_halftrack_has_no_quad_fifty_until_bought() {
    let mut w = duel(Faction::Soviet, Faction::Wehrmacht);
    let m5 = w.spawn_squad(0, SquadRole::Halftrack).unwrap();
    let sq = &w.squads[&m5];
    assert!(sq.is_m5_halftrack());
    assert!(!sq.has_quad_fifty, "no Quad .50 on a fresh M5");
    assert_eq!(sq.quad_fifty_install_secs, 0.0);
    assert!(sq.weapon_online(), "the stock M2HB is live (BUG-007)");
    assert_eq!(sq.weapon.weapon_stem, "m5_halftrack_m2hb_hmg_mp");
    assert!(sq.is_transport_capable(), "it carries a squad");
    assert!(!sq.installed_upgrades().contains(&SquadUpgrade::QuadFifty));
    assert!(
        !sq.weapon.name.to_ascii_lowercase().contains("quad") || sq.weapon.name.contains("fit"),
        "{}",
        sq.weapon.name
    );

    w.apply_commands(
        0,
        &[SimCommand::UpgradeSquad {
            squad_id: m5,
            upgrade: SquadUpgrade::QuadFifty,
        }],
    );
    assert!(
        w.squad_kit(&w.squads[&m5]).is_some(),
        "the retail kit is live"
    );
    assert_eq!(
        w.squads[&m5].pending_upgrade,
        Some(SquadUpgrade::QuadFifty),
        "the kit gate lets the entity upgrade through"
    );
    for _ in 0..((stats::QUAD_FIFTY_INSTALL_SECS / SIM_DT).ceil() as u32 + 2) {
        w.step();
    }
    let sq = &w.squads[&m5];
    assert!(sq.has_quad_fifty && sq.weapon_online(), "bought and fitted");
    assert!(!sq.is_transport_capable(), "the quad takes the troop bay");
}
