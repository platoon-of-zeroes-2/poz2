//! Milestone 68b: JD's elite AI micro (BUG-271 .. BUG-274). Each test names its bug.
//!
//! The scenes put real squads in a real world (own kit and positions come from
//! [`SimWorld::observe`]); what the enemy shows is written into `obs.m68b` directly, so
//! each rule is pinned down without depending on vision ranges. One test checks that the
//! observation itself only holds what the team sees.
use super::*;
use crate::ai_elite_micro::*;
use crate::ai_observed_enemies::{
    CasSlot, KnownRetreatPoint, RetreatPointKind, SeenEnemy, SeenRecon, SeenStructure, StrafeLane,
    StructureTag, UnitTag,
};

fn world(f0: Faction, f1: Faction) -> SimWorld {
    let mut map = gameplay_tests::test_map(false);
    map.cover.width = 128;
    map.cover.height = 128;
    map.cover.cells = vec![0; 128 * 128];
    let mut w = SimWorld::from_map_with_setup(
        map,
        ArmyStatsDb::defaults(),
        &MatchSetup {
            seed: 6869,
            players: vec![(0, f0), (1, f1)],
        },
    );
    for p in &mut w.players {
        p.resources.manpower = 5000.0;
        p.resources.munitions = 2000.0;
        p.resources.fuel = 2000.0;
        p.popcap_max = 500;
    }
    w.squads.clear();
    w
}

fn put(w: &mut SimWorld, id: SquadId, x: f32, z: f32) {
    gameplay_tests::place(w, id, x, z);
    let sq = w.squads.get_mut(&id).unwrap();
    sq.order = OrderKind::None;
    sq.target_pos = None;
    sq.waypoints.clear();
    sq.cur_speed = 0.0;
    sq.desired_facing = None;
}

/// A retail squad: its roster blueprint, or (for a commander unit) the role blueprint
/// carrying the stem and name a player recognises it by.
fn spawn_stem(w: &mut SimWorld, pid: PlayerId, sbps: &str, x: f32, z: f32) -> SquadId {
    let Some(unit) = roster_unit(sbps) else {
        let (role, name) = match sbps {
            "katyusha_squad_mp" => (SquadRole::RocketArtillery, "BM-13 Katyusha"),
            "m7b1_priest_squad_mp" => (SquadRole::RocketArtillery, "M7 Priest"),
            "sdkfz_251_wurfrahmen_40_halftrack_squad_mp" => {
                (SquadRole::RocketArtillery, "Walking Stuka")
            }
            "t_34_76_squad_mp" => (SquadRole::LightTank, "T-34/76"),
            _ => panic!("{sbps}: not in the roster"),
        };
        return spawn(w, pid, role, sbps, name, x, z);
    };
    let id = w
        .spawn_blueprint(pid, w.stats.roster_blueprint(unit))
        .unwrap();
    put(w, id, x, z);
    id
}

fn spawn(
    w: &mut SimWorld,
    pid: PlayerId,
    role: SquadRole,
    stem: &str,
    name: &str,
    x: f32,
    z: f32,
) -> SquadId {
    let id = w.spawn_squad(pid, role).unwrap();
    put(w, id, x, z);
    let sq = w.squads.get_mut(&id).unwrap();
    if !stem.is_empty() {
        sq.retail_squad = stem.into();
    }
    if !name.is_empty() {
        sq.display_name = name.into();
    }
    id
}

/// A seen enemy squad of player 1.
fn seen(id: u32, role: SquadRole, x: f32, z: f32) -> SeenEnemy {
    SeenEnemy {
        squad_id: id,
        owner: 1,
        role,
        tag: UnitTag::Other,
        x,
        z,
        hp_ratio: 1.0,
        models: 4,
        max_models: 4,
        retreating: false,
        pinned: false,
        suppressed: false,
        set_up: false,
        speed: 0.0,
        heading: 0.0,
    }
}

fn retreater(id: u32, x: f32, z: f32, models: u32, hp: f32) -> SeenEnemy {
    SeenEnemy {
        retreating: true,
        models,
        hp_ratio: hp,
        speed: 5.0,
        ..seen(id, SquadRole::LineInfantry, x, z)
    }
}

