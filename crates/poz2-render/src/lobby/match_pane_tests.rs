//! The Match Lobby at every window size: the pane that never moves, the utility bar, the seats
//! with their corner arrows, and the Match Rules sheet over it all.

use poz2_net::MapSides;

use super::*;
use crate::party_and_ladder::tests::SIZES;
use crate::ui_chrome::Arrow;
use crate::ui_chrome_tests::{cut_texts, flat_boxes, lobby_app, overlap, rect_of, shown, with};

/// The lobby with `per_team` seats taken in each team.
fn match_lobby(w: f32, h: f32, per_team: usize) -> App {
    let mut app = lobby_app(w, h);
    app.add_systems(Update, (sync_rules_card, sync_lobby_sidebar_width, sync_start_warning).chain().after(handle_lobby_ui_and_network));
    {
        let mut state = app.world_mut().resource_mut::<LobbyState>();
        resize_slots(&mut state.lobby, 2 * per_team, "Player");
        for _ in 1..per_team {
            add_cpu(&mut state, 0);
            add_cpu(&mut state, 1);
        }
        state.open = true;
    }
    settle(&mut app);
    app
}

fn settle(app: &mut App) {
    for _ in 0..6 {
        app.update();
    }
}

fn state(app: &mut App) -> Mut<'_, LobbyState> {
    app.world_mut().resource_mut::<LobbyState>()
}

fn button(app: &mut App, kind: LobbyButton) -> Option<Rect> {
    let e = with::<LobbyButton>(app).into_iter().find(|e| app.world().get::<LobbyButton>(*e) == Some(&kind));
    rect_of(app.world(), e.unwrap_or_else(|| panic!("{kind:?} was never spawned")))
}

fn one<T: Component>(app: &mut App) -> Rect {
    let all: Vec<Rect> = with::<T>(app).into_iter().filter_map(|e| rect_of(app.world(), e)).collect();
    assert_eq!(all.len(), 1, "{}", std::any::type_name::<T>());
    all[0]
}

fn screen(app: &mut App) -> Rect {
    let size = app.world_mut().query::<&Window>().single(app.world()).unwrap().size();
    Rect::from_corners(Vec2::ZERO, size / app.world().resource::<UiScale>().0)
}

#[test]
fn the_pane_and_the_utility_bar_stand_at_every_window_size() {
    for (w, h) in SIZES {
        for per_team in [1, 4] {
            let mut app = match_lobby(w, h, per_team);
            let what = format!("{w}x{h}, {per_team} a side");
            let window = screen(&mut app);
            let pane = one::<LobbySidebar>(&mut app);
            let bar = one::<LobbyUtilityBar>(&mut app);
            let map = with::<LobbyMapFrame>(&mut app)
                .into_iter()
                .filter(|e| app.world().get::<LobbyMapFrame>(*e).unwrap().sidebar)
                .find_map(|e| rect_of(app.world(), e))
                .expect("the map");
            let [change, rules, start] = [LobbyButton::OpenMap, LobbyButton::OpenRules, LobbyButton::Start]
                .map(|b| button(&mut app, b).unwrap_or_else(|| panic!("{what}: {b:?}")));
            for part in [pane, bar] {
                assert!(window.contains(part.min) && window.contains(part.max), "{what}: {part:?}");
            }
            for part in [change, map, rules, start] {
                assert!(pane.contains(part.min) && pane.contains(part.max), "{what}: {part:?} outside {pane:?}");
            }
            assert!(change.max.y <= map.min.y && map.max.y <= rules.min.y && rules.max.y <= start.min.y, "{what}");
            // The card of the rules lies right under the map.
            let card = one::<rules_card::RulesCard>(&mut app);
            assert!(card.contains(rules.min) && card.contains(rules.max), "{what}: {rules:?} in {card:?}");
            assert!((0.0..12.0).contains(&(card.min.y - map.max.y)) && card.max.y <= start.min.y, "{what}: {card:?}");
            // The bar closes the left side: under the teams, never beside the pane's edge.
            assert!(bar.max.x <= pane.min.x && (bar.min.x - one::<LobbyRosterArea>(&mut app).min.x).abs() < 1.0, "{what}: {bar:?}");
            for column in with::<LobbyRosterColumn>(&mut app) {
                assert!(rect_of(app.world(), column).unwrap().max.y <= bar.min.y, "{what}");
            }
            assert_eq!(button(&mut app, LobbyButton::Resume), None, "{what}: there is no match to go back to");
            assert_eq!(cut_texts(&mut app), Vec::<String>::new(), "{what}");
            assert_eq!(flat_boxes(&mut app), Vec::<String>::new(), "{what}");
        }
    }
}

