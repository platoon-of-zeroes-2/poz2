//! What the pages of the encyclopedia are put together from: lines, rows with a bar, prices in
//! the game's own resource icons, and the curve of a weapon's fire. Nothing here has a box round
//! it; [`crate::ui_theme`] gives everything its colour.

use bevy::prelude::*;
use bevy::text::LineBreak;
use bevy::ui::FocusPolicy;
use bevy::ui::widget::NodeImageMode;

use crate::accessibility::Health;
use crate::gui::UiIconBank;
use crate::lobby::widgets::{row, text};
use crate::lobby::{BRASS, BRASS_DIM, GO_EDGE, PAPER, ROW_BG, STEEL_EDGE};
use crate::lobby::online::OFF_BG;
use crate::ui_button::Button;
use crate::ui_theme::{Face, Ink, Skin, ThemedButton};

use super::{Look, column};

pub(super) const LIT: Look = Look(BRASS_DIM, GO_EDGE);
pub(super) const PLAIN: Look = Look(ROW_BG, BRASS);
pub(super) const QUIET: Look = Look(ROW_BG, STEEL_EDGE);
/// A choice that cannot be made now.
pub(super) const BARRED: Look = Look(OFF_BG, STEEL_EDGE);

pub(super) fn good() -> Color {
    Health::Good.color(Color::srgb(0.52, 0.86, 0.46))
}

pub(super) fn poor() -> Color {
    Health::Critical.color(Color::srgb(0.96, 0.48, 0.40))
}

/// The title of a part of a page.
pub(super) fn heading(p: &mut ChildSpawnerCommands, label: &str) {
    p.spawn(Node { padding: UiRect::top(Val::Px(14.0)), flex_shrink: 0.0, ..default() })
        .with_children(|line| text(line, label, 21.0, GO_EDGE, None, ()));
}

/// The title of a group within one.
pub(super) fn subheading(p: &mut ChildSpawnerCommands, label: &str) {
    text(p, label, 14.0, crate::lobby::MUTED, None, Face::Strong);
}

/// Lines that wrap within the width their row leaves them.
pub(super) fn wrapping() -> Node {
    Node { flex_grow: 1.0, flex_basis: Val::Px(0.0), ..column(2.0) }
}

/// As many columns beside each other as their widths allow.
pub(super) fn grid() -> Node {
    Node {
        width: Val::Percent(100.0),
        flex_direction: FlexDirection::Row,
        flex_wrap: FlexWrap::Wrap,
        column_gap: Val::Px(8.0),
        row_gap: Val::Px(4.0),
        flex_shrink: 0.0,
        ..default()
    }
}

/// Two halves of a page, from their top.
pub(super) fn halves(gap: f32) -> Node {
    Node { align_items: AlignItems::FlexStart, ..row(gap) }
}

/// `words` in `most` letters, cut after a whole word where there are more.
pub(super) fn clip_words(words: &str, most: usize) -> String {
    let Some((end, _)) = words.char_indices().nth(most) else { return words.into() };
    let head = &words[..end];
    // The cut can fall right behind a word. One that is longer than the room is cut itself.
    let whole = if words[end..].starts_with(' ') { Some(end) } else { head.rfind(' ') };
    let head = whole.map_or(head, |at| &head[..at]);
    format!("{}\u{2026}", head.trim_end_matches(|c: char| !c.is_alphanumeric() && c != ')'))
}

/// One line of text that does not wrap.
pub(super) fn line(p: &mut ChildSpawnerCommands, words: &str, size: f32, color: Color, face: Face) {
    p.spawn((
        Text::new(words),
        TextFont { font_size: FontSize::Px(size), ..default() },
        TextColor(color),
        TextLayout::linebreak(LineBreak::NoWrap),
        Node { flex_shrink: 0.0, ..default() },
        FocusPolicy::Pass,
        Pickable::IGNORE,
        face,
    ));
}

/// [`line`] in a column `width` wide.
pub(super) fn line_in(p: &mut ChildSpawnerCommands, words: &str, size: f32, color: Color, width: f32, face: Face) {
    text(p, words, size, color, Some(width), face);
}

/// A button whose content `fill` draws, left to right.
pub(super) fn press_box(
    p: &mut ChildSpawnerCommands,
    kind: impl Bundle,
    style: ThemedButton,
    look: Look,
    node: Node,
    fill: impl FnOnce(&mut ChildSpawnerCommands),
) {
    p.spawn((
        Button,
        kind,
        style,
        look,
        Node {
            align_items: AlignItems::Center,
            column_gap: Val::Px(10.0),
            flex_shrink: 0.0,
            overflow: Overflow::clip(),
            ..node
        },
        // Whole pixels can leave a caption a hair over the content box.
        crate::ui_layout_fixes::FillsThePadding,
        BackgroundColor(look.0),
        BorderColor::all(look.1),
        FocusPolicy::Block,
    ))
    .with_children(fill);
}