fn hq_point(x: f32, z: f32) -> KnownRetreatPoint {
    KnownRetreatPoint {
        owner: 1,
        x,
        z,
        kind: RetreatPointKind::Hq,
    }
}

fn sq(obs: &PlayerObservation, id: SquadId) -> &ObservedSquad {
    obs.own_squads.iter().find(|s| s.id == id).unwrap()
}

// ------------------------------------------------------------------------------ BUG-271

/// BUG-271: every squad with a nearly wiped retreating squad in reach shoots it, not the
/// healthy squad beside it; it lets the retreater go near its retreat point.
#[test]
fn bug271_squads_focus_the_retreating_wipe_in_reach() {
    let mut w = world(Faction::Wehrmacht, Faction::Soviet);
    let a = spawn(&mut w, 0, SquadRole::EliteInfantry, "", "", 0.0, 0.0);
    let b = spawn(&mut w, 0, SquadRole::EliteInfantry, "", "", 4.0, 0.0);
    let mut obs = w.observe(0);
    obs.m68b.enemies = vec![
        seen(900, SquadRole::LineInfantry, 15.0, 4.0),
        retreater(901, 22.0, 0.0, 1, 0.2),
    ];
    obs.m68b.retreat_points = vec![hq_point(110.0, 0.0)];
    assert!(is_wipe_candidate(&obs.m68b.enemies[1], 16));
    assert!(
        !is_wipe_candidate(&obs.m68b.enemies[0], 16),
        "healthy, not retreating"
    );
    assert_eq!(
        wipe_target(&obs, sq(&obs, a), 30.0, 16).map(|e| e.squad_id),
        Some(901)
    );

    let mut st = AiM68b::default();
    let mut cmds = Vec::new();
    let mut handled = Vec::new();
    // No grenades for this test: only the focus fire.
    obs.m68b.own.iter_mut().for_each(|k| k.grenade = None);
    finish_wipes(&mut st, &obs, 16, &mut cmds, &mut handled, &[]);
    assert!(
        cmds.contains(&SimCommand::AttackSquad {
            squad_id: a,
            target_id: 901
        }),
        "{cmds:?}"
    );
    assert!(
        cmds.contains(&SimCommand::AttackSquad {
            squad_id: b,
            target_id: 901
        }),
        "{cmds:?}"
    );
    assert!(
        !cmds
            .iter()
            .any(|c| matches!(c, SimCommand::AttackSquad { target_id: 900, .. }))
    );

    // Same orders from the same observation: deterministic, and not re-sent next think.
    let mut st2 = AiM68b::default();
    let mut again = Vec::new();
    finish_wipes(&mut st2, &obs, 16, &mut again, &mut Vec::new(), &[]);
    assert_eq!(cmds, again);
    let mut next = Vec::new();
    finish_wipes(&mut st, &obs, 16, &mut next, &mut Vec::new(), &[]);
    assert!(next.is_empty(), "focus kept, not re-ordered: {next:?}");

    // Near its HQ it is let go: the focus ends with a stop, nobody chases it home.
    obs.m68b.enemies[1].x = 75.0;
    obs.m68b.retreat_points = vec![hq_point(100.0, 0.0)];
    let mut stop = Vec::new();
    finish_wipes(&mut st, &obs, 16, &mut stop, &mut Vec::new(), &[]);
    assert!(stop.contains(&SimCommand::Stop { squad_id: a }), "{stop:?}");
    assert!(
        !stop
            .iter()
            .any(|c| matches!(c, SimCommand::AttackSquad { .. }))
    );
    assert!(st.focus.is_empty());

    // Below rank 16 the rules stay off.
    let mut low = Vec::new();
    micro(
        &mut AiM68b::default(),
        &obs,
        15,
        &mut low,
        &mut Vec::new(),
        &mut Vec::new(),
    );
    assert!(low.is_empty());
}

