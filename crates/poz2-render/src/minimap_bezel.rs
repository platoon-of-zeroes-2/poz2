//! The round pads on the minimap's steel frame, and the buttons that sit on them.
//!
//! The retail frame has three pads painted on it: a big one at the top left and two at the top
//! right. POZ2 has more buttons than that. The others get a socket, which is one of the painted
//! pads cut out of the frame again, so it is steel of the same season. A pad is kept as
//! fractions of the frame's own box: a button placed by it is dead centre at every minimap
//! size, HUD scale and resolution, and takes clicks over the pad's whole circle and no further.
//!
//! In the Compact HUD the buttons stand in a row under the minimap instead
//! ([`crate::hud_layout::control_place`]).

use bevy::prelude::*;

use crate::gui::{MINIMAP_BOX_PX, MinimapAction, RETAIL_MINIMAP_FRAME_PX, minimap_chrome_scale};
use crate::hud_layout::{HudLayout, control_place};
use crate::hud_scale::MinimapPlace;
use crate::input::PlayerControlState;
use crate::minimap::SecondMonitorTacMapWindow;
use crate::ui_button::{Button, Interaction};
use crate::ui_chrome::Chrome;

/// A round pad, as fractions of the frame's box: its centre, and its radius over the width.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Pad {
    pub centre: Vec2,
    pub radius: f32,
}

impl Pad {
    /// From pixels of the retail frame.
    const fn in_art(x: f32, y: f32, radius: f32) -> Self {
        let (w, h) = RETAIL_MINIMAP_FRAME_PX;
        Pad { centre: Vec2::new(x / w, y / h), radius: radius / w }
    }

    /// The square round the pad (UI px, from the top left of the minimap's box) on a minimap
    /// `k` times its size.
    pub fn place(self, k: f32) -> Rect {
        let (w, h) = (MINIMAP_BOX_PX.0 * k, MINIMAP_BOX_PX.1 * k);
        Rect::from_center_half_size(self.centre * Vec2::new(w, h), Vec2::splat(self.radius * w))
    }

    /// The same square with its rim, in percent of the box: a socket's node.
    fn socket_node(self) -> Node {
        let half = Vec2::new(self.radius, self.radius * MINIMAP_BOX_PX.0 / MINIMAP_BOX_PX.1) * RIM;
        let min = (self.centre - half) * 100.0;
        Node {
            position_type: PositionType::Absolute,
            left: Val::Percent(min.x),
            top: Val::Percent(min.y),
            width: Val::Percent(half.x * 200.0),
            height: Val::Percent(half.y * 200.0),
            border_radius: BorderRadius::MAX,
            ..default()
        }
    }
}

/// The painted pads, to the groove round each. Measured on the installed game's frames by
/// `live_the_pads_are_where_the_retail_frames_paint_them`, which says where they are when these
/// are wrong.
const TOP_LEFT: Pad = Pad::in_art(27.75, 39.6, 20.0);
const TOP_RIGHT: Pad = Pad::in_art(313.25, 26.4, 16.5);
const RIGHT: Pad = Pad::in_art(356.6, 75.6, 16.5);
/// The rounded end of the blank steel lobe at the bottom right, measured with the pads.
#[cfg(test)]
const LOBE: Pad = Pad::in_art(345.0, 333.25, 23.5);

/// A painted pad's lit rim outside its groove, as a multiple of its radius.
const RIM: f32 = 18.0 / 16.5;

/// A button on the minimap's frame.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BezelButton {
    /// `MAP`: the tactical map over the battlefield.
    TacticalMap,
    /// `2ND`: the tactical map in a window of its own.
    SecondMonitor,
    Rim(MinimapAction),
}

impl BezelButton {
    pub const ALL: [BezelButton; 7] = [
        BezelButton::TacticalMap,
        BezelButton::SecondMonitor,
        BezelButton::Rim(MinimapAction::NextInfantry),
        BezelButton::Rim(MinimapAction::NextVehicle),
        BezelButton::Rim(MinimapAction::PingAttack),
        BezelButton::Rim(MinimapAction::PlayerList),
        BezelButton::Rim(MinimapAction::Menu),
    ];

