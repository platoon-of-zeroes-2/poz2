//! The caster overlay: who may see it, what it reads, and how it fits.

use poz2_sim::{Faction, FieldDefense, FieldDefenseKind, MatchSetup, ProductionItem, ResourceRate, SimCommand, SquadRole};

use super::*;
use crate::ui_chrome_tests::{cut_texts, flat_boxes, overlap, rect_of, spawn_screen, ui_app};

/// A 4v4 of every army on a flat map, seats alternating between the teams, with a point of
/// each kind (all neutral).
pub(crate) fn four_v_four() -> SimResource {
    let armies = [Faction::Soviet, Faction::Wehrmacht, Faction::UsForces, Faction::Okw, Faction::British];
    let players = (0..8u8).map(|i| (i % 2, armies[usize::from(i) % 5])).collect();
    let map = crate::m20_replay_tests::flat_world(88).map().clone();
    let mut world = SimWorld::from_map_with_setup(map, Default::default(), &MatchSetup { seed: 88, players });
    let kinds = [PointKind::Victory, PointKind::Victory, PointKind::Victory, PointKind::Fuel, PointKind::Munition];
    for (i, kind) in kinds.into_iter().enumerate() {
        world.points.push(poz2_sim::CapturePoint {
            id: 200 + i as poz2_sim::PointId,
            kind,
            x: i as f32 * 8.0 - 16.0,
            z: 60.0,
            sector_id: 0,
            owner_team: None,
            capture_progress: 0.0,
            capturing_team: None,
            contested: false,
        });
    }
    let mut sim = crate::gui::m31_lane_c_hud_tests::sim_resource(world);
    sim.slot_controllers = (0..8)
        .map(|i| match i {
            0 => SlotController::Human { name: "Oberfeldwebel Longname-Player".into(), connected: true },
            _ => SlotController::TacticalAi,
        })
        .collect();
    sim
}

fn cache(world: &mut SimWorld, id: u32, pid: u8, kind: FieldDefenseKind, point: PointKind) {
    let player = &world.players[usize::from(pid)];
    let (team, faction) = (player.team, player.faction);
    let index = world.points.iter().position(|p| p.kind == point).unwrap();
    world.points[index].owner_team = Some(team);
    let (x, z) = (world.points[index].x, world.points[index].z);
    world.field_defenses.push(FieldDefense {
        id,
        owner: pid,
        team,
        faction,
        kind,
        x,
        z,
        yaw: 0.0,
        hp: kind.max_hp(),
        max_hp: kind.max_hp(),
        build_progress: 1.0,
        build_time_secs: kind.build_secs(),
        fire_cd: 0.0,
        destroyed: false,
        bunker_upgrade: poz2_sim::BunkerUpgrade::None,
        point_index: Some(index),
        squares_built: 0,
        squares_target: 0,
        square_mines: Vec::new(),
    });
}

fn item(role: SquadRole, left: f32, total: f32) -> ProductionItem {
    ProductionItem { role, remaining_secs: left, total_secs: total, popcap: 6, variant: None, retail_sbps: None }
}

// ----------------------------------------------------------------------- who is watching

/// Only a replay, a session without a seat, or a match nobody plays opens the overlay.
#[test]
fn anyone_with_a_stake_in_the_match_is_a_player() {
    let mut sim = four_v_four();
    assert_eq!(viewer_mode(false, None, &sim, true), ViewerMode::Player);
    assert_eq!(viewer_mode(false, None, &sim, false), ViewerMode::Player, "a human sits in the match");
    assert_eq!(viewer_mode(true, None, &sim, false), ViewerMode::Replay);
    assert_eq!(viewer_mode(false, Some(Some(3)), &sim, false), ViewerMode::Player);
    assert_eq!(viewer_mode(false, Some(None), &sim, false), ViewerMode::Spectator);

    sim.slot_controllers = vec![SlotController::TacticalAi; 8];
    assert_eq!(viewer_mode(false, None, &sim, false), ViewerMode::Spectator, "computers only");
    assert_eq!(viewer_mode(false, None, &sim, true), ViewerMode::Player, "somebody took the controls");
    assert_eq!(viewer_mode(false, Some(Some(1)), &sim, false), ViewerMode::Player, "a seat in a session");
    sim.slot_controllers.clear();
    assert_eq!(viewer_mode(false, None, &sim, false), ViewerMode::Player, "unknown seats fail closed");
    assert_eq!(ObserverHud::default().mode, ViewerMode::Player);
}