/// BUG-271: a kill grenade is thrown where the retreater will be when it goes off: along
/// its line home by speed x (wind-up + flight + fuse).
#[test]
fn bug271_lead_grenade_intercepts_the_retreat() {
    let mut w = world(Faction::Soviet, Faction::Wehrmacht);
    let guards = w.spawn_blueprint(0, w.stats.soviet_guards.clone()).unwrap();
    put(&mut w, guards, 0.0, 0.0);
    let mut obs = w.observe(0);
    let (range, lead) = obs
        .m68b
        .kit(guards)
        .and_then(|k| k.grenade)
        .expect("Guards frag ready");
    assert!(lead > 1.0 && range >= 15.0, "range {range}, lead {lead}");
    // A one-man squad running home east at 5 m/s, placed so the lead point is in reach.
    let start = (range - 3.0 - 5.0 * lead).max(3.0);
    obs.m68b.enemies = vec![retreater(901, start, 0.0, 1, 0.2)];
    obs.m68b.retreat_points = vec![hq_point(110.0, 0.0)];
    let e = obs.m68b.enemies[0];
    let (lx, lz) = retreat_lead_point(&obs, &e, lead);
    assert!(
        (lx - (start + 5.0 * lead)).abs() < 1e-3 && lz.abs() < 1e-3,
        "lead ({lx}, {lz})"
    );

    let mut st = AiM68b::default();
    let mut cmds = Vec::new();
    finish_wipes(&mut st, &obs, 16, &mut cmds, &mut Vec::new(), &[]);
    let thrown = cmds.iter().find_map(|c| match c {
        SimCommand::ThrowGrenade { squad_id, x, z } if *squad_id == guards => Some((*x, *z)),
        _ => None,
    });
    let (x, z) = thrown.unwrap_or_else(|| panic!("lead throw: {cmds:?}"));
    assert!((x - lx).abs() < 1e-3 && (z - lz).abs() < 1e-3);
    assert!(x > e.x + 4.0, "thrown ahead of the squad, not at it");
    // One throw per squad, then it waits.
    let mut again = Vec::new();
    finish_wipes(&mut st, &obs, 16, &mut again, &mut Vec::new(), &[]);
    assert!(
        !again
            .iter()
            .any(|c| matches!(c, SimCommand::ThrowGrenade { .. }))
    );

    // The lead never passes the retreat point.
    obs.m68b.retreat_points = vec![hq_point(start + 2.0, 0.0)];
    let (cx, _) = retreat_lead_point(&obs, &obs.m68b.enemies[0], lead);
    assert!((cx - (start + 2.0)).abs() < 1e-3);
    // The sim takes the order: the wind-up starts at once.
    w.apply_commands(
        0,
        &[SimCommand::ThrowGrenade {
            squad_id: guards,
            x,
            z,
        }],
    );
    assert!(w.squads[&guards].pending_throw.is_some());
    // While it winds up the kit offers no second grenade.
    assert!(w.observe(0).m68b.kit(guards).unwrap().grenade.is_none());
}

/// BUG-620: nor is it paid with the munitions of a weapon bought in the same think.
#[test]
fn bug620_a_lead_grenade_is_not_paid_with_the_munitions_of_a_weapon() {
    let mut w = world(Faction::Soviet, Faction::Wehrmacht);
    let guards = w.spawn_blueprint(0, w.stats.soviet_guards.clone()).unwrap();
    put(&mut w, guards, 0.0, 0.0);
    let line = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    put(&mut w, line, -60.0, 20.0);
    let mut obs = w.observe(0);
    let (range, lead) = obs.m68b.kit(guards).and_then(|k| k.grenade).unwrap();
    let start = (range - 3.0 - 5.0 * lead).max(3.0);
    obs.m68b.enemies = vec![retreater(901, start, 0.0, 1, 0.2)];
    obs.m68b.retreat_points = vec![hq_point(110.0, 0.0)];
    obs.resources.munitions = 70.0;
    let offer = crate::ai_observed_match::ArmsOffer {
        squad: line,
        upgrade: SquadUpgrade::Dp28,
        munitions: 50.0,
        away: 0.0,
        second: false,
    };
    for arms in [Vec::new(), vec![offer]] {
        obs.m85.arms = arms.clone();
        let cmds = TacticalAiController::new_with_level(0, 16).decide(&obs);
        let is = |f: fn(&SimCommand) -> bool| cmds.iter().any(f);
        let bought = is(|c| matches!(c, SimCommand::UpgradeSquad { .. }));
        let thrown = is(|c| matches!(c, SimCommand::ThrowGrenade { .. }));
        assert_eq!(
            (bought, thrown),
            (!arms.is_empty(), arms.is_empty()),
            "{cmds:?}"
        );
    }
}

