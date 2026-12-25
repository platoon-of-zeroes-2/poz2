//! Radio beacons, and the AT gun motion hint, drawn from the sim.
//!
//! * BUG-254 / BUG-260 / BUG-265: `at_gun_motion_hint` reads `Squad::at_gun_motion_state`;
//!   the cone stays on the carriage, only the barrel traverses, the trails lift 14 deg
//!   while tearing down or moving and drop while setting up.
//! * BUG-259: beacons are click-selectable; the card offers Scuttle Beacon (5 s) and Cancel
//!   Scuttle over a countdown; the Pathfinder tile counts `x/3` and refuses at the cap.
//! * BUG-264: enemy camouflaged beacons stay hidden until uncovered; friendly camouflaged
//!   beacons draw at 0.42 alpha.
//! * BUG-256: the US Forces Major research tile shows on the Platoon and Company posts.

use super::*;
use poz2_sim::abilities::radio_beacons::{BEACON_LIMIT_MESSAGE, BEACON_SCUTTLE_SECS};
use poz2_sim::combat::at_gun_handling::AtGunPhase;
use poz2_sim::{BuildingKind, BuildingTech, MatchSetup, RadioBeacon, SIM_TICK_HZ, SquadRole};

use crate::input::PlayerControlState;
use crate::radio_beacons::*;

/// A US Forces (player 0) against Wehrmacht world on the flat 256 m test map, rich.
fn usf_world() -> SimWorld {
    let setup = MatchSetup { seed: 6868, players: vec![(0, Faction::UsForces), (1, Faction::Wehrmacht)] };
    let mut w = SimWorld::from_map_with_setup(crate::fog::tests::flat_map(), poz2_sim::ArmyStatsDb::defaults(), &setup);
    for p in &mut w.players {
        p.resources.manpower = 5000.0;
        p.resources.munitions = 2000.0;
        p.resources.fuel = 2000.0;
        p.popcap_max = 500;
    }
    w
}

fn step_secs(w: &mut SimWorld, secs: f32) {
    for _ in 0..(secs * SIM_TICK_HZ as f32).round() as u32 {
        w.step();
    }
}

/// A working beacon of `owner` at `(x, z)`.
fn beacon(w: &mut SimWorld, owner: u8, x: f32, z: f32) -> u32 {
    let id = 9100 + w.radio_beacons.len() as u32;
    let team = w.players[owner as usize].team;
    w.radio_beacons.push(RadioBeacon {
        id,
        owner,
        team,
        x,
        z,
        yaw: 0.0,
        hp: 150.0,
        max_hp: 150.0,
        built_progress: 1.0,
        revealed: false,
        planted_by: 0,
        planted_tick: 0,
    });
    id
}

// ------------------------------------------------------------------ AT gun