/// The fog can be lifted in a live match (F7). The overlay must not follow it.
#[test]
fn a_live_player_gets_nothing_even_with_the_fog_off() {
    let mut sim = four_v_four();
    for pov in [crate::FogPov::Team0Blue, crate::FogPov::Team1Red, crate::FogPov::ObserverAll] {
        sim.fog_pov = pov;
        assert_eq!(observer_snapshot(&sim, ViewerMode::Player, &ReplayNames::default()), None);
        assert!(observer_snapshot(&sim, ViewerMode::Replay, &ReplayNames::default()).is_some());
        assert!(observer_snapshot(&sim, ViewerMode::Spectator, &ReplayNames::default()).is_some());
    }
}

// --------------------------------------------------------------------------- the numbers

#[test]
fn a_strip_reads_its_player() {
    let mut sim = four_v_four();
    let world = &mut sim.world;
    world.players[3].resources.manpower = 451.7;
    world.players[3].resources.munitions = 60.2;
    world.players[3].resources.fuel = 31.0;
    let sample = world.match_stats.graph_samples[0].army_value.clone();
    let row = Faction::Okw.default_retail_commanders()[1];
    let view = observer_snapshot(&sim, ViewerMode::Spectator, &ReplayNames::default()).unwrap();
    assert_eq!(view.sides.each_ref().map(Vec::len), [4, 4]);
    // Seat 3 is the enemy team's second player.
    let strip = &view.sides[1][1];
    assert_eq!(strip.bank, [451.7, 60.2, 31.0]);
    assert_eq!(bank_text(strip.bank[0], 287.4), "451 +287");
    assert_eq!(strip.popcap, (sim.world.players[3].popcap_used, sim.world.players[3].popcap_max));
    assert_eq!(strip.commander, None);
    assert!(strip.crest.contains("west_german"));
    for (i, value) in sample.iter().enumerate() {
        assert_eq!(army_value(&sim.world, i as u8), *value, "the scorecard's own army value, seat {i}");
    }
    assert!(strip.army_value > 0.0);

    sim.world.apply_commands(3, &[SimCommand::SelectRetailCommander { server_id: row }]);
    let view = observer_snapshot(&sim, ViewerMode::Spectator, &ReplayNames::default()).unwrap();
    assert!(view.sides[1][1].commander.is_some(), "the commander shows once picked");

    // Somebody on the other team is followed: their side comes first, as in the VP ticker.
    sim.local_player_id = 1;
    let view = observer_snapshot(&sim, ViewerMode::Replay, &ReplayNames::default()).unwrap();
    assert_eq!(view.sides[0][1].bank, [451.7, 60.2, 31.0]);
}

/// The income shown is what the sim pays, for every player of a team, not only its first.
#[test]
fn income_is_what_the_economy_pays() {
    for rate in [ResourceRate::Standard, ResourceRate::High] {
        let mut sim = four_v_four();
        let world = &mut sim.world;
        world.rules.resource_rate = rate;
        world.squads.clear();
        // The first and the third player of team 0 own a cache each.
        cache(world, 900, 0, FieldDefenseKind::MunitionsCache, PointKind::Munition);
        cache(world, 901, 4, FieldDefenseKind::FuelCache, PointKind::Fuel);
        assert!(world.cache_income_per_min(4).0 > 0.0 && world.cache_income_per_min(0).1 > 0.0);
        world.step();
        world.players[2].popcap_used = 60;
        world.players[4].popcap_used = 200;
        let want: Vec<[f32; 3]> = (0..8).map(|p| player_income_per_min(world, p)).collect();
        let gathered = |w: &SimWorld| -> Vec<[f32; 3]> {
            let earned = |p: &poz2_sim::PlayerMatchStats| [p.manpower_gathered, p.munitions_gathered, p.fuel_gathered];
            w.match_stats.players.iter().map(earned).collect()
        };
        let before = gathered(world);
        world.step();
        let after = gathered(world);
        for player in 0..8 {
            for kind in 0..3 {
                let paid = (after[player][kind] - before[player][kind]) * 60.0 * SIM_TICK_HZ as f32;
                let shown = want[player][kind];
                assert!((paid - shown).abs() < 0.5, "{rate:?} player {player} resource {kind}: {paid} vs {shown}");
            }
        }
        assert!(want[4][2] > want[0][2], "a fuel cache pays its owner only");
        assert!(want[0][1] > want[4][1], "a munitions cache pays its owner only");
    }
}

