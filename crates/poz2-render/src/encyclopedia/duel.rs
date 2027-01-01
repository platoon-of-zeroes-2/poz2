//! The duel of the comparison (issue #69): the two units as they are fitted out fight it out in
//! the real simulation ([`poz2_sim::duel_sim`]), and how often each of them won is drawn.
//!
//! A fight is a few seconds of a match, twenty of them are over in the blink of an eye, and they
//! are fought on a thread of their own all the same: the window goes on. A result belongs to the two
//! units, what they were set to and the range. Once any of these is another one the result is out of
//! date: it is greyed, and comes back when the change is undone. A fight that is no longer wanted is
//! given up.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;

use bevy::prelude::*;
use poz2_sim::duel_sim::{DEFAULT_SEEDS, DuelError, DuelRange, DuelReport, DuelSetup, simulate_until};
use poz2_sim::stats::ArmyStatsDb;

use crate::SimResource;
use crate::lobby::widgets::{button, row, text};
use crate::lobby::{GO, GO_EDGE, MUTED, PAPER};
use crate::ui_theme::{Face, Ink, Skin, ThemedButton};

use super::catalog::EntryId;
use super::dossier::Pane;
use super::loadout::{Fielded, Loadout};
use super::page::Page;
use super::pieces::{clip_words, line, tab, wrapping};
use super::{BookButton, BookStats, CardButton, Encyclopedia, Look, Shelf, column, number};

/// A click on the duel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DuelPress {
    /// One of [`DuelRange::PRESETS`].
    Range(u8),
    Run,
}

/// What a fight is between: two units as they are fitted out, and the range.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Bout {
    sides: [(EntryId, Loadout); 2],
    range: u8,
}

/// Where the fight stands.
#[derive(Debug, Clone, Default, PartialEq)]
enum Stage {
    #[default]
    Idle,
    /// The button was pressed.
    Asked(Bout),
    Running(Bout),
    Done(Bout, Arc<DuelReport>),
    Failed(Bout, String),
}

/// The range that is set, and the last fight.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Duel {
    range: u8,
    stage: Stage,
}

/// Where most squads can hit each other and none has won by the range alone.
const FIRST_RANGE: u8 = 2;

impl Default for Duel {
    fn default() -> Self {
        Self { range: FIRST_RANGE, stage: Stage::Idle }
    }
}

/// What there is to draw of the last fight.
enum Shown<'a> {
    Nothing,
    Running,
    /// `turned`: the two have changed sides since, which changes nothing else.
    Result { report: &'a DuelReport, turned: bool, stale: bool },
    Failed(&'a str),
}

impl Duel {
    pub(super) fn set_range(&mut self, range: u8) {
        self.range = range.min(DuelRange::PRESETS.len() as u8 - 1);
    }

    pub(super) fn ask(&mut self, sides: [(EntryId, Loadout); 2]) {
        self.stage = Stage::Asked(Bout { sides, range: self.range });
    }

    pub(super) fn runs(&self) -> bool {
        matches!(self.stage, Stage::Asked(_) | Stage::Running(_))
    }

    /// The units are known by other numbers now.
    pub(super) fn forget(&mut self) {
        self.stage = Stage::Idle;
    }

    fn shown(&self, sides: [(EntryId, Loadout); 2]) -> Shown<'_> {
        let now = Bout { sides, range: self.range };
        match &self.stage {
            Stage::Idle => Shown::Nothing,
            Stage::Asked(_) | Stage::Running(_) => Shown::Running,
            Stage::Done(bout, report) => {
                let turned = *bout != now && Bout { sides: [bout.sides[1], bout.sides[0]], ..*bout } == now;
                // The greyed bar of two other units would say nothing under their names.
                let same_units = bout.sides.map(|side| side.0) == sides.map(|side| side.0);
                if !turned && !same_units {
                    return Shown::Nothing;
                }
                Shown::Result { report, turned, stale: !turned && *bout != now }
            }
            Stage::Failed(bout, why) if *bout == now => Shown::Failed(why),
            Stage::Failed(..) => Shown::Nothing,
        }
    }
}

/// A fight on its thread. Dropping it gives it up.
struct Fight {
    thread: Option<JoinHandle<Result<DuelReport, DuelError>>>,
    given_up: Arc<AtomicBool>,
}

