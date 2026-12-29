//! Shot-to-shot cadence of the hand-held anti-tank launchers (M9 Bazooka, Panzerschreck, PIAT).
use crate::*;

/// `(slot weapon, retail fire aim + reload in seconds)`.
const LAUNCHERS: [(&str, f32); 5] = [
    ("m9_bazooka_mp", 6.375),
    ("m9_bazooka_paratrooper_mp", 6.375),
    ("piat_launcher_mp", 6.375),
    ("panzerschreck_54_atw_mp", 8.375),
    ("panzerschreck_atw_mp", 8.375),
];
/// Retail `ready_aim_time + fire_aim_time` of every launcher.
const FIRST_AIM_SECS: f32 = 1.25;

struct Range {
    w: SimWorld,
    shooter: SquadId,
    tank: SquadId,
    whole_tank: Squad,
}

/// A US squad with `carriers` launchers, 22 m from a tank that neither dies nor shoots back.
fn range(stem: &str, carriers: u32, db: ArmyStatsDb) -> Range {
    let mut w = SimWorld::from_map_with_setup(
        gameplay_tests::test_map(false),
        db,
        &MatchSetup {
            seed: 941,
            players: vec![(0, Faction::UsForces), (1, Faction::Wehrmacht)],
        },
    );
    for p in &mut w.players {
        p.resources.manpower = 5000.0;
        p.resources.fuel = 2000.0;
        p.popcap_max = 500;
    }
    let shooter = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    let tank = w.spawn_squad(1, SquadRole::LightTank).unwrap();
    for (id, z) in [(shooter, -60.0), (tank, -38.0)] {
        gameplay_tests::place(&mut w, id, 0.0, z);
        let sq = w.squads.get_mut(&id).unwrap();
        sq.order = OrderKind::None;
        sq.target_pos = None;
        sq.waypoints.clear();
        sq.cur_speed = 0.0;
        sq.facing_yaw = 0.0;
        sq.turret_yaw = 0.0;
        sq.desired_facing = None;
    }
    let sq = w.squads.get_mut(&shooter).unwrap();
    sq.weapon.damage = 0.0;
    push_slot_weapon(sq, stem, carriers, Some(SquadUpgrade::Bazooka), None);
    let t = w.squads.get_mut(&tank).unwrap();
    t.hold_fire = true;
    t.main_gun_destroyed = true;
    let whole_tank = t.clone();
    Range {
        w,
        shooter,
        tank,
        whole_tank,
    }
}

impl Range {
    /// Step once; the launcher shots of the tick. Rifles are left out: under a ground order
    /// only the launcher fires, and its shot carries no weapon stem.
    fn step(&mut self) -> usize {
        let ground = matches!(
            self.w.squads[&self.shooter].order,
            OrderKind::AttackGround { .. }
        );
        self.w.step();
        self.w.squads.insert(self.tank, self.whole_tank.clone());
        self.w
            .last_shots
            .iter()
            .filter(|s| s.team == 0)
            .filter(|s| {
                let stem = s.weapon_stem.as_str();
                (ground && stem.is_empty())
                    || ["bazooka", "panzerschreck", "piat"]
                        .iter()
                        .any(|k| stem.contains(k))
            })
            .count()
    }

    /// Times (s) of the launcher shots over `secs`.
    fn shots_over(&mut self, secs: f32) -> Vec<f32> {
        let mut at = Vec::new();
        for _ in 0..(secs / SIM_DT) as u32 {
            for _ in 0..self.step() {
                at.push(self.w.tick as f32 * SIM_DT);
            }
        }
        at
    }

    fn order(&mut self, c: SimCommand) {
        self.w.apply_commands(0, &[c]);
    }
}

fn dbs() -> Vec<(&'static str, ArmyStatsDb)> {
    let mut out = vec![("offline", ArmyStatsDb::defaults())];
    if let Some(l) = crate::combat::veterancy_and_ballistics_tests::live() {
        out.push(("live", l.db.clone()));
    }
    out
}

/// One tube: the first rocket after raising and aiming, then one per aim and reload.
#[test]
fn a_launcher_aims_first_and_reloads_between_rockets() {
    for (name, db) in dbs() {
        for (stem, cycle) in LAUNCHERS {
            let mut r = range(stem, 1, db.clone());
            let at = r.shots_over(60.0);
            assert!(at.len() >= 7, "{name} {stem}: {at:?}");
            assert!(
                at[0] >= FIRST_AIM_SECS && at[0] <= FIRST_AIM_SECS + 0.5,
                "{name} {stem}: first rocket at {} s",
                at[0]
            );
            for p in at.windows(2) {
                let gap = p[1] - p[0];
                assert!(
                    (gap - cycle).abs() <= SIM_DT + 1e-3,
                    "{name} {stem}: {gap} s between rockets, retail {cycle} s"
                );
            }
        }
    }
}