#[test]
fn production_lists_units_buildings_research_and_the_queue() {
    let mut sim = four_v_four();
    let world = &mut sim.world;
    assert_eq!(production_tiles(world, 1), Vec::new());
    let hq = world.buildings.iter().position(|b| b.owner == 1).expect("an HQ");
    world.buildings[hq].production_queue =
        vec![item(SquadRole::Pioneer, 5.0, 20.0), item(SquadRole::LineInfantry, 30.0, 30.0)];
    let mut site = world.buildings[hq].clone();
    site.id += 500;
    site.kind = poz2_sim::BuildingKind::Barracks;
    site.build_progress = 0.4;
    site.production_queue.clear();
    world.buildings.push(site);
    world.players[1].faction_tech_research.insert(FactionTech::BattlePhase1, 9.0);

    let tiles = production_tiles(world, 1);
    let progress: Vec<f32> = tiles.iter().map(|t| t.progress).collect();
    assert_eq!(progress, vec![0.75, 0.4, 0.8, 0.0], "{tiles:?}");
    assert_eq!(tiles.iter().map(|t| t.queued).collect::<Vec<_>>(), [false, false, false, true]);
    assert!(tiles.iter().all(|t| !t.icon.is_empty() && !t.name.is_empty()));
    assert_eq!(production_tiles(world, 3), Vec::new(), "nobody else's");
}

#[test]
fn the_drain_is_what_the_trailing_team_loses() {
    let mut sim = four_v_four();
    let world = &mut sim.world;
    world.squads.clear();
    assert_eq!(vp_drain_per_min(world), [0, 0]);
    for (point, owner) in [(0, 1), (1, 1), (2, 0)] {
        let vps: Vec<usize> = (0..world.points.len()).filter(|i| world.points[*i].kind == PointKind::Victory).collect();
        world.points[vps[point]].owner_team = Some(owner);
    }
    assert_eq!(vp_drain_per_min(world), [15, 0]);
    while !world.tick.is_multiple_of(32) {
        world.step();
    }
    let before = world.team_vp;
    for _ in 0..60 * SIM_TICK_HZ {
        world.step();
    }
    assert_eq!([before[0] - world.team_vp[0], before[1] - world.team_vp[1]], [15, 0], "one minute of play");
    let view = observer_snapshot(&sim, ViewerMode::Replay, &ReplayNames::default()).unwrap();
    assert_eq!(vp_text(&view), format!("VP  {} (-15/min)  :  {}", view.vp[0], view.vp[1]));
}

#[test]
fn replay_names_come_from_the_recording() {
    let sim = four_v_four();
    let names = vec!["Anna".into(), "  ".into(), String::new(), "CPU".into()];
    let saved = ReplayNames { names, computers: vec![1, 3] };
    let name = |i| viewer_seat_name(&sim, i, Some(&saved));
    // Computers go by their number, as they did in the match itself.
    let want = ["Anna", "CPU 2", "Player 3", "CPU 4", "Player 8"].map(String::from);
    assert_eq!([name(0), name(1), name(2), name(3), name(7)], want);
    assert!(viewer_seat_is_ai(&sim, 1, Some(&saved)) && !viewer_seat_is_ai(&sim, 2, Some(&saved)));
    assert_eq!(viewer_seat_name(&sim, 0, None), "Oberfeldwebel Longname-Player");
    assert_eq!(viewer_seat_name(&sim, 99, None), "");
}

// ------------------------------------------------------------------------------- losses