/// Team 1's arrow points right from the right corner, Team 2's left from the left corner.
#[test]
fn a_small_arrow_in_the_corner_points_to_the_other_team() {
    for (w, h) in SIZES {
        let mut app = match_lobby(w, h, 2);
        for team in [0, 1, 0] {
            // The computers have none; the player's is on whichever card is theirs.
            let mine = local_slot_index(&state(&mut app));
            assert_eq!(state(&mut app).lobby.slots[mine].team, team);
            let arrow = button(&mut app, LobbyButton::Team(mine as u8)).expect("the arrow");
            let card = with::<LobbySlotRow>(&mut app)
                .into_iter()
                .filter_map(|e| rect_of(app.world(), e))
                .find(|card| card.contains(arrow.center()))
                .expect("its card");
            assert!(arrow.width() <= 40.0 && arrow.height() <= 40.0, "{arrow:?}");
            assert!(arrow.min.y - card.min.y < 16.0, "{w}x{h}: at the top of {card:?}: {arrow:?}");
            let (near, far) = (arrow.min.x - card.min.x, card.max.x - arrow.max.x);
            assert!(if team == 1 { near < 16.0 } else { far < 16.0 }, "{w}x{h}, team {team}: {arrow:?} in {card:?}");
            let points: Vec<bool> = with::<Arrow>(&mut app)
                .into_iter()
                .filter(|e| rect_of(app.world(), *e).is_some_and(|r| arrow.contains(r.center())))
                .map(|e| app.world().get::<Arrow>(e).unwrap().left)
                .collect();
            assert_eq!(points, [team == 1], "team {team}");
            apply_button(&mut state(&mut app), LobbyButton::Team(mine as u8));
            settle(&mut app);
        }
    }
}

/// Opposing armies in one team: a warning stands over Start until it is put right.
#[test]
fn a_clash_of_armies_is_written_over_start() {
    for (w, h) in SIZES {
        let mut app = match_lobby(w, h, 2);
        let warning = |app: &mut App| {
            let e = with::<LobbyStartWarning>(app)[0];
            rect_of(app.world(), e)
        };
        assert_eq!(warning(&mut app), None);
        edit_slot(&mut state(&mut app), 0, SlotEdit::Faction(Faction::Okw));
        settle(&mut app);
        let plate = warning(&mut app).expect("the warning");
        let start = button(&mut app, LobbyButton::Start).unwrap();
        assert!(plate.max.y <= start.min.y && plate.height() > 20.0, "{w}x{h}: {plate:?} over {start:?}");
        assert!(one::<LobbySidebar>(&mut app).contains(start.max), "{w}x{h}: Start is not pushed out");
        assert_eq!(cut_texts(&mut app), Vec::<String>::new(), "{w}x{h}");
        edit_slot(&mut state(&mut app), 0, SlotEdit::Faction(Faction::British));
        settle(&mut app);
        assert_eq!(warning(&mut app), None);
    }
}

