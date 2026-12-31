//! The maps to veto: every ranked map of a queue as it looks from the air, over the War Room.
//!
//! A click strikes a map out, in crimson, and another takes the veto back; at most three of each
//! size's queue ([`super::online::toggle_veto`]). The pictures are the minimaps of the install,
//! read the way the lobby reads the one of the chosen map ([`super::lobby_minimap_path`]). They
//! come one a frame while the maps of a size are on screen ([`VetoThumbCache`]), and go when the
//! War Room is left. Without an install a map is its name on dark slate.

use std::collections::HashMap;

use bevy::input::mouse::{MouseScrollUnit, MouseWheel};
use bevy::prelude::*;
use bevy::ui::FocusPolicy;
use bevy::ui::widget::NodeImageMode;
use poz2_net::TeamSize;

use super::map_names::entry_of;
use super::online::{M78Button, M78Layer, M78Text, OnlineState, VETO_BUTTONS};
use super::war_room::{MINI_VETOES, WAR_ROOM_Z, segment, whole};
use super::widgets::{button, row, text};
use super::{BRASS, GO_EDGE, LobbyState, MUTED, PAPER, ROW_BG, STEEL_EDGE, decode_minimap_bytes, lobby_minimap_path, set_display};
use crate::menu_themes::cover;
use crate::ui_chrome::{NoChrome, ui_texture};
use crate::ui_button::{Button, Interaction};
use crate::ui_theme::{CRIMSON, DarkGround, Face, OUTLINE, Skin, ThemeRoot, ThemedButton, sheet};

/// What the vetoes can and cannot do.
pub(super) const VETO_NOTE: &str = "Soft vetoes (3 per size) \u{2014} never blocks a match if all maps are struck.";

const MODAL_Z: i32 = WAR_ROOM_Z + 1;
const MODAL_W: f32 = 1120.0;
/// How much of the window's height it takes, however many maps a queue has.
const MODAL_H: f32 = 84.0;
/// Maps beside each other: the fewest that show all of a queue at once, else the most.
const COLUMNS: [usize; 2] = [3, 4];
const GAP: f32 = 10.0;
/// The line round a map.
const TILE_EDGE: f32 = 1.0;
/// A tile is at least this high. Where all rows fit they share the height.
const TILE_H: f32 = 184.0;
const TITLE_H: f32 = 30.0;
/// Pictures are kept at most this wide: a tile is 262 px, or 350 in a queue of few maps, and twice
/// that on a 4K screen.
const THUMB_PX: u32 = 512;
/// A struck map on the War Room's way here, px.
const MINI: Vec2 = Vec2::new(58.0, 36.0);
/// The slate under a map without a picture.
const SLATE: Color = Color::srgb(0.085, 0.10, 0.12);
const SCROLL_LINE: f32 = 64.0;

/// The part of the window the maps scroll in.
#[derive(Component)]
pub(crate) struct VetoGrid;

/// Shows how far, while there is more than fits.
#[derive(Component)]
pub(crate) struct VetoScrollThumb;

/// The aerial picture of the map on button `0` of [`M78Button::AmVeto`].
#[derive(Component, Debug, Clone, Copy)]
pub(crate) struct VetoThumb(pub u8);

/// What strikes that map out: the cross and the stamp.
#[derive(Component, Debug, Clone, Copy)]
pub(crate) struct VetoMark(pub u8);

/// The cross of a [`VetoMark`] or a [`MiniVeto`].
#[derive(Component)]
pub(crate) struct VetoCross;

/// The `0`th map struck in any size that is searched for, small and crossed out, on the War Room's
/// way to the maps. Gone while there is none.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct MiniVeto(pub u8);

/// A picture and its size.
type Thumb = (Handle<Image>, Vec2);

/// The picture in a [`MiniVeto`].
#[derive(Component)]
pub(crate) struct MiniPicture(u8);

/// The aerial pictures read so far, by the file name of their map. `None` for a map without one.
#[derive(Resource, Default)]
pub(crate) struct VetoThumbCache {
    pictures: HashMap<String, Option<Thumb>>,
    /// Maps in the catalog when a picture was last looked for: a longer one may know more.
    known_maps: usize,
    cross: Option<Handle<Image>>,
}