fn count(world: &mut SimWorld, player: usize, unit: &str, lost: u32, wipes: u32) {
    let row = poz2_sim::UnitTypeMatchStats::new(unit, SquadRole::LineInfantry, false);
    let row = world.match_stats.players[player].unit_stats.entry(unit.to_string()).or_insert(row);
    row.lost += lost;
    row.wipes += wipes;
}

#[test]
fn the_feed_reports_losses_and_only_certain_killers() {
    let mut sim = four_v_four();
    let world = &mut sim.world;
    let mut feed = LossFeed::default();
    count(world, 0, "Conscripts", 3, 0);
    feed.update(world);
    assert_eq!(feed.recent(world.tick).count(), 0, "losses from before the look are history");

    world.tick += 1;
    count(world, 0, "Conscripts", 1, 0);
    count(world, 1, "MG 42", 0, 1);
    feed.update(world);
    feed.update(world);
    let shown: Vec<Loss> = feed.recent(world.tick).cloned().collect();
    assert_eq!(shown.len(), 1, "one look, one report");
    assert_eq!((shown[0].owner, shown[0].unit.as_str(), shown[0].killer.as_deref()), (0, "Conscripts", Some("MG 42")));
    assert_eq!(loss_text(&shown[0], "Anna"), "00:00  Anna lost Conscripts to MG 42");

    // Two enemy units finish something off in one tick: nobody can say which did what.
    world.tick += 1;
    count(world, 2, "Riflemen", 1, 0);
    count(world, 1, "MG 42", 0, 1);
    count(world, 3, "Volks", 0, 1);
    feed.update(world);
    let newest = feed.recent(world.tick).next().unwrap();
    assert_eq!((newest.unit.as_str(), newest.killer.as_deref()), ("Riflemen", None));

    // Old news goes away.
    assert_eq!(feed.recent(world.tick + FEED_TICKS + 5).count(), 0);
}

#[test]
fn seeking_and_new_matches_report_no_false_losses() {
    let mut sim = four_v_four();
    let world = &mut sim.world;
    let mut feed = LossFeed::default();
    world.tick = 1000;
    feed.update(world);
    world.tick += 4;
    count(world, 0, "Conscripts", 1, 0);
    feed.update(world);
    let later = world.clone();
    assert_eq!(feed.recent(world.tick).count(), 1);

    world.tick = 500;
    world.match_stats.players[0].unit_stats.clear();
    feed.update(world);
    assert_eq!(feed.recent(world.tick).count(), 0, "a rewind takes back what has not happened yet");
    feed.update(&later);
    assert_eq!(feed.recent(later.tick).count(), 0, "a skip ahead is not five hundred ticks of news");

    let mut other = later.clone();
    other.seed += 1;
    other.tick += 1;
    count(&mut other, 0, "Conscripts", 4, 0);
    feed.update(&other);
    assert_eq!(feed.recent(other.tick).count(), 0, "another match");
}

// ------------------------------------------------------------------------------- screen

fn caster_app(w: f32, h: f32, sim: SimResource) -> App {
    let mut app = ui_app(w, h);
    app.init_resource::<PlayerControlState>();
    app.insert_resource(sim);
    app.insert_resource(ReplayPlaybackState { active: true, ..default() });
    app.insert_resource(ReplayNames {
        names: (0..8).map(|i| format!("Feldmarschall Name {i}")).collect(),
        computers: Vec::new(),
    });
    app.init_resource::<ObserverHud>().init_resource::<LossFeed>();
    app.add_systems(Update, (control_observer_hud, paint_observer_hud).chain());
    spawn_screen(&mut app, |commands, _| {
        commands.spawn((crate::qol::UnitBarRoot, Node::default()));
        commands.queue(|world: &mut World| world.run_system_cached(spawn_observer_hud).unwrap());
    });
    for _ in 0..4 {
        app.update();
    }
    app
}

fn caster_shown(app: &mut App) -> bool {
    app.world_mut().query_filtered::<&Node, With<CasterRoot>>().single(app.world()).unwrap().display != Display::None
}

