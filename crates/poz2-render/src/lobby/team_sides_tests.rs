//! Lobby tests: any army on either team (BUG-298), the retail loading
//! screen (BUG-298) and the commander card in the lobby (BUG-294).

use super::commander_card::*;
use super::loading_screen::*;
use super::team_sides::*;
use super::*;
use crate::gui::{
    CommanderCardHost, CommanderPreviewIcon, CommanderPreviewPortrait, CommanderPreviewText, commander_preview_of,
};
use bevy::ecs::world::CommandQueue;

fn lobby(players: usize) -> LobbyState {
    let mut state = LobbyState::new(Vec::new(), "maps/test.sgb", true);
    resize_slots(&mut state.lobby, players, "Commander");
    state
}

fn set_army(state: &mut LobbyState, seat: usize, faction: Faction) {
    edit_slot(state, seat, SlotEdit::Faction(faction));
}

fn title(state: &LobbyState, team: u8) -> String {
    role_text(state, &[], LobbyTextRole::TeamTitle(team)).0
}

/// BUG-298: Axis on Team 1 against Allies on Team 2, through the army picker, into the
/// launch and onto the loading screen.
#[test]
fn bug298_axis_plays_on_team_one_and_allies_on_team_two() {
    let mut state = lobby(2);
    assert_eq!((title(&state, 0), title(&state, 1)), ("TEAM 1 (ALLIES)".into(), "TEAM 2 (AXIS)".into()));
    set_army(&mut state, 0, Faction::Okw);
    set_army(&mut state, 1, Faction::British);
    assert_eq!((title(&state, 0), title(&state, 1)), ("TEAM 1 (AXIS)".into(), "TEAM 2 (ALLIES)".into()));
    assert_eq!(team_side(&state.lobby, 0).color(), AXIS);
    assert_eq!(team_side(&state.lobby, 1).color(), ALLIES);
    launch_local_or_host(&mut state);
    let launch = state.pending_launch.as_ref().expect("launch");
    let seats: Vec<_> = launch.lobby.slots.iter().map(|s| (s.team, s.faction_code.as_str())).collect();
    assert_eq!(seats, [(0, Faction::Okw.code()), (1, Faction::British.code())]);
    let left = loading_player(&state, LoadingSeat { team: 0, row: 0 }).expect("left card");
    assert_eq!(left.faction_code, Faction::Okw.code());
}

/// Every army may sit on either team, and a mixed team carries no side.
#[test]
fn bug298_every_army_fits_either_team() {
    for a in Faction::all() {
        for b in Faction::all() {
            let mut state = lobby(2);
            set_army(&mut state, 0, a);
            set_army(&mut state, 1, b);
            assert_eq!(state.lobby.slots[0].faction_code, a.code());
            assert_eq!(state.lobby.slots[1].faction_code, b.code());
            for (team, f) in [(0u8, a), (1, b)] {
                let side = if f.is_allies() { "ALLIES" } else { "AXIS" };
                assert_eq!(title(&state, team), format!("TEAM {} ({side})", team + 1));
            }
        }
    }
    let mut four = lobby(4);
    add_cpu(&mut four, 0);
    set_army(&mut four, 2, Faction::Wehrmacht);
    assert_eq!(title(&four, 0), "TEAM 1");
    assert_eq!(team_side(&four.lobby, 0), TeamSide::Mixed);
}

/// A CPU or a seat added later joins the side its team already plays.
#[test]
fn bug298_new_seats_join_their_teams_side() {
    let mut state = lobby(2);
    set_army(&mut state, 0, Faction::Okw);
    set_army(&mut state, 1, Faction::UsForces);
    resize_slots(&mut state.lobby, 4, "Commander");
    assert_eq!(state.lobby.slots[2].faction_code, Faction::Wehrmacht.code());
    assert_eq!(state.lobby.slots[3].faction_code, Faction::Soviet.code());
    // Open seats keep up when the team changes sides after the map was picked.
    set_army(&mut state, 0, Faction::British);
    add_cpu(&mut state, 0);
    assert_eq!(state.lobby.slots[2].faction_code, Faction::Soviet.code());
    assert_eq!(title(&state, 0), "TEAM 1 (ALLIES)");
}

