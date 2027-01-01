//! Squads hide by the rules and numbers of their own files.

use crate::abilities::squad_kit_tests::{duel, grant, kit_squad, live_vfs, steps};
use crate::*;

const ENEMY: (SquadRole, &str) = (SquadRole::LineInfantry, "riflemen_squad_mp");

fn world(army: Faction) -> SimWorld {
    let mut w = duel(army, Faction::UsForces);
    w.squads.clear();
    w.points.clear();
    for p in &mut w.players {
        p.command_points = 20;
    }
    w
}

fn unit(w: &mut SimWorld, pid: PlayerId, (role, sbps): (SquadRole, &str), x: f32, z: f32, vet: u8) -> SquadId {
    let id = kit_squad(w, pid, role, sbps, x, z);
    let sq = w.squads.get_mut(&id).unwrap();
    (sq.vet_level, sq.hold_fire, sq.last_combat_tick) = (vet, true, None);
    id
}

fn press(w: &mut SimWorld, id: SquadId, stem: &str) {
    let (target_x, target_z) = (w.squads[&id].x, w.squads[&id].z);
    w.apply_commands(
        0,
        &[SimCommand::ActivateSquadAbility {
            squad_id: id,
            ability_stem: stem.into(),
            target_x,
            target_z,
            target_squad: None,
            end_x: None,
            end_z: None,
        }],
    );
}

/// How far `id` gets towards `(x, z)` in `secs`, and whether it stayed hidden all the way.
fn goes(w: &mut SimWorld, id: SquadId, (x, z): (f32, f32), secs: f32) -> (f32, bool) {
    let from = (w.squads[&id].x, w.squads[&id].z);
    w.apply_commands(0, &[SimCommand::Move { squad_id: id, x, z, facing: None }]);
    let mut hidden = true;
    for _ in 0..(secs * SIM_TICK_HZ as f32) as u32 {
        w.step();
        hidden &= w.squads[&id].stealthed;
    }
    (dist_sq(from.0, from.1, w.squads[&id].x, w.squads[&id].z).sqrt(), hidden)
}

/// Whether an enemy `gap` metres beside `id` sees it.
fn seen_from(w: &mut SimWorld, id: SquadId, gap: f32) -> bool {
    let (x, z) = (w.squads[&id].x + gap, w.squads[&id].z);
    let eyes = unit(w, 1, ENEMY, x, z, 0);
    let seen = w.is_squad_visible_to_team(id, 1);
    w.squads.remove(&eyes);
    seen
}

/// A Luchs or Jagdpanzer IV moving cautiously stays hidden on the way, at half speed.
#[test]
fn a_prowling_vehicle_drives_unseen() {
    for (role, sbps, stem, near) in [
        (SquadRole::LightTank, "panzer_ii_luchs_squad_mp", "tiger_prowl_mp", 15.0),
        (SquadRole::TankDestroyer, "jagdpanzer_tank_destroyer_squad_mp", "tiger_prowl_jagdpanzer_mp", 20.0),
    ] {
        let mut w = world(Faction::Okw);
        let tank = unit(&mut w, 0, (role, sbps), 0.0, -60.0, 1);
        let (open, _) = goes(&mut w, tank, (0.0, 40.0), 6.0);
        gameplay_tests::place(&mut w, tank, 0.0, -60.0);
        w.squads.get_mut(&tank).unwrap().cur_speed = 0.0;
        press(&mut w, tank, stem);
        steps(&mut w, 1.0);
        assert!(w.squads[&tank].stealthed, "{sbps}");
        let (slow, hidden) = goes(&mut w, tank, (0.0, 40.0), 6.0);
        assert!(hidden, "{sbps} shows itself on the way");
        assert!(slow > open * 0.3 && slow < open * 0.7, "{sbps}: {slow} m against {open} m");
        assert!(!seen_from(&mut w, tank, near + 1.0), "{sbps}");
        assert!(seen_from(&mut w, tank, near - 1.0), "{sbps}");
        // Its own guns say how long a shot shows it, the longer of that and `revert_time`.
        w.camo_broken_by_fire(tank);
        let secs = w.squads[&tank].stealth_reveal_ticks as f32 * SIM_DT;
        assert_eq!(secs.round(), if role == SquadRole::LightTank { 15.0 } else { 10.0 }, "{sbps}");
        press(&mut w, tank, stem);
        steps(&mut w, 20.0);
        assert!(!w.squads[&tank].stealthed, "{sbps}: the order is off");
    }
}

