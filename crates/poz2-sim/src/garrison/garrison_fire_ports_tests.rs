//! A garrison fires one soldier per window that bears on the target.
use std::collections::BTreeSet;

use crate::garrison::house_breaches::BREACH_NORTH;
use crate::*;

pub(super) const HOUSE: u32 = 9300;
pub(super) const HOUSE_Z: f32 = -60.0;
/// The house looks at its enemy across this much open ground (m).
pub(super) const GAP_M: f32 = 18.0;

pub(super) fn world() -> SimWorld {
    SimWorld::from_map_with_setup(
        gameplay_tests::test_map(false),
        ArmyStatsDb::defaults(),
        &MatchSetup { seed: 31, players: vec![(0, Faction::Soviet), (1, Faction::Wehrmacht)] },
    )
}

/// A 12 x 6 m house whose only openings are `north` windows in its north wall.
pub(super) fn hut(w: &mut SimWorld, north: usize) {
    let slot = |x: f32, z: f32, out| GarrisonSlotMarker { pos: [x, 0.25, z], out };
    let mut window_markers: Vec<_> = (0..north)
        .map(|i| slot((i as f32 + 0.5) / north as f32 * 10.0 - 5.0, 3.0, (0.0, 1.0)))
        .collect();
    if window_markers.is_empty() {
        // A house needs one opening, or it is given procedural windows all round.
        window_markers.push(slot(0.0, -3.0, (0.0, -1.0)));
    }
    w.world_buildings.push(WorldBuilding {
        id: HOUSE,
        entity_id: HOUSE,
        x: 0.0,
        z: HOUSE_Z,
        radius: 7.0,
        hp: 1e7,
        max_hp: 1e7,
        num_slots: 6,
        num_squad_slots: 1,
        half_w: 6.0,
        half_d: 3.0,
        window_markers,
        ..Default::default()
    });
}

pub(super) fn put(w: &mut SimWorld, id: SquadId, x: f32, z: f32) {
    gameplay_tests::place(w, id, x, z);
    w.squads.get_mut(&id).unwrap().order = OrderKind::None;
}

/// A squad of player 0 that stands in the house, or on open ground where the house would be.
fn shooter(w: &mut SimWorld, role: SquadRole) -> SquadId {
    let id = w.spawn_squad(0, role).unwrap();
    put(w, id, 0.0, HOUSE_Z);
    if !w.world_buildings.is_empty() {
        w.apply_commands(0, &[SimCommand::Garrison { squad_id: id, building_id: HOUSE }]);
        assert_eq!(w.squads[&id].garrisoned_in, Some(HOUSE));
    }
    id
}

/// An enemy squad that cannot die and never shoots.
pub(super) fn dummy(w: &mut SimWorld, role: SquadRole, x: f32, z: f32) -> SquadId {
    let id = w.spawn_squad(1, role).unwrap();
    put(w, id, x, z);
    let sq = w.squads.get_mut(&id).unwrap();
    sq.hold_fire = true;
    sq.hp_per_model = 1e7;
    sq.model_hps.fill(1e7);
    sq.current_model_hp = 1e7;
    id
}

fn six_conscripts(w: &mut SimWorld) -> SquadId {
    let id = shooter(w, SquadRole::LineInfantry);
    assert_eq!(w.squads[&id].models, 6);
    id
}

#[derive(Default)]
struct Fire {
    /// Bursts opened by the squad weapon and by slot weapons.
    primary: usize,
    slot: usize,
    /// The soldiers who fired.
    men: BTreeSet<u32>,
    /// Damage the target took.
    damage: f32,
    /// Most soldiers who opened fire in one tick.
    at_once: usize,
}

/// `secs` of `id` shooting at `target`, both held where they are.
fn fire(w: &mut SimWorld, id: SquadId, target: SquadId, secs: u32) -> Fire {
    let mut out = Fire::default();
    let hp = |w: &SimWorld| w.squads[&target].model_hps.iter().map(|h| 1e7 - f64::from(*h)).sum::<f64>();
    let at = (w.squads[&target].x, w.squads[&target].z);
    let before = hp(w);
    for _ in 0..secs * SIM_TICK_HZ {
        put(w, target, at.0, at.1);
        w.squads.get_mut(&target).unwrap().suppression = 0.0;
        w.step();
        let follow: BTreeSet<usize> =
            w.last_burst_rounds.iter().filter(|b| b.follow_up).map(|b| b.shot_index).collect();
        let opened: Vec<_> = w
            .last_shot_shooters
            .iter()
            .filter(|s| s.squad_id == id && !follow.contains(&s.shot_index))
            .collect();
        out.at_once = out.at_once.max(opened.len());
        for s in opened {
            out.men.insert(s.model_index);
            if s.slot.is_some() { out.slot += 1 } else { out.primary += 1 }
        }
    }
    out.damage = (hp(w) - before) as f32;
    out
}

