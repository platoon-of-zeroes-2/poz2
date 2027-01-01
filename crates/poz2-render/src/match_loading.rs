//! The load between the click on Start and the first frame of a match.
//!
//! Reading a scenario (archives, heights, ground textures, props) takes seconds. It used to run
//! inside the launch system in the very frame of the click, so the window stood still on the
//! lobby and the loading screen came up only afterwards. Now the click puts the loading screen
//! up, [`read_match`] runs on a thread of its own, and [`MatchLoader`] hands the result to the
//! launch once a loading frame that says so has been drawn. What the launch still does itself
//! (meshes, textures, the first world) needs the render world's assets and stays on the main
//! thread, behind that frame.
//!
//! Nothing here talks to the network: until the launch the messages of a LAN host or a session
//! wait in their queues, as they did while the window stood still.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use bevy::prelude::*;
use poz2_map::{RgbaImage, ScenarioMap};
use poz2_sim::ArmyStatsDb;
use poz2_vfs::{ModRegistry, Vfs};

use crate::MapSurface;
use crate::art_table::ArtTable;
use crate::gui::card_table::CardTable;
use crate::lobby::{LobbyState, MapLoadingOverlay};
use crate::props::PreloadedMapProps;
use crate::terrain::{PreloadedTerrainOverlays, PreloadedTerrainPbr};

/// Where a load is. The loading screen names it and fills its belt up to [`Self::share`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
#[repr(u8)]
pub(crate) enum LoadStep {
    Map,
    Ground,
    Scenery,
    /// The launch itself, on the main thread.
    Deploy,
}

impl LoadStep {
    const ALL: [Self; 4] = [Self::Map, Self::Ground, Self::Scenery, Self::Deploy];

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Map => "Reading the map",
            Self::Ground => "Shaping the ground",
            Self::Scenery => "Setting up trees and buildings",
            Self::Deploy => "Deploying the armies",
        }
    }

    /// How full the belt is while this step runs.
    pub(crate) fn share(self) -> f32 {
        match self {
            Self::Map => 0.05,
            Self::Ground => 0.20,
            Self::Scenery => 0.50,
            Self::Deploy => 0.80,
        }
    }

    /// How full the belt gets at most while this step runs, however long it takes.
    pub(crate) fn share_after(self) -> f32 {
        Self::ALL.iter().find(|next| **next > self).map_or(0.95, |next| next.share())
    }
}

/// What a load needs to know.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct LoadPlan {
    pub map_path: String,
    /// The mods the match runs with, when they are not the mounted ones.
    pub remount: Option<(Vec<String>, ModRegistry)>,
}

/// Where a load reads from.
pub(crate) struct LoadSource {
    pub vfs: Arc<Vfs>,
    pub install_dir: PathBuf,
    pub locale: String,
}

/// Everything about a match's map that takes long to read and needs no graphics card.
pub(crate) struct ReadMap {
    pub map: ScenarioMap,
    pub minimap: Option<RgbaImage>,
    pub terrain: Option<PreloadedTerrainPbr>,
    pub overlays: PreloadedTerrainOverlays,
    /// The painted ground of a map without layered terrain.
    pub splat: Option<RgbaImage>,
    pub surface: MapSurface,
    /// Its placements stand on the ground already.
    pub props: PreloadedMapProps,
}

/// What [`read_match`] brings back.
pub(crate) struct ReadMatch {
    /// The archives with the match's mods over them, and those mods, if they changed.
    pub remounted: Option<(Arc<Vfs>, Vec<String>)>,
    /// Where those archives put the tiles of the command card.
    pub cards: Option<CardTable>,
    /// Which models they give structures and weapons, likewise.
    pub models: Option<ArtTable>,
    pub stats: ArmyStatsDb,
    /// Why there is no map, if there is none.
    pub map: Result<ReadMap, String>,
}

/// Read a match from the archives. `step` hears what comes next.
pub(crate) fn read_match(source: &LoadSource, plan: &LoadPlan, step: &dyn Fn(LoadStep)) -> ReadMatch {
    step(LoadStep::Map);
    let remounted = plan.remount.as_ref().and_then(|(ids, registry)| {
        let mut rebuilt = Vfs::mount(&source.install_dir, &source.locale)
            .inspect_err(|err| eprintln!("Warning: failed to remount VFS for toggled mods: {err}"))
            .ok()?;
        let overrides = rebuilt.mount_mod_overlay(registry);
        println!("Remounted VFS for {} active mod(s) ({overrides} file overrides).", ids.len());
        Some((Arc::new(rebuilt), ids.clone()))
    });
    let cards = remounted.as_ref().map(|(vfs, _)| CardTable::read(vfs));
    let models = remounted.as_ref().map(|(vfs, _)| ArtTable::read(vfs));
    let vfs = remounted.as_ref().map_or(&source.vfs, |(vfs, _)| vfs);
    let stats = ArmyStatsDb::load_from_vfs(vfs);
    let map = ScenarioMap::load_from_vfs(vfs, &plan.map_path)
        .map(|map| read_map(vfs, map, step))
        .map_err(|err| format!("{err:#}"));
    ReadMatch { remounted, cards, models, stats, map }
}