fn chips(app: &mut App) -> Vec<(HudChip, Display)> {
    let mut chips = app.world_mut().query::<(&HudChip, &Node)>();
    let mut chips: Vec<_> = chips.iter(app.world()).map(|(c, n)| (*c, n.display)).collect();
    chips.sort_by_key(|(c, _)| *c == HudChip::Caster);
    chips
}

/// Tap `keys` together, as the window reports them.
pub(crate) fn press(app: &mut App, keys: &[KeyCode]) {
    use bevy::input::ButtonState;
    use bevy::input::keyboard::{Key, KeyboardInput};
    for state in [ButtonState::Pressed, ButtonState::Released] {
        for key_code in keys {
            app.world_mut().write_message(KeyboardInput {
                text: None,
                key_code: *key_code,
                logical_key: Key::Character("x".into()),
                state,
                repeat: false,
                window: Entity::PLACEHOLDER,
            });
        }
        app.update();
    }
}

/// Eight full strips and a full ticker: nothing cut, nothing under the replay bar, and the
/// columns end above the chat.
#[test]
fn the_overlay_fits_beside_the_replay_bar_at_every_size() {
    for (w, h) in [(1280.0, 720.0), (1920.0, 1080.0), (2560.0, 1440.0), (3840.0, 2160.0)] {
        let mut sim = four_v_four();
        for pid in 0..8u8 {
            let bank = &mut sim.world.players[usize::from(pid)].resources;
            (bank.manpower, bank.munitions, bank.fuel) = (12_345.0, 9_999.0, 9_999.0);
            let hq = sim.world.buildings.iter().position(|b| b.owner == pid).unwrap();
            sim.world.buildings[hq].production_queue = vec![item(SquadRole::LineInfantry, 5.0, 20.0); 14];
        }
        sim.world.points.iter_mut().for_each(|p| p.owner_team = Some(1));
        let mut app = caster_app(w, h, sim);
        app.world_mut().resource_scope(|world, mut feed: Mut<LossFeed>| {
            let mut sim = world.resource_mut::<SimResource>();
            sim.world.tick += 1;
            count(&mut sim.world, 0, "Conscript Infantry Squad with a name", 7, 0);
            count(&mut sim.world, 1, "7.5cm PaK 40 Anti-Tank Gun", 0, 7);
            feed.update(&sim.world);
        });
        for _ in 0..4 {
            app.update();
        }
        assert!(caster_shown(&mut app));
        let k = app.world().resource::<UiScale>().0;
        let (vw, what) = (w / k, format!("{w}x{h}"));
        assert_eq!(flat_boxes(&mut app), Vec::<String>::new(), "{what}");
        assert_eq!(cut_texts(&mut app), Vec::<String>::new(), "{what}");
        let bar = Rect::new(vw / 2.0 - 324.0, 66.0, vw / 2.0 + 324.0, 190.0);
        let strips: Vec<(CasterBox, Entity)> =
            app.world_mut().query::<(Entity, &CasterBox)>().iter(app.world()).map(|(e, b)| (*b, e)).collect();
        let mut seen = 0;
        for (which, entity) in strips {
            let CasterBox::Strip(..) = which else { continue };
            let rect = rect_of(app.world(), entity).expect("a strip for each of eight players");
            assert!(!overlap(rect, bar), "{what}: {rect:?} under the replay bar");
            assert!(rect.min.x >= 0.0 && rect.max.x <= vw + 0.5 && rect.max.y <= 318.0, "{what}: {rect:?}");
            seen += 1;
        }
        assert_eq!(seen, 8);
        let texts: Vec<String> = app.world_mut().query::<&Text>().iter(app.world()).map(|t| t.0.clone()).collect();
        assert!(texts.iter().any(|t| t == "+3"), "{what}: the tiles that do not fit are counted");
        assert_eq!(texts.iter().filter(|t| t.contains("lost Conscript")).count(), FEED_LINES, "{what}");
        let roster = app.world_mut().query_filtered::<&Visibility, With<crate::qol::UnitBarRoot>>();
        let mut roster = roster;
        assert_eq!(*roster.single(app.world()).unwrap(), Visibility::Hidden, "{what}: it makes room for the second team");
    }
}

