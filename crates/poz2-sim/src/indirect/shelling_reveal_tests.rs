//! Who sees a mortar, a howitzer or a launcher in the fog, and when.
use crate::abilities::execution_audit_tests::{army_of, range_world, spawn};
use crate::combat::veterancy_and_ballistics_tests::{Live, live};
use crate::indirect::shelling_reveal::{SHELLING_REVEAL_SECS, SHELLING_REVEAL_TICKS};
use crate::*;

/// Shells at riflemen `range` metres away, out of each other's sight.
fn shoot(l: &Live, stem: &str, range: f32) -> (SimWorld, SquadId, SquadId) {
    let army = army_of(&l.db, stem);
    let foe = if matches!(army, Faction::Wehrmacht | Faction::Okw) {
        "conscript_squad_mp"
    } else {
        "grenadier_squad_mp"
    };
    let mut w = range_world(&l.db, army, 4);
    // Neither base may look on.
    for p in &mut w.players {
        (p.hq_x, p.hq_z) = (120.0, -120.0);
    }
    w.buildings.clear();
    w.points.clear();
    let gun = spawn(&mut w, l, 0, stem, 0.0, 0.0, 0.0).expect(stem);
    let men = spawn(&mut w, l, 1, foe, 0.0, range, 0.0).expect(foe);
    let sq = w.squads.get_mut(&men).unwrap();
    sq.hold_fire = true;
    sq.model_hps = vec![1.0e5; sq.max_models as usize];
    sq.hp_per_model = 1.0e5;
    sq.current_model_hp = 1.0e5;
    (w, gun, men)
}

fn barrage(w: &mut SimWorld, gun: SquadId, x: f32, z: f32) {
    w.apply_commands(
        0,
        &[SimCommand::Barrage {
            squad_id: gun,
            x,
            z,
        }],
    );
}

#[test]
fn a_shell_that_misses_leaves_the_mortar_hidden() {
    let Some(l) = live() else { return };
    let (mut w, gun, men) = shoot(&l, "pm-82_41_mortar_squad_mp", 70.0);
    w.squads.get_mut(&men).unwrap().x = 60.0;
    barrage(&mut w, gun, -20.0, 70.0);
    let mut bursts = 0;
    for _ in 0..30 * SIM_TICK_HZ {
        w.step();
        bursts += w.explosions.len();
        assert!(!w.is_squad_visible_to_team(gun, 1), "seen after {bursts}");
    }
    assert!(bursts > 0, "it did fire");
}

/// Each kind of piece: hidden until its first shell hurts someone, seen from that tick, and
/// hidden again four seconds after the last that does.
#[test]
fn a_shell_that_hurts_shows_the_gun_for_four_seconds() {
    let Some(l) = live() else { return };
    for (stem, range) in [
        ("pm-82_41_mortar_squad_mp", 70.0),
        ("m1_75mm_pack_howitzer_squad_mp", 80.0),
        ("mortar_250_halftrack_squad_mp", 70.0),
        ("katyusha_bm-13n_squad_mp", 90.0),
        ("okw_howitzer_105mm_le_fh18_artillery_mp", 100.0),
    ] {
        let (mut w, gun, men) = shoot(&l, stem, range);
        for _ in 0..6 * SIM_TICK_HZ {
            w.step();
        }
        barrage(&mut w, gun, 0.0, range);
        let mut last_hit = None;
        let mut seen_ticks = 0;
        for t in 0..80 * SIM_TICK_HZ {
            let hp = w.squads[&men].total_hp();
            let was = w.squads[&men].clone();
            w.step();
            let sq = w.squads.get_mut(&men).unwrap();
            (sq.x, sq.z) = (was.x, was.z);
            if w.squads[&men].total_hp() < hp - 0.01 {
                last_hit = Some(t);
            }
            let seen = w.is_squad_visible_to_team(gun, 1);
            seen_ticks += u32::from(seen);
            let due = last_hit.is_some_and(|h| t - h < SHELLING_REVEAL_TICKS - 1);
            let late = last_hit.is_none_or(|h| t - h > SHELLING_REVEAL_TICKS + 1);
            assert!(
                !due || seen,
                "{stem} hidden at tick {t}, last hit {last_hit:?}"
            );
            assert!(
                !late || !seen,
                "{stem} seen at tick {t}, last hit {last_hit:?}"
            );
            // One salvo is enough.
            if last_hit.is_some_and(|h| t - h > 6 * SIM_TICK_HZ) {
                break;
            }
        }
        assert!(last_hit.is_some(), "{stem} hit nobody");
        assert!(
            seen_ticks as f32 * SIM_DT >= SHELLING_REVEAL_SECS - 0.2,
            "{stem} seen for {seen_ticks} ticks"
        );
    }
}

/// A shell on a structure counts too; one on the gun's own side does not.
#[test]
fn structures_tell_too_and_friends_do_not() {
    let Some(l) = live() else { return };
    let (mut w, gun, men) = shoot(&l, "pm-82_41_mortar_squad_mp", 70.0);
    w.squads.remove(&men);
    let source = DamageSource::from_squad(&w.squads[&gun]);
    let burst = |w: &mut SimWorld| {
        w.m70.shelling = indirect::shelling_reveal::shelling_squad(&source, GrenadePayload::Blast);
        w.apply_aoe_blast(0.0, 70.0, 6.0, 80.0, 0.0, Some(&source), 80.0);
        w.m70.shelling = None;
    };
    let own = spawn(&mut w, &l, 0, "conscript_squad_mp", 0.0, 70.0, 0.0).unwrap();
    burst(&mut w);
    assert_eq!(w.squads[&gun].firing_reveal_ticks, 0, "its own men");
    w.squads.remove(&own);
    crate::combat::at_guns_and_beacons_tests::finished_defense(
        &mut w,
        1,
        FieldDefenseKind::Bunker,
        0.0,
        70.0,
        0.0,
    );
    burst(&mut w);
    assert_eq!(w.squads[&gun].firing_reveal_ticks, SHELLING_REVEAL_TICKS);
    assert!(w.is_squad_visible_to_team(gun, 1));
}

/// A thrown grenade is no shell.
#[test]
fn a_grenade_is_no_shell() {
    let Some(l) = live() else { return };
    let mut w = range_world(&l.db, Faction::Soviet, 4);
    let men = spawn(&mut w, &l, 0, "shock_troops_mp", 0.0, 0.0, 0.0).unwrap();
    let source = DamageSource::from_squad(&w.squads[&men]);
    let piece = indirect::shelling_reveal::shelling_squad(&source, GrenadePayload::Blast);
    assert_eq!(piece, None);
}

/// The British mortar pit has no squad: the ground it stands on is seen.
#[test]
fn a_mortar_pit_shows_when_its_round_hurts() {
    let Some(l) = live() else { return };
    let (mut w, gun, _) = shoot(&l, "pm-82_41_mortar_squad_mp", 70.0);
    w.squads.remove(&gun);
    let pit = crate::combat::at_guns_and_beacons_tests::finished_defense(
        &mut w,
        0,
        FieldDefenseKind::MortarPit,
        0.0,
        0.0,
        0.0,
    );
    assert!(!w.is_point_visible_to_team(1, 0.0, 0.0));
    let piece = indirect::shelling_reveal::ShellPiece::Emplacement(pit);
    w.reveal_shelling(piece, 1);
    let mut secs = 0.0;
    while w.is_point_visible_to_team(1, 0.0, 0.0) {
        w.step();
        secs += SIM_DT;
        assert!(secs < 6.0);
    }
    assert!((secs - SHELLING_REVEAL_SECS).abs() <= 0.25, "{secs} s");
}