/// The place of a line of a list: its left edge is the brass mark while it is chosen.
pub(super) fn list_line(width: Val, height: f32) -> Node {
    Node {
        width,
        height: Val::Px(height),
        border: UiRect::left(Val::Px(3.0)),
        padding: UiRect::axes(Val::Px(8.0), Val::Px(1.0)),
        ..default()
    }
}

/// One of several choices beside each other, over a bar that is brass while it is chosen.
pub(super) fn tab(p: &mut ChildSpawnerCommands, kind: impl Bundle, on: bool, label: &str, height: f32, size: f32) {
    let node = Node {
        height: Val::Px(height),
        justify_content: JustifyContent::Center,
        border: UiRect::bottom(Val::Px(if height < 30.0 { 2.0 } else { 3.0 })),
        padding: UiRect::horizontal(Val::Px(size * 0.55)),
        ..default()
    };
    press_box(p, kind, ThemedButton::Segment, if on { LIT } else { PLAIN }, node, |b| line(b, label, size, PAPER, Face::Display));
}

/// Letters that lead somewhere.
pub(super) fn link(p: &mut ChildSpawnerCommands, kind: impl Bundle, label: &str, height: f32, size: f32) {
    let node = Node { height: Val::Px(height), justify_content: JustifyContent::Center, padding: UiRect::horizontal(Val::Px(6.0)), ..default() };
    press_box(p, kind, ThemedButton::Link, PLAIN, node, |b| line(b, label, size, PAPER, Face::Display));
}

/// A bar `share` full in the width its row leaves it. `mark` goes on the full part.
pub(super) fn bar(p: &mut ChildSpawnerCommands, share: f32, ink: Ink, node: Node, mark: impl Bundle) {
    p.spawn((Skin::Track, node, BackgroundColor(Color::NONE))).with_children(|track| {
        let full = Node { width: Val::Percent(share.clamp(0.0, 1.0) * 100.0), height: Val::Percent(100.0), ..default() };
        track.spawn((Skin::Bar(ink), full, BackgroundColor(Color::NONE), mark));
    });
}

/// How high the bars are.
pub(super) const BAR_H: f32 = 6.0;

/// A picture from the game, `None` where it is not installed.
pub(super) fn picture(p: &mut ChildSpawnerCommands, icons: Option<&UiIconBank>, name: &str, width: f32, height: f32) -> Option<()> {
    let image = icons.filter(|_| !name.is_empty())?.get(name)?;
    p.spawn((
        ImageNode::new(image),
        Node { width: Val::Px(width), height: Val::Px(height), flex_shrink: 0.0, ..default() },
        Pickable::IGNORE,
    ));
    Some(())
}

/// The game's pictures of manpower, munitions and fuel, and what stands for them without it.
const RESOURCES: [(&str, &str); 3] = [
    ("ResourceDisplay_Resource_Manpower_56x56", "MP"),
    ("ResourceDisplay_Resource_Munitions_56x56", "MU"),
    ("ResourceDisplay_Resource_Fuel_56x56", "FU"),
];
const POPCAP: (&str, &str) = ("ResourceDisplay_Resource_Popcap_56x56", "POP");

/// `amount` behind the picture of what it is an amount of.
fn amount(p: &mut ChildSpawnerCommands, icons: Option<&UiIconBank>, (icon, unit): (&str, &str), amount: &str, size: f32, color: Color) {
    let node = Node { align_items: AlignItems::Center, column_gap: Val::Px(size * 0.2), flex_shrink: 0.0, ..default() };
    p.spawn((node, FocusPolicy::Pass, Pickable::IGNORE)).with_children(|pair| {
        let px = (size * 1.35).round();
        match picture(pair, icons, icon, px, px) {
            Some(()) => line(pair, amount, size, color, Face::Strong),
            None => line(pair, &format!("{amount} {unit}"), size, color, Face::Strong),
        }
    });
}

