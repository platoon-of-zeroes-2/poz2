//! Every line of text in a window that was hidden is drawn when the window opens, whatever
//! happened to the UI scale while it was hidden (`ui_park`).
//!
//! The Options and Hotkeys windows once opened without a title, a section header or a row
//! label on a 4K screen. Their own tests saw nothing: they ran without `UiParkPlugin`, and
//! at one UI scale from the first frame on.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use bevy::prelude::*;
use bevy::render::{ExtractSchedule, RenderApp};
use bevy::text::TextLayoutInfo;
use bevy::ui::CalculatedClip;
use bevy::ui_render::{ExtractedUiItem, ExtractedUiNodes};
use bevy::window::{PrimaryWindow, WindowResized};

use crate::gui::{OptionsModalRoot, UiIconBank};
use crate::hud_panels::HudStylePlugin;
use crate::hud_scale::sync_responsive_ui_scale;
use crate::keybinds::KeybindModalRoot;
use crate::lobby::{GameOptions, LobbyState};
use crate::test_pictures::Stage;
use crate::typography::{TypographyPlugin, extract_text_shadows, shadow_color};
use crate::ui_chrome::UiChromePlugin;
use crate::ui_chrome_tests::{retail, ui_app, with};
use crate::ui_font::{UiFontChoice, UiFontPlugin, UiFontSource, load_ui_font};
use crate::ui_park::{ParkedUiRoot, UiParkPlugin, unpark_shown_ui_roots};

/// The texts under `root` that are shown when it is: not empty, and under no hidden node.
fn texts_under(world: &World, root: Entity) -> Vec<Entity> {
    let mut found = Vec::new();
    let mut stack = vec![root];
    while let Some(e) = stack.pop() {
        if e != root && world.get::<Node>(e).is_some_and(|n| n.display == Display::None) {
            continue;
        }
        if world.get::<Text>(e).is_some_and(|t| !t.0.trim().is_empty()) {
            found.push(e);
        }
        stack.extend(world.get::<Children>(e).into_iter().flatten().copied());
    }
    found
}

/// What keeps the text from being drawn whole, if anything.
fn fault(world: &World, e: Entity) -> Option<String> {
    let line = &world.get::<Text>(e)?.0;
    // Physical pixels, as the text layout counts them.
    let size = world.get::<ComputedNode>(e)?.size();
    let layout = world.get::<TextLayoutInfo>(e)?;
    let color = world.get::<TextColor>(e)?.0;
    let bad = layout.glyphs.is_empty()
        || size.x < 1.0
        || size.y < 1.0
        || size.y + 1.0 < layout.size.y
        || color.alpha() < 0.1;
    bad.then(|| format!("{line:?}: {} glyphs of {} in {size}, {color:?}", layout.glyphs.len(), layout.size))
}

/// The hidden screen the test shows, over whatever its own systems say.
#[derive(Resource, Default)]
struct Opened(Option<Entity>);

fn show_opened(opened: Res<Opened>, mut nodes: Query<&mut Node>) {
    if let Some(mut node) = opened.0.and_then(|root| nodes.get_mut(root).ok()) {
        node.display = Display::Flex;
    }
}