impl VetoThumbCache {
    fn picture(&self, stem: &str) -> Option<&Thumb> {
        self.pictures.get(stem)?.as_ref()
    }
}

pub(super) fn spawn_veto_modal(root: &mut ChildSpawnerCommands<'_>) {
    root.spawn((
        M78Layer::MapVetoes,
        ThemeRoot,
        DarkGround,
        Skin::Shade,
        Node { display: Display::None, justify_content: JustifyContent::Center, align_items: AlignItems::Center, ..whole() },
        BackgroundColor(Color::NONE),
        ZIndex(MODAL_Z),
        GlobalZIndex(MODAL_Z),
        FocusPolicy::Block,
        // Nothing under it answers the pointer.
        Interaction::default(),
    ))
    .with_children(|shade| {
        let node = Node {
            width: Val::Percent(94.0),
            max_width: Val::Px(MODAL_W),
            height: Val::Percent(MODAL_H),
            flex_direction: FlexDirection::Column,
            row_gap: Val::Px(12.0),
            padding: UiRect::axes(Val::Px(22.0), Val::Px(16.0)),
            ..default()
        };
        sheet(shade, Skin::Window, node, (), |window| {
            window.spawn(row(8.0)).with_children(spawn_head);
            text(window, "", 13.0, MUTED, None, M78Text::AmVetoNote);
            spawn_grid(window);
        });
    });
}

fn spawn_head(head: &mut ChildSpawnerCommands<'_>) {
    text(head, "MAP VETOES", 30.0, PAPER, None, ());
    head.spawn(Node { width: Val::Px(18.0), ..default() });
    for (i, mode) in TeamSize::AUTOMATCH.into_iter().enumerate() {
        segment(head, M78Button::AmVetoTab(i as u8), mode.label(), Val::Px(68.0), 42.0, 25.0);
    }
    head.spawn(Node { flex_grow: 1.0, ..default() });
    text(head, "", 19.0, GO_EDGE, None, M78Text::AmVetoTitle);
    head.spawn(Node { width: Val::Px(10.0), ..default() });
    button(head, (M78Button::AmClearVetoes, ThemedButton::Link), "CLEAR TAB", (), Val::Px(92.0), 34.0, 17.0, ROW_BG, STEEL_EDGE);
    button(head, (M78Button::AmCloseVetoes, ThemedButton::Chip), "DONE", (), Val::Px(92.0), 34.0, 18.0, ROW_BG, BRASS);
}

fn spawn_grid(window: &mut ChildSpawnerCommands<'_>) {
    window
        .spawn(Node {
            width: Val::Percent(100.0),
            flex_grow: 1.0,
            flex_basis: Val::Px(0.0),
            min_height: Val::Px(0.0),
            column_gap: Val::Px(8.0),
            ..default()
        })
        .with_children(|area| {
            let node = Node {
                flex_grow: 1.0,
                flex_basis: Val::Px(0.0),
                min_height: Val::Px(0.0),
                flex_wrap: FlexWrap::Wrap,
                align_content: AlignContent::FlexStart,
                column_gap: Val::Px(GAP),
                row_gap: Val::Px(GAP),
                overflow: Overflow::scroll_y(),
                ..default()
            };
            area.spawn((VetoGrid, node, ScrollPosition::default())).with_children(|grid| {
                for i in 0..VETO_BUTTONS as u8 {
                    spawn_tile(grid, i);
                }
            });
            let node = Node { position_type: PositionType::Absolute, right: Val::Px(-11.0), width: Val::Px(3.0), display: Display::None, ..default() };
            area.spawn((VetoScrollThumb, Skin::Hairline, node, BackgroundColor(Color::NONE), Pickable::IGNORE));
        });
}

/// All of a tile within its border. Laid out from inside the border but measured by the outer
/// edge, so both lines come off on the far side.
fn inside() -> Node {
    let (near, far) = (Val::Px(0.0), Val::Px(2.0 * TILE_EDGE));
    Node { position_type: PositionType::Absolute, left: near, right: far, top: near, bottom: far, ..default() }
}