/// Six Conscripts behind `north` windows (`None`: on open ground) for a minute.
fn conscript_fire(north: Option<usize>) -> Fire {
    let mut w = world();
    if let Some(n) = north {
        hut(&mut w, n);
    }
    let con = six_conscripts(&mut w);
    let foe = dummy(&mut w, SquadRole::LineInfantry, 0.0, HOUSE_Z + GAP_M);
    fire(&mut w, con, foe, 60)
}

#[test]
fn one_rifle_fires_per_facing_window() {
    let open = conscript_fire(None);
    assert_eq!(open.men.len(), 6);
    assert!(open.damage > 0.0);
    for (windows, men) in [(1, 1), (2, 2), (3, 3), (6, 6), (8, 6)] {
        let housed = conscript_fire(Some(windows));
        let share = men as f32 / 6.0;
        assert_eq!(housed.men.len(), men, "{windows} windows");
        assert!(housed.at_once <= men, "{windows} windows: {} at once", housed.at_once);
        let volume = housed.primary as f32 / open.primary as f32;
        assert!((volume - share).abs() < 0.2 * share, "{windows} windows: {volume:.2} of the shots");
        let damage = housed.damage / open.damage;
        assert!((damage - share).abs() < 0.4 * share, "{windows} windows: {damage:.2} of the damage");
    }
}

#[test]
fn nobody_shoots_through_a_blind_wall() {
    let mut w = world();
    hut(&mut w, 0);
    let con = six_conscripts(&mut w);
    let foe = dummy(&mut w, SquadRole::LineInfantry, 0.0, HOUSE_Z + GAP_M);
    let b = &w.world_buildings[0];
    assert!(b.firing_ports(0.0, HOUSE_Z + GAP_M).is_empty());
    assert_eq!(b.windows_facing(0.0, HOUSE_Z + GAP_M).len(), 1, "guns still aim from somewhere");
    let blind = fire(&mut w, con, foe, 20);
    assert_eq!((blind.primary, blind.damage), (0, 0.0));
    // An attack order does not open the wall either.
    w.apply_commands(0, &[SimCommand::AttackSquad { squad_id: con, target_id: foe }]);
    let ordered = fire(&mut w, con, foe, 20);
    assert_eq!((ordered.primary, ordered.damage), (0, 0.0));
    assert_eq!(w.squads[&con].garrisoned_in, Some(HOUSE));
}

/// The nearest enemy stands before the blind wall: the garrison shoots the one it can see.
#[test]
fn a_garrison_picks_a_target_its_windows_bear_on() {
    let mut w = world();
    hut(&mut w, 2);
    let con = six_conscripts(&mut w);
    let behind = dummy(&mut w, SquadRole::LineInfantry, 0.0, HOUSE_Z - 10.0);
    let ahead = dummy(&mut w, SquadRole::LineInfantry, 0.0, HOUSE_Z + GAP_M);
    let shots = fire(&mut w, con, ahead, 20);
    assert_eq!(shots.men.len(), 2);
    assert!(shots.damage > 0.0);
    assert!(w.squads[&behind].model_hps.iter().all(|h| *h == 1e7));
}

#[test]
fn a_breach_opens_a_port_in_a_blind_wall() {
    let mut w = world();
    hut(&mut w, 0);
    let con = six_conscripts(&mut w);
    let foe = dummy(&mut w, SquadRole::LineInfantry, 0.0, HOUSE_Z + GAP_M);
    assert_eq!(fire(&mut w, con, foe, 10).primary, 0);
    w.breach_house_wall(HOUSE, 0.0, HOUSE_Z + 10.0);
    assert_eq!(w.world_buildings[0].breached_faces, BREACH_NORTH);
    let breached = fire(&mut w, con, foe, 20);
    assert_eq!(breached.men.len(), 1, "one soldier in the hole");
    assert!(breached.damage > 0.0);

    // Beside a window the hole is one more place to shoot from.
    let mut w = world();
    hut(&mut w, 1);
    let con = six_conscripts(&mut w);
    let foe = dummy(&mut w, SquadRole::LineInfantry, 0.0, HOUSE_Z + GAP_M);
    w.world_buildings[0].breached_faces = BREACH_NORTH;
    assert_eq!(fire(&mut w, con, foe, 20).men.len(), 2);
}

