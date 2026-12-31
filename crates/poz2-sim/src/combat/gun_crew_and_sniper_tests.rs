//! Gun crews that nothing suppresses, and sniper rounds that kill whoever they hit.
use crate::abilities::execution_audit_tests::{army_of, foe_of, range_world, spawn};
use crate::combat::suppression::{immune_to_suppression, is_field_gun};
use crate::combat::veterancy_and_ballistics_tests::{Live, live};
use crate::*;

/// The most suppression `stem` gets in 12 s in front of a machine gun and under mortar shells.
fn under_fire(l: &Live, stem: &str) -> f32 {
    let army = army_of(&l.db, stem);
    let mut w = range_world(&l.db, army, 3);
    let crew = spawn(&mut w, l, 0, stem, 0.0, 0.0, 0.0).unwrap_or_else(|| panic!("{stem}"));
    let (hmg, mortar) = if foe_of(army) == Faction::Soviet {
        ("m1910_maxim_heavy_machine_gun_squad_mp", "pm-82_41_mortar_squad_mp")
    } else {
        ("mg42_heavy_machine_gun_squad_mp", "mortar_team_81mm_mp")
    };
    let south = std::f32::consts::PI;
    spawn(&mut w, l, 1, hmg, 0.0, 28.0, south).unwrap();
    let tubes = spawn(&mut w, l, 1, mortar, 8.0, 60.0, south).unwrap();
    w.squads.get_mut(&crew).unwrap().hold_fire = true;
    let mut most = 0.0f32;
    for t in 0..(25 * SIM_TICK_HZ) {
        if t % (5 * SIM_TICK_HZ) == 0 {
            w.apply_commands(
                1,
                &[SimCommand::Barrage {
                    squad_id: tubes,
                    x: 0.0,
                    z: 0.0,
                }],
            );
        }
        w.step();
        let sq = w.squads.get_mut(&crew).unwrap();
        most = most.max(sq.suppression);
        if immune_to_suppression(sq) {
            assert_eq!(sq.suppression_status, SuppressionStatus::Normal, "{stem}");
        }
        // They live through it.
        let hp = sq.hp_per_model;
        sq.model_hps.iter_mut().for_each(|h| *h = hp);
    }
    let shells = w.m23.shell_log.iter().filter(|(s, _)| *s == tubes).count();
    assert!(shells > 3, "{stem} was shelled: {shells}");
    most
}

#[test]
fn at_guns_and_field_guns_are_never_suppressed() {
    let Some(l) = live() else { return };
    for stem in [
        "pak40_75mm_at_gun_squad_mp",
        "m1_57mm_at_gun_squad_mp",
        "le_ig_18_inf_support_gun_squad_mp",
        "m1_75mm_pack_howitzer_squad_mp",
    ] {
        assert_eq!(under_fire(&l, stem), 0.0, "{stem}");
    }
    for stem in [
        "mg42_heavy_machine_gun_squad_mp",
        "m1910_maxim_heavy_machine_gun_squad_mp",
        "pm-82_41_mortar_squad_mp",
        "hm-120_38_mortar_squad_mp",
    ] {
        let most = under_fire(&l, stem);
        assert!(most > 0.3, "{stem} took only {most}");
    }
}

/// The table of guns against the archive's `can_be_suppressed`, by name: no machine gun and no
/// squad mortar slips in. Suppression an old save carries goes at the next tick.
#[test]
fn who_is_a_field_gun() {
    let Some(l) = live() else { return };
    let mut w = range_world(&l.db, Faction::Okw, 1);
    let mut kind = |stem: &str| {
        let id = spawn(&mut w, &l, 0, stem, 0.0, 0.0, 0.0).unwrap();
        let sq = w.squads.get_mut(&id).unwrap();
        (sq.suppression, sq.suppression_status) = (0.9, SuppressionStatus::Pinned);
        let guns = (is_field_gun(sq), immune_to_suppression(sq));
        w.step();
        let left = w.squads.remove(&id).unwrap().suppression;
        assert_eq!(left == 0.0, guns.1, "{stem}: {left}");
        guns
    };
    assert_eq!(kind("le_ig_18_inf_support_gun_squad_mp"), (true, true));
    assert_eq!(kind("m1_75mm_pack_howitzer_squad_mp"), (true, true));
    assert_eq!(kind("pak40_75mm_at_gun_squad_mp"), (false, true));
    for stem in [
        "mg42_heavy_machine_gun_squad_mp",
        "m1_81mm_mortar_squad_mp",
        "hm-120_38_mortar_squad_mp",
        "grenadier_squad_mp",
    ] {
        assert_eq!(kind(stem), (false, false), "{stem}");
    }
}