/// A Luchs that sneaks sees camouflaged enemies from 15 m, not 25.
#[test]
fn a_prowling_luchs_looks_less_far() {
    let mut w = world(Faction::Okw);
    let luchs = unit(&mut w, 0, (SquadRole::LightTank, "panzer_ii_luchs_squad_mp"), 0.0, 0.0, 1);
    assert_eq!(w.camo_sense_m(&w.squads[&luchs]), 25.0);
    press(&mut w, luchs, "tiger_prowl_mp");
    assert!((w.camo_sense_m(&w.squads[&luchs]) - 15.0).abs() < 0.01);
}

/// Soviet tanks in ambush: the crew needs a while, the tank stays where it is, and it is off
/// again as soon as it is told.
#[test]
fn soviet_tanks_lie_in_ambush() {
    for (role, sbps, stem, needs) in [
        (SquadRole::TankDestroyer, "su-76m_mp", "su_76_tank_ambush_mp", 2.0),
        (SquadRole::LightTank, "t_34_76_squad_mp", "tank_ambush_mp", 5.0),
    ] {
        let mut w = world(Faction::Soviet);
        let tank = unit(&mut w, 0, (role, sbps), 0.0, 0.0, 1);
        if stem == "tank_ambush_mp" {
            press(&mut w, tank, stem);
            steps(&mut w, 6.0);
            assert!(!w.squads[&tank].stealthed, "without the Tank Hunter commander");
            grant(&mut w, 0, "anti_tank_gun_ambush_tactics_tank_hunter");
        }
        press(&mut w, tank, stem);
        steps(&mut w, needs - 0.5);
        assert!(!w.squads[&tank].stealthed, "{sbps}: the crew is at work");
        steps(&mut w, 1.0);
        assert!(w.squads[&tank].stealthed, "{sbps}");
        assert!(w.others_hold_fire(&w.squads[&tank]), "{sbps}: its machine guns are quiet");
        let (far, hidden) = goes(&mut w, tank, (0.0, 40.0), 4.0);
        assert!(hidden && far < 0.5, "{sbps} drove {far} m, hidden {hidden}");
        press(&mut w, tank, stem);
        steps(&mut w, 0.5);
        assert!(!w.squads[&tank].stealthed, "{sbps}");
        assert!(goes(&mut w, tank, (0.0, 40.0), 4.0).0 > 5.0, "{sbps} stays put");
    }
}

/// The radio half-track hides where it has set up, once it has been calm for ten seconds.
#[test]
fn a_radio_halftrack_hides_where_it_set_up() {
    let mut w = world(Faction::Wehrmacht);
    let car = unit(&mut w, 0, (SquadRole::ScoutVehicle, "sdkfz_251_halftrack_squad_mp"), 0.0, 0.0, 0);
    w.m23.squads.entry(car).or_default().active_toggles.insert("radio_setup_251_correct_mp".into());
    let now = w.tick;
    w.squads.get_mut(&car).unwrap().last_combat_tick = Some(now);
    steps(&mut w, 9.0);
    assert!(!w.squads[&car].stealthed);
    steps(&mut w, 1.5);
    assert!(w.squads[&car].stealthed);
    assert!(goes(&mut w, car, (0.0, 40.0), 3.0).0 < 0.5, "it drives with its mast up");
}

