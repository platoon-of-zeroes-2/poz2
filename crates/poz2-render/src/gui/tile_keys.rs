//! Which key presses which command-card tile (#126).
//!
//! There is one answer, [`KeybindConfig::tile_chord`], and one place that asks it,
//! [`sync_tile_keys`], once the card is laid out. The letter on the tile, the key in its tooltip
//! and the press itself ([`handle_command_gui_clicks`]) all read what it wrote.

use super::*;
use crate::keybinds::{KeyAction, KeyChord, KeybindConfig};

/// The chord that presses the tile this key text belongs to, `None` for a tile only the mouse
/// can press.
#[derive(Component, Debug, Clone, PartialEq, Eq, Default)]
pub struct TileKey(pub Option<KeyChord>);

/// A caption that shows the live key of an action (the building tabs).
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub struct ActionKeyLabel(pub KeyAction);

/// The Hotkeys-window order `action` gives, for a layout without grid keys. An ability button
/// takes the key of its kind; only the first button of a kind has it.
pub(super) fn tile_order(action: GuiAction, kit: &KitCard) -> Option<KeyAction> {
    Some(match action {
        GuiAction::AttackMove => KeyAction::AttackMove,
        GuiAction::AttackGround => KeyAction::AttackGround,
        GuiAction::Stop => KeyAction::Stop,
        GuiAction::Retreat => KeyAction::Retreat,
        GuiAction::Reinforce => KeyAction::Reinforce,
        GuiAction::ReverseMove => KeyAction::ReverseDrive,
        GuiAction::OpenPrimaryBuild => KeyAction::PrimaryBuildMenu,
        GuiAction::OpenSecondaryBuild => KeyAction::SecondaryBuildMenu,
        GuiAction::UnloadTransport | GuiAction::Ungarrison => KeyAction::UnloadTransport,
        GuiAction::Grenade => KeyAction::ThrowGrenade,
        GuiAction::AtGrenade => KeyAction::ThrowAtGrenade,
        GuiAction::Oorah => KeyAction::Oorah,
        GuiAction::RepairVehicle => KeyAction::Repair,
        GuiAction::HoldFire | GuiAction::ToggleEmplacementHoldFire => KeyAction::HoldFire,
        GuiAction::ActivateKitAbility(i) => {
            let order = ability_order(kit.abilities.get(i)?)?;
            let first = kit.abilities.iter().position(|t| ability_order(t) == Some(order));
            return (first == Some(i)).then_some(order);
        }
        _ => return None,
    })
}

fn ability_order(tile: &KitAbilityTile) -> Option<KeyAction> {
    use poz2_sim::AbilityArchetype as A;
    match tile.view.spec.archetype {
        _ if tile.is_info() => None,
        A::GrenadeFrag | A::GrenadeBundle | A::GrenadeIncendiary | A::RifleGrenade | A::Satchel => {
            Some(KeyAction::ThrowGrenade)
        }
        A::AtGrenade => Some(KeyAction::ThrowAtGrenade),
        A::SpeedBurst => Some(KeyAction::Oorah),
        _ if crate::input::is_salvage_stem(&tile.view.spec.stem) => Some(KeyAction::Salvage),
        A::Repair => Some(KeyAction::Repair),
        A::HoldFire => Some(KeyAction::HoldFire),
        _ => None,
    }
}

/// The orders on the open card that go by their own key ([`KeyAction::keeps_own_key`]).
fn own_key(action: GuiAction) -> Option<KeyAction> {
    tile_order(action, &KitCard::default()).filter(|order| order.keeps_own_key())
}

