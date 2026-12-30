use poz2_sim::{FactionTech, SIM_TICK_HZ};

use super::*;
use crate::gui::bunker_card_tests::{commander, world as match_world};

fn us() -> SimWorld {
    let mut w = match_world(Faction::UsForces);
    let start: Vec<SquadId> = w.squads.keys().copied().collect();
    for id in start {
        w.squads.remove(&id);
    }
    w
}

fn research(w: &mut SimWorld) {
    w.players[0].faction_techs.insert(FactionTech::UsfWeaponRacks);
    secs(w, 0.5);
}

fn secs(w: &mut SimWorld, secs: f32) {
    for _ in 0..(secs * SIM_TICK_HZ as f32) as u32 {
        w.step();
    }
}

fn squad(w: &mut SimWorld, role: SquadRole, x: f32, z: f32) -> SquadId {
    let id = w.spawn_squad(0, role).unwrap();
    let sq = w.squads.get_mut(&id).unwrap();
    (sq.x, sq.z, sq.target_pos) = (x, z, None);
    sq.waypoints.clear();
    id
}

fn set(ids: &[SquadId]) -> HashSet<SquadId> {
    ids.iter().copied().collect()
}

#[test]
fn the_rack_holds_what_has_been_unlocked() {
    let mut w = us();
    assert_eq!(usf_rack(&w, 0), None, "empty before Weapon Racks");
    commander(&mut w, "riflemen_30_caliber_lmg");
    w.players[0].command_points = 20;
    secs(&mut w, 2.0);
    assert_eq!(usf_rack(&w, 0).expect("the commander's").guns, [RackGun::M1919]);
    research(&mut w);
    let rack = usf_rack(&w, 0).expect("researched");
    assert_eq!(rack.guns, [RackGun::Bar, RackGun::Bazooka, RackGun::M1919]);
    assert_eq!(rack.guns.iter().map(|g| g.munitions()).collect::<Vec<_>>(), [60.0, 50.0, 70.0]);
    assert_eq!(usf_rack(&w, 1), None, "the Wehrmacht has none");
}

#[test]
fn a_click_on_the_rack_sends_the_squads_that_can_carry_something() {
    let mut w = us();
    research(&mut w);
    let rack = usf_rack(&w, 0).unwrap();
    let rifles = squad(&mut w, SquadRole::LineInfantry, rack.x + 40.0, rack.z);
    let echelon = squad(&mut w, SquadRole::Pioneer, rack.x + 40.0, rack.z + 6.0);
    let gunners = squad(&mut w, SquadRole::MachineGun, rack.x + 40.0, rack.z - 6.0);
    assert!(rack_under(&w, 0, Some((rack.x + 2.0, rack.z)), None));
    assert!(!rack_under(&w, 0, Some((rack.x + 6.0, rack.z)), None) && !rack_under(&w, 1, Some((rack.x, rack.z)), None));
    let top = Vec3::new(rack.x, w.height_at(rack.x, rack.z) + 1.5, rack.z);
    let from = top + Vec3::new(0.0, 30.0, 30.0);
    assert!(rack_under(&w, 0, None, Some((from, top - from))), "its body, not only the ground under it");

    assert_eq!(takers(&w, 0, &set(&[rifles, gunners]), None), Some((RackGun::Bar, vec![rifles])));
    assert_eq!(takers(&w, 0, &set(&[echelon]), None), Some((RackGun::Bazooka, vec![echelon])), "no BAR for them");
    let mut both = vec![rifles, echelon];
    both.sort_unstable();
    assert_eq!(takers(&w, 0, &set(&both), Some(RackGun::Bazooka)), Some((RackGun::Bazooka, both)));
    assert_eq!(takers(&w, 0, &set(&[gunners]), None), None);
    assert_eq!(takers(&w, 0, &set(&[rifles]), Some(RackGun::M1919)), None, "not on this rack");
}

