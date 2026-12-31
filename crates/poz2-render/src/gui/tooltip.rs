//! What a tooltip says, in the order it is looked for: the price beside the icons of its
//! resources, what the thing does, its numbers in two aligned columns, what stands in the way of
//! it, and last how it is used. The texts themselves come from the many builders of
//! [`super::build_better_info_tooltip`], one plain line after another; here they are told apart.

use bevy::prelude::*;

use super::{FUEL_TEXT, HUD_GOLD, HUD_GOLD_BRIGHT, MUNITIONS_TEXT, TooltipBodyText, UiIconBank};
use crate::lobby::online::{BAD, GOOD};
use crate::lobby::{MUTED, PAPER};
use crate::ui_theme::Face;

/// The words of the open tooltip, on the node that its lines are laid out in.
#[derive(Component, Debug, Clone, Default, PartialEq, Eq)]
pub struct TooltipWords(pub String);

/// What a figure of the price line is paid in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Price {
    Manpower,
    Munitions,
    Fuel,
    Population,
    CommandPoints,
    /// How long it takes, or how long until it can be used again.
    Time,
    /// `Free`, `Call-in`.
    Plain,
}

impl Price {
    fn icon(self) -> Option<&'static str> {
        match self {
            Self::Manpower => Some("ResourceDisplay_Resource_Manpower_56x56"),
            Self::Munitions => Some("ResourceDisplay_Resource_Munitions_56x56"),
            Self::Fuel => Some("ResourceDisplay_Resource_Fuel_56x56"),
            Self::Population => Some("ResourceDisplay_Resource_Popcap_56x56"),
            Self::CommandPoints | Self::Time | Self::Plain => None,
        }
    }

    fn color(self) -> Color {
        match self {
            Self::Manpower => HUD_GOLD,
            Self::Munitions => MUNITIONS_TEXT,
            Self::Fuel => FUEL_TEXT,
            Self::CommandPoints => HUD_GOLD_BRIGHT,
            Self::Population | Self::Plain => PAPER,
            Self::Time => MUTED,
        }
    }
}

/// Whether a line about the state of things is good news.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum News {
    Good,
    Bad,
}

/// A tooltip's lines, told apart.
#[derive(Debug, Clone, Default, PartialEq)]
struct Lines {
    price: Vec<(Price, String)>,
    words: Vec<String>,
    stats: Vec<(String, String)>,
    /// A rank of veterancy and what it brings.
    ranks: Vec<(String, String)>,
    state: Vec<(News, String)>,
    /// What to click.
    hints: Vec<String>,
}

const HINTS: [&str; 5] = ["Click", "Right-click", "Drag", "Hold", "Aiming"];
const OBSTACLES: [&str; 8] =
    ["Requires", "Unavailable", "Not enough", "Needs", "Locked", "Another HQ research", "Finish the", "Out of"];
const GOOD_NEWS: [&str; 7] = ["Ready", "Researched", "Installed", "Unlocked", "Fortified", "On.", "Healing now"];

impl Lines {
    fn read(body: &str) -> Self {
        let mut out = Self::default();
        for (at, line) in body.lines().map(str::trim).filter(|line| !line.is_empty()).enumerate() {
            let price = line.strip_prefix("Cost: ").or((at == 0).then_some(line)).and_then(price_line);
            let starts = |with: &[&str]| with.iter().any(|w| line.starts_with(w));
            if let Some((price, stats)) = price {
                out.price.extend(price);
                out.stats.extend(stats);
            } else if let Some((ranks, stats)) = stat_line(line) {
                out.ranks.extend(ranks);
                out.stats.extend(stats);
            } else if let Some((key, value)) = key_and_figure(line) {
                out.stats.push((key.into(), value.into()));
            } else if starts(&HINTS) {
                out.hints.push(line.into());
            } else if starts(&OBSTACLES) || line.ends_with("not built.") {
                out.state.push((News::Bad, line.into()));
            } else if starts(&GOOD_NEWS) {
                out.state.push((News::Good, line.into()));
            } else {
                out.words.push(line.into());
            }
        }
        out
    }
}

type Figures = Vec<(String, String)>;

