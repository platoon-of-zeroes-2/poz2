//! What the installed game says the decks of its bridges and piers are: the source of
//! [`poz2_map::decks_table::RETAIL_WALK_DECKS`] (`WALK_DECK_TABLE=1 poz2 ranked-map-audit`) and
//! of the test that checks the table.

use std::collections::BTreeMap;

use poz2_chunky::ChunkyFile;
use poz2_rgd::{RgdFile, RgdValue};
use poz2_vfs::{Vfs, normalize_vfs_path};

/// A deck in its blueprint's own frame (metres): corners, and triangles over them.
#[derive(Debug, Clone, PartialEq)]
pub struct WalkDeck {
    pub vertices: Vec<[f32; 3]>,
    pub indices: Vec<u16>,
}

/// Whether the blueprint at `vfs_path` is a bridge or a pier units walk over. The other
/// blueprints with a `walkable_surface_ext` are stairs, ramps and floors inside set pieces.
fn in_scope(vfs_path: &str) -> bool {
    let Some(prop) = vfs_path.strip_prefix("attrib/ebps/environment/art_ambient/") else {
        return false;
    };
    prop.ends_with(".rgd")
        && (prop.starts_with("bridges/") || prop.starts_with("objects/industrial/wood/wooden_pier"))
}

/// The meshes of a `.dgm` (`FOLD MSHL`): in every `DATA BMSH` a `u32` count of corners and of
/// indices, the corners, and the indices as `u16`.
fn read_mesh(dgm: &[u8]) -> Option<WalkDeck> {
    let file = ChunkyFile::parse(dgm).ok()?;
    let list = file.chunks.iter().find(|c| c.id_str() == "MSHL")?;
    let mut deck = WalkDeck {
        vertices: Vec::new(),
        indices: Vec::new(),
    };
    for mesh in list.children.iter().filter(|c| c.id_str() == "BMSH") {
        let word = |at: usize| {
            Some(u32::from_le_bytes(
                mesh.data.get(at..at + 4)?.try_into().ok()?,
            ))
        };
        let (corners, count) = (word(0)? as usize, word(4)? as usize);
        let first = u16::try_from(deck.vertices.len()).ok()?;
        for v in 0..corners {
            let at = |k: usize| word(8 + v * 12 + k * 4).map(f32::from_bits);
            // A tenth of a millimetre is more than enough for a deck.
            let round = |m: f32| (m * 10_000.0).round() / 10_000.0 + 0.0;
            deck.vertices
                .push([round(at(0)?), round(at(1)?), round(at(2)?)]);
        }
        let start = 8 + corners * 12;
        for i in 0..count {
            let at = start + i * 2;
            let index = u16::from_le_bytes(mesh.data.get(at..at + 2)?.try_into().ok()?);
            deck.indices.push(first + index);
        }
    }
    (deck.indices.len() >= 3).then_some(deck)
}

/// Every deck of the installed game, by blueprint stem:
/// `walkable_surface_ext/animator_dgm_name` names its mesh.
pub fn retail_walk_decks(vfs: &Vfs) -> BTreeMap<String, WalkDeck> {
    let mut decks = BTreeMap::new();
    for e in vfs.iter().filter(|e| in_scope(&e.vfs_path)) {
        let Some(rgd) = vfs
            .read(&e.vfs_path)
            .ok()
            .and_then(|b| RgdFile::parse(&b).ok())
        else {
            continue;
        };
        let Some(mesh) = rgd
            .root
            .get_path(&["walkable_surface_ext", "animator_dgm_name"])
            .and_then(RgdValue::as_str)
        else {
            continue;
        };
        let path = normalize_vfs_path(&format!("data/art/{mesh}.dgm"));
        let Some(deck) = vfs.read(&path).ok().and_then(|b| read_mesh(&b)) else {
            eprintln!("{}: no mesh at {path}", e.vfs_path);
            continue;
        };
        let stem = poz2_map::walls::prop_stem(&e.vfs_path);
        if let Some(other) = decks.insert(stem.clone(), deck.clone())
            && other != deck
        {
            eprintln!("CONFLICT {stem}: two blueprints with other decks");
        }
    }
    decks
}

/// Print the source rows of the table.
pub fn print_table(vfs: &Vfs) {
    let decks = retail_walk_decks(vfs);
    for (stem, deck) in &decks {
        println!(
            "    RetailWalkDeck {{ stem: {stem:?}, vertices: &{:?}, indices: &{:?} }},",
            deck.vertices, deck.indices
        );
    }
    eprintln!("{} decks", decks.len());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn live_walk_deck_table_matches_the_archive() {
        let Some(vfs) = poz2_vfs::discover_coh2_install(None)
            .ok()
            .and_then(|dir| Vfs::mount(&dir, "english").ok())
        else {
            return;
        };
        let retail = retail_walk_decks(&vfs);
        let table = poz2_map::decks_table::RETAIL_WALK_DECKS;
        assert_eq!(
            table.iter().map(|r| r.stem).collect::<Vec<_>>(),
            retail.keys().map(String::as_str).collect::<Vec<_>>()
        );
        for (row, deck) in table.iter().zip(retail.values()) {
            assert_eq!(row.vertices, deck.vertices, "{}", row.stem);
            assert_eq!(row.indices, deck.indices, "{}", row.stem);
        }
    }
}
