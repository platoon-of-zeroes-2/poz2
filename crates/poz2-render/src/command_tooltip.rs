//! Where the HUD's hover tooltip sits: above the F1-F5 tier tab strip (BUG-255), and above the
//! call-in bar or the veterancy stars for what is hovered there, away from the command card.

use bevy::prelude::*;

use crate::gui::{COMMAND_DECK_TOP_PX, CommanderModalState, GuiAction, TooltipBox};
use crate::hud_layout::{self, HudLayout};
use crate::hud_scale::FollowsMinimap;

#[cfg(test)]
/// An axis-aligned UI rectangle in px from the screen's bottom-right corner:
/// `right..right + w` leftwards, `bottom..bottom + h` upwards.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CornerRect {
    pub right: f32,
    pub bottom: f32,
    pub w: f32,
    pub h: f32,
}

#[cfg(test)]
impl CornerRect {
    pub fn overlaps(&self, o: &CornerRect) -> bool {
        self.right < o.right + o.w
            && o.right < self.right + self.w
            && self.bottom < o.bottom + o.h
            && o.bottom < self.bottom + self.h
    }
}

/// Gap (px) between the top of the tier tab strip and the tooltip's bottom edge.
pub const COMMAND_TOOLTIP_GAP_PX: f32 = 8.0;

/// Height (px above the screen bottom) of the top edge of the command card's F1-F5 tier
/// tab strip, which overhangs the card frame (retail `_productionBuildings` at y 0, the
/// frame at y 37).
pub fn tier_tab_strip_top_px() -> f32 {
    use crate::gui::retail_card_gfx as g;
    crate::gui::FIXED_CARD_H + (g::FRAME_Y - g::TABS_Y) * crate::gui::FIXED_CARD_SCALE
}

/// BUG-255: the `bottom` (px) of the floating command tooltip: clear above the tier tab
/// strip, so hovering T1 never hides T2-T4 (the old fixed 194 px laid the tooltip over the
/// tabs and the top grid row).
pub fn command_tooltip_bottom_px() -> f32 {
    tier_tab_strip_top_px() + COMMAND_TOOLTIP_GAP_PX
}

/// The tooltip's width and its distance from the screen's right edge over the command card.
pub const COMMAND_TOOLTIP_W: f32 = 410.0;
pub const COMMAND_TOOLTIP_RIGHT: f32 = 12.0;
/// Over every plain piece of the HUD, the selected unit's card included.
pub const COMMAND_TOOLTIP_Z: i32 = 40;

/// Width (px) of the CP dial at the call-in bar's left end, the gap after it, and the pitch
/// of the commander portraits and call-in tiles.
pub const CP_DIAL_PX: f32 = 52.0;
pub const CALL_IN_BAR_GAP_PX: f32 = 5.0;
pub const CALL_IN_PITCH_PX: f32 = 54.0;

/// Where on the call-in bar (px from its left end) `action`'s button begins; `None` for the
/// buttons elsewhere.
fn call_in_bar_x(action: GuiAction) -> Option<f32> {
    let slot = match action {
        GuiAction::HoverCommandPoints => return Some(0.0),
        GuiAction::PickRetailCommander(slot) => f32::from(slot),
        GuiAction::CommanderSlot(slot) => slot as f32,
        _ => return None,
    };
    Some(CP_DIAL_PX + CALL_IN_BAR_GAP_PX + slot * CALL_IN_PITCH_PX)
}

/// The tooltip's `left` and `bottom` (px) for a button `x` px along a call-in bar that starts
/// at `bar_left`: over the button, but never past the screen's edges.
pub fn call_in_tooltip_place(bar_left: f32, x: f32, canvas_width: f32) -> (f32, f32) {
    let most = canvas_width - COMMAND_TOOLTIP_W - COMMAND_TOOLTIP_RIGHT;
    let left = (bar_left + x).min(most).max(COMMAND_TOOLTIP_RIGHT);
    (left, COMMAND_DECK_TOP_PX + COMMAND_TOOLTIP_GAP_PX)
}

/// The tooltip's `left` and `bottom` (px) right above `target`, never past the screen's edges.
fn tooltip_above(target: Rect, canvas: Vec2) -> (f32, f32) {
    let most = (canvas.x - COMMAND_TOOLTIP_W - COMMAND_TOOLTIP_RIGHT).max(COMMAND_TOOLTIP_RIGHT);
    let left = (target.center().x - COMMAND_TOOLTIP_W * 0.5).clamp(COMMAND_TOOLTIP_RIGHT, most);
    (left, canvas.y - target.min.y + COMMAND_TOOLTIP_GAP_PX)
}