/// Swap Sides moves every player across with their army; a client cannot press it.
#[test]
fn bug298_swap_sides_moves_both_teams_across() {
    let mut state = lobby(4);
    add_cpu(&mut state, 0);
    set_army(&mut state, 2, Faction::UsForces);
    let before = state.lobby.slots.clone();
    let me = before[0].player_id;
    state.team_start_picks = vec![(me, 1)];
    assert!(button_style(&state, &[], LobbyButton::SwapSides).2);
    apply_button(&mut state, LobbyButton::SwapSides);
    for (i, slot) in state.lobby.slots.iter().enumerate() {
        let from = &before[i ^ 1];
        assert_eq!((slot.player_id, &slot.faction_code, &slot.controller), (from.player_id, &from.faction_code, &from.controller));
        assert_eq!(usize::from(slot.team), i % 2, "the seats keep their column");
    }
    assert_eq!((title(&state, 0), title(&state, 1)), ("TEAM 1 (AXIS)".into(), "TEAM 2 (ALLIES)".into()));
    assert_eq!(local_slot_index(&state), 1);
    assert_eq!(local_faction(&state), Faction::Soviet, "the player keeps their army");
    assert!(state.team_start_picks.is_empty(), "start claims belong to the old side");
    assert_eq!(role_text(&state, &[], LobbyTextRole::TeamRelation(1)).0, "YOUR TEAM");
    launch_local_or_host(&mut state);
    assert_eq!(state.pending_launch.as_ref().unwrap().local_player_id, me);
    apply_button(&mut state, LobbyButton::SwapSides);
    assert_eq!(state.lobby.slots.iter().map(|s| s.player_id).collect::<Vec<_>>(), before.iter().map(|s| s.player_id).collect::<Vec<_>>());
}

/// A draft keeps a German captain's team on the Axis side of the table.
#[test]
fn bug298_a_draft_keeps_the_captains_side() {
    let mut state = lobby(2);
    set_army(&mut state, 0, Faction::Okw);
    let ids: Vec<u8> = state.lobby.slots.iter().map(|s| s.player_id).collect();
    let sides = draft_sides(&state.lobby.slots, &[ids[0]]);
    assert_eq!(sides, [TeamSide::Axis, TeamSide::Allies]);
    assert_eq!(fit_side(Faction::Okw.code(), sides[0], 0), Faction::Okw.code());
    assert_eq!(fit_side(Faction::Wehrmacht.code(), sides[1], 1), Faction::Soviet.code());
}

// ---------------------------------------------------------------------------------------
// Loading screen
// ---------------------------------------------------------------------------------------

/// Every tick of the bar shows whole cartridges, never fewer than the tick before, from an
/// empty trough to the full belt.
#[test]
fn bug298_the_belt_fills_with_whole_cartridges() {
    assert_eq!((bullet_rounds(0.0), bullet_rounds(1.0)), (0, BULLET_ROUNDS));
    assert_eq!((bullet_strip_px(0.0), bullet_strip_px(1.0)), (0.0, 860.0));
    let pitch = (859.0 - 5.0) / BULLET_ROUNDS as f32;
    let mut last = 0.0;
    for k in 1..1000 {
        let px = bullet_strip_px(k as f32 / 1000.0);
        assert!(px >= last && px - last <= pitch + 5.01, "{last} -> {px}");
        if px > 0.0 && px < 860.0 {
            let rounds = (px - 5.0) / pitch;
            assert!((rounds - rounds.round()).abs() < 1e-2, "half a cartridge at {px}");
        }
        last = px;
    }
}