    /// Where the button sits: a painted pad, or POZ2's own spot for a socket on bare steel.
    pub fn pad(self) -> Pad {
        match self {
            BezelButton::TacticalMap => TOP_LEFT,
            BezelButton::Rim(MinimapAction::PlayerList) => TOP_RIGHT,
            BezelButton::Rim(MinimapAction::Menu) => RIGHT,
            // The recess in the corner between the two pads at the top right.
            BezelButton::SecondMonitor => Pad::in_art(355.0, 38.0, 16.0),
            // In the middle of the lobe's rounded end.
            BezelButton::Rim(MinimapAction::PingAttack) => Pad::in_art(345.0, 333.25, 16.5),
            // The bottom left corner is one plate with rivets along its edge.
            BezelButton::Rim(MinimapAction::NextInfantry) => Pad::in_art(24.5, 305.0, 15.0),
            BezelButton::Rim(MinimapAction::NextVehicle) => Pad::in_art(53.0, 335.0, 15.0),
        }
    }

    /// Whether the frame has this button's pad painted on it.
    fn is_painted(self) -> bool {
        [TOP_LEFT, TOP_RIGHT, RIGHT].contains(&self.pad())
    }

    fn label_colors(self) -> (Color, Color, Color) {
        match self {
            BezelButton::SecondMonitor => {
                (Color::srgba(0.10, 0.15, 0.22, 0.95), Color::srgba(0.45, 0.72, 0.92, 0.90), Color::srgb(0.85, 0.95, 1.0))
            }
            _ => {
                (Color::srgba(0.10, 0.13, 0.16, 0.95), Color::srgba(0.55, 0.62, 0.68, 0.90), Color::srgb(0.92, 0.94, 0.96))
            }
        }
    }
}

/// Steel under a button where the frame has no pad of its own.
#[derive(Component)]
pub(crate) struct BezelSocket;

/// The sockets, as children of the minimap's box and over its frame. Without the retail
/// `frame` every button gets a plain one.
pub(crate) fn spawn_sockets(root: &mut ChildSpawnerCommands<'_>, frame: Option<&Handle<Image>>) {
    for button in BezelButton::ALL {
        let node = button.pad().socket_node();
        let common = (BezelSocket, Pickable::IGNORE);
        match frame {
            Some(_) if button.is_painted() => {}
            Some(frame) => {
                let at = TOP_RIGHT.centre * Vec2::from(RETAIL_MINIMAP_FRAME_PX);
                let reach = Vec2::splat(TOP_RIGHT.radius * RETAIL_MINIMAP_FRAME_PX.0 * RIM);
                let disc = ImageNode::new(frame.clone()).with_rect(Rect::from_center_half_size(at, reach));
                root.spawn((disc, node, common));
            }
            None => {
                root.spawn((
                    Node { border: UiRect::all(Val::Px(1.5)), ..node },
                    BackgroundColor(Color::srgb(0.36, 0.34, 0.31)),
                    BorderColor::all(Color::srgb(0.10, 0.09, 0.08)),
                    common,
                ));
            }
        }
    }
}

/// `MAP` and `2ND`, as children of the minimap's box.
pub(crate) fn spawn_map_buttons(root: &mut ChildSpawnerCommands<'_>) {
    for (button, label) in [(BezelButton::TacticalMap, "MAP"), (BezelButton::SecondMonitor, "2ND")] {
        let mut spawned = root.spawn((Button, button_node(button, HudLayout::Classic, 1.0), Chrome::Auto, button));
        spawned.with_child((
            Text::new(label),
            TextFont { font_size: FontSize::Px(13.0), ..default() },
            TextLayout::no_wrap(),
            TextColor(INK),
            Pickable::IGNORE,
        ));
        match button {
            BezelButton::TacticalMap => spawned.insert(crate::minimap::TacticalMapToggleBtn),
            _ => spawned.insert(crate::minimap::SecondMonitorTacMapBtn),
        };
    }
}

/// The colours of the retail button art, idle and lit: near-black on the steel, then cream.
const INK: Color = Color::srgb(0.06, 0.055, 0.05);
const INK_LIT: Color = Color::srgb(1.0, 0.93, 0.80);
/// A label's font size over its pad's diameter, and the least that can still be read.
const LABEL_SIZE: f32 = 0.44;
const LEAST_LABEL_PX: f32 = 12.0;