/// The squad walks to the rack, pays there and comes away armed.
#[test]
fn a_squad_walks_over_and_takes_each_weapon() {
    for (gun, price) in [(RackGun::Bar, 60.0), (RackGun::Bazooka, 50.0), (RackGun::M1919, 70.0)] {
        let mut w = us();
        commander(&mut w, "riflemen_30_caliber_lmg");
        w.players[0].command_points = 20;
        research(&mut w);
        secs(&mut w, 2.0);
        let rack = usf_rack(&w, 0).unwrap();
        // Toward the middle of the map, out of reach of the rack.
        let side = if rack.x < 0.0 { 1.0 } else { -1.0 };
        let id = squad(&mut w, SquadRole::LineInfantry, rack.x + side * 45.0, rack.z);
        let armed = |w: &SimWorld| {
            let sq = &w.squads[&id];
            match gun {
                RackGun::Bar => sq.has_upgrade(SquadUpgrade::Bar),
                RackGun::Bazooka => sq.has_upgrade(SquadUpgrade::Bazooka),
                RackGun::M1919 => sq.commander_upgrades.contains(&CommanderSquadUpgrade::RiflemenM1919),
            }
        };
        let mut errands = RackErrands::new();
        let cmds = pickup_commands(&w, 0, gun, &[id], &mut errands);
        assert!(matches!(cmds[..], [SimCommand::Move { .. }]), "{cmds:?}");
        w.apply_commands(0, &cmds);
        let walk = |w: &mut SimWorld, errands: &mut RackErrands| {
            for _ in 0..SIM_TICK_HZ {
                let orders = step_errands(w, 0, errands, 1.0 / SIM_TICK_HZ as f32);
                w.apply_commands(0, &orders);
                w.step();
            }
        };
        walk(&mut w, &mut errands);
        assert!(!armed(&w), "{gun:?}: not from across the base");
        let mut paid = 0.0;
        for _ in 0..40 {
            let had = w.players[0].resources.munitions;
            walk(&mut w, &mut errands);
            paid = f32::max(paid, had - w.players[0].resources.munitions);
            if armed(&w) {
                break;
            }
        }
        let sq = &w.squads[&id];
        assert!(armed(&w), "{gun:?} taken at the rack: at ({}, {}), rack {rack:?}, queue {:?}, {:?}", sq.x, sq.z, sq.order_queue, sq.pending_upgrade);
        assert!((paid - price).abs() < 3.0, "{gun:?} for {paid}");
        let sq = &w.squads[&id];
        assert!(Vec2::new(sq.x - rack.x, sq.z - rack.z).length() < 10.0, "{gun:?}: beside the rack");
    }
}

#[test]
fn a_weapon_there_are_no_munitions_for_sends_nobody_walking() {
    let mut w = us();
    research(&mut w);
    w.players[0].resources.munitions = 10.0;
    let rack = usf_rack(&w, 0).unwrap();
    let id = squad(&mut w, SquadRole::LineInfantry, rack.x + 45.0, rack.z);
    let cmds = pickup_commands(&w, 0, RackGun::Bar, &[id], &mut RackErrands::new());
    assert_eq!(cmds, [SimCommand::UpgradeSquad { squad_id: id, upgrade: SquadUpgrade::Bar }], "the sim says why not");
}

#[test]
fn another_order_ends_the_errand() {
    let mut w = us();
    research(&mut w);
    let rack = usf_rack(&w, 0).unwrap();
    let id = squad(&mut w, SquadRole::LineInfantry, rack.x + 45.0, rack.z);
    let mut errands = RackErrands::new();
    let cmds = pickup_commands(&w, 0, RackGun::Bar, &[id], &mut errands);
    w.apply_commands(0, &cmds);
    secs(&mut w, 1.0);
    assert!(step_errands(&w, 0, &mut errands, 0.1).is_empty() && errands.len() == 1);
    w.apply_commands(0, &[SimCommand::Move { squad_id: id, x: rack.x + 60.0, z: rack.z, facing: None }]);
    secs(&mut w, 0.5);
    assert!(step_errands(&w, 0, &mut errands, 0.1).is_empty() && errands.is_empty());
}

/// The clicks themselves, through the whole input system.
#[test]
fn left_and_right_clicks_on_the_rack_both_send_the_squad() {
    for button in [MouseButton::Left, MouseButton::Right] {
        let mut w = us();
        research(&mut w);
        let rack = usf_rack(&w, 0).unwrap();
        let id = squad(&mut w, SquadRole::LineInfantry, rack.x + 45.0, rack.z);
        let mut ctrl = PlayerControlState::default();
        ctrl.selected.insert(id);
        let mut app = crate::qol_tests::input_app(w, ctrl, (rack.x, rack.z));
        app.world_mut().resource_mut::<ButtonInput<MouseButton>>().press(button);
        app.update();
        let mut mouse = app.world_mut().resource_mut::<ButtonInput<MouseButton>>();
        mouse.clear();
        mouse.release(button);
        app.update();
        let ctrl = app.world().resource::<PlayerControlState>();
        assert_eq!(ctrl.rack_errands.get(&id).map(|e| e.gun), Some(RackGun::Bar), "{button:?}");
        assert!(ctrl.selected.contains(&id), "{button:?}: still selected");
        assert!(app.world().resource::<SimResource>().world.squads[&id].target_pos.is_some(), "{button:?}: walking");
    }
}

