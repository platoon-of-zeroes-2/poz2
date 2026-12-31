//! The window an army is picked in, for a seat of the lobby: the two sides beside each other,
//! each army its crest and its name as in the War Room.
//!
//! The window is as large for two armies as for ten: the cards of a side share its half, and
//! crests get smaller before anything else gives.

use bevy::prelude::*;
use bevy::text::LineBreak;
use bevy::ui::FocusPolicy;
use poz2_net::faction_label;
use poz2_sim::Faction;

use super::widgets::{button, row, text};
use super::window::{TAB_H, column, grow, shade, window};
use super::{BRASS, LobbyButton, LobbyOverlayLayer, LobbyTextRole, MUTED, PAPER, ROW_BG, STEEL_EDGE, faction_crest_symbol};
use crate::gui::UiIconBank;
use crate::ui_button::Button;
use crate::ui_chrome::Side;
use crate::ui_theme::{Face, Skin, ThemedButton, hairline};

/// The window, for however many armies.
pub(crate) const PICKER: Vec2 = Vec2::new(1110.0, 360.0);
/// A card at its widest.
pub(crate) const CARD_W: f32 = 158.0;
const CARD_GAP: f32 = 8.0;
const CREST: f32 = 116.0;
/// Room for a name of two lines, so that a short one stands as high.
const NAME_H: f32 = 48.0;

/// The window itself, without the shade behind it.
#[derive(Component)]
pub(crate) struct ArmyWindow;

/// An army on offer.
pub(crate) struct ArmyChoice {
    /// What a click on it picks, see [`LobbyButton::FactionPick`].
    pub index: u8,
    pub name: String,
    pub allied: bool,
    pub crest: Option<Handle<Image>>,
}

/// Every army this game has.
fn armies(icons: &UiIconBank) -> Vec<ArmyChoice> {
    let choice = |(index, faction): (usize, Faction)| ArmyChoice {
        index: index as u8,
        name: faction_label(faction.code()).to_string(),
        allied: faction.is_allies(),
        crest: icons.get(faction_crest_symbol(faction.code(), false)),
    };
    Faction::all().into_iter().enumerate().map(choice).collect()
}

pub(super) fn spawn_army_picker(root: &mut ChildSpawnerCommands<'_>, icons: &UiIconBank) {
    spawn_picker_of(root, &armies(icons));
}

pub(super) fn spawn_picker_of(root: &mut ChildSpawnerCommands<'_>, armies: &[ArmyChoice]) {
    root.spawn((LobbyOverlayLayer::FactionModal, shade(212))).with_children(|shade| {
        window(shade, PICKER, ArmyWindow, (), |panel| {
            panel.spawn(Node { min_height: Val::Px(TAB_H), ..row(16.0) }).with_children(|head| {
                text(head, "SELECT ARMY", 30.0, PAPER, None, ());
                text(head, "", 19.0, BRASS, None, LobbyTextRole::FactionPickerTitle);
                grow(head);
                button(head, (LobbyButton::CloseFactionPicker, ThemedButton::Tool), "CANCEL", (), Val::Px(70.0), 34.0, 17.0, ROW_BG, STEEL_EDGE);
            });
            hairline(panel);
            panel.spawn(Node { column_gap: Val::Px(28.0), flex_grow: 1.0, ..default() }).with_children(|sides| {
                for (allied, side, title) in [(true, Side::Allies, "ALLIES"), (false, Side::Axis, "AXIS")] {
                    let half = Node { flex_grow: 1.0, flex_basis: Val::Px(0.0), min_width: Val::Px(0.0), ..column(6.0) };
                    sides.spawn(half).with_children(|half| {
                        text(half, title, 17.0, MUTED, None, ());
                        let line = Node { width: Val::Percent(100.0), height: Val::Px(2.0), flex_shrink: 0.0, ..default() };
                        half.spawn((Skin::SideLine(side), line, BackgroundColor(Color::NONE)));
                        let cards = Node { width: Val::Percent(100.0), flex_grow: 1.0, column_gap: Val::Px(CARD_GAP), ..default() };
                        half.spawn(cards).with_children(|cards| {
                            for army in armies.iter().filter(|army| army.allied == allied) {
                                spawn_card(cards, army);
                            }
                        });
                    });
                }
            });
        });
    });
}

fn spawn_card(cards: &mut ChildSpawnerCommands<'_>, army: &ArmyChoice) {
    let node = Node {
        flex_grow: 1.0,
        flex_basis: Val::Px(0.0),
        min_width: Val::Px(0.0),
        max_width: Val::Px(CARD_W),
        align_items: AlignItems::Center,
        justify_content: JustifyContent::Center,
        padding: UiRect::axes(Val::Px(6.0), Val::Px(8.0)),
        border: UiRect::bottom(Val::Px(3.0)),
        overflow: Overflow::clip(),
        ..column(8.0)
    };
    let flat = (BackgroundColor(ROW_BG), BorderColor::all(STEEL_EDGE), FocusPolicy::Block);
    cards.spawn((Button, LobbyButton::FactionPick(army.index), ThemedButton::Crest, node, flat)).with_children(|card| {
        let crest = Node { width: Val::Px(CREST), max_width: Val::Percent(100.0), height: Val::Px(CREST), justify_content: JustifyContent::Center, align_items: AlignItems::Center, ..default() };
        card.spawn((crest, FocusPolicy::Pass, Pickable::IGNORE)).with_children(|room| {
            if let Some(image) = &army.crest {
                let node = Node { width: Val::Percent(100.0), aspect_ratio: Some(1.0), ..default() };
                room.spawn((ImageNode::new(image.clone()), node, FocusPolicy::Pass, Pickable::IGNORE));
            }
        });
        // Its colour follows the card it is written on.
        card.spawn((
            Text::new(crate::mod_manager::plain(&army.name, 26)),
            TextFont { font_size: FontSize::Px(19.0), ..default() },
            TextColor(PAPER),
            TextLayout::new(Justify::Center, LineBreak::WordOrCharacter),
            Node { max_width: Val::Percent(100.0), height: Val::Px(NAME_H), flex_shrink: 0.0, ..default() },
            Face::Strong,
            FocusPolicy::Pass,
            Pickable::IGNORE,
        ));
    });
}