/// An AT gun's net hides it in the open and on the move, and comes off again.
#[test]
fn an_at_gun_creeps_under_its_net() {
    let mut w = world(Faction::Soviet);
    let gun = unit(&mut w, 0, (SquadRole::AtGun, "m1937_53-k_45mm_at_gun_squad_mp"), 0.0, -30.0, 0);
    let stem = "m42_at_gun_ambush_tactics_mp";
    press(&mut w, gun, stem);
    steps(&mut w, 1.0);
    assert!(w.squads[&gun].stealthed, "in the open");
    let (far, hidden) = goes(&mut w, gun, (0.0, 40.0), 8.0);
    assert!(hidden && far > 2.0, "{far} m, hidden {hidden}");
    press(&mut w, gun, stem);
    steps(&mut w, 10.0);
    assert!(!w.squads[&gun].stealthed, "the net came off");
}

fn crater_cover(w: &mut SimWorld) {
    w.add_crater(0.0, 0.0, 3.0, 0.5, false);
}

/// Conscripts with PTRS rifles, Paratroopers with bazookas and Airborne Guards with their
/// PPShs hide in cover, standing still; without the weapon they do not.
#[test]
fn anti_tank_and_assault_packages_hide_in_cover() {
    for (army, sbps, package, near) in [
        (Faction::Soviet, "conscript_squad_mp", "conscript_ptrs_package", 10.0),
        (Faction::UsForces, "paratrooper_squad_mp", "paratrooper_bazooka_upgrade_mp", 10.0),
        (Faction::Soviet, "guards_airbourne_mp", "ppsh-41_sub_airbourne_upgrade_mp", 10.0),
    ] {
        let mut w = world(army);
        crater_cover(&mut w);
        let men = unit(&mut w, 0, (SquadRole::EliteInfantry, sbps), 0.0, 0.0, 0);
        steps(&mut w, 1.0);
        assert!(!w.squads[&men].stealthed, "{sbps} without {package}");
        w.m23.squads.entry(men).or_default().installed_kit_upgrades.insert(package.into());
        steps(&mut w, 1.0);
        assert!(w.squads[&men].stealthed, "{sbps} with {package}");
        assert!(!seen_from(&mut w, men, near + 1.0), "{sbps}");
        assert!(seen_from(&mut w, men, near - 1.0), "{sbps}");
        let now = w.tick;
        w.squads.get_mut(&men).unwrap().last_combat_tick = Some(now);
        steps(&mut w, 3.5);
        assert!(!w.squads[&men].stealthed, "{sbps} just fought");
        steps(&mut w, 1.0);
        assert!(w.squads[&men].stealthed, "{sbps} is calm");
        w.apply_commands(0, &[SimCommand::Move { squad_id: men, x: 2.0, z: 0.0, facing: None }]);
        steps(&mut w, 0.3);
        assert!(!w.squads[&men].stealthed, "{sbps} moves");
    }
}

/// From the third rank on Pathfinders hide on the move, and for three seconds out of cover.
#[test]
fn veteran_pathfinders_slip_from_cover_to_cover() {
    for (vet, slips) in [(0, false), (3, true)] {
        let mut w = world(Faction::UsForces);
        crater_cover(&mut w);
        let men = unit(&mut w, 0, (SquadRole::Sniper, "pathfinder_squad_mp"), 0.0, 0.0, vet);
        steps(&mut w, 1.0);
        assert!(w.squads[&men].stealthed, "vet {vet}");
        gameplay_tests::place(&mut w, men, 20.0, 0.0);
        steps(&mut w, 2.0);
        assert_eq!(w.squads[&men].stealthed, slips, "vet {vet}");
        steps(&mut w, 1.5);
        assert!(!w.squads[&men].stealthed, "vet {vet}");
    }
}

