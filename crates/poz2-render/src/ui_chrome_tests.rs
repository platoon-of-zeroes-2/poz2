//! Program checks of the retail chrome, type and layout.
//!
//! The install-backed tests return early on a machine without Company of Heroes 2; the
//! procedural ones always run. Nothing here needs a GPU: screens are laid out by Bevy's own
//! flexbox and text measurement in a windowless app.

use std::collections::HashMap;
use std::sync::OnceLock;

use bevy::input::InputPlugin;
use bevy::prelude::*;
use bevy::text::TextLayoutInfo;
use bevy::ui::widget::NodeImageMode;
use bevy::ui::{CalculatedClip, RelativeCursorPosition};
use bevy::window::{ExitCondition, WindowResolution};
use poz2_art::RgbaIcon;
use poz2_sim::Faction;

use crate::gui::{PreloadedUiIcons, UiIconBank};
use crate::input::PlayerControlState;
use crate::lobby::{
    GameOptions, LobbyMinimapImage, LobbyRosterColumn, LobbySidebar, LobbySlotRow, LobbyState, LobbyTeamHeader,
    LoadoutArt, handle_lobby_ui_and_network, spawn_lobby_overlay,
};
use crate::typography::{RetailFaces, TypographyPlugin};
use crate::ui_chrome::{Chrome, ChromePaint, NoChrome, Plate, UiChromePlugin, insets_fit, load_plates};

/// What the live install supplies, decoded once for every test.
pub(crate) struct Retail {
    pub(crate) vfs: poz2_vfs::Vfs,
    pub(crate) icons: HashMap<String, RgbaIcon>,
    pub(crate) faces: RetailFaces,
}

pub(crate) fn retail() -> Option<&'static Retail> {
    static RETAIL: OnceLock<Option<Retail>> = OnceLock::new();
    RETAIL
        .get_or_init(|| {
            let vfs = crate::british_model_tests::live_vfs()?;
            let icons = PreloadedUiIcons::load_with_kits(&vfs, &[]).icons;
            let faces = RetailFaces::from_vfs(&vfs);
            Some(Retail { vfs, icons, faces })
        })
        .as_ref()
}

/// Distinct visible colours of a sprite, up to 64.
fn visible_colors(icon: &RgbaIcon) -> usize {
    let mut seen = std::collections::HashSet::new();
    for px in icon.rgba.as_chunks::<4>().0.iter().filter(|px| px[3] > 8) {
        seen.insert([px[0], px[1], px[2]]);
        if seen.len() >= 64 {
            break;
        }
    }
    seen.len()
}

fn assert_plate(plate: Plate, icon: &RgbaIcon, inset: [u32; 4], what: &str) {
    assert!(icon.width > 0 && icon.height > 0, "{plate:?} {what}: empty");
    assert_eq!(icon.rgba.len(), (icon.width * icon.height * 4) as usize, "{plate:?} {what}");
    assert!(
        insets_fit(inset, icon.width, icon.height),
        "{plate:?} {what}: {inset:?} in {}x{}",
        icon.width,
        icon.height
    );
    assert!(inset.iter().all(|v| *v > 0), "{plate:?} {what}: a zero inset is no 9-slice");
    let visible = icon.rgba.as_chunks::<4>().0.iter().filter(|px| px[3] > 8).count();
    assert!(visible > 40, "{plate:?} {what}: {visible} visible pixels");
    assert!(visible_colors(icon) >= 3, "{plate:?} {what}: blank");
    // A hollow plate must let the picture through, every other one must cover its middle.
    let at = ((icon.height / 2 * icon.width + icon.width / 2) * 4 + 3) as usize;
    assert_eq!(icon.rgba[at] < 64, plate.is_hollow(), "{plate:?} {what}: alpha {} in the middle", icon.rgba[at]);
}

/// Every chrome sprite the UI names exists in the player's `UIHigh.sga`, has real pixels,
/// and its slice lines fit, for the sprite and for the compact copy small boxes use.
#[test]
fn m71_every_plate_resolves_in_the_live_install() {
    let Some(retail) = retail() else { return };
    let plates = load_plates(Some(&retail.vfs));
    assert_eq!(plates.len(), Plate::ALL.len());
    for plate in Plate::ALL {
        let art = &plates[&plate];
        assert!(art.retail, "{plate:?}: {} did not decode", plate.spec().symbol);
        assert_plate(plate, &art.full, art.inset, "retail");
        assert_plate(plate, &art.compact, art.inset, "retail compact");
        assert!(art.compact.width <= art.full.width && art.compact.height <= art.full.height);
    }
}

/// Without an install every plate is drawn in code, with the same guarantees.
#[test]
fn m71_every_plate_has_a_procedural_stand_in() {
    let plates = load_plates(None);
    for plate in Plate::ALL {
        let art = &plates[&plate];
        assert!(!art.retail);
        assert_plate(plate, &art.full, art.inset, "procedural");
        assert_plate(plate, &art.compact, art.inset, "procedural compact");
    }
}