/// Put the hover tooltip over what is hovered: the veterancy stars, the call-in bar, or else
/// the command card.
#[allow(clippy::type_complexity, clippy::too_many_arguments)]
pub(crate) fn place_hover_tooltip(
    modal: Res<CommanderModalState>,
    options: Option<Res<crate::lobby::GameOptions>>,
    windows: Query<&Window, With<bevy::window::PrimaryWindow>>,
    ui_scale: Option<Res<UiScale>>,
    deck: Query<(&Node, &FollowsMinimap), Without<TooltipBox>>,
    tiles: Query<(&GuiAction, &ComputedNode, &GlobalTransform)>,
    mut tooltip: Query<&mut Node, With<TooltipBox>>,
) {
    let canvas = match (windows.get_single(), ui_scale) {
        (Ok(window), Some(scale)) => window.size() / scale.0.max(0.01),
        _ => Vec2::INFINITY,
    };
    let stars = modal.hovered_action.filter(|a| *a == GuiAction::HoverVetStars && canvas.is_finite());
    let stars = stars.and_then(|_| tiles.iter().find(|(action, ..)| **action == GuiAction::HoverVetStars));
    let bar_left = deck.iter().find_map(|(node, follows)| match (follows, node.left) {
        (FollowsMinimap::StartsAt, Val::Px(left)) => Some(left),
        _ => None,
    });
    let over_bar = modal.hovered_action.and_then(call_in_bar_x).zip(bar_left);
    let compact = options.is_some_and(|o| o.hud_layout == HudLayout::Compact);
    let (left, right, bottom) = if let Some((_, node, at)) = stars {
        let px = node.inverse_scale_factor();
        let stars = Rect::from_center_size(at.translation().truncate() * px, node.size() * px);
        let (left, bottom) = tooltip_above(stars, canvas);
        (Val::Px(left), Val::Auto, bottom)
    } else if compact {
        // Left of the call-ins and over the console: clear of whichever is hovered.
        (Val::Auto, Val::Px(hud_layout::CALL_INS_W + hud_layout::GAP), hud_layout::CONSOLE_TOP_PX + COMMAND_TOOLTIP_GAP_PX)
    } else if let Some((x, bar_left)) = over_bar {
        let (left, bottom) = call_in_tooltip_place(bar_left, x, canvas.x);
        (Val::Px(left), Val::Auto, bottom)
    } else {
        (Val::Auto, Val::Px(COMMAND_TOOLTIP_RIGHT), command_tooltip_bottom_px())
    };
    for mut node in &mut tooltip {
        if (node.left, node.right, node.bottom) != (left, right, Val::Px(bottom)) {
            (node.left, node.right, node.bottom) = (left, right, Val::Px(bottom));
        }
    }
}