/// Two tubes give the squad two rockets per cycle, never one tube two (a clock may carry one
/// tick over into the next cycle).
#[test]
fn two_bazookas_each_keep_their_own_reload() {
    for (name, db) in dbs() {
        let mut r = range("m9_bazooka_mp", 2, db);
        let mut last: std::collections::BTreeMap<u32, u64> = Default::default();
        let mut shots = 0;
        for _ in 0..(60.0 / SIM_DT) as u32 {
            r.step();
            let tick = r.w.tick;
            for s in &r.w.last_shot_shooters {
                let stem = r.w.last_shots[s.shot_index].weapon_stem.as_str().to_string();
                if s.squad_id != r.shooter || !stem.contains("bazooka") {
                    continue;
                }
                shots += 1;
                if let Some(before) = last.insert(s.model_index, tick) {
                    let gap = (tick - before) as f32 * SIM_DT;
                    assert!(gap >= 6.375 - SIM_DT - 1e-3, "{name}: soldier {} after {gap} s", s.model_index);
                }
            }
        }
        assert_eq!(last.len(), 2, "{name}: both carriers fire");
        assert!((16..=20).contains(&shots), "{name}: {shots} rockets in 60 s");
    }
}

/// Swapping between Attack Ground and a target does not skip the reload.
#[test]
fn attack_ground_and_normal_fire_share_one_reload() {
    for (stem, cycle) in LAUNCHERS {
        let mut r = range(stem, 1, ArmyStatsDb::defaults());
        let mut at = Vec::new();
        for i in 0..(60 * SIM_TICK_HZ) {
            // Swap every 2 s.
            match i % (4 * SIM_TICK_HZ) {
                0 => {
                    let squad_id = r.shooter;
                    r.order(SimCommand::AttackGround {
                        squad_id,
                        x: 0.0,
                        z: -38.0,
                    });
                }
                k if k == 2 * SIM_TICK_HZ => {
                    let squad_id = r.shooter;
                    r.order(SimCommand::Stop { squad_id });
                }
                _ => {}
            }
            for _ in 0..r.step() {
                at.push(r.w.tick as f32 * SIM_DT);
            }
        }
        assert!(at.len() >= 4, "{stem}: {at:?}");
        for p in at.windows(2) {
            assert!(
                p[1] - p[0] >= cycle - 1e-3,
                "{stem}: rockets {} s apart, retail {cycle} s: {at:?}",
                p[1] - p[0]
            );
        }
    }
}

/// A squad with one tube loaded and one being reloaded puts one rocket into a structure.
#[test]
fn only_loaded_launchers_fire_at_a_structure() {
    let mut r = range("m9_bazooka_mp", 2, ArmyStatsDb::defaults());
    while r.step() == 0 {}
    // The second soldier opens up later in the cycle: from here one is loaded or neither is.
    let id = r.shooter;
    let loaded = r.w.launchers_loaded(id, Some(0)).unwrap();
    assert!(loaded <= 1, "{loaded} loaded straight after a rocket");
    let c = r.w.m52.fire.values_mut().find(|c| c.cooldowns.len() == 2).unwrap();
    c.cooldowns = vec![4.0, 0.0];
    assert_eq!(r.w.launchers_loaded(id, Some(0)), Some(1));
    r.w.structure_shot_fired(id, Some(0), 20.0);
    assert_eq!(r.w.launchers_loaded(id, Some(0)), Some(0));
    let left = r.w.squads[&id].slot_weapons[0].cooldown_secs;
    assert!((left - 4.0).abs() < 1e-3, "next tube in {left} s");
}

/// Losing the target for longer than the grace makes the squad raise the launcher again.
#[test]
fn a_new_target_after_a_lull_is_aimed_at_again() {
    let mut r = range("m9_bazooka_mp", 1, ArmyStatsDb::defaults());
    while r.step() == 0 {}
    let home = r.whole_tank.clone();
    r.whole_tank.x = 400.0;
    r.whole_tank.z = 400.0;
    r.w.squads.insert(r.tank, r.whole_tank.clone());
    r.shots_over(10.0);
    r.whole_tank = home;
    r.w.squads.insert(r.tank, r.whole_tank.clone());
    let from = r.w.tick;
    while r.step() == 0 {
        assert!(r.w.tick - from < 40, "never fired again");
    }
    let waited = (r.w.tick - from) as f32 * SIM_DT;
    assert!(waited >= FIRST_AIM_SECS, "fired {waited} s after sighting");
}

/// Issue #98: a rocket fired at the ground is no more a shot of the squad's rifles than one
/// fired at a tank: it names its squad and no hardpoint.
#[test]
fn issue98_a_launcher_fired_at_the_ground_names_no_hardpoint() {
    let mut r = range(LAUNCHERS[0].0, 1, ArmyStatsDb::defaults());
    let squad_id = r.shooter;
    r.order(SimCommand::AttackGround { squad_id, x: 0.0, z: -45.0 });
    let mut seen = 0;
    for _ in 0..10 * SIM_TICK_HZ {
        r.w.step();
        for s in r.w.last_shots.iter().filter(|s| s.shooter_id == Some(squad_id)) {
            assert_eq!(s.hardpoint, None);
            seen += 1;
        }
    }
    assert!(seen > 0);
}