/// Who really plays an army stands behind the name on its strip, whole, however long the name:
/// what the network knows while a match is watched live, no more than the file does in a replay.
#[test]
fn a_strip_says_who_plays_for_its_player() {
    for (w, h) in [(1280.0, 720.0), (3840.0, 2160.0)] {
        let mut sim = four_v_four();
        for pid in 0..8u8 {
            sim.world.apply_commands(pid, &[SimCommand::SetAiTakeover { enabled: true }]);
        }
        let mut app = caster_app(w, h, sim);
        let names = |app: &mut App| -> Vec<String> {
            assert_eq!(cut_texts(app), Vec::<String>::new(), "{w}x{h}");
            let mut texts = app.world_mut().query::<(&CasterText, &Text)>();
            texts.iter(app.world()).filter(|(t, _)| matches!(t, CasterText::Name(..))).map(|(_, t)| t.0.clone()).collect()
        };
        let recorded = names(&mut app);
        assert_eq!(recorded.iter().filter(|n| n.ends_with(" (AI)")).count(), 8, "{recorded:?}");

        app.world_mut().resource_mut::<ObserverHud>().mode = ViewerMode::Spectator;
        let person = |i| SlotController::Human { name: format!("Feldmarschall Name {i}"), connected: i % 2 == 0 };
        app.world_mut().resource_mut::<SimResource>().slot_controllers = (0..8).map(person).collect();
        app.world_mut().run_system_cached(paint_observer_hud).unwrap();
        app.world_mut().run_schedule(PostUpdate);
        let live = names(&mut app);
        let tagged = |tag: &str| live.iter().filter(|n| n.starts_with("Feld") && n.ends_with(tag)).count();
        assert_eq!((tagged(" (AI Copilot)"), tagged(" (Dropped - AI)")), (4, 4), "{live:?}");
    }
}

#[test]
fn it_opens_by_itself_in_a_replay_and_never_for_a_player() {
    let mut app = caster_app(1920.0, 1080.0, four_v_four());
    assert!(caster_shown(&mut app), "a replay shows it without being asked");
    press(&mut app, &[CASTER_KEY]);
    assert!(!caster_shown(&mut app));
    press(&mut app, &[KeyCode::ControlLeft, CASTER_KEY]);
    assert!(!caster_shown(&mut app), "a chord is somebody else's");
    press(&mut app, &[CASTER_KEY]);
    assert!(caster_shown(&mut app));

    // Resume Live: the watcher now plays. The overlay goes, and the key does not bring it back.
    app.world_mut().resource_mut::<ReplayPlaybackState>().active = false;
    app.world_mut().resource_mut::<SimResource>().fog_pov = crate::FogPov::ObserverAll;
    app.update();
    assert!(!caster_shown(&mut app));
    for _ in 0..3 {
        press(&mut app, &[CASTER_KEY]);
        assert!(!caster_shown(&mut app), "a live match, whatever the fog");
    }
    assert_eq!(chips(&mut app), [(HudChip::Loadouts, Display::None), (HudChip::Caster, Display::None)]);
    let mut roster = app.world_mut().query_filtered::<&Visibility, With<crate::qol::UnitBarRoot>>();
    assert_eq!(*roster.single(app.world()).unwrap(), Visibility::Inherited, "the unit cards are back");
}

/// Classic has an order on `O`, Salvage, which a viewer cannot give. Another action a player puts
/// there does keep the key.
#[test]
fn an_order_on_the_casters_key_does_not_take_it_from_a_viewer() {
    use crate::keybinds::{HotkeyPreset, KeyAction, KeyChord, KeybindConfig};
    let mut app = caster_app(1920.0, 1080.0, four_v_four());
    let mut keys = KeybindConfig::default();
    keys.set_preset(HotkeyPreset::Classic);
    assert_eq!(keys.label(KeyAction::Salvage), "O");
    app.insert_resource(keys);
    press(&mut app, &[CASTER_KEY]);
    assert!(!caster_shown(&mut app));
    let o = KeyChord { key: "KeyO".into(), ctrl: false, shift: false, alt: false };
    app.world_mut().resource_mut::<KeybindConfig>().rebind(KeyAction::PauseGame, o);
    press(&mut app, &[CASTER_KEY]);
    assert!(!caster_shown(&mut app), "the key pauses now");
}

