//! Regression tests for the playtest of 2026-12-26 (`docs/plans/playtest-2026-12-26-bugs.md`).
use poz2_map::portable_math::PortableMath;
use crate::abilities::execution_audit_tests::{put, range_world, spawn};
use crate::combat::veterancy_and_ballistics_tests::{live, Live};
use crate::movement::infantry_gait_tests::live_world;
use crate::*;
use std::collections::BTreeSet;
use std::f32::consts::{FRAC_PI_2, PI};

fn secs(w: &mut SimWorld, s: f32) {
    for _ in 0..(s * SIM_TICK_HZ as f32).round() as u32 {
        w.step();
    }
}

fn field(l: &Live, army: Faction) -> SimWorld {
    let mut w = range_world(&l.db, army, 5);
    w.continue_after_victory = true;
    w
}

fn quiet(w: &mut SimWorld, id: SquadId) {
    w.squads.get_mut(&id).unwrap().hold_fire = true;
}

fn attack(squad_id: SquadId, target_id: SquadId) -> SimCommand {
    SimCommand::AttackSquad { squad_id, target_id }
}

fn go(squad_id: SquadId, x: f32, z: f32) -> SimCommand {
    SimCommand::Move { squad_id, x, z, facing: None }
}

/// A finished base building of player 0 at `(x, z)`.
fn raise(w: &mut SimWorld, kind: BuildingKind, x: f32, z: f32) {
    let id = w.next_building_id;
    w.next_building_id += 1;
    let mut b = w.buildings.iter().find(|b| b.owner == 0).unwrap().clone();
    (b.id, b.kind, b.x, b.z) = (id, kind, x, z);
    b.hp = building_max_hp(kind);
    b.max_hp = b.hp;
    b.build_progress = 1.0;
    b.production_queue.clear();
    w.buildings.push(b);
}

/// A shot of squad `id` this tick (of the main gun alone, with `cannon`).
fn shot_of(w: &SimWorld, id: SquadId, cannon: bool) -> Option<&ShotEvent> {
    let sq = w.squads.get(&id)?;
    w.last_shots.iter().find(|s| {
        s.team == sq.team
            && (s.is_cannon || !cannon)
            && dist_sq(s.from.0, s.from.1, sq.x, sq.z) < 8.0 * 8.0
    })
}

// ---- PT-05: houses --------------------------------------------------------------------------

/// Every kind of order that sends a squad out of a house gets it out, from every house of
/// three maps, and it never ends up in the walls.
#[test]
fn every_house_lets_its_garrison_out() {
    let Some(l) = live() else { return };
    for map in ["2p_langres", "4p_minsk_pocket_frontline", "8p_general_mud"] {
        let map = map.strip_prefix("2p_").unwrap_or(map);
        let mut w = live_world(&l, map, 3, |_| Faction::Soviet);
        w.continue_after_victory = true;
        // A hold smaller than the squad turns it away.
        let men = w.stats.get_for_faction(Faction::Soviet, SquadRole::LineInfantry).models;
        let holds = w.world_buildings.iter().filter(|b| b.holds_men(men));
        let houses: Vec<(u32, f32, f32, f32)> = holds.map(|b| (b.id, b.x, b.z, b.radius)).collect();
        assert!(!houses.is_empty(), "{map}");
        for (bid, bx, bz, r) in houses {
            for order in 0..4 {
                w.squads.clear();
                w.players[0].popcap_used = 0;
                w.world_buildings.iter_mut().for_each(|b| b.occupants.clear());
                let gun = order == 3;
                let role = if gun { SquadRole::MachineGun } else { SquadRole::LineInfantry };
                let id = w.spawn_squad(0, role).unwrap();
                assert!(w.enter_garrison(id, bid));
                secs(&mut w, 1.0);
                let yaw = bid as f32 * 2.4 + order as f32;
                // A step from the wall, and well away.
                let far = r + if order == 1 { 1.0 } else { 8.0 };
                let (x, z) = (bx + yaw.psin() * far, bz + yaw.pcos() * far);
                let cmd = match order {
                    2 => SimCommand::Ungarrison { squad_id: id },
                    3 => SimCommand::Move { squad_id: id, x, z, facing: Some(yaw) },
                    _ => go(id, x, z),
                };
                w.apply_commands(0, &[cmd]);
                secs(&mut w, 5.0);
                let sq = &w.squads[&id];
                let b = w.world_buildings.iter().find(|b| b.id == bid).unwrap();
                assert!(
                    sq.garrisoned_in.is_none() && !b.footprint_contains(sq.x, sq.z, -0.1),
                    "{map}, house {bid}, order {order}: at ({:.1}, {:.1})",
                    sq.x,
                    sq.z
                );
                assert!(b.occupants.is_empty());
            }
        }
    }
}

/// A house on the border of the map has its middle outside: the squad in it was taken for one
/// still walking on, which takes no orders.
#[test]
fn a_squad_in_a_house_at_the_edge_takes_orders() {
    let Some(l) = live() else { return };
    let mut w = field(&l, Faction::Soviet);
    let id = spawn(&mut w, &l, 0, "conscript_squad_mp", 0.0, 0.0, 0.0).unwrap();
    let out = w.playable_width * 0.5 + 2.0;
    let sq = w.squads.get_mut(&id).unwrap();
    sq.x = out;
    assert!(w.is_entering_battlefield(&w.squads[&id]));
    w.squads.get_mut(&id).unwrap().garrisoned_in = Some(1);
    assert!(!w.is_entering_battlefield(&w.squads[&id]));
}