/// Hidden Grenadiers are found from 20 m, and strike first only after ten quiet seconds;
/// Panzergrenadiers strike harder.
#[test]
fn ambushers_strike_first_by_their_own_files() {
    for (role, sbps, near, accuracy) in [
        (SquadRole::LineInfantry, "grenadier_squad_mp", 20.0, 1.25),
        (SquadRole::EliteInfantry, "panzer_grenadier_squad_mp", 10.0, 1.5),
    ] {
        let mut w = world(Faction::Wehrmacht);
        crater_cover(&mut w);
        let men = unit(&mut w, 0, (role, sbps), 0.0, 0.0, 0);
        w.squads.get_mut(&men).unwrap().squad_upgrades.push(SquadUpgrade::AmbushCamo);
        steps(&mut w, 1.0);
        assert!(w.squads[&men].stealthed, "{sbps}");
        assert!(seen_from(&mut w, men, near - 1.0), "{sbps}");
        assert!(!seen_from(&mut w, men, near + 1.0), "{sbps}");
        for (quiet, want) in [(7.0, 1.0), (11.0, accuracy)] {
            let now = w.tick;
            w.squads.get_mut(&men).unwrap().last_combat_tick = Some(now);
            steps(&mut w, quiet);
            w.note_first_strike(men);
            assert_eq!(w.first_strike(men, "").accuracy, want, "{sbps} after {quiet} s");
        }
        assert_eq!(w.ambush_strike(&w.squads[&men]), Some((accuracy, 5.0)));
    }
}

/// Commandos strike first with the silenced Sten alone, and nobody gets the bonus of an
/// upgrade this game does not sell.
#[test]
fn a_first_strike_belongs_to_its_weapon_and_upgrade() {
    let mut w = world(Faction::British);
    let men = unit(&mut w, 0, (SquadRole::EliteInfantry, "commando_squad_mp"), 0.0, 0.0, 0);
    w.squads.get_mut(&men).unwrap().stealthed = true;
    w.note_first_strike(men);
    assert_eq!(w.first_strike(men, "commando_sten_mk_vi_silenced_smg_mp").accuracy, 1.5);
    assert_eq!(w.first_strike(men, "bren_mk2_lmg_mp").accuracy, 1.0);
    let scouts = unit(&mut w, 0, (SquadRole::Sniper, "pathfinder_squad_mp"), 20.0, 0.0, 0);
    w.squads.get_mut(&scouts).unwrap().stealthed = true;
    w.note_first_strike(scouts);
    assert_eq!(w.first_strike(scouts, ""), Default::default(), "`aef_pm` is not for sale");
}

/// The rules on the live cards against the files they are read from.
#[test]
fn live_camouflage_rules_are_those_of_the_files() {
    let Some(vfs) = live_vfs() else { return };
    let db = ArmyStatsDb::load_from_vfs(&vfs);
    let rule = |sbps: &str, stem: &str| {
        let a = db.squad_kits[sbps].ability(stem).unwrap_or_else(|| panic!("{sbps} {stem}"));
        a.camo.clone().unwrap_or_else(|| panic!("{stem} hides nobody"))
    };
    let r = rule("panzer_ii_luchs_squad_mp", "tiger_prowl_mp");
    assert_eq!((r.calm_secs, r.covered, r.still, r.hidden_speed, r.sense_mult), (5.5, false, false, 0.5, 0.6));
    let r = rule("m1942_zis-3_76mm_at_gun_squad_mp", "at_gun_ambush_tactics");
    assert_eq!((r.calm_secs, r.hidden_speed, r.others_silent), (5.5, 0.2, true));
    let r = rule("t_34_76_squad_mp", "tank_ambush_mp");
    assert_eq!((r.start_secs, r.calm_secs, r.planted, r.others_silent), (5.0, 5.0, true, true));
    let r = rule("sniper_team_mp", "sniper_delayed_cover_auto_camouflage_mp");
    assert_eq!((r.calm_secs, r.covered, r.grace_secs, r.still), (4.0, true, 2.0, false));
    let r = rule("fallschirmjager_squad_mp", "falls_stationary_camouflage_mp");
    assert_eq!((r.covered, r.still, r.until_vet), (true, true, 2));
    let strikes = |sbps: &str| db.squad_kits[sbps].camouflage.clone().unwrap().strikes;
    assert!(strikes("sniper_squad_mp").is_empty());
    let falls: Vec<_> = strikes("fallschirmjager_squad_mp").iter().map(|s| (s.accuracy, s.vet, s.secs)).collect();
    assert_eq!(falls, [(1.25, 0, 5.0), (1.2, 5, 5.0)]);
    let held = |sbps: &str| db.squad_kits[sbps].camouflage.as_ref().unwrap().gun_hold_secs;
    assert_eq!((held("raketenwerfer43_88mm_puppchen_antitank_gun_squad_mp"), held("sniper_squad_mp")), (10.0, 0.0));
}