/// BUG-254 / 260 / 265: the hint is the sim's own motion state; set up, the cone sits on
/// the carriage and the barrel alone swings (clamped to the cone); tearing down and moving
/// lift the trails to 14 deg; setting up drops them.
#[test]
fn m68b_at_gun_hint_drives_cone_barrel_and_trails() {
    let mut w = usf_world();
    let id = w.spawn_squad(0, SquadRole::AtGun).expect("AT gun");
    let half = crew_cone(&w.squads[&id]).half_arc;
    {
        let sq = w.squads.get_mut(&id).unwrap();
        sq.target_pos = None;
        sq.cur_speed = 0.0;
        sq.desired_facing = None;
        sq.packup_timer_secs = 0.0;
        sq.setup_progress = 1.0;
        sq.facing_yaw = 0.5;
        sq.turret_yaw = 0.5 + 0.2;
    }
    let sq = w.squads[&id].clone();
    let state = sq.at_gun_motion_state().expect("towed gun");
    assert_eq!(state.phase, AtGunPhase::SetUp);
    let hint = at_gun::at_gun_motion_hint(&w, &sq).expect("hint wired");
    assert_eq!(hint.carriage_yaw, state.carriage_yaw);
    assert_eq!(hint.barrel_yaw, state.barrel_yaw);
    assert_eq!(hint.cone_half_angle_rad, state.cone_half_angle_rad);
    assert_eq!(hint.trail_lift, 0.0);
    assert!(!hint.trails_lifted);
    assert_eq!(hint.setup_progress, 1.0);

    // The drawn pose: the cone on the carriage (the frame's interpolated facing), only
    // the barrel off it.
    let pose = at_gun_pose(&w, &sq, 0.5, sq.turret_yaw);
    assert!((at_gun::at_gun_cone_yaw(&pose) - 0.5).abs() < 1e-6, "cone locked to the carriage");
    assert!((pose.barrel_rel_yaw - 0.2).abs() < 1e-4, "barrel traverses 0.2 rad: {}", pose.barrel_rel_yaw);
    assert_eq!(pose.trail_lift, 0.0, "trails braced");
    // A barrel bearing past the cone is held at its edge, carriage still fixed.
    let mut wide = sq.clone();
    wide.turret_yaw = 0.5 + 1.4;
    let pose = at_gun_pose(&w, &wide, 0.5, wide.turret_yaw);
    let cone = half.min(state.cone_half_angle_rad);
    assert!((pose.barrel_rel_yaw - cone).abs() < 1e-4);
    assert!((pose.carriage_yaw - 0.5).abs() < 1e-6);

    // Tearing down: trails coming up toward 14 deg.
    let mut td = sq.clone();
    td.packup_timer_secs = state.teardown_secs * 0.5;
    let h = at_gun::at_gun_motion_hint(&w, &td).unwrap();
    assert!(h.teardown_progress > 0.0 && h.teardown_progress < 1.0);
    let pose = at_gun_pose(&w, &td, 0.5, td.turret_yaw);
    assert!(pose.trail_lift > 0.0 && pose.trail_lift < at_gun::AT_GUN_TRAIL_LIFT_RAD);

    // Moving: trails fully up (14 deg), barrel centred.
    let mut mv = sq.clone();
    mv.setup_progress = 0.0;
    mv.target_pos = Some((20.0, 20.0));
    mv.cur_speed = 1.0;
    let h = at_gun::at_gun_motion_hint(&w, &mv).unwrap();
    assert!(h.trails_lifted);
    let pose = at_gun_pose(&w, &mv, 0.5, mv.turret_yaw);
    assert!((pose.trail_lift - 14f32.to_radians()).abs() < 1e-5);
    assert_eq!(pose.barrel_rel_yaw, 0.0);

    // Setting up: the trails drop as `setup_progress` climbs.
    let mut su = sq.clone();
    su.setup_progress = 0.25;
    let early = at_gun_pose(&w, &su, 0.5, su.turret_yaw).trail_lift;
    su.setup_progress = 0.75;
    let late = at_gun_pose(&w, &su, 0.5, su.turret_yaw).trail_lift;
    assert!(early > late && late > 0.0, "trails dropping: {early} -> {late}");

    // Any other squad has no hint.
    let rifles = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    assert!(at_gun::at_gun_motion_hint(&w, &w.squads[&rifles]).is_none());
}

// ------------------------------------------------------------------ beacons