impl Fight {
    fn start(stats: Arc<ArmyStatsDb>, setup: DuelSetup) -> std::io::Result<Self> {
        let given_up = Arc::new(AtomicBool::new(false));
        let stop = given_up.clone();
        let thread = std::thread::Builder::new().name("duel".into()).spawn(move || simulate_until(&stats, &setup, &stop))?;
        Ok(Self { thread: Some(thread), given_up })
    }

    /// How it ended, once it has. Never waits.
    fn take_answer(&mut self) -> Option<Result<DuelReport, String>> {
        let thread = self.thread.take_if(|thread| thread.is_finished())?;
        Some(match thread.join() {
            Ok(answer) => answer.map_err(|why| why.to_string()),
            Err(_) => Err("the simulation stopped".into()),
        })
    }
}

impl Drop for Fight {
    fn drop(&mut self) {
        self.given_up.store(true, Ordering::Relaxed);
    }
}

/// Where the fights are fought: the one that goes on, and the numbers the window shows, as they
/// were read in its `edition`.
#[derive(Resource, Default)]
pub(super) struct Ring {
    fight: Option<Fight>,
    stats: Option<(u32, Arc<ArmyStatsDb>)>,
}

impl Ring {
    fn stats(&mut self, edition: u32, read: &ArmyStatsDb) -> Arc<ArmyStatsDb> {
        let kept = self.stats.take().filter(|(of, _)| *of == edition);
        let (_, stats) = self.stats.insert(kept.unwrap_or_else(|| (edition, Arc::new(read.clone()))));
        stats.clone()
    }
}

/// Start the fight that was asked for, give up the one that is no longer wanted, and take the
/// result of one that is over.
pub(super) fn fight_duels(
    mut book: ResMut<Encyclopedia>,
    shelf: Res<Shelf>,
    sim: Option<Res<SimResource>>,
    stats: Option<Res<BookStats>>,
    mut ring: ResMut<Ring>,
) {
    let wanted = match &book.duel.stage {
        Stage::Asked(bout) | Stage::Running(bout) => Some(*bout),
        _ => None,
    };
    let Some(bout) = wanted else {
        if ring.fight.is_some() {
            ring.fight = None;
        }
        // The numbers are let go of with the window.
        if !book.open && ring.stats.is_some() {
            ring.stats = None;
        }
        return;
    };
    let catalog = shelf.0.as_ref().filter(|_| book.open);
    let now = catalog.and_then(|catalog| book.opponents(catalog)).map(|sides| Bout { sides, range: book.duel.range });
    let (Some(catalog), true) = (catalog, now == Some(bout)) else {
        ring.fight = None;
        book.duel.forget();
        return;
    };
    if let Some(fight) = &mut ring.fight {
        let Some(answer) = fight.take_answer() else { return };
        ring.fight = None;
        book.duel.stage = match answer {
            Ok(report) => Stage::Done(bout, Arc::new(report)),
            Err(why) => Stage::Failed(bout, why),
        };
        return;
    }
    let side = |(id, load): (EntryId, Loadout)| catalog.unit(id).map(|unit| load.duellist(unit, catalog));
    let read = stats.as_ref().map(|stats| &stats.0).or(sim.as_ref().map(|sim| &sim.world.stats));
    let (Some(a), Some(b), Some(read)) = (side(bout.sides[0]), side(bout.sides[1]), read) else {
        book.duel.forget();
        return;
    };
    let range = DuelRange::PRESETS[usize::from(bout.range).min(DuelRange::PRESETS.len() - 1)];
    let stats = ring.stats(book.edition, read);
    book.duel.stage = match Fight::start(stats, DuelSetup::new(a, b, range)) {
        Ok(fight) => {
            ring.fight = Some(fight);
            Stage::Running(bout)
        }
        Err(why) => Stage::Failed(bout, why.to_string()),
    };
}

fn range_label(range: DuelRange) -> String {
    match range {
        DuelRange::Fixed(m) => format!("{}m", number(m)),
        DuelRange::ClosingIn => "CLOSING".into(),
    }
}

/// `15 – 4 (1 Draw) · 75%`: the wins of both, and the share of whoever won more.
fn split_line(report: &DuelReport, turned: bool) -> String {
    let [a, b] = [usize::from(turned), usize::from(!turned)].map(|at| report.sides[at].wins);
    let draws = match report.draws {
        0 => String::new(),
        1 => " (1 Draw)".into(),
        n => format!(" ({n} Draws)"),
    };
    let share = report.win_share(0).max(report.win_share(1));
    let share = if share > 0.0 { format!(" \u{b7} {:.0}%", share * 100.0) } else { String::new() };
    format!("{a} \u{2013} {b}{draws}{share}")
}

