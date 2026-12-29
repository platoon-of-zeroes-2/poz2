//! How the match HUD is laid out: CoH2's own way, or drawn together in the corners as in
//! Company of Heroes 3.
//!
//! The HUD is always built the Classic way (`gui::spawn_coh2_bottom_and_commander_hud`), so
//! every piece, its markers and the systems that keep it up to date are the same in both. In
//! Compact, [`arrange_compact`] then takes the marked pieces ([`HudPart`]) to their other
//! places, and [`place_compact`] keeps those on the window's and the minimap's size. A change
//! of the option rebuilds the HUD (`gui::sync_hud_faction_rebuild`); the few pieces that
//! outlive a rebuild are put back by [`place_compact`].
//!
//! ```text
//!                         [ VP ticker, clock ]
//!  callouts, event feed                                    call-ins
//!  [ F1 F2 F3 F4 ]                                        [ CP dial ]
//!  ( minimap )           vehicles            [ resources | HQ MAP TEAM ]
//!  (         )           infantry            [ unit card | command card ]
//!  [ map, camera, menu ]
//! ```

use std::collections::HashMap;

use bevy::prelude::*;
use bevy::ui::FocusPolicy;
use serde::{Deserialize, Serialize};

use crate::gui::{
    FIXED_CARD_H, FIXED_CARD_SCALE, FIXED_CARD_W, FactionHudRoot, GuiAction, HqSideUpgradeSlot, M41HudButton,
    MINIMAP_BOX_PX, MinimapAction, MinimapButtonTooltip, ROSTER_CARD_PX, RosterEntryUi, SelectedUnitDescText, SelectedUnitStatsText,
    SelectedUnitVetText, SpecialUpgradeColumn, TopRightInfantryRoster, TopRightVehicleRoster, retail_card_gfx,
};
use crate::hud_scale::{FollowsMinimap, StandardNode, hud_canvas, minimap_factor_in};
use crate::input::PlayerControlState;
use crate::lobby::GameOptions;
use crate::minimap::TacticalMapToggleBtn;
use crate::qol::{UnitBarPosition, UnitBarRoot};
use crate::ui_chrome::{Chrome, Plate};

/// Options → HUD Layout.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum HudLayout {
    #[default]
    Classic,
    Compact,
}

impl HudLayout {
    pub const ALL: [HudLayout; 2] = [HudLayout::Classic, HudLayout::Compact];

    pub fn label(self) -> &'static str {
        match self {
            HudLayout::Classic => "Classic (CoH2)",
            HudLayout::Compact => "Compact (CoH3)",
        }
    }
}

/// A piece of the Classic HUD that Compact moves, reshapes or puts away.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum HudPart {
    /// Of no use in Compact: the taskbar's art and shelf, the army line beside the title.
    Attic,
    /// The bottom-centre taskbar; the unit card in Compact.
    Deck,
    MainBar,
    Portrait,
    InfoRow,
    Watermark,
    TextColumn,
    /// A line of the unit card that breaks where there is no width for it.
    WrapRow,
    CallIns,
    Resources,
    CommandCard,
    BaseTabs,
    InfantryLine,
    MapButton,
    SecondMapButton,
    VpTicker,
    VpBar,
    VpCap,
    /// "YOU vs AI" in the top left corner.
    SidesLabel,
}

/// What only Compact has, and the pieces it stands somewhere of its own.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum CompactDock {
    UnitCard,
    Resources,
    CallIns,
    BaseTabs,
    /// The row of buttons under the minimap.
    Controls,
    /// The selected unit's upgrades, along the foot of its card.
    Upgrades,
}

/// Stands this far (UI px) from the right edge, where Compact has the call-ins.
#[derive(Component, Debug, Clone, Copy)]
pub(crate) struct ClearOfCallIns(pub f32);

/// Compact's CAM button: back to the opening view.
#[derive(Component)]
pub(crate) struct CameraResetButton;

/// A solid part of the Compact HUD: a click on it is not one on the battlefield.
#[derive(Component)]
pub(crate) struct SolidPanel;

/// The number of the control group a roster card's squad is in.
#[derive(Component)]
pub(crate) struct GroupBadge(poz2_sim::SquadId);

