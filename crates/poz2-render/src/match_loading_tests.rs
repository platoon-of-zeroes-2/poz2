//! The loading screen comes before the load: it is drawn first, and nothing but the launch
//! itself is left for the main thread.
use super::*;
use crate::lobby::{LobbyButton, NetMode, handle_lobby_ui_and_network};
use crate::ui_chrome_tests::{lobby_app, shown, with};
use crate::ui_button::Interaction;
use crate::{SimResource, VfsResource};

/// A game folder without a single archive: every map in it is missing.
fn bare_install(name: &str) -> VfsResource {
    let dir = std::env::temp_dir().join(format!("poz2-match-loading-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("RelicCoH2.module"), "[global]\n").unwrap();
    let vfs = Arc::new(Vfs::mount(&dir, "english").unwrap());
    VfsResource {
        install_dir: dir,
        locale: "english".into(),
        mounted_mod_ids: Vec::new(),
        vfs,
        mod_tuning: Default::default(),
    }
}

#[test]
fn steps_fill_the_belt_in_order() {
    let shares = LoadStep::ALL.map(LoadStep::share);
    assert!(shares.windows(2).all(|w| w[0] < w[1]) && shares[3] < 1.0, "{shares:?}");
    for step in LoadStep::ALL {
        assert!(step.share() < step.share_after() && step.share_after() < 1.0, "{step:?}");
        assert!(!step.label().is_empty());
    }
}

/// Every frame's end, as the player sees it, and the frame the launch took over in.
#[derive(Resource, Default)]
struct Seen {
    frames: Vec<(bool, Vec<String>)>,
    belt: Vec<f32>,
    launched: Option<usize>,
}

/// What `sync_lobby_launch_and_chat` does first.
fn launch(
    mut lobby: ResMut<LobbyState>,
    vfs: Res<VfsResource>,
    mut loader: ResMut<MatchLoader>,
    mut seen: ResMut<Seen>,
) {
    if crate::read_pending_match(&mut lobby, &vfs, Some(&mut loader), false).is_some() {
        lobby.pending_launch = None;
        seen.launched = Some(seen.frames.len());
    }
}

fn look(world: &mut World) {
    let screen = world.query_filtered::<(Entity, &Node), With<MapLoadingOverlay>>().single(world).unwrap();
    let up = screen.1.display != Display::None;
    let top = screen.0;
    let mut texts = world.query::<(Entity, &Text)>();
    let words: Vec<String> = texts
        .iter(world)
        .filter(|(e, _)| world.get::<ChildOf>(*e).is_some())
        .filter(|(e, _)| {
            let mut at = *e;
            while let Some(p) = world.get::<ChildOf>(at) {
                at = p.parent();
            }
            at == top && shown(world, *e)
        })
        .map(|(_, t)| t.0.clone())
        .collect();
    let belt = world.resource::<LobbyState>().loading_progress.as_ref().map_or(0.0, |(_, p)| *p);
    let mut seen = world.resource_mut::<Seen>();
    seen.frames.push((up, words));
    seen.belt.push(belt);
}

/// A click on Start puts the loading screen up in the same frame. The map is read meanwhile,
/// and the launch, which stops the window for a moment, comes after frames that show it.
#[test]
fn the_click_on_start_draws_the_loading_screen_before_the_load() {
    let mut app = lobby_app(1920.0, 1080.0);
    app.add_plugins(MatchLoadingPlugin)
        .insert_resource(bare_install("start"))
        .init_resource::<Seen>()
        .add_systems(Update, launch.after(handle_lobby_ui_and_network))
        .add_systems(Last, look.after(count_loading_frames));
    app.update();
    assert!(!app.world().resource::<Seen>().frames[0].0, "no loading screen in the lobby");
    // The press, as the interface hands it to the lobby this frame.
    let start = with::<LobbyButton>(&mut app)
        .into_iter()
        .find(|e| *app.world().get::<LobbyButton>(*e).unwrap() == LobbyButton::Start)
        .expect("the Start button");
    let mut pressed = false;
    let press = move |mut buttons: Query<&mut Interaction>| {
        if !std::mem::replace(&mut pressed, true) {
            *buttons.get_mut(start).unwrap() = Interaction::Pressed;
        }
    };
    app.add_systems(Update, press.before(handle_lobby_ui_and_network));
    let began = Instant::now();
    while app.world().resource::<Seen>().launched.is_none() {
        assert!(began.elapsed() < Duration::from_secs(20), "the launch never came");
        app.update();
    }
    let seen = app.world().resource::<Seen>();
    let launched = seen.launched.unwrap();
    assert!(seen.frames[1].0, "the frame of the click ends with the loading screen on it");
    assert!(launched > FRAMES_AHEAD as usize, "the launch came in frame {launched}");
    assert!(seen.frames[1..launched].iter().all(|(up, _)| *up), "it stays up until the launch");
    let says = |what: &str| seen.frames[1..launched].iter().any(|(_, words)| words.iter().any(|w| w.starts_with(what)));
    assert!(says(LoadStep::Deploy.label()), "the last frame before the launch names it: {:?}", seen.frames[launched - 1]);
    assert!(seen.belt[1..launched].windows(2).all(|w| w[0] <= w[1]), "{:?}", seen.belt);
    let lobby = app.world().resource::<LobbyState>();
    assert!(lobby.loading_visible && lobby.loading_held.is_none(), "the screen outlives the launch");
}

/// Whatever became of the loading screen, the launch does not wait for it for ever.
#[test]
fn a_launch_without_a_screen_still_comes() {
    let files = bare_install("no-screen");
    let mut lobby = LobbyState::new(Vec::new(), "maps/test.sgb", false);
    let mut loader = MatchLoader::default();
    let plan = LoadPlan { map_path: "maps/test.sgb".into(), remount: None };
    let source = || LoadSource {
        vfs: files.vfs.clone(),
        install_dir: files.install_dir.clone(),
        locale: files.locale.clone(),
    };
    let began = Instant::now();
    let read = loop {
        if let Some(read) = loader.poll(&mut lobby, plan.clone(), source) {
            break read;
        }
        assert!(lobby.loading_held.is_some(), "the screen is told to stay");
        assert!(began.elapsed() < Duration::from_secs(20), "the launch never came");
        std::thread::sleep(Duration::from_millis(5));
    };
    assert!(read.map.is_err(), "a folder without archives has no map");
    assert!(lobby.loading_held.is_none());
}

/// A launch that is called off while its map is read leaves no loading screen behind.
#[test]
fn a_launch_called_off_takes_its_loading_screen_down() {
    let files = bare_install("called-off");
    let mut lobby = LobbyState::new(Vec::new(), "maps/test.sgb", true);
    let mut loader = MatchLoader::default();
    lobby.pending_launch = Some(crate::launch_loadout_tests::request([None; 3]));
    assert!(crate::read_pending_match(&mut lobby, &files, Some(&mut loader), false).is_none());
    assert!(lobby.loading_visible && lobby.hides_the_battlefield() && !lobby.open);
    lobby.pending_launch = None;
    assert!(crate::read_pending_match(&mut lobby, &files, Some(&mut loader), false).is_none());
    assert!(!lobby.loading_visible && !lobby.hides_the_battlefield());
    assert!(loader.job.is_none() && loader.announced.is_none());
}

/// While the next match is read the one before it stands still.
#[test]
fn the_old_world_stands_still_during_a_load() {
    let world = crate::m20_replay_tests::flat_world(29);
    let mut app = crate::net_status::tests::match_app(world, 0, NetMode::Offline);
    let ticks = |app: &mut App| {
        app.world_mut().resource_mut::<Time>().advance_by(Duration::from_millis(500));
        app.update();
        app.world().resource::<SimResource>().world.tick
    };
    app.world_mut().resource_mut::<LobbyState>().loading_held = Some(LoadStep::Ground);
    assert_eq!(ticks(&mut app), 0);
    app.world_mut().resource_mut::<LobbyState>().loading_held = None;
    assert!(ticks(&mut app) > 0);
}

/// Everything the launch needs comes from the reader, step by step.
#[test]
fn a_live_map_is_read_whole() {
    let Ok(install_dir) = poz2_vfs::discover_coh2_install(None) else { return };
    let Some(vfs) = crate::british_model_tests::live_vfs() else { return };
    let source = LoadSource { vfs: Arc::new(vfs), install_dir, locale: "english".into() };
    let catalog = poz2_map::scan_official_mp_maps(&source.vfs, None);
    let Some(entry) = catalog.first() else { return };
    let steps = std::sync::Mutex::new(Vec::new());
    let plan = LoadPlan { map_path: entry.scenario_path.clone(), remount: None };
    let read = read_match(&source, &plan, &|step| steps.lock().unwrap().push(step));
    assert_eq!(*steps.lock().unwrap(), [LoadStep::Map, LoadStep::Ground, LoadStep::Scenery]);
    let map = read.map.expect("an official map");
    assert!(read.stats.rgds_loaded > 0 && read.remounted.is_none());
    assert!(map.terrain.is_some() != map.splat.is_some() || map.map.terrain_layers.is_empty());
    assert!(!map.props.placements.is_empty() && !map.props.models.is_empty());
}

/// Issue 165: a replay loads behind the name and the picture of its own map, not of the one the
/// lobby has selected, from the first frame of the screen.
#[test]
fn live_a_replay_loads_behind_its_own_map() {
    let Ok(install_dir) = poz2_vfs::discover_coh2_install(None) else { return };
    let Some(vfs) = crate::british_model_tests::live_vfs() else { return };
    let catalog = poz2_map::scan_official_mp_maps(&vfs, None);
    let there = |name: &str| catalog.iter().find(|e| e.scenario_path.contains(name)).unwrap().scenario_path.clone();
    let (own, other) = (there("8p_port_of_hamburg"), there("4p_rails_and_metal"));
    let vfs = VfsResource {
        install_dir,
        locale: "english".into(),
        mounted_mod_ids: Vec::new(),
        vfs: Arc::new(vfs),
        mod_tuning: Default::default(),
    };
    let mut lobby = LobbyState::new(catalog, &other, false);
    let mut images = Assets::<Image>::default();
    crate::lobby::sync_minimap_cache(&mut lobby, Some(&vfs), &mut images);
    let before = lobby.minimap_image.clone();
    lobby.pending_replay = Some(crate::lobby::SavedReplay {
        version: crate::lobby::REPLAY_FORMAT_VERSION,
        name: format!("Autosave - {own}"),
        is_autosave: true,
        timestamp_unix: 1,
        map_name: own.clone(),
        map_path: own.clone(),
        setup: poz2_replay::oc2rec::ReplaySetup {
            seed: 1,
            players: vec![(0, poz2_sim::Faction::Soviet), (1, poz2_sim::Faction::Wehrmacht)],
        },
        build: String::new(),
        player_names: Vec::new(),
        winner: None,
        local_player_id: 0,
        total_ticks: 800,
        commands: Vec::new(),
        player_loadouts: Vec::new(),
        rules: poz2_sim::MatchRules { victory_mode: poz2_sim::VictoryMode::VictoryPoints(250), ..Default::default() },
        computer_players: Vec::new(),
    });
    let mut loader = MatchLoader::default();
    let _ = crate::read_pending_match(&mut lobby, &vfs, Some(&mut loader), false);
    assert!(lobby.loading_visible && lobby.loading_held.is_some());
    crate::lobby::sync_minimap_cache(&mut lobby, Some(&vfs), &mut images);
    let shown = &lobby.loading_progress.as_ref().unwrap().0;
    let title = lobby.map_title_of(&own);
    assert!(shown.contains(&title), "{shown}");
    for text in [shown, &title] {
        assert!(!text.contains(['/', '\\', '_']) && !text.contains(".sgb"), "{text}");
    }
    assert!(lobby.minimap_source.contains("8p_port_of_hamburg"), "{}", lobby.minimap_source);
    // The lines under the title are the match's own as well.
    assert!(crate::lobby::loading_rules(&lobby).starts_with("4v4"), "{}", crate::lobby::loading_rules(&lobby));
    let rules = lobby.match_rules_summary();
    assert!(rules.starts_with("250"), "{rules}");
    lobby.loading_visible = false;
    assert!(!lobby.match_rules_summary().starts_with("250"), "the lobby keeps its own");
    lobby.loading_visible = true;
    assert!(lobby.minimap_image != before && images.get(&lobby.minimap_image).is_some());
    assert_eq!(crate::lobby::with_map_title(&format!("Autosave - {own}"), &own, &title), format!("Autosave - {title}"));
}
