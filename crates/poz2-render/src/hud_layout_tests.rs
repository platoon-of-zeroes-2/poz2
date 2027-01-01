use poz2_sim::{Faction, SquadRole};

use super::*;
use crate::SimResource;
use crate::control_groups::{GroupBadge, sync_group_badges};
use crate::gui::{
    CommanderAbilitiesRow, CommanderModalState, CommanderPickerRow, EventFeedContainer, TooltipBox,
    sync_command_card_context, sync_hud_faction_rebuild, sync_top_right_roster, update_resource_and_portrait_hud,
};
use crate::hud_scale::{HudScale, MinimapSize, sync_minimap_size, ui_scale_for};
use crate::minimap::MinimapInteractive;
use crate::qol::{UnitBarPosition, place_unit_bar};
use crate::ui_button::{Button, Interaction};
use crate::ui_chrome_tests::{cut_texts, flat_boxes, overlap, rect_of, spawn_screen, ui_app, with};

const SCREENS: [(f32, f32); 4] = [(1280.0, 720.0), (1920.0, 1080.0), (2560.0, 1440.0), (3840.0, 2160.0)];
/// The ultrawides, and windows smaller than any monitor.
const ODD_SCREENS: [(f32, f32); 5] =
    [(2560.0, 1080.0), (3440.0, 1440.0), (5120.0, 1440.0), (1366.0, 768.0), (1024.0, 768.0)];
const INFANTRY: usize = 9;
const VEHICLES: usize = 4;

/// The whole match HUD, kept up to date by its own systems, with an army in the field and
/// its first squad selected.
fn hud(w: f32, h: f32, options: GameOptions) -> App {
    let mut app = ui_app(w, h);
    let mut sim = crate::observer_hud::tests::four_v_four();
    sim.world.players[0].popcap_max = 200;
    for i in 0..INFANTRY + VEHICLES {
        let role = if i < INFANTRY { SquadRole::LineInfantry } else { SquadRole::LightTank };
        sim.world.spawn_squad(0, role).expect("a squad");
    }
    let mut ids: Vec<_> = sim.world.squads.values().filter(|s| s.owner == 0).map(|s| s.id).collect();
    ids.sort_unstable();
    let mut ctrl = PlayerControlState::default();
    ctrl.selected.insert(ids[0]);
    ctrl.control_groups.insert(0, ids.iter().copied().take(2).collect());
    ctrl.control_groups.insert(3, ids.iter().copied().take(1).collect());
    let mut images = app.world_mut().resource_mut::<Assets<Image>>();
    let minimap = crate::minimap::init_minimap_state(sim.world.map(), None, 256, &mut images);
    app.insert_resource(UiScale(ui_scale_for(Vec2::new(w, h), options.hud_scale, true)))
        .insert_resource(options)
        .insert_resource(sim)
        .insert_resource(ctrl)
        .init_resource::<CommanderModalState>();
    app.add_systems(
        Update,
        (
            sync_minimap_size,
            sync_hud_faction_rebuild,
            ApplyDeferred,
            place_compact,
            crate::minimap_bezel::place_bezel_buttons,
            update_resource_and_portrait_hud,
            sync_command_card_context,
            sync_top_right_roster,
            ApplyDeferred,
            (place_unit_bar, sync_group_badges, sort_roster_cards, fit_roster_lines, crate::command_tooltip::place_hover_tooltip),
        )
            .chain(),
    );
    spawn_screen(&mut app, |commands, icons| {
        crate::spawn_hud(commands, icons);
        crate::minimap::spawn_minimap_and_tacmap(commands, &minimap, None, None);
        crate::gui::spawn_coh2_bottom_and_commander_hud(commands, icons, Faction::Soviet);
    });
    app
}

/// Other options on the HUD that is up, as the Options window would set them.
fn choose(app: &mut App, (w, h): (f32, f32), options: GameOptions) {
    app.insert_resource(UiScale(ui_scale_for(Vec2::new(w, h), options.hud_scale, true))).insert_resource(options);
    settle(app);
}

fn settle(app: &mut App) {
    for _ in 0..5 {
        app.update();
    }
}

fn options(hud_layout: HudLayout, hud_scale: HudScale, minimap_size: MinimapSize) -> GameOptions {
    GameOptions { hud_layout, hud_scale, minimap_size, ..Default::default() }
}

/// A commander is picked: his five abilities stand in the call-ins' place.
fn pick_commander(app: &mut App) {
    for (row, display) in [
        (with::<CommanderAbilitiesRow>(app)[0], Display::Flex),
        (with::<CommanderPickerRow>(app)[0], Display::None),
    ] {
        app.world_mut().get_mut::<Node>(row).unwrap().display = display;
    }
    settle(app);
}

fn part(app: &mut App, want: HudPart) -> Vec<Entity> {
    with::<HudPart>(app).into_iter().filter(|e| app.world().get::<HudPart>(*e) == Some(&want)).collect()
}

fn dock(app: &mut App, want: CompactDock) -> Option<Rect> {
    let e = with::<CompactDock>(app).into_iter().find(|e| app.world().get::<CompactDock>(*e) == Some(&want))?;
    rect_of(app.world(), e)
}

fn part_rect(app: &mut App, want: HudPart) -> Rect {
    let e = part(app, want)[0];
    rect_of(app.world(), e).unwrap_or_else(|| panic!("{want:?} is not shown"))
}

/// The box round all that is shown under `root`.
fn extent(world: &World, root: Entity) -> Option<Rect> {
    let mut all: Option<Rect> = None;
    let mut stack = world.get::<Children>(root).map(|c| c.to_vec()).unwrap_or_default();
    while let Some(e) = stack.pop() {
        if let Some(rect) = rect_of(world, e) {
            all = Some(all.map_or(rect, |a| a.union(rect)));
        }
    }
    all
}

fn under(world: &World, mut entity: Entity, root: Entity) -> bool {
    while entity != root {
        let Some(parent) = world.get::<ChildOf>(entity) else { return false };
        entity = parent.parent();
    }
    true
}