// ---------------------------------------------------------------------------------------
// Geometry (UI px)
// ---------------------------------------------------------------------------------------

/// Between two neighbours.
pub(crate) const GAP: f32 = 8.0;
/// The row of buttons the minimap stands on.
pub(crate) const CONTROLS_H: f32 = 30.0;
/// The base's production tabs, above the minimap.
const BASE_TABS_W: f32 = retail_card_gfx::TABS_W * FIXED_CARD_SCALE;
const BASE_TABS_H: f32 = retail_card_gfx::TABS_H * FIXED_CARD_SCALE;
const BASE_TABS_LEFT: f32 = 4.0;
const BASE_TABS_GAP: f32 = 3.0;
/// How much higher than in Classic everything stands that stands on the minimap.
pub(crate) const ABOVE_MINIMAP_LIFT: f32 = CONTROLS_H + BASE_TABS_GAP + BASE_TABS_H + 1.0;
/// The resource bar along the console's top, and the console's height with it.
const RESOURCES_H: f32 = 33.0;
pub(crate) const CONSOLE_TOP_PX: f32 = FIXED_CARD_H + RESOURCES_H;
/// Width of the unit card, narrower where the roster would have no room.
const UNIT_CARD_W: (f32, f32) = (270.0, 330.0);
/// The portrait with its frame, and an upgrade tile.
const PORTRAIT_PX: Vec2 = Vec2::new(106.0, 130.0);
const UPGRADE_TILE_PX: f32 = 48.0;
/// Between two cards of the roster.
const ROSTER_CARD_GAP_PX: f32 = 6.0;
/// The column of call-ins at the right edge, its own margin included.
pub(crate) const CALL_INS_W: f32 = 56.0;
/// What the roster is left between the minimap and the console, whatever the minimap's size.
pub(crate) const ROSTER_MIN_W: f32 = 280.0;
/// Classic's VP bars, and how much of each Compact takes away.
const VP_BAR_W: f32 = 190.0;
const VP_BAR_CUT: f32 = 80.0;
const VP_TICKER_W: f32 = 660.0;
/// From the middle of the screen to where the Classic roster may begin: half the ticker's bars,
/// stars and numbers.
pub(crate) const TOP_ROSTER_FROM_MIDDLE: f32 = 318.0;

/// Width of the bottom left corner: the minimap `k` times its size, or the wider base tabs.
fn corner_width(k: f32) -> f32 {
    (MINIMAP_BOX_PX.0 * k).max(BASE_TABS_LEFT + BASE_TABS_W)
}

fn unit_card_width(canvas: Vec2) -> f32 {
    let room = canvas.x - FIXED_CARD_W - corner_width(0.0) - 2.0 * GAP - 300.0;
    room.clamp(UNIT_CARD_W.0, UNIT_CARD_W.1)
}

/// Width of the console in the bottom right corner: the unit card and the command card.
pub(crate) fn console_width(canvas: Vec2) -> f32 {
    unit_card_width(canvas) + FIXED_CARD_W
}

/// `left` of the row of buttons' own three; the minimap's five follow.
const CONTROL_LEFT: [f32; 3] = [6.0, 42.0, 80.0];
const CONTROL_PX: Vec2 = Vec2::new(32.0, 24.0);

/// Left and top of a minimap button in Compact, in the box of the minimap that is `k` times
/// its size: in the row of buttons under it.
pub(crate) fn map_button_place(action: MinimapAction, k: f32) -> (f32, f32) {
    let left = match action {
        MinimapAction::NextInfantry => 120.0,
        MinimapAction::NextVehicle => 144.0,
        MinimapAction::PingAttack => 168.0,
        MinimapAction::PlayerList => 198.0,
        MinimapAction::Menu => 228.0,
    };
    (left, (MINIMAP_BOX_PX.1 * k + (CONTROLS_H - action.retail_size().1) * 0.5).round())
}

/// Between the corners: the vehicles over the infantry, both centred and growing upwards.
fn roster_node(canvas: Vec2, k: f32) -> Node {
    Node {
        position_type: PositionType::Absolute,
        bottom: Val::Px(4.0),
        left: Val::Px(corner_width(k) + GAP),
        right: Val::Px(console_width(canvas) + GAP),
        flex_direction: FlexDirection::ColumnReverse,
        align_items: AlignItems::Center,
        row_gap: Val::Px(4.0),
        ..default()
    }
}