/// The live strip really is a row of cartridges with see-through gaps where the fill stops.
#[test]
fn bug298_live_loading_sprites_are_in_coh2ui() {
    let Some(vfs) = crate::british_model_tests::live_vfs() else { return };
    let preload = crate::gui::preload_icon_symbols();
    for icon in LOADING_ICONS {
        assert!(preload.contains(&icon), "{icon}");
    }
    let icons = crate::gui::PreloadedUiIcons::load_with_kits(&vfs, &[]);
    for icon in LOADING_ICONS {
        assert!(icons.icons.contains_key(icon), "{icon} is missing from coh2ui.gfx");
    }
    let strip = &icons.icons["COH2StylesMisc_Loading_Bullet_Strip_860x56"];
    assert_eq!((strip.width, strip.height), (860, 56));
    let alpha = |x: usize| (0..56).map(|y| u32::from(strip.rgba[(y * 860 + x) * 4 + 3])).sum::<u32>();
    let gaps = (1..BULLET_ROUNDS)
        .filter(|n| {
            let cut = bullet_strip_px((*n as f32 + 0.1) / BULLET_ROUNDS as f32).round() as usize;
            let here = (cut.saturating_sub(1)..=cut + 1).map(alpha).min().unwrap();
            let body = (cut.saturating_sub(8)..cut).map(alpha).max().unwrap();
            here * 10 < body * 9
        })
        .count();
    assert!(gaps > 80, "the fill stops between rounds: {gaps} of 100");
}

fn run<M>(app: &mut App, f: impl FnOnce(&mut Commands) -> M) {
    let mut queue = CommandQueue::default();
    f(&mut Commands::new(&mut queue, app.world()));
    queue.apply(app.world_mut());
}

/// Swapped teams load with the Axis cards on the left, the local player's commanders on
/// their own card, and no cards for empty seats.
#[test]
fn bug298_the_loading_screen_shows_the_matchup() {
    let mut state = lobby(4);
    add_cpu(&mut state, 0);
    apply_button(&mut state, LobbyButton::SwapSides);
    launch_local_or_host(&mut state);
    state.loading_progress = Some(("Langres".into(), 0.5));
    let mut app = App::new();
    run(&mut app, |c| spawn_loading_overlay(c, &state, &UiIconBank::default()));
    app.insert_resource(state).add_systems(Update, sync_loading_screen);
    app.update();
    let world = app.world_mut();
    let titles: Vec<(u8, String)> =
        world.query::<(&LoadingTeamTitle, &Text)>().iter(world).map(|(t, x)| (t.0, x.0.clone())).collect();
    assert!(titles.contains(&(0, "TEAM 1 (AXIS)".into())) && titles.contains(&(1, "TEAM 2 (ALLIES)".into())), "{titles:?}");
    for (header, bg) in world.query::<(&LoadingTeamHeader, &BackgroundColor)>().iter(world) {
        let want = if header.0 == 0 { AXIS } else { ALLIES };
        assert_eq!(bg.0.with_alpha(1.0), want);
    }
    let mut cards = Vec::new();
    let mut commanders = Vec::new();
    for (seat, part, node) in world.query::<(&LoadingSeat, &LoadingSeatPart, &Node)>().iter(world) {
        match part {
            LoadingSeatPart::Card if node.display != Display::None => cards.push((seat.team, seat.row)),
            LoadingSeatPart::Commander(_) if node.display != Display::None => commanders.push((seat.team, seat.row)),
            _ => {}
        }
    }
    cards.sort_unstable();
    assert_eq!(cards, [(0, 0), (1, 0), (1, 1)]);
    assert_eq!(commanders, [(1, 0); 3], "nothing is known yet of what the CPUs brought");
    let lines: Vec<(LoadingSeat, String)> = world
        .query::<(&LoadingSeat, &LoadingSeatPart, &Text)>()
        .iter(world)
        .filter(|(_, p, _)| **p == LoadingSeatPart::Army)
        .map(|(s, _, t)| (*s, t.0.clone()))
        .collect();
    let army = |team, row| lines.iter().find(|(s, _)| (s.team, s.row) == (team, row)).unwrap().1.clone();
    assert!(army(0, 0).starts_with("Wehrmacht  |  Level "), "{}", army(0, 0));
    assert_eq!(army(1, 0), "Soviet");
    // Without the install's strip the same number of drawn rounds stands in.
    assert_eq!(world.query::<&BrassCartridge>().iter(world).count(), BULLET_ROUNDS);
}

