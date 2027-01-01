use super::*;
use clap::Parser;

fn args(words: &[&str]) -> Result<Args, clap::Error> {
    Args::try_parse_from(["poz2-client"].iter().chain(words))
}

#[test]
fn the_flag_is_read_and_stands_in_the_help() {
    assert!(!args(&[]).unwrap().encyclopedia);
    assert!(args(&["--encyclopedia"]).unwrap().encyclopedia);
    let both = args(&["--encyclopedia", "--capture-ui", "/somewhere", "--width", "1280", "--height", "720"]).unwrap();
    assert!(both.encyclopedia && both.capture_ui.is_some());
    let help = args(&["--help"]).err().expect("help is no run").to_string();
    assert!(help.contains("--encyclopedia"), "{help}");
}

/// It loads no match, so whatever needs one is refused instead of being left out in silence.
#[test]
fn it_goes_with_nothing_that_needs_a_match() {
    for other in [&["--menu"][..], &["--capture-suite", "/x"], &["--capture-showcase", "/x"], &["--fps-bench", "10"]] {
        let words: Vec<&str> = ["--encyclopedia"].iter().chain(other).copied().collect();
        assert!(args(&words).is_err(), "{other:?}");
    }
}

/// The window as `run` makes it, without a renderer, on the offline numbers.
fn app() -> App {
    let stats = ArmyStatsDb::defaults();
    let mut app = crate::ui_chrome_tests::ui_app(1280.0, 720.0);
    app.init_asset::<Mesh>().init_asset::<StandardMaterial>();
    app.add_plugins(crate::ui_theme::UiThemePlugin)
        .insert_resource(GameOptions::default())
        .insert_resource(LobbyState::new(Vec::new(), "", true))
        .insert_resource(BookStats(stats.clone()))
        .insert_resource(Source { install_dir: PathBuf::new(), locale: String::new(), base: stats, mounted: Vec::new(), shown: 0, packs: None, reading: None })
        .insert_resource(Begun(None))
        .add_plugins(StandaloneBookPlugin);
    frames(&mut app, 5);
    app
}

fn frames(app: &mut App, n: usize) {
    (0..n).for_each(|_| app.update());
}

fn press(app: &mut App, want: BookButton) {
    let mut buttons = app.world_mut().query::<(Entity, &BookButton)>();
    let found = buttons.iter(app.world()).find(|(_, button)| **button == want).map(|(e, _)| e);
    let found = found.unwrap_or_else(|| panic!("no {want:?}"));
    app.world_mut().entity_mut(found).insert(Interaction::Pressed);
    // The layout would take a click back that no pointer made.
    app.world_mut().run_schedule(Update);
    if let Ok(mut button) = app.world_mut().get_entity_mut(found) {
        button.insert(Interaction::None);
    }
    app.world_mut().run_schedule(PostUpdate);
}

fn escape(app: &mut App) {
    app.world_mut().resource_mut::<ButtonInput<KeyCode>>().press(KeyCode::Escape);
    app.world_mut().run_schedule(PostUpdate);
    app.world_mut().resource_mut::<ButtonInput<KeyCode>>().reset_all();
}

fn words(app: &mut App) -> Vec<String> {
    app.world_mut().query::<&Text>().iter(app.world()).map(|t| t.0.clone()).collect()
}

#[test]
fn it_opens_on_the_book_without_a_match() {
    let mut app = app();
    assert!(app.world().get_resource::<crate::SimResource>().is_none(), "no match is made");
    assert!(app.world().resource::<Encyclopedia>().is_open());
    let said = words(&mut app);
    for word in ["MODS", "QUIT"] {
        assert!(said.iter().any(|line| line == word), "no {word} in {said:?}");
    }
    assert!(!said.iter().any(|line| line == "CLOSE"), "there is nothing to go back to");
    assert_eq!(app.should_exit(), None);
}

#[test]
fn escape_puts_away_one_thing_at_a_time_and_then_ends() {
    let mut app = app();
    press(&mut app, BookButton::Mods);
    assert!(app.world().resource::<LobbyState>().mods_modal_open);
    escape(&mut app);
    assert!(!app.world().resource::<LobbyState>().mods_modal_open);
    assert!(app.world().resource::<Encyclopedia>().is_open(), "only the mods were put away");
    // The search field has the keys at first.
    for _ in 0..2 {
        if app.should_exit().is_none() {
            escape(&mut app);
        }
    }
    assert_eq!(app.should_exit(), Some(AppExit::Success));
}

#[test]
fn quit_ends_it() {
    let mut app = app();
    press(&mut app, BookButton::Close);
    assert_eq!(app.should_exit(), Some(AppExit::Success));
}

