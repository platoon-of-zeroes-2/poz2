use std::collections::HashMap;
use std::time::Duration;

use poz2_sim::{SimWorld, SquadRole, US_VEHICLE_CREW_SQUAD};

use super::*;
use crate::gui::UiIconBank;
use crate::input::{EnemyInspectTarget, PlayerControlState, begin_enemy_inspection, inspect_pick, prune_enemy_inspection};
use crate::{
    FogPov, OverheadBadgeText, OverheadUpgradeBarTrack, OverheadWeaponTray, RtsCamera, SimPoseInterpolation,
    sync_overhead_health_bars,
};

const SHIELD: &str = "COH2HUDStyles_Unit_Decorator_Small_40x56";

fn battlefield() -> SimWorld {
    let mut w = crate::m20_replay_tests::flat_world(941);
    for p in &mut w.players {
        p.popcap_max = 500;
        p.resources.munitions = 2000.0;
    }
    w
}

fn squad(w: &mut SimWorld, pid: u8, x: f32, z: f32) -> SquadId {
    let id = w.spawn_squad(pid, SquadRole::LineInfantry).expect("squad");
    let sq = w.squads.get_mut(&id).unwrap();
    (sq.x, sq.z, sq.target_pos, sq.retreating) = (x, z, None, false);
    sq.waypoints.clear();
    id
}

/// The banners of `w` as `pov` sees them.
fn banners(w: SimWorld, pov: FogPov) -> World {
    let mut world = World::new();
    world.insert_resource(crate::m21_render_clarity_tests::sim_with(w, pov));
    world.init_resource::<SimPoseInterpolation>();
    world.init_resource::<PlayerControlState>();
    world.init_resource::<Time>();
    let handles = HashMap::from([(SHIELD.to_string(), crate::handle_from_u128(9))]);
    world.insert_resource(UiIconBank { handles });
    let camera = RtsCamera {
        focus: Vec3::ZERO,
        distance: 40.0,
        yaw: 0.0,
        pitch: 0.9,
        bounds_half_x: 128.0,
        bounds_half_z: 128.0,
        base_elevation: 0.0,
    };
    world.spawn((Camera::default(), GlobalTransform::default(), camera));
    draw(&mut world);
    draw(&mut world);
    world
}

fn draw(world: &mut World) {
    let mut schedule = Schedule::default();
    schedule.add_systems((sync_overhead_health_bars, sync_retreat_banners).chain());
    schedule.run(world);
}

fn label(world: &mut World, id: SquadId) -> String {
    world.query::<(&OverheadBadgeText, &Text)>().iter(world).find(|(b, _)| b.squad_id == id).unwrap().1.0.clone()
}

fn upgrade_bar(world: &mut World, id: SquadId) -> bool {
    let mut bars = world.query::<(&OverheadUpgradeBarTrack, &Node)>();
    bars.iter(world).find(|(b, _)| b.squad_id == id).unwrap().1.display == Display::Flex
}

#[test]
fn an_enemys_upgrade_progress_shows_to_their_side_and_to_observers_only() {
    let mut w = battlefield();
    let own = squad(&mut w, 0, 0.0, 0.0);
    let foe = squad(&mut w, 1, 6.0, 0.0);
    for id in [own, foe] {
        let sq = w.squads.get_mut(&id).unwrap();
        (sq.pending_upgrade, sq.upgrade_remaining_secs, sq.upgrade_total_secs) =
            (Some(SquadUpgrade::Flamethrower), 10.0, 20.0);
        assert!(gui::upgrade_in_progress(&w, &w.squads[&id]).is_some());
    }
    for (pov, sees) in [
        (FogPov::Team0Blue, [true, false]),
        (FogPov::Team1Red, [false, true]),
        (FogPov::ObserverAll, [true, true]),
    ] {
        let mut world = banners(w.clone(), pov);
        for (id, sees) in [own, foe].into_iter().zip(sees) {
            assert_eq!(label(&mut world, id).contains("UPG"), sees, "{pov:?}: the text of {id}");
            assert_eq!(upgrade_bar(&mut world, id), sees, "{pov:?}: the bar of {id}");
        }
    }
}

#[test]
fn a_retreating_squad_wears_a_pulsing_red_glow_and_a_mark() {
    let mut w = battlefield();
    let runs = squad(&mut w, 0, 0.0, 0.0);
    let stays = squad(&mut w, 0, 6.0, 0.0);
    w.squads.get_mut(&runs).unwrap().retreating = true;
    let mut world = banners(w, FogPov::Team0Blue);
    assert_eq!(label(&mut world, runs), "", "no letters");
    let mut marks = world.query::<(&RetreatMark, &Node, &Children)>();
    let marks: Vec<_> = marks.iter(&world).map(|(m, n, c)| (m.squad_id, n.display, c[0])).collect();
    assert!(marks.iter().any(|m| m.0 == runs) && marks.iter().any(|m| m.0 == stays));
    for (id, display, letter) in marks {
        assert_eq!(display, if id == runs { Display::Flex } else { Display::None });
        assert_eq!(world.get::<Text>(letter).unwrap().0, "!");
    }
    let glow = |world: &mut World, id: SquadId| -> Vec<(Display, f32)> {
        let mut layers = world.query::<(&RetreatGlow, &Node, &ImageNode)>();
        layers.iter(world).filter(|(g, ..)| g.squad_id == id).map(|(_, n, i)| (n.display, i.color.alpha())).collect()
    };
    assert_eq!(glow(&mut world, runs).len(), GLOW_LAYERS.len());
    assert!(glow(&mut world, runs).iter().all(|(d, _)| *d == Display::Flex));
    assert!(glow(&mut world, stays).iter().all(|(d, _)| *d == Display::None));
    // It pulses, never goes out and never hides the shield.
    let mut seen = Vec::new();
    for _ in 0..20 {
        world.resource_mut::<Time>().advance_by(Duration::from_millis(50));
        draw(&mut world);
        seen.push(glow(&mut world, runs).iter().map(|(_, a)| *a).fold(0.0, f32::max));
    }
    let (low, high) = seen.iter().fold((1.0f32, 0.0f32), |(lo, hi), a| (lo.min(*a), hi.max(*a)));
    assert!(low > 0.05 && high > low * 1.8 && high < 0.5, "{low} to {high}");
}