/// Two sections side by side, every rule in the window, nothing over anything.
#[test]
fn the_match_rules_open_as_a_sheet_of_two_sections() {
    for (w, h) in SIZES {
        let mut app = match_lobby(w, h, 1);
        apply_button(&mut state(&mut app), LobbyButton::OpenRules);
        settle(&mut app);
        let (window, sheet) = (screen(&mut app), one::<LobbyRulesPanel>(&mut app));
        assert!(window.contains(sheet.min) && window.contains(sheet.max), "{w}x{h}: {sheet:?}");
        let mut rows: Vec<Rect> = with::<LobbyRuleRow>(&mut app)
            .into_iter()
            .filter(|e| shown(app.world(), *e))
            .filter_map(|e| rect_of(app.world(), e))
            .collect();
        assert!(rows.len() >= 8, "{w}x{h}: {}", rows.len());
        rows.extend([LobbyButton::ResetRules, LobbyButton::CloseRules].map(|b| button(&mut app, b).unwrap()));
        for (i, row) in rows.iter().enumerate() {
            assert!(sheet.contains(row.min) && sheet.contains(row.max), "{w}x{h}: {row:?} outside {sheet:?}");
            assert!(rows[i + 1..].iter().all(|other| !overlap(*row, *other)), "{w}x{h}: {row:?}");
        }
        assert_eq!(cut_texts(&mut app), Vec::<String>::new(), "{w}x{h}");
        apply_button(&mut state(&mut app), LobbyButton::CloseRules);
        settle(&mut app);
        assert!(with::<LobbyRulesPanel>(&mut app).into_iter().all(|e| rect_of(app.world(), e).is_none()));
    }
}

/// The words on the rules card, line by line, and its hover text.
fn card_lines(app: &mut App) -> (Vec<String>, String) {
    use rules_card::RulesCardText;
    let mut lines: Vec<(usize, String)> = Vec::new();
    let mut texts: Vec<(RulesCardText, String)> = Vec::new();
    for e in with::<RulesCardText>(app) {
        if rect_of(app.world(), e).is_some() {
            texts.push((*app.world().get(e).unwrap(), app.world().get::<Text>(e).unwrap().0.clone()));
        }
    }
    texts.sort_by_key(|(role, _)| match role {
        RulesCardText::Title => (0, 0),
        RulesCardText::Name(n) => (n + 1, 0),
        RulesCardText::Value(n) => (n + 1, 1),
    });
    for (role, text) in texts {
        let line = match role {
            RulesCardText::Title => 0,
            RulesCardText::Name(n) | RulesCardText::Value(n) => n + 1,
        };
        match lines.last_mut() {
            Some((n, so_far)) if *n == line => *so_far = format!("{so_far} {text}"),
            _ => lines.push((line, text)),
        }
    }
    let card = with::<rules_card::RulesCard>(app)[0];
    (lines.into_iter().map(|(_, text)| text.trim().to_string()).collect(), app.world().get::<hints::Hint>(card).unwrap().body.clone())
}

