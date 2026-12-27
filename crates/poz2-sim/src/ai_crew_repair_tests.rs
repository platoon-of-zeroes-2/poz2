//! The US AI lets a damaged vehicle's own crew mend it.
use crate::ai::TacticalAiController;
use crate::*;

struct Match {
    w: SimWorld,
    ai: TacticalAiController,
    sherman: SquadId,
    log: Vec<SimCommand>,
}

/// A US AI of `level` with one Sherman at `hp` of its health, `(dx, dz)` from its HQ.
fn scene(level: u32, hp: f32, dx: f32, dz: f32) -> Match {
    let mut w = SimWorld::from_map_with_setup(
        gameplay_tests::test_map(false),
        ArmyStatsDb::defaults(),
        &MatchSetup {
            seed: 942,
            players: vec![(0, Faction::UsForces), (1, Faction::Wehrmacht)],
        },
    );
    w.players[0].popcap_max = 500;
    let bp = w
        .stats
        .roster_blueprint(roster_unit("m4a3_sherman_squad_mp").unwrap());
    let sherman = w.spawn_blueprint(0, bp).unwrap();
    let hq = (w.players[0].hq_x, w.players[0].hq_z);
    gameplay_tests::place(&mut w, sherman, hq.0 + dx, hq.1 + dz);
    let sq = w.squads.get_mut(&sherman).unwrap();
    sq.order = OrderKind::None;
    sq.target_pos = None;
    sq.waypoints.clear();
    sq.cur_speed = 0.0;
    crate::sandbox::set_veterancy(sq, 1);
    sq.vehicle_kills = 2;
    let full = sq.hp_per_model;
    sq.current_model_hp = full * hp;
    sq.model_hps = vec![full * hp];
    Match {
        w,
        ai: TacticalAiController::new_with_level(0, level as u8),
        sherman,
        log: Vec::new(),
    }
}

impl Match {
    fn step(&mut self) {
        if self.ai.thinks_at(self.w.tick) {
            let obs = self.w.observe(0);
            let cmds = self.ai.decide(&obs);
            self.w.apply_commands(0, &cmds);
            self.log.extend(cmds);
        }
        self.w.step();
    }

    fn crew(&self) -> Option<SquadId> {
        self.w
            .squads
            .values()
            .find(|s| s.crew_of_vehicle == Some(self.sherman) && s.models > 0)
            .map(|s| s.id)
    }

    fn hull(&self) -> &Squad {
        &self.w.squads[&self.sherman]
    }

    /// Step until `done`, `secs` at the most.
    fn until(&mut self, secs: u32, what: &str, done: impl Fn(&Match) -> bool) {
        for _ in 0..secs * SIM_TICK_HZ {
            if done(self) {
                return;
            }
            self.step();
        }
        panic!("{what}: not within {secs} s");
    }
}

/// Damaged and safe at home: the crew climbs out, repairs the Sherman and climbs back in.
#[test]
fn a_damaged_sherman_is_mended_by_its_own_crew() {
    let mut m = scene(10, 0.5, 18.0, 18.0);
    // No Rear Echelon squad to do it.
    let engineers: Vec<SquadId> = m
        .w
        .squads
        .values()
        .filter(|s| s.owner == 0 && s.role == SquadRole::Pioneer)
        .map(|s| s.id)
        .collect();
    for id in engineers {
        m.w.squads.remove(&id);
    }
    m.until(20, "the crew climbs out", |m| m.crew().is_some());
    assert!(m.hull().abandoned_vehicle);
    let crew = m.crew().unwrap();
    let hp = m.hull().total_hp();
    m.until(20, "the crew repairs", |m| m.hull().total_hp() > hp + 20.0);
    m.until(120, "the crew is back in", |m| !m.hull().abandoned_vehicle);
    assert!(m.hull().hp_ratio() > 0.99, "{}", m.hull().hp_ratio());
    assert!(!m.w.squads.contains_key(&crew));
    // It is the same veteran crew, and it stays in now.
    assert_eq!((m.hull().vet_level, m.hull().vehicle_kills), (1, 2));
    let outs = |m: &Match| {
        m.log
            .iter()
            .filter(|c| matches!(c, SimCommand::DismountVehicleCrew { .. }))
            .count()
    };
    let before = outs(&m);
    for _ in 0..10 * SIM_TICK_HZ {
        m.step();
    }
    assert_eq!(outs(&m), before);
}