// ------------------------------------------------------------------------------ BUG-272

/// BUG-272: a fast tank drives through a set-up HMG to a point 7 m past it, never at a
/// retreating squad, never into an AT gun's screen, and backs out when AT answers.
#[test]
fn bug272_tank_crushes_through_set_up_hmg_and_backs_out_of_at() {
    let mut w = world(Faction::Soviet, Faction::Wehrmacht);
    let t34 = spawn_stem(&mut w, 0, "t_34_76_squad_mp", 0.0, 0.0);
    let mut obs = w.observe(0);
    let kit = obs.m68b.kit(t34).copied().unwrap();
    assert!(kit.can_crush && kit.tag == UnitTag::FastCrusher, "{kit:?}");
    let mg = SeenEnemy {
        set_up: true,
        ..seen(900, SquadRole::MachineGun, 0.0, 30.0)
    };
    obs.m68b.enemies = vec![mg];
    assert!(is_crush_target(&obs, &mg));
    let (wx, wz) = crush_waypoint(&obs, sq(&obs, t34), &mg);
    assert!(
        wx.abs() < 1e-3 && (wz - 37.0).abs() < 1e-3,
        "drive 7 m through ({wx}, {wz})"
    );

    let mut st = AiM68b::default();
    let mut cmds = Vec::new();
    tank_crush(&mut st, &obs, &mut cmds, &mut Vec::new(), &mut Vec::new());
    assert_eq!(
        cmds,
        vec![SimCommand::Move {
            squad_id: t34,
            x: wx,
            z: wz,
            facing: None
        }]
    );
    assert_eq!(st.crush.len(), 1);

    // AT answers mid-run: back out to where the run began.
    obs.m68b
        .enemies
        .push(seen(901, SquadRole::AtGun, 10.0, 40.0));
    let mut back = Vec::new();
    tank_crush(&mut st, &obs, &mut back, &mut Vec::new(), &mut Vec::new());
    assert_eq!(
        back,
        vec![SimCommand::ReverseMove {
            squad_id: t34,
            x: 0.0,
            z: 0.0
        }]
    );
    assert!(st.crush[0].backing);

    // A fresh look with the AT gun there: no run at all.
    let mut none = Vec::new();
    tank_crush(
        &mut AiM68b::default(),
        &obs,
        &mut none,
        &mut Vec::new(),
        &mut Vec::new(),
    );
    assert!(none.is_empty(), "never nose-first into an AT gun: {none:?}");

    // Retreating infantry is never a crush target; an isolated engineer squad is; a lone
    // rifle squad (it may carry a snare) is not, unless it is pinned.
    let run = retreater(902, 0.0, 25.0, 1, 0.1);
    let sappers = seen(903, SquadRole::Pioneer, 0.0, 25.0);
    let rifles = seen(904, SquadRole::LineInfantry, 0.0, 25.0);
    let pinned = SeenEnemy {
        pinned: true,
        ..rifles
    };
    for (e, want) in [
        (run, false),
        (sappers, true),
        (rifles, false),
        (pinned, true),
    ] {
        obs.m68b.enemies = vec![e];
        assert_eq!(is_crush_target(&obs, &e), want, "{e:?}");
    }
    // Two rifle squads together screen each other with snares.
    obs.m68b.enemies = vec![pinned, seen(905, SquadRole::LineInfantry, 4.0, 26.0)];
    assert!(at_screen_near(&obs, 0.0, 25.0));
    let mut none = Vec::new();
    tank_crush(
        &mut AiM68b::default(),
        &obs,
        &mut none,
        &mut Vec::new(),
        &mut Vec::new(),
    );
    assert!(none.is_empty());

    // A light vehicle never tries.
    let mut w2 = world(Faction::Soviet, Faction::Wehrmacht);
    let light = spawn(
        &mut w2,
        0,
        SquadRole::LightTank,
        "m3a1_scout_car_squad_mp",
        "M3 Scout Car",
        0.0,
        0.0,
    );
    let mut obs2 = w2.observe(0);
    assert_ne!(obs2.m68b.kit(light).unwrap().tag, UnitTag::FastCrusher);
    obs2.m68b.enemies = vec![mg];
    let mut none = Vec::new();
    tank_crush(
        &mut AiM68b::default(),
        &obs2,
        &mut none,
        &mut Vec::new(),
        &mut Vec::new(),
    );
    assert!(none.is_empty());
}

