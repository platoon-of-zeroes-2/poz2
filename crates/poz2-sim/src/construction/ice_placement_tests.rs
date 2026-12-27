//! Nothing is built on a frozen lake or river.
use crate::*;

/// Where an OKW truck may set up on the test map, and the same spot across the map's middle.
const LAKE: (f32, f32) = (-55.0, -40.0);
const LAND: (f32, f32) = (-55.0, 40.0);

fn frozen(state: IceCellState) -> SimWorld {
    let mut w = SimWorld::from_map_with_setup(
        gameplay_tests::test_map(false),
        ArmyStatsDb::defaults(),
        &MatchSetup {
            seed: 6,
            players: vec![(0, Faction::Okw), (1, Faction::Soviet)],
        },
    );
    for p in &mut w.players {
        p.resources.manpower = 5000.0;
        p.resources.munitions = 5000.0;
        p.resources.fuel = 5000.0;
    }
    let mut grid = w.blank_ice_grid();
    grid.freeze_rect(-75.0, -60.0, -35.0, -20.0);
    w.set_ice_grid(Some(grid));
    match state {
        IceCellState::CrackedIce => w.damage_ice_near(LAKE.0, LAKE.1, 12.0, 80.0, None),
        IceCellState::OpenWater => w.damage_ice_near(LAKE.0, LAKE.1, 12.0, 900.0, None),
        _ => {}
    }
    assert_eq!(w.ice_state_at(LAKE.0, LAKE.1), state);
    assert_eq!(w.ice_state_at(LAND.0, LAND.1), IceCellState::Land);
    w
}

const STATES: [IceCellState; 3] = [
    IceCellState::SolidIce,
    IceCellState::CrackedIce,
    IceCellState::OpenWater,
];
const HEADQUARTERS: [BuildingKind; 3] = [
    BuildingKind::Barracks,
    BuildingKind::SupportDepot,
    BuildingKind::MotorPool,
];

#[test]
fn no_headquarters_site_on_ice() {
    for state in STATES {
        let w = frozen(state);
        for kind in HEADQUARTERS {
            let ok = |p: (f32, f32)| w.base_building_placement_ok(0, kind, p.0, p.1);
            assert!(!ok(LAKE), "{kind:?} on {state:?}");
            assert!(ok(LAND), "{kind:?} beside it");
            // Its middle ashore, a corner on the ice.
            assert!(!ok((-55.0, -18.5)), "{kind:?} over the edge");
        }
    }
    // The same place without the ice is a good one.
    let mut w = frozen(IceCellState::SolidIce);
    w.set_ice_grid(None);
    assert!(w.base_building_placement_ok(0, BuildingKind::MotorPool, LAKE.0, LAKE.1));
}

#[test]
fn no_supply_truck_sets_up_on_ice() {
    for (at, stands) in [(LAKE, false), (LAND, true)] {
        // Ordered to a site.
        let mut w = frozen(IceCellState::SolidIce);
        let had = (w.players[0].resources.manpower, w.squads.len());
        let kind = BuildingKind::Barracks;
        w.apply_commands(0, &[SimCommand::BuildStructure { kind, x: at.0, z: at.1 }]);
        assert_eq!(w.players[0].resources.manpower < had.0, stands, "{at:?}");
        assert_eq!(w.sws_dispatch_pending(0, kind), stands, "{at:?}");
        for _ in 0..20 * SIM_TICK_HZ {
            w.step();
        }
        assert_eq!(w.squads.len() > had.1, stands, "a truck drives to {at:?}");
        // Told to unpack where it is.
        let mut w = frozen(IceCellState::SolidIce);
        let unit = roster_unit("sws_halftrack_squad_mp").unwrap();
        let bp = w.stats.roster_blueprint(unit);
        let truck = w.spawn_blueprint(0, bp).unwrap();
        gameplay_tests::place(&mut w, truck, at.0, at.1);
        let sq = w.squads.get_mut(&truck).unwrap();
        sq.target_pos = None;
        sq.waypoints.clear();
        w.apply_commands(0, &[SimCommand::DeploySwsTruck { squad_id: truck, kind }]);
        assert_eq!(!w.squads.contains_key(&truck), stands, "{at:?}");
        assert_eq!(w.buildings.iter().any(|b| b.owner == 0 && b.kind == kind), stands);
    }
}

#[test]
fn no_field_defense_on_ice() {
    use FieldDefenseKind as K;
    let w = frozen(IceCellState::SolidIce);
    for kind in [
        K::Sandbags,
        K::BarbedWire,
        K::LandMine,
        K::TankTrap,
        K::Bunker,
        K::MortarPit,
        K::Bofors,
        K::SeventeenPounder,
        K::SlitTrench,
    ] {
        let block = |p: (f32, f32)| w.field_defense_territory_block(0, kind, p.0, p.1);
        let on = crate::base::base_territory::TerritoryBlock::OnIce;
        assert_eq!(block(LAKE), Some(on), "{kind:?}");
        assert_ne!(block(LAND), Some(on), "{kind:?}");
    }
}
