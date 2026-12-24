//! Milestone 83: per-system timing for `--fps-bench` (cargo feature `trace`).
//!
//! `cargo run --release -p poz2-render --features trace -- --fps-bench 30` prints, after
//! the usual frame-rate lines, the Bevy systems and schedules that cost the most time per
//! frame. The feature turns on Bevy's own `trace` spans (one per system run); this layer
//! adds up how long each span was entered. Without the feature nothing here is compiled
//! and the systems carry no spans.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use bevy::log::tracing_subscriber::Layer;
use bevy::log::tracing_subscriber::layer::Context;
use bevy::log::tracing_subscriber::registry::LookupSpan;
use bevy::utils::tracing::field::{Field, Visit};
use bevy::utils::tracing::span::{Attributes, Id};
use bevy::utils::tracing::Subscriber;

#[derive(Default)]
struct Totals {
    recording: bool,
    index: HashMap<String, usize>,
    rows: Vec<Row>,
    /// M85: the simulation's tick the last frame showed, whether it is a new one, and how many
    /// frames there were without and with one.
    tick: u64,
    ticked: bool,
    frames: [u32; 2],
}

struct Row {
    name: String,
    total: Duration,
    max: Duration,
    calls: u64,
    /// M85: the runs over [`HITCH`]: how many, and how long they took together.
    hitches: (u64, Duration),
    /// M85: how long it ran in the frame that is on now, and in all without and with a tick.
    frame: Duration,
    by_tick: [Duration; 2],
}

/// The schedule that is one frame of the main world.
const FRAME: &str = "schedule: Main";

/// A run this long is felt: one frame comes late.
const HITCH: Duration = Duration::from_millis(5);

static TOTALS: Mutex<Option<Totals>> = Mutex::new(None);

fn with_totals<R>(f: impl FnOnce(&mut Totals) -> R) -> R {
    let mut guard = TOTALS.lock().unwrap_or_else(|e| e.into_inner());
    f(guard.get_or_insert_with(Totals::default))
}

/// Start (or restart) recording: called when the bench's warm-up ends.
pub fn start_recording() {
    with_totals(|t| {
        t.recording = true;
        for row in &mut t.rows {
            row.total = Duration::ZERO;
            row.max = Duration::ZERO;
            row.calls = 0;
            row.hitches = (0, Duration::ZERO);
            (row.frame, row.by_tick) = Default::default();
        }
        t.frames = [0; 2];
    });
}

/// M85: the tick of the simulation that this frame shows.
pub fn shows_tick(tick: u64) {
    with_totals(|t| {
        t.ticked |= t.tick != tick;
        t.tick = tick;
    });
}

/// M85: what a tick of the simulation adds to its frame, the most first: name, and how long it
/// runs in a frame with a tick and in one without (ms).
pub fn tick_costs(top: usize) -> Vec<(String, f32, f32)> {
    with_totals(|t| {
        let ms = |row: &Row, tick: usize| row.by_tick[tick].as_secs_f32() * 1000.0 / t.frames[tick].max(1) as f32;
        let mut rows: Vec<_> = t.rows.iter().map(|r| (r.name.clone(), ms(r, 1), ms(r, 0))).collect();
        rows.sort_by(|a, b| (b.1 - b.2).total_cmp(&(a.1 - a.2)));
        rows.truncate(top);
        rows
    })
}

/// The `top` most expensive spans as `(name, mean ms per frame, max ms, calls per frame)`.
pub fn report(frames: usize, top: usize) -> Vec<(String, f32, f32, f32)> {
    let frames = frames.max(1) as f32;
    with_totals(|t| {
        t.recording = false;
        let mut rows: Vec<&Row> = t.rows.iter().filter(|r| r.calls > 0).collect();
        rows.sort_by(|a, b| b.total.cmp(&a.total));
        rows.into_iter()
            .take(top)
            .map(|r| {
                (
                    r.name.clone(),
                    r.total.as_secs_f32() * 1000.0 / frames,
                    r.max.as_secs_f32() * 1000.0,
                    r.calls as f32 / frames,
                )
            })
            .collect()
    })
}