// ---- PT-06: Pathfinders ---------------------------------------------------------------------

/// Men `shooter` fells of a full-health squad with single hits in `s` seconds at `far` m, and
/// whether any shot of it was a sniper's.
fn one_shots(l: &Live, shooter: &str, victim: &str, far: f32, s: u32) -> (u32, bool) {
    let army = crate::abilities::execution_audit_tests::army_of(&l.db, shooter);
    let mut w = field(l, army);
    let a = spawn(&mut w, l, 0, shooter, 0.0, 0.0, 0.0).unwrap();
    let v = spawn(&mut w, l, 1, victim, 0.0, far, PI).unwrap();
    quiet(&mut w, v);
    w.apply_commands(0, &[attack(a, v)]);
    let (mut killed, mut sniped) = (0, false);
    for _ in 0..s * SIM_TICK_HZ {
        let Some(sq) = w.squads.get_mut(&v) else { break };
        sq.models = sq.max_models;
        let hp = sq.hp_per_model;
        sq.model_hps = vec![hp; sq.max_models as usize];
        sq.suppression = 0.0;
        let was = sq.models;
        w.step();
        killed += w.squads.get(&v).map_or(was, |sq| was - sq.models.min(was));
        sniped |= shot_of(&w, a, false).is_some_and(|x| x.is_sniper);
    }
    (killed, sniped)
}

#[test]
fn pathfinders_never_kill_a_healthy_man_with_one_shot() {
    let Some(l) = live() else { return };
    for (recon, victim) in [
        ("pathfinder_squad_mp", "grenadier_squad_mp"),
        ("jaeger_light_infantry_recon_squad_mp", "conscript_squad_mp"),
    ] {
        let Some(bp) = l.try_blueprint(recon) else { panic!("{recon}") };
        assert_eq!(bp.role, SquadRole::Sniper, "{recon} sits in the sniper's place");
        assert_eq!(one_shots(&l, recon, victim, 25.0, 40), (0, false), "{recon}");
    }
}

#[test]
fn pathfinders_finish_a_man_below_their_health_threshold() {
    let Some(l) = live() else { return };
    let mut w = field(&l, Faction::UsForces);
    let v = spawn(&mut w, &l, 1, "grenadier_squad_mp", 0.0, 25.0, PI).unwrap();
    let sq = w.squads.get_mut(&v).unwrap();
    let full = sq.hp_per_model;
    sq.model_hps[0] = full * 0.39;
    sq.model_hps[1] = full * 0.41;
    let sq = &w.squads[&v];
    assert!(snipe_kills(sq, 0, 0.4), "39% of his health");
    assert!(!snipe_kills(sq, 1, 0.4), "41%");
    assert!(!snipe_kills(sq, 2, 0.4), "unhurt");
    assert!(snipe_kills(sq, 2, 1.0), "a sniper asks for no threshold");
}

#[test]
fn a_sniper_kills_a_sniper_with_one_hit() {
    let Some(l) = live() else { return };
    for (a, b) in [
        ("sniper_team_mp", "sniper_squad_mp"),
        ("sniper_squad_mp", "sniper_team_mp"),
        ("sniper_squad_mp", "conscript_squad_mp"),
    ] {
        if l.try_blueprint(a).is_none() || l.try_blueprint(b).is_none() {
            panic!("{a} {b}");
        }
        let (killed, sniped) = one_shots(&l, a, b, 25.0, 30);
        assert!(killed >= 1 && sniped, "{a} against {b}: {killed}");
    }
}

// ---- PT-07: the Oberkommando West -----------------------------------------------------------

#[test]
fn okw_engineers_raise_no_headquarters_and_the_mg34_waits_for_one() {
    assert!(!engineers_build_base_structures(Faction::Okw));
    assert!(engineers_build_base_structures(Faction::Wehrmacht));
    let Some(l) = live() else { return };
    for hq in SWS_HEADQUARTERS {
        let mut w = field(&l, Faction::Okw);
        assert!(!w.role_unlocked(0, SquadRole::MachineGun));
        let n = w.squads.len();
        w.apply_commands(0, &[SimCommand::ProduceRetail { sbps: "mg34_heavy_machine_gun_squad_mp".into() }]);
        secs(&mut w, 40.0);
        assert_eq!(w.squads.len(), n, "no MG34 from the first second");
        raise(&mut w, hq, 20.0, 20.0);
        assert!(w.role_unlocked(0, SquadRole::MachineGun), "{hq:?}");
    }
}

#[test]
fn only_one_supply_truck_at_a_time() {
    let Some(l) = live() else { return };
    let mut w = field(&l, Faction::Okw);
    let call = || SimCommand::ProduceRetail { sbps: SWS_TRUCK_SBPS.into() };
    assert!(w.sws_truck_available(0));
    w.apply_commands(0, &[call()]);
    assert!(!w.sws_truck_available(0));
    w.apply_commands(0, &[call()]);
    secs(&mut w, 40.0);
    assert_eq!(w.squads.values().filter(|s| s.is_sws_truck()).count(), 1);
    for (i, hq) in SWS_HEADQUARTERS.into_iter().enumerate() {
        raise(&mut w, hq, 20.0 * i as f32, 30.0);
    }
    w.squads.retain(|_, s| !s.is_sws_truck());
    assert!(!w.sws_truck_available(0), "nothing left to set up");
}