/// The tiles that show on the open 4x3 card.
#[derive(bevy::ecs::system::SystemParam)]
pub struct OpenCard<'w, 's> {
    panels: Query<'w, 's, (&'static CommandGridPanel, &'static Node, &'static Children)>,
    #[allow(clippy::type_complexity)]
    layers: Query<'w, 's, &'static Children, Or<(With<card_cells::CellLayer>, With<FixedCardLayer>)>>,
    tiles: Query<'w, 's, (&'static GuiAction, &'static Node, &'static Children)>,
}

impl OpenCard<'_, '_> {
    /// Each shown tile's action, and the grid position `letter` finds on it.
    fn shown(&self, letter: impl Fn(Entity) -> Option<usize>) -> Vec<(GuiAction, Option<usize>)> {
        let card = self.panels.iter().filter(|(_, node, _)| node.display != Display::None);
        card.flat_map(|(_, _, kids)| kids)
            .filter_map(|layer| self.layers.get(*layer).ok())
            .flatten()
            .filter_map(|tile| self.tiles.get(*tile).ok())
            .filter(|(_, node, _)| node.display != Display::None && node.width != Val::Px(0.0))
            .map(|(action, _, kids)| (*action, kids.iter().find_map(&letter)))
            .collect()
    }
}

/// Lend each tile of the upgrade columns, which are not on the grid, the key of a grid position
/// the open card leaves blank: the one it would like ([`kit_upgrade_letters`]), else the first of
/// [`UPGRADE_KEY_SLOTS`]. With none left only the mouse presses it.
#[allow(clippy::type_complexity)]
pub fn sync_upgrade_column_keys(
    sim: Res<SimResource>,
    ctrl: Res<PlayerControlState>,
    keybinds: Option<Res<KeybindConfig>>,
    card: OpenCard,
    columns: Query<(&Node, &Children, Has<HqSideUpgradeSlot>), Or<(With<SpecialUpgradeColumn>, With<HqSideUpgradeSlot>)>>,
    mut letters: Query<&mut TileRetailLetter>,
) {
    let mut free = [true; 12];
    for (action, slot) in card.shown(|text| letters.get(text).ok()?.0) {
        if let Some(slot) = slot {
            free[slot] = false;
        }
        // Nor the position whose key is the own key of an order on the card.
        if let Some((kb, own)) = keybinds.as_deref().and_then(|kb| Some((kb, kb.live_chord(own_key(action)?)?))) {
            for (slot, place) in crate::keybinds::COMMAND_GRID.iter().enumerate() {
                free[slot] &= !kb.live_chord(*place).is_some_and(|chord| chord.same_chord(own));
            }
        }
    }
    let kit = KitCard::of(&sim.world, sim.local_player_id, &ctrl);
    let liked = kit_upgrade_letters(&sim.world, sim.local_player_id, &ctrl, &kit);
    // The column on the left picks first.
    let mut columns: Vec<_> = columns.iter().collect();
    columns.sort_by_key(|(_, _, hq_side)| *hq_side);
    for (column, kids, _) in columns {
        for (action, node, texts) in kids.iter().filter_map(|tile| card.tiles.get(tile).ok()) {
            let likes = match action {
                GuiAction::PurchaseKitUpgrade(i) => liked.get(*i).copied().flatten(),
                _ => None,
            };
            let shown = column.display != Display::None && node.display != Display::None;
            let slot = likes.into_iter().chain(UPGRADE_KEY_SLOTS).find(|slot| shown && free[*slot]);
            if let Some(slot) = slot {
                free[slot] = false;
            }
            for text in texts.iter() {
                if let Ok(mut letter) = letters.get_mut(text)
                    && letter.0 != slot
                {
                    letter.0 = slot;
                }
            }
        }
    }
}

/// Give every tile the key of the grid position it sits on, in the active layout. An order that
/// [`KeyAction::keeps_own_key`], or that the player gave a key though it is
/// [`KeyAction::on_its_tile`], has that key instead, unless another tile of the open card has it:
/// with tanks and infantry selected in WASD Camera, `U` stays Retreat's. Runs after the systems
/// that place the tiles.
#[allow(clippy::type_complexity)]
pub fn sync_tile_keys(
    sim: Res<SimResource>,
    ctrl: Res<PlayerControlState>,
    keybinds: Option<Res<KeybindConfig>>,
    card: OpenCard,
    letters: Query<&TileRetailLetter>,
    mut tiles: Query<(&TileHotkeyText, &TileRetailLetter, &mut TileKey, &mut Text), Without<ActionKeyLabel>>,
    mut labels: Query<(&ActionKeyLabel, &mut Text), Without<TileHotkeyText>>,
) {
    let kb = keybinds.as_deref();
    // Only a layout that leaves a grid position without a key falls back on the orders' keys.
    let gaps = kb.is_some_and(|kb| crate::keybinds::COMMAND_GRID.iter().any(|slot| kb.live_chord(*slot).is_none()));
    // As does one where the player gave an order that is only a tile a key of its own.
    let chosen = |order: &KeyAction| order.on_its_tile() && kb.is_some_and(|kb| kb.live_chord(*order).is_some());
    let gaps = gaps || crate::keybinds::UNIT_ORDERS.iter().any(chosen);
    let kit = if gaps { KitCard::of(&sim.world, sim.local_player_id, &ctrl) } else { KitCard::default() };
    let shown = card.shown(|text| letters.get(text).ok()?.0);
    for (tag, letter, mut key, mut text) in &mut tiles {
        // `Esc` backs out of a build menu before it opens the pause menu, in every layout.
        if tag.0 == GuiAction::CloseBuildSubmenu {
            continue;
        }
        let order = if gaps { tile_order(tag.0, &kit) } else { None };
        let (chord, label) = match kb {
            Some(kb) => {
                let own = own_key(tag.0).or(order.filter(chosen));
                let own = own.filter(|_| letter.0.is_some()).and_then(|order| kb.live_chord(order));
                let own = own.filter(|own| {
                    let on_another = |(action, slot): &(GuiAction, Option<usize>)| {
                        *action != tag.0 && kb.tile_chord(*slot, None).is_some_and(|chord| chord.same_chord(own))
                    };
                    !shown.iter().any(on_another)
                });
                let chord = own.or_else(|| kb.tile_chord(letter.0, order)).cloned();
                let label = chord.as_ref().map(KeyChord::label).unwrap_or_default();
                (chord, label)
            }
            None => (None, letter.0.map_or("", |slot| crate::keybinds::GRID_RETAIL_LETTERS[slot]).to_string()),
        };
        if key.0 != chord {
            key.0 = chord;
        }
        set_neq!(text.0, label);
    }
    let Some(kb) = kb else {
        return;
    };
    for (action, mut text) in &mut labels {
        let label = kb.live_chord(action.0).map(KeyChord::label).unwrap_or_default();
        set_neq!(text.0, label);
    }
}