/// Every screen the client keeps hidden, in a window that grows from 1080p to 4K or shrinks
/// while they are hidden: each opens with all its text.
#[test]
fn every_screen_hidden_through_a_scale_change_opens_with_all_its_text() {
    for (before, after) in [((1920.0, 1080.0), (3840.0, 2160.0)), ((3840.0, 2160.0), (1280.0, 720.0))] {
        let mut app = ui_app(before.0, before.1);
        app.insert_resource(LobbyState::new(Vec::new(), "maps/test.sgb", true))
            .init_resource::<Opened>()
            .init_resource::<crate::lobby::online::OnlineState>()
            .insert_resource(crate::main_menu::MainMenu { shown: false })
            .add_plugins((
                UiParkPlugin,
                crate::encyclopedia::EncyclopediaPlugin,
                crate::mod_manager::ModManagerPlugin,
                crate::party_and_ladder::PartyAndLadderPlugin,
                crate::asset_packer_ui::AssetPackerPlugin { remember: false },
                crate::map_vetoes::MapVetoesPlugin { live: false },
            ))
            .add_systems(PreUpdate, sync_responsive_ui_scale)
            .add_systems(PostUpdate, show_opened.before(unpark_shown_ui_roots));
        let bank = app.world_mut().remove_resource::<UiIconBank>().expect("icon bank");
        app.world_mut().resource_scope(|world, mut images: Mut<Assets<Image>>| {
            let mut commands = world.commands();
            commands.spawn((Node::default(), Text::new("always shown")));
            crate::gui::spawn_options_modal(&mut commands, &GameOptions::default());
            crate::keybinds::spawn_keybind_modal(&mut commands, &crate::keybinds::KeybindConfig::default());
            crate::gui::spawn_pause_menu(&mut commands);
            crate::postgame::spawn_postgame_ui(&mut commands, &mut images, &mut Default::default(), &bank);
        });
        app.world_mut().flush();
        app.insert_resource(bank);
        for _ in 0..5 {
            app.update();
        }

        let scale = app.world().resource::<UiScale>().0;
        let window = with::<PrimaryWindow>(&mut app)[0];
        app.world_mut().get_mut::<Window>(window).unwrap().resolution.set(after.0, after.1);
        app.world_mut().write_message(WindowResized { window, width: after.0, height: after.1 });
        for _ in 0..5 {
            app.update();
        }
        assert_ne!(app.world().resource::<UiScale>().0, scale, "the test needs a change of scale");

        let hidden = with::<ParkedUiRoot>(&mut app);
        for modal in [with::<OptionsModalRoot>(&mut app)[0], with::<KeybindModalRoot>(&mut app)[0]] {
            assert!(hidden.contains(&modal), "a hidden window is parked");
        }
        let (mut screens, mut faults) = (0, Vec::new());
        for root in hidden {
            // The first frame it is shown is already whole.
            app.world_mut().resource_mut::<Opened>().0 = Some(root);
            app.update();
            let world = app.world();
            assert!(world.get::<ParkedUiRoot>(root).is_none(), "a shown screen is not parked");
            let texts = texts_under(world, root);
            screens += usize::from(!texts.is_empty());
            faults.extend(texts.into_iter().filter_map(|e| fault(world, e)));
            app.world_mut().resource_mut::<Opened>().0 = None;
            app.world_mut().get_mut::<Node>(root).unwrap().display = Display::None;
            for _ in 0..2 {
                app.update();
            }
        }
        assert_eq!(faults, Vec::<String>::new(), "{before:?} to {after:?}");
        assert!(screens >= 6, "only {screens} hidden screens hold text");
    }
}

/// How many runs of glyphs the renderer was handed for each text: its shadows (dark) and
/// its letters.
type Runs = Arc<Mutex<HashMap<Entity, (usize, usize)>>>;

/// The client's UI plugins under Bevy's real renderer, and what they hand it.
fn stage(w: u32, h: u32) -> Option<(Stage, Runs)> {
    let faces = retail().map(|r| r.faces.clone()).unwrap_or_default();
    let choice = match faces.body.clone() {
        Some(bytes) => UiFontChoice { bytes: Some(bytes), source: UiFontSource::Retail },
        None => load_ui_font(None),
    };
    let runs = Runs::default();
    let seen = runs.clone();
    let mut stage = Stage::new(w, h, |app| {
        app.add_plugins((
            UiFontPlugin { choice },
            HudStylePlugin { bold: faces.title },
            TypographyPlugin { typewriter: faces.typewriter },
            UiChromePlugin::new(retail().map(|r| &r.vfs)),
            UiParkPlugin,
        ));
        let count = move |nodes: Res<ExtractedUiNodes>| {
            let mut seen = seen.lock().unwrap();
            seen.clear();
            for (text, (_, runs)) in &nodes.uinodes {
                for run in runs.values() {
                    let ExtractedUiItem::Glyphs { glyphs } = &run.item else { continue };
                    let Some(first) = glyphs.first() else { continue };
                    let of = seen.entry(text.id()).or_default();
                    if first.color.luminance() < 0.01 { of.0 += 1 } else { of.1 += 1 }
                }
            }
        };
        app.sub_app_mut(RenderApp).add_systems(ExtractSchedule, count.after(extract_text_shadows));
    })?;
    let camera = stage.look(Transform::from_xyz(0.0, 0.0, 5.0), 2.0, 1.0);
    // There is no window, whose camera would be the UI's by itself.
    stage.app.world_mut().entity_mut(camera).insert(IsDefaultUiCamera);
    Some((stage, runs))
}