/// The node of `button` in the minimap's box, `k` times its size. The art inside fills what the
/// padding leaves: on a pad that puts the middle of the drawn figure, which is not always the
/// middle of its sprite, on the middle of the pad.
pub(crate) fn button_node(button: BezelButton, layout: HudLayout, k: f32) -> Node {
    let node = Node {
        position_type: PositionType::Absolute,
        justify_content: JustifyContent::Center,
        align_items: AlignItems::Center,
        ..default()
    };
    if layout == HudLayout::Compact {
        let (place, border) = control_place(button, k);
        return Node {
            left: Val::Px(place.min.x),
            top: Val::Px(place.min.y),
            width: Val::Px(place.width()),
            height: Val::Px(place.height()),
            border: UiRect::all(Val::Px(border)),
            border_radius: match button {
                BezelButton::Rim(_) => BorderRadius::all(Val::Px(3.0)),
                _ => BorderRadius::DEFAULT,
            },
            ..node
        };
    }
    let place = button.pad().place(k);
    let padding = match button {
        BezelButton::Rim(action) => {
            let s = minimap_chrome_scale() * k;
            let art = Vec2::from(action.retail_size()) * s;
            let min = place.half_size() - Vec2::from(action.figure_centre()) * s;
            let max = place.size() - art - min;
            UiRect { left: Val::Px(min.x), right: Val::Px(max.x), top: Val::Px(min.y), bottom: Val::Px(max.y) }
        }
        _ => UiRect::ZERO,
    };
    Node {
        left: Val::Px(place.min.x),
        top: Val::Px(place.min.y),
        width: Val::Px(place.width()),
        height: Val::Px(place.height()),
        border_radius: BorderRadius::MAX,
        padding,
        ..node
    }
}

/// How the seven buttons look at the moment.
type Look = (&'static mut Node, &'static mut BackgroundColor, &'static mut BorderColor);

/// Keeps the buttons on their pads, or in Compact's row, and dresses them for where they are: on
/// a pad the steel is the button and only the figure or the label lights up.
#[allow(clippy::type_complexity)]
pub(crate) fn place_bezel_buttons(
    mut commands: Commands,
    place: MinimapPlace,
    ctrl: Option<Res<PlayerControlState>>,
    second_map: Query<(), With<SecondMonitorTacMapWindow>>,
    mut buttons: Query<(Entity, &BezelButton, &Interaction, &Children, Look, Option<&GlobalZIndex>)>,
    mut sockets: Query<&mut Node, (With<BezelSocket>, Without<BezelButton>)>,
    mut labels: Query<(&mut TextColor, &mut TextFont)>,
    mut dressed: Local<std::collections::HashMap<Entity, HudLayout>>,
) {
    let (layout, k) = place.layout_and_factor();
    let on_pads = layout == HudLayout::Classic;
    let shown = if on_pads { Display::Flex } else { Display::None };
    for mut node in &mut sockets {
        if node.display != shown {
            node.display = shown;
        }
    }
    dressed.retain(|entity, _| buttons.contains(*entity));
    for (entity, button, interaction, children, (mut node, mut fill, mut edge), z) in &mut buttons {
        node.set_if_neq(button_node(*button, layout, k));
        let rim = matches!(button, BezelButton::Rim(_));
        let (steel, line, text) = button.label_colors();
        // Only once for each layout: chrome takes the colours of the labelled buttons away.
        if dressed.insert(entity, layout) != Some(layout) {
            let (body, edges) = match (on_pads, rim) {
                (true, _) => (Color::NONE, Color::NONE),
                (false, false) => (steel, line),
                // A dark socket with a thin steel edge under the retail art.
                (false, true) => (Color::srgba(0.03, 0.04, 0.05, 0.55), Color::srgba(0.62, 0.60, 0.50, 0.70)),
            };
            (*fill, *edge) = (body.into(), BorderColor::all(edges));
        }
        if rim {
            continue;
        }
        // Over the row's plate, which is built after the minimap.
        let layer = GlobalZIndex(i32::from(!on_pads));
        if z.map_or(0, |z| z.0) != layer.0 {
            commands.entity(entity).insert(layer);
        }
        let open = match button {
            BezelButton::SecondMonitor => !second_map.is_empty(),
            _ => ctrl.as_deref().is_some_and(|c| c.show_tactical_map),
        };
        let (color, size) = if on_pads {
            let lit = open || *interaction != Interaction::None;
            let size = (button.pad().place(k).width() * LABEL_SIZE).max(LEAST_LABEL_PX);
            (if lit { INK_LIT } else { INK }, size)
        } else {
            (text, 13.0)
        };
        for &child in children {
            let Ok((mut ink, mut font)) = labels.get_mut(child) else { continue };
            if ink.0 != color {
                ink.0 = color;
            }
            if font.font_size != FontSize::Px(size) {
                font.font_size = FontSize::Px(size);
            }
        }
    }
}

#[cfg(test)]
#[path = "minimap_bezel_tests.rs"]
mod tests;
