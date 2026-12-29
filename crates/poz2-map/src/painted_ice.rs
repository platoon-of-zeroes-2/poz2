//! The ice a scenario paints on its ground: the metres of `WLDI/TCVR` whose type cover is
//! `tp_z_ice`. Where a frozen river runs on past the water marks the paint is all there is to
//! say so. Read by [`ScenarioMap::load_from_vfs`] and kept beside the map, like its water
//! marks; the client draws the ice sheet from it and the simulation breaks it.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

use poz2_chunky::ChunkyFile;
use poz2_vfs::Vfs;

use crate::ScenarioMap;
use crate::type_cover::{read_type_cover, type_count};
use crate::water::WaterMask;

/// The cells of the playable rect the map marks as ice, one metre each.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PaintedIce {
    cols: usize,
    rows: usize,
    size: [f32; 2],
    cells: Vec<bool>,
}

impl PaintedIce {
    /// `cells` over a playable rect of `size` metres, rows from engine `-Z`.
    pub fn new(cols: usize, rows: usize, size: [f32; 2], cells: Vec<bool>) -> Self {
        assert_eq!(cells.len(), cols * rows);
        Self {
            cols,
            rows,
            size,
            cells,
        }
    }

    /// The metres a `TCVR` body paints with the type `kind`; `None` when there are none.
    pub fn read(tcvr: &[u8], kind: u8, playable: [f32; 2]) -> Option<Self> {
        let grid = read_type_cover(tcvr)?;
        let cells: Vec<bool> = grid.cells.iter().map(|&v| v == kind).collect();
        cells
            .contains(&true)
            .then(|| Self::new(grid.cols, grid.rows, playable, cells))
    }

    /// Whether the map paints ice at `(x, z)`.
    pub fn at(&self, x: f32, z: f32) -> bool {
        let (u, v) = (x / self.size[0] + 0.5, z / self.size[1] + 0.5);
        if !((0.0..1.0).contains(&u) && (0.0..1.0).contains(&v)) {
            return false;
        }
        let col = ((u * self.cols as f32) as usize).min(self.cols - 1);
        let row = ((v * self.rows as f32) as usize).min(self.rows - 1);
        self.cells[row * self.cols + col]
    }

    /// Painted metres.
    pub fn count(&self) -> usize {
        self.cells.iter().filter(|&&c| c).count()
    }
}

/// The number `TCVR` writes for `tp_z_ice`: its place among the type covers, by name. The list
/// is the one the maps were painted with: the game's own archive, as long as the `painted_with`
/// types the map counts. Loose files and mod archives do not move it, or one player's files
/// would freeze other water than the next one's.
pub fn ice_type(vfs: &Vfs, painted_with: u32) -> Option<u8> {
    // The game's archives come first, those of mods are mounted after them.
    vfs.archives.iter().find_map(|archive| {
        let mut covers: Vec<&str> = archive
            .files
            .iter()
            .filter_map(|f| {
                let path = f.path.strip_prefix("attrib/").unwrap_or(&f.path);
                path.strip_prefix("type_cover/")?.strip_suffix(".rgd")
            })
            .collect();
        covers.sort_unstable();
        covers.dedup();
        let ice = covers.iter().position(|&stem| stem == "tp_z_ice")?;
        (covers.len() == painted_with as usize)
            .then(|| u8::try_from(ice).ok())
            .flatten()
    })
}

type IceTable = HashMap<String, Arc<PaintedIce>>;

fn with_table<R>(f: impl FnOnce(&mut IceTable) -> R) -> R {
    static TABLE: OnceLock<Mutex<IceTable>> = OnceLock::new();
    f(&mut TABLE
        .get_or_init(Mutex::default)
        .lock()
        .unwrap_or_else(|err| err.into_inner()))
}

/// Where a map's water can freeze: its flooded basins, and the ice painted over water its
/// marks do not reach. One of these answers for a whole grid without asking the tables again.
pub struct FrozenBasins<'a> {
    map: &'a ScenarioMap,
    flooded: WaterMask,
    painted: Option<Arc<PaintedIce>>,
}