// ---------------------------------------------------------------------------------------
// Taking the Classic HUD apart
// ---------------------------------------------------------------------------------------

/// Changes the node of `entity`.
fn reshape(world: &mut World, entity: Entity, change: impl FnOnce(&mut Node)) {
    if let Some(mut node) = world.get_mut::<Node>(entity) {
        change(&mut node);
    }
}

fn all_with<T: Component>(world: &mut World) -> Vec<Entity> {
    world.query_filtered::<Entity, With<T>>().iter(world).collect()
}

/// A panel's bundle: solid steel that keeps the clicks on it.
fn steel(plate: Plate) -> impl Bundle {
    (
        BackgroundColor(Color::srgb(0.08, 0.09, 0.11)),
        BorderColor(Color::srgb(0.30, 0.31, 0.32)),
        Chrome::Plate(plate),
        Interaction::default(),
        FocusPolicy::Block,
        SolidPanel,
    )
}

fn quick_button(parent: &mut WorldChildBuilder<'_>, kind: impl Bundle, label: &str, node: Node) {
    parent
        .spawn((
            Button,
            Node {
                height: Val::Px(CONTROL_PX.y),
                flex_shrink: 0.0,
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                border: UiRect::all(Val::Px(1.5)),
                ..node
            },
            BackgroundColor(Color::srgba(0.10, 0.13, 0.16, 0.95)),
            BorderColor(Color::srgba(0.55, 0.62, 0.68, 0.90)),
            kind,
        ))
        .with_child((
            Text::new(label),
            TextFont { font_size: 10.0, ..default() },
            TextLayout::new_with_no_wrap(),
            TextColor(Color::srgb(0.92, 0.94, 0.96)),
            PickingBehavior::IGNORE,
        ));
}

/// Turns the Classic HUD that was just built into the Compact one.
pub(crate) fn arrange_compact(world: &mut World) {
    let mut parts: HashMap<HudPart, Vec<Entity>> = HashMap::new();
    for (entity, part) in world.query::<(Entity, &HudPart)>().iter(world) {
        parts.entry(*part).or_default().push(entity);
    }
    let one = |part: HudPart| parts.get(&part).and_then(|e| e.first().copied());

    let attic = world.spawn((Node { display: Display::None, ..default() }, FactionHudRoot)).id();
    for &piece in parts.get(&HudPart::Attic).into_iter().flatten() {
        // The shelf goes empty: its two halves are taken off it below.
        world.entity_mut(piece).set_parent(attic);
    }
    for &row in parts.get(&HudPart::WrapRow).into_iter().flatten() {
        reshape(world, row, |n| (n.flex_wrap, n.column_gap) = (FlexWrap::Wrap, Val::Px(6.0)));
    }
    arrange_unit_card(world, attic, &one);
    arrange_resources(world, one(HudPart::Resources));

    if let Some(card) = one(HudPart::CommandCard) {
        world.entity_mut(card).insert((Interaction::default(), FocusPolicy::Block, SolidPanel));
    }
    // The dial at the foot, the portraits or the abilities stacked over it.
    if let Some(call_ins) = one(HudPart::CallIns) {
        let rows = world.get::<Children>(call_ins).map(|c| c.to_vec()).unwrap_or_default();
        for row in rows.into_iter().skip(1) {
            reshape(world, row, |n| {
                (n.flex_direction, n.row_gap) = (FlexDirection::ColumnReverse, Val::Px(4.0));
            });
        }
        reshape(world, call_ins, |n| {
            n.position_type = PositionType::Absolute;
            (n.right, n.bottom) = (Val::Px((CALL_INS_W - 52.0) * 0.5), Val::Px(CONSOLE_TOP_PX + 6.0));
            (n.flex_direction, n.row_gap) = (FlexDirection::ColumnReverse, Val::Px(5.0));
        });
        world.entity_mut(call_ins).remove_parent().insert((CompactDock::CallIns, FactionHudRoot));
    }
    if let Some(tabs) = one(HudPart::BaseTabs) {
        reshape(world, tabs, |n| (n.top, n.left) = (Val::Auto, Val::Px(BASE_TABS_LEFT)));
        world.entity_mut(tabs).remove_parent().insert((CompactDock::BaseTabs, FactionHudRoot));
    }
    // The ends of the shorter VP bars.
    for &cap in parts.get(&HudPart::VpCap).into_iter().flatten() {
        reshape(world, cap, |n| {
            if let Val::Px(x) = n.margin.left {
                n.margin.left = Val::Px(x - x.signum() * VP_BAR_CUT);
            }
        });
    }
    // The minimap's own corner buttons lie over this row, and it under them.
    world
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(0.0),
                bottom: Val::Px(0.0),
                height: Val::Px(CONTROLS_H),
                ..default()
            },
            steel(Plate::Card),
            ZIndex(-1),
            CompactDock::Controls,
            FactionHudRoot,
        ))
        .with_children(|row| {
            let node = Node {
                position_type: PositionType::Absolute,
                left: Val::Px(CONTROL_LEFT[2]),
                top: Val::Px((CONTROLS_H - CONTROL_PX.y) * 0.5),
                width: Val::Px(CONTROL_PX.x),
                ..default()
            };
            quick_button(row, CameraResetButton, "CAM", node);
        });
}