/// What something costs, in the game's own pictures.
pub(super) fn price(p: &mut ChildSpawnerCommands, icons: Option<&UiIconBank>, cost: [f32; 3], size: f32, color: Color) {
    let node = Node { align_items: AlignItems::Center, column_gap: Val::Px(size * 0.7), flex_shrink: 0.0, ..default() };
    p.spawn((node, FocusPolicy::Pass, Pickable::IGNORE)).with_children(|r| {
        for (cost, kind) in cost.into_iter().zip(RESOURCES).filter(|(cost, _)| *cost > 0.0) {
            amount(r, icons, kind, &format!("{cost:.0}"), size, color);
        }
        if cost.iter().all(|cost| *cost <= 0.0) {
            line(r, "Free", size, color, Face::Strong);
        }
    });
}

pub(super) fn population(p: &mut ChildSpawnerCommands, icons: Option<&UiIconBank>, popcap: u32, size: f32) {
    amount(p, icons, POPCAP, &popcap.to_string(), size, PAPER);
}

/// A figure. An amount of a resource, `30 MP / man`, wears the game's picture of it.
pub(super) fn worth(p: &mut ChildSpawnerCommands, icons: Option<&UiIconBank>, words: &str, size: f32, color: Color) {
    let mut parts = words.splitn(3, ' ');
    let (number, unit, rest) = (parts.next().unwrap_or(""), parts.next().unwrap_or(""), parts.next());
    let known = RESOURCES.into_iter().find(|(icon, its)| *its == unit && icons.is_some_and(|bank| bank.get(icon).is_some()));
    match known {
        Some(kind) => amount(p, icons, kind, &rest.map_or_else(|| number.to_string(), |rest| format!("{number} {rest}")), size, color),
        None => text(p, words, size, color, None, Face::Strong),
    }
}

/// The three amounts of a line `unit_card::cost_line` wrote; `None` for any other words.
pub(super) fn priced(words: &str) -> Option<[f32; 3]> {
    let mut cost = [0.0; 3];
    let parts: Vec<&str> = words.split_whitespace().collect();
    if parts.is_empty() || !parts.len().is_multiple_of(2) {
        return None;
    }
    for pair in parts.chunks(2) {
        let at = RESOURCES.iter().position(|(_, unit)| *unit == pair[1])?;
        cost[at] = pair[0].parse().ok()?;
    }
    Some(cost)
}

/// Pixels of the picture of a curve: twice what it is drawn with on a plain screen.
const CURVE_PX: (u32, u32) = (1024, 280);

/// `values` as one line from left to right with a little light under it. `most` touches the top.
/// It is white: [`Ink`] gives it its colour.
pub(super) fn curve_picture(values: &[f32], most: f32) -> Image {
    let (w, h) = CURVE_PX;
    const HALF: f32 = 2.6;
    let at = |x: f32| {
        let place = x / (w - 1) as f32 * values.len().saturating_sub(1) as f32;
        let (i, t) = (place as usize, place.fract());
        let of = |i: usize| values.get(i).or(values.last()).copied().unwrap_or_default();
        let share = (of(i) + (of(i + 1) - of(i)) * t) / most.max(f32::EPSILON);
        HALF + 1.0 + (1.0 - share.clamp(0.0, 1.0)) * (h as f32 - 2.0 * HALF - 2.0)
    };
    let mut rgba = vec![255u8; (w * h * 4) as usize];
    for x in 0..w {
        let y = at(x as f32);
        let slope = (at((x + 1).min(w - 1) as f32) - at(x.saturating_sub(1) as f32)) / 2.0;
        // The line is as thick across a steep part as along a flat one.
        let half = HALF * (1.0 + slope * slope).sqrt().min(40.0);
        for row in 0..h {
            let gap = row as f32 + 0.5 - y;
            let on = (half - gap.abs() + 0.5).clamp(0.0, 1.0);
            let under = if gap > 0.0 { 0.10 } else { 0.0 };
            rgba[((row * w + x) * 4 + 3) as usize] = (on.max(under) * 255.0) as u8;
        }
    }
    // No smaller copies: they are most of the work, and the page is drawn anew at every step.
    crate::ui_chrome::ui_texture(w, h, rgba, false)
}

/// A curve over all of its parent.
pub(super) fn curve(p: &mut ChildSpawnerCommands, image: Handle<Image>, ink: Ink) {
    let node = Node {
        position_type: PositionType::Absolute,
        left: Val::Px(0.0),
        top: Val::Px(0.0),
        width: Val::Percent(100.0),
        height: Val::Percent(100.0),
        ..default()
    };
    let picture = ImageNode { image, image_mode: NodeImageMode::Stretch, color: Color::NONE, ..default() };
    p.spawn((ink, picture, node, FocusPolicy::Pass, Pickable::IGNORE));
}