/// One line in a standard match, the changes under it otherwise, as far as they fit. Whatever
/// it says, the map stays above it and Start below it, in the pane.
#[test]
fn the_rules_card_lists_what_is_changed_at_every_window_size() {
    for (w, h) in SIZES {
        let mut app = match_lobby(w, h, 4);
        assert_eq!(card_lines(&mut app).0, ["Match Rules: Standard (All Default)"], "{w}x{h}");
        let small = one::<rules_card::RulesCard>(&mut app);
        let check = |app: &mut App, what: &str| {
            let what = format!("{w}x{h}, {what}");
            let (pane, card) = (one::<LobbySidebar>(app), one::<rules_card::RulesCard>(app));
            let map = with::<LobbyMapFrame>(app)
                .into_iter()
                .filter(|e| app.world().get::<LobbyMapFrame>(*e).unwrap().sidebar)
                .find_map(|e| rect_of(app.world(), e))
                .expect("the map");
            let [rules, start] = [LobbyButton::OpenRules, LobbyButton::Start].map(|b| button(app, b).unwrap());
            for part in [map, card, start] {
                assert!(pane.contains(part.min) && pane.contains(part.max), "{what}: {part:?} outside {pane:?}");
            }
            assert!(map.max.y <= card.min.y && card.max.y <= start.min.y && map.width() >= 170.0, "{what}: {map:?} {card:?}");
            assert!(card.contains(rules.min) && card.contains(rules.max), "{what}: {rules:?} in {card:?}");
            let texts: Vec<Rect> = with::<rules_card::RulesCardText>(app).into_iter().filter_map(|e| rect_of(app.world(), e)).collect();
            for (i, text) in texts.iter().enumerate() {
                assert!(card.contains(text.min) && card.contains(text.max), "{what}: {text:?} leaves {card:?}");
                let over = texts[i + 1..].iter().chain([&rules]).find(|t| overlap(*text, **t));
                assert!(over.is_none(), "{what}: {text:?} and {over:?}");
            }
            assert_eq!(cut_texts(app), Vec::<String>::new(), "{what}");
            assert_eq!(flat_boxes(app), Vec::<String>::new(), "{what}");
        };
        state(&mut app).cycle_match_rule(MatchRuleField::VictoryMode);
        settle(&mut app);
        let (lines, _) = card_lines(&mut app);
        assert_eq!(lines.len(), 3, "{lines:?}");
        assert_eq!((lines[0].as_str(), lines[2].as_str()), ("Match Rules: 1 changed", "All other rules default"));
        assert!(lines[1].contains("1000"), "{lines:?}");
        check(&mut app, "one rule");

        for field in MatchRuleField::ALL {
            state(&mut app).cycle_match_rule(field);
        }
        // Whoever joins a host reads these from the lobby: a stranger's words, and long.
        state(&mut app).lobby.active_mods = vec!["a-mod-with-a-long-id@10.20.30".into(); 6];
        settle(&mut app);
        let (lines, all) = card_lines(&mut app);
        let changes = rules_card::lobby_changes(&state(&mut app)).len();
        let whole = lines.len() == changes + 2;
        let more = &lines[lines.len() - 2];
        assert!(whole || (more.starts_with('+') && more.ends_with(" more")), "{w}x{h}: {lines:?}");
        assert!(lines.len() >= if h < 1000.0 { 6 } else { 10 }, "{w}x{h}: {lines:?}");
        assert!(one::<rules_card::RulesCard>(&mut app).height() > small.height() + 60.0);
        for change in rules_card::lobby_changes(&state(&mut app)) {
            assert!(all.contains(&format!("{}: {}", change.name, change.value)), "{} in {all}", change.name);
        }
        check(&mut app, "many rules");

        // The mods as the only change: their line is cut to the card.
        apply_button(&mut state(&mut app), LobbyButton::ResetRules);
        settle(&mut app);
        assert!(card_lines(&mut app).0[1].starts_with("Active Mods: a-mod-with"), "{w}x{h}");
        check(&mut app, "long mods");

        // A server's room, with its chat under the map.
        let mut rules = poz2_sim::MatchRules::lobby_default();
        rules.allow_unit_transfer = !rules.allow_unit_transfer;
        rules.allow_resource_transfer = !rules.allow_resource_transfer;
        rules.walk_in_trenches = !rules.walk_in_trenches;
        rules.qol_helpers_allowed = !rules.qol_helpers_allowed;
        rules.allow_orders_while_paused = !rules.allow_orders_while_paused;
        session_view::project(&mut state(&mut app), &rules_card::tests::room(rules), Some(2));
        settle(&mut app);
        let (lines, _) = card_lines(&mut app);
        assert_eq!(lines[0], "Match Rules: 5 changed", "{w}x{h}");
        assert!(lines[4] == "+2 more" || lines.len() == 7, "{w}x{h}: {lines:?}");
        check(&mut app, "a server's room");
    }
}