/// The taskbar becomes a card: portrait at the top left, the soldiers' health and the unit's
/// numbers beside it, its upgrades along the foot.
fn arrange_unit_card(world: &mut World, attic: Entity, one: &impl Fn(HudPart) -> Option<Entity>) {
    if let Some(deck) = one(HudPart::Deck) {
        world.entity_mut(deck).remove::<(FollowsMinimap, StandardNode)>().insert(CompactDock::UnitCard);
        reshape(world, deck, |n| (n.left, n.right) = (Val::Auto, Val::Px(FIXED_CARD_W)));
    }
    if let Some(portrait) = one(HudPart::Portrait) {
        reshape(world, portrait, |n| {
            (n.width, n.height) = (Val::Px(PORTRAIT_PX.x), Val::Px(PORTRAIT_PX.y));
            (n.flex_shrink, n.align_self) = (0.0, AlignSelf::FlexStart);
        });
    }
    if let Some(info) = one(HudPart::InfoRow) {
        reshape(world, info, |n| {
            (n.min_width, n.overflow) = (Val::Px(0.0), Overflow::clip());
            n.padding = UiRect::axes(Val::Px(8.0), Val::Px(6.0));
        });
    }
    if let Some(mark) = one(HudPart::Watermark) {
        reshape(world, mark, |n| (n.right, n.bottom) = (Val::Px(8.0), Val::Px(8.0)));
    }
    if let Some(column) = one(HudPart::TextColumn) {
        reshape(world, column, |n| {
            (n.min_width, n.overflow) = (Val::Px(0.0), Overflow::clip());
        });
        // The soldiers' health row is put wherever the (hidden) veterancy line stands: right
        // under the title and the status row. The numbers go last, where running out of room
        // costs least; the unit's description has no room here at all.
        let health = world
            .spawn(Node { flex_direction: FlexDirection::Column, flex_shrink: 0.0, ..default() })
            .id();
        for vet in all_with::<SelectedUnitVetText>(world) {
            world.entity_mut(vet).set_parent(health);
        }
        world.entity_mut(column).insert_children(2, &[health]);
        for text in all_with::<SelectedUnitStatsText>(world) {
            world.entity_mut(text).remove_parent().set_parent(column);
        }
        for text in all_with::<SelectedUnitDescText>(world) {
            world.entity_mut(text).set_parent(attic);
        }
    }
    let Some(bar) = one(HudPart::MainBar) else { return };
    reshape(world, bar, |n| n.height = Val::Px(FIXED_CARD_H));
    world.entity_mut(bar).insert(steel(Plate::Panel));
    let upgrades = world
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(3.0),
                bottom: Val::Px(8.0),
                column_gap: Val::Px(4.0),
                ..default()
            },
            CompactDock::Upgrades,
        ))
        .set_parent(bar)
        .id();
    let mut slots = all_with::<SpecialUpgradeColumn>(world);
    slots.extend(all_with::<HqSideUpgradeSlot>(world));
    for slot in slots {
        reshape(world, slot, |n| {
            (n.flex_direction, n.flex_wrap) = (FlexDirection::Row, FlexWrap::NoWrap);
            (n.margin, n.max_height) = (UiRect::ZERO, Val::Auto);
            n.column_gap = Val::Px(4.0);
        });
        world.entity_mut(slot).set_parent(upgrades);
    }
}