#[test]
fn sturm_pioneers_build_a_flak_emplacement_that_is_one() {
    let Some(l) = live() else { return };
    let mut w = field(&l, Faction::Okw);
    w.players[0].command_points = 20;
    let ebp = "flak_emplacement";
    let commander = crate::protocol::RETAIL_COMMANDERS
        .iter()
        .find(|c| {
            c.faction == Faction::Okw
                && c.doctrine().iter().any(|d| d.rgd_path.contains("heavy_fortifications"))
        })
        .expect("a commander with heavy fortifications");
    for d in commander.doctrine() {
        w.players[0].doctrine_unlocks.insert(d.rgd_path.to_string());
    }
    w.players[0].active_retail_commander = Some(commander.server_id);
    let pio = spawn(&mut w, &l, 0, "assault_pioneer_squad_mp", 0.0, 0.0, 0.0).unwrap();
    let cmd = SimCommand::BuildRetailConstruction {
        squad_id: pio,
        ebp: ebp.into(),
        x: 0.0,
        z: 6.0,
        yaw: 0.0,
    };
    w.apply_commands(0, &[cmd]);
    let id = w.field_defenses.last().expect("laid out").id;
    assert!(w.is_flak_emplacement(id));
    assert_eq!(w.retail_construction(id).unwrap().ebp, ebp);
    let mg = w.field_defenses.last().unwrap();
    assert_eq!(mg.max_hp, 470.0);
}

// ---- PT-08 and PT-19: what a gun shoots at --------------------------------------------------

/// What a Panzer IV of player 0 fires at with `foes` (stem, x, z) in front of it.
fn panzer_iv_shoots(l: &Live, foes: &[(&str, f32, f32)], order: Option<usize>) -> Option<usize> {
    let mut w = field(l, Faction::Wehrmacht);
    let p4 = spawn(&mut w, l, 0, "panzer_iv_squad_mp", 0.0, 0.0, 0.0).unwrap();
    let ids: Vec<SquadId> = foes
        .iter()
        .map(|&(stem, x, z)| {
            let id = spawn(&mut w, l, 1, stem, x, z, PI).unwrap();
            quiet(&mut w, id);
            id
        })
        .collect();
    if let Some(i) = order {
        w.apply_commands(0, &[attack(p4, ids[i])]);
    }
    for _ in 0..12 * SIM_TICK_HZ {
        w.step();
        if let Some(s) = shot_of(&w, p4, true) {
            let off = |i: &usize| dist_sq(foes[*i].1, foes[*i].2, s.to.0, s.to.1);
            return (0..foes.len()).min_by(|a, b| off(a).total_cmp(&off(b)));
        }
    }
    None
}

#[test]
fn a_panzer_iv_fires_at_a_t_34_by_itself() {
    let Some(l) = live() else { return };
    let (tank, men) = ("t_34_76_squad_mp", "conscript_squad_mp");
    assert_eq!(panzer_iv_shoots(&l, &[(tank, 0.0, 30.0)], None), Some(0));
    // With men nearer to it: "Prioritize Vehicles" is off.
    assert_eq!(panzer_iv_shoots(&l, &[(men, 6.0, 15.0), (tank, -4.0, 32.0)], None), Some(1));
    assert_eq!(panzer_iv_shoots(&l, &[(men, 6.0, 15.0)], None), Some(0));
}

#[test]
fn a_panzer_iv_fires_at_what_it_is_told_to() {
    let Some(l) = live() else { return };
    let (tank, men) = ("t_34_76_squad_mp", "conscript_squad_mp");
    let foes = [(men, 6.0, 15.0), (tank, -4.0, 32.0)];
    assert_eq!(panzer_iv_shoots(&l, &foes, Some(1)), Some(1));
    assert_eq!(panzer_iv_shoots(&l, &foes, Some(0)), Some(0));
}

#[test]
fn a_squad_stays_on_the_target_it_has() {
    let Some(l) = live() else { return };
    let mut w = field(&l, Faction::Wehrmacht);
    let gren = spawn(&mut w, &l, 0, "grenadier_squad_mp", 0.0, 0.0, 0.0).unwrap();
    let foes: Vec<SquadId> = [-6.0, 6.0]
        .map(|x| spawn(&mut w, &l, 1, "conscript_squad_mp", x, 20.0, PI).unwrap())
        .to_vec();
    for &id in &foes {
        quiet(&mut w, id);
    }
    secs(&mut w, 2.0);
    let first = w.auto_target_of(gren).expect("it shoots at one of them");
    let other = foes.iter().copied().find(|&id| id != first).unwrap();
    // The two take turns being a little nearer.
    for i in 0..10 {
        for (id, z) in [(first, 20.0), (other, if i % 2 == 0 { 18.0 } else { 21.0 })] {
            let sq = w.squads.get_mut(&id).unwrap();
            sq.z = z;
            sq.model_hps.fill(sq.hp_per_model);
            sq.suppression = 0.0;
        }
        secs(&mut w, 0.5);
        assert_eq!(w.auto_target_of(gren), Some(first), "round {i}");
    }
    // One that comes right up to it is another matter.
    w.squads.get_mut(&other).unwrap().z = 5.0;
    secs(&mut w, 1.0);
    assert_eq!(w.auto_target_of(gren), Some(other));
}

