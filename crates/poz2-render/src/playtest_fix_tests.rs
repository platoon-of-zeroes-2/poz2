//! The playtest fixes of v0.94 on the client's side, by ticket. What has tests of its own
//! beside its code (options, pings, leaflets, the thrown turret's pose, the light) is not
//! repeated here.
use super::*;
use crate::battlefield_damage_tests::{ecs, field, wired};
use crate::ordnance_flight::RoundPlan;
use crate::qol_tests::{input_app, select, squad, step, world};
use bevy::ecs::world::CommandQueue;
use poz2_sim::combat::burst_fire::BurstRound;
use poz2_sim::{ActiveGrenade, GrenadePayload, SIM_TICK_HZ, ShotEvent};
use std::f32::consts::{FRAC_PI_2, PI};
use std::time::Duration;

fn shot(team: u8, from: (f32, f32), to: (f32, f32), stem: &str) -> ShotEvent {
    ShotEvent {
        from,
        to,
        team,
        is_cannon: false,
        hit: true,
        penetrated: false,
        is_sniper: false,
        sniper_kill: false,
        weapon_stem: stem.into(),
        ..Default::default()
    }
}

/// An S-mine field of the enemy (player 1) with `laid` of its four squares dug in.
fn mined(laid: u8) -> SimWorld {
    let mut w = m20_replay_tests::flat_world(23);
    w.field_defenses.push(poz2_sim::FieldDefense {
        id: 41,
        owner: 1,
        team: 1,
        faction: Faction::Wehrmacht,
        kind: FieldDefenseKind::SMineField,
        x: 10.0,
        z: -6.0,
        yaw: 0.4,
        hp: poz2_sim::SMINE_FIELD_HP,
        max_hp: poz2_sim::SMINE_FIELD_HP,
        build_progress: 1.0,
        build_time_secs: poz2_sim::SMINE_SQUARE_BUILD_SECS,
        fire_cd: 0.0,
        destroyed: false,
        bunker_upgrade: poz2_sim::BunkerUpgrade::None,
        point_index: None,
        squares_built: laid,
        squares_target: poz2_sim::SMINE_FIELD_SQUARES,
        square_mines: vec![poz2_sim::SMINE_MINES_PER_SQUARE; laid as usize],
    });
    w
}

// ---- PT-13: an enemy machine gun's arc --------------------------------------------------

#[test]
fn a_spotted_machine_gun_shows_its_arc_once_it_is_set_up() {
    let mut w = world();
    let mg = squad(&mut w, 1, SquadRole::MachineGun, 0.0, 0.0);
    let at = squad(&mut w, 1, SquadRole::AtGun, 20.0, 0.0);
    let men = squad(&mut w, 1, SquadRole::LineInfantry, 40.0, 0.0);
    for id in [mg, at] {
        let sq = w.squads.get_mut(&id).unwrap();
        (sq.setup_progress, sq.packup_timer_secs) = (1.0, 0.0);
    }
    let arc = |w: &SimWorld, id: SquadId, clicked| enemy_arc_shown(&w.squads[&id], 0, clicked, true);
    let quiet = |w: &SimWorld, id: SquadId, clicked| enemy_arc_shown(&w.squads[&id], 0, clicked, false);
    assert_eq!(quiet(&w, mg, None), None, "\"Selected Only\": nothing until it is clicked");
    assert_eq!(quiet(&w, mg, Some(mg)), Some(EnemyArc::Inspected));
    assert_eq!(arc(&w, mg, None), Some(EnemyArc::Spotted));
    assert_eq!(arc(&w, mg, Some(mg)), Some(EnemyArc::Inspected));
    assert_eq!(enemy_arc_shown(&w.squads[&mg], 1, None, true), None, "an own gun has its own cone");
    assert_eq!((arc(&w, at, None), arc(&w, at, Some(at))), (None, Some(EnemyArc::Inspected)));
    assert_eq!(arc(&w, men, Some(men)), None);
    w.squads.get_mut(&mg).unwrap().packup_timer_secs = 1.0;
    assert_eq!(arc(&w, mg, None), None, "a gun being taken down covers nothing");
    // The outlines are hairlines beside what they enclose.
    assert!(reticle::CONE_LINE_ALPHA < 0.6 && reticle::CONE_SIDE_WIDTH_M < 0.5);
}

// ---- PT-17: an autocannon's burst -------------------------------------------------------

#[test]
fn every_round_of_an_autocannon_burst_is_a_tracer_from_its_barrel() {
    let mut w = wired(Faction::Okw, Faction::Soviet);
    let flak = field(&mut w, 0, "sdkfz_251_17_flak_halftrack_squad_mp", 0.0, 0.0, 0.0);
    let sq = w.squads.get_mut(&flak).unwrap();
    assert!(sq.role.is_vehicle());
    (sq.weapon.is_cannon, sq.weapon.weapon_stem) = (true, "test_flak_20mm".into());
    let row = |follow_up| BurstRound { shot_index: 0, squad_id: flak, model_index: 0, rounds: 3, rounds_in_burst: 9, follow_up };
    w.last_shots = vec![shot(0, (0.0, 0.0), (0.0, 30.0), "test_flak_20mm")];
    w.last_burst_rounds = vec![row(true)];
    let (sq, got) = autocannon_burst(&w, &w.last_shots[0], 0).expect("a later tick of the burst is the cannon's");
    assert_eq!((sq.id, got.rounds), (flak, 3));
    let mg = shot(0, (0.0, 0.0), (0.0, 30.0), "test_mg34");
    assert!(autocannon_burst(&w, &mg, 0).is_none(), "its machine gun is not");

    let (muzzle, target) = (Vec3::new(0.0, 2.0, 2.0), Vec3::new(0.0, 0.7, 30.0));
    for (follow_up, tracers) in [(true, 3), (false, 2)] {
        let mut ecs = World::new();
        let mut queue = CommandQueue::default();
        let class = rounds_in_flight::ShellClass::of_bore(20.0);
        spawn_autocannon_rounds(
            &mut Commands::new(&mut queue, &ecs),
            &SharedAssets::default(),
            &mut CombatVfxState::default(),
            muzzle,
            target,
            class,
            row(follow_up),
        );
        queue.apply(&mut ecs);
        let mut q = ecs.query::<(&TracerRound, &AutocannonRound)>();
        let mut leaves: Vec<f32> = q.iter(&ecs).map(|(t, _)| -t.age).collect();
        assert!(q.iter(&ecs).all(|(t, _)| t.from == muzzle && t.to.distance(target) < 2.0));
        leaves.sort_by(f32::total_cmp);
        assert_eq!(leaves.len(), tracers, "the opening round is the cannon's own effect");
        assert!(leaves.windows(2).all(|p| p[1] - p[0] > 0.02) && leaves[tracers - 1] < SIM_DT, "one after another: {leaves:?}");
    }
}

