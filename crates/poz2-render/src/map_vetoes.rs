//! Which maps the player's matches can land on: the ranked maps struck from Automatch, and
//! the community maps found on this machine.
//!
//! **Vetoes.** Every match size has up to three of its own. [`MapVetoes`] keeps them in
//! `map_vetoes.json` and in step with the War Room's, where they are struck. No queue ever
//! holds more than [`poz2_net::MAX_VETOES_PER_PLAYER`]: the matchmaker refuses a ticket with
//! more.
//!
//! **Community maps.** At the start a background thread looks for map archives
//! ([`poz2_map::scan_community_maps`]). The good ones appear in the lobby's map browser under
//! its *Community* filter, mounted and ready to play.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::thread::JoinHandle;

use bevy::prelude::*;
use poz2_map::CommunityMap;
use poz2_net::{MAX_VETOES_PER_PLAYER, TeamSize, ranked_map_pool};
use poz2_vfs::{ModKind, ModManifest, ModOrigin, ModRecord, ModRegistry, Vfs};
use serde::{Deserialize, Serialize};

use crate::VfsResource;
use crate::lobby::online::{OnlineState, handle_online_buttons, sync_online_ui};
use crate::lobby::LobbyState;

/// Next to `last_lobby.json` in the config folder.
const SAVE_FILE: &str = "map_vetoes.json";

// ---------------------------------------------------------------------------------------
// The vetoes
// ---------------------------------------------------------------------------------------

/// `map_vetoes.json`.
#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct SavedVetoes {
    version: u32,
    /// Scenario stems by queue, `"1v1"` to `"4v4"`.
    vetoes: BTreeMap<String, Vec<String>>,
}

/// The maps the player struck, by Automatch queue.
#[derive(Resource, Debug, Default)]
pub(crate) struct MapVetoes {
    /// `None` keeps them in memory (tests, captures).
    path: Option<PathBuf>,
    by_mode: BTreeMap<TeamSize, Vec<String>>,
}

/// `wanted` without repeats, maps the queue does not play and what is over the cap.
fn allowed(mode: TeamSize, wanted: &[String]) -> Vec<String> {
    let pool = ranked_map_pool(mode);
    let mut kept: Vec<String> = Vec::new();
    for map in wanted {
        if kept.len() < MAX_VETOES_PER_PLAYER && pool.contains(map) && !kept.contains(map) {
            kept.push(map.clone());
        }
    }
    kept
}

impl MapVetoes {
    /// The saved vetoes. A missing or damaged file is none, and is only written over once
    /// the player strikes a map.
    fn load(path: Option<PathBuf>) -> Self {
        let read = |p: &Path| serde_json::from_slice::<SavedVetoes>(&std::fs::read(p).ok()?).ok();
        let saved = path.as_deref().and_then(read).unwrap_or_default();
        let by_mode = TeamSize::AUTOMATCH
            .into_iter()
            .filter_map(|mode| Some((mode, allowed(mode, saved.vetoes.get(mode.label())?))))
            .collect();
        Self { path, by_mode }
    }

    fn save(&self) -> std::io::Result<()> {
        let Some(path) = &self.path else {
            return Ok(());
        };
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let vetoes = self.by_mode.iter().map(|(mode, maps)| (mode.label().to_string(), maps.clone())).collect();
        // Renamed into place, so a crash mid-write leaves the old choice.
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, serde_json::to_vec_pretty(&SavedVetoes { version: 1, vetoes })?)?;
        std::fs::rename(&tmp, path)
    }

    pub fn of(&self, mode: TeamSize) -> &[String] {
        self.by_mode.get(&mode).map_or(&[], Vec::as_slice)
    }

    /// Replace the vetoes of `mode`, within the rules, and save them.
    fn set(&mut self, mode: TeamSize, maps: &[String]) {
        self.by_mode.insert(mode, allowed(mode, maps));
        if let Err(e) = self.save() {
            eprintln!("Warning: map vetoes not saved: {e}");
        }
    }
}

