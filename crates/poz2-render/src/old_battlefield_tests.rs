use super::*;
use crate::ground_tiles::GroundTiles;

/// A field with the things of a map on it, and the lobby over it or not.
fn field(open: bool, match_behind: bool) -> App {
    let mut app = App::new();
    let mut lobby = LobbyState::new(Vec::new(), "maps/test.sgb", false);
    (lobby.open, lobby.match_behind) = (open, match_behind);
    app.insert_resource(lobby)
        .init_resource::<GroundTiles>()
        .init_resource::<TerrainMaterials>()
        .init_resource::<Assets<Mesh>>()
        .add_systems(Update, leave_it_behind);
    let ground = app.world_mut().resource_mut::<Assets<Mesh>>().add(Cuboid::default().mesh().build());
    app.world_mut().spawn((TerrainSurface, Mesh3d(ground)));
    app.world_mut().spawn(MapPropVisual { entity_id: 1 }).with_child(Transform::default());
    app.world_mut().spawn(MapScopedEntity);
    app.world_mut().spawn(SkyDome);
    app
}

fn things(app: &mut App) -> usize {
    let world = app.world_mut();
    world.query_filtered::<(), Or<(OfTheMap, With<SkyDome>, With<ChildOf>)>>().iter(world).count()
}

#[test]
fn a_menu_nobody_resumes_from_leaves_nothing_on_the_card() {
    for (open, match_behind, left) in [(false, false, 5), (true, true, 5), (true, false, 0)] {
        let mut app = field(open, match_behind);
        app.update();
        assert_eq!(things(&mut app), left, "menu open: {open}, a match to go back to: {match_behind}");
        let meshes = app.world().resource::<Assets<Mesh>>().iter().count();
        assert_eq!(meshes, 1, "freed by Bevy once the last handle is dropped");
        app.update();
        assert_eq!(things(&mut app), left, "and there is nothing left to do the frame after");
    }
}

fn a_mod() -> poz2_vfs::ModRecord {
    poz2_vfs::ModRecord {
        manifest: poz2_vfs::ModManifest {
            id: "a".into(),
            name: "a".into(),
            version: "1.0.0".into(),
            author: "Local".into(),
            description: String::new(),
            priority: 100,
            enabled: true,
            mod_type: poz2_vfs::ModKind::TuningPack,
        },
        origin: poz2_vfs::ModOrigin::Native,
        root: "mods/a".into(),
        tuning: None,
        sga_paths: Vec::new(),
        loose_overlay: true,
    }
}

/// The next map waits behind its loading screen with the lobby closed: the last one goes first,
/// unless the launch may still fail and there is a match to go back to.
#[test]
fn the_last_map_goes_before_the_next_is_put_there() {
    let lobby = |match_behind: bool, mods: bool| {
        let mut lobby = LobbyState::new(Vec::new(), "maps/test.sgb", false);
        (lobby.open, lobby.match_behind) = (false, match_behind);
        if mods {
            lobby.mod_registry.mods.push(a_mod());
        }
        lobby
    };
    assert!(is_past(&lobby(false, false), true) && is_past(&lobby(true, false), true));
    assert!(is_past(&lobby(false, true), true));
    assert!(!is_past(&lobby(true, true), true), "the mod may not fit, and the old match is still there");
    assert!(!is_past(&lobby(false, false), false), "a match is being played");
}