// ---- PT-23: S-mine fields ---------------------------------------------------------------

#[test]
fn placing_a_minefield_shows_its_sixteen_mines_inside_its_edge() {
    let w = m20_replay_tests::flat_world(3);
    let mut ctrl = PlayerControlState { hover_world: Some(Vec3::new(12.0, 0.0, 5.0)), ..default() };
    assert_eq!(minefield_marks::placing_squares(&w, &ctrl), None, "nothing is being placed");
    ctrl.mode = PlacementMode::BuildDefense(FieldDefenseKind::SMineField);
    let squares = minefield_marks::placing_squares(&w, &ctrl).expect("the field under the cursor");
    let mines = minefield_marks::placing_mines(&squares);
    assert_eq!((squares.len(), mines.len()), (4, 16));
    let edge = minefield_marks::placing_corners(&squares).unwrap();
    for (i, &(x, z)) in mines.iter().enumerate() {
        let turns = (0..4).map(|k| (edge[(k + 1) % 4] - edge[k]).perp_dot(Vec2::new(x, z) - edge[k]));
        let turns: Vec<f32> = turns.collect();
        assert!(turns.iter().all(|t| *t > 0.0) || turns.iter().all(|t| *t < 0.0), "mine {i} lies outside: {turns:?}");
        assert!(mines[..i].iter().all(|m| (m.0 - x).hypot(m.1 - z) > 0.5), "mine {i} has its own place");
    }
}

#[test]
fn a_minefield_is_marked_for_its_own_side_and_for_no_enemy_until_it_is_found() {
    let mut w = mined(3);
    let own = minefield_marks::mine_marks(&w, Some(1));
    let laid = own.iter().filter(|m| m.alpha > 0.3).count();
    assert_eq!((own.len(), laid), (16, 12), "a square still to be dug is fainter");
    assert!(own.iter().all(|m| !m.hostile && m.alpha < 0.5), "a ghost, not a mine");
    assert_eq!(minefield_marks::mine_marks(&w, Some(0)), vec![]);
    let d = w.field_defenses[0].clone();
    let sign = |w: &SimWorld, team| mine_sign_shown(w, &MineViewer::new(w, team), &d, d.x, d.z);
    assert!(sign(&w, Some(1)) && sign(&w, None));
    assert!(!sign(&w, Some(0)), "its signs give nothing away through the fog");

    // Somebody comes near enough to read the signs. The mines stay hidden from him.
    let scout = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    let sq = w.squads.get_mut(&scout).unwrap();
    (sq.x, sq.z) = (d.x - 18.0, d.z);
    assert!(sign(&w, Some(0)));
    assert_eq!(minefield_marks::mine_marks(&w, Some(0)), vec![]);
}

// ---- PT-24: the Stuka's strafe ----------------------------------------------------------

#[test]
fn a_strafing_stuka_is_on_its_run_in_when_the_call_goes_out_and_fires_on_time() {
    let spec = poz2_sim::commanders::directional_air_strikes::directional_air_strike("stuka_aerial_superiority_close_air_support")
        .expect("the Stuka's close air support");
    assert_eq!(spec.first_impact_secs(), 3.5);
    let mut w = world();
    w.launch_directional_strike(0, spec, spec.ability, (0.0, 0.0), 0.6);
    let s = battle_fx::StrikeSnapshot::of(&w.active_directional_strikes()[0]);
    assert_eq!(s.first, spec.first_impact_secs(), "the effects follow the sim's first round");
    assert!((0.0..s.first).contains(&s.opens_secs()), "it opens fire at {}", s.opens_secs());
    assert!(s.along(0.0) < -60.0, "still far out: {} m", s.along(0.0));
    assert!(s.along(s.opens_secs()) < 0.0, "it fires at what is ahead of it");
}

// ---- PT-25: a click on another squad always selects it ----------------------------------

const CLICK: (f32, f32) = (30.0, 10.0);

/// Player 0's infantry at the cursor and a selected one elsewhere.
fn two_squads(other: SquadRole) -> (SimWorld, SquadId, SquadId) {
    let mut w = world();
    let under = squad(&mut w, 0, SquadRole::LineInfantry, CLICK.0, CLICK.1);
    let selected = squad(&mut w, 0, other, -30.0, 10.0);
    (w, under, selected)
}

fn mouse(app: &mut App) -> Mut<'_, ButtonInput<MouseButton>> {
    app.world_mut().resource_mut::<ButtonInput<MouseButton>>()
}

fn click(app: &mut App) {
    mouse(app).press(MouseButton::Left);
    app.update();
    mouse(app).clear();
    mouse(app).release(MouseButton::Left);
    app.update();
    mouse(app).clear();
    app.update();
}

fn selected(app: &App) -> Vec<SquadId> {
    app.world().resource::<PlayerControlState>().selected.iter().copied().collect()
}