/// `240 MP / 15 Fuel / 7 Pop / 30s`, `2 CP  |  60 Mun  |  CD 45s`, `120/30F`: what is paid, and
/// what else such a line says. `None` for a line with anything but figures in it.
fn price_line(line: &str) -> Option<(Vec<(Price, String)>, Figures)> {
    let (mut price, mut stats) = (Vec::new(), Vec::new());
    for part in line.split("  |  ").flat_map(|part| part.split(" / ")).flat_map(|part| part.split(", ")).map(str::trim) {
        if matches!(part, "Free" | "Call-in") || part.starts_with("Passive") {
            price.push((Price::Plain, part.to_string()));
        } else if let Some(range) = part.strip_prefix("Range ").filter(|r| r.starts_with(|c: char| c.is_ascii_digit())) {
            stats.push(("Range".to_string(), range.to_string()));
        } else if let Some(time) = ["CD ", "Cooldown ", "Recharge "].iter().find_map(|word| part.strip_prefix(word)) {
            let (Price::Time, secs) = amount(time, false)? else { return None };
            price.push((Price::Time, format!("Recharge {secs}")));
        } else {
            // A bare figure is manpower, and fuel after that.
            for (at, figure) in part.split('/').enumerate() {
                price.push(amount(figure, at > 0)?);
            }
        }
    }
    (!price.is_empty()).then_some((price, stats))
}

/// `240 MP`, `25M`, `30s`.
fn amount(text: &str, after_manpower: bool) -> Option<(Price, String)> {
    let end = text.find(|c: char| !c.is_ascii_digit() && c != '.').unwrap_or(text.len());
    let (figure, unit) = text.split_at(end);
    if figure.is_empty() {
        return None;
    }
    let price = match unit.trim() {
        "" if after_manpower => Price::Fuel,
        "" | "MP" | "Manpower" => Price::Manpower,
        "M" | "MU" | "Mun" | "Munitions" => Price::Munitions,
        "F" | "Fuel" => Price::Fuel,
        "Pop" => Price::Population,
        "CP" => return Some((Price::CommandPoints, format!("{figure} CP"))),
        "s" => return Some((Price::Time, format!("{figure}s"))),
        _ => return None,
    };
    Some((price, figure.to_string()))
}

/// `HP 80x6  |  Arm 1;1`, `DPS per weapon 9.1/6.0/2.2 (near/mid/far)` and the lines of the ranks.
fn stat_line(line: &str) -> Option<(Figures, Figures)> {
    if let Some(dps) = line.strip_prefix("DPS per weapon ").and_then(|l| l.strip_suffix(" (near/mid/far)")) {
        return Some((Vec::new(), vec![("DPS per weapon, near / mid / far".into(), dps.replace('/', " / "))]));
    }
    let is_rank = |part: &str| part.starts_with(['★', '☆']) || (part.starts_with("Vet ") && part.contains("XP): "));
    if !line.contains("  |  ") && !is_rank(line) {
        return None;
    }
    let (mut ranks, mut stats) = (Vec::new(), Vec::new());
    for part in line.split('|').map(str::trim) {
        if is_rank(part) {
            let (head, what) = part.split_once(": ")?;
            ranks.push((head.replace("xp)", " XP)").replace("★", "★ ").replace("☆", "☆ ").replace("(", " (").replace("  ", " "), what.to_string()));
        } else {
            let (key, value) = part.split_once(' ')?;
            if !value.starts_with(|c: char| c.is_ascii_digit()) {
                return None;
            }
            stats.push((stat_name(key).to_string(), value.replace([';', '/'], " / ")));
        }
    }
    Some((ranks, stats))
}

fn stat_name(short: &str) -> &str {
    match short {
        "HP" => "Health",
        "Arm" => "Armor, front / rear",
        "Spd" => "Speed",
        "Rng" => "Range",
        "Dmg" => "Damage",
        "Pen" => "Penetration",
        "Mov" => "Accuracy moving",
        "Rel" => "Reload",
        other => other,
    }
}

/// `Vehicle damage: 160`, `Recharge: 30s`.
fn key_and_figure(line: &str) -> Option<(&str, &str)> {
    let (key, value) = line.split_once(": ")?;
    let figure = value.starts_with(|c: char| c.is_ascii_digit()) && value.len() <= 12 && !value.ends_with('.');
    (figure && key.len() <= 28).then_some((key, value))
}

fn text(size: f32, color: Color, words: impl Into<String>) -> impl Bundle {
    (Text::new(words), TextFont { font_size: FontSize::Px(size), ..default() }, TextColor(color), Pickable::IGNORE)
}