/// The match is locked: all eight players' armies, three commanders and three bulletins are
/// on the loading screen, inside the window, whether the session or the match's own players
/// name them.
#[test]
fn the_loading_screen_reveals_every_loadout() {
    use crate::ui_chrome_tests::{cut_texts, overlap, rect_of, spawn_screen, ui_app, with};
    use poz2_net::{GameServer, PrivateEloStore, SeatStatus, SessionConfig, SessionPhase, TeamSize};

    let cfg = SessionConfig { team_size: TeamSize::FourVFour, tick_hz: 0, ..SessionConfig::default() };
    let mut session = GameServer::bind("127.0.0.1:0", cfg, PrivateEloStore::in_memory()).unwrap().lobby();
    session.phase = SessionPhase::InMatch;
    let army = |code: &str| Faction::from_code(code).unwrap();
    for seat in &mut session.seats {
        let faction = army(&seat.faction_code);
        seat.status = SeatStatus::Connected;
        seat.name = format!("Player {}", seat.player_id);
        seat.commanders = faction.default_retail_commanders().iter().map(u32::to_string).collect();
        seat.bulletins = default_retail_bulletins(faction).iter().flatten().map(u32::to_string).collect();
    }
    let mut state = lobby(8);
    let launch = crate::session_launch_request(&session, Some(session.seats[0].player_id), &state);
    state.loading_match = Some(LoadingMatch { lobby: launch.lobby.clone(), local: None, session: false });
    state.loading_visible = true;
    state.loading_progress = Some(("Langres".into(), 0.5));

    let seats: Vec<LoadingSeat> = (0..2).flat_map(|team| (0..4).map(move |row| LoadingSeat { team, row })).collect();
    let full = |loadout: SeatLoadout, faction: Faction| {
        loadout.commanders.iter().flatten().filter(|c| c.faction == faction).count() == 3
            && loadout.bulletins.iter().flatten().count() == 3
    };
    // A LAN match has no session: its players' first orders carry the picks.
    let slots = &launch.lobby.slots;
    let setup = MatchSetup { seed: 1, players: slots.iter().map(|s| (s.team, army(&s.faction_code))).collect() };
    let map = crate::fog::tests::flat_map();
    let mut world = poz2_sim::SimWorld::from_map_with_setup(map, poz2_sim::ArmyStatsDb::defaults(), &setup);
    for player in &mut world.players {
        player.retail_commanders = player.faction.default_retail_commanders().map(Some);
        player.retail_bulletins = default_retail_bulletins(player.faction);
    }
    for seat in &seats {
        let faction = army(&loading_player(&state, *seat).unwrap().faction_code);
        for sources in [
            LoadoutSources { session: Some(&session), players: &[] },
            LoadoutSources { session: None, players: &world.players },
        ] {
            assert!(full(loading_loadout(&state, sources, *seat), faction), "{seat:?}");
        }
        assert_eq!(loading_loadout(&state, LoadoutSources::default(), *seat), SeatLoadout::default());
    }

    for (w, h) in [(1280.0, 720.0), (1920.0, 1080.0), (3840.0, 2160.0)] {
        let mut app = ui_app(w, h);
        spawn_screen(&mut app, |c, icons| spawn_loading_overlay(c, &state, icons));
        let mut bridge = crate::SessionPeerBridge::default();
        bridge.set_lobby(session.clone());
        app.insert_resource(bridge);
        app.insert_resource(LobbyState { loading_match: state.loading_match.clone(), ..lobby(8) });
        app.world_mut().resource_mut::<LobbyState>().loading_visible = true;
        app.add_systems(Update, sync_loading_screen);
        for _ in 0..6 {
            app.update();
        }
        let k = 1.0 / app.world().resource::<UiScale>().0;
        let screen = Rect::new(0.0, 0.0, w * k, h * k);
        let (mut cards, mut pictures) = (Vec::new(), Vec::new());
        for e in with::<LoadingSeatPart>(&mut app) {
            let Some(rect) = rect_of(app.world(), e) else { continue };
            match app.world().get::<LoadingSeatPart>(e).unwrap() {
                LoadingSeatPart::Card => cards.push(rect),
                LoadingSeatPart::Commander(_) | LoadingSeatPart::Bulletin(_) => pictures.push(rect),
                _ => {}
            }
        }
        assert_eq!((cards.len(), pictures.len()), (8, 48), "{w}x{h}");
        for boxes in [&cards, &pictures] {
            for (i, a) in boxes.iter().enumerate() {
                assert!(screen.contains(a.min) && screen.contains(a.max), "{w}x{h}: {a:?} off screen");
                assert!(boxes[i + 1..].iter().all(|b| !overlap(*a, *b)), "{w}x{h}: {a:?} overlaps");
            }
        }
        assert_eq!(cut_texts(&mut app), Vec::<String>::new(), "{w}x{h}");
    }
}

