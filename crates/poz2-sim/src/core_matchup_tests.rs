//! The fights a match is made of, against the retail weapon files: what a core unit's gun
//! does near, mid and far, and how long it takes to kill its usual enemy.
use super::commanders::commander_cards_tests::num;
use super::abilities::execution_audit_tests::{army_of, put, range_world, spawn};
use super::*;
use crate::combat::veterancy_and_ballistics_tests::{live, Live};

/// `(accuracy, penetration)` near, mid and far, damage min and max of weapon `stem`.
fn file_curves(l: &Live, stem: &str) -> ([f32; 3], [f32; 3], [f32; 2]) {
    let t = l.rgd(l.weapons.get(stem).expect(stem)).root;
    let band = |k: &str| ["near", "mid", "far"].map(|b| num(&t, &["weapon_bag", k, b]));
    let damage = ["min", "max"].map(|b| num(&t, &["weapon_bag", "damage", b]));
    (band("accuracy"), band("penetration"), damage)
}

const FIGHTS: [(&str, &str); 5] = [
    ("riflemen_squad_mp", "grenadier_squad_mp"),
    ("volksgrenadier_squad_mp", "conscript_squad_mp"),
    (
        "mg42_heavy_machine_gun_squad_mp",
        "m1910_maxim_heavy_machine_gun_squad_mp",
    ),
    ("pak40_75mm_at_gun_squad_mp", "t_34_76_squad_mp"),
    ("panther_squad_mp", "m36_tank_destroyer_squad_mp"),
];

#[test]
fn live_core_guns_carry_their_file_s_curves() {
    let Some(l) = live() else { return };
    for stem in FIGHTS.iter().flat_map(|(a, b)| [*a, *b]) {
        let mut w = range_world(&l.db, army_of(&l.db, stem), 1);
        let id = spawn(&mut w, &l, 0, stem, 0.0, 0.0, 0.0).expect(stem);
        let g = &w.squads[&id].weapon;
        let (acc, pen, damage) = file_curves(&l, &g.weapon_stem);
        for (what, ours, theirs) in [
            ("accuracy", [g.acc_near, g.acc_mid, g.acc_far], acc),
            ("penetration", [g.pen_near, g.pen_mid, g.pen_far], pen),
        ] {
            for i in 0..3 {
                assert!(
                    (ours[i] - theirs[i]).abs() <= theirs[i].abs() * 0.01 + 0.001,
                    "{stem} {} {what}: {ours:?}, retail {theirs:?}",
                    g.weapon_stem
                );
            }
            assert!(ours[0] >= ours[2], "{stem} {what} falls with distance");
        }
        assert!(
            g.damage >= damage[0] - 0.01 && g.damage <= damage[1] + 0.01,
            "{stem}: {} damage, retail {damage:?}",
            g.damage
        );
    }
}

/// Seconds `a` takes to kill a `b` that does not shoot back, `dist` metres off in the open;
/// the mean of `n` fights, each cut off after four minutes.
fn time_to_kill(l: &Live, a: &str, b: &str, dist: f32, n: u64) -> f32 {
    let mut sum = 0.0;
    for seed in 0..n {
        let mut w = range_world(&l.db, army_of(&l.db, a), seed);
        let yaw = std::f32::consts::PI;
        let killer = spawn(&mut w, l, 0, a, 0.0, 0.0, 0.0).expect(a);
        let mark = spawn(&mut w, l, 1, b, 0.0, dist, yaw).expect(b);
        let mut ticks = 0;
        while ticks < 240 * SIM_TICK_HZ && w.squads.get(&mark).is_some_and(|s| s.models > 0) {
            if w.squads[&mark].abandoned_vehicle {
                break;
            }
            let hp = w.squads[&mark].model_hps.clone();
            put(&mut w, mark, 0.0, dist, yaw);
            w.squads.get_mut(&mark).unwrap().model_hps = hp;
            w.squads.get_mut(&mark).unwrap().hold_fire = true;
            w.squads.get_mut(&mark).unwrap().retreating = false;
            w.squads.get_mut(&killer).unwrap().vision_radius = 90.0;
            w.step();
            ticks += 1;
        }
        sum += ticks as f32 * SIM_DT;
    }
    sum / n as f32
}

