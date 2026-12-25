//! Milestone 69 integration pass: placement ghosts, bunkers and commander production cards.
use super::*;
use poz2_sim::{ArmyStatsDb, BuildingKind, FieldDefenseKind, MatchSetup, SquadRole, TerritoryBlock};

/// `faction` (player 0, west) against Soviets or Wehrmacht on the flat 256 m map, split
/// into four sectors: each base and the owned ground in front of it.
fn split_world(faction: Faction) -> SimWorld {
    split_world_with(faction, Vec::new())
}

/// The same with `props` standing on the map.
pub(crate) fn split_world_with(faction: Faction, props: Vec<poz2_map::PlacedEntity>) -> SimWorld {
    let foe = if matches!(faction, Faction::Wehrmacht | Faction::Okw) { Faction::Soviet } else { Faction::Wehrmacht };
    let mut map = crate::fog::tests::flat_map();
    map.placed_entities = props;
    map.territory = Some(poz2_map::TerritoryGrid { width: 4, height: 1, sectors: vec![1, 3, 4, 2] });
    let setup = MatchSetup { seed: 6969, players: vec![(0, faction), (1, foe)] };
    let mut w = SimWorld::from_map_with_setup(map, ArmyStatsDb::defaults(), &setup);
    for p in &mut w.players {
        p.resources.manpower = 5000.0;
        p.resources.munitions = 2000.0;
        p.resources.fuel = 2000.0;
        p.popcap_max = 500;
    }
    for (x, sector_id, pid) in [(-32.0, 3, 0usize), (32.0, 4, 1)] {
        let owner_team = Some(w.players[pid].team);
        w.points.push(poz2_sim::CapturePoint {
            id: 100 + u32::from(sector_id),
            kind: poz2_sim::PointKind::Strategic,
            x,
            z: 60.0,
            sector_id,
            owner_team,
            capture_progress: 1.0,
            capturing_team: None,
            contested: false,
        });
    }
    // Supply lines reach the new sectors on the next step.
    w.step();
    assert!(w.players[0].hq_x < -64.0, "player 0 holds the west base");
    w
}

const FORWARD_X: f32 = -32.0;
const ENEMY_X: f32 = 32.0;

/// BUG-275: a base building ghosts red, names its reason at the cursor and is refused
/// outside the base sector, for the ghost and the sim alike; inside the base it is green.
#[test]
fn base_building_ghosts_are_red_outside_the_base_sector() {
    let lib = UnitRenderLibrary::default();
    for faction in [Faction::Soviet, Faction::Wehrmacht] {
        let mut w = split_world(faction);
        let kind = BuildingKind::Barracks;
        let mode = PlacementMode::Build(kind);
        let base = (0..40)
            .map(|i| (w.players[0].hq_x - 20.0, -78.0 + i as f32 * 4.0))
            .find(|&(x, z)| w.base_building_placement_ok(0, kind, x, z))
            .expect("a clear base site");
        for (x, z, want) in [
            (base.0, base.1, None),
            (FORWARD_X, 0.0, Some(TerritoryBlock::NotInBase)),
            (ENEMY_X, 0.0, Some(TerritoryBlock::NotInBase)),
        ] {
            assert_eq!(input::placement_territory_block(&w, 0, mode, x, z), want, "{faction:?} at {x}");
            let ctrl = PlayerControlState {
                mode,
                hover_world: Some(Vec3::new(x, 0.0, z)),
                territory_hover: input::placement_territory_block(&w, 0, mode, x, z),
                ..Default::default()
            };
            let sites = placement_ghost_sites(&w, 0, &ctrl, faction, &lib);
            assert_eq!(sites.len(), 1);
            assert_eq!(sites[0].valid, want.is_none(), "{faction:?} ghost at {x}");
            let text = crate::gui::placement_refusal_text(&ctrl);
            assert_eq!(text, want.map(|_| "Must be built inside base territory"));

            let standing = w.buildings.len();
            let eng = w.squads.values().find(|s| s.owner == 0 && s.role == SquadRole::Pioneer).expect("engineers").id;
            let sq = w.squads.get_mut(&eng).unwrap();
            (sq.x, sq.z) = (x, z + 8.0);
            w.apply_commands(0, &[SimCommand::BuildStructure { kind, x, z }]);
            assert_eq!(w.buildings.len() - standing, usize::from(want.is_none()), "{faction:?} order at {x}");
            if want.is_none() {
                w.buildings.pop();
            }
        }
    }
}

/// BUG-275: the OKW headquarters trucks keep to connected friendly ground, base or not.
#[test]
fn okw_truck_headquarters_ghost_green_in_friendly_ground() {
    let w = split_world(Faction::Okw);
    let lib = UnitRenderLibrary::default();
    let mode = PlacementMode::Build(BuildingKind::Barracks);
    for (x, want) in [(FORWARD_X, None), (ENEMY_X, Some(TerritoryBlock::NotFriendly))] {
        assert_eq!(input::placement_territory_block(&w, 0, mode, x, 0.0), want);
        let ctrl = PlayerControlState { mode, hover_world: Some(Vec3::new(x, 0.0, 0.0)), ..Default::default() };
        let sites = placement_ghost_sites(&w, 0, &ctrl, Faction::Okw, &lib);
        assert_eq!(sites[0].valid, want.is_none(), "truck headquarters at {x}");
    }
    // An emplaced gun is the other way round: forward, not in the base.
    let pak = PlacementMode::BuildDefense(FieldDefenseKind::Pak43);
    assert_eq!(input::placement_territory_block(&w, 0, pak, FORWARD_X, 0.0), None);
    let base_x = w.players[0].hq_x;
    assert_eq!(input::placement_territory_block(&w, 0, pak, base_x, 0.0), Some(TerritoryBlock::InsideBase));
}