/// BUG-259: a click selects an own beacon; the card shows HP and camouflage and offers
/// Scuttle (5 s) and, while it counts down, Cancel; both send the sim's commands.
#[test]
fn m68b_beacon_selection_scuttle_and_cancel() {
    let mut w = usf_world();
    w.squads.clear();
    let own = beacon(&mut w, 0, -40.0, 0.0);
    let enemy = beacon(&mut w, 1, 40.0, 0.0);
    assert_eq!(own_beacon_at(&w, 0, -41.0, 1.0).map(|b| b.id), Some(own));
    assert!(own_beacon_at(&w, 0, -46.0, 0.0).is_none(), "outside the click radius");
    assert!(own_beacon_at(&w, 0, 40.0, 0.0).is_none(), "never an enemy beacon");
    let _ = enemy;

    let mut ctrl = PlayerControlState { selected_defense: Some(3), selected_house: Some(4), ..Default::default() };
    select_beacon(&mut ctrl, own);
    assert_eq!(ctrl.selected_beacon, Some(own));
    assert_eq!((ctrl.selected_defense, ctrl.selected_house), (None, None));
    let view = beacon_card_view(&w, 0, &ctrl).expect("card");
    assert_eq!(beacon_card_title(&view), "Radio Beacon (1/3)");
    let status = beacon_card_status(&view);
    assert!(status.contains("HP 150/150") && status.contains("Camouflaged"), "{status}");
    assert_eq!(beacon_card_button_label(&view, BeaconCardButton::Scuttle), Some(SCUTTLE_BEACON_LABEL));
    assert_eq!(beacon_card_button_label(&view, BeaconCardButton::CancelScuttle), None);
    assert!(SCUTTLE_BEACON_LABEL.starts_with("Scuttle Beacon (5 s)"));
    assert_eq!(beacon_scuttle_bar_fraction(&view), None);

    // Scuttle.
    let cmd = beacon_card_command(&w, 0, &ctrl, BeaconCardButton::Scuttle).expect("scuttle");
    assert_eq!(cmd, SimCommand::ScuttleBeacon { beacon_id: own });
    w.apply_commands(0, &[cmd]);
    let view = beacon_card_view(&w, 0, &ctrl).unwrap();
    assert_eq!(beacon_scuttle_bar_fraction(&view), Some(1.0));
    assert_eq!(beacon_card_button_label(&view, BeaconCardButton::Scuttle), None);
    assert_eq!(beacon_card_button_label(&view, BeaconCardButton::CancelScuttle), Some(CANCEL_SCUTTLE_LABEL));
    step_secs(&mut w, 2.0);
    let view = beacon_card_view(&w, 0, &ctrl).unwrap();
    let f = beacon_scuttle_bar_fraction(&view).unwrap();
    assert!((f - 3.0 / BEACON_SCUTTLE_SECS).abs() < 0.05, "live countdown bar {f}");
    assert!(beacon_card_status(&view).contains("Scuttling in 3."), "{}", beacon_card_status(&view));

    // Cancel (the Delete key does the same).
    let cmd = beacon_delete_key_command(&w, 0, ctrl.selected_beacon).expect("cancel");
    assert_eq!(cmd, SimCommand::CancelScuttleBeacon { beacon_id: own });
    w.apply_commands(0, &[cmd]);
    step_secs(&mut w, 6.0);
    assert!(w.radio_beacons.iter().any(|b| b.id == own), "cancelled: it stands");
    assert_eq!(beacon_card_view(&w, 0, &ctrl).unwrap().scuttle_left, None);

    // Scuttle and let it run: the beacon goes and the selection empties.
    w.apply_commands(0, &[beacon_card_command(&w, 0, &ctrl, BeaconCardButton::Scuttle).unwrap()]);
    step_secs(&mut w, BEACON_SCUTTLE_SECS + 0.5);
    assert!(!w.radio_beacons.iter().any(|b| b.id == own));
    assert!(beacon_card_view(&w, 0, &ctrl).is_none());
    // Another player's beacon never opens a card for player 0.
    let ctrl = PlayerControlState { selected_beacon: Some(enemy), ..Default::default() };
    assert!(beacon_card_view(&w, 0, &ctrl).is_none());
}