/// Fill the War Room with the saved vetoes once, and keep what the player strikes there.
fn sync_with_automatch(mut vetoes: ResMut<MapVetoes>, mut online: ResMut<OnlineState>, mut filled: Local<bool>) {
    if !*filled {
        *filled = true;
        if !vetoes.by_mode.is_empty() {
            online.am_vetoes = vetoes.by_mode.clone();
        }
        return;
    }
    let changed: Vec<TeamSize> =
        TeamSize::AUTOMATCH.into_iter().filter(|mode| vetoes.of(*mode) != online.vetoes_of(*mode)).collect();
    for mode in changed {
        vetoes.set(mode, online.vetoes_of(mode));
        // Without what no queue takes.
        let kept = vetoes.of(mode).to_vec();
        online.am_vetoes.insert(mode, kept);
    }
}

pub(crate) struct MapVetoesPlugin {
    /// Read and write the player's files. Off in capture and bench runs.
    pub live: bool,
}

impl Plugin for MapVetoesPlugin {
    fn build(&self, app: &mut App) {
        let path = crate::lobby::default_last_lobby_path().map(|p| p.with_file_name(SAVE_FILE));
        app.insert_resource(MapVetoes::load(path.filter(|_| self.live)))
            .init_resource::<CommunityScan>()
            .add_systems(Update, sync_with_automatch.after(handle_online_buttons).before(sync_online_ui))
            .add_systems(
                Update,
                add_community_maps
                    .after(crate::lobby::handle_lobby_ui_and_network)
                    .before(crate::sync_lobby_launch_and_chat),
            );
        if self.live {
            app.add_systems(Startup, start_community_scan);
        }
    }
}

// ---------------------------------------------------------------------------------------
// Community maps
// ---------------------------------------------------------------------------------------

/// What the scan thread hands over: the maps, and the game's files with them mounted.
struct FoundMaps {
    maps: Vec<CommunityMap>,
    vfs: Option<Vfs>,
    mod_ids: Vec<String>,
}

#[derive(Resource, Default)]
struct CommunityScan(Option<JoinHandle<FoundMaps>>);

fn enabled_ids(registry: &ModRegistry) -> Vec<String> {
    registry.enabled().map(|m| m.manifest.id.clone()).collect()
}

/// The archive may be mounted for everyone and is told apart from the official maps in the
/// lobby's list.
fn listable(map: &CommunityMap) -> bool {
    map.is_playable() && map.only_adds_a_map() && !crate::lobby::is_official_rotation_map(&map.entry)
}

/// Turn the archives of `maps` on in `registry`, which already knows some of them.
fn mount_map_packs(registry: &mut ModRegistry, maps: &[CommunityMap]) {
    for map in maps {
        let real = |p: &Path| p.canonicalize().unwrap_or_else(|_| p.to_path_buf());
        let file = real(&map.file);
        if let Some(known) = registry.mods.iter_mut().find(|m| m.sga_paths.iter().any(|p| real(p) == file)) {
            // An archive of its own; a folder mod keeps the switch its maker gave it.
            if known.sga_paths.len() == 1 && !known.loose_overlay && known.tuning.is_none() {
                known.manifest.enabled = true;
                known.manifest.mod_type = ModKind::MapPack;
            }
            continue;
        }
        registry.mods.push(ModRecord {
            manifest: ModManifest {
                id: format!("map:{}", &map.sha256[..12]),
                name: map.entry.display_name.clone(),
                version: "community".into(),
                author: "Community".into(),
                description: format!("Community map {}", map.file.display()),
                priority: 100,
                enabled: true,
                mod_type: ModKind::MapPack,
            },
            origin: ModOrigin::RetailSga,
            root: map.file.parent().unwrap_or(&map.file).to_path_buf(),
            tuning: None,
            sga_paths: vec![map.file.clone()],
            loose_overlay: false,
        });
    }
}