/// The retail strip's crop and its width on screen move together, so it never stretches.
#[test]
fn bug298_the_strip_is_cropped_not_squeezed() {
    let mut state = lobby(2);
    launch_local_or_host(&mut state);
    let mut bank = UiIconBank::default();
    bank.handles.insert("COH2StylesMisc_Loading_Bullet_Strip_860x56".into(), Handle::weak_from_u128(298));
    let mut app = App::new();
    run(&mut app, |c| spawn_loading_overlay(c, &state, &bank));
    app.insert_resource(state).add_systems(Update, sync_loading_screen);
    for progress in [0.0, 0.25, 0.8, 1.0] {
        app.world_mut().resource_mut::<LobbyState>().loading_progress = Some(("x".into(), progress));
        app.update();
        let world = app.world_mut();
        let (node, image) = world.query_filtered::<(&Node, &ImageNode), With<LoadingBulletStrip>>().single(world);
        let Val::Percent(pct) = node.width else { panic!("{:?}", node.width) };
        let crop = image.rect.unwrap().width();
        assert!((pct / 100.0 * 860.0 - crop).abs() < 0.01, "{pct}% shows {crop} px");
        assert_eq!(crop, bullet_strip_px(progress));
    }
    assert_eq!(app.world_mut().query::<&BrassCartridge>().iter(app.world()).count(), 0);
}

// ---------------------------------------------------------------------------------------
// BUG-294
// ---------------------------------------------------------------------------------------

fn card_app(state: LobbyState) -> App {
    let mut app = App::new();
    let mut bank = UiIconBank::default();
    for (i, icon) in crate::gui::preload_icon_symbols().into_iter().enumerate() {
        bank.handles.insert(icon.to_string(), Handle::weak_from_u128(1 + i as u128));
    }
    run(&mut app, spawn_lobby_commander_card);
    app.insert_resource(state).insert_resource(bank).add_systems(Update, sync_lobby_commander_card);
    app
}

fn card_shown(app: &mut App) -> bool {
    let world = app.world_mut();
    world.query_filtered::<&Node, With<LobbyCommanderCard>>().single(world).display == Display::Flex
}

fn card_text(app: &mut App, role: CommanderPreviewText) -> String {
    let world = app.world_mut();
    let mut q = world.query::<(&CommanderCardHost, &CommanderPreviewText, &Text)>();
    q.iter(world).find(|(h, r, _)| **h == CommanderCardHost::Lobby && **r == role).unwrap().2.0.clone()
}

/// Hovering a commander on a seat chip, on a loadout slot or in the picker shows the card
/// with its portrait and five ability pictures; a bulletin or nothing hides it.
#[test]
fn bug294_hovering_any_lobby_commander_shows_its_five_abilities() {
    for faction in Faction::all() {
        let mut state = lobby(2);
        set_army(&mut state, 0, faction);
        reconcile_loadout(&mut state);
        state.loadout_open = true;
        let roster = cached_commander_roster(faction);
        let equipped = slot_retail_commander(&state, 1).expect("default loadout");
        let mut hovers = vec![
            (LobbyButton::LoadoutChip { slot: 0, which: 1 }, equipped),
            (LobbyButton::EquippedSlot(1), equipped),
        ];
        hovers.extend(roster.iter().enumerate().map(|(i, row)| (LobbyButton::LoadoutCard(i as u8), *row)));
        let mut app = card_app(state);
        let button = app.world_mut().spawn((Interaction::None, LobbyButton::Start)).id();
        app.update();
        assert!(!card_shown(&mut app));
        for (hover, row) in hovers {
            app.world_mut().entity_mut(button).insert((Interaction::Hovered, hover));
            app.update();
            assert!(card_shown(&mut app), "{}: {hover:?}", row.name);
            assert_eq!(card_text(&mut app, CommanderPreviewText::Title), commander_preview_of(None, row).name);
            let bank = app.world().resource::<UiIconBank>().handles.clone();
            let world = app.world_mut();
            let portrait = world.query_filtered::<&ImageNode, With<CommanderPreviewPortrait>>().single(world);
            assert_eq!(portrait.image, bank[row.portrait_icon]);
            let pictures: Vec<(usize, Handle<Image>)> =
                world.query::<(&CommanderPreviewIcon, &ImageNode)>().iter(world).map(|(i, n)| (i.0, n.image.clone())).collect();
            assert_eq!(pictures.len(), 5);
            for (i, image) in pictures {
                assert_eq!(image, bank[commander_preview_of(None, row).abilities[i].icon.as_str()], "{} ability {i}", row.name);
                assert!(card_text(&mut app, CommanderPreviewText::Cp(i)).ends_with(" CP"));
                assert!(!card_text(&mut app, CommanderPreviewText::Name(i)).is_empty());
            }
        }
        app.world_mut().entity_mut(button).insert(LobbyButton::EquippedSlot(4));
        app.update();
        assert!(!card_shown(&mut app), "a bulletin is not a commander");
    }
}