/// How many of `maps` stand beside each other in a grid `seen` px high, and how high each is.
fn tiling(maps: usize, seen: f32) -> (usize, f32) {
    let high = |columns: usize| maps.div_ceil(columns).max(1) as f32 * (TILE_H + GAP) - GAP;
    let columns = if high(COLUMNS[0]) <= seen { COLUMNS[0] } else { COLUMNS[1] };
    let rows = maps.div_ceil(columns).max(1) as f32;
    // A pair of maps does not fill the window: at most as high as a tile is wide.
    (columns, ((seen + GAP) / rows - GAP).floor().clamp(TILE_H, 1.5 * TILE_H))
}

/// The gaps between the columns are taken off the tiles; a little less, so a row never breaks
/// early over a rounded pixel.
fn tile_width(columns: usize) -> Val {
    Val::Percent(100.0 / columns as f32 - 0.8)
}

/// One map: its picture, its name on a smoked strip, and what strikes it out.
fn spawn_tile(grid: &mut ChildSpawnerCommands<'_>, i: u8) {
    let (columns, height) = tiling(0, 0.0);
    let node = Node {
        width: tile_width(columns),
        height: Val::Px(height),
        flex_shrink: 0.0,
        border: UiRect::all(Val::Px(TILE_EDGE)),
        justify_content: JustifyContent::Center,
        align_items: AlignItems::Center,
        overflow: Overflow::clip(),
        ..default()
    };
    let flat = (BackgroundColor(ROW_BG), BorderColor::all(STEEL_EDGE), FocusPolicy::Block);
    let unseen = || (FocusPolicy::Pass, Pickable::IGNORE);
    grid.spawn((Button, M78Button::AmVeto(i), ThemedButton::Tile, DarkGround, node, flat)).with_children(|tile| {
        tile.spawn((inside(), BackgroundColor(SLATE), unseen()));
        let picture = ImageNode { image_mode: NodeImageMode::Stretch, ..default() };
        tile.spawn((VetoThumb(i), picture, Node { display: Display::None, ..inside() }, unseen()));
        let mark = Node {
            display: Display::None,
            justify_content: JustifyContent::Center,
            align_items: AlignItems::Center,
            padding: UiRect::bottom(Val::Px(TITLE_H)),
            ..inside()
        };
        tile.spawn((VetoMark(i), mark, unseen())).with_children(|mark| {
            let cross = ImageNode { image_mode: NodeImageMode::Stretch, color: CRIMSON, ..default() };
            mark.spawn((VetoCross, cross, whole(), unseen()));
            // A plate of solid crimson with the word cut out of it, as a stencil leaves it.
            let stamp = Node { padding: UiRect::axes(Val::Px(12.0), Val::Px(2.0)), ..default() };
            mark.spawn((stamp, BackgroundColor(CRIMSON), unseen()))
                .with_children(|stamp| text(stamp, "\u{d7} VETOED", 24.0, PAPER, None, ()));
        });
        let strip = Node {
            top: Val::Auto,
            height: Val::Px(TITLE_H),
            align_items: AlignItems::Center,
            padding: UiRect::horizontal(Val::Px(9.0)),
            overflow: Overflow::clip(),
            ..inside()
        };
        tile.spawn((strip, BackgroundColor(Color::srgba(0.03, 0.035, 0.04, 0.80)), unseen()))
            .with_children(|strip| text(strip, "", 16.0, PAPER, None, (M78Text::AmVeto(i), Face::Strong)));
    });
}

/// A struck map in small.
pub(super) fn spawn_mini_veto(entry: &mut ChildSpawnerCommands<'_>, which: MiniVeto) {
    let node = Node {
        width: Val::Px(MINI.x),
        height: Val::Px(MINI.y),
        flex_shrink: 0.0,
        border: UiRect::all(Val::Px(1.0)),
        display: Display::None,
        ..default()
    };
    let unseen = || (FocusPolicy::Pass, Pickable::IGNORE);
    let flat = (NoChrome, BackgroundColor(SLATE), BorderColor::all(OUTLINE));
    entry.spawn((which, node, flat, unseen())).with_children(|map| {
        let picture = || ImageNode { image_mode: NodeImageMode::Stretch, color: Color::NONE, ..default() };
        map.spawn((MiniPicture(which.0), picture(), whole(), unseen()));
        map.spawn((VetoCross, ImageNode { color: CRIMSON, ..picture() }, whole(), unseen()));
    });
}