/// The three embedded faces decode, carry every glyph the HUD needs, and are three faces.
#[test]
fn m71_retail_faces_resolve_in_the_live_install() {
    let Some(retail) = retail() else { return };
    let faces = [&retail.faces.body, &retail.faces.title, &retail.faces.typewriter];
    for (name, face) in ["PT Sans", "PT Serif Bold", "Special Elite"].iter().zip(faces) {
        let bytes = face.as_ref().unwrap_or_else(|| panic!("{name} is missing"));
        assert!(bytes.len() > 10_000, "{name}: {} bytes", bytes.len());
        assert!(crate::ui_font::font_covers(bytes, crate::ui_font::REQUIRED_UI_GLYPHS), "{name}");
        assert!(crate::ui_font::tests::bevy_takes(bytes), "{name} does not parse");
    }
    assert_ne!(retail.faces.body, retail.faces.title);
    assert_ne!(retail.faces.title, retail.faces.typewriter);
}

// =======================================================================================
// Screens
// =======================================================================================

/// A windowless app with Bevy's layout, the chrome, the faces of the HUD and (with an install) the
/// retail ones.
pub(crate) fn ui_app(w: f32, h: f32) -> App {
    let retail = retail();
    let mut app = App::new();
    app.add_plugins((
        MinimalPlugins,
        AssetPlugin::default(),
        bevy::window::WindowPlugin {
            primary_window: Some(Window {
                resolution: WindowResolution::new(w as u32, h as u32).with_scale_factor_override(1.0),
                ..default()
            }),
            exit_condition: ExitCondition::DontExit,
            close_when_requested: false,
            ..default()
        },
        TransformPlugin,
        InputPlugin,
        crate::engine_helpers::tests::CameraPlugin,
        ImagePlugin::default(),
        bevy::text::TextPlugin,
        bevy::picking::DefaultPickingPlugins,
        bevy::ui::UiPlugin,
        crate::ui_scroll::UiScrollPlugin,
            crate::ui_layout_fixes::UiLayoutFixesPlugin,
    ));
    app.init_asset::<TextureAtlasLayout>();
    let faces = retail.map(|r| r.faces.clone()).unwrap_or_default();
    if let Some(font) = faces.body.clone().map(Font::from_bytes) {
        crate::engine_helpers::put(&mut app.world_mut().resource_mut::<Assets<Font>>(), &Handle::default(), font);
    }
    app.add_plugins((
        crate::hud_panels::HudStylePlugin { bold: faces.title },
        TypographyPlugin { typewriter: faces.typewriter },
        UiChromePlugin::new(retail.map(|r| &r.vfs)),
    ));
    app.insert_resource(UiScale(crate::hud_scale::ui_scale_for(Vec2::new(w, h), crate::hud_scale::HudScale::Auto, true)));
    let mut pre = PreloadedUiIcons { icons: retail.map(|r| r.icons.clone()).unwrap_or_default() };
    let bank = UiIconBank::upload(&mut pre, &mut app.world_mut().resource_mut::<Assets<Image>>());
    app.insert_resource(bank);
    app.world_mut().spawn(Camera2d);
    // As in the client: the HUD is measured in the faces it is set in.
    set_in_steel(&mut app);
    app
}

/// Run `spawn` with the icon bank, then let layout and chrome settle.
pub(crate) fn spawn_screen(app: &mut App, spawn: impl FnOnce(&mut Commands, &UiIconBank)) {
    let bank = app.world_mut().remove_resource::<UiIconBank>().expect("icon bank");
    spawn(&mut app.world_mut().commands(), &bank);
    app.world_mut().flush();
    app.insert_resource(bank);
    for _ in 0..5 {
        app.update();
    }
}

/// The riveted theme, set in the faces it has.
pub(crate) fn set_in_steel(app: &mut App) {
    app.insert_resource(crate::ui_theme::UiTheme { id: crate::ui_theme::UiThemeId::ClassicGunmetal });
    if !app.is_plugin_added::<crate::ui_theme::UiFacesPlugin>() {
        app.add_plugins(crate::ui_theme::UiFacesPlugin);
    }
    if retail().is_some_and(|retail| retail.faces.body.is_some()) {
        app.insert_resource(crate::ui_font::RetailBody);
    }
}

/// The Custom Match lobby, driven by its real sync system.
pub(crate) fn lobby_app(w: f32, h: f32) -> App {
    let mut app = ui_app(w, h);
    app.init_resource::<PlayerControlState>();
    set_in_steel(&mut app);
    app.add_systems(
        Update,
        (
            handle_lobby_ui_and_network,
            crate::lobby::fit_lobby_button_labels.after(handle_lobby_ui_and_network),
            crate::lobby::sync_team_panel_look,
        ),
    );
    let state = LobbyState::new(Vec::new(), "maps/test.sgb", true);
    let bank = app.world_mut().remove_resource::<UiIconBank>().expect("icon bank");
    spawn_lobby_overlay(&mut app.world_mut().commands(), &state, &bank);
    app.world_mut().flush();
    app.insert_resource(bank);
    app.insert_resource(state);
    for _ in 0..6 {
        app.update();
    }
    app
}