/// Who won and what it cost him, or that nobody did.
fn winner_line(report: &DuelReport, names: [&str; 2], units: [&Fielded; 2]) -> String {
    let secs = format!("{} s a fight", number(report.secs.round()));
    let Some(at) = report.winner() else {
        let words = if report.draws as usize == report.rounds.len() { "Nobody wins" } else { "Neither has the edge" };
        return format!("{words} \u{b7} {secs}");
    };
    let side = &report.sides[at];
    let health = format!("{:.0}% HP", side.health_left * 100.0);
    let left = if units[at].max_models > 1 {
        format!("{} of {} models and {health}", number(side.models_left), side.models)
    } else {
        health
    };
    format!("{} wins with {left} left \u{b7} {secs}", names[at])
}

/// What decided it, where it was not plain shooting.
fn notes(report: &DuelReport, names: [&str; 2], vehicles: [bool; 2], timed: bool) -> Vec<String> {
    let fights = report.rounds.len();
    let damage = report.sides.map(|side| number(side.damage.round()));
    let mut out = vec![format!("Damage a fight: {} \u{2013} {}", damage[0], damage[1])];
    for at in 0..2 {
        let (side, name, foe) = (&report.sides[at], names[at], 1 - at);
        if side.barrage_only {
            out.push(format!("{name} only fires barrages it is ordered to, and holds its fire here"));
        } else if side.shots <= 0.0 {
            out.push(format!("{name} never gets to fire"));
        } else if side.hits > 0.0 && side.penetrations <= 0.0 {
            out.push(format!("{name} cannot go through the armor of {}", names[foe])); // data-driven-ok: what the fights showed, not what a unit is
        } else if side.hits > 0.0 && (vehicles[foe] || side.penetrations < side.hits * 0.95) {
            out.push(format!("{:.0}% of the hits of {name} go through", side.penetrations / side.hits * 100.0));
        }
        if side.pinned > 0 {
            out.push(format!("{name} is pinned in {} of {fights} fights", side.pinned));
        } else if side.suppressed > 0 {
            out.push(format!("{name} is suppressed in {} of {fights} fights", side.suppressed));
        }
    }
    if timed {
        out.push("A buff with a time to it runs out in the fight".into());
    }
    out
}

/// The bar of the wins: all of it, and the part of each side.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum WinBar {
    Whole,
    Won(super::Side),
}

const WIN_BAR_H: f32 = 14.0;

