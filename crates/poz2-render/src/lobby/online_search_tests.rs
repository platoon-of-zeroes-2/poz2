//! Searches in several queues for either side, what goes over the wire for them, and the War
//! Room they are set up in.

use std::sync::Arc;

use poz2_net::{ModeQueueCount, SessionConfig};

use super::*;
use crate::lobby::friends_ui::tests::{stage_friends, stage_party};
use crate::party_and_ladder::tests::{SIZES, check_layout, settle};
use crate::lobby::war_room::Rail;
use crate::hud_scale::{HudScale, ui_scale_for};
use crate::ui_chrome::Plate;
use crate::ui_chrome_tests::{overlap, plate_of, rect_of, ui_app, with};
use crate::ui_button::Interaction;
use crate::ui_theme::{Paper, UiTheme, UiThemeId, UiThemePlugin};

fn matchmaker() -> MatchmakerServer {
    let cfg = MatchmakerConfig {
        session_host: "127.0.0.1".into(),
        session_template: SessionConfig { tick_hz: 0, ..SessionConfig::default() },
        ..MatchmakerConfig::default()
    };
    MatchmakerServer::bind("127.0.0.1:0", cfg).unwrap()
}

/// A player without a key at a real matchmaker.
fn lobby(mm: &MatchmakerServer) -> LobbyState {
    let mut state = LobbyState::new(Vec::new(), "maps/test.sgb", true);
    state.player_name = "Anna".into();
    state.ranked.server_addr = format!("127.0.0.1:{}", mm.local_addr().port() - 1);
    state
}

/// A server that has been dialled and never answers, so a test finds what it staged.
pub(crate) fn still_connecting(online: &mut OnlineState, state: &mut LobbyState) {
    state.fill_empty_server_addr();
    online.matchmaker = matchmaker_addr_for(&state.ranked.server_addr);
    let (never, rx) = mpsc::channel();
    std::mem::forget(never);
    online.pending_mm = Some(Pending::new(rx));
}

fn army(code: &str) -> u8 {
    LADDER_FACTIONS.iter().position(|f| *f == code).unwrap() as u8
}

#[test]
fn sizes_sides_and_opponents_each_keep_at_least_one() {
    let mm = matchmaker();
    let (mut online, mut state) = (OnlineState::default(), lobby(&mm));
    let mut press = |online: &mut OnlineState, b| apply_online_button(online, &mut state, b);
    assert_eq!(online.modes(), [TeamSize::OneVOne]);
    press(&mut online, M78Button::AmMode(0));
    assert_eq!(online.modes(), [TeamSize::OneVOne], "the last size stays");
    press(&mut online, M78Button::AmMode(2));
    press(&mut online, M78Button::AmMode(1));
    assert_eq!(online.modes(), [TeamSize::OneVOne, TeamSize::TwoVTwo, TeamSize::ThreeVThree]);
    press(&mut online, M78Button::AmMode(0));
    assert_eq!(online.modes(), [TeamSize::TwoVTwo, TeamSize::ThreeVThree]);

    assert_eq!(online.armies(), ["soviet"]);
    press(&mut online, M78Button::AmSide(Side::Allies));
    assert_eq!(online.armies(), ["soviet"], "the last side stays");
    press(&mut online, M78Button::AmSide(Side::Axis));
    assert!(online.side_on(Side::Allies) && online.side_on(Side::Axis));
    // A card ticks an army of its side, and leaves the other side's alone (issue #113).
    press(&mut online, M78Button::AmFaction(army("west_german")));
    press(&mut online, M78Button::AmFaction(army("british")));
    assert_eq!(online.pool_codes(Side::Allies), ["soviet", "british"]);
    assert_eq!(online.pool_codes(Side::Axis), ["german", "west_german"]);
    // The last one of a side stays, and one army is no list to draw from.
    for code in ["soviet", "british", "british"] {
        press(&mut online, M78Button::AmFaction(army(code)));
    }
    assert_eq!(online.pool_of(Side::Allies), [usize::from(army("british"))]);
    assert!(online.pool_codes(Side::Allies).is_empty());
    press(&mut online, M78Button::AmSide(Side::Allies));
    assert_eq!(online.ticked_codes(), ["german", "west_german"], "only the side that is on");
    // An army of the side that is off turns it on again, with that army alone.
    press(&mut online, M78Button::AmFaction(army("aef")));
    assert_eq!((online.side_on(Side::Allies), online.faction()), (true, "aef"));
    assert_eq!(online.pool_of(Side::Allies), [usize::from(army("aef"))]);

    press(&mut online, M78Button::AmOpponents(false));
    assert!(online.wants_players(), "somebody to play against stays");
    press(&mut online, M78Button::AmOpponents(true));
    assert!(online.wants_players() && online.wants_ai());
    press(&mut online, M78Button::AmOpponents(false));
    assert!(!online.wants_players() && online.am_vs_ai);
    for (bracket, label) in [(1, "6\u{2013}10"), (3, "6\u{2013}10, 16\u{2013}20"), (1, "16\u{2013}20"), (3, "16\u{2013}20")] {
        press(&mut online, M78Button::AmAiBracket(bracket));
        assert_eq!(online.am_ai_levels.label(), format!("Ranks {label}"));
    }
}