/// Whether an entity is shown. Resolved here: the windowless app runs no visibility pass.
pub(crate) fn shown(world: &World, entity: Entity) -> bool {
    let mut at = Some(entity);
    while let Some(e) = at {
        match world.get::<Visibility>(e) {
            Some(Visibility::Hidden) => return false,
            Some(Visibility::Visible) => return true,
            _ => at = world.get::<ChildOf>(e).map(|p| p.parent()),
        }
    }
    true
}

pub(crate) fn rect_of(world: &World, entity: Entity) -> Option<Rect> {
    let node = world.get::<ComputedNode>(entity)?;
    let visible = shown(world, entity);
    let k = node.inverse_scale_factor();
    // Edges that share a pixel of the screen share a number here.
    let pixels = Rect::from_center_size(world.get::<UiGlobalTransform>(entity)?.translation, node.size());
    (visible && !node.is_empty()).then(|| Rect { min: pixels.min * k, max: pixels.max * k })
}

/// Names an entity by the first text under it.
pub(crate) fn describe(world: &World, entity: Entity) -> String {
    let mut stack = vec![entity];
    while let Some(e) = stack.pop() {
        if let Some(text) = world.get::<Text>(e).filter(|t| !t.0.is_empty()) {
            return format!("{entity} {:?}", text.0);
        }
        stack.extend(world.get::<Children>(e).into_iter().flat_map(|c| c.iter()));
    }
    format!("{entity}")
}

/// Boxes still drawn as a flat fill with a thin border: no chrome, no opt-out.
pub(crate) fn flat_boxes(app: &mut App) -> Vec<String> {
    let world = app.world_mut();
    let mut query = world.query_filtered::<(Entity, &Node, &BackgroundColor), (
        Without<Chrome>,
        Without<NoChrome>,
        Without<ImageNode>,
        Without<RelativeCursorPosition>,
    )>();
    let found: Vec<Entity> = query
        .iter(world)
        .filter(|(_, node, fill)| {
            let solid = |v: Val| matches!(v, Val::Px(px) if px > 0.0);
            let b = node.border;
            solid(b.left) && solid(b.right) && solid(b.top) && solid(b.bottom)
                && node.border_radius == BorderRadius::DEFAULT
                && fill.0.alpha() > 0.0
        })
        .map(|(e, ..)| e)
        .collect();
    found
        .into_iter()
        .filter_map(|e| {
            let rect = rect_of(world, e)?;
            (rect.size().min_element() >= 13.0).then(|| format!("{} {rect:?}", describe(world, e)))
        })
        .collect()
}

/// The size of a laid-out text in logical pixels, as [`rect_of`] gives them. The space a line was
/// broken at stands at its end and takes no room; Bevy counts it.
pub(crate) fn text_size(layout: &TextLayoutInfo) -> Vec2 {
    let mut lines = std::collections::BTreeMap::<u32, (f32, f32)>::new();
    for glyph in &layout.glyphs {
        let half = glyph.atlas_info.rect.width() / 2.0;
        let (from, to) = lines.entry(glyph.line_index).or_insert((f32::MAX, f32::MIN));
        *from = from.min(glyph.position.x - half);
        *to = to.max(glyph.position.x + half);
    }
    let ink = lines.values().map(|(from, to)| to - from).fold(0.0, f32::max);
    Vec2::new(ink.min(layout.size.x), layout.size.y) / layout.scale_factor
}

/// Captions that are squeezed to nothing or cut off sideways by the box that clips them.
pub(crate) fn cut_texts(app: &mut App) -> Vec<String> {
    let world = app.world_mut();
    let mut query = world.query::<(Entity, &Text, &TextLayoutInfo, Option<&CalculatedClip>)>();
    let texts: Vec<(Entity, String, Vec2, Option<Rect>)> = query
        .iter(world)
        .filter(|(_, text, ..)| !text.0.trim().is_empty())
        .map(|(e, text, layout, clip)| (e, text.0.clone(), text_size(layout), clip.map(crate::engine_helpers::clip_box)))
        .collect();
    let mut out = Vec::new();
    for (entity, text, need, clip) in texts {
        let hidden = !shown(world, entity);
        let Some(node) = world.get::<ComputedNode>(entity).filter(|_| !hidden) else { continue };
        let k = node.inverse_scale_factor();
        // `Display::None` somewhere above leaves a zero-size parent as well.
        let parent = world.get::<ChildOf>(entity).map(|p| p.parent());
        let parent_empty = parent.and_then(|p| world.get::<ComputedNode>(p)).is_none_or(|n| n.is_empty());
        if parent_empty || world.get::<Node>(entity).is_some_and(|n| n.display == Display::None) {
            continue;
        }
        let Some(rect) = rect_of(world, entity) else {
            out.push(format!("{text:?}: no room"));
            continue;
        };
        // Text centred in its node, or starting at its left edge: use what it needs.
        if need.x > rect.width() + 1.5 {
            out.push(format!("{text:?}: needs {:.0} px, has {:.0}", need.x, rect.width()));
        }
        if let Some(clip) = clip.map(|c| Rect { min: c.min * k, max: c.max * k }).filter(|c| c.width() > 0.0)
            && (rect.min.x < clip.min.x - 1.5 || rect.max.x > clip.max.x + 1.5)
        {
            out.push(format!("{text:?}: {rect:?} cut by {clip:?}"));
        }
    }
    out
}