// ---- PT-09: Forward Retreat -----------------------------------------------------------------

#[test]
fn a_forward_retreat_point_reinforces_and_switches_off_again() {
    let Some(l) = live() else { return };
    let mut w = field(&l, Faction::Okw);
    let at = (0.0, 0.0);
    for p in &mut w.points {
        p.owner_team = Some(0);
    }
    raise(&mut w, BuildingKind::Barracks, at.0, at.1);
    assert!(!w.has_forward_retreat(0) && !w.forward_retreat_enabled(0));
    w.players[0].building_techs.insert(BuildingTech::OkwRetreatPoint);
    secs(&mut w, 0.5);
    assert!(w.forward_retreat_enabled(0));
    let volks = spawn(&mut w, &l, 0, "volksgrenadier_squad_mp", 12.0, 0.0, 0.0).unwrap();
    let near = |w: &SimWorld| {
        let to = w.retreat_destination(0, 12.0, 0.0);
        dist_sq(to.0, to.1, at.0, at.1) < 20.0 * 20.0
    };
    for on in [true, false, true, false] {
        w.apply_commands(0, &[SimCommand::SetForwardRetreat { enabled: on }]);
        assert_eq!(w.forward_retreat_enabled(0), on);
        assert_eq!(near(&w), on, "where a squad falls back to");
        assert!(w.can_reinforce_squad_at(volks), "switched {on}: it still reinforces");
        let sq = w.squads.get_mut(&volks).unwrap();
        sq.models -= 1;
        sq.model_hps.pop();
        let had = sq.models;
        w.apply_commands(0, &[SimCommand::Reinforce { squad_id: volks }]);
        secs(&mut w, 15.0);
        assert!(w.squads[&volks].models > had, "switched {on}: a man joined");
        put(&mut w, volks, 12.0, 0.0, 0.0);
    }
}

// ---- PT-11: grenades ------------------------------------------------------------------------

#[test]
fn no_grenade_flies_on_the_tick_of_the_order() {
    let Some(l) = live() else { return };
    let mut w = field(&l, Faction::Soviet);
    w.players[0].unlocked_molotov = true;
    // One facing the target and one with its back to it.
    let mut took = Vec::new();
    for yaw in [FRAC_PI_2, -FRAC_PI_2] {
        w.grenades.clear();
        w.squads.clear();
        let id = spawn(&mut w, &l, 0, "conscript_squad_mp", 0.0, 0.0, yaw).unwrap();
        w.apply_commands(0, &[SimCommand::ThrowGrenade { squad_id: id, x: 12.0, z: 0.0 }]);
        assert!(w.grenades.is_empty(), "nothing flies yet");
        let throw = w.squads[&id].active_throw_windup().expect("he winds up");
        let total = throw.total_secs.expect("and the renderer knows for how long");
        assert!(total > 0.5, "{total}");
        let ticks = (1..80).find(|_| {
            w.step();
            !w.grenades.is_empty()
        });
        let ticks = ticks.expect("it is thrown") as f32;
        assert!((ticks * SIM_DT - total).abs() <= 2.0 * SIM_DT, "{ticks} ticks for {total} s");
        took.push(total);
    }
    assert!(took[1] > took[0] + 0.2, "he turns first: {took:?}");
}

// ---- PT-12: machine guns --------------------------------------------------------------------

#[test]
fn a_machine_gun_packs_up_before_it_moves_or_turns() {
    let Some(l) = live() else { return };
    let guns = [
        (Faction::Wehrmacht, "mg42_heavy_machine_gun_squad_mp"),
        (Faction::Soviet, "m1910_maxim_heavy_machine_gun_squad_mp"),
        (Faction::UsForces, "m2hb_50cal_hmg_squad_mp"),
    ];
    for (army, stem) in guns {
        for part in [0.5, 1.0] {
            for order in 0..2 {
                let mut w = field(&l, army);
                let id = spawn(&mut w, &l, 0, stem, 0.0, 0.0, 0.0).unwrap();
                while w.squads[&id].setup_progress < part {
                    w.step();
                }
                let cmd = match order {
                    0 => go(id, 0.0, -30.0),
                    _ => SimCommand::Move { squad_id: id, x: 0.0, z: 0.0, facing: Some(PI) },
                };
                w.apply_commands(0, &[cmd]);
                let was = &w.squads[&id];
                let (x, z, yaw) = (was.x, was.z, was.facing_yaw);
                let held = (0..80)
                    .take_while(|_| {
                        w.step();
                        let s = &w.squads[&id];
                        dist_sq(s.x, s.z, x, z) < 1e-4 && wrap_angle(s.facing_yaw - yaw).abs() < 1e-3
                    })
                    .count() as f32
                    * SIM_DT;
                let least = part * crate::combat::team_weapon_crews::MIN_HMG_TEARDOWN_SECS - 2.0 * SIM_DT;
                assert!(held >= least, "{stem}, {part} up, order {order}: {held} s");
                assert!(held < 6.0, "{stem} gets going");
                assert!(w.squads[&id].setup_progress < 1.0);
            }
        }
    }
}

// ---- PT-14: the upgrade queue ---------------------------------------------------------------