/// The rectangles of the tier tabs (`count` tabs sharing the strip).
#[cfg(test)]
pub fn tier_tab_rects(count: usize) -> Vec<CornerRect> {
    use crate::gui::retail_card_gfx as g;
    let k = crate::gui::FIXED_CARD_SCALE;
    let strip_w = g::TABS_W * k;
    let strip_h = g::TABS_H * k;
    let strip_left_in_card = (g::TABS_X - g::FRAME_X) * k;
    let strip_right = crate::gui::FIXED_CARD_W - strip_left_in_card - strip_w;
    let bottom = tier_tab_strip_top_px() - strip_h;
    let n = count.max(1) as f32;
    let w = strip_w / n;
    (0..count)
        .map(|i| CornerRect { right: strip_right + (count - 1 - i) as f32 * w, bottom, w, h: strip_h })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::attack_stance::{AttackStanceChip, handle_attack_stance_chip};
    use crate::gui::{TooltipBodyText, TooltipTitleText};
    use crate::hud_scale::{HudScale, MinimapSize, sync_minimap_size, ui_scale_for};
    use crate::input::PlayerControlState;
    use crate::lobby::GameOptions;
    use crate::ui_chrome_tests::{overlap, rect_of, spawn_screen, ui_app, with};

    const SCREENS: [(f32, f32); 5] =
        [(1280.0, 720.0), (1920.0, 1080.0), (2560.0, 1440.0), (3440.0, 1440.0), (3840.0, 2160.0)];

    /// The match HUD at `w`x`h` with one squad selected and a long tooltip open.
    fn hud(w: f32, h: f32, scale: HudScale, minimap_size: MinimapSize) -> App {
        let mut app = ui_app(w, h);
        app.insert_resource(UiScale(ui_scale_for(Vec2::new(w, h), scale, true)))
            .insert_resource(GameOptions { hud_scale: scale, minimap_size, ..Default::default() })
            .init_resource::<PlayerControlState>()
            .init_resource::<CommanderModalState>()
            .add_event::<crate::audio::GameSfx>();
        let mut world = crate::attack_stance::tests::world();
        let squad = world.spawn_squad(0, poz2_sim::SquadRole::LineInfantry).expect("a section");
        // The longest caption.
        world.apply_commands(0, &[poz2_sim::SimCommand::SetAttackStance { stance: poz2_sim::AttackStance::SmartCloseIn }]);
        app.insert_resource(crate::gui::m31_lane_c_hud_tests::sim_resource(world));
        app.world_mut().resource_mut::<PlayerControlState>().selected.insert(squad);
        app.add_systems(Update, (sync_minimap_size, place_hover_tooltip, handle_attack_stance_chip).chain());
        spawn_screen(&mut app, |commands, icons| {
            crate::gui::spawn_coh2_bottom_and_commander_hud(commands, icons, poz2_sim::Faction::British);
        });
        let tip = with::<TooltipBox>(&mut app)[0];
        app.world_mut().get_mut::<Node>(tip).unwrap().display = Display::Flex;
        app.world_mut().entity_mut(tip).insert(Visibility::Visible);
        let title = with::<TooltipTitleText>(&mut app)[0];
        app.world_mut().get_mut::<Text>(title).unwrap().0 = "P-47 Thunderbolt Rocket Strafe".into();
        let body = with::<TooltipBodyText>(&mut app)[0];
        app.world_mut().get_mut::<Text>(body).unwrap().0 = "A line of the tooltip's body.\n".repeat(9);
        app
    }

    /// The same HUD with other options: a new one takes a second to set up.
    fn reset(app: &mut App, (w, h): (f32, f32), hud_scale: HudScale, minimap_size: MinimapSize) {
        app.insert_resource(UiScale(ui_scale_for(Vec2::new(w, h), hud_scale, true)))
            .insert_resource(GameOptions { hud_scale, minimap_size, ..Default::default() });
    }

    fn hover(app: &mut App, action: Option<GuiAction>) -> Rect {
        app.world_mut().resource_mut::<CommanderModalState>().hovered_action = action;
        for _ in 0..3 {
            app.update();
        }
        let tip = with::<TooltipBox>(app)[0];
        rect_of(app.world(), tip).expect("the tooltip shows")
    }

    #[test]
    fn a_call_ins_tooltip_opens_over_the_call_in_bar() {
        for (w, h) in SCREENS {
            let mut app = hud(w, h, HudScale::Auto, MinimapSize::ExtraLarge);
            for size in MinimapSize::ALL {
                reset(&mut app, (w, h), HudScale::Auto, size);
                let screen = Vec2::new(w, h) / app.world().resource::<UiScale>().0;
                let right = hover(&mut app, None);
                assert!(right.min.x > screen.x * 0.5, "{w}x{h}: the command card's: {right:?}");
                // The five call-ins show once a commander is picked.
                let row = with::<crate::gui::CommanderAbilitiesRow>(&mut app)[0];
                app.world_mut().get_mut::<Node>(row).unwrap().display = Display::Flex;
                let picker = with::<crate::gui::CommanderPickerRow>(&mut app)[0];
                app.world_mut().get_mut::<Node>(picker).unwrap().display = Display::None;
                for slot in 0..5 {
                    let action = GuiAction::CommanderSlot(slot);
                    let tip = hover(&mut app, Some(action));
                    let at = format!("{w}x{h} {size:?} slot {slot}: {tip:?}");
                    let button = with::<GuiAction>(&mut app)
                        .into_iter()
                        .find(|e| app.world().get::<GuiAction>(*e) == Some(&action))
                        .and_then(|e| rect_of(app.world(), e))
                        .expect("the call-in shows");
                    assert!((tip.min.x - button.min.x).abs() < 2.0, "{at} is not over {button:?}");
                    assert!(tip.max.y <= button.min.y && tip.max.y > button.min.y - 20.0, "{at}: {button:?}");
                    assert!(tip.min.x < screen.x * 0.5 && tip.max.x < right.max.x, "{at}: on the right");
                    assert!(tip.min.x >= 0.0 && tip.min.y >= 0.0 && tip.max.x <= screen.x, "{at}: off the screen");
                }
                // And back over the command card for its own tiles.
                assert_eq!(hover(&mut app, Some(GuiAction::HoverKillCount)), right);
                // The veterancy stars are on the unit's card, and so is what they say.
                let tip = hover(&mut app, Some(GuiAction::HoverVetStars));
                let stars = with::<GuiAction>(&mut app)
                    .into_iter()
                    .find(|e| app.world().get::<GuiAction>(*e) == Some(&GuiAction::HoverVetStars))
                    .and_then(|e| rect_of(app.world(), e))
                    .expect("the stars show");
                let at = format!("{w}x{h} {size:?}: {tip:?} for the stars at {stars:?}");
                assert!(tip.max.y <= stars.min.y && tip.max.y > stars.min.y - 20.0, "{at}");
                assert!(tip.min.x < stars.center().x && tip.max.x > stars.center().x, "{at}");
                assert!(tip.min.x >= 0.0 && tip.min.y >= 0.0 && tip.max.x <= screen.x, "{at}: off the screen");
            }
        }
        // However far right the bar is, the tooltip stays on the screen.
        assert_eq!(call_in_tooltip_place(900.0, 273.0, 1200.0).0, 1200.0 - COMMAND_TOOLTIP_W - COMMAND_TOOLTIP_RIGHT);
    }

    #[test]
    fn the_stance_chip_is_on_the_units_card_and_never_under_the_command_tooltip() {
        for (w, h) in SCREENS {
            let mut app = hud(w, h, HudScale::Auto, MinimapSize::ExtraLarge);
            for scale in HudScale::ALL {
                for size in MinimapSize::ALL {
                    reset(&mut app, (w, h), scale, size);
                    let tip = hover(&mut app, None);
                    let at = format!("{w}x{h} {} {size:?}", scale.label());
                    let chip = with::<AttackStanceChip>(&mut app)[0];
                    let rect = rect_of(app.world(), chip).expect("the chip shows");
                    assert!(!overlap(rect, tip), "{at}: {rect:?} under {tip:?}");
                    // Inside the bar, left of the command card, on the name's line.
                    let screen = Vec2::new(w, h) / app.world().resource::<UiScale>().0;
                    let card_left = screen.x - crate::gui::FIXED_CARD_W;
                    assert!(rect.max.x <= card_left && rect.max.y <= screen.y, "{at}: {rect:?} over the card at {card_left}");
                    let name = with::<crate::gui::SelectedUnitTitleText>(&mut app)[0];
                    let name = rect_of(app.world(), name).expect("the unit's name");
                    assert!(!overlap(rect, name) && rect.min.y < name.max.y && rect.max.y > name.min.y, "{at}: {rect:?} {name:?}");
                }
            }
        }
        // Should they ever meet, the tooltip is the one on top.
        let mut app = hud(1920.0, 1080.0, HudScale::Auto, MinimapSize::ExtraLarge);
        let z = |app: &App, e: Entity| app.world().get::<ZIndex>(e).map_or(0, |z| z.0);
        let tip = with::<TooltipBox>(&mut app)[0];
        let mut chip = Some(with::<AttackStanceChip>(&mut app)[0]);
        while let Some(e) = chip {
            assert!(z(&app, tip) > z(&app, e));
            chip = app.world().get::<Parent>(e).map(|p| p.get());
        }
    }

    #[test]
    fn bug255_tooltip_clears_every_tier_tab_and_the_card() {
        let bottom = command_tooltip_bottom_px();
        let tip = CornerRect { right: 12.0, bottom, w: 410.0, h: 240.0 };
        for n in [5usize, 6] {
            for (i, tab) in tier_tab_rects(n).iter().enumerate() {
                assert!(!tip.overlaps(tab), "tooltip covers tab {i} of {n}: {tip:?} vs {tab:?}");
            }
        }
        let card = CornerRect { right: 0.0, bottom: 0.0, w: crate::gui::FIXED_CARD_W, h: crate::gui::FIXED_CARD_H };
        assert!(!tip.overlaps(&card), "tooltip covers the command grid");
        // The old fixed anchor did cover the tabs (the bug).
        let old = CornerRect { right: 12.0, bottom: 194.0, w: 410.0, h: 240.0 };
        assert!(tier_tab_rects(6).iter().any(|t| old.overlaps(t)));
        // The tabs themselves sit side by side without gaps or overlap.
        let tabs = tier_tab_rects(6);
        for w in tabs.windows(2) {
            assert!(!w[0].overlaps(&w[1]));
        }
    }
}