/// M85: the systems that made frames late, those that cost the most that way first: name, how
/// many runs were over [`HITCH`], how long these took together (ms) and the longest (ms).
pub fn hitches(top: usize) -> Vec<(String, u64, f32, f32)> {
    with_totals(|t| {
        let mut rows: Vec<&Row> = t.rows.iter().filter(|r| r.hitches.0 > 0).collect();
        rows.sort_by(|a, b| b.hitches.1.cmp(&a.hitches.1));
        let ms = |d: Duration| d.as_secs_f32() * 1000.0;
        rows.into_iter().take(top).map(|r| (r.name.clone(), r.hitches.0, ms(r.hitches.1), ms(r.max))).collect()
    })
}

/// Row of a timed span, stored on the span when it is created.
struct TimedSpan(usize);
/// When the span was last entered.
struct EnteredAt(Instant);

#[derive(Default)]
struct NameVisitor(Option<String>);

impl Visit for NameVisitor {
    fn record_str(&mut self, field: &Field, value: &str) {
        if field.name() == "name" {
            self.0 = Some(value.to_string());
        }
    }
    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        if field.name() == "name" && self.0.is_none() {
            self.0 = Some(format!("{value:?}"));
        }
    }
}

/// Adds up the entered time of Bevy's `system`, `system_commands` and `schedule` spans.
pub struct SystemTimingLayer;

impl<S> Layer<S> for SystemTimingLayer
where
    S: Subscriber + for<'a> LookupSpan<'a>,
{
    fn on_new_span(&self, attrs: &Attributes<'_>, id: &Id, ctx: Context<'_, S>) {
        let prefix = match attrs.metadata().name() {
            "system" => "",
            "system_commands" => "commands: ",
            "schedule" => "schedule: ",
            _ => return,
        };
        let mut visitor = NameVisitor::default();
        attrs.record(&mut visitor);
        let Some(name) = visitor.0 else { return };
        let name = format!("{prefix}{}", name.trim_matches('"'));
        let row = with_totals(|t| {
            if let Some(&row) = t.index.get(&name) {
                return row;
            }
            let row = t.rows.len();
            let (total, max) = (Duration::ZERO, Duration::ZERO);
            let hitches = (0, Duration::ZERO);
            let (frame, by_tick) = Default::default();
            t.rows.push(Row { name: name.clone(), total, max, calls: 0, hitches, frame, by_tick });
            t.index.insert(name, row);
            row
        });
        if let Some(span) = ctx.span(id) {
            span.extensions_mut().insert(TimedSpan(row));
        }
    }

    fn on_enter(&self, id: &Id, ctx: Context<'_, S>) {
        let Some(span) = ctx.span(id) else { return };
        let mut ext = span.extensions_mut();
        if ext.get_mut::<TimedSpan>().is_some() {
            ext.replace(EnteredAt(Instant::now()));
        }
    }

    fn on_exit(&self, id: &Id, ctx: Context<'_, S>) {
        let Some(span) = ctx.span(id) else { return };
        let mut ext = span.extensions_mut();
        let Some(EnteredAt(at)) = ext.remove::<EnteredAt>() else { return };
        let Some(&TimedSpan(row)) = ext.get_mut::<TimedSpan>().map(|r| &*r) else { return };
        let took = at.elapsed();
        with_totals(|t| {
            if !t.recording {
                return;
            }
            if let Some(r) = t.rows.get_mut(row) {
                r.total += took;
                r.max = r.max.max(took);
                r.calls += 1;
                if took > HITCH {
                    r.hitches.0 += 1;
                    r.hitches.1 += took;
                }
                r.frame += took;
                if r.name == FRAME {
                    let tick = usize::from(std::mem::take(&mut t.ticked));
                    t.frames[tick] += 1;
                    for r in &mut t.rows {
                        r.by_tick[tick] += std::mem::take(&mut r.frame);
                    }
                }
            }
        });
    }
}