/// Issue #116: one click for a rank by itself, two for a range, and brackets on top of either.
#[test]
fn a_rank_is_locked_with_one_click_and_a_range_with_two() {
    let mm = matchmaker();
    let (mut online, mut state) = (OnlineState::default(), lobby(&mm));
    online.am_also_ai = true;
    let lit = |online: &OnlineState| -> Vec<u8> { (1..=20).filter(|rank| chosen(online, M78Button::AmAiRank(*rank))).collect() };
    let brackets = |online: &OnlineState| (0..4).filter(|i| chosen(online, M78Button::AmAiBracket(*i))).collect::<Vec<u8>>();
    assert_eq!((lit(&online), brackets(&online)), ((6..=10).collect(), vec![1]));
    for (button, label, whole) in [
        (M78Button::AmAiRank(20), "Rank 20", vec![]),
        (M78Button::AmAiRank(18), "Ranks 18\u{2013}20", vec![]),
        (M78Button::AmAiBracket(0), "Ranks 1\u{2013}5, 18\u{2013}20", vec![0]),
        (M78Button::AmAiBracket(3), "Ranks 1\u{2013}5, 16\u{2013}20", vec![0, 3]),
        (M78Button::AmAiRank(20), "Rank 20", vec![]),
    ] {
        apply_online_button(&mut online, &mut state, button);
        assert_eq!((online.am_ai_levels.label().as_str(), brackets(&online)), (label, whole));
        assert_eq!(lit(&online), online.am_ai_levels.levels());
    }
    // The one rank reaches a server of any version.
    let wanted = wanted_search(&online, &state);
    let options = online.search_options();
    assert_eq!((wanted.also_vs_ai, options.ai_brackets.is_empty(), options.ai_levels()), (Some(20), true, AiLevels::only(20)));
    online.am_also_ai = false;
    assert_eq!(online.search_options(), SearchOptions::default(), "nothing about the AI without it");

    // And what that server says of it is told in the same words.
    online.am_also_ai = true;
    online.am_since = Some(Instant::now());
    search_begins(&mut online);
    assert!(online.search_line().unwrap().ends_with("players or AI Rank 20"), "{:?}", online.search_line());
    online.searching_for = SearchStatus { ai_level_mask: AiLevels::NONE, ..online.searching_for.clone() };
    assert!(online.search_line().unwrap().ends_with("players or AI Rank 20"), "{:?}", online.search_line());
    apply_online_button(&mut online, &mut state, M78Button::AmAiRank(3));
    assert_eq!(online.am_ai_levels, AiLevels::only(20), "a running search keeps its settings");
}

/// Whose loadout is shown is one thing, which armies are ticked another.
#[test]
fn the_kit_of_every_ticked_army_can_be_looked_at() {
    let mm = matchmaker();
    let (mut online, mut state) = (full_search(), lobby(&mm));
    let all = online.ticked_armies();
    assert_eq!(all.len(), 5);
    // Every one is looked at once before, so that each step below is a change.
    for &i in &all {
        apply_online_button(&mut online, &mut state, M78Button::AmKit(i as u8));
    }
    for &i in &all {
        apply_online_button(&mut online, &mut state, M78Button::AmKit(i as u8));
        assert_eq!(online.am_faction, i);
        apply_online_button(&mut online, &mut state, M78Button::AmLoadout);
        assert_eq!(crate::lobby::local_faction(&state).code(), LADDER_FACTIONS[i], "the loadout window edits that army");
        let (mut before, mut now) = (all.clone(), online.ticked_armies());
        before.sort_unstable();
        now.sort_unstable();
        assert_eq!(before, now, "nothing is ticked or unticked by it");
    }
    // One that is not ticked has no kit to show.
    apply_online_button(&mut online, &mut state, M78Button::AmFaction(army("soviet")));
    let at = online.am_faction;
    apply_online_button(&mut online, &mut state, M78Button::AmKit(army("soviet")));
    assert_eq!(online.am_faction, at);
}

