//! `--fps-bench --memory-tour <map>,<map>`: whether a match leaves anything on the graphics card.
//!
//! Plays the maps one after another, goes back to the menu, and does all of it again. What the
//! card holds is printed at every stop; a second visit that needs more than the first is a leak.

use bevy::prelude::*;
use bevy::render::renderer::RenderDevice;

use crate::card_ledger::CardUse;
use crate::lobby::LobbyState;
use crate::{PauseMenuState, TerrainSurface};

/// Seconds at a stop before the card is read: the textures of the armies come after the map, and
/// the last ones go some frames after nobody shows them.
const STAY_SECS: f32 = 6.0;
const ROUNDS: usize = 2;

#[derive(Clone, Debug, PartialEq)]
enum Stop {
    Map(String),
    Menu,
}

#[derive(Resource)]
struct MemoryTour {
    stops: Vec<Stop>,
    at: usize,
    here_for: f32,
    /// Bytes at each stop so far.
    seen: Vec<u64>,
}

pub(crate) struct MemoryTourPlugin(pub String);

impl Plugin for MemoryTourPlugin {
    fn build(&self, app: &mut App) {
        let stops = plan(&self.0);
        app.insert_resource(MemoryTour { stops, at: 0, here_for: 0.0, seen: Vec::new() }).add_systems(Last, travel);
    }
}

fn plan(maps: &str) -> Vec<Stop> {
    let maps = maps.split(',').map(|m| Stop::Map(m.trim().to_string()));
    let round: Vec<Stop> = maps.chain([Stop::Menu]).collect();
    // The first map is the one the client was started with, whatever it is.
    [Stop::Menu].into_iter().chain((0..ROUNDS).flat_map(|_| round.clone())).collect()
}

/// By how many bytes each stop of the last round is above the same stop a round before.
fn growth(seen: &[u64], round: usize) -> Vec<i64> {
    let last = seen.len().saturating_sub(round);
    (last..seen.len()).map(|i| seen[i] as i64 - seen[i - round] as i64).collect()
}

fn travel(
    time: Res<Time<Real>>,
    card: Option<Res<RenderDevice>>,
    ground: Query<(), With<TerrainSurface>>,
    mut tour: ResMut<MemoryTour>,
    mut lobby: ResMut<LobbyState>,
    mut pause: ResMut<PauseMenuState>,
    mut exit: MessageWriter<AppExit>,
) {
    let tour = &mut *tour;
    let arrived = !lobby.loading_visible
        && lobby.pending_launch.is_none()
        && match tour.stops[tour.at] {
            Stop::Map(_) => !lobby.open && !ground.is_empty(),
            Stop::Menu => lobby.open && ground.is_empty(),
        };
    if tour.at == 0 && !lobby.open && !ground.is_empty() && !pause.quit_to_lobby_requested {
        pause.quit_to_lobby_requested = true;
    }
    if tour.stops[tour.at] == Stop::Menu && lobby.open && lobby.match_behind {
        // As after a match that is over: one that was only quit stays there to be resumed.
        lobby.match_behind = false;
    }
    if !arrived {
        tour.here_for = 0.0;
        return;
    }
    tour.here_for += time.delta_secs();
    if tour.here_for < STAY_SECS {
        return;
    }
    let used = card.as_deref().and_then(CardUse::read).unwrap_or_default();
    println!("MEMORY TOUR {:?}: {}", tour.stops[tour.at], used.summary(16));
    tour.seen.push(used.used);
    tour.at += 1;
    tour.here_for = 0.0;
    match tour.stops.get(tour.at) {
        Some(Stop::Map(map)) => {
            if !crate::lobby::play_map(&mut lobby, map) {
                println!("MEMORY TOUR: no map {map:?}");
                exit.write(AppExit::error());
            }
        }
        Some(Stop::Menu) => pause.quit_to_lobby_requested = true,
        None => {
            let grown = growth(&tour.seen, (tour.stops.len() - 1) / ROUNDS);
            println!("MEMORY TOUR RESULT: second round against the first, MiB: {:?}", grown.iter().map(|b| b >> 20).collect::<Vec<_>>());
            exit.write(AppExit::Success);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_tour_goes_round_twice_and_compares_the_same_stops() {
        let map = |m: &str| Stop::Map(m.into());
        let round = [map("a"), map("b"), Stop::Menu];
        let stops = plan("a, b");
        assert_eq!(stops[0], Stop::Menu);
        assert_eq!(stops[1..4], round);
        assert_eq!(stops[4..], round);
        assert_eq!(growth(&[9, 50, 70, 9, 51, 70, 8], 3), [1, 0, -1]);
    }
}