impl FrozenBasins<'_> {
    /// Whether the ground at `(x, z)` lies at least `depth_m` under a basin's ice. Paint on a
    /// dry bank, above the nearest water plane, is no ice.
    pub fn at(&self, x: f32, z: f32, depth_m: f32) -> bool {
        self.flooded
            .depth_at(self.map, x, z)
            .is_some_and(|d| d >= depth_m)
            || self.painted.as_ref().is_some_and(|p| p.at(x, z))
                && self
                    .map
                    .water_plane_at(x, z)
                    .is_some_and(|y| y - self.map.heightfield.sample_world(x, z) >= depth_m)
    }
}

impl ScenarioMap {
    /// The ice this scenario paints, `None` for maps that paint none or never came from an
    /// `.sgb`.
    pub fn painted_ice(&self) -> Option<Arc<PaintedIce>> {
        with_table(|table| table.get(&self.vfs_base).cloned())
    }

    /// Attach (or with `None`, clear) the painted ice for this scenario's `vfs_base`. No-op for
    /// an empty base.
    pub fn set_painted_ice(&self, ice: Option<PaintedIce>) {
        if self.vfs_base.is_empty() {
            return;
        }
        with_table(|table| match ice {
            Some(ice) => table.insert(self.vfs_base.clone(), Arc::new(ice)),
            None => table.remove(&self.vfs_base),
        });
    }

    /// Read and attach what the scenario file `sgb` paints as ice.
    pub(crate) fn read_painted_ice(&self, sgb: &[u8], vfs: &Vfs) {
        let size = [self.info.playable_width, self.info.playable_height];
        let ice = ChunkyFile::parse(sgb).ok().and_then(|file| {
            let tcvr = file.find_path(&["SCEN", "GEWD", "SMEG", "WRLD", "WLDI", "TCVR"])?;
            PaintedIce::read(tcvr.data, ice_type(vfs, type_count(tcvr.data)?)?, size)
        });
        self.set_painted_ice(ice);
    }

    /// See [`FrozenBasins`].
    pub fn frozen_basins(&self) -> FrozenBasins<'_> {
        FrozenBasins {
            map: self,
            flooded: self.water_mask(),
            painted: self.painted_ice(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn painted_ice_reads_one_byte_a_metre_from_the_far_end() {
        let mut tcvr = [18u32, 3, 2].map(u32::to_le_bytes).concat();
        tcvr.extend([13, 14, 14, 14, 14, 13]);
        tcvr.extend([14; 6]);
        let ice = PaintedIce::read(&tcvr, 13, [30.0, 20.0]).expect("painted ice");
        assert_eq!(ice.count(), 2);
        // The file's first row lies at relic -Z, the engine's +Z.
        assert!(ice.at(-10.0, 5.0) && ice.at(10.0, -5.0), "{ice:?}");
        assert!(!ice.at(-10.0, -5.0) && !ice.at(0.0, 0.0) && !ice.at(40.0, 5.0));
        assert_eq!(
            PaintedIce::read(&tcvr, 12, [30.0, 20.0]),
            None,
            "none painted"
        );
        assert_eq!(PaintedIce::read(&tcvr[..14], 13, [30.0, 20.0]), None);
    }

    /// A mod's own cover type, before the ice by name, on one player's machine only: the
    /// numbers in the maps are the game's, and the ice is where it was.
    #[test]
    fn live_a_mod_with_a_cover_type_moves_no_ice() {
        let Ok(dir) = poz2_vfs::discover_coh2_install(None) else {
            return;
        };
        let mut vfs = Vfs::mount(&dir, "english").expect("mount");
        let base = vfs
            .iter()
            .filter_map(|e| e.vfs_path.strip_suffix(".sgb"))
            .find(|p| p.ends_with("/4p_rzhev_frontline"))
            .expect("a map with painted ice")
            .to_string();
        let ice = |vfs: &Vfs| {
            let map = ScenarioMap::load_from_vfs(vfs, &format!("{base}.sgb")).expect("map");
            map.painted_ice().expect("painted ice").as_ref().clone()
        };
        let retail = ice(&vfs);
        let root = std::env::temp_dir().join(format!("poz2-type-cover-{}", std::process::id()));
        let types = root.join("attrib/type_cover");
        std::fs::create_dir_all(&types).expect("mod folder");
        std::fs::write(types.join("a_mod_cover.rgd"), b"").expect("mod file");
        let mounted = vfs.mount_loose_dir(&root);
        let modded = ice(&vfs);
        let _ = std::fs::remove_dir_all(&root);
        assert_eq!(mounted, 1);
        assert!(
            modded == retail,
            "{} against {} painted metres",
            modded.count(),
            retail.count()
        );
    }
}