// ------------------------------------------------------------------------------ BUG-273

/// BUG-273: a Katyusha backs off toward its HQ while its barrage recharges (> 10 s) and
/// rolls back to the firing spot 8-10 s before it is ready.
#[test]
fn bug273_rocket_artillery_shoots_and_scoots() {
    let mut w = world(Faction::Soviet, Faction::Wehrmacht);
    let kat = spawn_stem(&mut w, 0, "katyusha_squad_mp", -20.0, 0.0);
    let hq = w.players[0].hq_x;
    assert!(hq < -20.0, "HQ to the west: {hq}");
    w.squads.get_mut(&kat).unwrap().barrage_cd_secs = 25.0;
    let obs = w.observe(0);
    assert_eq!(obs.m68b.kit(kat).unwrap().tag, UnitTag::Katyusha);
    let mut st = AiM68b {
        fired: vec![(kat, obs.tick)],
        ..Default::default()
    };
    let mut cmds = Vec::new();
    let mut reserved = Vec::new();
    artillery(&mut st, &obs, &mut cmds, &[], &mut reserved);
    match cmds.as_slice() {
        [SimCommand::ReverseMove { squad_id, x, z }] => {
            assert_eq!(*squad_id, kat);
            assert!(
                *x < -20.0 - 20.0 && z.abs() < 1.0,
                "backs toward the HQ: ({x}, {z})"
            );
        }
        other => panic!("{other:?}"),
    }
    assert!(reserved.contains(&kat));
    // Still recharging: it stays back, nothing new.
    w.squads.get_mut(&kat).unwrap().barrage_cd_secs = 15.0;
    let mut quiet = Vec::new();
    artillery(&mut st, &w.observe(0), &mut quiet, &[], &mut Vec::new());
    assert!(quiet.is_empty(), "{quiet:?}");
    // 9 s left: roll back up to the firing spot.
    w.squads.get_mut(&kat).unwrap().barrage_cd_secs = 9.0;
    let mut up = Vec::new();
    artillery(&mut st, &w.observe(0), &mut up, &[], &mut Vec::new());
    assert_eq!(
        up,
        vec![SimCommand::Move {
            squad_id: kat,
            x: -20.0,
            z: 0.0,
            facing: None
        }]
    );
}

/// BUG-273: two or more seen squads retreating home draw a barrage on their arrival zone;
/// a Vet 1 Katyusha sweeps a line from the retreaters into it.
#[test]
fn bug273_mass_retreat_draws_a_barrage_on_the_arrival_zone() {
    let mut w = world(Faction::Soviet, Faction::Wehrmacht);
    let kat = spawn_stem(&mut w, 0, "katyusha_squad_mp", 0.0, 0.0);
    let mut obs = w.observe(0);
    obs.m68b.retreat_points = vec![hq_point(90.0, 0.0)];
    obs.m68b.enemies = vec![
        retreater(901, 50.0, 4.0, 3, 0.6),
        retreater(902, 54.0, -4.0, 4, 0.8),
    ];
    let (zone, centre, n) = mass_retreat_zone(&obs, 0.0, 0.0).expect("two retreaters, one home");
    assert_eq!(n, 2);
    assert!(
        (zone.0 - 82.0).abs() < 1e-3 && zone.1.abs() < 1e-3,
        "8 m in front of the HQ: {zone:?}"
    );
    assert!((centre.0 - 52.0).abs() < 1e-3);

    let mut cmds = Vec::new();
    artillery(
        &mut AiM68b::default(),
        &obs,
        &mut cmds,
        &[],
        &mut Vec::new(),
    );
    assert_eq!(
        cmds,
        vec![SimCommand::Barrage {
            squad_id: kat,
            x: zone.0,
            z: zone.1
        }]
    );

    // Vet 1: the line barrage from the retreaters into their base.
    obs.m68b.own.iter_mut().for_each(|k| k.vet_level = 1);
    let mut line = Vec::new();
    artillery(
        &mut AiM68b::default(),
        &obs,
        &mut line,
        &[],
        &mut Vec::new(),
    );
    assert_eq!(
        line,
        vec![SimCommand::CreepingBarrage {
            squad_id: kat,
            start_x: centre.0,
            start_z: centre.1,
            end_x: zone.0,
            end_z: zone.1
        }]
    );
    // One retreater alone is no mass retreat.
    obs.m68b.enemies.truncate(1);
    assert!(mass_retreat_zone(&obs, 0.0, 0.0).is_none());
}

