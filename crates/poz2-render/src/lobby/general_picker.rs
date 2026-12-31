//! The AI General window: who plays a computer's seat. The standard AI, one of the army's
//! generals drawn by the match, or one of them by name, each with the face of the commander they
//! bring and a line of what they are known for.

use super::widgets::text;
use super::*;
use crate::gui::UiIconBank;
use crate::ui_theme::{hairline, sheet};

/// Stacking layer of the window's shade and its full-screen close button.
pub(super) const MENU_Z: i32 = 206;
/// The window sits one global layer above the shade. Bevy sorts UI stacking roots by
/// `(GlobalZIndex, ZIndex)`: at the shade's own layer the window (`ZIndex(2)`) sorted under it
/// (`ZIndex(206)`), so the invisible close button took every click meant for a general and the
/// seat stayed Standard.
pub(super) const PANEL_Z: i32 = MENU_Z + 1;
/// Rows of the window: Standard AI, Random General and the generals of an army.
pub(super) const ROWS: usize = 8;
/// Rows there are for every army there is.
const FILLED: f32 = 7.0;
const ROW_H: f32 = 66.0;
const FACE: Vec2 = Vec2::new(42.0, 56.0);

/// The general's face in row `0`, or the army's crest in the two rows of nobody in particular.
#[derive(Component, Debug, Clone, Copy)]
pub struct GeneralPicture(u8);

pub(super) fn spawn_archetype_menu(root: &mut ChildSpawnerCommands<'_>) {
    root.spawn((
        LobbyOverlayLayer::ArchetypeMenu,
        ThemeRoot,
        Skin::Shade,
        Node {
            position_type: PositionType::Absolute,
            left: Val::Px(0.0),
            top: Val::Px(0.0),
            width: Val::Percent(100.0),
            height: Val::Percent(100.0),
            display: Display::None,
            justify_content: JustifyContent::Center,
            align_items: AlignItems::Center,
            ..default()
        },
        BackgroundColor(Color::NONE),
        ZIndex(MENU_Z),
        GlobalZIndex(MENU_Z),
        FocusPolicy::Block,
    ))
    .with_children(|shade| {
        let whole = Node {
            position_type: PositionType::Absolute,
            left: Val::Px(0.0),
            top: Val::Px(0.0),
            width: Val::Percent(100.0),
            height: Val::Percent(100.0),
            ..default()
        };
        shade.spawn((
            Button,
            LobbyButton::CloseArchetypeMenu,
            ThemedButton::Bare,
            whole,
            BackgroundColor(Color::NONE),
            BorderColor::all(Color::NONE),
            FocusPolicy::Block,
        ));
        let node = Node {
            width: Val::Px(700.0),
            max_width: Val::Percent(96.0),
            max_height: Val::Percent(92.0),
            flex_direction: FlexDirection::Column,
            padding: UiRect::axes(Val::Px(26.0), Val::Px(18.0)),
            row_gap: Val::Px(10.0),
            ..default()
        };
        sheet(shade, Skin::Window, node, (FocusPolicy::Block, ZIndex(2), GlobalZIndex(PANEL_Z)), |window| {
            window.spawn(row_node(18.0)).with_children(|head| {
                text(head, "AI GENERAL", 30.0, PAPER, None, ());
                let note = Node { flex_grow: 1.0, flex_basis: Val::Px(0.0), min_width: Val::Px(0.0), padding: UiRect::top(Val::Px(8.0)), ..default() };
                head.spawn(note).with_children(|note| text(note, GENERALS_HINT, 14.0, MUTED, None, ()));
                let close = (LobbyButton::CloseArchetypeMenu, ThemedButton::Tool);
                spawn_button(head, close, "CLOSE", None, Val::Px(76.0), 34.0, 17.0, ROW_BG, STEEL_EDGE);
            });
            hairline(window);
            let node = Node {
                width: Val::Percent(100.0),
                height: Val::Px(FILLED * ROW_H + (FILLED - 1.0) * ARCHETYPE_SCROLL_GAP),
                min_height: Val::Px(0.0),
                flex_direction: FlexDirection::Column,
                row_gap: Val::Px(ARCHETYPE_SCROLL_GAP),
                overflow: Overflow::scroll_y(),
                ..default()
            };
            let flat = (BackgroundColor(Color::NONE), BorderColor::all(Color::NONE), FocusPolicy::Block);
            window
                .spawn((Button, LobbyButton::ArchetypeList, ThemedButton::Bare, ArchetypeListScroll, ScrollPosition::default(), node, flat))
                .with_children(|list| (0..ROWS as u8).for_each(|index| spawn_option(list, index)));
        });
    });
}