/// The five blocks of the HUD, each as the boxes it is made of.
fn blocks(app: &mut App, layout: HudLayout) -> Vec<(&'static str, Vec<Rect>)> {
    // The Classic taskbar begins under the empty corner of the round map's box.
    let map = with::<MinimapInteractive>(app)
        .into_iter()
        .filter_map(|e| {
            let whole = app.world().get::<ChildOf>(e)?.parent();
            rect_of(app.world(), if layout == HudLayout::Classic { e } else { whole })
        })
        .collect::<Vec<_>>();
    assert_eq!(map.len(), 1, "the minimap, the tactical map being closed");
    let cards = with::<RosterEntryUi>(app);
    assert!(cards.len() >= INFANTRY + VEHICLES, "{} cards", cards.len());
    let roster = cards.into_iter().map(|e| rect_of(app.world(), e).expect("a card")).collect();
    let call_ins = part(app, HudPart::CallIns)[0];
    let call_ins = extent(app.world(), call_ins).expect("the call-ins");
    let ticker = part(app, HudPart::VpTicker)[0];
    let ticker = extent(app.world(), ticker).expect("the ticker");
    let mut corner = map;
    let mut console =
        vec![part_rect(app, HudPart::CommandCard), part_rect(app, HudPart::MainBar), part_rect(app, HudPart::Resources)];
    if layout == HudLayout::Compact {
        corner.push(dock(app, CompactDock::Controls).expect("the minimap's buttons"));
        corner.push(dock(app, CompactDock::BaseTabs).expect("the base's tabs"));
        console.push(dock(app, CompactDock::Resources).expect("the resource bar"));
    }
    vec![
        ("minimap", corner),
        ("roster", roster),
        ("console", console),
        ("call-ins", vec![call_ins]),
        ("ticker", vec![ticker]),
    ]
}

/// The British have a tab for their forward base after the Company Command Post, in either
/// layout: dark until one stands, bright from then on.
#[test]
fn the_fob_tab_lights_up_with_a_forward_assembly() {
    for layout in HudLayout::ALL {
        let mut app = hud(1280.0, 720.0, options(layout, HudScale::default(), MinimapSize::default()));
        let fob = |app: &mut App| {
            let tabs = with::<GuiAction>(app);
            tabs.into_iter().find(|e| app.world().get::<GuiAction>(*e) == Some(&GuiAction::SelectForwardBase))
        };
        assert_eq!(fob(&mut app), None, "{layout:?}: no such tab for the Soviets");
        app.world_mut().resource_mut::<SimResource>().world.players[0].faction = Faction::British;
        settle(&mut app);
        let tab = fob(&mut app).expect("the tab");
        let strip = app.world().get::<ChildOf>(tab).unwrap().parent();
        assert_eq!(app.world().get::<Children>(strip).unwrap().iter().position(|e| e == tab), Some(3), "{layout:?}");
        let (rect, room) = (rect_of(app.world(), tab).unwrap(), rect_of(app.world(), strip).unwrap());
        assert!(room.contains(rect.min) && rect.max.x <= room.max.x + 0.5, "{layout:?}: {rect:?} in {room:?}");
        // Its hotkey, drawn in the colour of the tab's state.
        let key = |app: &mut App| {
            let parts = app.world().get::<Children>(tab).unwrap().to_vec();
            // The key comes before the caption. Its letter is the live binding's, which this HUD
            // has none of (`gui::card_key_tests` reads it).
            let text = parts.into_iter().find(|e| app.world().get::<Text>(*e).is_some()).unwrap();
            app.world().get::<TextColor>(text).unwrap().0
        };
        let dark = key(&mut app);
        {
            let world = &mut app.world_mut().resource_mut::<SimResource>().world;
            world.players[0].unlocked_platoon_post = true;
            world.players[0].resources.manpower = 5_000.0;
            let sapper = world.spawn_squad(0, SquadRole::Pioneer).unwrap();
            let at = (world.squads[&sapper].x, world.squads[&sapper].z);
            let ebp = "brit_forward_hq_mp".to_string();
            world.apply_commands(
                0,
                &[poz2_sim::SimCommand::BuildRetailConstruction { squad_id: sapper, ebp, x: at.0, z: at.1, yaw: 0.0 }],
            );
            world.field_defenses.last_mut().expect("laid out").build_progress = 1.0;
        }
        settle(&mut app);
        assert_ne!(key(&mut app), dark, "{layout:?}");
        assert_eq!(cut_texts(&mut app).into_iter().filter(|t| t.contains("FOB")).count(), 0);
    }
}