/// BUG-273: the Walking Stuka goes for an ambulance before clustered team weapons; the
/// Priest for an OKW truck before enemy artillery.
#[test]
fn bug273_walking_stuka_and_priest_priorities() {
    let mut w = world(Faction::Wehrmacht, Faction::UsForces);
    let stuka = spawn_stem(
        &mut w,
        0,
        "sdkfz_251_wurfrahmen_40_halftrack_squad_mp",
        0.0,
        0.0,
    );
    let mut obs = w.observe(0);
    assert_eq!(obs.m68b.kit(stuka).unwrap().tag, UnitTag::WalkingStuka);
    let mg_a = SeenEnemy {
        set_up: true,
        ..seen(900, SquadRole::MachineGun, 60.0, 0.0)
    };
    let mg_b = SeenEnemy {
        set_up: true,
        ..seen(901, SquadRole::MachineGun, 66.0, 4.0)
    };
    let ambulance = SeenEnemy {
        tag: UnitTag::Ambulance,
        ..seen(902, SquadRole::Halftrack, 80.0, 30.0)
    };
    obs.m68b.enemies = vec![mg_a, mg_b];
    let all = |_: f32, _: f32| true;
    assert_eq!(
        stuka_priority_target(&obs, (0.0, 0.0), all),
        Some((60.0, 0.0)),
        "clustered team weapons"
    );
    obs.m68b.enemies.push(ambulance);
    assert_eq!(
        stuka_priority_target(&obs, (0.0, 0.0), all),
        Some((80.0, 30.0)),
        "the ambulance first"
    );
    let mut cmds = Vec::new();
    artillery(
        &mut AiM68b::default(),
        &obs,
        &mut cmds,
        &[],
        &mut Vec::new(),
    );
    assert_eq!(
        cmds,
        vec![SimCommand::Barrage {
            squad_id: stuka,
            x: 80.0,
            z: 30.0
        }]
    );
    // A Forward Assembly beats the team weapons too; the ambulance still comes first.
    obs.m68b.structures = vec![SeenStructure {
        x: 70.0,
        z: -20.0,
        tag: StructureTag::ForwardAssembly,
    }];
    obs.m68b.enemies.pop();
    assert_eq!(
        stuka_priority_target(&obs, (0.0, 0.0), all),
        Some((70.0, -20.0))
    );

    // Priest: an OKW truck before an enemy Walking Stuka.
    let mut w = world(Faction::UsForces, Faction::Okw);
    let priest = spawn_stem(&mut w, 0, "m7b1_priest_squad_mp", 0.0, 0.0);
    let mut obs = w.observe(0);
    assert_eq!(obs.m68b.kit(priest).unwrap().tag, UnitTag::Priest);
    let enemy_arty = SeenEnemy {
        tag: UnitTag::WalkingStuka,
        ..seen(910, SquadRole::RocketArtillery, 90.0, 10.0)
    };
    obs.m68b.enemies = vec![enemy_arty];
    assert_eq!(priest_priority_target(&obs, all), Some((90.0, 10.0)));
    obs.m68b.structures = vec![SeenStructure {
        x: 100.0,
        z: -10.0,
        tag: StructureTag::OkwTruck,
    }];
    assert_eq!(priest_priority_target(&obs, all), Some((100.0, -10.0)));
    let mut cmds = Vec::new();
    artillery(
        &mut AiM68b::default(),
        &obs,
        &mut cmds,
        &[],
        &mut Vec::new(),
    );
    assert!(
        matches!(cmds.as_slice(), [SimCommand::CreepingBarrage { squad_id, .. }] if *squad_id == priest),
        "{cmds:?}"
    );
}

// ------------------------------------------------------------------------------ BUG-274