/// The filters of the map browser, with a count of three digits on both sources: each on its own
/// ground in the window, no label cut, lit or not.
#[test]
fn the_filters_of_the_map_browser_stand_apart() {
    for (w, h) in SIZES {
        let mut app = match_lobby(w, h, 1);
        {
            let mut state = state(&mut app);
            let map = |n: usize| MapCatalogEntry {
                scenario_path: format!("data/scenarios/mp/community/2p_{n}/2p_{n}.sgb"),
                display_name: format!("Map {n}"),
                max_players: 2,
                is_winter: false,
                lobby_visible: true,
                vp_count: 3,
                fuel_count: 2,
                mun_count: 2,
                minimap_path: None,
            };
            state.catalog = (0..120).map(map).collect();
            for button in [LobbyButton::OpenMap, LobbyButton::ToggleCommunityMaps, LobbyButton::Players(2)] {
                apply_button(&mut state, button);
            }
        }
        settle(&mut app);
        let filters = [0, 2, 4, 6, 8].map(LobbyButton::Players).into_iter().chain([0, 1, 2].map(LobbyButton::Climate));
        let filters = filters.chain([LobbyButton::ToggleCommunityMaps, LobbyButton::ToggleAutomatchMaps]);
        let rects: Vec<Rect> = filters.map(|b| button(&mut app, b).expect("a filter")).collect();
        let window = screen(&mut app);
        for (i, at) in rects.iter().enumerate() {
            assert!(window.contains(at.min) && window.contains(at.max), "{w}x{h}: {at:?}");
            assert!(rects[i + 1..].iter().all(|other| !overlap(*at, *other)), "{w}x{h}: {at:?}");
        }
        assert_eq!(cut_texts(&mut app), Vec::<String>::new(), "{w}x{h}");
        assert_eq!(flat_boxes(&mut app), Vec::<String>::new(), "{w}x{h}");
    }
}

/// Reset puts the lobby's own settings back with the rules.
#[test]
fn reset_takes_every_rule_back() {
    let mut state = LobbyState::new(Vec::new(), "maps/test.sgb", true);
    state.cycle_match_rule(MatchRuleField::VictoryMode);
    state.apply_m41_button(M41LobbyButton::Fog);
    state.apply_m41_button(M41LobbyButton::MapSides);
    assert_eq!(match_rules_sheet::map_sides(&state).0, MapSides::Standard, "after the coin toss");
    assert_eq!(rules_card::lobby_changes(&state).len(), 3);
    apply_button(&mut state, LobbyButton::ResetRules);
    assert!(rules_card::lobby_changes(&state).is_empty());
    assert_eq!(match_rules_sheet::map_sides(&state).0, MapSides::Random);
    assert_eq!(state.active_match_rules(), poz2_sim::MatchRules::lobby_default());
}

/// The side of the map goes round its three settings, and the pins and the launch follow.
#[test]
fn map_sides_reach_the_pins_and_the_match() {
    let mut state = LobbyState::new(Vec::new(), "maps/test.sgb", true);
    for (want, side) in [(MapSides::Standard, 0), (MapSides::Swapped, 1)] {
        state.apply_m41_button(M41LobbyButton::MapSides);
        assert_eq!((match_rules_sheet::map_sides(&state).0, state.local_start_side()), (want, side));
        launch_local_or_host(&mut state);
        let launch = state.pending_launch.take().expect("a launch");
        assert_eq!(launch.lobby.swap_map_sides, side == 1);
        (state.open, state.loading_visible) = (true, false);
    }
    state.apply_m41_button(M41LobbyButton::MapSides);
    assert_eq!(match_rules_sheet::map_sides(&state).0, MapSides::Random);
}

/// Everybody sees the whole map, or nobody: the fog of a networked match stays.
#[test]
fn the_fog_can_only_be_lifted_offline() {
    let mut state = LobbyState::new(Vec::new(), "maps/test.sgb", true);
    assert!(state.m41_button_shown(M41LobbyButton::Fog));
    state.apply_m41_button(M41LobbyButton::Fog);
    assert_eq!(state.m41_text(M41LobbyText::Fog), "Reveal Map");
    state.host_bind_addr = "127.0.0.1:0".into();
    host_match(&mut state);

    assert!(matches!(state.net, NetMode::Host(_)), "{}", state.status_text);
    assert!(!state.m41_button_shown(M41LobbyButton::Fog));
    assert!(rules_card::lobby_changes(&state).iter().all(|change| change.name != "Fog of War"));
}

#[test]
fn resume_is_offered_only_over_an_unfinished_match_of_ones_own() {
    let mut state = LobbyState::new(Vec::new(), "maps/test.sgb", true);
    let offered = |state: &LobbyState| button_style(state, &[], LobbyButton::Resume).2;
    assert!(!offered(&state));
    state.match_behind = true;
    assert!(offered(&state));
    state.host_bind_addr = "127.0.0.1:0".into();
    host_match(&mut state);

    assert!(!offered(&state));
}