#[test]
fn badges_over_the_rack_show_each_weapon_and_its_price_and_can_be_clicked() {
    let mut w = us();
    let mut app = App::new();
    app.add_plugins(MinimalPlugins).init_resource::<RackBadgeRects>();
    app.insert_resource(crate::m21_render_clarity_tests::sim_with(w.clone(), crate::FogPov::Team0Blue));
    app.add_systems(Update, sync_usf_rack_badges);
    let mut bank = UiIconBank::default();
    let pictures = [RackGun::Bar.silhouette(), RackGun::Bazooka.silhouette(), MUNITIONS_ICON];
    for (i, name) in pictures.iter().enumerate() {
        bank.handles.insert((*name).to_string(), crate::handle_from_u128(i as u128 + 1));
    }
    app.insert_resource(bank);
    app.update();
    let count = |app: &mut App| app.world_mut().query::<&RackBadges>().iter(app.world()).count();
    assert_eq!(count(&mut app), 0, "nothing on the rack");

    research(&mut w);
    w.players[0].resources.munitions = 55.0;
    app.world_mut().resource_mut::<SimResource>().world = w;
    app.update();
    app.update();
    assert_eq!(count(&mut app), 1);
    let world = app.world_mut();
    let texts: Vec<String> = world.query::<&Text>().iter(world).map(|t| t.0.clone()).collect();
    assert_eq!(texts, ["60", "50"], "the price is all the writing there is");
    let shown = |world: &mut World, i: u128| {
        world.query::<&ImageNode>().iter(world).filter(|n| n.image == crate::handle_from_u128(i)).count()
    };
    assert_eq!([1, 2, 3].map(|i| shown(world, i)), [1, 1, 2], "each silhouette once, munitions beside both prices");
    let red: Vec<f32> =
        world.query::<(&RackPrice, &TextColor)>().iter(world).filter(|(_, c)| c.0 == HUD_CRIMSON).map(|(p, _)| p.0).collect();
    assert_eq!(red, [60.0], "55 munitions buy a Bazooka and no BAR");

    let guns = [RackGun::Bar, RackGun::Bazooka, RackGun::M1919];
    let places = RackBadgeRects(badge_rects(&guns, Vec2::new(500.0, 400.0)));
    for (gun, r) in &places.0 {
        assert_eq!(places.at(Some(r.center())), Some(*gun));
        assert!(r.max.y <= 400.0, "above the rack");
    }
    assert_eq!(places.at(Some(Vec2::new(500.0, 410.0))), None);
}

/// The pointer is the grabbing hand over a rack a selected squad can use, and only then.
#[test]
fn the_pointer_grabs_over_a_rack_only_with_a_squad_that_can_carry_something() {
    use crate::gui::cursor::{CursorKind, cursor_context_from_world, select_cursor_kind};
    let mut w = us();
    research(&mut w);
    let rack = usf_rack(&w, 0).unwrap();
    let rifles = squad(&mut w, SquadRole::LineInfantry, rack.x + 40.0, rack.z);
    let gunners = squad(&mut w, SquadRole::MachineGun, rack.x + 40.0, rack.z - 6.0);
    let pointer = |ids: &[SquadId], x: f32| {
        let mut ctrl = PlayerControlState::default();
        ctrl.selected.extend(ids);
        let mut app = crate::qol_tests::input_app(w.clone(), ctrl, (x, rack.z));
        app.update();
        let world = app.world();
        select_cursor_kind(&cursor_context_from_world(world.resource(), world.resource(), None))
    };
    assert_eq!(pointer(&[rifles], rack.x), CursorKind::Recrew);
    assert_eq!(pointer(&[rifles, gunners], rack.x), CursorKind::Recrew);
    assert_ne!(pointer(&[gunners], rack.x), CursorKind::Recrew, "a gun crew takes nothing");
    assert_ne!(pointer(&[], rack.x), CursorKind::Recrew, "nobody selected");
    assert_ne!(pointer(&[rifles], rack.x + 12.0), CursorKind::Recrew, "beside it");
    let on_badge = pickup_hover(&w, 0, &set(&[rifles]), None, None, Some(RackGun::Bazooka));
    assert!(on_badge && !pickup_hover(&w, 0, &set(&[gunners]), None, None, Some(RackGun::Bazooka)));
}