/// BUG-259: the Pathfinder tile counts `x/3`, the planter greys out at the cap, and a sim
/// refusal surfaces once per refusal.
#[test]
fn m68b_beacon_tile_counts_and_refuses_at_the_cap() {
    let mut w = usf_world();
    w.squads.clear();
    assert_eq!(beacon_tile_count(&w, 0), ("0/3".to_string(), false));
    let pf = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    w.squads.get_mut(&pf).unwrap().retail_squad = "pathfinder_squad_mp".into();
    let mut sel = PlayerControlState::default();
    sel.selected.insert(pf);
    assert_eq!(crate::gui::radio_beacon_planter(&w, 0, &sel), Some(pf));
    for i in 0..3 {
        beacon(&mut w, 0, -60.0 + 30.0 * i as f32, 50.0);
    }
    assert_eq!(beacon_tile_count(&w, 0), ("3/3".to_string(), true));
    assert_eq!(crate::gui::radio_beacon_planter(&w, 0, &sel), None, "greyed out at 3/3");
    assert!(beacon_tile_tooltip_line(&w, 0).starts_with(BEACON_LIMIT_MESSAGE));

    // The sim refuses a fourth order; the HUD flashes it once.
    let mut seen = None;
    assert!(!take_new_beacon_refusal(&w, 0, &mut seen));
    let (x, z) = (w.squads[&pf].x, w.squads[&pf].z);
    w.apply_commands(0, &[SimCommand::PlaceRadioBeacon { squad_id: pf, x, z }]);
    assert_eq!(w.beacon_count(0), 3);
    assert!(take_new_beacon_refusal(&w, 0, &mut seen), "refusal surfaces");
    assert!(!take_new_beacon_refusal(&w, 0, &mut seen), "only once");
    assert!(!take_new_beacon_refusal(&w, 1, &mut None), "never for another player");
}

/// BUG-264: an enemy camouflaged beacon is hidden until uncovered; a friendly one draws
/// see-through at 0.42 and solid once found; an observer sees each as its owner would.
#[test]
fn m68b_beacon_camouflage_visibility_and_alpha() {
    let mut w = usf_world();
    w.squads.clear();
    let bid = beacon(&mut w, 0, 0.0, 0.0);
    let b = w.radio_beacons[0].clone();
    assert!(w.is_beacon_camouflaged(bid));
    assert_eq!(radio_beacons::beacon_render_alpha(&w, &b, Some(1)), None, "hidden from the enemy");
    assert_eq!(radio_beacons::beacon_render_alpha(&w, &b, Some(0)), Some(0.42), "friendly see-through");
    assert_eq!(radio_beacons::beacon_render_alpha(&w, &b, None), Some(0.42), "observer");
    assert!(!radio_beacon_shown(&w, &b, Some(1)));
    assert!(radio_beacon_shown(&w, &b, Some(0)));

    // An enemy squad walks within 15 m: uncovered, solid for everyone.
    let gren = w.spawn_squad(1, SquadRole::LineInfantry).unwrap();
    {
        let s = w.squads.get_mut(&gren).unwrap();
        s.x = 0.0;
        s.z = 10.0;
        s.target_pos = None;
        s.waypoints.clear();
    }
    assert!(!w.is_beacon_camouflaged(bid));
    let b = w.radio_beacons[0].clone();
    assert_eq!(radio_beacons::beacon_render_alpha(&w, &b, Some(1)), Some(1.0));
    assert_eq!(radio_beacons::beacon_render_alpha(&w, &b, Some(0)), Some(1.0));
    assert!(radio_beacon_shown(&w, &b, Some(1)));
}

// ------------------------------------------------------------------ USF Major

/// BUG-256: the Major (Tier 3) research tile shows on the HQ, the Platoon post (T1) and
/// the Company post (T2); its lock follows the retail paths.
#[test]
fn m68b_usf_major_tile_on_hq_and_both_posts() {
    for kind in [BuildingKind::Hq, BuildingKind::Barracks, BuildingKind::SupportDepot] {
        assert!(
            crate::gui::research_tile_shown(Faction::UsForces, kind, BuildingTech::UsfActivateBattalion),
            "{kind:?} card"
        );
    }
    assert!(!crate::gui::research_tile_shown(Faction::UsForces, BuildingKind::MotorPool, BuildingTech::UsfActivateBattalion));
    let mut w = usf_world();
    assert!(crate::gui::building_tech_lock(&w, 0, BuildingTech::UsfActivateBattalion).is_some());
    // Lieutenant + Mechanized Platoon is a retail path: the lock lifts without the Captain.
    w.players[0].building_techs.insert(BuildingTech::UsfActivatePlatoon);
    w.players[0].building_techs.insert(BuildingTech::UsfMechanizedPlatoon);
    assert_eq!(crate::gui::building_tech_lock(&w, 0, BuildingTech::UsfActivateBattalion), None);
}