/// An enemy comes near while they work: they climb back in at once.
#[test]
fn the_crew_climbs_back_in_when_an_enemy_comes() {
    let mut m = scene(10, 0.4, 18.0, 18.0);
    m.until(20, "the crew climbs out", |m| m.crew().is_some());
    for _ in 0..4 * SIM_TICK_HZ {
        m.step();
    }
    assert!(m.crew().is_some());
    let foe = m.w.spawn_squad(1, SquadRole::LineInfantry).unwrap();
    let (x, z) = (m.hull().x, m.hull().z);
    gameplay_tests::place(&mut m.w, foe, x + 30.0, z);
    m.w.squads.get_mut(&foe).unwrap().hold_fire = true;
    m.until(12, "the crew is back in", |m| !m.hull().abandoned_vehicle);
    assert!(m.hull().hp_ratio() < 0.99, "not whole yet");
}

fn hull_view(m: &Match) -> (PlayerObservation, usize) {
    let obs = m.w.observe(0);
    let i = obs
        .m85
        .crewed_hulls
        .iter()
        .position(|h| h.hull == m.sherman)
        .unwrap();
    (obs, i)
}

/// When it is not the time for it, the crew stays in.
#[test]
fn the_crew_stays_in_a_fight_away_from_home_and_when_all_is_well() {
    let m = scene(10, 0.5, 18.0, 18.0);
    let (safe, i) = hull_view(&m);
    let ai = || TacticalAiController::new_with_level(0, 10);
    let out = |obs: &PlayerObservation| ai().crew_repairs(obs).cmds;
    assert!(matches!(
        out(&safe)[..],
        [SimCommand::DismountVehicleCrew { squad_id }] if squad_id == m.sherman
    ));

    let mut fought = safe.clone();
    fought.m85.crewed_hulls[i].calm_secs = 3.0;
    assert!(out(&fought).is_empty(), "shot at 3 s ago");

    let mut whole = safe.clone();
    let tank = |o: &mut PlayerObservation, f: &dyn Fn(&mut ObservedSquad)| {
        f(o.own_squads.iter_mut().find(|s| s.id == m.sherman).unwrap());
    };
    tank(&mut whole, &|s| s.hp_ratio = 0.95);
    assert!(out(&whole).is_empty(), "a scratch");

    let mut far = safe.clone();
    let hq = far.hq;
    tank(&mut far, &|s| (s.x, s.z) = (hq.0 + 90.0, hq.1));
    far.points.clear();
    assert!(out(&far).is_empty(), "in nobody's land");
    // A point of its own side beside it makes it friendly ground, and an enemy's does not.
    let mut point = safe.points[0].clone();
    (point.x, point.z) = (hq.0 + 95.0, hq.1);
    point.owner_team = Some(far.team);
    far.points.push(point);
    assert_eq!(out(&far).len(), 1, "behind its own lines");
    far.points[0].owner_team = Some(1 - far.team);
    assert!(out(&far).is_empty(), "behind the enemy's");

    // Under way it stops first.
    let mut rolls = safe.clone();
    rolls.m85.crewed_hulls[i].stopped = false;
    assert!(matches!(out(&rolls)[..], [SimCommand::Stop { .. }]));

    // Beginners do not repair vehicles at all.
    assert!(
        TacticalAiController::new_with_level(0, 1)
            .crew_repairs(&safe)
            .cmds
            .is_empty()
    );
}

/// The crew died outside: the nearest squad mans the vehicle.
#[test]
fn a_vehicle_whose_crew_died_outside_is_manned_again() {
    let mut m = scene(10, 1.0, 18.0, 18.0);
    m.w.apply_commands(
        0,
        &[SimCommand::DismountVehicleCrew {
            squad_id: m.sherman,
        }],
    );
    let crew = m.crew().unwrap();
    m.w.squads.remove(&crew);
    let men = m.w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    let (x, z) = (m.hull().x, m.hull().z);
    gameplay_tests::place(&mut m.w, men, x + 12.0, z);
    m.until(30, "somebody mans it", |m| !m.hull().abandoned_vehicle);
    assert_eq!(m.hull().vet_level, 0);
}