/// Panzergrenadiers whose commander sells camouflage and G43s.
fn camo_grenadiers(l: &Live) -> (SimWorld, SquadId) {
    let mut w = field(l, Faction::Wehrmacht);
    for row in crate::doctrine_table::RETAIL_DOCTRINE_ABILITIES {
        if row.rgd_path.contains("ambush_camouflage") || row.rgd_path.contains("light_infantry") {
            w.players[0].doctrine_unlocks.insert(row.rgd_path.to_string());
        }
    }
    let id = spawn(&mut w, l, 0, "panzer_grenadier_squad_mp", 0.0, 0.0, 0.0).unwrap();
    (w, id)
}

const CAMO: SquadUpgrade = SquadUpgrade::AmbushCamo;
const G43S: CommanderSquadUpgrade = CommanderSquadUpgrade::JaegerG43;

fn buy_both(w: &mut SimWorld, id: SquadId) -> f32 {
    let mun = w.players[0].resources.munitions;
    w.apply_commands(
        0,
        &[
            SimCommand::UpgradeSquad { squad_id: id, upgrade: CAMO },
            SimCommand::UpgradeSquadCommander { squad_id: id, upgrade: G43S },
        ],
    );
    mun - w.players[0].resources.munitions
}

#[test]
fn a_squad_fits_one_upgrade_at_a_time_in_the_order_bought() {
    let Some(l) = live() else { return };
    let (mut w, id) = camo_grenadiers(&l);
    assert!(buy_both(&mut w, id) >= 60.0, "both are paid for");
    let queue = w.squad_upgrade_queue(id);
    assert_eq!(queue.len(), 2);
    assert_eq!((queue[0].package, queue[0].fitting), (Some(CAMO), true));
    assert_eq!((queue[1].commander, queue[1].fitting), (Some(G43S), false));
    let mut done = [None; 2];
    for t in 0..80 * SIM_TICK_HZ {
        let sq = &w.squads[&id];
        let busy = [sq.pending_upgrade.is_some(), sq.pending_commander_upgrade.is_some()];
        assert!(busy != [true, true], "never two at once");
        let left = w.squad_upgrade_queue(id);
        w.step();
        if let [first, second] = left.as_slice()
            && let [_, still] = w.squad_upgrade_queue(id).as_slice()
        {
            assert!(first.fitting && still.remaining_secs == second.remaining_secs, "it waits");
        }
        let sq = &w.squads[&id];
        let has = [sq.has_upgrade(CAMO), sq.commander_upgrades.contains(&G43S)];
        for (d, h) in done.iter_mut().zip(has) {
            if h && d.is_none() {
                *d = Some(t as f32 * SIM_DT);
            }
        }
    }
    let [Some(camo), Some(g43)] = done else { panic!("{done:?}") };
    assert!((camo - 30.0).abs() < 1.0 && (g43 - camo - 30.0).abs() < 1.0, "{camo} {g43}");
    assert!(w.squad_upgrade_queue(id).is_empty());
}

#[test]
fn a_queued_upgrade_can_be_cancelled_for_its_price() {
    let Some(l) = live() else { return };
    for (index, kept) in [(1, true), (0, false)] {
        let (mut w, id) = camo_grenadiers(&l);
        let mun = w.players[0].resources.munitions;
        let paid = buy_both(&mut w, id);
        w.apply_commands(0, &[SimCommand::CancelQueuedSquadUpgrade { squad_id: id, index }]);
        let back = w.players[0].resources.munitions - (mun - paid);
        assert!((back - if kept { paid - 20.0 } else { 20.0 }).abs() < 0.01, "{back} of {paid}");
        secs(&mut w, 32.0);
        let sq = &w.squads[&id];
        assert_eq!(sq.has_upgrade(CAMO), kept);
        assert_eq!(sq.commander_upgrades.contains(&G43S), !kept);
    }
}

#[test]
fn a_second_order_for_the_same_upgrade_is_refused() {
    let Some(l) = live() else { return };
    let (mut w, id) = camo_grenadiers(&l);
    let paid = buy_both(&mut w, id);
    assert_eq!(buy_both(&mut w, id), 0.0, "both were bought for {paid} already");
    assert_eq!(w.squad_upgrade_queue(id).len(), 2);
}

/// Whatever a vehicle can fit, it can be given in one go.
#[test]
fn a_half_track_queues_its_upgrades() {
    let Some(l) = live() else { return };
    let mut queued = 0;
    for (army, stem) in [
        (Faction::Wehrmacht, "sdkfz_251_halftrack_squad_mp"),
        (Faction::Wehrmacht, "mechanized_250_halftrack_mp"),
        (Faction::Wehrmacht, "panzer_iv_command_squad_mp"),
        (Faction::Okw, "sdkfz_251_17_flak_halftrack_squad_mp"),
        (Faction::Soviet, "m5_halftrack_squad_mp"),
        (Faction::British, "universal_carrier_squad_mp"),
    ] {
        let mut w = field(&l, army);
        let Some(id) = spawn(&mut w, &l, 0, stem, 0.0, 0.0, 0.0) else { continue };
        let offered: Vec<String> = w
            .squad_retail_upgrades(id)
            .into_iter()
            .filter(|u| !u.installed && u.locked_reason.is_none())
            .map(|u| u.spec.stem.to_string())
            .collect();
        for upgrade_stem in offered {
            w.apply_commands(0, &[SimCommand::PurchaseSquadKitUpgrade { squad_id: id, upgrade_stem }]);
        }
        let n = w.squad_upgrade_queue(id).len();
        queued = queued.max(n);
        assert!(w.squad_upgrade_queue(id).iter().skip(1).all(|u| !u.fitting), "{stem}");
    }
    assert!(queued >= 1);
}