#[test]
fn no_leftover_state_swallows_a_click_on_another_squad() {
    type Setup = (&'static str, SquadRole, fn(&mut PlayerControlState, SquadId));
    let leftovers: [Setup; 5] = [
        ("nothing", SquadRole::LineInfantry, |_, _| {}),
        ("a box drag whose release was lost", SquadRole::LineInfantry, |c, _| {
            (c.drag_start, c.drag_current) = (Some(Vec2::new(40.0, 40.0)), Some(Vec2::new(60.0, 60.0)));
        }),
        ("a facing drag whose release was lost", SquadRole::LineInfantry, |c, _| c.rmb_press_px = Some(Vec2::ZERO)),
        ("an aim nobody is left to carry out", SquadRole::LineInfantry, |c, _| {
            c.selected.clear();
            c.mode = PlacementMode::Grenade;
        }),
        ("a target weak point armed for a tank", SquadRole::LightTank, |c, _| c.arm_target_weak_point = true),
    ];
    for (what, role, leave) in leftovers {
        let (w, under, other) = two_squads(role);
        let mut ctrl = select(&[other]);
        leave(&mut ctrl, other);
        let mut app = input_app(w, ctrl, CLICK);
        click(&mut app);
        assert_eq!(selected(&app), vec![under], "{what}");
        let ctrl = app.world().resource::<PlayerControlState>();
        assert!(ctrl.mode == PlacementMode::Normal && !ctrl.arm_target_weak_point && ctrl.drag_start.is_none(), "{what}");
    }
}

#[test]
fn a_selection_let_go_over_the_interface_still_selects_and_none_starts_there() {
    let (w, under, other) = two_squads(SquadRole::LineInfantry);
    let mut app = input_app(w, select(&[other]), CLICK);
    let busy = |app: &mut App, on| app.world_mut().resource_mut::<PlayerControlState>().ui_pointer_busy = on;
    mouse(&mut app).press(MouseButton::Left);
    app.update();
    mouse(&mut app).clear();
    busy(&mut app, true);
    mouse(&mut app).release(MouseButton::Left);
    app.update();
    mouse(&mut app).clear();
    assert_eq!(selected(&app), vec![under], "begun on the battlefield, finished over the HUD");

    app.world_mut().resource_mut::<PlayerControlState>().selected = [other].into_iter().collect();
    busy(&mut app, true);
    click(&mut app);
    assert_eq!(selected(&app), vec![other], "a click on the HUD picks nothing behind it");
    busy(&mut app, false);
    click(&mut app);
    assert_eq!(selected(&app), vec![under], "and leaves nothing behind that blocks the next");
}

// ---- PT-26: minimum range ---------------------------------------------------------------

#[test]
fn an_aimed_mortar_draws_its_dead_zone_inside_its_reach() {
    let mut w = world();
    let mortar = w.squads.keys().copied().max().unwrap_or(0);
    let id = squad(&mut w, 0, SquadRole::Mortar, 0.0, 0.0);
    assert_ne!(mortar, id);
    let mut ctrl = select(&[id]);
    assert!(input::barrage_aim_bounds(&w, 0, &ctrl).is_empty(), "nothing is aimed");
    ctrl.mode = PlacementMode::AttackGround;
    let bounds = input::barrage_aim_bounds(&w, 0, &ctrl);
    let [b] = bounds.as_slice() else { panic!("one tube, one reach: {}", bounds.len()) };
    assert!(b.min > 1.0 && b.max > b.min * 2.0, "{}..{}", b.min, b.max);
    assert!(input::cursor_inside_min_range(&w, 0, &ctrl, b.from.0 + b.min * 0.5, b.from.1));
    assert!(!input::cursor_inside_min_range(&w, 0, &ctrl, b.from.0 + b.min * 1.5, b.from.1));

    let flat = |_: f32, _: f32| 0.0;
    let mut ink = ReticleCanvas::default();
    ink.dead_zone(&flat, Vec2::ZERO, b.min);
    assert!(ink.batches.contains_key(&reticle::ReticleSprite::RingRed));
    let mut none = ReticleCanvas::default();
    none.dead_zone(&flat, Vec2::ZERO, 0.0);
    assert!(none.batches.is_empty(), "no circle for what reaches its own feet");
}

// ---- PT-27: a tank faces the way it was dragged -----------------------------------------

#[test]
fn a_dragged_facing_brings_a_tank_round_even_a_short_way_behind_it() {
    let mut w = world();
    let tank = squad(&mut w, 0, SquadRole::LightTank, CLICK.0, CLICK.1 + 9.0);
    // Its nose points away from where it is sent: a plain order this short backs it up.
    w.squads.get_mut(&tank).unwrap().facing_yaw = 0.0;
    let mut app = input_app(w, select(&[tank]), CLICK);
    mouse(&mut app).press(MouseButton::Right);
    app.update();
    mouse(&mut app).clear();
    for x in [700.0, 800.0] {
        let mut windows = app.world_mut().query::<&mut Window>();
        windows.single_mut(app.world_mut()).unwrap().set_cursor_position(Some(Vec2::new(x, 360.0)));
        app.update();
    }
    mouse(&mut app).release(MouseButton::Right);
    app.update();
    let ordered = app.world().resource::<PlayerControlState>().order_facing;
    let ((x, z), yaw) = ordered.expect("the order carries the heading that was dragged");
    assert!((x - CLICK.0).hypot(z - CLICK.1) < 1.5, "it goes where the button went down: {x} {z}");
    step(&mut app, 25 * SIM_TICK_HZ as usize);
    let sq = &app.world().resource::<SimResource>().world.squads[&tank];
    let off = (sq.facing_yaw - yaw + PI).rem_euclid(2.0 * PI) - PI;
    assert!((sq.x - x).hypot(sq.z - z) < 3.0, "it stands at {} {}", sq.x, sq.z);
    assert!(off.abs() < 0.15, "its nose is {off} rad off the arrow");
}

#[test]
fn the_drawn_hull_points_its_nose_along_the_arrow() {
    for face in [0.0, 0.7, FRAC_PI_2, -2.4] {
        let line = hull_facing_outline((3.2, 1.6), (5.0, -4.0), face);
        let nose = line[3] - Vec2::new(5.0, -4.0);
        assert!(nose.distance(Vec2::new(face.sin(), face.cos()) * 3.2) < 1e-4, "{face}: {nose}");
        // The front is the pointed end: the tail is a straight edge across.
        assert!((line[0] - line[1]).length() > 3.0 && (line[2] - line[4]).length() > 3.0);
        assert!((line[1] - line[0]).dot(nose).abs() < 1e-3);
    }
}

// ---- PT-30 / PT-35: out of the tube, up and over ----------------------------------------

/// A round `sq` has just fired at a point `range` metres ahead of it.
fn lobbed(sq: &poz2_sim::Squad, range: f32, secs: f32) -> ActiveGrenade {
    ActiveGrenade {
        id: 900,
        owner_team: sq.team,
        start_x: sq.x,
        start_z: sq.z,
        target_x: sq.x + sq.facing_yaw.sin() * range,
        target_z: sq.z + sq.facing_yaw.cos() * range,
        fuse_total: secs,
        fuse_remaining: secs,
        payload: GrenadePayload::Shell { radius_dm: 30, damage: 40 },
        source_player: sq.owner,
        source_name: sq.display_name.clone(),
        source_role: sq.role,
        source_mortar: true,
        source_squad: Some(sq.id),
    }
}

#[test]
fn a_lobbed_round_leaves_the_drawn_muzzle_and_flies_a_whole_arc() {
    for (faction, sbps, ahead) in [
        (Faction::Wehrmacht, "mortar_team_81mm_mp", 0.0),
        (Faction::Okw, "le_ig_18_inf_support_gun_squad_mp", 0.9),
    ] {
        let mut w = wired(faction, Faction::Soviet);
        let id = field(&mut w, 0, sbps, 0.0, -40.0, 0.3);
        let sq = w.squads[&id].clone();
        let ((mx, mz), height) = tube_muzzle_of(&sq).unwrap_or_else(|| panic!("{sbps} has a tube"));
        let fwd = Vec2::new(sq.facing_yaw.sin(), sq.facing_yaw.cos());
        let reach = (Vec2::new(mx, mz) - Vec2::new(sq.x, sq.z)).dot(fwd);
        assert!(reach > ahead, "{sbps}: the muzzle is {reach} m ahead of the crew's middle");
        assert!((0.5..2.2).contains(&height), "{sbps}: {height} m up");

        let secs = 6.0;
        let g = lobbed(&sq, 60.0, secs);
        let plan = RoundPlan::in_world(&w, &g).expect("an indirect round");
        assert_eq!(plan.tube(), Some(((mx, mz), height)), "{sbps}");
        let leaves = secs - plan.launch_after_secs().unwrap_or(0.0);
        let first = plan.pose(leaves - 0.01).0;
        assert!((first.x - mx).hypot(first.z - mz) < 1.5, "{sbps}: it begins at {} {}", first.x, first.z);
        let path: Vec<ShellPose> = (0..=60).map(|i| plan.pose(leaves * (1.0 - i as f32 / 60.0)).0).collect();
        let (top, peak) = path.iter().enumerate().map(|(i, p)| (i, p.lift)).max_by(|a, b| a.1.total_cmp(&b.1)).unwrap();
        assert!(peak > 12.0, "{sbps}: only {peak} m up");
        assert!((12..=48).contains(&top), "{sbps}: up and down again, not dropped from its top ({top})");
        assert!(path[..top].windows(2).all(|p| p[1].lift >= p[0].lift - 1e-3), "{sbps}: it climbs all the way up");
        let seen = path.iter().filter(|p| p.visible).count();
        assert!(seen >= 55, "{sbps}: in sight for {seen} of 61 moments");
        let end = path.last().unwrap();
        assert!((end.x - g.target_x).hypot(end.z - g.target_z) < 1.0);
    }
}

#[test]
fn a_mortar_whine_swells_out_of_nothing_and_never_piles_up() {
    // Retail's loop: a second and a half of full-scale hiss.
    let rate = 44_100u32;
    let mut seed = 1u32;
    let mut wav = Vec::new();
    let n = rate * 3 / 2;
    for part in [&b"RIFF"[..], &(36 + n * 2).to_le_bytes(), b"WAVEfmt ", &16u32.to_le_bytes(), &1u16.to_le_bytes(), &1u16.to_le_bytes()] {
        wav.extend_from_slice(part);
    }
    for part in [&rate.to_le_bytes()[..], &(rate * 2).to_le_bytes(), &2u16.to_le_bytes(), &16u16.to_le_bytes(), b"data", &(n * 2).to_le_bytes()] {
        wav.extend_from_slice(part);
    }
    for _ in 0..n {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        wav.extend_from_slice(&((seed >> 16) as i16).to_le_bytes());
    }
    let shaped = audio::shape_mortar_whine(&wav).expect("shaped");
    let s: Vec<f32> = shaped[44..].as_chunks::<2>().0.iter().map(|b| f32::from(i16::from_le_bytes(*b)) / 32768.0).collect();
    let rms = |c: &[f32]| 20.0 * ((c.iter().map(|v| v * v).sum::<f32>() / c.len() as f32).sqrt().max(1e-6)).log10();
    let quarters: Vec<f32> = s.chunks_exact(rate as usize / 4).map(rms).collect();
    let loudest = quarters.iter().copied().fold(f32::MIN, f32::max);
    assert!(quarters[0] < loudest - 15.0, "it begins next to silent: {quarters:?}");
    // White noise is held a little lower than that by its peaks; it is never louder.
    let over = loudest - audio::MORTAR_WHINE_PEAK_RMS_DB;
    assert!((-4.0..=0.5).contains(&over), "{loudest} dB");
    assert!(s.iter().all(|v| v.abs() < 0.75));
    assert!(audio::shape_mortar_whine(b"not a sound").is_none());

    let mut last = [None, None];
    let started = (0..40).filter(|i| audio::ordnance::whine_allowed(&mut last, *i as f32 * 0.05)).count();
    assert!((2..=4).contains(&started), "a salvo of forty in two seconds: {started} whines");
}

// ---- PT-31: "It's an HMG!" --------------------------------------------------------------

#[test]
fn only_a_heavy_machine_gun_is_called_one() {
    let mut w = world();
    let us = squad(&mut w, 0, SquadRole::LineInfantry, 0.0, 0.0);
    let men = squad(&mut w, 1, SquadRole::LineInfantry, 0.0, 25.0);
    let mg = squad(&mut w, 1, SquadRole::MachineGun, 25.0, 0.0);
    let hmg = |w: &mut SimWorld, s: ShotEvent| {
        w.last_shots = vec![s];
        audio::hmg_firing_on(w, &w.squads[&us])
    };
    let at = |w: &SimWorld, id: SquadId| (w.squads[&id].x, w.squads[&id].z);
    let (rifles, gun) = (at(&w, men), at(&w, mg));
    assert!(!hmg(&mut w, shot(1, rifles, (0.0, 0.0), "")), "rifle fire is rifle fire");
    assert!(hmg(&mut w, shot(1, gun, (0.0, 0.0), "")));
    assert!(!hmg(&mut w, shot(1, gun, (0.0, 40.0), "")), "it fires at somebody else");
    assert!(!hmg(&mut w, shot(0, gun, (0.0, 0.0), "")), "our own");
}

// ---- PT-32, PT-33 -----------------------------------------------------------------------

#[test]
fn cover_dots_are_no_wider_than_a_man() {
    assert!((0.18..=0.28).contains(&COVER_DOT_RADIUS_M));
}

#[test]
fn a_capture_ring_fills_to_the_last_moment_and_never_goes_white_before_it_changes_hands() {
    let mut pt = poz2_sim::CapturePoint {
        id: 1,
        kind: poz2_sim::PointKind::Fuel,
        x: 0.0,
        z: 0.0,
        sector_id: 0,
        owner_team: None,
        capture_progress: 0.0,
        capturing_team: Some(0),
        contested: false,
    };
    for p in [0.1, 0.5, 0.99, 0.995, 0.999, 1.0] {
        pt.capture_progress = p;
        assert_eq!(capture_ring_sweep(&pt), p, "still the taker's colour at {p}");
    }
    pt.owner_team = Some(0);
    assert_eq!(capture_ring_sweep(&pt), 0.0, "taken: the ring itself has the colour now");
    pt.contested = true;
    assert_eq!(capture_ring_sweep(&pt), 1.0);
}

// ---- PT-36: a tossed turret, and a small shell's burst ----------------------------------

#[test]
fn a_tossed_turret_stays_on_the_ground_beside_its_wreck() {
    let mut w = wired(Faction::Soviet, Faction::Wehrmacht);
    let wreck = poz2_sim::TankWreck {
        id: 5,
        faction: Faction::Wehrmacht,
        role: SquadRole::LightTank,
        display_name: "Ostwind".into(),
        x: 60.0,
        z: 3.0,
        yaw: 0.8,
        retail_squad: "ostwind_squad_mp".into(),
    };
    w.wrecks.clear();
    let mut ecs = ecs(w, FogPov::Team0Blue);
    let kind = UnitArtKind::for_retail_squad(wreck.faction.code(), wreck.role, &wreck.retail_squad, &wreck.display_name);
    let half = (Vec3::new(-1.45, 0.0, -3.0), Vec3::new(1.45, 1.7, 3.0));
    let turret = units::TurretShape { pivot: Vec3::new(0.0, 1.6, 0.2), min: Vec3::new(-1.1, 0.0, -1.2), max: Vec3::new(1.1, 1.0, 1.2) };
    let mut lib = ecs.resource_mut::<UnitRenderLibrary>();
    lib.turrets.insert(kind, turret);
    lib.bounds.insert(kind, half);
    let mut frame = Schedule::default();
    frame.add_systems((sync_sim_wrecks_and_craters, seat_wrecks_in_craters, battle_fx::animate_tank_destruction).chain());
    // The field is drawn once before the tank dies on it.
    frame.run(&mut ecs);
    ecs.resource_mut::<SimResource>().world.wrecks.push(wreck.clone());
    let mut highest = f32::MIN;
    let mut fly = |ecs: &mut World, secs: f32| {
        for _ in 0..(secs * 20.0) as usize {
            ecs.resource_mut::<Time>().advance_by(Duration::from_millis(50));
            frame.run(ecs);
            let mut q = ecs.query::<(&TossedTurret, &Transform)>();
            for (_, tf) in q.iter(ecs) {
                highest = highest.max(tf.translation.y);
            }
        }
        let mut q = ecs.query::<(&TossedTurret, &Transform)>();
        q.iter(ecs).map(|(_, tf)| *tf).collect::<Vec<_>>()
    };
    let down = fly(&mut ecs, 6.0);
    let [rest] = down.as_slice() else { panic!("one turret: {}", down.len()) };
    // Off to the side of the hull, and lower than the ring it sat on.
    let off = Vec2::new(rest.translation.x - wreck.x, rest.translation.z - wreck.z);
    let across = off.dot(Vec2::new(wreck.yaw.cos(), -wreck.yaw.sin())).abs();
    assert!(across > half.1.x + turret.max.x, "{across} m to the side of the hull's middle");
    assert!(rest.translation.y < turret.pivot.y, "it lies on the ground: {}", rest.translation.y);
    let later = fly(&mut ecs, 60.0);
    assert_eq!(later, vec![*rest], "and there it stays");
    ecs.resource_mut::<SimResource>().world.wrecks.clear();
    assert!(fly(&mut ecs, 0.1).is_empty(), "it goes with the wreck");
    assert!(highest > 3.0, "it was thrown up {highest} m first");
}

/// The first wreck from id `from` on whose ammunition did (`cooked`) or did not go up.
fn wreck_that(cooked: bool, from: u32) -> poz2_sim::TankWreck {
    let id = (from..).find(|&id| tank_wrecks::FirePlan::of(id, cooked) == tank_wrecks::WreckLook::of(id, None, None).fire).unwrap();
    poz2_sim::TankWreck {
        id,
        faction: Faction::Wehrmacht,
        role: SquadRole::LightTank,
        display_name: "Ostwind".into(),
        x: 60.0,
        z: 3.0,
        yaw: 0.8,
        retail_squad: "ostwind_squad_mp".into(),
    }
}

#[test]
fn a_tank_that_only_burned_out_keeps_its_turret() {
    for cooked in [true, false] {
        let mut w = wired(Faction::Soviet, Faction::Wehrmacht);
        let wreck = wreck_that(cooked, 1);
        w.wrecks = vec![wreck.clone()];
        let mut ecs = ecs(w, FogPov::ObserverAll);
        let kind = UnitArtKind::for_retail_squad(wreck.faction.code(), wreck.role, &wreck.retail_squad, &wreck.display_name);
        let [hull, turret, gun] = [1, 2, 3].map(crate::handle_from_u128::<Mesh>);
        let mut lib = ecs.resource_mut::<UnitRenderLibrary>();
        let shape = units::TurretShape { pivot: Vec3::ZERO, min: Vec3::new(-1.1, 1.6, -1.2), max: Vec3::new(1.1, 2.6, 1.2) };
        lib.turrets.insert(kind, shape);
        lib.parts.insert(kind, [&hull, &turret, &gun].map(|m| (m.clone(), Handle::default())).to_vec());
        let roles = [MeshPartKind::Body, MeshPartKind::Turret, MeshPartKind::Barrel];
        lib.part_roles.insert(kind, roles.map(|r| (r, [0.0; 3])).to_vec());
        let mut frame = Schedule::default();
        frame.add_systems(sync_sim_wrecks_and_craters);
        frame.run(&mut ecs);
        let root = |ecs: &mut World, mesh: &Handle<Mesh>| {
            let (mut at, _) = ecs.query::<(Entity, &Mesh3d)>().iter(ecs).find(|(_, m)| m.0 == *mesh).expect("it is drawn");
            while let Some(up) = ecs.get::<ChildOf>(at) {
                at = up.parent();
            }
            at
        };
        let (hull, turret, gun) = (root(&mut ecs, &hull), root(&mut ecs, &turret), root(&mut ecs, &gun));
        assert_eq!(turret, gun, "the gun stays in the turret");
        assert_eq!(hull != turret, cooked, "only burning ammunition takes the turret off");
        assert_eq!(ecs.get::<TossedTurret>(turret).is_some(), cooked);
        ecs.resource_mut::<SimResource>().world.wrecks.clear();
        frame.run(&mut ecs);
        assert_eq!(ecs.query::<&Mesh3d>().iter(&ecs).count(), 0, "all of it goes with the wreck");
    }
}

#[test]
fn a_wreck_burns_only_for_those_who_see_it_and_less_on_low_graphics() {
    use crate::battle_fx::{BuildingFireFxAssets, BuildingFireSheet, BuildingFireSprite};
    use crate::graphics_presets::GraphicsQuality;
    // Sprites of fire and puffs of smoke spawned in each part of the burn: ammunition, smoke, after.
    let burn = |pov: FogPov, quality: GraphicsQuality| {
        let mut w = wired(Faction::Soviet, Faction::Wehrmacht);
        w.wrecks.clear();
        let mut ecs = ecs(w, pov);
        let mesh = vec![Handle::<Mesh>::default()];
        let mats = vec![Handle::<StandardMaterial>::default(); 64];
        ecs.insert_resource(BuildingFireFxAssets {
            frames: BuildingFireSheet::ALL.map(|s| (s, mesh.clone())).into(),
            layouts: Default::default(),
            mats: BuildingFireSheet::ALL.map(|s| (s, mats.clone())).into(),
            sources: Default::default(),
        });
        ecs.insert_resource(GameOptions { graphics_quality: quality, ..default() });
        let mut frame = Schedule::default();
        frame.add_systems((sync_sim_wrecks_and_craters, tank_wrecks::burn_wrecks).chain());
        frame.run(&mut ecs);
        ecs.resource_mut::<SimResource>().world.wrecks.push(wreck_that(true, 1));
        [(0.0, 9.0), (25.0, 40.0), (50.0, 60.0)].map(|(from, to): (f32, f32)| {
            let mut spawned = [0; 2];
            while ecs.resource::<Time>().elapsed_secs() < to {
                ecs.resource_mut::<Time>().advance_by(Duration::from_millis(50));
                frame.run(&mut ecs);
                let new: Vec<(Entity, bool)> = ecs
                    .query::<(Entity, Option<&BuildingFireSprite>, Option<&VolumetricPuff>)>()
                    .iter(&ecs)
                    .filter(|(_, fire, puff)| fire.is_some() || puff.is_some())
                    .map(|(e, fire, _)| (e, fire.is_some()))
                    .collect();
                for (e, fire) in new {
                    ecs.despawn(e);
                    if ecs.resource::<Time>().elapsed_secs() > from {
                        spawned[usize::from(!fire)] += 1;
                    }
                }
            }
            spawned
        })
    };
    let all = burn(FogPov::ObserverAll, GraphicsQuality::High);
    let low = burn(FogPov::ObserverAll, GraphicsQuality::Low);
    println!("high {all:?}, low {low:?} [fire, smoke]");
    assert!(all[0][0] > 200, "the ammunition roars: {all:?}");
    assert!(all[1][0] == 0 && all[1][1] > 15, "then there is only smoke: {all:?}");
    assert_eq!(all[2], [0, 0], "and it goes out");
    assert!(low[0][0] > 0 && low[0][0] * 3 < all[0][0] && low[1][1] * 2 < all[1][1], "{low:?}");
    // The Soviets have nobody near it.
    assert_eq!(burn(FogPov::Team0Blue, GraphicsQuality::High), [[0, 0]; 3], "nothing shows through the fog");
}

#[test]
fn a_small_shells_burst_has_no_flat_ball_of_fire_in_it() {
    let mut w = world();
    let tank = squad(&mut w, 1, SquadRole::LightTank, 0.0, 30.0);
    assert!(w.squads.contains_key(&tank));
    let mut shared = SharedAssets::default();
    shared.vfx_sphere_mesh = crate::handle_from_u128(0x94_01);
    shared.mat_impact_fire = crate::handle_from_u128(0x94_02);
    shared.mat_muzzle_flash = crate::handle_from_u128(0x94_03);
    for penetrated in [true, false] {
        let hit = ShotEvent { is_cannon: true, penetrated, ..shot(0, (0.0, 0.0), (0.0, 30.0), "") };
        let mut ecs = World::new();
        let mut queue = CommandQueue::default();
        let mut vfx = CombatVfxState::default();
        spawn_cannon_impact(&mut Commands::new(&mut queue, &ecs), &shared, &mut vfx, &w, &hit, 0.0, 1.0, None);
        queue.apply(&mut ecs);
        let mut q = ecs.query::<(&Mesh3d, &MeshMaterial3d<StandardMaterial>)>();
        let lit_balls = q
            .iter(&ecs)
            .filter(|(mesh, mat)| mesh.0 == shared.vfx_sphere_mesh && [&shared.mat_impact_fire, &shared.mat_muzzle_flash].contains(&&mat.0))
            .count();
        assert!(q.iter(&ecs).count() >= 2, "something is drawn");
        assert_eq!(lit_balls, 0, "penetrated {penetrated}: an unlit ball is a flat disc from above");
    }
}

// ---- PT-38: the targeting line ----------------------------------------------------------

#[test]
fn the_targeting_line_follows_every_rise_and_hollow() {
    let mut map = fog::tests::flat_map();
    let n = 129usize;
    map.heightfield.cell_size = 2.0;
    (map.heightfield.width, map.heightfield.height) = (n, n);
    map.heightfield.heights =
        (0..n * n).map(|i| 5.0 * ((i % n) as f32 * 0.31).sin() + 3.0 * ((i / n) as f32 * 0.23).cos()).collect();
    (map.heightfield.min_height, map.heightfield.max_height) = (-8.0, 8.0);
    let w = SimWorld::from_map(map, 38);
    let (a, b) = (Vec2::new(-90.0, -40.0), Vec2::new(85.0, 60.0));
    let line = terrain_path_points(&w, a, b, TARGETING_LINE_LIFT_M);
    assert!(line.iter().map(|p| p.y).fold(f32::MIN, f32::max) > 5.0, "there are hills in its way");
    assert!((line[0].xz() - a).length() < 1e-3 && (line.last().unwrap().xz() - b).length() < 1e-3);
    for pair in line.windows(2) {
        for t in [0.0f32, 0.25, 0.5, 0.75] {
            let p = pair[0].lerp(pair[1], t);
            let over = p.y - w.surface_at(p.x, p.z);
            assert!((0.02..0.6).contains(&over), "{over} m over the ground at {} {}", p.x, p.z);
        }
    }
}

// ---- Issue #77: marks on the ground -----------------------------------------------------

#[test]
fn playtest_fix_only_a_selected_squad_is_marked_on_the_ground() {
    let mut w = world();
    let id = squad(&mut w, 0, SquadRole::LineInfantry, 0.0, 0.0);
    let sq = w.squads.get_mut(&id).unwrap();
    sq.cover = poz2_sim::CoverLevel::Heavy;
    sq.suppression = 1.0;
    let marks = squad_ground_marks(sq, true, Some(0));
    assert!(marks.cover.is_some(), "{marks:?}");
    assert_eq!(squad_ground_marks(sq, false, Some(0)), SquadGroundMarks::default(), "nothing under the others");
}

// ---- Issues #86 and #98: every gun of a vehicle for itself ------------------------------

/// A tank with a coaxial, a hull and a pintle gun of one retail weapon, told apart by the
/// hardpoint alone.
fn three_guns() -> (SimWorld, SquadId) {
    use poz2_sim::SecondaryMount as M;
    let mut w = world();
    let id = squad(&mut w, 0, SquadRole::LightTank, 0.0, 0.0);
    let sq = w.squads.get_mut(&id).unwrap();
    let weapon = sq.weapon.clone();
    sq.secondary_weapons = [(2, M::Coaxial), (3, M::Hull), (4, M::Pintle)]
        .map(|(hardpoint, mount)| poz2_sim::VehicleSecondaryWeapon {
            hardpoint,
            mount,
            weapon_stem: "test_mg".into(),
            weapon: weapon.clone(),
            required_upgrade: None,
            cooldown_secs: 0.0,
            mag_remaining: 0,
            parent: None,
            laid_yaw: None,
        })
        .into();
    (w, id)
}

#[test]
fn playtest_fix_a_vehicle_gun_is_known_by_its_hardpoint() {
    use poz2_sim::SecondaryMount as M;
    let (w, id) = three_guns();
    let sq = &w.squads[&id];
    let fired = |shooter_id, hardpoint| ShotEvent { shooter_id, hardpoint, ..shot(0, (0.0, 0.0), (0.0, 30.0), "test_mg") };
    let mounts = [2, 3, 4].map(|hp| shot_vehicle_mount(sq, &fired(Some(id), Some(hp))));
    assert_eq!(mounts, [Some(M::Coaxial), Some(M::Hull), Some(M::Pintle)]);
    // Without a shooter the weapon's name still finds a gun.
    assert_eq!(shot_vehicle_mount(sq, &fired(None, Some(4))), Some(M::Coaxial));
}

#[test]
fn playtest_fix_a_streamed_burst_draws_its_own_rounds() {
    let look = VehicleMgLook { flash_m: 0.5, heavy: false };
    let muzzle = Vec3::new(1.0, 2.0, 3.0);
    let one = vehicle_mg_stream(look, Some(1), &[], muzzle, 0);
    assert_eq!((one.len(), one[0].from), (1, muzzle));
    assert!(vehicle_mg_stream(look, Some(40), &[], muzzle, 0).len() <= VEHICLE_MG_MAX_TRACERS);
    assert_eq!(vehicle_mg_stream(look, None, &[], muzzle, 0).len() as u32, TRACERS_PER_BURST as u32, "an older shot's burst");
    // The Quad .50 goes round its four barrels, each with its own flash.
    let barrels = [0.0, 1.0, 2.0, 3.0].map(|x| Vec3::new(x, 3.0, 0.0));
    let mut fired = std::collections::BTreeSet::new();
    for tick in 0..4 {
        for round in vehicle_mg_stream(look, Some(2), &barrels, muzzle, tick) {
            assert!(barrels.contains(&round.from) && round.flash_m.is_some());
            fired.insert(round.from.x as i32);
        }
    }
    assert_eq!(fired.len(), 4, "every barrel had its turn");
}

/// The shot's barrels are on the turret in front of its ring, two left and two right, and turn
/// with it.
#[test]
fn playtest_fix_live_the_quad_fifty_has_four_barrels_on_its_turret() {
    let Some(vfs) = garrison_render_tests::live_vfs() else { return };
    let path = "data/art/armies/soviet/vehicles/halftrack/halftrack.rgm";
    let kind = UnitArtKind::SovietHalftrack;
    let mut art = units::PreloadedUnitArt::load_targets(&vfs, [(kind, path)]);
    let Some(model) = art.models.remove(&kind) else { return };
    let tips = units::quad_muzzles_of(&model);
    assert_eq!(tips.len(), 4);
    let at: Vec<Vec3> = tips.iter().map(|tip| tip.local(0.0)).collect();
    let pivot = tips[0].turret_pivot.expect("a turret to turn with");
    for (i, tip) in at.iter().enumerate() {
        assert!(tip.z > pivot.z && (tip.x - pivot.x).abs() < 1.5 && (1.5..4.5).contains(&tip.y), "{i}: {tip} about {pivot}");
        let turned = tips[i].local(PI);
        assert!(turned.z < pivot.z, "{i}: {turned} did not turn round {pivot}");
    }
    let sides: Vec<bool> = at.iter().map(|tip| tip.x > pivot.x).collect();
    assert!(sides[0] != sides[1] && sides[2] != sides[3], "left and right in turn: {at:?}");
    assert!((at[0].y - at[1].y).abs() > 0.05, "an upper and a lower pair: {at:?}");
}

// ---- Issue #82: earth, not light --------------------------------------------------------

#[test]
fn playtest_fix_a_light_shell_throws_up_earth_and_never_the_same_twice() {
    use battle_fx::{earth_burst, explosion_fx_recipe};
    use terrain::SurfaceMaterialKind as S;
    use units::ExplosionFxLayer as L;
    let class = poz2_sim::combat::ordnance_classes::OrdnanceClass::CannonShell;
    let burst = |surface, seed| {
        let mut recipe = explosion_fx_recipe(class, 3.0, surface == S::Snow);
        earth_burst(&mut recipe, surface, seed);
        recipe
    };
    for surface in [S::Dirt, S::Mud, S::Snow, S::Stone] {
        let recipe = burst(surface, 0.3);
        let plain = explosion_fx_recipe(class, 3.0, surface == S::Snow);
        assert!(!recipe.layers.iter().any(|l| l.layer == L::Flash), "{surface:?}: no white card");
        assert!(recipe.layers.iter().any(|l| l.layer == L::DirtBlast), "{surface:?}: earth");
        let fire = |r: &battle_fx::ExplosionFxRecipe| {
            r.layers.iter().filter(|l| matches!(l.layer, L::Flash | L::Fireball)).map(|l| l.size_m).fold(0.0, f32::max)
        };
        assert!(fire(&recipe) < fire(&plain) * 0.7, "{surface:?}: a small core");
    }
    let shape = |surface, seed| format!("{:?}", burst(surface, seed).layers);
    let seen: std::collections::BTreeSet<String> = (0..12).map(|i| shape(S::Dirt, i as f32 / 12.0)).collect();
    assert_eq!(seen.len(), 12);
    assert_ne!(shape(S::Mud, 0.3), shape(S::Stone, 0.3));
}

// ---- Issue #68: the game's own words ----------------------------------------------------

/// The ZiS-6 Supply Truck is described in the game's words, not in the M5's.
#[test]
fn playtest_fix_live_the_supply_truck_is_described_in_the_games_words() {
    let Some(vfs) = garrison_render_tests::live_vfs() else { return };
    let db = poz2_sim::stats::ArmyStatsDb::load_from_vfs(&vfs);
    let truck = db.retail_unit_blueprint("zis_6_supply_truck_mp").expect("the truck");
    let words = gui::unit_words(truck);
    assert!(!words.is_empty(), "the game says something of it");
    assert!(!words.join(" ").contains(".50"), "{words:?}");
    assert!(words[0] == truck.help_text.trim() || words[0] == truck.brief_text.trim());
    assert_eq!(gui::join_words([&"One.".to_string(), &" One. ".to_string(), &String::new()]), ["One."]);
}