impl Page<'_> {
    /// The strip between the two units and their figures.
    pub(super) fn duel(&self, card: &mut ChildSpawnerCommands, held: &Pane, shown: &Pane) {
        let duel = &self.book.duel;
        let look = duel.shown([(held.id, held.load), (shown.id, shown.load)]);
        let strip = Node { flex_shrink: 0.0, padding: UiRect::vertical(Val::Px(4.0)), ..column(self.size(7.0, 5.0)) };
        card.spawn(strip).with_children(|c| {
            let wraps = Node { flex_wrap: FlexWrap::Wrap, row_gap: Val::Px(6.0), ..row(self.size(18.0, 10.0)) };
            c.spawn(wraps).with_children(|r| {
                line(r, "DUEL SIMULATOR", 21.0, GO_EDGE, Face::Display);
                r.spawn(Node { width: Val::Auto, flex_shrink: 0.0, ..row(2.0) }).with_children(|r| {
                    for (at, range) in DuelRange::PRESETS.into_iter().enumerate() {
                        let kind = CardButton(BookButton::Duel(DuelPress::Range(at as u8)));
                        tab(r, kind, usize::from(duel.range) == at, &range_label(range), 28.0, 16.0);
                    }
                });
                r.spawn(Node { flex_grow: 1.0, ..default() });
                let (wide, high) = (218.0, 36.0);
                if matches!(look, Shown::Running) {
                    let place = Node { width: Val::Px(wide), height: Val::Px(high), justify_content: JustifyContent::Center, align_items: AlignItems::Center, flex_shrink: 0.0, ..default() };
                    r.spawn(place).with_children(|c| line(c, "Simulating...", 17.0, MUTED, Face::Strong));
                } else {
                    let kind = (CardButton(BookButton::Duel(DuelPress::Run)), ThemedButton::Cta, Look(GO, GO_EDGE));
                    button(r, kind, &format!("SIMULATE DUEL ({DEFAULT_SEEDS}x)"), (), Val::Px(wide), high, 18.0, GO, GO_EDGE);
                }
            });
            match look {
                Shown::Nothing => {
                    let words = format!("{DEFAULT_SEEDS} fights on flat, open ground, with both units as they are set up here.");
                    text(c, &words, 14.0, MUTED, None, Face::Body);
                }
                Shown::Running => self.win_bar(c, [0.0; 2], true),
                Shown::Failed(why) => text(c, &format!("They could not fight: {why}."), 15.0, PAPER, None, Face::Body),
                Shown::Result { report, turned, stale } => self.result(c, [held, shown], report, turned, stale),
            }
        });
    }

    fn result(&self, c: &mut ChildSpawnerCommands, panes: [&Pane; 2], report: &DuelReport, turned: bool, stale: bool) {
        // From here on the report is the other way round as well.
        let mirrored = turned.then(|| DuelReport { sides: [report.sides[1], report.sides[0]], ..report.clone() });
        let report = mirrored.as_ref().unwrap_or(report);
        let full = panes.map(|pane| pane.unit.unit.display_name.trim().to_string());
        let most = self.size(30.0, 20.0) as usize;
        let names: [String; 2] = std::array::from_fn(|at| {
            let name = clip_words(&full[at], most);
            if full[0] == full[1] { format!("{name} ({})", ["left", "right"][at]) } else { name }
        });
        let names = [names[0].as_str(), names[1].as_str()];
        let lit = |color: Color| if stale { MUTED } else { color };
        c.spawn(row(10.0)).with_children(|r| {
            for at in 0..2 {
                let ends = if at == 0 { JustifyContent::FlexStart } else { JustifyContent::FlexEnd };
                let side = Node { flex_grow: 1.0, flex_basis: Val::Px(0.0), min_width: Val::Px(0.0), justify_content: ends, ..default() };
                if at == 1 {
                    line(r, &split_line(report, false), 21.0, lit(PAPER), Face::Strong);
                }
                r.spawn(side).with_children(|c| line(c, names[at], 15.0, lit([GO_EDGE, MUTED][at]), Face::Strong));
            }
        });
        self.win_bar(c, [report.win_share(0), report.win_share(1)], stale);
        if stale {
            text(c, "The setup has changed since this duel: simulate it again.", 15.0, GO_EDGE, None, Face::Strong);
            return;
        }
        text(c, &winner_line(report, names, panes.map(|pane| &pane.fielded)), 16.0, PAPER, None, Face::Strong);
        let timed = panes.iter().any(|pane| pane.load.switched_on(pane.unit).any(|buff| buff.option.secs > 0.0));
        let said = notes(report, names, panes.map(|pane| pane.unit.unit.role.is_vehicle()), timed);
        c.spawn(row(0.0)).with_children(|r| {
            r.spawn(wrapping()).with_children(|c| text(c, &format!("{}.", said.join(" \u{b7} ")), 14.0, MUTED, None, Face::Body));
        });
    }

    /// The wins of the left unit from the left, those of the right one from the right, and the draws
    /// between them.
    fn win_bar(&self, c: &mut ChildSpawnerCommands, shares: [f32; 2], faint: bool) {
        let node = Node {
            width: Val::Percent(100.0),
            height: Val::Px(WIN_BAR_H),
            justify_content: JustifyContent::SpaceBetween,
            column_gap: Val::Px(2.0),
            flex_shrink: 0.0,
            ..default()
        };
        c.spawn((Skin::Track, node, BackgroundColor(Color::NONE), WinBar::Whole)).with_children(|track| {
            for (side, share, ink) in [(super::Side::Pinned, shares[0], Ink::Accent), (super::Side::Shown, shares[1], Ink::Rival)] {
                // An old result leaves only its outline: a hair of the bar that was.
                let high = if faint { 20.0 } else { 100.0 };
                let part = Node { width: Val::Percent(share * 100.0), height: Val::Percent(high), align_self: AlignSelf::FlexEnd, ..default() };
                track.spawn((Skin::Bar(ink), part, BackgroundColor(Color::NONE), WinBar::Won(side)));
            }
        });
    }
}