/// The maps struck in the sizes searched for, each once.
fn struck_maps(online: &OnlineState) -> Vec<String> {
    let mut maps: Vec<String> = Vec::new();
    for map in online.modes().into_iter().flat_map(|mode| online.vetoes_of(mode).to_vec()) {
        if !maps.contains(&map) {
            maps.push(map);
        }
    }
    maps.truncate(usize::from(MINI_VETOES));
    maps
}

/// The maps in small on the War Room's way to all of them.
fn dress_minis(
    online: &OnlineState,
    cache: &VetoThumbCache,
    boxes: &mut Query<(&MiniVeto, &mut Node)>,
    pictures: &mut Query<(&MiniPicture, &mut ImageNode)>,
) {
    if !online.automatch_open {
        // As with the tiles, no picture is kept that the cache lets go of.
        for (_, mut image) in pictures.iter_mut().filter(|(_, image)| image.image != Handle::default()) {
            (image.image, image.color) = (Handle::default(), Color::NONE);
        }
        return;
    }
    let maps = struck_maps(online);
    for (MiniVeto(i), mut node) in boxes {
        set_display(&mut node, usize::from(*i) < maps.len());
    }
    for (MiniPicture(i), mut image) in pictures {
        let picture = maps.get(usize::from(*i)).and_then(|stem| cache.picture(stem));
        let (handle, color, part) = match picture {
            Some((handle, size)) => (handle.clone(), Color::srgb(0.62, 0.58, 0.58), Some(cover(*size, MINI))),
            None => (Handle::default(), Color::NONE, None),
        };
        if image.image != handle || image.rect != part {
            (image.image, image.color, image.rect) = (handle, color, part);
        }
    }
}

/// Half as wide and high, each pixel the mean of four, and nothing see-through.
fn halve(picture: poz2_map::RgbaImage) -> poz2_map::RgbaImage {
    let (from, width, height) = (picture.width as usize, picture.width as usize / 2, picture.height as usize / 2);
    let mut rgba = Vec::with_capacity(width * height * 4);
    for y in 0..height {
        for x in 0..width {
            for channel in 0..4 {
                let at = |dx: usize, dy: usize| u32::from(picture.rgba[((y * 2 + dy) * from + x * 2 + dx) * 4 + channel]);
                rgba.push(((at(0, 0) + at(1, 0) + at(0, 1) + at(1, 1) + 2) / 4) as u8);
            }
        }
    }
    poz2_map::RgbaImage { width: width as u32, height: height as u32, rgba }
}

/// Halved until it is at most [`THUMB_PX`] wide. A picture of no map's shape, which a mod may
/// bring, is none: the graphics card takes neither an empty one nor one of any height.
fn small(mut picture: poz2_map::RgbaImage) -> Option<poz2_map::RgbaImage> {
    while picture.width > THUMB_PX {
        if picture.height < 2 {
            return None;
        }
        picture = halve(picture);
    }
    (picture.height <= 4 * THUMB_PX).then_some(picture)
}

/// The aerial picture of the map with the file `stem`, when the install has one.
fn read_thumb(vfs: &poz2_vfs::Vfs, lobby: &LobbyState, stem: &str) -> Option<poz2_map::RgbaImage> {
    let entry = entry_of(&lobby.catalog, stem)?;
    let path = lobby_minimap_path(vfs, &entry.scenario_path, entry.minimap_path.as_deref())?;
    let picture = decode_minimap_bytes(&path, &vfs.read(&path).ok()?)?;
    if picture.width < 2 || picture.height < 2 || picture.rgba.len() < picture.width as usize * picture.height as usize * 4 {
        return None;
    }
    let mut picture = small(picture)?;
    picture.rgba.iter_mut().skip(3).step_by(4).for_each(|alpha| *alpha = 255);
    Some(picture)
}