/// The resources on a bar over the whole console, with buttons for what is wanted from
/// anywhere on the map.
fn arrange_resources(world: &mut World, pill: Option<Entity>) {
    let Some(pill) = pill else { return };
    reshape(world, pill, |n| {
        (n.width, n.height, n.margin) = (Val::Auto, Val::Percent(100.0), UiRect::ZERO);
        (n.flex_grow, n.border) = (1.0, UiRect::ZERO);
        n.padding = UiRect::horizontal(Val::Px(4.0));
    });
    world.entity_mut(pill).insert((BackgroundColor(Color::NONE), BorderColor(Color::NONE)));
    let bar = world
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                right: Val::Px(0.0),
                bottom: Val::Px(FIXED_CARD_H),
                height: Val::Px(RESOURCES_H),
                align_items: AlignItems::Center,
                column_gap: Val::Px(4.0),
                padding: UiRect::horizontal(Val::Px(6.0)),
                ..default()
            },
            steel(Plate::Card),
            CompactDock::Resources,
            FactionHudRoot,
        ))
        .id();
    world.entity_mut(pill).set_parent(bar);
    world.entity_mut(bar).with_children(|bar| {
        let node = |w: f32| Node { width: Val::Px(w), ..default() };
        quick_button(bar, GuiAction::SelectBaseTab, "HQ", node(32.0));
        quick_button(bar, TacticalMapToggleBtn, "MAP", node(36.0));
        quick_button(bar, M41HudButton::PinOverlay, "TEAM", node(42.0));
    });
}

// ---------------------------------------------------------------------------------------
// Keeping it in place
// ---------------------------------------------------------------------------------------

/// The pieces [`place_compact`] looks after.
type Placed = Or<(
    With<CompactDock>,
    With<HudPart>,
    With<ClearOfCallIns>,
    With<UnitBarRoot>,
    With<MinimapButtonTooltip>,
)>;