/// `required_in_cover` of `ambush_camouflage_upgrade` has no exception for a machine gun; one
/// that is on the move shows itself besides.
#[test]
fn a_machine_gun_in_ambush_needs_cover_too() {
    for (cover, hides) in [(false, false), (true, true)] {
        let mut w = world(Faction::Wehrmacht);
        if cover {
            crater_cover(&mut w);
        }
        let gun = unit(&mut w, 0, (SquadRole::MachineGun, "mg42_heavy_machine_gun_squad_mp"), 0.0, 0.0, 0);
        w.squads.get_mut(&gun).unwrap().squad_upgrades.push(SquadUpgrade::AmbushCamo);
        steps(&mut w, 1.0);
        assert_eq!(w.squads[&gun].stealthed, hides, "cover {cover}");
        w.squads.get_mut(&gun).unwrap().cur_speed = 2.0;
        w.step_ambush_camo();
        assert!(!w.squads[&gun].stealthed, "packed up and walking");
    }
}

/// Nobody is left to hide an abandoned tank, and its next crew starts without the last one's
/// order.
#[test]
fn an_abandoned_tank_lies_in_no_ambush() {
    let mut w = world(Faction::Soviet);
    grant(&mut w, 0, "anti_tank_gun_ambush_tactics_tank_hunter");
    let tank = unit(&mut w, 0, (SquadRole::LightTank, "t_34_76_squad_mp"), 0.0, 0.0, 0);
    press(&mut w, tank, "tank_ambush_mp");
    steps(&mut w, 6.0);
    assert!(w.squads[&tank].stealthed);
    w.squads.get_mut(&tank).unwrap().abandoned_vehicle = true;
    steps(&mut w, 8.0);
    assert!(!w.squads[&tank].stealthed, "left behind");
    w.squads.get_mut(&tank).unwrap().abandoned_vehicle = false;
    steps(&mut w, 8.0);
    assert!(!w.squads[&tank].stealthed && !w.camo_paces().contains_key(&tank), "crewed again");
}

/// The AI is told of every net that pins or slows a gun, not of the Raketenwerfer's alone, and
/// of none that the gun cannot use yet.
#[test]
fn the_ai_knows_which_guns_their_nets_slow() {
    let mut w = world(Faction::Soviet);
    let light = unit(&mut w, 0, (SquadRole::AtGun, "m1937_53-k_45mm_at_gun_squad_mp"), 0.0, 0.0, 0);
    let zis = unit(&mut w, 0, (SquadRole::AtGun, "m1942_zis-3_76mm_at_gun_squad_mp"), 20.0, 0.0, 0);
    unit(&mut w, 0, (SquadRole::LightTank, "t_34_76_squad_mp"), 40.0, 0.0, 0);
    const NET: &str = "m42_at_gun_ambush_tactics_mp";
    assert_eq!(w.okw_view(0).nets, [(light, NET.to_string(), false)]);
    press(&mut w, light, NET);
    grant(&mut w, 0, "anti_tank_gun_ambush_tactics");
    assert_eq!(w.okw_view(0).nets, [(light, NET.to_string(), true), (zis, "at_gun_ambush_tactics".to_string(), false)]);
}