pub(crate) fn with<T: Component>(app: &mut App) -> Vec<Entity> {
    app.world_mut().query_filtered::<Entity, With<T>>().iter(app.world()).collect()
}

pub(crate) fn plate_of(app: &App, entity: Entity) -> Option<Plate> {
    app.world().get::<ChromePaint>(entity).and_then(|p| p.plate)
}

pub(crate) fn overlap(a: Rect, b: Rect) -> bool {
    let both = a.intersect(b);
    both.width() > 0.5 && both.height() > 0.5
}

/// The lobby at 1080p, 1440p and 4K: every panel on its plate, portraits clear of their
/// captions and unstretched, seat cards apart, and no caption cut.
#[test]
fn m71_lobby_is_chromed_and_nothing_overlaps() {
    for (w, h) in [(1920.0, 1080.0), (2560.0, 1440.0), (3840.0, 2160.0)] {
        let mut app = lobby_app(w, h);
        let name = format!("{w}x{h}");
        let expect = |app: &mut App, entities: Vec<Entity>, plate: Plate, what: &str| {
            let shown: Vec<_> = entities.into_iter().filter(|e| rect_of(app.world(), *e).is_some()).collect();
            assert!(!shown.is_empty(), "{name}: no {what}");
            for e in &shown {
                assert_eq!(plate_of(app, *e), Some(plate), "{name}: {what}");
            }
            shown
        };
        // M75 BUG-420: the team panels are chrome-free steel with a sharp grain tiled
        // 1:1, in a riveted frame drawn in code and not a retail sprite stretched over 440 px.
        let columns = with::<LobbyRosterColumn>(&mut app);
        assert!(!columns.is_empty(), "{name}: no roster column");
        for e in columns {
            assert_eq!(plate_of(&app, e), None, "{name}: roster column carries no stretched plate");
            assert!(app.world().get::<NoChrome>(e).is_some(), "{name}: roster column opts out of chrome");
            let image = app.world().get::<ImageNode>(e).expect("roster column grain");
            assert!(matches!(image.image_mode, NodeImageMode::Tiled { .. }), "{name}: grain tiles");
            let frame = app.world().get::<ChildOf>(e).unwrap().parent();
            assert_eq!(plate_of(&app, frame), Some(Plate::RivetedFrame), "{name}: the column's frame");
        }
        let sidebar = with::<LobbySidebar>(&mut app);
        expect(&mut app, sidebar, Plate::RivetedFrame, "sidebar");
        let headers = with::<LobbyTeamHeader>(&mut app);
        expect(&mut app, headers, Plate::Banner, "team header");
        let seats = with::<LobbySlotRow>(&mut app);
        let seats = expect(&mut app, seats, Plate::Seat, "seat card");
        for (i, a) in seats.iter().enumerate() {
            for b in &seats[i + 1..] {
                let (a, b) = (rect_of(app.world(), *a).unwrap(), rect_of(app.world(), *b).unwrap());
                assert!(!overlap(a, b), "{name}: seat cards {a:?} and {b:?}");
            }
        }
        let maps: Vec<_> = with::<LobbyMinimapImage>(&mut app)
            .into_iter()
            .filter(|e| rect_of(app.world(), *e).is_some())
            .map(|e| app.world().get::<ChildOf>(e).expect("frame").parent())
            .collect();
        expect(&mut app, maps, Plate::MapFrame, "map frame");

        // Each tile: the framed picture, and a commander's name in a band side by side or stacked.
        let (mut tiles, mut named) = (0, 0);
        for art in with::<LoadoutArt>(&mut app) {
            let world = app.world();
            let Some(picture) = rect_of(world, art) else { continue };
            let frame = world.get::<ChildOf>(art).expect("frame").parent();
            assert_eq!(plate_of(&app, frame), Some(Plate::Bezel), "{name}: picture frame");
            let tile = world.get::<ChildOf>(frame).expect("tile").parent();
            let framed = rect_of(world, frame).expect("laid out");
            let outer = rect_of(world, tile).expect("laid out");
            assert!(outer.contains(framed.min) && outer.contains(framed.max), "{name}: picture leaves its tile");
            tiles += 1;
            for band in world.get::<Children>(tile).expect("tile").iter().filter(|c| *c != frame) {
                let Some(band) = rect_of(world, band) else { continue };
                assert!(!overlap(framed, band), "{name}: caption {band:?} on picture {picture:?}");
                named += 1;
            }
            let image = world.get::<ImageNode>(art).expect("image");
            if let Some(sprite) = world.resource::<Assets<Image>>().get(&image.image) {
                let (shown, native) = (picture.width() / picture.height(), sprite.aspect_ratio().ratio());
                assert!((shown / native - 1.0).abs() < 0.05, "{name}: {shown:.2} shown, {native:.2} native");
            }
        }
        assert!(tiles >= 6 && named >= 3, "{name}: {tiles} loadout tiles, {named} with a name");

        assert_eq!(flat_boxes(&mut app), Vec::<String>::new(), "{name}");
        assert_eq!(cut_texts(&mut app), Vec::<String>::new(), "{name}");
    }
}