/// What the first round of a Soviet sniper does to a German one of 95 health 30 m away:
/// whether it hit, and the health left.
fn duel(l: &Live, seed: u64, command_tank: bool, shaken: bool) -> (bool, f32) {
    let mut w = range_world(&l.db, Faction::Wehrmacht, seed);
    let mark = spawn(&mut w, l, 0, "sniper_squad_mp", 0.0, 0.0, 0.0).unwrap();
    if command_tank {
        spawn(&mut w, l, 0, "panzer_iv_command_squad_mp", -12.0, 0.0, 0.0).unwrap();
    }
    let shooter = spawn(&mut w, l, 1, "sniper_team_mp", 0.0, 30.0, 3.1).unwrap();
    // Somebody near enough to see him.
    spawn(&mut w, l, 1, "conscript_squad_mp", 6.0, 0.0, 0.0).unwrap();
    for (id, s) in &mut w.squads {
        s.hold_fire = *id != shooter;
    }
    let sq = w.squads.get_mut(&mark).unwrap();
    sq.hp_per_model = 95.0;
    sq.model_hps = vec![95.0; sq.models as usize];
    for _ in 0..(20 * SIM_TICK_HZ) {
        if shaken {
            // Yellow: a pinned man does not fire at all.
            let tick = w.tick;
            let s = w.squads.get_mut(&shooter).unwrap();
            (s.suppression, s.suppression_status) = (0.4, SuppressionStatus::Suppressed);
            s.last_suppression_hit_tick = Some(tick);
        }
        w.step();
        if command_tank && let Some(s) = w.squads.get(&mark) {
            let share = s.vet_mods().received_damage_mult;
            assert!(share < 0.95 || w.tick < 8, "the aura covers him: {share}");
        }
        if let Some(shot) = w.last_shots.iter().find(|s| s.is_sniper && s.team == 1) {
            let hit = shot.hit;
            return (hit, w.squads.get(&mark).map_or(0.0, |s| s.total_hp()));
        }
    }
    panic!("no shot (seed {seed})");
}

#[test]
fn a_sniper_hit_kills_an_enemy_sniper_and_a_miss_does_nothing() {
    let Some(l) = live() else { return };
    let (mut hits, mut misses) = (0, 0);
    for command_tank in [false, true] {
        let mut here = 0;
        for seed in 1..=14 {
            let (hit, left) = duel(&l, seed, command_tank, seed > 6);
            if hit {
                assert_eq!(left, 0.0, "seed {seed}, command tank {command_tank}");
                here += 1;
            } else {
                assert_eq!(left, 95.0, "seed {seed}: a miss");
                misses += 1;
            }
        }
        assert!(here > 0, "somebody was hit (command tank {command_tank})");
        hits += here;
    }
    assert!(hits > 5 && misses > 0, "{hits} hits, {misses} misses");
}

/// The built-in stats give each army's sniper the share of health the files do
/// (`on_penetrated_actions` `soldier_sniped`): any health for the three sniper squads, nothing
/// for the main rifles of the recon squads other armies have in the role. It was 0 for all.
#[test]
fn live_offline_snipe_fractions_match_the_files() {
    let offline = ArmyStatsDb::defaults();
    let share = |db: &ArmyStatsDb, army| db.get_for_faction(army, SquadRole::Sniper).weapon.snipe_health_frac;
    let all = [
        Faction::Soviet,
        Faction::Wehrmacht,
        Faction::UsForces,
        Faction::Okw,
        Faction::British,
    ];
    assert_eq!(all.map(|a| share(&offline, a)), [1.0, 1.0, 0.0, 0.0, 1.0]);
    let Some(l) = live() else { return };
    for army in all {
        assert_eq!(share(&offline, army), share(&l.db, army), "{army:?}");
    }
}