/// The five blocks stay apart and on the screen on every monitor, whatever the HUD's scale
/// and the minimap's size, in both layouts.
#[test]
fn the_blocks_of_the_hud_never_overlap_in_either_layout() {
    let mut problems = Vec::new();
    for (w, h) in SCREENS.into_iter().chain(ODD_SCREENS) {
        let mut app = hud(w, h, GameOptions::default());
        for layout in HudLayout::ALL {
            for scale in HudScale::ALL {
                for size in MinimapSize::ALL {
                    choose(&mut app, (w, h), options(layout, scale, size));
                    pick_commander(&mut app);
                    let at = format!("{w}x{h} {layout:?} {} {size:?}", scale.label());
                    let canvas = Vec2::new(w, h) / app.world().resource::<UiScale>().0;
                    // Edges and sizes are each rounded to a whole pixel of the screen.
                    let px = 1.0 / app.world().resource::<UiScale>().0;
                    let screen = Rect::from_corners(Vec2::splat(-px), canvas + px);
                    let blocks = blocks(&mut app, layout);
                    for (i, (name, rects)) in blocks.iter().enumerate() {
                        for r in rects {
                            if !(screen.contains(r.min) && screen.contains(r.max)) {
                                problems.push(format!("{at}: {name} {r:?} leaves {canvas}"));
                            }
                        }
                        for (other, theirs) in &blocks[i + 1..] {
                            for (a, b) in rects.iter().flat_map(|a| theirs.iter().map(move |b| (a, b))) {
                                if overlap(*a, *b) {
                                    problems.push(format!("{at}: {name} {a:?} over {other} {b:?}"));
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    assert!(problems.is_empty(), "{} overlaps:\n{}", problems.len(), problems[..problems.len().min(40)].join("\n"));
}

/// The chat bar while a line is typed with a full log over it, the event feed's foot and a
/// Classic unit bar along the bottom all keep off the minimap, which is big by default.
#[test]
fn the_chat_and_the_bottom_unit_bar_stand_clear_of_the_minimap() {
    use crate::chat_ping::{ChatHistoryRoot, ChatInputRoot, ChatState};
    for (w, h) in SCREENS.into_iter().chain(ODD_SCREENS) {
        let mut app = hud(w, h, GameOptions::default());
        app.add_message::<crate::audio::GameSfx>()
            .add_message::<bevy::input::keyboard::KeyboardInput>()
            .init_resource::<ButtonInput<KeyCode>>()
            .init_resource::<ButtonInput<MouseButton>>()
            .add_systems(Update, (crate::gui::sync_m41_hud, crate::chat_ping::handle_chat_and_pings));
        spawn_screen(&mut app, |commands, _| crate::chat_ping::spawn_chat_ui(commands));
        let mut chat = app.world_mut().resource_mut::<ChatState>();
        (chat.typing, chat.input_buf) = (true, "left flank".into());
        for n in 0..8 {
            chat.push_incoming(format!("Player {n}"), "hold the bridge".into(), true);
        }
        for layout in HudLayout::ALL {
            for scale in HudScale::ALL {
                for size in MinimapSize::ALL {
                    let bar = GameOptions { unit_bar_position: UnitBarPosition::Bottom, ..options(layout, scale, size) };
                    choose(&mut app, (w, h), bar);
                    app.world_mut().resource_mut::<ChatState>().typing = true;
                    let at = format!("{w}x{h} {layout:?} {} {size:?}", scale.label());
                    let rim = with::<crate::gui::MinimapButtonsRoot>(&mut app)[0];
                    let rim = rect_of(app.world(), rim).expect("the minimap");
                    let line = with::<ChatInputRoot>(&mut app)[0];
                    let line = rect_of(app.world(), line).expect("the chat bar");
                    let log = with::<ChatHistoryRoot>(&mut app)[0];
                    let log = rect_of(app.world(), log).expect("the chat log");
                    assert!(line.max.y <= rim.min.y && !overlap(line, log), "{at}: {rim:?} {line:?} {log:?}");
                    assert!(log.height() > 100.0 && log.min.y >= 0.0, "{at}: {log:?} is on the screen");
                    // On 1280x720 the TEAM button stood in the middle of the chat log.
                    let pill = with::<crate::gui::team_status::TeamColumn>(&mut app)[0];
                    let pill = rect_of(app.world(), pill).expect("the TEAM button");
                    let sides = with::<HudPart>(&mut app)
                        .into_iter()
                        .find(|e| app.world().get::<HudPart>(*e) == Some(&HudPart::SidesLabel))
                        .and_then(|e| rect_of(app.world(), e));
                    let clock = with::<HudPart>(&mut app)
                        .into_iter()
                        .find(|e| app.world().get::<HudPart>(*e) == Some(&HudPart::VpTicker))
                        .and_then(|e| rect_of(app.world(), e));
                    if (w, h) == (1280.0, 720.0) || h >= 900.0 {
                        assert!(!overlap(pill, log), "{at}: TEAM {pill:?} on the chat log {log:?}");
                    }
                    if let (Some(sides), Some(clock)) = (sides, clock) {
                        assert!(!overlap(sides, clock), "{at}: {sides:?} under the victory points {clock:?}");
                    }
                    if layout == HudLayout::Compact {
                        continue;
                    }
                    for card in with::<RosterEntryUi>(&mut app) {
                        let card = rect_of(app.world(), card).expect("a card");
                        assert!(!overlap(card, rim), "{at}: {card:?} on the minimap {rim:?}");
                    }
                }
            }
        }
    }
}

/// Compact with the unit bar at the top right, as Classic has it: clear of everything too.
#[test]
fn playtest_fix_the_compact_roster_also_stands_at_the_top_right() {
    for (w, h) in SCREENS {
        let top = GameOptions {
            compact_unit_bar_position: UnitBarPosition::TopRight,
            ..options(HudLayout::Compact, HudScale::Auto, MinimapSize::ExtraLarge)
        };
        let mut app = hud(w, h, top);
        pick_commander(&mut app);
        let screen = Vec2::new(w, h) / app.world().resource::<UiScale>().0;
        let blocks = blocks(&mut app, HudLayout::Compact);
        let roster = &blocks.iter().find(|(name, _)| *name == "roster").unwrap().1;
        assert!(roster.iter().all(|r| r.min.x > screen.x * 0.5 && r.max.x <= screen.x && r.max.y < screen.y * 0.6), "{w}x{h}: {roster:?}");
        for (name, rects) in blocks.iter().filter(|(name, _)| *name != "roster") {
            for (a, b) in roster.iter().flat_map(|a| rects.iter().map(move |b| (a, b))) {
                assert!(!overlap(*a, *b), "{w}x{h}: {a:?} over {name} {b:?}");
            }
        }
    }
}

/// Where Company of Heroes 3 has things.
#[test]
fn compact_has_everything_where_coh3_has_it() {
    for (w, h) in SCREENS {
        let mut app = hud(w, h, options(HudLayout::Compact, HudScale::Auto, MinimapSize::ExtraLarge));
        pick_commander(&mut app);
        let at = format!("{w}x{h}");
        let canvas = Vec2::new(w, h) / app.world().resource::<UiScale>().0;
        let near = |a: f32, b: f32| (a - b).abs() < 1.5;

        // Bottom left: buttons, minimap, base tabs, notifications.
        let controls = dock(&mut app, CompactDock::Controls).unwrap();
        let tabs = dock(&mut app, CompactDock::BaseTabs).unwrap();
        let surface = with::<MinimapInteractive>(&mut app);
        let map = surface.into_iter().find_map(|e| rect_of(app.world(), e)).unwrap();
        assert!(near(controls.min.x, 0.0) && near(controls.max.y, canvas.y), "{at}: {controls:?}");
        assert!(tabs.max.y <= map.min.y && map.max.y <= controls.min.y, "{at}: {tabs:?} {map:?} {controls:?}");
        let feed = with::<EventFeedContainer>(&mut app)[0];
        let Val::Px(feed) = app.world().get::<Node>(feed).unwrap().bottom else { panic!("{at}: the feed") };
        assert!(canvas.y - feed <= tabs.min.y, "{at}: the feed starts above {tabs:?}");

        // Bottom right: the resources on top of the unit card and the command card.
        let card = part_rect(&mut app, HudPart::CommandCard);
        let unit = part_rect(&mut app, HudPart::MainBar);
        let bar = dock(&mut app, CompactDock::Resources).unwrap();
        assert!(near(card.max.x, canvas.x) && near(card.max.y, canvas.y), "{at}: {card:?}");
        assert!(near(unit.max.x, card.min.x) && near(unit.min.y, card.min.y), "{at}: {unit:?} {card:?}");
        assert!(near(unit.max.y, canvas.y), "{at}: {unit:?}");
        assert!(near(bar.min.x, unit.min.x) && near(bar.max.x, card.max.x) && near(bar.max.y, card.min.y), "{at}: {bar:?}");
        let portrait = part_rect(&mut app, HudPart::Portrait);
        assert!(near(portrait.min.x, unit.min.x + 2.0) && portrait.max.x < unit.center().x, "{at}: {portrait:?}");

        // Right edge: the dial over the console, the abilities stacked over the dial.
        let call_ins = part(&mut app, HudPart::CallIns)[0];
        let children = app.world().get::<Children>(call_ins).unwrap().to_vec();
        let dial = rect_of(app.world(), children[0]).expect("the dial");
        assert!(dial.max.y <= bar.min.y && dial.min.x > canvas.x - CALL_INS_W, "{at}: {dial:?}");
        let row = with::<CommanderAbilitiesRow>(&mut app)[0];
        let slots = app.world().get::<Children>(row).unwrap().to_vec();
        let slots: Vec<Rect> = slots.iter().filter_map(|e| rect_of(app.world(), *e)).collect();
        assert_eq!(slots.len(), 5, "{at}");
        assert!(slots.iter().all(|s| s.max.y <= dial.min.y && near(s.center().x, dial.center().x)), "{at}: {slots:?}");
        assert!(slots.windows(2).all(|s| s[1].max.y < s[0].min.y), "{at}: one over the other: {slots:?}");

        // Bottom centre: vehicles over infantry, each centred between the corners.
        let (mut tanks, mut men) = (Vec::new(), Vec::new());
        for e in with::<RosterEntryUi>(&mut app) {
            let id = app.world().get::<RosterEntryUi>(e).unwrap().squad_id;
            let vehicle = app.world().resource::<crate::SimResource>().world.squads[&id].role.is_vehicle();
            let rect = rect_of(app.world(), e).unwrap();
            if vehicle { tanks.push(rect) } else { men.push(rect) }
        }
        let lowest_tank = tanks.iter().map(|r| r.max.y).fold(0.0, f32::max);
        assert!(men.iter().all(|m| m.min.y >= lowest_tank), "{at}: {tanks:?} {men:?}");
        assert!(men.iter().all(|m| near(m.max.y, men[0].max.y)), "{at}: one line of infantry: {men:?}");
        let middle = (corner_width(minimap_factor_in(HudLayout::Compact, MinimapSize::ExtraLarge, canvas)) + unit.min.x) * 0.5;
        for line in [&tanks, &men] {
            let (l, r) = line.iter().fold((f32::MAX, 0.0f32), |(l, r), c| (l.min(c.min.x), r.max(c.max.x)));
            assert!(((l + r) * 0.5 - middle).abs() < 3.0, "{at}: {l}..{r} about {middle}");
        }

        // The top: the ticker and nothing else.
        let label = part(&mut app, HudPart::SidesLabel)[0];
        assert!(rect_of(app.world(), label).is_none(), "{at}: the corner is free");
        let ticker = part(&mut app, HudPart::VpTicker)[0];
        let ticker = extent(app.world(), ticker).unwrap();
        assert!(near(ticker.center().x, canvas.x * 0.5) && ticker.width() < 480.0, "{at}: {ticker:?}");
    }
}

/// The nodes of everything the HUD has, by what they are, in no particular order.
fn picture(app: &mut App) -> Vec<String> {
    let world = app.world_mut();
    let mut all: Vec<String> = world
        .query::<(&Node, Option<&HudPart>, Option<&FollowsMinimap>, Option<&GuiAction>, Has<FactionHudRoot>)>()
        .iter(world)
        .map(|n| format!("{n:?}"))
        .collect();
    all.sort_unstable();
    all
}

/// The option works in the middle of a match, both ways, and leaves nothing behind.
#[test]
fn the_layout_changes_live_and_classic_comes_back_as_it_was() {
    let size = (1920.0, 1080.0);
    let classic = || options(HudLayout::Classic, HudScale::Auto, MinimapSize::ExtraLarge);
    let compact = || options(HudLayout::Compact, HudScale::Auto, MinimapSize::ExtraLarge);
    let mut app = hud(size.0, size.1, classic());
    settle(&mut app);
    let before = picture(&mut app);
    choose(&mut app, size, compact());
    let first = picture(&mut app);
    assert!(dock(&mut app, CompactDock::Resources).is_some());
    for _ in 0..2 {
        choose(&mut app, size, classic());
        assert!(with::<CompactDock>(&mut app).is_empty());
        assert_eq!(picture(&mut app), before);
        choose(&mut app, size, compact());
        assert_eq!(picture(&mut app), first);
    }
    // The unit's description has no room on the Compact card; its numbers stay.
    let described = with::<crate::gui::SelectedUnitDescText>(&mut app);
    assert!(!described.is_empty() && described.iter().all(|e| rect_of(app.world(), *e).is_none()));
    // Moving the Classic unit bar changes nothing here.
    choose(&mut app, size, GameOptions { unit_bar_position: UnitBarPosition::Bottom, ..compact() });
    assert_eq!(picture(&mut app), first);
}

/// Every button on the Compact HUD that is on the screen can be reached with the mouse. The
/// command card is as in Classic, its panels taking turns on the same twelve cells.
#[test]
fn nothing_lies_over_a_button_of_the_compact_hud() {
    for (w, h) in SCREENS {
        for scale in [HudScale::Auto, HudScale::P175] {
            let mut app = hud(w, h, options(HudLayout::Compact, scale, MinimapSize::ExtraLarge));
            pick_commander(&mut app);
            let at = format!("{w}x{h} {}", scale.label());
            let card = part(&mut app, HudPart::CommandCard)[0];
            let world = app.world_mut();
            let blocking: Vec<(Entity, Rect, u32)> = world
                .query::<(Entity, &FocusPolicy, &bevy::ui::ComputedStackIndex)>()
                .iter(world)
                .filter(|(_, policy, _)| **policy == FocusPolicy::Block)
                .map(|(e, _, rank)| (e, rank.0))
                .collect::<Vec<_>>()
                .into_iter()
                .filter_map(|(e, z)| Some((e, rect_of(world, e)?, z)))
                .collect();
            let buttons: Vec<_> =
                blocking
                .iter()
                .filter(|(e, ..)| world.get::<Button>(*e).is_some() && !under(world, *e, card))
                .copied()
                .collect();
            assert!(buttons.len() > 30, "{at}: {}", buttons.len());
            for (e, rect, z) in buttons {
                let over = blocking.iter().find(|(o, r, above)| *o != e && *above > z && r.contains(rect.center()));
                assert!(over.is_none(), "{at}: {} {rect:?} under {over:?}", crate::ui_chrome_tests::describe(world, e));
            }
        }
    }
}

/// The unit card's words, the resources and the buttons fit, a rich player's stock too.
#[test]
fn nothing_on_the_compact_console_is_cut() {
    for (w, h) in SCREENS {
        for scale in [HudScale::Auto, HudScale::P175] {
            let mut app = hud(w, h, options(HudLayout::Compact, scale, MinimapSize::ExtraLarge));
            let mut sim = app.world_mut().resource_mut::<crate::SimResource>();
            let player = &mut sim.world.players[0];
            (player.resources.manpower, player.resources.munitions, player.resources.fuel) = (1888.0, 888.0, 888.0);
            settle(&mut app);
            let at = format!("{w}x{h} {}", scale.label());
            assert_eq!(cut_texts(&mut app), Vec::<String>::new(), "{at}");
            assert_eq!(flat_boxes(&mut app), Vec::<String>::new(), "{at}");
            let bar = dock(&mut app, CompactDock::Resources).unwrap();
            let mut last = bar.min.x;
            let texts = [
                with::<crate::gui::ResMpText>(&mut app)[0],
                with::<crate::gui::ResMunText>(&mut app)[0],
                with::<crate::gui::ResFuelText>(&mut app)[0],
                with::<crate::gui::ResPopText>(&mut app)[0],
            ];
            for text in texts {
                let rect = rect_of(app.world(), text).unwrap();
                assert!(rect.min.x > last && rect.height() < 24.0, "{at}: {rect:?} on one line");
                last = rect.max.x;
            }
            assert!(last < bar.max.x - 120.0, "{at}: clear of the buttons");
        }
    }
}

/// The hover tooltip opens beside the call-ins and over the console, whatever is hovered.
#[test]
fn the_tooltip_covers_neither_the_console_nor_the_call_ins() {
    for (w, h) in SCREENS {
        let mut app = hud(w, h, options(HudLayout::Compact, HudScale::P150, MinimapSize::Compact));
        pick_commander(&mut app);
        let tip = with::<TooltipBox>(&mut app)[0];
        app.world_mut().get_mut::<Node>(tip).unwrap().display = Display::Flex;
        app.world_mut().entity_mut(tip).insert(Visibility::Visible);
        for action in [GuiAction::CommanderSlot(4), GuiAction::HoverCommandPoints, GuiAction::Retreat] {
            app.world_mut().resource_mut::<CommanderModalState>().hovered_action = Some(action);
            settle(&mut app);
            let tip = rect_of(app.world(), tip).expect("the tooltip");
            for (name, rects) in blocks(&mut app, HudLayout::Compact) {
                assert!(rects.iter().all(|r| !overlap(*r, tip)), "{w}x{h} {action:?}: {tip:?} over the {name}");
            }
        }
    }
}

/// The number on every badge that is laid out, with the badge and its box.
fn group_numbers(app: &mut App) -> Vec<(GroupBadge, String, Rect)> {
    with::<GroupBadge>(app)
        .into_iter()
        .filter_map(|e| {
            let rect = rect_of(app.world(), e)?;
            let line = *app.world().get::<Children>(e)?.first()?;
            Some((*app.world().get::<GroupBadge>(e)?, app.world().get::<Text>(line)?.0.clone(), rect))
        })
        .collect()
}

/// #143: in both layouts, on the roster, the strip, the portrait and the building's tab, and
/// after every change of the groups. The small cards show the lowest number their squad is
/// grouped under, the portrait every one.
#[test]
fn every_picture_of_a_grouped_unit_carries_its_number() {
    use crate::control_groups::GroupedStructure;
    use crate::gui::selection_strip::sync_selection_strip;
    for layout in HudLayout::ALL {
        let mut app = hud(1920.0, 1080.0, options(layout, HudScale::Auto, MinimapSize::ExtraLarge));
        app.add_systems(Update, sync_selection_strip.before(sync_group_badges));
        let mut foot: Vec<_> = {
            let squads = &app.world().resource::<SimResource>().world.squads;
            squads.values().filter(|s| s.owner == 0 && !s.role.is_vehicle()).map(|s| s.id).collect()
        };
        foot.sort_unstable();
        app.world_mut().resource_mut::<PlayerControlState>().selected = foot[..3].iter().copied().collect();
        settle(&mut app);
        let on = |app: &mut App, wanted: fn(&GroupBadge) -> bool| {
            let mut all = group_numbers(app);
            all.retain(|(badge, ..)| wanted(badge));
            all.sort_by(|a, b| a.2.min.x.total_cmp(&b.2.min.x));
            all.into_iter().map(|(_, text, _)| text).collect::<Vec<_>>()
        };
        let roster = |b: &GroupBadge| matches!(b, GroupBadge::Squad(_));
        let strip = |b: &GroupBadge| *b == GroupBadge::Strip;
        let portrait = |b: &GroupBadge| *b == GroupBadge::Portrait;
        let tab = |b: &GroupBadge| matches!(b, GroupBadge::Tab(_));
        assert_eq!(on(&mut app, roster), ["3", "0"], "{layout:?}: the first squad is in groups 3 and 0");
        assert_eq!(on(&mut app, strip), ["3", "0"], "{layout:?}: the third squad is in none");
        assert_eq!(on(&mut app, portrait), ["3 0"], "{layout:?}");
        assert!(on(&mut app, tab).is_empty());

        app.world_mut().resource_mut::<PlayerControlState>().control_groups.remove(&3);
        app.update();
        assert_eq!((on(&mut app, roster), on(&mut app, strip)), (vec!["0".into(), "0".into()], vec!["0".into(), "0".into()]));
        assert_eq!(on(&mut app, portrait), ["0"], "{layout:?}");

        // The base's own building, on its tab whatever is selected and on the portrait once it is.
        let hq = app.world().resource::<SimResource>().world.buildings.iter().find(|b| b.owner == 0).unwrap().id;
        let mut ctrl = app.world_mut().resource_mut::<PlayerControlState>();
        ctrl.structure_groups.insert(7, vec![GroupedStructure::Building(hq)]);
        app.update();
        assert_eq!((on(&mut app, tab), on(&mut app, portrait)), (vec!["7".to_string()], vec!["0".to_string()]), "{layout:?}");
        crate::input::select_building(&mut app.world_mut().resource_mut::<PlayerControlState>(), hq);
        settle(&mut app);
        assert_eq!((on(&mut app, tab), on(&mut app, portrait)), (vec!["7".to_string()], vec!["7".to_string()]), "{layout:?}");
        assert!(on(&mut app, strip).is_empty(), "{layout:?}");

        let mut ctrl = app.world_mut().resource_mut::<PlayerControlState>();
        (ctrl.control_groups, ctrl.structure_groups) = Default::default();
        app.update();
        assert!(group_numbers(&mut app).is_empty(), "{layout:?}");
    }
}

/// A number lies over the wash of a selected card and shares its corner with nothing: no star,
/// health bar, helper tag, warning or status pill, on normal and on large cards.
#[test]
fn a_group_number_keeps_clear_of_the_other_marks_of_a_card() {
    use crate::gui::selection_strip::sync_selection_strip;
    use crate::gui::{RosterSelectFrame, RosterStatusBadge, RosterVetStar, RosterWarningBadge, sync_roster_selection_frames};
    use crate::qol::{RosterHelperBadge, size_roster_cards, spawn_helper_tags};
    for layout in HudLayout::ALL {
        for (large, scale) in [(false, HudScale::Auto), (true, HudScale::Auto), (false, HudScale::P75)] {
            let options = GameOptions { large_roster_cards: large, ..options(layout, scale, MinimapSize::ExtraLarge) };
            let mut app = hud(1920.0, 1080.0, options);
            app.add_systems(
                Update,
                (sync_selection_strip, spawn_helper_tags, sync_roster_selection_frames).before(sync_group_badges),
            )
            .add_systems(Update, size_roster_cards.after(sync_group_badges));
            let ids: Vec<_> = app.world().resource::<SimResource>().world.squads.values().filter(|s| s.owner == 0).map(|s| s.id).collect();
            {
                let mut ctrl = app.world_mut().resource_mut::<PlayerControlState>();
                ctrl.selected = ids.iter().copied().collect();
                ctrl.control_groups = [(8, ids.iter().copied().collect())].into();
                // Five stars on some, every mark on all: their own systems do not run again.
                let world = &mut app.world_mut().resource_mut::<SimResource>().world;
                for id in &ids[..5] {
                    world.squads.get_mut(id).unwrap().vet_level = 3;
                }
            }
            settle(&mut app);
            let mut marks: Vec<Entity> = with::<RosterHelperBadge>(&mut app);
            marks.extend(with::<RosterStatusBadge>(&mut app));
            marks.extend(with::<RosterWarningBadge>(&mut app));
            for mark in &marks {
                if let Some(mut text) = app.world_mut().get_mut::<Text>(*mark) {
                    text.0 = "AR".into();
                }
                app.world_mut().get_mut::<Node>(*mark).unwrap().display = Display::Flex;
            }
            app.world_mut().run_schedule(PostUpdate);
            marks.extend(with::<RosterVetStar>(&mut app));
            let marks: Vec<Rect> = marks.into_iter().filter_map(|e| rect_of(app.world(), e)).collect();
            let numbers = group_numbers(&mut app);
            assert!(numbers.iter().filter(|(b, ..)| matches!(b, GroupBadge::Squad(_))).count() == ids.len());
            for (badge, _, rect) in &numbers {
                for mark in &marks {
                    // Neighbours may touch, by the pixel that rounding takes.
                    let inner = Rect::from_center_half_size(mark.center(), (mark.half_size() - 0.6).max(Vec2::ZERO));
                    assert!(!overlap(*rect, inner), "{layout:?} large {large} {scale:?}: {badge:?} {rect:?} on {mark:?}");
                }
            }
            for frame in with::<RosterSelectFrame>(&mut app) {
                let card = app.world().get::<ChildOf>(frame).unwrap().parent();
                let wash = app.world().get::<ZIndex>(frame).unwrap().0;
                for child in app.world().get::<Children>(card).unwrap() {
                    if app.world().get::<GroupBadge>(*child).is_some() {
                        assert!(app.world().get::<ZIndex>(*child).unwrap().0 > wash, "over the wash");
                    }
                }
            }
            assert!(cut_texts(&mut app).iter().all(|t| !t.contains('8')), "{layout:?}: {:?}", cut_texts(&mut app));
        }
    }
}

/// #96: what a building or a bunker is upgraded with stands beside the grid, as many tiles as
/// there are, clear of the grid, the portrait and the text, on the smallest and the largest HUD.
#[test]
fn a_structures_upgrade_tiles_keep_to_their_own_place() {
    use crate::gui::bunker_card_tests::{bunker, stand};
    use poz2_sim::BuildingKind as B;
    let mut problems = std::collections::BTreeSet::new();
    let mut most = 0;
    for (w, h) in [(1280.0, 720.0), (1920.0, 1080.0), (3840.0, 2160.0)] {
        let mut app = hud(w, h, GameOptions::default());
        for faction in [Faction::Soviet, Faction::Wehrmacht, Faction::UsForces, Faction::Okw, Faction::British] {
            let mut structures = Vec::new();
            {
                let world = &mut app.world_mut().resource_mut::<SimResource>().world;
                world.players[0].faction = faction;
                for kind in [B::Hq, B::Barracks, B::SupportDepot, B::MotorPool, B::TankDepot] {
                    structures.push((format!("{kind:?}"), Some(stand(world, kind)), None));
                }
                if faction == Faction::Wehrmacht {
                    structures.push(("bunker".to_string(), None, Some(bunker(world))));
                }
            }
            for (layout, scale) in HudLayout::ALL.into_iter().flat_map(|l| HudScale::ALL.map(|s| (l, s))) {
                choose(&mut app, (w, h), options(layout, scale, MinimapSize::default()));
                for (name, building, defense) in &structures {
                    let mut ctrl = app.world_mut().resource_mut::<PlayerControlState>();
                    ctrl.selected.clear();
                    (ctrl.selected_building, ctrl.selected_defense) = (*building, *defense);
                    settle(&mut app);
                    let mut tiles = Vec::new();
                    let column = with::<SpecialUpgradeColumn>(&mut app)[0];
                    let kids = app.world().get::<Children>(column).map(|c| c.to_vec()).unwrap_or_default();
                    tiles.extend(kids.into_iter().filter_map(|e| rect_of(app.world(), e)));
                    most = most.max(tiles.len());
                    let bar = part_rect(&mut app, HudPart::MainBar);
                    let others = [HudPart::CommandCard, HudPart::Portrait, HudPart::TextColumn];
                    let others = others.map(|p| (p, part_rect(&mut app, p)));
                    for (i, tile) in tiles.iter().enumerate() {
                        let mut over: Vec<String> =
                            others.iter().filter(|(_, r)| overlap(*tile, *r)).map(|(p, _)| format!("over {p:?}")).collect();
                        if tiles[i + 1..].iter().any(|t| overlap(*tile, *t)) {
                            over.push("over another".to_string());
                        }
                        if !(bar.contains(tile.min) && bar.contains(tile.max)) {
                            over.push("off the bar".to_string());
                        }
                        for what in over {
                            problems.insert(format!("{layout:?} {faction:?} {name}, {} tiles: {what}", tiles.len()));
                        }
                    }
                }
            }
        }
    }
    assert!(most >= 3, "{most}");
    assert!(problems.is_empty(), "most {most}\n{}", problems.into_iter().collect::<Vec<_>>().join("\n"));
}

/// A squad with three upgrades on offer keeps its text clear of the tiles.
#[test]
fn the_upgrade_tiles_never_cover_the_units_text() {
    let mut app = hud(1920.0, 1080.0, options(HudLayout::Compact, HudScale::Auto, MinimapSize::ExtraLarge));
    // The card's own sync would hide them again.
    app.world_mut().resource_mut::<PlayerControlState>().selected.clear();
    settle(&mut app);
    let column = with::<SpecialUpgradeColumn>(&mut app)[0];
    let tiles = app.world().get::<Children>(column).unwrap().to_vec();
    let mut schedule = Schedule::default();
    schedule.add_systems(place_compact);
    for shown in [1usize, 2, 4] {
        app.world_mut().get_mut::<Node>(column).unwrap().display = Display::Flex;
        for (i, tile) in tiles.iter().enumerate() {
            app.world_mut().get_mut::<Node>(*tile).unwrap().display =
                if i < shown { Display::Flex } else { Display::None };
        }
        for _ in 0..3 {
            schedule.run(app.world_mut());
            app.world_mut().run_schedule(PostUpdate);
        }
        let strip = dock(&mut app, CompactDock::Upgrades).expect("the tiles");
        let text = part_rect(&mut app, HudPart::TextColumn);
        let portrait = part_rect(&mut app, HudPart::Portrait);
        let card = part_rect(&mut app, HudPart::MainBar);
        assert!(!overlap(strip, text) && !overlap(strip, portrait), "{shown}: {strip:?} {text:?} {portrait:?}");
        assert!(card.contains(strip.min) && card.contains(strip.max), "{shown}: {strip:?} in {card:?}");
    }
}

/// CAM takes the view back to the match's opening angle and height, where the camera stands.
#[test]
fn the_cam_button_levels_the_camera_and_leaves_it_where_it_is() {
    use bevy::input::mouse::{MouseMotion, MouseWheel};
    let mut app = App::new();
    app.add_plugins(MinimalPlugins)
        .init_resource::<ButtonInput<KeyCode>>()
        .init_resource::<ButtonInput<MouseButton>>()
        .add_message::<MouseMotion>()
        .add_message::<MouseWheel>()
        .add_systems(Update, crate::camera::update_rts_camera);
    let turned = crate::camera::RtsCamera {
        focus: Vec3::new(12.0, 0.0, -7.0),
        distance: 25.0,
        yaw: 1.3,
        pitch: 0.4,
        bounds_half_x: 200.0,
        bounds_half_z: 200.0,
        base_elevation: 0.0,
    };
    app.world_mut().spawn((turned, Transform::default()));
    let button = app.world_mut().spawn((CameraResetButton, Interaction::None)).id();
    let view = |app: &mut App| {
        let cam = app.world_mut().query::<&crate::camera::RtsCamera>().single(app.world()).unwrap();
        (cam.focus.x, cam.focus.z, cam.yaw, cam.pitch, cam.distance)
    };
    app.update();
    assert_eq!(view(&mut app), (12.0, -7.0, 1.3, 0.4, 25.0), "nothing pressed");
    *app.world_mut().get_mut::<Interaction>(button).unwrap() = Interaction::Pressed;
    app.update();
    let want = (crate::camera::DEFAULT_CAMERA_PITCH, crate::opening_camera_distance(None));
    assert_eq!(view(&mut app), (12.0, -7.0, 0.0, want.0, want.1));
}

/// The Team Status panel's text keeps off its riveted frame, and the panel off the minimap.
#[test]
fn the_team_status_panel_keeps_its_text_off_the_frame() {
    use crate::gui::team_status::paint_team_commanders;
    use crate::gui::{M41HudText, TeamOverlayPanel, sync_m41_hud};
    for layout in [HudLayout::Classic, HudLayout::Compact] {
        for (w, h) in SCREENS {
            let mut app = hud(w, h, options(layout, HudScale::Auto, MinimapSize::ExtraLarge));
            // Its portraits make the panel taller.
            app.add_message::<crate::audio::GameSfx>()
                .add_systems(Update, (sync_m41_hud, paint_team_commanders).chain());
            let mut ctrl = app.world_mut().resource_mut::<PlayerControlState>();
            (ctrl.team_overlay.pinned, ctrl.team_overlay.visible) = (true, true);
            settle(&mut app);
            let what = format!("{layout:?} {w}x{h}");
            let panel = with::<TeamOverlayPanel>(&mut app)[0];
            let frame = rect_of(app.world(), panel).expect("the panel");
            let mut lines = 0;
            for text in with::<M41HudText>(&mut app) {
                if !under(app.world(), text, panel) {
                    continue;
                }
                let Some(rect) = rect_of(app.world(), text) else { continue };
                lines += 1;
                let line = &app.world().get::<Text>(text).unwrap().0;
                let (dx, dy) = (22.0, 20.0);
                assert!(rect.min.x >= frame.min.x + dx && rect.max.x <= frame.max.x - dx, "{what}: {line} {rect:?} {frame:?}");
                assert!(rect.min.y >= frame.min.y + dy && rect.max.y <= frame.max.y - dy, "{what}: {line} {rect:?} {frame:?}");
            }
            assert_eq!(lines, 1 + 4 * 6, "{what}: the header, and the name, the army and four figures of each of four players");
            let cut = cut_texts(&mut app);
            assert!(cut.is_empty(), "{what}: {cut:?}");
            for map in with::<MinimapInteractive>(&mut app) {
                if let Some(map) = rect_of(app.world(), map) {
                    assert!(!overlap(frame, map), "{what}: {frame:?} lies on the minimap {map:?}");
                }
            }
        }
    }
}

/// Both rows of both layouts, as they stand on the screen from left to right.
#[test]
fn the_roster_stands_in_the_order_of_the_control_groups() {
    let (w, h) = SCREENS[1];
    for layout in [HudLayout::Classic, HudLayout::Compact] {
        let mut app = hud(w, h, options(layout, HudScale::Auto, MinimapSize::default()));
        let army = |app: &App, vehicles: bool| {
            let sim = app.world().resource::<SimResource>();
            let mut ids: Vec<_> = sim
                .world
                .squads
                .values()
                .filter(|s| s.owner == 0 && s.role.is_vehicle() == vehicles)
                .map(|s| s.id)
                .collect();
            ids.sort_unstable();
            ids
        };
        let (foot, tanks) = (army(&app, false), army(&app, true));
        let group = |app: &mut App, number: u8, ids: &[poz2_sim::SquadId]| {
            app.world_mut().resource_mut::<PlayerControlState>().control_groups.insert(number, ids.iter().copied().collect());
        };
        // The row's cards by where they stand: line by line, each from the left.
        let shown = |app: &mut App, of: &[poz2_sim::SquadId]| {
            let mut cards: Vec<(i32, i32, poz2_sim::SquadId)> = with::<RosterEntryUi>(app)
                .into_iter()
                .filter_map(|e| {
                    let id = app.world().get::<RosterEntryUi>(e)?.squad_id;
                    let at = rect_of(app.world(), e)?.center();
                    of.contains(&id).then_some((at.y as i32, at.x as i32, id))
                })
                .collect();
            // Compact grows upwards: its first line is the lowest.
            cards.sort_by_key(|(y, x, _)| (if layout == HudLayout::Compact { -y } else { *y }, *x));
            cards.into_iter().map(|(.., id)| id).collect::<Vec<_>>()
        };
        let order = |all: &[poz2_sim::SquadId], first: &[usize]| {
            let grouped: Vec<_> = first.iter().map(|&i| all[i]).collect();
            grouped.iter().copied().chain(all.iter().copied().filter(|id| !grouped.contains(id))).collect::<Vec<_>>()
        };
        app.world_mut().resource_mut::<PlayerControlState>().control_groups.clear();
        settle(&mut app);
        assert_eq!(shown(&mut app, &foot), foot, "{layout:?}: no groups, as they were built");

        // 0 comes after 9; a group with both kinds sorts each in its own row.
        group(&mut app, 0, &[foot[0]]);
        group(&mut app, 9, &[foot[1]]);
        group(&mut app, 2, &[foot[6], foot[4], tanks[3]]);
        group(&mut app, 1, &[foot[7], tanks[2]]);
        app.update();
        assert_eq!(shown(&mut app, &foot), order(&foot, &[7, 4, 6, 1, 0]), "{layout:?}: on the very next frame");
        assert_eq!(shown(&mut app, &tanks), order(&tanks, &[2, 3]), "{layout:?}");

        // Assigned anew, and taken away.
        group(&mut app, 1, &[foot[3]]);
        app.world_mut().resource_mut::<PlayerControlState>().control_groups.remove(&2);
        app.update();
        assert_eq!(shown(&mut app, &foot), order(&foot, &[3, 1, 0]), "{layout:?}");
        assert_eq!(shown(&mut app, &tanks), tanks, "{layout:?}");
    }
}

/// #48: a plane on the minimap moves with every frame, not with the picture's seven redraws a
/// second, and is not drawn past the rim.
#[test]
fn a_plane_crosses_the_minimap_without_a_jerk() {
    use crate::minimap::{PlaneIcon, PlaneOnMap, PlaneSky, fly_map_planes};
    let mut app = hud(1920.0, 1080.0, options(HudLayout::Classic, HudScale::Auto, MinimapSize::ExtraLarge));
    let minimap = {
        let world = app.world_mut();
        world.resource_scope(|world, sim: Mut<SimResource>| {
            let mut images = world.resource_mut::<Assets<Image>>();
            crate::minimap::init_minimap_state(sim.world.map(), None, 256, &mut images)
        })
    };
    app.insert_resource(minimap).add_systems(
        PostUpdate,
        fly_map_planes.before(bevy::ui::UiSystems::Layout),
    );
    let east = Quat::from_rotation_y(std::f32::consts::FRAC_PI_2);
    let plane = app
        .world_mut()
        .spawn((PlaneOnMap { team: 0 }, Transform::from_xyz(-10.0, 30.0, 5.0).with_rotation(east)))
        .id();
    settle(&mut app);
    let bezel = with::<PlaneSky>(&mut app)
        .into_iter()
        .find(|e| app.world().get::<PlaneSky>(*e) == Some(&PlaneSky::Bezel))
        .expect("the bezel's picture");
    let icon = with::<PlaneIcon>(&mut app)[0];
    assert_eq!(app.world().get::<ChildOf>(icon).map(|p| p.parent()), Some(bezel), "none on the closed map");
    let place = |app: &App| {
        let at = app.world().get::<UiGlobalTransform>(icon).unwrap().translation;
        let shown = *app.world().get::<Visibility>(icon).unwrap() != Visibility::Hidden;
        (at, shown)
    };
    let mut path = vec![place(&app)];
    for step in 1..=5 {
        app.world_mut().get_mut::<Transform>(plane).unwrap().translation.x = -10.0 + step as f32;
        app.update();
        path.push(place(&app));
    }
    assert!(path.iter().all(|(_, shown)| *shown));
    let steps: Vec<Vec2> = path.windows(2).map(|w| w[1].0 - w[0].0).collect();
    for step in &steps {
        assert!(step.x > 0.1 && step.y.abs() < 1.0e-3, "to the east with every frame: {steps:?}");
        assert!((step.x - steps[0].x).abs() < 0.01, "evenly: {steps:?}");
    }
    // Its nose, up in the icon, points to the right.
    let nose = app.world().get::<UiTransform>(icon).unwrap().rotation * Vec2::NEG_Y;
    assert!(nose.x > 0.999, "{nose}");

    // #148: it is as large as the player has the maps' icons, about the same place.
    let width = |app: &App| app.world().get::<ComputedNode>(icon).unwrap().size().x;
    let (at, plain) = (place(&app).0, width(&app));
    app.add_systems(Update, crate::minimap::update_minimap_texture);
    for (size, want) in [(1.5, 1.5), (0.7, 0.7), (1.0, 1.0)] {
        app.world_mut().resource_mut::<GameOptions>().minimap_icon_size = size;
        settle(&mut app);
        assert!((width(&app) / plain - want).abs() < 0.05, "{size}: {} of {plain}", width(&app));
        assert!((place(&app).0 - at).length() < 1.0, "{size}: {} from {at}", place(&app).0);
    }

    app.world_mut().get_mut::<Transform>(plane).unwrap().translation.x = 5_000.0;
    app.update();
    assert!(!place(&app).1, "past the rim");
    app.world_mut().despawn(plane);
    app.update();
    assert!(!place(&app).1, "gone with its plane");
}