/// A search of one kind goes out in the words every server knows, a wider one in the new ones.
#[test]
fn a_wide_search_says_everything_and_a_plain_one_stays_plain() {
    let mm = matchmaker();
    let (mut online, mut state) = (OnlineState::default(), lobby(&mm));
    let DirectoryMsg::QueueAutomatch(plain) = DirectoryMsg::search(wanted_search(&online, &state)) else {
        panic!("one size and one side are an old search")
    };
    assert_eq!((plain.mode, plain.faction.as_str()), (TeamSize::OneVOne, "soviet"));

    for b in [M78Button::AmMode(1), M78Button::AmSide(Side::Axis), M78Button::AmFaction(army("west_german")), M78Button::AmOpponents(true)] {
        apply_online_button(&mut online, &mut state, b);
    }
    let DirectoryMsg::SearchAutomatch(wide) = DirectoryMsg::search(wanted_search(&online, &state)) else {
        panic!("a wide search")
    };
    assert_eq!((wide.request.mode, wide.extra_modes.as_slice()), (TeamSize::OneVOne, &[TeamSize::TwoVTwo][..]));
    let mut sides = wide.side_factions.clone();
    sides.sort_unstable();
    assert_eq!(sides, ["soviet", "west_german"]);
    assert!(wide.side_factions.contains(&wide.request.faction));
    assert_eq!((wide.request.vs_ai, wide.also_vs_ai), (false, Some(8)), "the middle of 6 to 10, for a server without brackets");
    assert_eq!((wide.allied_pool.as_slice(), wide.axis_pool.len()), (&[][..], 2));
    assert_eq!(online.search_options().ai_levels().label(), "Ranks 6\u{2013}10");

    // The server puts the player in all of those queues, and tells who waits in each.
    apply_online_button(&mut online, &mut state, M78Button::AmFind);
    let start = Instant::now();
    let counted = |online: &OnlineState| online.queue_pulse.iter().filter(|c| c.flex == 1).count();
    while online.queue.is_none() || online.searching_for.active_factions.len() < 3 || counted(&online) != 2 {
        assert!(start.elapsed() < Duration::from_secs(20), "{} {:?}", online.am_status, online.queue_pulse);
        poll_automatch(&mut online, &mut state);
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(online.searching_for.active_modes, [TeamSize::OneVOne, TeamSize::TwoVTwo]);
    let line = online.search_line().unwrap();
    assert!(line.contains("1v1, 2v2") && line.contains("Soviet") && line.contains("Random Axis (2)"), "{line}");
    assert!(line.contains("players or AI Ranks 6\u{2013}10"), "{line}");
    // Nothing about it changes while it runs, and looking at another army is no change.
    for b in [M78Button::AmMode(3), M78Button::AmSide(Side::Allies), M78Button::AmFaction(army("aef")), M78Button::AmAiBracket(0), M78Button::AmKit(army("german"))] {
        apply_online_button(&mut online, &mut state, b);
    }
    assert_eq!((online.modes().len(), online.ticked_armies().len(), online.faction()), (2, 3, "german"));
    assert!(!online.am_ai_levels.has_bracket(0));
    assert!(online.searching());
}

/// What the party's server says of the player's armies is what the War Room shows. One of before
/// v0.99.2 names a single army a side, and the pool is that army.
#[test]
fn the_party_server_has_the_last_word_about_the_pool() {
    let member = |faction: &str, pool: &[&str]| PartyMember {
        name: "Anna".into(),
        faction: faction.into(),
        alt_faction: None,
        pool: pool.iter().map(ToString::to_string).collect(),
        alt_pool: Vec::new(),
        ready: false,
    };
    let mut online = OnlineState::default();
    let both = member("soviet", &["soviet", "british"]);
    online.follow_party(&both, None, false);
    assert_eq!((online.faction(), online.pool_codes(Side::Allies).len()), ("soviet", 2));
    // The army looked at stays while the server still has it.
    online.look_at_army(usize::from(army("british")));
    online.follow_party(&member("soviet", &["soviet", "aef", "british"]), Some(&both), false);
    assert_eq!((online.faction(), online.pool_codes(Side::Allies).len()), ("british", 3));
    online.follow_party(&member("aef", &[]), Some(&both), false);
    assert_eq!((online.faction(), online.pool_of(Side::Allies)), ("aef", vec![usize::from(army("aef"))]));
    // Over to the other side, and an army nobody knows is nothing.
    online.follow_party(&member("german", &["german", "italian"]), None, false);
    assert_eq!((online.faction(), online.ticked_codes()), ("german", vec!["german".to_string()]));
}

#[test]
fn a_search_line_names_one_army_and_counts_several() {
    let short = |codes: &[&str]| armies_in_short(&codes.iter().map(ToString::to_string).collect::<Vec<_>>());
    assert_eq!(short(&["soviet"]), ["Soviet"]);
    assert_eq!(short(&["german", "west_german", "aef"]), ["Random Axis (2)", "USF"]);
    assert_eq!(short(&["soviet", "german", "aef", "british"]), ["Random Allies (3)", faction_label("german")]);
    assert!(short(&[]).is_empty());
}

/// The War Room as the game runs it, with the wordiest maps of all four queues.
pub(crate) fn war_room(w: f32, h: f32, online: OnlineState) -> App {
    let mm = matchmaker();
    let mut app = ui_app(w, h);
    let mut state = lobby(&mm);
    state.player_name = "Oberstleutnant Wolfgang Longname".into();
    state.identity = Some(Arc::new(poz2_net::PlayerIdentity::generate().unwrap()));
    app.insert_resource(state).insert_resource(online);
    app.insert_resource(crate::lobby::GameOptions::default()).init_resource::<crate::lobby::veto_modal::VetoThumbCache>();
    app.add_plugins(UiThemePlugin);
    app.add_systems(Startup, |mut commands: Commands| {
        let node = Node { width: Val::Percent(100.0), height: Val::Percent(100.0), ..default() };
        commands.spawn(node).with_children(spawn_online_modals);
    });
    app.add_systems(Startup, crate::lobby::search_bar::spawn_search_bar);
    app.add_systems(
        Update,
        (
            crate::lobby::search_bar::sync_search_bar,
            crate::lobby::search_bar::make_room,
            sync_online_ui,
            crate::lobby::war_room::dress_war_room,
            crate::lobby::war_room::size_left_rail,
            crate::lobby::veto_modal::load_veto_thumbs,
            crate::lobby::veto_modal::dress_veto_modal,
            crate::party_and_ladder::sync_sheets,
            crate::lobby::friends_ui::sync_friends,
            crate::lobby::fit_lobby_button_labels,
        )
            .chain(),
    );
    settle(&mut app);
    app
}

/// Four sizes, both sides, and every queue counted.
pub(crate) fn full_search() -> OnlineState {
    let mut online = OnlineState::default();
    stage_automatch_demo(&mut online);
    online.queue = None;
    online.am_status = "Pick your sizes and armies, then find a match.".into();
    online.am_extra_modes = TeamSize::AUTOMATCH[1..].to_vec();
    online.am_both_sides = true;
    online.am_other_faction = usize::from(army("west_german"));
    online.am_ticked = (0..LADDER_FACTIONS.len()).collect();
    online.veto_tab = TeamSize::FourVFour;
    online.am_vetoes = [(TeamSize::FourVFour, online.veto_pool().into_iter().take(3).collect())].into();
    online.queue_pulse = TeamSize::AUTOMATCH
        .into_iter()
        .zip(1..)
        .map(|(mode, n)| ModeQueueCount { mode, allied: 10 * n, axis: 10 * n + 1, flex: 10 * n + 2 })
        .collect();
    online
}

/// The ranks of the AI with the longest name there is.
fn longest_ranks() -> AiLevels {
    let ranks = AiLevels::span(12, 14).with(AiLevels::bracket(0)).with(AiLevels::bracket(3));
    assert_eq!(ranks.label(), "Ranks 1\u{2013}5, 12\u{2013}14, 16\u{2013}20");
    ranks
}

fn link(online: &mut OnlineState) {
    online.auth.finished(AuthState::Verified { steam_linked: true, global_elo: 1642.0 });
    online.my_card = Some(PlayerCard { verified: true, steam_linked: true, global_elo: 1642.0, ..PlayerCard::default() });
}

pub(crate) fn button_of(app: &mut App, kind: M78Button) -> Entity {
    let all = with::<M78Button>(app);
    let here = |e: &Entity| app.world().get::<M78Button>(*e) == Some(&kind) && rect_of(app.world(), *e).is_some();
    all.into_iter().find(here).unwrap_or_else(|| panic!("{kind:?} is not on screen"))
}

pub(crate) fn line_of(app: &mut App, role: M78Text) -> String {
    let e = with::<M78Text>(app).into_iter().find(|e| app.world().get::<M78Text>(*e) == Some(&role)).expect("the line");
    app.world().get::<Text>(e).unwrap().0.clone()
}

/// In the theme `id`, as the Options would set it.
pub(crate) fn wear(app: &mut App, id: UiThemeId) {
    app.world_mut().resource_mut::<crate::lobby::GameOptions>().ui_theme = id;
    settle(app);
    assert_eq!(app.world().resource::<UiTheme>().id, id);
}

fn rail_of(app: &mut App, which: Rail) -> Rect {
    let rail = with::<Rail>(app).into_iter().find(|e| app.world().get(*e) == Some(&which)).unwrap();
    rect_of(app.world(), rail).expect("the rail")
}

/// Every caption and button of a rail stands inside it, whatever has to fit.
fn rails_hold_what_is_in_them(app: &mut App, what: &str) {
    for which in [Rail::Search, Rail::Launch] {
        let rail = rail_of(app, which);
        let root = with::<Rail>(app).into_iter().find(|e| app.world().get(*e) == Some(&which)).unwrap();
        let mut inside: Vec<Entity> = app.world().get::<Children>(root).unwrap().to_vec();
        while let Some(e) = inside.pop() {
            inside.extend(app.world().get::<Children>(e).into_iter().flatten());
            let Some(rect) = rect_of(app.world(), e) else { continue };
            // Paper lies under all of the rail; the rest keeps off its foot.
            let foot = if app.world().get::<Paper>(e).is_some() { 0.0 } else { 8.0 };
            assert!(rect.max.y <= rail.max.y - foot && rect.min.y >= rail.min.y, "{what}: {rect:?} out of {which:?} {rail:?}");
            assert!(rect.max.x <= rail.max.x && rect.min.x >= rail.min.x, "{what}: {rect:?} out of {which:?} {rail:?}");
        }
    }
}

/// A rail at either edge and the wallpaper between them, everything inside the window and nothing
/// over anything, before, during and after a search, linked or not.
fn the_war_room_fits((w, h): (f32, f32), scale: HudScale) {
    for (linked, friends, party) in [(false, 0, 0), (true, 30, 0), (true, 30, 4)] {
        let mut online = full_search();
        if linked {
            link(&mut online);
        }
        stage_friends(&mut online, friends);
        if party > 0 {
            stage_party(&mut online, party);
        }
        let mut app = war_room(w, h, online);
        app.world_mut().resource_mut::<UiScale>().0 = ui_scale_for(Vec2::new(w, h), scale, false);
        settle(&mut app);
        let what = format!("{w}x{h} {scale:?}, linked {linked}, {friends} friends, party of {party}");
        check_layout(&mut app, &what);
        rails_hold_what_is_in_them(&mut app, &what);
        let (left, right) = (rail_of(&mut app, Rail::Search), rail_of(&mut app, Rail::Launch));
        let screen = w / app.world().resource::<UiScale>().0;
        assert!(left.min.x < 24.0 && screen - right.max.x < 24.0, "{what}: at the edges");
        let clear = if scale == HudScale::Auto { 0.35 } else { 0.25 };
        assert!(right.min.x - left.max.x > screen * clear, "{what}: the wallpaper between {left:?} and {right:?}");
        for i in 0..3 {
            for role in [M78Text::AmCommander(i), M78Text::AmBulletin(i)] {
                let line = line_of(&mut app, role);
                assert!(!line.is_empty() && !line.contains('\u{2026}') && !line.ends_with("..."), "{what}: {line:?}");
            }
        }
        {
            let mut online = app.world_mut().resource_mut::<OnlineState>();
            online.am_since = Some(Instant::now());
            search_begins(&mut online);
            online.queue = Some(QueueStatus {
                mode: TeamSize::FourVFour,
                faction: "aef".into(),
                position: 3,
                queued: 12,
                waited_ms: 95_000,
                search_range: 250.0,
            });
            online.am_notice = Some(("Match aborted (Boris left) \u{2014} returned to priority queue, 0 Elo lost".into(), true));
        }
        check_layout(&mut app, &format!("{what}, searching"));
        rails_hold_what_is_in_them(&mut app, &format!("{what}, searching"));
        // The most there can be on either rail.
        {
            let mut online = app.world_mut().resource_mut::<OnlineState>();
            online.am_also_ai = true;
            online.am_ai_levels = longest_ranks();
            online.searching_for.vs_ai = Some(online.am_ai_levels.stand_in());
            online.searching_for.ai_level_mask = online.am_ai_levels;
            assert!(online.can_launch_with_ai() && online.am_notice.is_some());
        }
        settle(&mut app);
        if party == 0 {
            button_of(&mut app, M78Button::AmLaunchNow);
        }
        for id in UiThemeId::ALL {
            wear(&mut app, id);
            check_layout(&mut app, &format!("{what}, searching for the AI too, {id:?}"));
            rails_hold_what_is_in_them(&mut app, &format!("{what}, searching for the AI too, {id:?}"));
        }
    }
}

#[test]
fn the_war_room_fits_1280x720() {
    the_war_room_fits(SIZES[0], HudScale::Auto);
}

#[test]
fn the_war_room_fits_1920x1080() {
    the_war_room_fits(SIZES[1], HudScale::Auto);
}

#[test]
fn the_war_room_fits_2560x1440() {
    the_war_room_fits(SIZES[2], HudScale::Auto);
}

#[test]
fn the_war_room_fits_3840x2160() {
    the_war_room_fits(SIZES[3], HudScale::Auto);
}

/// The lowest canvas a menu gets in the smallest window.
#[test]
fn the_war_room_fits_1280x720_at_the_largest_scale() {
    the_war_room_fits(SIZES[0], HudScale::P175);
}

/// Just high enough for the large portraits and the whole ladder.
#[test]
fn the_war_room_fits_where_it_gets_roomy() {
    the_war_room_fits((1600.0, 881.0), HudScale::Auto);
}

/// The longest name of an army leaves room for what stands beside it.
#[test]
fn the_loadout_of_every_army_stays_in_its_rail() {
    for (i, code) in LADDER_FACTIONS.into_iter().enumerate() {
        for both in [true, false] {
            let mut online = full_search();
            (online.am_both_sides, online.am_faction) = (both, i);
            let other = if Side::of(code) == Side::Allies { "west_german" } else { "aef" };
            online.am_other_faction = usize::from(army(other));
            if !both {
                online.am_ticked.clear();
            }
            let mut app = war_room(1920.0, 1080.0, online);
            rails_hold_what_is_in_them(&mut app, &format!("{code}, both sides {both}"));
        }
    }
}

/// What is chosen cannot be mistaken: a bright crest over a brass line, named beside the side.
#[test]
fn the_chosen_armies_are_marked_and_named() {
    let mut online = full_search();
    online.am_ticked.clear();
    let mut app = war_room(1920.0, 1080.0, online);
    assert_eq!(line_of(&mut app, M78Text::AmSelected(Side::Allies)), "Selected: USF");
    assert_eq!(line_of(&mut app, M78Text::AmSelected(Side::Axis)), "Selected: OKW");
    for (i, code) in LADDER_FACTIONS.into_iter().enumerate() {
        let kind = M78Button::AmFaction(i as u8);
        let on = ["aef", "west_german"].contains(&code);
        let card = button_of(&mut app, kind);
        assert_eq!(plate_of(&app, card), None, "{code}: no plate, only the line");
        let line = app.world().get::<BorderColor>(card).unwrap().top;
        assert_eq!(line.alpha() > 0.9, on, "{code}: {line:?}");
    }
    // The riveted theme gives the steel its plates back, and another takes them off again.
    let find = button_of(&mut app, M78Button::AmFind);
    wear(&mut app, UiThemeId::ClassicGunmetal);
    assert_eq!(plate_of(&app, find), Some(Plate::SteelBrass));
    wear(&mut app, UiThemeId::SmokedMinimal);
    assert_eq!(plate_of(&app, find), None);
    // Several armies of a side: as many as the match draws from, and a kit button for each.
    let kits = |app: &mut App| -> Vec<u8> {
        let shown = with::<M78Button>(app).into_iter().filter(|e| rect_of(app.world(), *e).is_some());
        let mut kits: Vec<u8> = shown
            .filter_map(|e| match app.world().get(e) {
                Some(M78Button::AmKit(i)) => Some(*i),
                _ => None,
            })
            .collect();
        kits.sort_unstable();
        kits
    };
    let mut state = LobbyState::new(Vec::new(), "maps/test.sgb", true);
    let mut press = |app: &mut App, b| {
        apply_online_button(&mut app.world_mut().resource_mut::<OnlineState>(), &mut state, b);
        settle(app);
    };
    let (soviet, aef, british) = (army("soviet"), army("aef"), army("british"));
    assert_eq!(kits(&mut app), [aef, army("west_german")]);
    press(&mut app, M78Button::AmFaction(soviet));
    assert_eq!(line_of(&mut app, M78Text::AmSelected(Side::Allies)), "Random (2)");
    assert_eq!(line_of(&mut app, M78Text::AmSelected(Side::Axis)), "Selected: OKW");
    press(&mut app, M78Button::AmFaction(british));
    assert_eq!(line_of(&mut app, M78Text::AmSelected(Side::Allies)), "Random (3)");
    assert_eq!(kits(&mut app).len(), 4);
    for i in [soviet, british] {
        press(&mut app, M78Button::AmFaction(i));
    }
    assert_eq!(line_of(&mut app, M78Text::AmSelected(Side::Allies)), "Selected: USF");
    // One side off: its label says so, and one army needs no buttons to tell kits apart.
    press(&mut app, M78Button::AmSide(Side::Axis));
    assert_eq!(line_of(&mut app, M78Text::AmSelected(Side::Axis)), "Not searching");
    assert_eq!(kits(&mut app), Vec::<u8>::new());
}

/// A card of the loadout says everything about what is on it while the pointer rests there.
#[test]
fn a_bulletin_explains_itself_under_the_pointer() {
    use crate::lobby::hints::{Hint, HintSheet, show_hints};
    use crate::lobby::war_room::{BOOK_HINT, WarCard};
    for (w, h) in SIZES {
        let mut app = war_room(w, h, full_search());
        app.add_systems(PostUpdate, show_hints.after(bevy::ui::UiSystems::Stack));
        settle(&mut app);
        assert!(with::<HintSheet>(&mut app).is_empty());
        let card = |app: &mut App, which| {
            with::<WarCard>(app).into_iter().find(|e| app.world().get(*e) == Some(&WarCard(which))).unwrap()
        };
        let commander = card(&mut app, 0);
        assert_eq!(app.world().get::<Hint>(commander), Some(&Hint::default()), "a commander has a card of their own");
        let book = with::<Hint>(&mut app).into_iter().find(|e| app.world().get::<Hint>(*e).unwrap().body == BOOK_HINT);
        for e in [card(&mut app, 3), card(&mut app, 5), book.expect("the Encyclopedia's button")] {
            let said = app.world().get::<Hint>(e).unwrap().clone();
            // Not whole frames: without a cursor there, Bevy's focus pass takes the hover away.
            app.world_mut().entity_mut(e).insert(Interaction::Hovered);
            (0..4).for_each(|_| app.world_mut().run_schedule(PostUpdate));
            let sheet = with::<HintSheet>(&mut app)[0];
            let texts = app.world().get::<Children>(sheet).unwrap().iter();
            let lines: Vec<String> = texts.map(|t| app.world().get::<Text>(t).unwrap().0.clone()).collect();
            assert!(lines.contains(&said.body), "{lines:?}");
            let (rect, control) = (rect_of(app.world(), sheet).unwrap(), rect_of(app.world(), e).unwrap());
            let screen = Rect::from_corners(Vec2::ZERO, Vec2::new(w, h) / app.world().resource::<UiScale>().0);
            assert!(screen.contains(rect.min) && screen.contains(rect.max), "{w}x{h}: {rect:?}");
            assert!(!overlap(rect, control), "{w}x{h}: {rect:?} over {control:?}");
            app.world_mut().entity_mut(e).insert(Interaction::None);
            settle(&mut app);
        }
        assert!(with::<HintSheet>(&mut app).is_empty());
    }
}

/// What a bracket of ranks has to say leaves the ranks under it in sight.
#[test]
fn the_hint_of_a_bracket_keeps_off_its_ranks() {
    use crate::lobby::hints::{HintSheet, show_hints};
    for (w, h) in SIZES {
        let mut online = full_search();
        online.am_also_ai = true;
        let mut app = war_room(w, h, online);
        app.add_systems(PostUpdate, show_hints.after(bevy::ui::UiSystems::Stack));
        settle(&mut app);
        let bracket = button_of(&mut app, M78Button::AmAiBracket(3));
        app.world_mut().entity_mut(bracket).insert(Interaction::Hovered);
        (0..4).for_each(|_| app.world_mut().run_schedule(PostUpdate));
        let sheet = with::<HintSheet>(&mut app)[0];
        let sheet = rect_of(app.world(), sheet).unwrap();
        for rank in 1..=20 {
            let mark = button_of(&mut app, M78Button::AmAiRank(rank));
            let mark = rect_of(app.world(), mark).unwrap();
            assert!(!overlap(sheet, mark), "{w}x{h}: {sheet:?} over rank {rank}, {mark:?}");
        }
    }
}

/// Who has linked Steam is shown a badge; the button is for everybody else.
#[test]
fn a_linked_player_sees_a_badge_and_no_link_button() {
    let there = |app: &mut App, kind: M78Button| {
        with::<M78Button>(app).into_iter().any(|e| app.world().get(e) == Some(&kind) && rect_of(app.world(), e).is_some())
    };
    let mut app = war_room(1920.0, 1080.0, full_search());
    assert!(there(&mut app, M78Button::LinkSteam));
    let mut online = full_search();
    link(&mut online);
    online.my_card.as_mut().unwrap().best_position = Some(1);
    let mut app = war_room(1920.0, 1080.0, online);
    assert!(!there(&mut app, M78Button::LinkSteam) && !there(&mut app, M78Button::AmRefresh));
    assert_eq!(line_of(&mut app, M78Text::AmBadge), "\u{2605} Oberstleutnant Wolfgang Longname \u{b7} Verified");
    // The standing beside it says the rest.
    assert!(line_of(&mut app, M78Text::AmPosition).starts_with('#') && line_of(&mut app, M78Text::AmStanding).contains(" ELO"));
}

#[test]
fn the_pulse_shows_every_queue_as_the_server_counts_it() {
    let mut app = war_room(1920.0, 1080.0, full_search());
    for (row, tens) in (0..4u8).zip([10, 20, 30, 40]) {
        for col in 0..3u8 {
            assert_eq!(line_of(&mut app, M78Text::AmPulse { row, col }), (tens + u32::from(col)).to_string());
        }
    }
    let pulses: Vec<Rect> = with::<M78Text>(&mut app)
        .into_iter()
        .filter(|e| matches!(app.world().get(*e), Some(M78Text::AmPulse { .. })))
        .filter_map(|e| rect_of(app.world(), e))
        .collect();
    assert_eq!(pulses.len(), 12);
    for (i, a) in pulses.iter().enumerate() {
        assert!(pulses[i + 1..].iter().all(|b| !overlap(*a, *b)));
    }
    // A server of before the count: nothing is made up.
    app.world_mut().resource_mut::<OnlineState>().queue_pulse.clear();
    settle(&mut app);
    assert_eq!(line_of(&mut app, M78Text::AmPulse { row: 0, col: 0 }), "-");
}

/// Where the parts of the left rail stand: its tabs, heads and the squad's buttons, by kind.
fn rail_parts(app: &mut App) -> Vec<(String, Rect)> {
    use crate::party_and_ladder::SocialText;
    let mut found = Vec::new();
    for e in with::<M78Button>(app) {
        let kind = *app.world().get::<M78Button>(e).unwrap();
        if matches!(kind, M78Button::AmMode(_) | M78Button::AmOpponents(_) | M78Button::AmSide(_)) {
            found.push((format!("{kind:?}"), e));
        }
    }
    let count = |app: &App, e: Entity| app.world().get::<SocialText>(e) == Some(&SocialText::SquadCount);
    found.extend(with::<SocialText>(app).into_iter().filter(|e| count(app, *e)).map(|e| ("the squad".to_string(), e)));
    let left = rail_of(app, Rail::Search);
    let places = found.into_iter().filter_map(|(name, e)| Some((name, rect_of(app.world(), e)?)));
    let mut places: Vec<_> = places.filter(|(_, rect)| left.contains(rect.center())).collect();
    // The world hands them out in no order of its own.
    places.sort_by(|a, b| a.0.cmp(&b.0));
    places
}

/// A large window has a large rail: wide crests, tabs that can be read from afar. A small one has
/// what fits.
#[test]
fn the_left_rail_grows_with_the_window() {
    use crate::lobby::war_room::ArmyStrip;
    let measure = |w: f32, h: f32| {
        let mut app = war_room(w, h, full_search());
        let part = |app: &mut App, name: &str| rail_parts(app).into_iter().find(|(part, _)| part == name).unwrap().1;
        let card = button_of(&mut app, M78Button::AmFaction(0));
        let strips = with::<ArmyStrip>(&mut app).len();
        assert_eq!(strips, 2);
        let rail = rail_of(&mut app, Rail::Search);
        let squad = part(&mut app, "the squad");
        assert!(rail.max.y - squad.max.y < 60.0, "{w}x{h}: the squad stands at the foot, {squad:?} in {rail:?}");
        (rail.width(), part(&mut app, "AmMode(0)").height(), rect_of(app.world(), card).unwrap().width())
    };
    let (small, large) = (measure(1280.0, 720.0), measure(1920.0, 1080.0));
    assert!(large.0 > small.0 * 1.2 && large.1 > small.1 * 1.3 && large.2 > small.2 * 1.25, "{small:?}, {large:?}");
    let same = measure(2560.0, 1440.0);
    assert!((same.0 - large.0).abs() < 1.0 && (same.1 - large.1).abs() < 1.0, "{same:?}");
    // High enough, and yet too narrow for it beside the other rail.
    assert!((measure(1280.0, 1024.0).0 - small.0).abs() < 1.0);
}

/// More armies on a side than there are: they wrap into the room over the squad. What stands over
/// them and the squad at the foot stay where they are.
#[test]
fn more_armies_wrap_into_the_room_over_the_squad() {
    use crate::lobby::war_room::{ArmyCrest, ArmyStrip};
    use crate::ui_chrome::Side;
    for (w, h) in SIZES {
        let mut app = war_room(w, h, full_search());
        // With the game's pictures or without, as large as a crest is.
        app.add_systems(Update, (|mut crests: Query<&mut Node, With<ArmyCrest>>| {
            crests.iter_mut().for_each(|mut node| node.display = Display::Flex);
        }).after(crate::lobby::war_room::dress_war_room));
        settle(&mut app);
        let before = rail_parts(&mut app);
        let strip = with::<ArmyStrip>(&mut app).into_iter().find(|e| app.world().get(*e) == Some(&ArmyStrip(Side::Axis))).unwrap();
        let card = button_of(&mut app, M78Button::AmFaction(army("german")));
        let size = app.world().get::<Node>(card).unwrap().clone();
        let high = rect_of(app.world(), card).unwrap().height();
        for _ in 0..4 {
            let more = Node { height: Val::Px(high), ..size.clone() };
            app.world_mut().spawn((more, ChildOf(strip)));
        }
        settle(&mut app);
        assert_eq!(rail_parts(&mut app), before, "{w}x{h}");
        rails_hold_what_is_in_them(&mut app, &format!("{w}x{h}, six armies on a side"));
        let mut rows: Vec<i32> = app.world().get::<Children>(strip).unwrap().iter().map(|e| rect_of(app.world(), e).unwrap().min.y as i32).collect();
        assert_eq!(rows.iter().filter(|y| **y == rows[0]).count(), 4, "{w}x{h}: four beside each other");
        rows.dedup();
        assert_eq!(rows.len(), 2, "{w}x{h}");
        let squad = before.iter().find(|(name, _)| name == "the squad").unwrap().1;
        assert!(rect_of(app.world(), strip).unwrap().max.y < squad.min.y, "{w}x{h}");
    }
}

/// The levels of the AI come into a place kept for them.
#[test]
fn asking_for_the_ai_moves_nothing_in_the_rail() {
    for (w, h) in SIZES {
        let mut online = full_search();
        (online.am_also_ai, online.am_vs_ai) = (false, false);
        let mut app = war_room(w, h, online);
        let before = rail_parts(&mut app);
        assert!(before.len() >= 9, "{before:?}");
        app.world_mut().resource_mut::<OnlineState>().am_also_ai = true;
        settle(&mut app);
        // Each bracket stands over its own five ranks, which are large enough to hit.
        for at in 0..4u8 {
            let bracket = button_of(&mut app, M78Button::AmAiBracket(at));
            let bracket = rect_of(app.world(), bracket).unwrap();
            for rank in 5 * at + 1..=5 * at + 5 {
                let mark = button_of(&mut app, M78Button::AmAiRank(rank));
                let mark = rect_of(app.world(), mark).unwrap();
                assert!(mark.min.x > bracket.min.x - 1.5 && mark.max.x < bracket.max.x + 1.5, "{w}x{h}: {rank}: {mark:?} under {bracket:?}");
                assert!(mark.min.y >= bracket.max.y && mark.width() > 17.0 && mark.height() > 20.0, "{w}x{h}: {rank}: {mark:?}");
            }
        }
        assert_eq!(rail_parts(&mut app), before, "{w}x{h}");
        // Nor does any choice of them, as long as its name gets.
        for levels in [AiLevels::only(20), AiLevels::span(18, 20), longest_ranks()] {
            app.world_mut().resource_mut::<OnlineState>().am_ai_levels = levels;
            settle(&mut app);
            assert_eq!(line_of(&mut app, M78Text::AmAiLevel), levels.label());
            assert_eq!(rail_parts(&mut app), before, "{w}x{h}");
        }
    }
}

/// Every army is told by its retail crest over its name on one line, clear of each other; without
/// the game's pictures the name stands alone.
#[test]
fn every_army_wears_its_crest() {
    use crate::gui::UiIconBank;
    use crate::lobby::war_room::ArmyCrest;
    let retail = crate::ui_chrome_tests::retail().is_some();
    for (w, h) in SIZES {
        let mut online = full_search();
        online.am_ticked.clear();
        online.am_both_sides = false;
        let mut app = war_room(w, h, online);
        for pictures in [true, false] {
            if !pictures {
                app.insert_resource(UiIconBank::default());
                settle(&mut app);
                check_layout(&mut app, &format!("{w}x{h}, no pictures"));
            }
            let crest = |app: &mut App, which: ArmyCrest| {
                with::<ArmyCrest>(app).into_iter().find(|e| app.world().get(*e) == Some(&which)).unwrap()
            };
            let mut worn = Vec::new();
            for (i, code) in LADDER_FACTIONS.into_iter().enumerate() {
                let kind = M78Button::AmFaction(i as u8);
                let card = button_of(&mut app, kind);
                let card = rect_of(app.world(), card).unwrap();
                let role = M78Text::AmFactionName(i as u8);
                let name = with::<M78Text>(&mut app).into_iter().find(|e| app.world().get(*e) == Some(&role)).unwrap();
                assert_eq!(app.world().get::<Text>(name).unwrap().0, faction_label(code));
                let name = rect_of(app.world(), name).expect("the name");
                assert!(name.height() < 30.0, "{w}x{h}: {code} on one line, {name:?}");
                assert!(card.contains(name.min) && card.contains(name.max), "{w}x{h}: {name:?} in {card:?}");
                let badge = crest(&mut app, ArmyCrest::Card(i as u8));
                let place = rect_of(app.world(), badge);
                assert_eq!(place.is_some(), retail && pictures, "{w}x{h}: {code}");
                let Some(place) = place else { continue };
                assert!(!overlap(place, name) && card.contains(place.min) && card.contains(place.max), "{w}x{h}: {code} {place:?}");
                let image = app.world().get::<ImageNode>(badge).unwrap();
                let picked = code == "aef";
                assert_eq!(image.color.alpha() > 0.9, picked, "{code}: the others step back");
                worn.push(image.image.clone());
            }
            if retail && pictures {
                let title = crest(&mut app, ArmyCrest::Title);
                let shown = app.world().get::<ImageNode>(title).unwrap().image.clone();
                assert_eq!(Some(&shown), worn.get(app.world().resource::<OnlineState>().am_faction), "the kit's army");
                worn.sort_by_key(|image| format!("{image:?}"));
                worn.dedup();
                assert_eq!(worn.len(), LADDER_FACTIONS.len(), "five armies, five crests");
            }
        }
    }
}