/// The match HUD, pause menu, options, hotkeys and after-action report: no bare bordered
/// box is left, and each window sits on window chrome.
#[test]
fn m71_match_screens_are_chromed() {
    for (w, h) in [(1920.0, 1080.0), (3840.0, 2160.0)] {
        let mut app = ui_app(w, h);
        // The options get their frame from the theme.
        app.add_plugins(crate::ui_theme::UiThemePlugin);
        set_in_steel(&mut app);
        spawn_screen(&mut app, |commands, icons| {
            crate::spawn_hud(commands, icons);
            crate::gui::spawn_coh2_bottom_and_commander_hud(commands, icons, Faction::Soviet);
            crate::gui::spawn_pause_menu(commands);
            crate::gui::spawn_match_vote_banners(commands);
            crate::gui::spawn_options_modal(commands, &GameOptions::default());
            crate::keybinds::spawn_keybind_modal(commands, &crate::keybinds::KeybindConfig::default());
        });
        // Open every window.
        let mut roots = with::<crate::gui::PauseMenuRoot>(&mut app);
        roots.extend(with::<crate::gui::OptionsModalRoot>(&mut app));
        roots.extend(with::<crate::keybinds::KeybindModalRoot>(&mut app));
        assert_eq!(roots.len(), 3);
        for root in &roots {
            app.world_mut().get_mut::<Node>(*root).expect("root").display = Display::Flex;
        }
        for _ in 0..4 {
            app.update();
        }
        for root in roots {
            let panel = app.world().get::<Children>(root).expect("window")[0];
            let plate = plate_of(&app, panel);
            assert!(matches!(plate, Some(Plate::Window | Plate::Dialog | Plate::RivetedFrame)), "{}: {plate:?}", describe(app.world(), panel));
        }
        assert_eq!(flat_boxes(&mut app), Vec::<String>::new(), "{w}x{h}");
        // Every command tile carries a key plate.
        let mut tiles = app.world_mut().query::<(&Chrome, &ChromePaint, &ComputedNode)>();
        let (mut keys, mut bare) = (0, 0);
        for (chrome, paint, node) in tiles.iter(app.world()) {
            if *chrome == Chrome::Tile && !node.is_empty() {
                keys += 1;
                bare += usize::from(paint.plate.is_none());
            }
        }
        assert!(keys >= 12 && bare == 0, "{keys} command keys, {bare} without a plate");
    }
}

// =======================================================================================
// Captured screenshots
// =======================================================================================

/// Width, height and RGB bytes of a PNG written by `encode_rgb_png`: 8-bit RGB with every
/// row unfiltered. Bevy's own PNG reader is not compiled in.
fn decode_capture(png: &[u8]) -> Option<(usize, usize, Vec<u8>)> {
    use std::io::Read;
    let word = |at: usize| Some(u32::from_be_bytes(png.get(at..at + 4)?.try_into().ok()?) as usize);
    let (width, height) = (word(16)?, word(20)?);
    // Bit depth 8, colour type RGB.
    if png.get(24..26)? != [8, 2] {
        return None;
    }
    let (mut at, mut packed) = (8, Vec::new());
    while at + 8 <= png.len() {
        let len = word(at)?;
        if &png[at + 4..at + 8] == b"IDAT" {
            packed.extend_from_slice(png.get(at + 8..at + 8 + len)?);
        }
        at += len + 12;
    }
    let mut raw = Vec::new();
    flate2::read::ZlibDecoder::new(&packed[..]).read_to_end(&mut raw).ok()?;
    let mut rgb = Vec::with_capacity(width * height * 3);
    for row in raw.chunks_exact(width * 3 + 1) {
        if row[0] != 0 {
            return None;
        }
        rgb.extend_from_slice(&row[1..]);
    }
    Some((width, height, rgb))
}