// ---- PT-15: retreat -------------------------------------------------------------------------

#[test]
fn a_pinned_squad_that_retreats_gets_up_at_once() {
    let Some(l) = live() else { return };
    let mut w = field(&l, Faction::Wehrmacht);
    let id = spawn(&mut w, &l, 0, "grenadier_squad_mp", 0.0, 0.0, 0.0).unwrap();
    let sq = w.squads.get_mut(&id).unwrap();
    sq.suppression = 1.0;
    secs(&mut w, 0.25);
    assert!(w.squads[&id].is_pinned());
    w.apply_commands(0, &[SimCommand::Retreat { squad_id: id }]);
    let sq = &w.squads[&id];
    assert!(sq.retreating && !sq.is_pinned() && !sq.is_suppressed());
    assert_eq!(sq.suppression_status, SuppressionStatus::Normal);
    let from = (sq.x, sq.z);
    secs(&mut w, 2.0);
    let sq = &w.squads[&id];
    assert!(dist_sq(sq.x, sq.z, from.0, from.1) > 7.0 * 7.0, "it runs");
}

// ---- PT-16: smoke ---------------------------------------------------------------------------

#[test]
fn smoke_blinds_and_does_not_slow() {
    let Some(l) = live() else { return };
    let walk = |smoke: bool| {
        let mut w = field(&l, Faction::Wehrmacht);
        let id = spawn(&mut w, &l, 0, "grenadier_squad_mp", 0.0, 0.0, 0.0).unwrap();
        if smoke {
            w.smoke_clouds.push(SmokeCloud { id: 900, x: 0.0, z: 12.0, radius: 20.0, remaining_secs: 60.0 });
        }
        w.apply_commands(0, &[go(id, 0.0, 60.0)]);
        secs(&mut w, 6.0);
        assert_eq!(w.point_in_smoke(0.0, 10.0), smoke);
        assert_eq!(w.line_blocked_by_smoke(0.0, -20.0, 0.0, 40.0), smoke);
        w.squads[&id].z
    };
    assert_eq!(walk(true), walk(false));
}

// ---- PT-17: the Flak Half-track -------------------------------------------------------------

#[test]
fn the_flak_half_track_fires_bursts_that_land_shell_by_shell() {
    let Some(l) = live() else { return };
    let mut w = field(&l, Faction::Okw);
    let flak = spawn(&mut w, &l, 0, "sdkfz_251_17_flak_halftrack_squad_mp", 0.0, 0.0, 0.0).unwrap();
    let foe = spawn(&mut w, &l, 1, "conscript_squad_mp", 0.0, 25.0, PI).unwrap();
    quiet(&mut w, foe);
    let (mut rounds, mut ticks_firing, mut ticks_hurting) = (0, 0, 0);
    let mut hp = w.squads[&foe].total_hp();
    for _ in 0..20 * SIM_TICK_HZ {
        w.step();
        let now: u32 = w.last_burst_rounds.iter().filter(|r| r.squad_id == flak).map(|r| r.rounds).sum();
        rounds += now;
        ticks_firing += u32::from(now > 0);
        let Some(sq) = w.squads.get(&foe) else { break };
        ticks_hurting += u32::from(sq.total_hp() < hp - 0.01);
        hp = sq.total_hp();
        if ticks_firing >= 12 {
            break;
        }
    }
    assert!(rounds >= 8, "{rounds} rounds");
    assert!(ticks_firing >= 4, "over {ticks_firing} ticks");
    assert!(ticks_hurting >= 2, "they hurt on {ticks_hurting} ticks");
}

// ---- PT-18: Molotovs ------------------------------------------------------------------------

#[test]
fn a_molotov_burns_and_never_wipes_a_squad_as_it_lands() {
    let Some(l) = live() else { return };
    let mut w = field(&l, Faction::Soviet);
    w.players[0].unlocked_molotov = true;
    let con = spawn(&mut w, &l, 0, "conscript_squad_mp", 0.0, 0.0, 0.0).unwrap();
    let foe = spawn(&mut w, &l, 1, "grenadier_squad_mp", 0.0, 12.0, PI).unwrap();
    for id in [con, foe] {
        quiet(&mut w, id);
    }
    let (men, hp) = (w.squads[&foe].models, w.squads[&foe].total_hp());
    w.apply_commands(0, &[SimCommand::ThrowGrenade { squad_id: con, x: 0.0, z: 12.0 }]);
    let lit = (0..60).any(|_| {
        w.step();
        !w.fire_zones.is_empty()
    });
    assert!(lit, "it burns");
    let sq = &w.squads[&foe];
    assert_eq!(sq.models, men, "nobody dies of the splash");
    let splash = hp - sq.total_hp();
    assert!(splash <= men as f32 * (MOLOTOV_IMPACT_DAMAGE + 2.0), "{splash}");
    secs(&mut w, 3.0);
    let burnt = w.squads.get(&foe).map_or(0.0, Squad::total_hp);
    assert!(burnt < hp - splash - 20.0, "the fire does the rest: {burnt}");
    assert!(!w.fire_zones.is_empty(), "and goes on");
}

