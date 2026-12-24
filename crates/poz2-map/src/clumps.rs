//! Milestone 80 (BUG-460): dense tree clumps against standalone trees.
//!
//! Retail has two kinds of tree prop. A **clump** (`grove_*`, `pine_grove_*`) is one
//! blueprint drawn as a stand of trees: a simbox up to 24 x 14 m, `impass_ext` crush flags
//! 1 1 1 (nothing drives through), sight and shots blocked. A **standalone tree**
//! (`pine_m_01`, `oak_s_02`, ...) is a trunk with its own crush tier
//! ([`crate::crush::RETAIL_PROP_CRUSH`]).
//!
//! The name rules of [`crate::classify_cover_prop`] knew a clump only as "has pine / birch
//! in its name" and gave it a single trunk's 1.8 m box with 400 hitpoints: a tank drove
//! through the rest of the wood, and two shells took the whole stand off the map, sight
//! blocker included. A clump now closes retail's own box to everyone and nothing removes it.

use crate::{CrushTier, PlacedEntity, RetailSolidProp, SolidFootprint, retail_solid_prop};

/// How far (m) past a clump's box its Light cover reaches: the men at the edge of the wood.
pub const CLUMP_COVER_SKIRT_M: f32 = 1.5;

/// Whether `ebp_name` is a stand of trees rather than one trunk: the retail `grove_*` and
/// `pine_grove_*` blueprints that close the ground under their box.
pub fn is_dense_tree_clump(ebp_name: &str) -> bool {
    dense_clump_prop(ebp_name).is_some()
}

/// The box a dense tree clump closes to every unit, forever (`hp` 0 = no blast removes it).
pub fn dense_clump_prop(ebp_name: &str) -> Option<RetailSolidProp> {
    let stem = crate::walls::prop_stem(ebp_name);
    if !(stem.starts_with("grove_") || stem.contains("_grove_")) {
        return None;
    }
    if let Some(row) = retail_solid_prop(ebp_name) {
        return (row.tier == CrushTier::Uncrushable).then_some(RetailSolidProp { hp: 0.0, ..row });
    }
    // The clumps the name rules count as cover are not in the solid table; their simbox is
    // in the sight table.
    let i = crate::RETAIL_SIGHT_BLOCKERS
        .binary_search_by(|row| row.0.cmp(stem.as_str()))
        .ok()?;
    let (stem, half_x, half_z, off_x, off_z) = crate::RETAIL_SIGHT_BLOCKERS[i];
    Some(RetailSolidProp {
        stem,
        half_x,
        half_z,
        off_x,
        off_z,
        half_height: 5.0,
        tier: CrushTier::Uncrushable,
        hp: 0.0,
        shot_blocking: true,
        sight_blocking: true,
    })
}

/// The box `ent` closes when it is a dense tree clump, in the world.
pub fn dense_clump_footprint(ent: &PlacedEntity) -> Option<SolidFootprint> {
    dense_clump_prop(&ent.ebp_name).map(|p| p.footprint(ent))
}

/// What stands on the nav grid for `ebp_name`: a dense clump, or the retail solid prop.
pub fn standing_solid_prop(ebp_name: &str) -> Option<RetailSolidProp> {
    dense_clump_prop(ebp_name).or_else(|| retail_solid_prop(ebp_name))
}

#[cfg(test)]
mod tests {
    use super::*;

    const CLUMPS: [&str; 10] = [
        "grove_pine_l_01",
        "grove_pine_l_01_winter",
        "grove_pine_l_03",
        "grove_birch_l_01",
        "grove_l_02",
        "grove_simple_01",
        "grove_bramble_winter_01",
        "grove_s_cluster_spring",
        "pine_grove_thick_01",
        "pine_grove_sparse_01_winter",
    ];

    #[test]
    fn clumps_are_uncrushable_and_have_no_hitpoints_to_lose() {
        for n in CLUMPS {
            let p = dense_clump_prop(n).unwrap_or_else(|| panic!("{n}"));
            assert_eq!((p.tier, p.hp), (CrushTier::Uncrushable, 0.0), "{n}");
            assert!(!p.tier.crushed_by(CrushTier::Heavy), "{n}");
            assert!(p.sight_blocking && p.shot_blocking, "{n}");
            assert!(p.half_x.max(p.half_z) >= 3.5, "{n}: a stand, not a trunk");
            assert!(is_dense_tree_clump(&format!(
                "ebps\\environment\\art_ambient\\objects\\vegetation\\{n}"
            )));
        }
    }

    #[test]
    fn standalone_trees_are_not_clumps() {
        for n in [
            "pine_m_01",
            "pine_s_01",
            "oak_m_01",
            "birch_m_01",
            "pine_l_01",
        ] {
            assert!(!is_dense_tree_clump(n), "{n}");
        }
    }
}