fn read_map(vfs: &Vfs, map: ScenarioMap, step: &dyn Fn(LoadStep)) -> ReadMap {
    step(LoadStep::Ground);
    let minimap = map.load_minimap_rgba(vfs);
    let terrain = crate::build_terrain_pbr_data(&map, vfs);
    let overlays = crate::load_terrain_overlays(&map, vfs);
    let splat = terrain
        .is_none()
        .then(|| crate::bake_terrain_splat_rgba(&map, vfs, minimap.as_ref(), 3072))
        .flatten();
    let surface = MapSurface::build(&map, terrain.as_ref());
    step(LoadStep::Scenery);
    let mut props = PreloadedMapProps::load_for_scene(vfs, &map);
    let mut placements = std::mem::take(&mut props.placements);
    crate::load_map_vehicle_prop_models(vfs, &map, &mut props);
    crate::props::settle_hovering_props(&map, &props.models, &mut placements);
    props.placements = placements;
    ReadMap { map, minimap, terrain, overlays, splat, surface, props }
}

/// Loading frames that are drawn before the launch may block the main thread. The renderer
/// works one frame behind, so the first of them is on the screen when the second is done.
///
/// The last battlefield is taken off the graphics card meanwhile ([`crate::old_battlefield`]).
/// Bevy lets go of it in the first two frames and the card is done with it two later.
const FRAMES_AHEAD: u32 = 5;
/// Waiting for those frames ends here at the latest, whatever became of the screen.
const FRAMES_AT_MOST: Duration = Duration::from_secs(1);

/// A load on its thread.
struct Job {
    plan: LoadPlan,
    step: Arc<AtomicU8>,
    thread: JoinHandle<ReadMatch>,
}

/// Loads the next match behind its loading screen. Without this resource (tests, captures) a
/// launch reads its match on the spot.
#[derive(Resource, Default)]
pub(crate) struct MatchLoader {
    /// Frames the loading screen was drawn in since the game started.
    drawn: u32,
    job: Option<Job>,
    ready: Option<(LoadPlan, ReadMatch)>,
    /// Since when, and since which frame, the screen says that the armies deploy.
    announced: Option<(Instant, u32)>,
}

impl MatchLoader {
    /// Take the load one frame further. Returns the read match once the loading screen has been
    /// drawn with everything ready; the caller may then block.
    pub(crate) fn poll(
        &mut self,
        lobby: &mut LobbyState,
        plan: LoadPlan,
        source: impl Fn() -> LoadSource,
    ) -> Option<ReadMatch> {
        // Another match was picked meanwhile: what was read is of no use.
        if self.job.as_ref().is_some_and(|job| job.plan != plan)
            || self.ready.as_ref().is_some_and(|(read, _)| *read != plan)
        {
            self.forget();
        }
        if self.ready.is_none() && self.job.is_none() && self.announced.is_none() {
            self.job = start(plan.clone(), source());
        }
        if let Some(job) = self.job.take_if(|job| job.thread.is_finished()) {
            // A reader that fell over leaves no map; the launch says so and stays in the lobby.
            let read = job.thread.join().unwrap_or_else(|_| ReadMatch {
                remounted: None,
                cards: None,
                models: None,
                stats: ArmyStatsDb::defaults(),
                map: Err("the map could not be read".into()),
            });
            self.ready = Some((job.plan, read));
        }
        let step = match &self.job {
            Some(job) => LoadStep::ALL[usize::from(job.step.load(Ordering::Relaxed)).min(LoadStep::ALL.len() - 1)],
            None => LoadStep::Deploy,
        };
        lobby.loading_held = Some(step);
        if self.job.is_some() {
            return None;
        }
        let (since, frame) = *self.announced.get_or_insert((Instant::now(), self.drawn));
        let shown = self.drawn.wrapping_sub(frame) >= FRAMES_AHEAD || since.elapsed() >= FRAMES_AT_MOST;
        if !shown {
            return None;
        }
        lobby.loading_held = None;
        self.announced = None;
        // Without a thread it is read here, behind the frame that is up now.
        Some(self.ready.take().map_or_else(|| read_match(&source(), &plan, &|_| {}), |(_, read)| read))
    }

    /// The next match has been read, with a map, and only waits for its loading frames.
    pub(crate) fn has_a_map(&self) -> bool {
        self.ready.as_ref().is_some_and(|(_, read)| read.map.is_ok())
    }

    /// Nothing is to be launched. A thread that still reads finishes on its own.
    pub(crate) fn forget(&mut self) {
        (self.job, self.ready, self.announced) = (None, None, None);
    }
}

fn start(plan: LoadPlan, source: LoadSource) -> Option<Job> {
    let step = Arc::new(AtomicU8::new(LoadStep::Map as u8));
    let (told, asked) = (step.clone(), plan.clone());
    std::thread::Builder::new()
        .name("poz2-match-load".into())
        // As roomy as the main thread, where these readers were written to run.
        .stack_size(16 << 20)
        .spawn(move || read_match(&source, &asked, &|step| told.store(step as u8, Ordering::Relaxed)))
        .inspect_err(|err| eprintln!("Warning: no thread to load the match on: {err}"))
        .ok()
        .map(|thread| Job { plan, step, thread })
}

/// Counts the frames that end with the loading screen on them.
fn count_loading_frames(mut loader: ResMut<MatchLoader>, screens: Query<&Node, With<MapLoadingOverlay>>) {
    if screens.iter().any(|node| node.display != Display::None) {
        loader.drawn = loader.drawn.wrapping_add(1);
    }
}

pub(crate) struct MatchLoadingPlugin;

impl Plugin for MatchLoadingPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<MatchLoader>().add_systems(Last, count_loading_frames);
    }
}

#[cfg(test)]
#[path = "match_loading_tests.rs"]
mod tests;