/// The lines of `body` under the title of the tooltip.
pub(super) fn spawn_tooltip_lines(parent: &mut ChildSpawnerCommands<'_>, icons: Option<&UiIconBank>, body: &str) {
    let lines = Lines::read(body);
    let row = |column_gap: f32| Node {
        flex_wrap: FlexWrap::Wrap,
        align_items: AlignItems::Center,
        column_gap: Val::Px(column_gap),
        row_gap: Val::Px(2.0),
        ..default()
    };
    if !lines.price.is_empty() {
        parent.spawn((row(14.0), Pickable::IGNORE)).with_children(|line| {
            for (price, figure) in &lines.price {
                line.spawn((row(4.0), Pickable::IGNORE)).with_children(|part| {
                    if let Some(icon) = price.icon().and_then(|name| icons?.get(name)) {
                        let node = Node { width: Val::Px(20.0), height: Val::Px(20.0), flex_shrink: 0.0, ..default() };
                        part.spawn((ImageNode::new(icon), node, Pickable::IGNORE));
                    }
                    part.spawn((text(16.0, price.color(), figure.clone()), Face::Strong));
                });
            }
        });
    }
    let words = Node { display: if lines.words.is_empty() { Display::None } else { Display::Flex }, ..default() };
    parent.spawn((text(14.0, PAPER, lines.words.join("\n")), TooltipBodyText, words));
    if !lines.stats.is_empty() {
        parent.spawn((row(20.0), Pickable::IGNORE)).with_children(|table| {
            for (key, value) in &lines.stats {
                // Two columns, and a line of its own for what is too long for one.
                let wide = key.len() + value.len() > 30;
                let cell = Node {
                    width: Val::Px(if wide { STATS_W } else { (STATS_W - 20.0) * 0.5 }),
                    justify_content: JustifyContent::SpaceBetween,
                    ..default()
                };
                table.spawn((cell, Pickable::IGNORE)).with_children(|cell| {
                    cell.spawn((text(14.0, MUTED, key.clone()), Face::Strong, TextLayout::no_wrap()));
                    cell.spawn((text(14.0, PAPER, value.clone()), Face::Strong, TextLayout::no_wrap()));
                });
            }
        });
    }
    if !lines.ranks.is_empty() {
        let table = Node { flex_direction: FlexDirection::Column, row_gap: Val::Px(2.0), ..default() };
        parent.spawn((table, Pickable::IGNORE)).with_children(|table| {
            for (rank, what) in &lines.ranks {
                table.spawn((Node { column_gap: Val::Px(8.0), ..default() }, Pickable::IGNORE)).with_children(|line| {
                    let head = Node { width: Val::Px(104.0), flex_shrink: 0.0, ..default() };
                    line.spawn((text(14.0, HUD_GOLD, rank.clone()), Face::Strong, head));
                    line.spawn((text(14.0, PAPER, what.clone()), Face::Strong, Node { width: Val::Px(STATS_W - 104.0 - 8.0), ..default() }));
                });
            }
        });
    }
    if !lines.state.is_empty() {
        let stack = Node { flex_direction: FlexDirection::Column, row_gap: Val::Px(2.0), ..default() };
        parent.spawn((stack, Pickable::IGNORE)).with_children(|stack| {
            for (news, line) in &lines.state {
                stack.spawn(text(14.0, if *news == News::Bad { BAD } else { GOOD }, line.clone()));
            }
        });
    }
    if !lines.hints.is_empty() {
        parent.spawn(text(13.0, MUTED, lines.hints.join("\n")));
    }
}

/// The room between the edges of the tooltip, its padding and border off.
const STATS_W: f32 = crate::command_tooltip::COMMAND_TOOLTIP_W - 2.0 * (super::TOOLTIP_PADDING_PX + 1.0);

/// Lay the lines out anew when the words change, and only then.
pub fn lay_out_tooltip(
    mut commands: Commands,
    icons: Option<Res<UiIconBank>>,
    boxes: Query<(Entity, Ref<TooltipWords>), Changed<TooltipWords>>,
) {
    for (lines, words) in &boxes {
        if words.is_added() && words.0.is_empty() {
            continue;
        }
        commands
            .entity(lines)
            .despawn_related::<Children>()
            .with_children(|parent| spawn_tooltip_lines(parent, icons.as_deref(), &words.0));
    }
}

#[cfg(test)]
#[path = "tooltip_tests.rs"]
mod tests;