/// Fits the Compact pieces to the window and the minimap, and gives the pieces that no
/// rebuild touches the look of the layout that is on. Runs right after a rebuild.
#[allow(clippy::type_complexity)]
pub(crate) fn place_compact(
    mut commands: Commands,
    options: Option<Res<GameOptions>>,
    windows: Query<&Window, With<bevy::window::PrimaryWindow>>,
    ui_scale: Option<Res<UiScale>>,
    computed: Query<(&CompactDock, &ComputedNode)>,
    mut nodes: Query<
        (
            Entity,
            &mut Node,
            Option<&CompactDock>,
            Option<&HudPart>,
            Option<&ClearOfCallIns>,
            Has<UnitBarRoot>,
            Has<MinimapButtonTooltip>,
            Option<&GlobalZIndex>,
        ),
        Placed,
    >,
) {
    let canvas = hud_canvas(&windows, ui_scale.as_deref());
    let layout = options.as_deref().map_or(HudLayout::default(), |o| o.hud_layout);
    let compact = layout == HudLayout::Compact;
    let k = options.as_deref().map_or(1.0, |o| minimap_factor_in(layout, o.minimap_size, canvas));
    let map_h = MINIMAP_BOX_PX.1 * k;
    // The tiles that do not fit under the portrait push the text up.
    let upgrades = computed
        .iter()
        .find(|(dock, _)| **dock == CompactDock::Upgrades)
        .map_or(0.0, |(_, node)| node.size().x * node.inverse_scale_factor());
    let text_foot = if upgrades > PORTRAIT_PX.x { UPGRADE_TILE_PX + 8.0 } else { 0.0 };

    for (entity, mut node, dock, part, clear, roster, tooltip, z) in &mut nodes {
        let mut want = node.clone();
        match dock {
            Some(CompactDock::UnitCard) => want.width = Val::Px(unit_card_width(canvas)),
            Some(CompactDock::Resources) => want.width = Val::Px(console_width(canvas)),
            Some(CompactDock::Controls) => want.width = Val::Px(corner_width(k)),
            Some(CompactDock::BaseTabs) => want.bottom = Val::Px(CONTROLS_H + map_h + BASE_TABS_GAP),
            Some(CompactDock::CallIns | CompactDock::Upgrades) | None => {}
        }
        match part {
            Some(button @ (HudPart::MapButton | HudPart::SecondMapButton)) => {
                let second = *button == HudPart::SecondMapButton;
                (want.left, want.right, want.top) = match (compact, second) {
                    (true, _) => {
                        let left = CONTROL_LEFT[usize::from(second)];
                        (Val::Px(left), Val::Auto, Val::Px((map_h + (CONTROLS_H - CONTROL_PX.y) * 0.5).round()))
                    }
                    (false, false) => (Val::Px(4.0), Val::Auto, Val::Px(4.0)),
                    (false, true) => (Val::Auto, Val::Px(6.0), Val::Px(4.0)),
                };
                // Over the row's plate, which is built after the minimap.
                let layer = GlobalZIndex(i32::from(compact));
                if z.map_or(0, |z| z.0) != layer.0 {
                    commands.entity(entity).insert(layer);
                }
            }
            Some(HudPart::VpTicker) => {
                let width = VP_TICKER_W - if compact { 2.0 * VP_BAR_CUT } else { 0.0 };
                (want.width, want.margin.left) = (Val::Px(width), Val::Px(-width * 0.5));
            }
            Some(HudPart::VpBar) => want.width = Val::Px(VP_BAR_W - if compact { VP_BAR_CUT } else { 0.0 }),
            Some(HudPart::SidesLabel) => want.display = if compact { Display::None } else { Display::Flex },
            Some(HudPart::TextColumn) if compact => want.margin.bottom = Val::Px(text_foot),
            _ => {}
        }
        if let Some(ClearOfCallIns(right)) = clear {
            want.right = Val::Px(right + if compact { CALL_INS_W } else { 0.0 });
        }
        if tooltip {
            want.top = Val::Px(if compact { map_h - 20.0 } else { -18.0 });
        }
        if roster && compact {
            want = match options.as_deref().map(GameOptions::unit_bar) {
                Some(UnitBarPosition::TopRight) => UnitBarPosition::TopRight.node(),
                _ => roster_node(canvas, k),
            };
        }
        if *node != want {
            *node = want;
        }
    }
}

/// Breaks the roster's rows where their place ends: a big army ran under the VP ticker in the
/// top right corner, and would run under the console between the corners.
#[allow(clippy::type_complexity)]
pub(crate) fn fit_roster_lines(
    options: Option<Res<GameOptions>>,
    mut lines: Query<
        (&mut Node, Option<&Children>, Has<HudPart>),
        Or<(With<TopRightInfantryRoster>, With<TopRightVehicleRoster>, With<HudPart>)>,
    >,
    parts: Query<(Entity, &HudPart)>,
    rows: Query<Entity, Or<(With<TopRightInfantryRoster>, With<TopRightVehicleRoster>)>>,
) {
    let card = ROSTER_CARD_PX
        * if options.as_ref().is_some_and(|o| o.large_roster_cards) { crate::qol::LARGE_ROSTER_CARD } else { 1.0 };
    let (layout, place) = options.map_or_else(Default::default, |o| (o.hud_layout, o.unit_bar()));
    let (wrap, justify, gap) = match layout {
        _ if place == UnitBarPosition::TopRight => (FlexWrap::Wrap, JustifyContent::FlexEnd, 6.0),
        HudLayout::Classic => (FlexWrap::Wrap, JustifyContent::FlexEnd, 6.0),
        HudLayout::Compact => (FlexWrap::WrapReverse, JustifyContent::Center, 4.0),
    };
    // The bar above the Classic deck stands its two rows side by side instead.
    let side_by_side = layout == HudLayout::Classic && place == UnitBarPosition::Bottom;
    let line = parts.iter().filter(|(_, part)| **part == HudPart::InfantryLine).map(|(e, _)| e);
    for entity in rows.iter().chain(line) {
        let Ok((mut node, cards, whole_line)) = lines.get_mut(entity) else { continue };
        let mut want = node.clone();
        (want.max_width, want.justify_content, want.row_gap) = (Val::Percent(100.0), justify, Val::Px(gap));
        want.flex_wrap = if whole_line && side_by_side { FlexWrap::NoWrap } else { wrap };
        want.width = match (whole_line, cards.map_or(0, |c| c.len())) {
            (true, _) if side_by_side => Val::Auto,
            (true, _) => Val::Percent(100.0),
            (false, 0) => Val::Auto,
            // A little to spare, or rounding sends the last card to a line of its own.
            (false, n) => Val::Px(n as f32 * (card + ROSTER_CARD_GAP_PX) - ROSTER_CARD_GAP_PX + 1.0),
        };
        if *node != want {
            *node = want;
        }
    }
}