/// `--capture-ui` output, when this machine has made one: full size, not blank.
/// `POZ2_UI_SHOTS` names another folder.
#[test]
fn m71_captured_screens_are_full_size_and_not_blank() {
    let dir = std::env::var_os("POZ2_UI_SHOTS").unwrap_or_else(|| "/tmp/poz2-m71-ui".into());
    let dir = std::path::PathBuf::from(dir);
    if !dir.is_dir() {
        return;
    }
    for shot in crate::ui_capture::UiShot::ALL {
        let path = dir.join(format!("{}.png", shot.name()));
        let bytes = std::fs::read(&path).unwrap_or_else(|err| panic!("{}: {err}", path.display()));
        let name = shot.name();
        let (width, height, rgb) = decode_capture(&bytes).unwrap_or_else(|| panic!("{name}: not a capture PNG"));
        assert!(width >= 1920 && height >= 1080, "{name}: {width}x{height}");
        let luma: Vec<f64> = rgb
            .as_chunks::<3>()
            .0
            .iter()
            .map(|px| f64::from(px[0]) * 0.3 + f64::from(px[1]) * 0.59 + f64::from(px[2]) * 0.11)
            .collect();
        assert_eq!(luma.len(), width * height, "{name}: truncated");
        let n = luma.len() as f64;
        let mean = luma.iter().sum::<f64>() / n;
        let deviation = (luma.iter().map(|v| (v - mean).powi(2)).sum::<f64>() / n).sqrt();
        let lit = luma.iter().filter(|v| **v > 10.0).count() as f64 / n;
        assert!(deviation > 8.0, "{name}: deviation {deviation:.1}");
        assert!(lit > 0.25, "{name}: only {:.0}% of the pixels are not black", lit * 100.0);
    }
}

// =======================================================================================
// Lane B2: no battlefield through the bottom of the screen
// =======================================================================================

/// How much of the battlefield the interface hides at points of the screen, worked out from
/// the laid-out nodes and the sprites' own alpha. Sliced chrome counts as nothing, so a
/// pass never rests on art this cannot sample.
struct Coverage {
    /// Physical rect, clip, fill alpha and image of every shown node.
    layers: Vec<(Rect, Rect, f32, Option<(Image, bool, f32)>)>,
}

impl Coverage {
    fn of(app: &mut App) -> Self {
        let world = app.world_mut();
        let mut query = world.query::<(
            Entity,
            &ComputedNode,
            &UiGlobalTransform,
            Option<&BackgroundColor>,
            Option<&Node>,
            Option<&ImageNode>,
            Option<&CalculatedClip>,
        )>();
        let images = world.resource::<Assets<Image>>();
        let layers = query
            .iter(world)
            .filter(|(e, node, ..)| !node.is_empty() && shown(world, *e))
            .map(|(_, node, at, fill, style, art, clip)| {
                let rect = Rect::from_center_size(at.translation, node.size());
                let clip = clip.map_or(Rect::new(0.0, 0.0, 1e6, 1e6), crate::engine_helpers::clip_box);
                // A rounded fill does not reach its corners, so it counts as nothing.
                let square = style.is_none_or(|style| style.border_radius == BorderRadius::DEFAULT);
                let fill = fill.filter(|_| square).map_or(0.0, |c| c.0.alpha());
                let art = art
                    .filter(|a| matches!(a.image_mode, NodeImageMode::Auto | NodeImageMode::Stretch) && a.rect.is_none())
                    .and_then(|a| Some((images.get(&a.image)?.clone(), a.flip_x, a.color.alpha())));
                (rect, clip, fill, art)
            })
            .collect();
        Self { layers }
    }

    /// Opacity (0..1) of everything drawn at the centre of physical pixel `(x, y)`.
    fn at(&self, x: u32, y: u32) -> f32 {
        let p = Vec2::new(x as f32 + 0.5, y as f32 + 0.5);
        let mut through = 1.0;
        for (rect, clip, fill, art) in &self.layers {
            if !rect.contains(p) || !clip.contains(p) {
                continue;
            }
            through *= 1.0 - fill;
            if let Some((image, flip, alpha)) = art {
                let uv = (p - rect.min) / rect.size();
                let uv = Vec2::new(if *flip { 1.0 - uv.x } else { uv.x }, uv.y);
                let (w, h) = (image.width(), image.height());
                let (u, v) = ((uv.x * w as f32) as u32, (uv.y * h as f32) as u32);
                let texel = ((v.min(h - 1) * w + u.min(w - 1)) * 4 + 3) as usize;
                through *= 1.0 - f32::from(crate::engine_helpers::pixels(image)[texel]) / 255.0 * alpha;
            }
        }
        1.0 - through
    }
}