/// Two strokes of a grease pencil from corner to corner, white: the tile tints them.
fn cross_picture() -> Image {
    const W: u32 = 512;
    const H: u32 = 300;
    let (w, h) = (W as f32, H as f32);
    let along = Vec2::new(w, h).normalize();
    let mut rgba = Vec::with_capacity((W * H * 4) as usize);
    for y in 0..H {
        for x in 0..W {
            let at = Vec2::new(x as f32 + 0.5, y as f32 + 0.5);
            let stroke = |at: Vec2| {
                let (far, off) = (at.dot(along) / w.hypot(h), at.perp_dot(along));
                // The hand is not a ruler, and it lifts at both ends.
                let off = off + (far * 9.0).sin() * 1.6;
                let half = 4.6 * (far.min(1.0 - far) * 14.0).clamp(0.0, 1.0);
                (half + 0.8 - off.abs()).clamp(0.0, 1.0)
            };
            let ink = stroke(at).max(stroke(Vec2::new(w - at.x, at.y)));
            rgba.extend([255, 255, 255, (ink * 255.0) as u8]);
        }
    }
    ui_texture(W, H, rgba, true)
}

/// Read the pictures of the maps on screen, one a frame, hang up those of the War Room itself, and
/// let all of them go with it.
pub(crate) fn load_veto_thumbs(
    online: Res<OnlineState>,
    lobby: Option<Res<LobbyState>>,
    vfs: Option<Res<crate::VfsResource>>,
    images: Option<ResMut<Assets<Image>>>,
    mut cache: ResMut<VetoThumbCache>,
    mut boxes: Query<(&MiniVeto, &mut Node)>,
    mut minis: Query<(&MiniPicture, &mut ImageNode)>,
) {
    dress_minis(&online, &cache, &mut boxes, &mut minis);
    if !online.automatch_open {
        if !cache.pictures.is_empty() {
            cache.pictures.clear();
        }
        return;
    }
    let (Some(lobby), Some(mut images)) = (lobby, images) else { return };
    let struck = struck_maps(&online);
    if !online.vetoes_shown() && struck.is_empty() {
        return;
    }
    if cache.cross.is_none() {
        cache.cross = Some(images.add(cross_picture()));
    }
    if cache.known_maps != lobby.catalog.len() {
        cache.known_maps = lobby.catalog.len();
        cache.pictures.retain(|_, picture| picture.is_some());
    }
    let pool = if online.vetoes_shown() { online.veto_pool() } else { Vec::new() };
    let Some(stem) = pool.into_iter().chain(struck).find(|stem| !cache.pictures.contains_key(stem)) else { return };
    let picture = vfs.and_then(|vfs| read_thumb(&vfs.vfs, &lobby, &stem)).map(|picture| {
        let size = Vec2::new(picture.width as f32, picture.height as f32);
        (images.add(ui_texture(picture.width, picture.height, picture.rgba, true)), size)
    });
    cache.pictures.insert(stem, picture);
}