/// BUG-274: with recon and a strafe ready, the AI flies recon over a seen enemy rocket gun
/// (or a badly hurt tank) and strafes it; not again for 30 s.
#[test]
fn bug274_recon_then_strafe_on_artillery_and_hurt_tanks() {
    let mut w = world(Faction::Wehrmacht, Faction::Soviet);
    spawn(&mut w, 0, SquadRole::LineInfantry, "", "", -60.0, 0.0);
    let mut obs = w.observe(0);
    obs.m68b.cas = vec![
        CasSlot {
            slot: 1,
            recon: true,
            strafe: false,
            ready: true,
            munitions: 0.0,
        },
        CasSlot {
            slot: 3,
            recon: false,
            strafe: true,
            ready: true,
            munitions: 0.0,
        },
    ];
    let tank = SeenEnemy {
        hp_ratio: 0.3,
        ..seen(900, SquadRole::LightTank, 40.0, 10.0)
    };
    let kat = SeenEnemy {
        tag: UnitTag::Katyusha,
        ..seen(901, SquadRole::RocketArtillery, 60.0, -20.0)
    };
    obs.m68b.enemies = vec![tank, kat];
    assert_eq!(
        cas_target(&obs).map(|e| e.squad_id),
        Some(901),
        "artillery first"
    );
    let mut st = AiM68b::default();
    let mut cmds = Vec::new();
    // Each could be paid alone, the two together could not.
    let mut poor = obs.clone();
    (poor.m68b.cas[0].munitions, poor.m68b.cas[1].munitions) = (60.0, 180.0);
    poor.resources.munitions = 200.0;
    cas_combo(&mut st, &poor, &mut cmds);
    assert_eq!(cmds, vec![]);
    cas_combo(&mut st, &obs, &mut cmds);
    assert_eq!(
        cmds,
        vec![
            SimCommand::UseRetailCommanderAbility {
                slot: 1,
                x: 60.0,
                z: -20.0
            },
            SimCommand::UseRetailCommanderAbility {
                slot: 3,
                x: 60.0,
                z: -20.0
            },
        ]
    );
    let mut again = Vec::new();
    cas_combo(&mut st, &obs, &mut again);
    assert!(again.is_empty(), "30 s between combos");
    // Only the hurt tank: it is the target. A healthy tank is not.
    obs.m68b.enemies = vec![tank];
    assert_eq!(cas_target(&obs).map(|e| e.squad_id), Some(900));
    obs.m68b.enemies[0].hp_ratio = 0.9;
    assert!(cas_target(&obs).is_none());
    // Without a ready recon no combo.
    obs.m68b.enemies = vec![kat];
    obs.m68b.cas[0].ready = false;
    let mut none = Vec::new();
    cas_combo(&mut AiM68b::default(), &obs, &mut none);
    assert!(none.is_empty());
}