/// Whoever plays has no chip in the corner, and opens and closes the loadouts with `L` all the
/// same. Whoever watches a replay has both.
#[test]
fn a_live_match_has_no_players_chip_and_the_key_still_works() {
    use crate::player_loadouts_tab::{LOADOUTS_KEY, LoadoutsTab, PlayerLoadoutsPlugin};
    for watching in [false, true] {
        let mut app = ui_app(1920.0, 1080.0);
        let mut lobby = LobbyState::new(Vec::new(), "maps/test.sgb", true);
        (lobby.open, lobby.loading_visible) = (false, false);
        app.insert_resource(lobby)
            .insert_resource(four_v_four())
            .insert_resource(ReplayPlaybackState { active: watching, ..default() })
            .init_resource::<PlayerControlState>()
            .init_resource::<crate::postgame::PostgameState>()
            .add_plugins((ObserverHudPlugin, PlayerLoadoutsPlugin));
        for _ in 0..4 {
            app.update();
        }
        let want = if watching { Display::Flex } else { Display::None };
        assert_eq!(chips(&mut app), [(HudChip::Loadouts, want), (HudChip::Caster, want)], "watching: {watching}");
        for open in [true, false, true, false] {
            press(&mut app, &[LOADOUTS_KEY]);
            assert_eq!(app.world().resource::<LoadoutsTab>().open, open, "watching: {watching}");
        }
    }
}

/// Drawing the overlay reads the match and leaves it alone.
#[test]
fn watching_changes_nothing_in_the_sim() {
    let sim = four_v_four();
    let before = sim.world.state_hash();
    let mut app = caster_app(1920.0, 1080.0, sim);
    app.update();
    assert_eq!(app.world().resource::<SimResource>().world.state_hash(), before);
}

/// All three plugins in one app, as the client registers them: the widgets spawn, no two
/// queries fight, and a replay picked in the lobby brings its players' names along.
#[test]
fn the_plugins_run_together() {
    let mut app = ui_app(1920.0, 1080.0);
    let mut lobby = LobbyState::new(Vec::new(), "maps/test.sgb", true);
    lobby.open = false;
    lobby.loading_visible = false;
    lobby.pending_replay = Some(crate::lobby::SavedReplay {
        version: 1,
        name: String::new(),
        is_autosave: true,
        timestamp_unix: 0,
        map_path: String::new(),
        map_name: String::new(),
        setup: poz2_replay::oc2rec::ReplaySetup { seed: 1, players: Vec::new() },
        build: String::new(),
        player_names: vec!["Anna".into()],
        winner: None,
        local_player_id: 0,
        total_ticks: 0,
        player_loadouts: Vec::new(),
        rules: Default::default(),
        computer_players: vec![1],
        commands: Vec::new(),
    });
    app.insert_resource(lobby);
    app.insert_resource(four_v_four());
    app.insert_resource(ReplayPlaybackState { active: true, ..default() });
    app.init_resource::<PlayerControlState>().init_resource::<crate::postgame::PostgameState>();
    app.add_plugins((
        ObserverHudPlugin,
        crate::player_loadouts_tab::PlayerLoadoutsPlugin,
        crate::scorecard_graphs::ScorecardGraphsPlugin,
    ));
    for _ in 0..4 {
        app.update();
    }
    assert!(caster_shown(&mut app));
    assert_eq!(app.world().resource::<crate::scorecard_graphs::MatchGraphHistory>().samples().len(), 1);
    press(&mut app, &[crate::player_loadouts_tab::LOADOUTS_KEY]);
    app.update();
    let mut texts = app.world_mut().query::<&Text>();
    let named = texts.iter(app.world()).filter(|t| t.0 == "Anna").count();
    assert_eq!(named, 2, "once on her strip, once on her card");
    // Back in the menu, all of it goes.
    app.world_mut().resource_mut::<LobbyState>().open = true;
    app.update();
    assert!(!caster_shown(&mut app));
    assert!(!app.world().resource::<crate::player_loadouts_tab::LoadoutsTab>().open);
}