/// The card's line under the name says what a click does.
#[test]
fn bug294_the_card_says_what_a_click_does() {
    let mut state = lobby(2);
    state.loadout_open = true;
    let roster = cached_commander_roster(Faction::Soviet);
    let on = roster.iter().position(|r| state.local_retail_commanders.contains(&r.server_id)).unwrap() as u8;
    let off = roster.iter().position(|r| !state.local_retail_commanders.contains(&r.server_id)).unwrap() as u8;
    let line = |s: &LobbyState, b| commander_of_button(s, b).unwrap().1;
    assert!(line(&state, LobbyButton::LoadoutCard(on)).contains("Equipped in slot "));
    assert!(line(&state, LobbyButton::LoadoutCard(off)).ends_with("Click to equip"));
    assert!(line(&state, LobbyButton::EquippedSlot(0)).contains("Slot 1 of your loadout"));
    assert!(commander_of_button(&state, LobbyButton::Start).is_none());
}

/// Nothing in the lobby covers the card, and the card takes no clicks itself.
#[test]
fn bug294_nothing_covers_the_lobby_card() {
    let mut app = App::new();
    let state = lobby(2);
    run(&mut app, |c| spawn_lobby_overlay(c, &state, &UiIconBank::default()));
    let world = app.world_mut();
    let card = world.query_filtered::<Entity, With<LobbyCommanderCard>>().single(world);
    let z = world.get::<GlobalZIndex>(card).unwrap().0;
    let loading = world.query_filtered::<Entity, With<MapLoadingOverlay>>().single(world);
    for (e, other) in world.query::<(Entity, &GlobalZIndex)>().iter(world) {
        // The loading screen and the draft sheet never show together with the picker.
        assert!(e == card || other.0 < z || other.0 == 240, "a sheet at z {} covers the card", other.0);
    }
    assert!(world.get::<GlobalZIndex>(loading).unwrap().0 > z);
    let mut stack = vec![card];
    let mut parts = 0;
    while let Some(e) = stack.pop() {
        assert!(world.get::<Interaction>(e).is_none());
        assert_ne!(world.get::<FocusPolicy>(e), Some(&FocusPolicy::Block));
        parts += 1;
        stack.extend(world.get::<Children>(e).map(|c| c.to_vec()).unwrap_or_default());
    }
    assert!(parts > 30);
}

/// With the install's data every commander's five tiles carry a price line and a
/// description, in the lobby as in the match.
#[test]
fn bug294_live_cards_describe_every_ability() {
    let Some(vfs) = crate::british_model_tests::live_vfs() else { return };
    let stats = poz2_sim::ArmyStatsDb::load_from_vfs(&vfs);
    let (mut tiles, mut bare) = (0, Vec::new());
    for faction in Faction::all() {
        for row in faction.commander_roster() {
            let p = commander_preview_of(Some(&stats), row);
            for a in &p.abilities {
                tiles += 1;
                assert!(!a.name.is_empty() && !a.terms.is_empty(), "{}: {a:?}", p.name);
                if a.blurb.is_empty() {
                    bare.push(format!("{}: {}", p.name, a.name));
                }
            }
        }
    }
    assert!(tiles >= 67 * 5, "{tiles}");
    assert!(bare.is_empty(), "{} tiles without a description: {bare:?}", bare.len());
}