// ---- PT-21: the Raketenwerfer ---------------------------------------------------------------

#[test]
fn a_raketenwerfer_fires_only_when_it_has_been_set_up() {
    let Some(l) = live() else { return };
    let mut w = field(&l, Faction::Okw);
    let stem = "raketenwerfer43_88mm_puppchen_antitank_gun_squad_mp";
    let gun = spawn(&mut w, &l, 0, stem, 0.0, -10.0, 0.0).unwrap();
    let tank = spawn(&mut w, &l, 1, "t_34_76_squad_mp", 0.0, 32.0, PI).unwrap();
    quiet(&mut w, tank);
    w.apply_commands(0, &[go(gun, 0.0, 6.0)]);
    let (mut stopped, mut fired) = (None, None);
    for t in 0..40 * SIM_TICK_HZ {
        let from = (w.squads[&gun].x, w.squads[&gun].z);
        w.step();
        let sq = &w.squads[&gun];
        let rolls = dist_sq(sq.x, sq.z, from.0, from.1) > 1e-6 || sq.target_pos.is_some();
        if sq.target_pos.is_none() && stopped.is_none() {
            stopped = Some(t);
        }
        if shot_of(&w, gun, false).is_some() {
            assert!(!rolls && sq.setup_progress >= 1.0, "it fires on the move");
            fired = Some(t);
            break;
        }
    }
    let (Some(stopped), Some(fired)) = (stopped, fired) else { panic!("{stopped:?} {fired:?}") };
    let wait = (fired - stopped) as f32 * SIM_DT;
    assert!(wait >= 1.0, "{wait} s after it came to a stop");
}

// ---- PT-22: tanks that spin -----------------------------------------------------------------

/// How far (rad) a T-34 turns in all on its way to `(x, z)` with its route starting `off`
/// beside it.
fn turned(l: &Live, off: (f32, f32), (x, z): (f32, f32)) -> (f32, f32) {
    let mut w = field(l, Faction::Soviet);
    let id = spawn(&mut w, l, 0, "t_34_76_squad_mp", 0.0, 0.0, 0.0).unwrap();
    w.apply_commands(0, &[go(id, x, z)]);
    let sq = w.squads.get_mut(&id).unwrap();
    sq.waypoints.insert(0, off);
    sq.target_pos = Some(off);
    let (mut sum, mut was) = (0.0, sq.facing_yaw);
    for _ in 0..20 * SIM_TICK_HZ {
        w.step();
        let yaw = w.squads[&id].facing_yaw;
        sum += wrap_angle(yaw - was).abs();
        was = yaw;
    }
    let sq = &w.squads[&id];
    (sum, dist_sq(sq.x, sq.z, x, z).sqrt())
}

#[test]
fn a_t_34_does_not_turn_round_for_a_point_under_its_tracks() {
    let Some(l) = live() else { return };
    // Its way without one: what the terrain and the arrival cost.
    let (clear, _) = turned(&l, (0.0, 2.0), (0.0, 40.0));
    for off in [(0.03, -0.02), (-0.3, -0.4), (0.0, -0.6), (0.5, 0.0)] {
        let (turn, left) = turned(&l, off, (0.0, 40.0));
        assert!(turn < clear + 0.3, "{off:?}: it turned {turn:.1} rad, not {clear:.1}");
        assert!(left < 2.0, "{off:?}: {left:.1} m short");
    }
}

#[test]
fn a_tracked_hull_holds_the_way_round_it_began() {
    let Some(l) = live() else { return };
    let mut w = field(&l, Faction::Soviet);
    let id = spawn(&mut w, &l, 0, "t_34_76_squad_mp", 0.0, 0.0, 0.0).unwrap();
    let sq = w.squads.get_mut(&id).unwrap();
    let first = crate::vehicles::vehicle_facing::held_pivot(sq, 3.1);
    let second = crate::vehicles::vehicle_facing::held_pivot(sq, -3.1);
    assert!(first > 0.0 && second > 0.0, "{first} {second}");
    let back = crate::vehicles::vehicle_facing::held_pivot(sq, -1.0);
    assert_eq!(back, -1.0, "a goal that is really on the other side");
}

// ---- PT-23: S-mines -------------------------------------------------------------------------