fn spawn_option(list: &mut ChildSpawnerCommands<'_>, index: u8) {
    let node = Node {
        height: Val::Px(ROW_H),
        padding: UiRect::axes(Val::Px(10.0), Val::Px(4.0)),
        border: UiRect::left(Val::Px(3.0)),
        overflow: Overflow::clip(),
        ..row_node(14.0)
    };
    let flat = (BackgroundColor(ROW_BG), BorderColor::all(STEEL_EDGE), FocusPolicy::Block);
    list.spawn((Button, LobbyButton::ArchetypeOption(index), ThemedButton::Line, Node { flex_shrink: 0.0, ..node }, flat)).with_children(|row| {
        let nobody = index < 2;
        let node = Node {
            width: Val::Px(FACE.x),
            height: Val::Px(FACE.y),
            flex_shrink: 0.0,
            justify_content: JustifyContent::Center,
            align_items: AlignItems::Center,
            overflow: Overflow::clip(),
            ..default()
        };
        let mut face = row.spawn((node, FocusPolicy::Pass, Pickable::IGNORE));
        if !nobody {
            face.insert((Skin::Frame, BackgroundColor(Color::NONE)));
        }
        face.with_children(|face| spawn_picture(face, GeneralPicture(index), if nobody { FACE.x } else { FACE.y }));
        let lines = Node { flex_grow: 1.0, flex_basis: Val::Px(0.0), min_width: Val::Px(0.0), flex_direction: FlexDirection::Column, row_gap: Val::Px(2.0), ..default() };
        row.spawn((lines, FocusPolicy::Pass, Pickable::IGNORE)).with_children(|lines| {
            lines.spawn((Node { align_items: AlignItems::Baseline, ..row_node(10.0) }, FocusPolicy::Pass, Pickable::IGNORE)).with_children(|name| {
                text(name, "", 19.0, PAPER, None, (LobbyTextRole::ArchetypeOption(index), Face::Display));
                text(name, "", 15.0, BRASS, None, (LobbyTextRole::ArchetypeStyle(index), Face::Strong));
            });
            text(lines, "", 14.0, MUTED, None, (LobbyTextRole::ArchetypeLine(index), Face::Body));
        });
    });
}

/// The general in row `index` of the open window. The first two rows are nobody in particular.
pub(super) fn general_in_row(state: &LobbyState, index: u8) -> Option<&'static ai_personas::AiPersona> {
    let seat = state.lobby.slots.get(usize::from(state.archetype_menu_slot?))?;
    let generals = archetypes_for_faction(state, Faction::from_code(&seat.faction_code)?);
    ai_personas::by_id(&generals.get(usize::from(index.checked_sub(2)?))?.id)
}

/// The faces and the crests follow the army of the seat the window is open for.
pub fn sync_general_pictures(
    lobby: Option<Res<LobbyState>>,
    icons: Option<Res<UiIconBank>>,
    mut pictures: Query<(&GeneralPicture, &mut ImageNode)>,
) {
    let (Some(lobby), Some(icons)) = (lobby, icons) else { return };
    let Some(seat) = lobby.archetype_menu_slot.and_then(|slot| lobby.lobby.slots.get(usize::from(slot))) else { return };
    for (GeneralPicture(index), mut image) in &mut pictures {
        let symbol = match general_in_row(&lobby, *index) {
            Some(general) => RetailCommander::by_server_id(general.commander).map(commander_portrait_symbol),
            None => (*index < 2).then(|| faction_crest_symbol(&seat.faction_code, true)),
        };
        apply_icon_symbol(&mut image, &icons, symbol);
    }
}

/// For the capture of the window: open it for the first computer in the lobby, which has a
/// general already.
pub(crate) fn stage_picker_demo(state: &mut LobbyState) {
    let seat = state.lobby.slots.iter().position(|seat| seat_is_ai(&seat.controller)).map(|slot| slot as u8);
    state.archetype_menu_slot = seat;
    pick_archetype_option(state, 3);
    state.archetype_menu_slot = seat;
}

/// Put it away again.
pub(crate) fn close(state: &mut LobbyState) {
    state.archetype_menu_slot = None;
}