#[test]
fn infantry_kills_faster_the_nearer_it_stands() {
    let Some(l) = live() else { return };
    for (a, b) in FIGHTS[..2].iter().flat_map(|&(a, b)| [(a, b), (b, a)]) {
        let [near, mid, far] = [6.0, 18.0, 32.0].map(|d| time_to_kill(&l, a, b, d, 6));
        println!("{a} on {b}: {near:.0} {mid:.0} {far:.0} s");
        assert!(near < far, "{a} on {b}: {near} near, {far} far");
        assert!(mid <= far * 1.15, "{a} on {b}: {mid} mid, {far} far");
        assert!((5.0..90.0).contains(&near), "{a} on {b}: {near} s near");
        assert!((15.0..239.0).contains(&far), "{a} on {b}: {far} s far");
    }
    // Garands beat Kar 98k rifles close up; the rifles close much of the gap far out.
    let edge = |d: f32| {
        time_to_kill(&l, "grenadier_squad_mp", "riflemen_squad_mp", d, 8)
            / time_to_kill(&l, "riflemen_squad_mp", "grenadier_squad_mp", d, 8)
    };
    let (near, far) = (edge(6.0), edge(32.0));
    println!("riflemen over grenadiers: {near:.2} near, {far:.2} far");
    assert!(near > far, "{near} near, {far} far");
}

#[test]
fn machine_guns_stop_infantry_across_their_range() {
    let Some(l) = live() else { return };
    for (mg, foe) in [
        ("mg42_heavy_machine_gun_squad_mp", "conscript_squad_mp"),
        (
            "m1910_maxim_heavy_machine_gun_squad_mp",
            "grenadier_squad_mp",
        ),
    ] {
        for dist in [12.0, 25.0, 38.0] {
            let mut w = range_world(&l.db, army_of(&l.db, mg), 3);
            let gun = spawn(&mut w, &l, 0, mg, 0.0, 0.0, 0.0).expect(mg);
            let men = spawn(&mut w, &l, 1, foe, 0.0, dist, 0.0).expect(foe);
            w.squads.get_mut(&men).unwrap().hold_fire = true;
            w.squads.get_mut(&gun).unwrap().vision_radius = 60.0;
            let pinned = (0..12 * SIM_TICK_HZ).any(|_| {
                if let Some(sq) = w.squads.get_mut(&men) {
                    sq.model_hps.fill(1.0e5);
                    sq.hp_per_model = 1.0e5;
                }
                w.step();
                w.squads[&men].suppression_status != SuppressionStatus::Normal
            });
            assert!(pinned, "{mg} at {dist} m");
        }
    }
}

/// Anti-tank fights take the shots the files say: `damage` on `hitpoints` through the chance
/// to hit and to penetrate, a shot a reload.
#[test]
fn tank_duels_take_the_shots_retail_s_numbers_ask_for() {
    let Some(l) = live() else { return };
    for (a, b) in [
        ("pak40_75mm_at_gun_squad_mp", "t_34_76_squad_mp"),
        ("panther_squad_mp", "m36_tank_destroyer_squad_mp"),
        ("m36_tank_destroyer_squad_mp", "panther_squad_mp"),
    ] {
        let mut w = range_world(&l.db, army_of(&l.db, a), 1);
        let gun = spawn(&mut w, &l, 0, a, 0.0, 0.0, 0.0).expect(a);
        let mark = spawn(&mut w, &l, 1, b, 0.0, 50.0, 0.0).expect(b);
        let (g, t) = (w.squads[&gun].weapon.clone(), w.squads[&mark].clone());
        let (_, pen, damage) = file_curves(&l, &g.weapon_stem);
        let through = pen.map(|p| (p / t.armor_front).min(1.0));
        println!("{a} on {b}: {through:?} through {} armour", t.armor_front);
        assert!(through[0] >= through[2]);
        let shots = (t.total_hp() / damage[0]).ceil();
        let mut last = 0.0;
        for dist in [10.0, 28.0, 45.0] {
            let took = time_to_kill(&l, a, b, dist, 8);
            let per_shot = took / shots;
            println!("  {dist} m: {took:.0} s, {shots} shots, {per_shot:.1} s each");
            assert!(
                (2.0..16.0).contains(&per_shot),
                "{a} on {b} at {dist}: {took} s"
            );
            assert!(
                took > last * 0.7,
                "{a} on {b}: {took} s at {dist}, {last} before"
            );
            last = took;
        }
    }
    // The PaK 40 goes through a T-34 from the front at any range; so does a Panther through
    // a Jackson.
    for (a, b) in [FIGHTS[3], FIGHTS[4]] {
        let mut w = range_world(&l.db, army_of(&l.db, a), 1);
        let gun = spawn(&mut w, &l, 0, a, 0.0, 0.0, 0.0).unwrap();
        let mark = spawn(&mut w, &l, 1, b, 0.0, 50.0, 0.0).unwrap();
        assert!(w.squads[&gun].weapon.pen_far >= w.squads[&mark].armor_front);
    }
}