/// A click on the Compact HUD's steel stays there: the console covers more of the ground
/// than Classic's buttons do.
pub(crate) fn hold_console_clicks(
    panels: Query<&Interaction, With<SolidPanel>>,
    mut ctrl: ResMut<PlayerControlState>,
) {
    let over = panels.iter().any(|i| *i != Interaction::None);
    crate::input::claim_ui_pointer(&mut ctrl, over);
}

/// The lowest number a squad is grouped under, `0` counting as ten.
fn group_of(ctrl: &PlayerControlState, squad: poz2_sim::SquadId) -> Option<u8> {
    ctrl.control_groups
        .iter()
        .filter(|(_, squads)| squads.contains(&squad))
        .map(|(number, _)| *number)
        .min_by_key(|number| (*number + 9) % 10)
}

/// Where a squad stands in its row of the roster: control group 1 on the left, then 2 to 9 and
/// 0, then the squads in no group, each in the order they were built.
fn roster_place(ctrl: &PlayerControlState, squad: poz2_sim::SquadId) -> (u8, poz2_sim::SquadId) {
    (group_of(ctrl, squad).map_or(10, |number| (number + 9) % 10), squad)
}

/// Puts the cards of both roster rows, in either layout, in the order of [`roster_place`].
#[allow(clippy::type_complexity)]
pub(crate) fn sort_roster_cards(
    ctrl: Res<PlayerControlState>,
    mut rows: Query<&mut Children, Or<(With<TopRightInfantryRoster>, With<TopRightVehicleRoster>)>>,
    cards: Query<&RosterEntryUi>,
) {
    let place = |card: &Entity| cards.get(*card).map_or((u8::MAX, 0), |entry| roster_place(&ctrl, entry.squad_id));
    for mut row in &mut rows {
        // Only a row out of order is written to: that lays the HUD out again.
        if !row.is_sorted_by_key(place) {
            row.sort_by_key(place);
        }
    }
}

/// Compact's roster cards carry the number of their control group.
pub(crate) fn sync_group_badges(
    mut commands: Commands,
    options: Option<Res<GameOptions>>,
    ctrl: Res<PlayerControlState>,
    cards: Query<(Entity, &RosterEntryUi), Added<RosterEntryUi>>,
    mut badges: Query<(&GroupBadge, &mut Text, &mut Node)>,
) {
    if options.is_none_or(|o| o.hud_layout != HudLayout::Compact) {
        return;
    }
    for (card, entry) in &cards {
        commands.entity(card).with_child((
            Text::new(""),
            TextFont { font_size: 11.0, ..default() },
            TextLayout::new_with_justify(JustifyText::Center),
            TextColor(Color::srgb(0.08, 0.07, 0.04)),
            BackgroundColor(Color::srgb(0.94, 0.80, 0.42)),
            Node {
                position_type: PositionType::Absolute,
                right: Val::Px(-1.0),
                top: Val::Px(38.0),
                width: Val::Px(12.0),
                display: Display::None,
                ..default()
            },
            PickingBehavior::IGNORE,
            GroupBadge(entry.squad_id),
        ));
    }
    for (badge, mut text, mut node) in &mut badges {
        let group = group_of(&ctrl, badge.0);
        let display = if group.is_some() { Display::Flex } else { Display::None };
        if node.display != display {
            node.display = display;
        }
        let label = group.map_or_else(String::new, |g| g.to_string());
        if text.0 != label {
            text.0 = label;
        }
    }
}

#[cfg(test)]
#[path = "hud_layout_tests.rs"]
mod tests;