/// New tables reach the page without a restart, and the header counts what is on.
#[test]
fn what_a_mod_changes_is_on_the_page_at_once() {
    let mut app = app();
    let mut other = ArmyStatsDb::defaults();
    other.soviet_engineer.hp_per_model += 1000.0;
    let health = other.soviet_engineer.hp_per_model;
    let done = Arc::new(Mutex::new(Some(Ok((other, Vec::new())))));
    app.world_mut().resource_mut::<Source>().reading = Some(Reading { mods: Vec::new(), done });
    frames(&mut app, 3);
    assert_eq!(app.world().resource::<BookStats>().0.soviet_engineer.hp_per_model, health);
    assert!(app.world().resource::<Shelf>().holds_a_soldier_of(health), "the page's own entries were made anew");
    app.world_mut().resource_mut::<Encyclopedia>().stand_alone(2);
    app.update();
    assert!(app.world().resource::<Encyclopedia>().is_open());
}

/// Tables that cannot be read leave the page as it was, and are not read over and over.
#[test]
fn a_mod_that_cannot_be_read_leaves_the_numbers_alone() {
    let mut app = app();
    let before = app.world().resource::<BookStats>().0.content_hash();
    let done = Arc::new(Mutex::new(Some(Err("no such archive".to_string()))));
    app.world_mut().resource_mut::<Source>().reading = Some(Reading { mods: Vec::new(), done });
    frames(&mut app, 2);
    assert_eq!(app.world().resource::<BookStats>().0.content_hash(), before);
    assert!(app.world().resource::<Source>().reading.is_none());
}

/// A picture lies in system memory until something shows it; without the system that sends it to
/// the card then, the page has gaps where its portraits and icons are.
#[test]
fn the_pictures_it_shows_are_sent_to_the_card() {
    let mut app = app();
    let mut picture = Image::default();
    picture.asset_usage = bevy::asset::RenderAssetUsages::MAIN_WORLD;
    let picture = app.world_mut().resource_mut::<Assets<Image>>().add(picture);
    let on_screen = ComputedNode { size: Vec2::splat(20.0), ..default() };
    app.world_mut().spawn((ImageNode::new(picture.clone()), on_screen));
    app.update();
    let usage = app.world().resource::<Assets<Image>>().get(&picture).unwrap().asset_usage;
    assert!(usage.contains(bevy::asset::RenderAssetUsages::RENDER_WORLD));
}

/// Numbers that were read for mods which are switched off again by then are not shown, and the
/// header counts none that is not in the numbers.
#[test]
fn a_read_that_nobody_wants_any_more_is_dropped() {
    let mut app = app();
    let before = app.world().resource::<BookStats>().0.content_hash();
    let mut other = ArmyStatsDb::defaults();
    other.soviet_engineer.hp_per_model += 1000.0;
    let done = Arc::new(Mutex::new(Some(Ok((other, Vec::new())))));
    app.world_mut().resource_mut::<Source>().reading = Some(Reading { mods: vec!["switched-off".into()], done });
    frames(&mut app, 2);
    assert_eq!(app.world().resource::<BookStats>().0.content_hash(), before);
    assert!(app.world().resource::<Source>().reading.is_none() && app.world().resource::<Source>().shown == 0);
    assert!(words(&mut app).iter().any(|line| line == "MODS"), "none is on");
}

/// An archive that cannot be opened changes nothing, and is named instead of counted as shown.
#[test]
fn an_archive_that_cannot_be_opened_is_named() {
    let mut app = app();
    let done = Arc::new(Mutex::new(Some(Ok((ArmyStatsDb::defaults(), vec!["half-loaded.sga".to_string()])))));
    app.world_mut().resource_mut::<Source>().reading = Some(Reading { mods: Vec::new(), done });
    app.world_mut().resource_mut::<LobbyState>().mods_modal_open = true;
    frames(&mut app, 4);
    let said = words(&mut app);
    assert!(said.iter().any(|line| line.contains("half-loaded.sga")), "{said:?}");
}

/// Two units fight it out without a match, on the numbers the window has, and the window goes on.
#[test]
fn two_units_fight_it_out_without_a_match() {
    let mut app = app();
    app.world_mut().resource_scope(|world, mut book: Mut<Encyclopedia>| book.stage_rivals(world.resource::<Shelf>()));
    frames(&mut app, 2);
    assert!(app.world().resource::<Encyclopedia>().duel_runs());
    let begun = Instant::now();
    while app.world().resource::<Encyclopedia>().duel_runs() {
        assert!(begun.elapsed().as_secs() < 120, "the duel never ends");
        app.update();
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    frames(&mut app, 3);
    let said = words(&mut app);
    assert!(said.iter().any(|line| line.contains("s a fight")), "{said:?}");
}