fn frames(stage: &mut Stage, count: usize) {
    let mut left = count;
    stage.run(|_| {
        let done = left == 0;
        left = left.saturating_sub(1);
        done
    });
}

/// A 4K screen, drawn for real: Options and Hotkeys open after the UI scale went from 1 to 2.
/// Every line reaches the renderer with its shadow, and is there to read in the picture.
/// With nothing else on the screen, too: the layout forgets the nodes of a camera that has
/// no UI root.
#[test]
fn options_and_hotkeys_are_readable_in_a_real_picture_at_4k() {
    const SCREEN: UVec2 = UVec2::new(3840, 2160);
    for with_hud in [true, false] {
        let Some((mut stage, runs)) = stage(SCREEN.x, SCREEN.y) else { return };
        let mut commands = stage.app.world_mut().commands();
        if with_hud {
            commands.spawn((Node::default(), Text::new("hud")));
        }
        crate::gui::spawn_options_modal(&mut commands, &GameOptions::default());
        crate::keybinds::spawn_keybind_modal(&mut commands, &crate::keybinds::KeybindConfig::default());
        stage.app.world_mut().flush();
        frames(&mut stage, 4);
        stage.app.world_mut().resource_mut::<UiScale>().0 = 2.0;
        frames(&mut stage, 4);

        let options = with::<OptionsModalRoot>(&mut stage.app)[0];
        let hotkeys = with::<KeybindModalRoot>(&mut stage.app)[0];
        for (root, must_show) in [
            (options, ["OPTIONS", "Map Rotation (Minimap & TacMap)", "SAVE & CLOSE"]),
            (hotkeys, ["HOTKEYS", "Attack Move", "Save & Close"]),
        ] {
            stage.app.world_mut().get_mut::<Node>(root).unwrap().display = Display::Flex;
            let picture = stage.shoot();
            let runs = runs.lock().unwrap().clone();
            let world = stage.app.world();
            let mut read = Vec::new();
            for e in texts_under(world, root) {
                assert_eq!(fault(world, e), None);
                let line = &world.get::<Text>(e).unwrap().0;
                let center = world.get::<UiGlobalTransform>(e).unwrap().translation;
                let mut area = Rect::from_center_size(center, world.get::<ComputedNode>(e).unwrap().size());
                if let Some(clip) = world.get::<CalculatedClip>(e) {
                    area = area.intersect(crate::engine_helpers::clip_box(clip));
                }
                let area = area.intersect(Rect::from_corners(Vec2::ZERO, SCREEN.as_vec2()));
                // Scrolled out of view, or all but.
                if area.height() < 16.0 || area.width() < 8.0 {
                    continue;
                }
                let color = world.get::<TextColor>(e).unwrap().0;
                let (shadows, letters) = runs.get(&e).copied().unwrap_or_default();
                assert!(letters > 0, "{line:?} never reaches the renderer");
                assert_eq!(shadows > 0, shadow_color(color.into()).is_some(), "the shadow of {line:?}");
                let ink = color.to_srgba().to_u8_array_no_alpha().map(i32::from);
                let near = |p: [i32; 3]| p.iter().zip(ink).all(|(a, b)| (a - b).abs() < 50);
                let inked = (area.min.y as u32..area.max.y as u32)
                    .flat_map(|y| (area.min.x as u32..area.max.x as u32).map(move |x| (x, y)))
                    .filter(|&(x, y)| near(picture.at(x, y)))
                    .count();
                assert!(inked >= 8, "{line:?} is not in the picture: {inked} px of {ink:?} in {area:?}");
                read.push(line.clone());
            }
            for want in must_show {
                assert!(read.iter().any(|l| l == want), "{want:?} is not in view: {read:?}");
            }
            assert!(read.len() > 25, "a whole window of text: {read:?}");
            stage.app.world_mut().get_mut::<Node>(root).unwrap().display = Display::None;
            frames(&mut stage, 3);
        }
    }
}