fn start_community_scan(files: Option<Res<VfsResource>>, lobby: Res<LobbyState>, mut scan: ResMut<CommunityScan>) {
    let Some(files) = files else { return };
    let (install, locale) = (files.install_dir.clone(), files.locale.clone());
    let mut registry = lobby.mod_registry.clone();
    scan.0 = Some(std::thread::spawn(move || {
        let found = poz2_map::scan_community_maps(&poz2_map::community_map_roots(Some(&install)));
        for skipped in &found.skipped {
            eprintln!("Warning: community map {} left out: {}", skipped.file.display(), skipped.why);
        }
        let maps: Vec<CommunityMap> = found.maps.into_iter().filter(listable).collect();
        let before = enabled_ids(&registry);
        mount_map_packs(&mut registry, &maps);
        let mod_ids = enabled_ids(&registry);
        let vfs = (mod_ids != before).then(|| Vfs::mount(&install, &locale).ok()).flatten().map(|mut vfs| {
            vfs.mount_mod_overlay(&registry);
            vfs
        });
        FoundMaps { maps, vfs, mod_ids }
    }));
}

/// Take over what the scan found, once the lobby is up: a running match keeps its files.
fn add_community_maps(
    mut scan: ResMut<CommunityScan>,
    mut lobby: ResMut<LobbyState>,
    files: Option<ResMut<VfsResource>>,
) {
    if !lobby.open || !scan.0.as_ref().is_some_and(JoinHandle::is_finished) {
        return;
    }
    let Some(Ok(found)) = scan.0.take().map(JoinHandle::join) else { return };
    let count = found.maps.len();
    mount_map_packs(&mut lobby.mod_registry, &found.maps);
    for map in found.maps {
        if !lobby.catalog.iter().any(|e| e.scenario_path == map.entry.scenario_path) {
            lobby.catalog.push(map.entry);
        }
    }
    // Without this the next launch mounts them; with it their pictures show at once.
    if let (Some(mut files), Some(vfs)) = (files, found.vfs)
        && lobby.enabled_mod_ids() == found.mod_ids
    {
        files.vfs = Arc::new(vfs);
        files.mounted_mod_ids = found.mod_ids;
    }
    if count > 0 {
        println!("Found {count} community map(s): see Community in the map browser.");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ONE: TeamSize = TeamSize::OneVOne;
    const FOUR: TeamSize = TeamSize::FourVFour;

    struct Folder(PathBuf);

    impl Folder {
        fn new(tag: &str) -> Self {
            let path = std::env::temp_dir().join(format!("poz2-vetoes-{tag}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&path);
            std::fs::create_dir_all(&path).unwrap();
            Self(path)
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn app() -> App {
        let mut app = App::new();
        app.insert_resource(LobbyState::new(Vec::new(), "maps/test.sgb", true))
            .init_resource::<OnlineState>()
            .add_plugins(MapVetoesPlugin { live: false });
        settle(&mut app);
        app
    }

    fn settle(app: &mut App) {
        for _ in 0..6 {
            app.update();
        }
    }

    #[test]
    fn no_queue_holds_more_vetoes_than_the_matchmaker_takes() {
        let mut vetoes = MapVetoes::default();
        let pool = ranked_map_pool(ONE);
        vetoes.set(ONE, &pool);
        assert_eq!(vetoes.of(ONE), &pool[..MAX_VETOES_PER_PLAYER]);
        assert!(vetoes.of(FOUR).is_empty(), "each queue has its own");
        vetoes.set(ONE, &["no_such_map".to_string()]);
        assert!(vetoes.of(ONE).is_empty());
        for mode in TeamSize::AUTOMATCH {
            assert!(ranked_map_pool(mode).len() > MAX_VETOES_PER_PLAYER, "{mode:?} always keeps a map");
        }
    }

    #[test]
    fn vetoes_outlive_the_program_and_a_bad_file_is_no_trouble() {
        let dir = Folder::new("file");
        let path = dir.0.join("config").join(SAVE_FILE);
        let pool = ranked_map_pool(FOUR);
        let mut vetoes = MapVetoes::load(Some(path.clone()));
        vetoes.set(FOUR, &pool[2..3]);
        assert_eq!(MapVetoes::load(Some(path.clone())).of(FOUR), [pool[2].clone()]);

        std::fs::write(&path, b"{ not json").unwrap();
        assert!(MapVetoes::load(Some(path.clone())).of(FOUR).is_empty());
        // Edited by hand: repeats, maps of no queue, and too many.
        let mut wild = vec![pool[0].clone(), pool[0].clone(), "gone".to_string()];
        wild.extend(pool.iter().cloned());
        let text = serde_json::json!({ "vetoes": { "4v4": wild, "9v9": ["x"] } }).to_string();
        std::fs::write(&path, text).unwrap();
        assert_eq!(MapVetoes::load(Some(path)).of(FOUR), &pool[..MAX_VETOES_PER_PLAYER]);
    }

    #[test]
    fn the_war_room_keeps_three_vetoes_of_each_size() {
        let mut app = app();
        let (one, four) = (ranked_map_pool(ONE), ranked_map_pool(FOUR));
        let online = |app: &mut App, f: &dyn Fn(&mut OnlineState)| {
            f(&mut app.world_mut().resource_mut::<OnlineState>());
            app.update();
            app.world().resource::<OnlineState>().am_vetoes.clone()
        };
        // Struck in the War Room itself, in two sizes.
        online(&mut app, &|o| drop(o.am_vetoes.insert(ONE, one[..3].to_vec())));
        online(&mut app, &|o| drop(o.am_vetoes.insert(FOUR, four[1..4].to_vec())));
        assert_eq!(app.world().resource::<MapVetoes>().of(ONE), &one[..3]);
        assert_eq!(app.world().resource::<MapVetoes>().of(FOUR), &four[1..4]);
        // Another queue changes nothing, and what no queue takes is dropped in both places.
        let kept = online(&mut app, &|o| o.am_mode = FOUR);
        assert_eq!((kept[&ONE].len(), kept[&FOUR].len()), (3, 3));
        let kept = online(&mut app, &|o| drop(o.am_vetoes.insert(ONE, vec!["gone".into(), one[0].clone()])));
        assert_eq!(kept[&ONE], [one[0].clone()]);
        assert_eq!(app.world().resource::<MapVetoes>().of(ONE), [one[0].clone()]);
    }

    fn found(path: &str, file: &str) -> CommunityMap {
        CommunityMap {
            file: file.into(),
            sha256: "ab".repeat(32),
            entry: poz2_map::MapCatalogEntry {
                scenario_path: path.into(),
                display_name: "Somewhere".into(),
                max_players: 2,
                is_winter: false,
                lobby_visible: true,
                vp_count: 3,
                fuel_count: 2,
                mun_count: 2,
                minimap_path: None,
            },
            width_m: 256.0,
            height_m: 256.0,
            spawns: Vec::new(),
            capture_points: 7,
            foreign_files: 0,
            among_official: false,
            terrain: None,
            issues: Vec::new(),
        }
    }

    #[test]
    fn only_archives_that_just_add_a_map_are_offered() {
        let good = found("data/scenarios/mp/community/2p_x/2p_x.sgb", "/m/x.sga");
        assert!(listable(&good));
        assert!(!listable(&CommunityMap { foreign_files: 1, ..good.clone() }));
        assert!(!listable(&CommunityMap { among_official: true, ..good.clone() }));

        let mut registry = ModRegistry::default();
        mount_map_packs(&mut registry, std::slice::from_ref(&good));
        mount_map_packs(&mut registry, std::slice::from_ref(&good));
        assert_eq!(enabled_ids(&registry), ["map:abababababab"]);
        registry.mods[0].manifest.enabled = false;
        mount_map_packs(&mut registry, &[good]);
        assert_eq!(enabled_ids(&registry).len(), 1, "one the registry had turned off");
    }

    #[test]
    fn found_maps_join_the_lobby_once_it_is_open() {
        let mut app = app();
        let map = found("data/scenarios/mp/community/2p_x/2p_x.sgb", "/m/x.sga");
        let handle = std::thread::spawn(move || FoundMaps { maps: vec![map], vfs: None, mod_ids: Vec::new() });
        while !handle.is_finished() {
            std::thread::yield_now();
        }
        app.world_mut().resource_mut::<CommunityScan>().0 = Some(handle);
        app.world_mut().resource_mut::<LobbyState>().open = false;
        app.update();
        assert!(app.world().resource::<LobbyState>().catalog.is_empty());
        app.world_mut().resource_mut::<LobbyState>().open = true;
        app.update();
        let lobby = app.world().resource::<LobbyState>();
        assert_eq!((lobby.catalog.len(), lobby.enabled_mod_ids().len()), (1, 1));
    }
}