/// BUG-274: own artillery and hurt tanks leave a seen strafe corridor sideways, and the
/// line a seen enemy recon plane flies; healthy infantry is left to the M66 evasion.
#[test]
fn bug274_artillery_and_hurt_tanks_leave_strafe_lanes_sideways() {
    let mut w = world(Faction::Soviet, Faction::Wehrmacht);
    let kat = spawn_stem(&mut w, 0, "katyusha_squad_mp", 2.0, 10.0);
    let tank = spawn_stem(&mut w, 0, "t_34_76_squad_mp", -3.0, -20.0);
    let rifles = spawn(&mut w, 0, SquadRole::LineInfantry, "", "", 1.0, 0.0);
    let mut obs = w.observe(0);
    obs.own_squads
        .iter_mut()
        .find(|s| s.id == tank)
        .unwrap()
        .hp_ratio = 0.3;
    // A lane along +z through x = 0, 8 m either side.
    let lane = StrafeLane {
        a: (0.0, -40.0),
        b: (0.0, 40.0),
        half_width: 8.0,
        secs_left: 5.0,
    };
    obs.m68b.strafe_lanes = vec![lane];
    let mut st = AiM68b::default();
    let mut cmds = vec![SimCommand::Move {
        squad_id: kat,
        x: 0.0,
        z: 0.0,
        facing: None,
    }];
    strafe_escape(&mut st, &obs, &mut cmds);
    let exit = |id: SquadId| {
        cmds.iter().find_map(|c| match c {
            SimCommand::Move { squad_id, x, z, .. } if *squad_id == id => Some((*x, *z)),
            _ => None,
        })
    };
    let (kx, kz) = exit(kat).expect("Katyusha leaves");
    assert!(
        (kz - 10.0).abs() < 1e-3,
        "straight sideways, not along the lane: z {kz}"
    );
    assert!(
        kx >= 8.0 + 10.0 - 1e-3,
        "to its own side, clear of the edge: x {kx}"
    );
    let (tx, tz) = exit(tank).expect("hurt tank leaves");
    assert!(
        (tz + 20.0).abs() < 1e-3 && tx <= -18.0 + 1e-3,
        "({tx}, {tz})"
    );
    assert!(exit(rifles).is_none(), "infantry is the M66 rule's");
    assert_eq!(
        cmds.iter().filter(|c| c.squad_id() == Some(kat)).count(),
        1,
        "old order replaced"
    );

    // A recon plane over the Katyusha: a lane flown from the enemy HQ, left sideways.
    let mut obs = w.observe(0);
    obs.m68b.retreat_points = vec![hq_point(100.0, 10.0)];
    obs.m68b.recon = vec![SeenRecon {
        x: 2.0,
        z: 10.0,
        radius: 20.0,
    }];
    let lanes = threat_lanes(&obs);
    assert_eq!(lanes.len(), 1);
    let mut cmds = Vec::new();
    strafe_escape(&mut AiM68b::default(), &obs, &mut cmds);
    let (x, z) = cmds
        .iter()
        .find_map(|c| match c {
            SimCommand::Move { squad_id, x, z, .. } if *squad_id == kat => Some((*x, *z)),
            _ => None,
        })
        .expect("leaves the recon line");
    assert!(
        (x - 2.0).abs() < 1e-3 && (z - 10.0).abs() > 10.0,
        "perpendicular to an east-west run: ({x}, {z})"
    );
}

// ------------------------------------------------------------------------------ zero cheat

/// The M68b observation holds only enemies the team sees now, and only seen forward
/// retreat points; each enemy HQ is public.
#[test]
fn m68b_observation_is_fog_filtered() {
    let mut w = world(Faction::Soviet, Faction::Wehrmacht);
    let own = spawn(&mut w, 0, SquadRole::LineInfantry, "", "", 0.0, 0.0);
    let near = spawn(&mut w, 1, SquadRole::LineInfantry, "", "", 12.0, 0.0);
    let far = spawn(&mut w, 1, SquadRole::LineInfantry, "", "", 0.0, 110.0);
    w.squads.get_mut(&near).unwrap().retreating = true;
    w.step();
    let obs = w.observe(0);
    assert!(obs.m68b.kit(own).is_some());
    assert!(
        obs.m68b.enemy(near).is_some_and(|e| e.retreating),
        "{:?}",
        obs.m68b.enemies
    );
    assert!(obs.m68b.enemy(far).is_none(), "nothing from the fog");
    let p1 = &w.players[1];
    assert_eq!(
        obs.m68b.retreat_points,
        vec![KnownRetreatPoint {
            owner: 1,
            x: p1.hq_x,
            z: p1.hq_z,
            kind: RetreatPointKind::Hq
        }]
    );
    assert!(obs.m68b.kit(near).is_none(), "no enemy kit");
}

/// The whole rank 16 controller stays deterministic with the new micro: two runs of the
/// same match give the same orders.
#[test]
fn m68b_controller_is_deterministic() {
    use crate::PlayerController;
    let run = || {
        let mut w = world(Faction::Wehrmacht, Faction::Soviet);
        let _a = spawn(&mut w, 0, SquadRole::EliteInfantry, "", "", 0.0, 0.0);
        let e = spawn(&mut w, 1, SquadRole::LineInfantry, "", "", 18.0, 0.0);
        {
            let s = w.squads.get_mut(&e).unwrap();
            s.retreating = true;
            s.models = 1;
        }
        w.step();
        let mut ai = crate::ai::TacticalAiController::new_with_level(0, 16).with_strategy_seed(7);
        let mut out = Vec::new();
        for _ in 0..40 {
            if ai.thinks_at(w.tick) {
                let obs = w.observe(0);
                let cmds = ai.decide(&obs);
                out.push(format!("{cmds:?}"));
                w.apply_commands(0, &cmds);
            }
            w.step();
        }
        out
    };
    assert_eq!(run(), run());
}