/// JD, 2026-12: "Fix the gap in the UI in the bottom right". The bridge, the join with the
/// command card, and the card's right and bottom edges are solid at every resolution.
#[test]
fn m71_no_battlefield_shows_through_the_bottom_right() {
    if retail().is_none() {
        return;
    }
    for (w, h) in [(1920u32, 1080u32), (2560, 1440), (3840, 2160)] {
        let mut app = ui_app(w as f32, h as f32);
        spawn_screen(&mut app, |commands, icons| {
            crate::gui::spawn_coh2_bottom_and_commander_hud(commands, icons, Faction::Soviet);
        });
        let k = app.world().resource::<UiScale>().0;
        let mut parts = app.world_mut().query::<(&crate::hud_layout::HudPart, &bevy::ui::ComputedStackIndex)>();
        let mut layer = |part| parts.iter(app.world()).find(|(p, _)| **p == part).unwrap().1.0;
        use crate::hud_layout::HudPart;
        assert!(layer(HudPart::Deck) < layer(HudPart::CommandCard), "the card lies over the end of the bar");
        let cover = Coverage::of(&mut app);
        let px = |v: f32| (v * k).round() as u32;
        let mut holes = Vec::new();
        let mut check = |what: &str, x: u32, y: u32| {
            let a = cover.at(x, y);
            if a < 0.995 {
                holes.push(format!("{what} ({x}, {y}): {a:.2}"));
            }
        };
        // The whole bar below the bridge's 8 px shadow, from the minimap to the corner.
        for y in (h - px(121.0)..h).step_by(5).chain([h - 1]) {
            for x in px(232.0)..w {
                check("bar", x, y);
            }
        }
        // The join, every row from the resource pill's steel down.
        let join = w as f32 - crate::gui::FIXED_CARD_W * k;
        for y in h - px(130.0 + 14.0)..h {
            for x in (join as u32 - px(60.0))..(join as u32 + px(60.0)) {
                check("join", x, y);
            }
        }
        // The card's right edge, its full height, and the bottom row.
        for y in h - px(crate::gui::FIXED_CARD_H - 3.0)..h {
            for x in w - px(24.0)..w {
                check("right edge", x, y);
            }
        }
        let n = holes.len();
        holes.truncate(12);
        assert!(holes.is_empty(), "{w}x{h}: battlefield shows through at {n} points: {holes:#?}");
    }
}

// =======================================================================================
// Lane B2: contrast and the structure bars
// =======================================================================================

/// `top` over `under`, both linear, as the UI pass blends them.
fn over(top: Color, under: [f32; 3]) -> [f32; 3] {
    let top = top.to_linear();
    let mix = |t: f32, u: f32| t * top.alpha + u * (1.0 - top.alpha);
    [mix(top.red, under[0]), mix(top.green, under[1]), mix(top.blue, under[2])]
}

/// WCAG contrast ratio of two linear colours.
fn contrast(a: [f32; 3], b: [f32; 3]) -> f32 {
    let lum = |c: [f32; 3]| 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
    let (a, b) = (lum(a).max(lum(b)), lum(a).min(lum(b)));
    (a + 0.05) / (b + 0.05)
}

/// The ticket counters and the captions of refused command tiles read at 4.5:1 or better
/// with snow, the brightest thing there is, behind their plates; the captions do so through
/// the veil a locked tile wears.
#[test]
fn m71_counters_and_locked_captions_have_contrast() {
    use crate::gui::{FIXED_CARD_VEIL_SHADE, HUD_CRIMSON, TILE_CAPTION_BACKING, tile_caption_color};
    const SNOW: [f32; 3] = [1.0; 3];
    let plate = over(crate::VP_BACKING, SNOW);
    for count in [crate::VP_COUNT_FRIENDLY, crate::VP_COUNT_ENEMY] {
        let ratio = contrast(over(count, plate), plate);
        assert!(ratio >= 4.5, "{count:?}: {ratio:.2}");
    }
    let refused = tile_caption_color(HUD_CRIMSON);
    assert_ne!(refused, HUD_CRIMSON);
    let plate = over(TILE_CAPTION_BACKING, SNOW);
    let veiled = |c| over(FIXED_CARD_VEIL_SHADE, c);
    let ratio = contrast(veiled(over(refused, plate)), veiled(plate));
    assert!(ratio >= 4.5, "locked caption {ratio:.2}");

    // Both wear their plates on screen, and the counters mirror each other.
    let mut app = ui_app(1920.0, 1080.0);
    spawn_screen(&mut app, |commands, icons| {
        crate::spawn_hud(commands, icons);
        crate::gui::spawn_coh2_bottom_and_commander_hud(commands, icons, Faction::Soviet);
    });
    let mut plates = Vec::new();
    for text in [with::<crate::VpAlliesText>(&mut app), with::<crate::VpAxisText>(&mut app)].concat() {
        let plate = app.world().get::<ChildOf>(text).expect("plate").parent();
        assert_eq!(app.world().get::<BackgroundColor>(plate).map(|b| b.0), Some(crate::VP_BACKING));
        plates.push(rect_of(app.world(), plate).expect("laid out"));
    }
    assert_eq!(plates.len(), 2);
    let middle = (plates[0].center().x + plates[1].center().x) * 0.5;
    assert!((middle - 960.0).abs() <= 1.0, "counters centred on {middle}");
    let captions = with::<crate::gui::TileCostText>(&mut app);
    assert!(captions.len() >= 12);
    for caption in captions {
        let backing = app.world().get::<BackgroundColor>(caption).map(|b| b.0);
        assert_eq!(backing, Some(TILE_CAPTION_BACKING), "{}", describe(app.world(), caption));
    }
}