/// A first strike that is on is part of what the players' machines compare.
#[test]
fn a_first_strike_counts_in_the_state_hash() {
    let mut w = world(Faction::Okw);
    let men = unit(&mut w, 0, (SquadRole::EliteInfantry, "fallschirmjager_squad_mp"), 0.0, 0.0, 0);
    w.squads.get_mut(&men).unwrap().stealthed = true;
    let before = w.state_hash();
    w.note_first_strike(men);
    assert!(w.first_strike(men, "").accuracy > 1.0);
    assert_ne!(w.state_hash(), before);
}

/// Parks a Kubelwagen of rank `vet` in heavy cover for a quarter of a minute, with an enemy
/// past the range its own `camouflage_ext` would give it away at.
fn parked_kubelwagen(db: ArmyStatsDb, vet: u8) -> (SimWorld, SquadId) {
    let setup = MatchSetup { seed: 3, players: vec![(0, Faction::Okw), (1, Faction::UsForces)] };
    let mut w = SimWorld::from_map_with_setup(gameplay_tests::test_map(false), db, &setup);
    w.squads.clear();
    w.points.clear();
    w.map_mut().cover.cells.fill(2);
    let car = unit(&mut w, 0, (SquadRole::ScoutVehicle, "kubelwagen_squad_mp"), 0.0, 0.0, vet);
    steps(&mut w, 15.0);
    w.apply_commands(0, &[SimCommand::ToggleVehicleCamo { squad_id: car }]);
    steps(&mut w, 1.0);
    (w, car)
}

fn hides_nowhere((mut w, car): (SimWorld, SquadId), vet: u8) {
    assert_eq!(w.cover_at(0.0, 0.0), CoverLevel::Heavy);
    let sq = &w.squads[&car];
    assert!(!sq.stealthed && !sq.vehicle_camo && !sq.can_toggle_vehicle_camo(), "rank {vet}");
    assert!(!w.hides(sq) && w.camo_order(sq).is_none() && w.camo_habit(sq).is_none(), "rank {vet}");
    assert!(seen_from(&mut w, car, 20.0), "rank {vet}");
}

/// A Kubelwagen in cover is seen like any other car.
#[test]
fn a_kubelwagen_does_not_hide() {
    for vet in [0, 5] {
        hides_nowhere(parked_kubelwagen(ArmyStatsDb::defaults(), vet), vet);
    }
}

/// Nothing in the archive gives the Kubelwagen `kubelwagen_in_cover_auto_camouflage_mp`, the
/// one ability that would hide it: the file is there, and no other file names it.
#[test]
fn live_no_file_hides_the_kubelwagen() {
    fn names(t: &poz2_rgd::RgdTable, what: &str) -> bool {
        t.entries.iter().any(|e| {
            e.value.as_str().is_some_and(|s| s.to_ascii_lowercase().contains(what))
                || e.value.as_table().is_some_and(|sub| names(sub, what))
        })
    }
    const ABILITY: &str = "kubelwagen_in_cover_auto_camouflage_mp";
    let Some(vfs) = live_vfs() else { return };
    let (mut there, mut detection, mut givers) = (false, 0, Vec::new());
    for e in vfs.iter().filter(|e| e.vfs_path.starts_with("attrib/") && e.vfs_path.ends_with(".rgd")) {
        if e.vfs_path.ends_with(&format!("/{ABILITY}.rgd")) {
            there = true;
            continue;
        }
        let Some(file) = crate::stats::read_rgd(&vfs, &e.vfs_path) else { continue };
        if names(&file.root, ABILITY) {
            givers.push(e.vfs_path.clone());
        }
        // The same search finds the ability the car does have.
        detection += u32::from(names(&file.root, "kubelwagen_detection_mp"));
    }
    assert!(there && detection > 0, "the search itself works");
    assert!(givers.is_empty(), "{givers:?}");
    let db = ArmyStatsDb::load_from_vfs(&vfs);
    let kit = &db.squad_kits["kubelwagen_squad_mp"];
    assert!(kit.abilities.iter().all(|a| a.camo.is_none()));
    for vet in 0..=5 {
        hides_nowhere(parked_kubelwagen(db.clone(), vet), vet);
    }
}