/// Only the guns show under the shield: no plate behind them and no box round them.
#[test]
fn weapon_silhouettes_have_no_plate_and_no_border() {
    let mut w = battlefield();
    squad(&mut w, 0, 0.0, 0.0);
    let mut world = banners(w, FogPov::Team0Blue);
    let mut trays = world.query::<(&OverheadWeaponTray, &Node, &BackgroundColor, &BorderColor)>();
    let trays: Vec<_> = trays.iter(&world).collect();
    assert!(!trays.is_empty());
    for (_, node, fill, edge) in trays {
        assert_eq!((fill.0.alpha(), edge.top.alpha()), (0.0, 0.0));
        assert_eq!(node.border, UiRect::ZERO);
    }
}

#[test]
fn a_vehicle_crew_wears_its_own_symbol_and_not_the_riflemens() {
    let mut w = battlefield();
    let id = squad(&mut w, 0, 0.0, 0.0);
    let sq = w.squads.get_mut(&id).unwrap();
    sq.retail_squad = US_VEHICLE_CREW_SQUAD.into();
    sq.display_name = "Vehicle Crew".into();
    let symbol = banner_symbol(sq, Faction::UsForces);
    assert_eq!(symbol, "Icons_symbols_unit_aef_vehicle_crew_symbol");
    assert!(gui::ICON_SYMBOLS.contains(&symbol), "loaded with the rest");
    sq.retail_squad = "riflemen_squad_mp".into();
    sq.display_name = "Riflemen".into();
    assert_ne!(banner_symbol(sq, Faction::UsForces), symbol);
}

/// A left click on a teammate's squad opens the card an enemy's has, with each man's health and
/// the weapon slots, and gives no control over it.
#[test]
fn a_teammates_squad_is_inspected_read_only() {
    let mut w = battlefield();
    let own = squad(&mut w, 0, 0.0, 0.0);
    let other = squad(&mut w, 1, 10.0, 0.0);
    let team = w.players[0].team;
    let sim_of = |w: &SimWorld| crate::m21_render_clarity_tests::sim_with(w.clone(), FogPov::Team0Blue);
    let at = Some((10.0, 0.0));
    assert_eq!(inspect_pick(&sim_of(&w), 0, at, None), Some(EnemyInspectTarget::Squad(other)), "an enemy's");
    w.players[1].team = team;
    let sq = w.squads.get_mut(&other).unwrap();
    sq.team = team;
    sq.model_hps[1] = sq.hp_per_model * 0.2;
    (sq.weapon_slots_used, sq.weapon_slots_max) = (1, 2);
    assert_eq!(inspect_pick(&sim_of(&w), 0, at, None), Some(EnemyInspectTarget::AlliedSquad(other)));
    assert_eq!(inspect_pick(&sim_of(&w), 0, Some((0.0, 0.0)), None), None, "one's own is selected");

    let mut ctrl = PlayerControlState::default();
    ctrl.selected.insert(own);
    begin_enemy_inspection(&mut ctrl, EnemyInspectTarget::AlliedSquad(other));
    assert!(ctrl.selected.is_empty() && !crate::input::rmb_orders_allowed(&ctrl));
    assert_eq!(gui::command_grid_mode_for(&ctrl, false, None, None), gui::CommandGridMode::EnemyInspect, "no buttons");
    let shown = gui::inspected_squad(&w, 0, &ctrl).expect("inspected");
    assert_eq!(shown.id, other);
    // The owner by name, instead of "Allied" in the title and a player number (#112).
    let card = gui::allied_inspect_card(&w, shown, "Boris");
    assert_eq!(card.title, shown.display_name);
    assert!(card.desc.contains("unit of Boris.") && card.desc.contains("Weapons:"), "{}", card.desc);
    let men = gui::soldier_hp_breakdown(shown).expect("a pip for each man");
    assert_eq!(men.len(), shown.max_models as usize);
    assert!(men[0].fraction > 0.9 && men[1].fraction < 0.25);

    // On the panel itself.
    let mut app = App::new();
    app.add_plugins(MinimalPlugins).insert_resource(sim_of(&w)).insert_resource(ctrl);
    app.add_systems(Update, gui::sync_soldier_hp_breakdown);
    app.add_systems(Startup, |mut commands: Commands| {
        commands.spawn(Node::default()).with_children(gui::spawn_soldier_hp_row);
    });
    app.update();
    let world = app.world_mut();
    let pips = world.query::<(&gui::SoldierHpPip, &Node)>().iter(world).filter(|(_, n)| n.display == Display::Flex).count();
    assert_eq!(pips, men.len());

    let mut ctrl = PlayerControlState::default();
    begin_enemy_inspection(&mut ctrl, EnemyInspectTarget::AlliedSquad(other));
    w.squads.get_mut(&other).unwrap().models = 0;
    prune_enemy_inspection(&w, 0, &mut ctrl);
    assert_eq!(ctrl.inspected_ally, None, "gone with the squad");
}