#[test]
fn an_s_minefield_is_a_strip_of_mines_with_signs_round_it() {
    let Some(l) = live() else { return };
    let mut w = field(&l, Faction::Wehrmacht);
    let pio = spawn(&mut w, &l, 0, "pioneer_squad_mp", 0.0, 0.0, 0.0).unwrap();
    let cmd = SimCommand::BuildFieldDefense {
        squad_id: pio,
        kind: FieldDefenseKind::SMineField,
        x: 0.0,
        z: 3.0,
        yaw: 0.4,
    };
    w.apply_commands(0, &[cmd]);
    let id = w.field_defenses.last().unwrap().id;
    let plan = w.minefield_layout(id).expect("a field");
    assert_eq!(plan.squares.len(), usize::from(SMINE_FIELD_SQUARES));
    assert!(plan.signs.is_empty() && !plan.complete, "nothing is laid yet");
    secs(&mut w, 60.0);
    let field = w.minefield_layout(id).unwrap();
    assert!(field.complete && field.squares.iter().all(|s| s.laid && s.armed));
    assert_eq!(field.signs.len(), 4);
    let mines: Vec<(f32, f32)> = field.squares.iter().flat_map(|s| s.mines.clone()).collect();
    assert_eq!(mines.len(), usize::from(SMINE_FIELD_SQUARES * SMINE_MINES_PER_SQUARE));
    let spots: BTreeSet<(i32, i32)> =
        mines.iter().map(|m| ((m.0 * 10.0) as i32, (m.1 * 10.0) as i32)).collect();
    assert_eq!(spots.len(), mines.len(), "each lies in its own place");
    for a in &mines {
        let next = mines.iter().filter(|b| *b != a).map(|b| dist_sq(a.0, a.1, b.0, b.1).sqrt());
        let next = next.fold(f32::MAX, f32::min);
        assert!((next - 3.5).abs() < 0.05, "a grid: {next}");
    }
    // Our side sees it, the enemy does not.
    assert_eq!(w.minefields_known_to(0).len(), 1);
    assert!(w.minefields_known_to(1).is_empty());
    // One man, one mine.
    let foe = spawn(&mut w, &l, 1, "conscript_squad_mp", mines[0].0, mines[0].1, 0.0).unwrap();
    quiet(&mut w, foe);
    w.step();
    let left: usize = w.minefield_layout(id).map_or(0, |f| f.squares.iter().map(|s| s.mines.len()).sum());
    assert!(left < mines.len(), "{left}");
    let counted: u32 = w
        .field_defenses
        .iter()
        .filter(|d| d.id == id)
        .flat_map(|d| d.square_mines.iter().map(|&m| u32::from(m)))
        .sum();
    assert_eq!(left as u32, counted, "what is drawn is what is there");
}

// ---- PT-24: the Stuka strafe ----------------------------------------------------------------

#[test]
fn guns_and_rockets_open_up_on_the_run_in() {
    let specs = crate::commanders::directional_air_strikes::DIRECTIONAL_AIR_STRIKES;
    let mut strafes = 0;
    for s in specs {
        let first = s.first_impact_secs();
        if s.drops_bombs() {
            assert!(first > s.delay_secs, "{}: bombs fall over the target", s.ability);
        } else {
            strafes += 1;
            assert_eq!(first, s.delay_secs, "{}", s.ability);
            assert!(first <= 6.0, "{}: {first} s", s.ability);
        }
    }
    assert!(strafes >= 4);
}

// ---- PT-28: small arms, armour and crushing -------------------------------------------------

#[test]
fn jaeger_light_infantry_show_their_gewehr_43() {
    let Some(l) = live() else { return };
    let mut w = field(&l, Faction::Okw);
    raise(&mut w, BuildingKind::SupportDepot, 30.0, 0.0);
    for p in &mut w.points {
        p.owner_team = Some(0);
    }
    secs(&mut w, 0.5);
    let id = spawn(&mut w, &l, 0, "jaeger_light_infantry_recon_squad_mp", 0.0, 0.0, 0.0).unwrap();
    let up = w
        .squad_retail_upgrades(id)
        .into_iter()
        .find(|u| u.spec.stem.contains("g43"))
        .expect("the G43 upgrade is on the card");
    assert_eq!(up.spec.weapon_icon(), Some("Icons_weapons_weapon_gewehr43"));
    let upgrade_stem = up.spec.stem.to_string();
    w.apply_commands(0, &[SimCommand::PurchaseSquadKitUpgrade { squad_id: id, upgrade_stem }]);
    secs(&mut w, 60.0);
    assert!(w.squads[&id].carries_gewehr_43());
}

#[test]
fn submachine_guns_do_nothing_to_a_medium_tank() {
    let Some(l) = live() else { return };
    let ppsh = l.try_blueprint("shock_troops_mp").expect("Shock Troops").weapon.clone();
    let dps = |armor: f32| crate::combat::weapon_cycle::fielded_dps_against(&ppsh, 10.0, 1.0, armor);
    assert_eq!(dps(180.0), 0.0);
    assert!(dps(1.0) > 1.0);
}

#[test]
fn medium_and_heavy_tanks_run_over_gun_crews_alike() {
    let Some(l) = live() else { return };
    for (stem, crushes) in [
        ("t_34_76_squad_mp", true),
        ("is-2_mp", true),
        ("m10_tank_destroyer_squad_mp", true),
        ("t-70m_mp", false),
    ] {
        let army = crate::abilities::execution_audit_tests::army_of(&l.db, stem);
        let mut w = field(&l, army);
        let Some(tank) = spawn(&mut w, &l, 0, stem, 0.0, -20.0, 0.0) else { panic!("{stem}") };
        assert_eq!(w.squads[&tank].can_crush_infantry(), crushes, "{stem}");
        if !crushes {
            continue;
        }
        quiet(&mut w, tank);
        let gun = spawn(&mut w, &l, 1, "pak40_75mm_at_gun_squad_mp", 0.0, 0.0, 0.0).unwrap();
        quiet(&mut w, gun);
        let men = w.squads[&gun].models;
        w.apply_commands(0, &[go(tank, 0.0, 25.0)]);
        secs(&mut w, 15.0);
        let left = w.squads.get(&gun).map_or(0, |s| s.models);
        assert!(left < men, "{stem} ran over nobody");
    }
}