/// Hang the pictures up, mark what is struck, and scroll.
#[allow(clippy::type_complexity, clippy::too_many_arguments)]
pub(crate) fn dress_veto_modal(
    online: Res<OnlineState>,
    lobby: Option<Res<LobbyState>>,
    cache: Res<VetoThumbCache>,
    keys: Option<Res<ButtonInput<KeyCode>>>,
    mut wheel: Option<ResMut<Messages<MouseWheel>>>,
    mut thumbs: Query<(&VetoThumb, &mut ImageNode, &mut Node, &ComputedNode), (Without<VetoMark>, Without<VetoCross>)>,
    mut marks: Query<(&VetoMark, &mut Node), (Without<VetoThumb>, Without<VetoScrollThumb>)>,
    mut crosses: Query<&mut ImageNode, With<VetoCross>>,
    mut grids: Query<(&ComputedNode, &mut ScrollPosition, &Children), With<VetoGrid>>,
    mut tiles: Query<&mut Node, (With<M78Button>, Without<VetoThumb>, Without<VetoMark>, Without<VetoScrollThumb>)>,
    mut bars: Query<&mut Node, (With<VetoScrollThumb>, Without<VetoThumb>)>,
    mut looked_at: Local<Option<TeamSize>>,
) {
    // A match that begins with the maps open leaves them open, unseen: its wheel is the camera's.
    let shown = online.vetoes_shown() && lobby.is_none_or(|lobby| lobby.open);
    for mut cross in &mut crosses {
        if let Some(picture) = cache.cross.as_ref().filter(|picture| cross.image != **picture) {
            cross.image = picture.clone();
        }
    }
    let turned: f32 = wheel.as_mut().map_or(0.0, |wheel| {
        if !shown {
            return 0.0;
        }
        // Taken out of the frame: nothing under the maps scrolls with them.
        wheel.drain().map(|e| if e.unit == MouseScrollUnit::Line { e.y * SCROLL_LINE } else { e.y }).sum()
    });
    if !shown {
        *looked_at = None;
        // The tiles stay, and would keep the pictures the cache lets go of.
        if !online.automatch_open {
            for (_, mut image, ..) in &mut thumbs {
                if image.image != Handle::default() {
                    image.image = Handle::default();
                }
            }
        }
        return;
    }
    let pool = online.veto_pool();
    let struck = online.vetoes_of(online.veto_tab);
    let is_struck = |i: u8| pool.get(usize::from(i)).is_some_and(|map| struck.contains(map));
    for (VetoThumb(i), mut image, mut node, computed) in &mut thumbs {
        let picture = pool.get(usize::from(*i)).and_then(|stem| cache.picture(stem));
        set_display(&mut node, picture.is_some());
        let Some((handle, size)) = picture else { continue };
        if image.image != *handle {
            image.image = handle.clone();
        }
        if computed.size().min_element() > 0.0 {
            let part = Some(cover(*size, computed.size()));
            if image.rect != part {
                image.rect = part;
            }
        }
        let light = if is_struck(*i) { Color::srgb(0.34, 0.30, 0.30) } else { Color::WHITE };
        if image.color != light {
            image.color = light;
        }
    }
    for (VetoMark(i), mut node) in &mut marks {
        set_display(&mut node, is_struck(*i));
    }
    let Ok((computed, mut scroll, inside)) = grids.single_mut() else { return };
    let k = computed.inverse_scale_factor();
    let (maps, seen) = (pool.len().min(VETO_BUTTONS), computed.size().y * k);
    let (columns, tile_h) = tiling(maps, seen);
    let size = (tile_width(columns), Val::Px(tile_h));
    let mut all = tiles.iter_many_mut(inside);
    while let Some(Ok(mut node)) = all.fetch_next() {
        if (node.width, node.height) != size {
            (node.width, node.height) = size;
        }
    }
    let whole = (maps.div_ceil(columns) as f32 * (tile_h + GAP) - GAP).max(0.0);
    let most = (whole - seen).max(0.0);
    let step = keys.map_or(0.0, |keys| {
        let press = |key| if keys.just_pressed(key) { 1.0 } else { 0.0 };
        (press(KeyCode::ArrowDown) - press(KeyCode::ArrowUp)) * SCROLL_LINE
            + (press(KeyCode::PageDown) - press(KeyCode::PageUp)) * (seen - tile_h * 0.5).max(tile_h)
    });
    // Another size starts at its top.
    let from = if *looked_at == Some(online.veto_tab) { scroll.y } else { 0.0 };
    *looked_at = Some(online.veto_tab);
    let to = if seen > 0.0 { (from - turned + step).clamp(0.0, most) } else { from };
    if scroll.y != to {
        scroll.y = to;
    }
    for mut bar in &mut bars {
        set_display(&mut bar, most > 1.0);
        if most > 1.0 {
            let (top, height) = (Val::Percent(to / whole * 100.0), Val::Percent(seen / whole * 100.0));
            if (bar.top, bar.height) != (top, height) {
                (bar.top, bar.height) = (top, height);
            }
        }
    }
}

#[cfg(test)]
#[path = "veto_modal_tests.rs"]
mod tests;
