use poz2_sim::{Faction, SquadRole};

use super::*;
use crate::gui::{
    CommanderAbilitiesRow, CommanderModalState, CommanderPickerRow, EventFeedContainer, TooltipBox,
    sync_command_card_context, sync_hud_faction_rebuild, sync_top_right_roster, update_resource_and_portrait_hud,
};
use crate::hud_scale::{HudScale, MinimapSize, sync_minimap_size, ui_scale_for};
use crate::minimap::MinimapInteractive;
use crate::qol::{UnitBarPosition, place_unit_bar};
use crate::ui_chrome_tests::{cut_texts, flat_boxes, overlap, rect_of, spawn_screen, ui_app, with};

const SCREENS: [(f32, f32); 4] = [(1280.0, 720.0), (1920.0, 1080.0), (2560.0, 1440.0), (3840.0, 2160.0)];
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
            apply_deferred,
            place_compact,
            update_resource_and_portrait_hud,
            sync_command_card_context,
            sync_top_right_roster,
            apply_deferred,
            (place_unit_bar, sync_group_badges, fit_roster_lines, crate::command_tooltip::place_hover_tooltip),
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
        let Some(parent) = world.get::<Parent>(entity) else { return false };
        entity = parent.get();
    }
    true
}

/// The five blocks of the HUD, each as the boxes it is made of.
fn blocks(app: &mut App, layout: HudLayout) -> Vec<(&'static str, Vec<Rect>)> {
    // The Classic taskbar begins under the empty corner of the round map's box.
    let map = with::<MinimapInteractive>(app)
        .into_iter()
        .filter_map(|e| {
            let whole = app.world().get::<Parent>(e)?.get();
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

/// The five blocks stay apart and on the screen on every monitor, whatever the HUD's scale
/// and the minimap's size, in both layouts.
#[test]
fn the_blocks_of_the_hud_never_overlap_in_either_layout() {
    let mut problems = Vec::new();
    for (w, h) in SCREENS {
        let mut app = hud(w, h, GameOptions::default());
        for layout in HudLayout::ALL {
            for scale in HudScale::ALL {
                for size in MinimapSize::ALL {
                    choose(&mut app, (w, h), options(layout, scale, size));
                    pick_commander(&mut app);
                    let at = format!("{w}x{h} {layout:?} {} {size:?}", scale.label());
                    let canvas = Vec2::new(w, h) / app.world().resource::<UiScale>().0;
                    let screen = Rect::from_corners(Vec2::splat(-0.5), canvas + 0.5);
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

/// Where Company of Heroes 3 has things.
#[test]
fn compact_has_everything_where_coh3_has_it() {
    for (w, h) in SCREENS {
        let mut app = hud(w, h, options(HudLayout::Compact, HudScale::Auto, MinimapSize::Standard));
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
        let middle = (corner_width(minimap_factor_in(HudLayout::Compact, MinimapSize::Standard, canvas)) + unit.min.x) * 0.5;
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
    let classic = || options(HudLayout::Classic, HudScale::Auto, MinimapSize::Standard);
    let compact = || options(HudLayout::Compact, HudScale::Auto, MinimapSize::Standard);
    let mut app = hud(size.0, size.1, classic());
    settle(&mut app);
    let before = picture(&mut app);
    choose(&mut app, size, compact());
    let first = picture(&mut app);
    assert!(dock(&mut app, CompactDock::Resources).is_some());
    for _ in 0..2 {
        choose(&mut app, size, classic());
        assert!(with::<CompactDock>(&mut app).is_empty() && with::<GroupBadge>(&mut app).is_empty());
        assert_eq!(picture(&mut app), before);
        choose(&mut app, size, compact());
        assert_eq!(picture(&mut app), first);
    }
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
            let mut app = hud(w, h, options(HudLayout::Compact, scale, MinimapSize::Standard));
            pick_commander(&mut app);
            let at = format!("{w}x{h} {}", scale.label());
            let card = part(&mut app, HudPart::CommandCard)[0];
            let world = app.world_mut();
            let blocking: Vec<(Entity, Rect, u32)> = world
                .query::<(Entity, &FocusPolicy, &ComputedNode)>()
                .iter(world)
                .filter(|(_, policy, _)| **policy == FocusPolicy::Block)
                .map(|(e, _, node)| (e, node.stack_index()))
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
            let mut app = hud(w, h, options(HudLayout::Compact, scale, MinimapSize::Standard));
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
        let mut app = hud(w, h, options(HudLayout::Compact, HudScale::P150, MinimapSize::Large));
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

/// The cards show the lowest number their squad is grouped under, and follow the groups.
#[test]
fn roster_cards_carry_their_control_group() {
    let mut app = hud(1920.0, 1080.0, options(HudLayout::Compact, HudScale::Auto, MinimapSize::Standard));
    let shown = |app: &mut App| {
        let mut all: Vec<_> = with::<GroupBadge>(app)
            .into_iter()
            .filter(|e| rect_of(app.world(), *e).is_some())
            .map(|e| (app.world().get::<GroupBadge>(e).unwrap().0, app.world().get::<Text>(e).unwrap().0.clone()))
            .collect();
        all.sort_unstable();
        all.into_iter().map(|(_, text)| text).collect::<Vec<_>>()
    };
    assert_eq!(shown(&mut app), ["3", "0"], "the first squad is in groups 3 and 0");
    app.world_mut().resource_mut::<PlayerControlState>().control_groups.remove(&3);
    settle(&mut app);
    assert_eq!(shown(&mut app), ["0", "0"]);
    app.world_mut().resource_mut::<PlayerControlState>().control_groups.clear();
    settle(&mut app);
    assert!(shown(&mut app).is_empty());
}

/// A squad with three upgrades on offer keeps its text clear of the tiles.
#[test]
fn the_upgrade_tiles_never_cover_the_units_text() {
    let mut app = hud(1920.0, 1080.0, options(HudLayout::Compact, HudScale::Auto, MinimapSize::Standard));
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
        .add_event::<MouseMotion>()
        .add_event::<MouseWheel>()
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
        let cam = app.world_mut().query::<&crate::camera::RtsCamera>().single(app.world());
        (cam.focus.x, cam.focus.z, cam.yaw, cam.pitch, cam.distance)
    };
    app.update();
    assert_eq!(view(&mut app), (12.0, -7.0, 1.3, 0.4, 25.0), "nothing pressed");
    *app.world_mut().get_mut::<Interaction>(button).unwrap() = Interaction::Pressed;
    app.update();
    let want = (crate::camera::DEFAULT_CAMERA_PITCH, crate::camera::DEFAULT_CAMERA_DISTANCE);
    assert_eq!(view(&mut app), (12.0, -7.0, 0.0, want.0, want.1));
}