/// JD, 2026-12: "base building hp bar could be a bit longer". 92x8, framed, and centred over
/// the structure at every resolution.
#[test]
fn m71_building_bar_is_wide_and_centred() {
    for (w, h) in [(1920.0, 1080.0), (2560.0, 1440.0), (3840.0, 2160.0)] {
        let mut app = ui_app(w, h);
        let mut world = crate::m20_replay_tests::flat_world(5);
        let hq = world.buildings.first_mut().expect("a base");
        hq.hp = hq.max_hp * 0.5;
        hq.build_progress = 1.0;
        let (id, x, z) = (hq.id, hq.x, hq.z);
        let sim = crate::gui::m31_lane_c_hud_tests::sim_resource(world);
        app.insert_resource(sim).init_resource::<PlayerControlState>();
        app.world_mut().spawn((
            Camera3d::default(),
            Camera { order: -1, ..default() },
            crate::RtsCamera {
                focus: Vec3::new(x, 0.0, z),
                distance: 50.0,
                yaw: 0.0,
                pitch: 0.9,
                bounds_half_x: 128.0,
                bounds_half_z: 128.0,
                base_elevation: 0.0,
            },
            Transform::from_xyz(x + 6.0, 40.0, z - 30.0).looking_at(Vec3::new(x, 0.0, z), Vec3::Y),
        ));
        app.add_systems(Update, crate::sync_building_health_bars);
        for _ in 0..5 {
            app.update();
        }
        let bar = with::<crate::BuildingHealthBarUi>(&mut app)
            .into_iter()
            .find(|&e| app.world().get::<crate::BuildingHealthBarUi>(e).is_some_and(|b| b.building_id == id))
            .expect("bar");
        let rect = rect_of(app.world(), bar).expect("shown");
        assert!((rect.width() - 92.0).abs() < 1.0 && (rect.height() - 8.0).abs() < 1.0, "{w}x{h}: {rect:?}");
        assert!(app.world().get::<Outline>(bar).is_some());
        // Where the roof projects, in UI pixels.
        let world = app.world_mut();
        let sim = &world.resource::<crate::SimResource>().world;
        let kind = sim.buildings.iter().find(|b| b.id == id).expect("a base").kind;
        let y = sim.height_at(x, z) + crate::building_bar_lift_m(kind);
        let scale = world.resource::<UiScale>().0;
        let (camera, at) = world.query_filtered::<(&Camera, &GlobalTransform), With<crate::RtsCamera>>().single(world).unwrap();
        let roof = camera.world_to_viewport(at, Vec3::new(x, y, z)).expect("in view") / scale;
        assert!(rect.center().distance(roof) < 1.5, "{w}x{h}: bar {:?}, roof {roof:?}", rect.center());
        // Half its health, half its inside.
        let fill = app.world().get::<Children>(bar).expect("fill")[0];
        let fill = rect_of(app.world(), fill).expect("laid out");
        assert!((fill.width() - 45.0).abs() < 1.0, "{w}x{h}: fill {fill:?}");
        assert!((fill.min.x - rect.min.x - 1.0).abs() < 1.0, "{w}x{h}: fill starts at the left");
    }
}

/// PT-39: a whole `POZ2-...` ticket has no spaces; it breaks inside its field in the sidebar,
/// which grows with it.
#[test]
fn a_long_room_ticket_stays_inside_the_sidebar() {
    use crate::lobby::online::{M78Text, OnlineState, stage_room_demo, sync_online_ui};
    for (w, h) in [(1280.0, 720.0), (1920.0, 1080.0), (3840.0, 2160.0)] {
        let mut app = lobby_app(w, h);
        let mut online = OnlineState::default();
        stage_room_demo(&mut online);
        let ticket = format!("{}{}", online.room_code.clone().expect("a code"), "K7QX".repeat(24));
        online.room_code = Some(ticket.clone());
        app.insert_resource(online).add_systems(Update, sync_online_ui);
        for _ in 0..6 {
            app.update();
        }
        let code = with::<M78Text>(&mut app)
            .into_iter()
            .find(|e| app.world().get::<M78Text>(*e) == Some(&M78Text::RoomCode))
            .expect("the code");
        assert_eq!(app.world().get::<Text>(code).expect("text").0, ticket);
        let line = rect_of(app.world(), code).expect("shown");
        let field = app.world().get::<ChildOf>(code).expect("its field").parent();
        let field = rect_of(app.world(), field).expect("shown");
        assert!(field.contains(line.min) && field.contains(line.max), "{w}x{h}: {line:?} outside {field:?}");
        let k = 1.0 / app.world().resource::<UiScale>().0;
        assert!(field.min.x >= 0.0 && field.max.x <= w * k, "{w}x{h}: {field:?} off screen");
        let need = text_size(app.world().get::<TextLayoutInfo>(code).expect("layout"));
        assert!(need.x <= line.width() + 1.5 && need.y <= line.height() + 1.5, "{w}x{h}: {need:?} in {line:?}");
        assert!(line.height() > 30.0, "{w}x{h}: it wraps");
    }
}