/// Two DP-28s in a six-man squad: with one window only a gunner fires, with three both
/// gunners and one rifle do.
#[test]
fn slot_weapons_take_the_windows_first() {
    for (windows, gunners, rifles) in [(1, 1, 0), (2, 2, 0), (3, 2, 1), (6, 2, 4)] {
        let mut w = world();
        hut(&mut w, windows);
        let con = six_conscripts(&mut w);
        let sq = w.squads.get_mut(&con).unwrap();
        apply_special_weapon_upgrade(sq, SquadUpgrade::Dp28);
        assert_eq!(sq.slot_weapons[0].carriers, 2);
        let foe = dummy(&mut w, SquadRole::LineInfantry, 0.0, HOUSE_Z + GAP_M);
        let shots = fire(&mut w, con, foe, 30);
        let lmg = shots.men.iter().filter(|m| **m < 2).count();
        assert_eq!((lmg, shots.men.len() - lmg), (gunners, rifles), "{windows} windows");
        assert_eq!(shots.primary == 0, rifles == 0, "{windows} windows");
        assert!(shots.slot > 0);
    }
}

/// A flamethrower has the only window while its target is in reach, and leaves it to the
/// rifles while it is not.
#[test]
fn a_flamethrower_holds_the_window_only_within_its_range() {
    for (gap, flame) in [(10.0, true), (28.0, false)] {
        let mut w = world();
        hut(&mut w, 1);
        let con = six_conscripts(&mut w);
        let sq = w.squads.get_mut(&con).unwrap();
        let weapon = crate::stats::retail_slot_weapon("flamethrower_roks3_mp").unwrap();
        let range = weapon.range_far;
        assert_eq!(gap < range, flame);
        sq.slot_weapons.push(SlotWeapon {
            upgrade: None,
            commander_upgrade: None,
            mag_remaining: weapon.mag_size,
            weapon,
            carriers: 1,
            cooldown_secs: 0.0,
            fixed: false,
            item_slots: 0,
        });
        let foe = dummy(&mut w, SquadRole::LineInfantry, 0.0, HOUSE_Z + gap);
        let ports = |slot| {
            let p = w.garrison_fire_ports(&w.squads[&con], slot).unwrap();
            p.free_toward(0.0, HOUSE_Z + gap, gap * gap, false)
        };
        assert_eq!(ports(Some(0)), 1);
        assert_eq!(ports(None), u32::from(!flame));
        let shots = fire(&mut w, con, foe, 20);
        assert_eq!(shots.primary > 0, !flame, "{gap} m");
        assert!(shots.damage > 0.0, "{gap} m");
    }
}

/// An anti-tank soldier shooting at a tank on one side leaves the other side's window alone.
#[test]
fn an_anti_tank_soldier_takes_the_window_facing_his_tank() {
    let mut w = world();
    hut(&mut w, 1);
    let south = GarrisonSlotMarker { pos: [0.0, 0.25, -3.0], out: (0.0, -1.0) };
    w.world_buildings[0].window_markers.push(south);
    let con = six_conscripts(&mut w);
    apply_special_weapon_upgrade(w.squads.get_mut(&con).unwrap(), SquadUpgrade::Bazooka);
    let (x, z, d2) = (0.0, HOUSE_Z + GAP_M, GAP_M * GAP_M);
    let rifles = |w: &SimWorld| {
        w.garrison_fire_ports(&w.squads[&con], None).unwrap().free_toward(x, z, d2, false)
    };
    dummy(&mut w, SquadRole::LineInfantry, x, z);
    assert_eq!(rifles(&w), 0, "nothing better to shoot at");
    dummy(&mut w, SquadRole::LightTank, 0.0, HOUSE_Z - GAP_M);
    w.step();
    assert_eq!(rifles(&w), 1);
}

#[test]
fn a_garrisoned_machine_gun_needs_one_window() {
    let run = |windows: usize| {
        let mut w = world();
        hut(&mut w, windows);
        let mg = shooter(&mut w, SquadRole::MachineGun);
        assert!(w.garrison_fire_ports(&w.squads[&mg], None).is_none());
        let foe = dummy(&mut w, SquadRole::LineInfantry, 0.0, HOUSE_Z + GAP_M);
        fire(&mut w, mg, foe, 20).damage
    };
    let (one, six) = (run(1), run(6));
    assert!(one > 0.0);
    assert!((one / six - 1.0).abs() < 0.25, "one window {one}, six {six}");
}

/// The soldiers who had no window do not all fire at once when the squad gets more.
#[test]
fn waiting_soldiers_join_out_of_step() {
    let mut w = world();
    hut(&mut w, 1);
    let con = six_conscripts(&mut w);
    let foe = dummy(&mut w, SquadRole::LineInfantry, 0.0, HOUSE_Z + GAP_M);
    assert_eq!(fire(&mut w, con, foe, 20).men.len(), 1);
    let wall = w.world_buildings[0].window_markers[0];
    for x in [-5.0, -3.0, 2.0, 3.0, 5.0] {
        w.world_buildings[0].window_markers.push(GarrisonSlotMarker { pos: [x, 0.25, 3.0], ..wall });
    }
    let opened = fire(&mut w, con, foe, 20);
    assert_eq!(opened.men.len(), 6);
    assert!(opened.at_once < 6, "a volley of {}", opened.at_once);
}
