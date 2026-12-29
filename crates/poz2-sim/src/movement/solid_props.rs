//! Milestone 64c (BUG-219): retail solid map props in the passability grid.
//!
//! Retail closes the ground under every prop with `impass_ext/land`. Until this milestone
//! the sim knew the wall pieces ([`poz2_map::walls`]), the houses and the cover props, and
//! let soldiers and tanks through the rest: the map maker's invisible `movement_blocker`
//! boxes, barbed wire, tree groves, boulders, ruins, lamp posts.
//!
//! * [`poz2_map::solids`] is the table of those blueprints (simbox, offset, who is
//!   stopped, hitpoints).
//! * [`crate::NavGrid`] stands each placed one on the grid as a [`crate::NavSolid`]: an
//!   exact box for soldiers, and for vehicles the sim cells that hold a retail
//!   passability cell the box closes.
//! * [`crate::SimWorld::crush_props_under`] and [`crate::SimWorld::terrain_blast`] take
//!   them off again: a hull heavy enough flattens the prop, a blast wears its hitpoints.
//!
//! This module holds the one rule that says what a table row is, shared by the table's
//! generator (`M64C_SOLID_TABLE=1 poz2 ranked-map-audit`) and the test that checks the
//! table against the installed game.

use poz2_map::CrushTier;
use poz2_rgd::{RgdTable, RgdValue};

/// What a retail blueprint says its [`poz2_map::RETAIL_SOLID_PROPS`] row is.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SolidRowFacts {
    pub half_x: f32,
    pub half_z: f32,
    pub off_x: f32,
    pub off_z: f32,
    pub half_height: f32,
    pub tier: CrushTier,
    pub hp: f32,
    pub shot_blocking: bool,
    pub sight_blocking: bool,
}

/// Why a blueprint that closes the ground has no row in the solid table.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum SolidSkip {
    /// A row of [`poz2_map::RETAIL_WALL_PROPS`] that another rule stands on the grid:
    /// `vaultable_ext`, or `wall_ext` on a cover prop. A pipe, a container or a crane has
    /// `wall_ext` too and gives no cover; it is a solid prop like any other (issue #133).
    Wall,
    /// `hold_ext/num_slots`: a garrisonable house.
    House,
    /// `strategic_point_ext`: a capture point; the flag's keep-out ring stands in for it.
    Point,
    /// A bridge span ([`crate::construction::bridges::retail_bridge`]).
    Bridge,
    /// A cover prop ([`poz2_map::classify_cover_prop`]).
    Cover,
    /// The simbox has no width or no depth.
    NoBox,
}

impl SolidSkip {
    pub fn label(self) -> &'static str {
        match self {
            SolidSkip::Wall => "wall",
            SolidSkip::House => "house",
            SolidSkip::Point => "point",
            SolidSkip::Bridge => "bridge",
            SolidSkip::Cover => "cover",
            SolidSkip::NoBox => "no box",
        }
    }
}

fn num(root: &RgdTable, path: &[&str]) -> f32 {
    root.get_path(path)
        .and_then(|v| v.as_f32().or_else(|| v.as_i32().map(|n| n as f32)))
        .unwrap_or(0.0)
}

fn flag(root: &RgdTable, path: &[&str]) -> bool {
    root.get_path(path)
        .and_then(RgdValue::as_bool)
        .unwrap_or(false)
}

/// Round to the table's three decimals.
fn milli(v: f32) -> f32 {
    (v * 1000.0).round() / 1000.0
}

/// What [`retail_solid_verdict`] makes of a blueprint that closes the ground.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum SolidVerdict {
    /// A row of the solid table.
    Row(SolidRowFacts),
    /// Another rule already stands it on the grid, or it has no box.
    Covered(SolidSkip),
    /// `impass_ext` crush flags (light, medium, heavy) off the retail ladder.
    OddFlags([bool; 3]),
}

/// Whether the solid table answers for the blueprint at `vfs_path`: all of
/// `attrib/ebps/environment/**` and `attrib/ebps/gameplay/**`, and the one prop of
/// `attrib/ebps/props/` that stands on a ranked map. The rest of that folder are the crates
/// that commanders and transports drop, which the sim keeps as supply crates.
pub fn in_solid_table_scope(vfs_path: &str) -> bool {
    vfs_path.ends_with(".rgd")
        && (vfs_path.starts_with("attrib/ebps/environment/")
            || vfs_path.starts_with("attrib/ebps/gameplay/")
            || vfs_path == "attrib/ebps/props/supply_drop_medical_supplies.rgd")
}

/// The solid-table verdict for one blueprint [`in_solid_table_scope`]: `None` when it does
/// not close the ground (`impass_ext/land` unset), else its row or the rule that already
/// covers it. `folder` is the blueprint's art folder
/// ([`poz2_map::EbpFolderIndex::folder_of`]).
///
/// The crush tier is the `impass_ext` flag ladder (`light_crush`, `medium_crush`,
/// `heavy_crush`: set means that crusher class is stopped).
pub fn retail_solid_verdict(
    stem: &str,
    root: &RgdTable,
    folder: Option<&str>,
) -> Option<SolidVerdict> {
    if !flag(root, &["impass_ext", "land"]) {
        return None;
    }
    let half_x = num(root, &["entity_blueprint_ext", "simbox", "scale", "x"]);
    let half_z = num(root, &["entity_blueprint_ext", "simbox", "scale", "z"]);
    let is_cover = poz2_map::classify_cover_prop(stem, folder).is_some();
    let skip = if root.get("vaultable_ext").is_some() || (root.get("wall_ext").is_some() && is_cover) {
        Some(SolidSkip::Wall)
    } else if root.get_path(&["hold_ext", "num_slots"]).is_some() {
        Some(SolidSkip::House)
    } else if root.get("strategic_point_ext").is_some() {
        Some(SolidSkip::Point)
    } else if crate::construction::bridges::retail_bridge(stem).is_some() {
        Some(SolidSkip::Bridge)
    } else if is_cover {
        Some(SolidSkip::Cover)
    } else if half_x <= 0.0 || half_z <= 0.0 {
        Some(SolidSkip::NoBox)
    } else {
        None
    };
    if let Some(skip) = skip {
        return Some(SolidVerdict::Covered(skip));
    }
    let flags =
        ["light_crush", "medium_crush", "heavy_crush"].map(|k| flag(root, &["impass_ext", k]));
    let tier = match flags {
        [false, false, false] => CrushTier::Light,
        [true, false, false] => CrushTier::Medium,
        [true, true, false] => CrushTier::Heavy,
        [true, true, true] => CrushTier::Uncrushable,
        _ => return Some(SolidVerdict::OddFlags(flags)),
    };
    // A blast opens the ground only when the prop can die and leaves the path map then.
    let mortal = root.get("health_ext").is_some()
        && !flag(root, &["health_ext", "is_invincible"])
        && flag(root, &["health_ext", "remove_from_pathfinding_on_death"]);
    let sight = root
        .get_path(&["line_of_sight_ext", "does_block_line_of_sight"])
        .and_then(RgdValue::as_str)
        .is_some_and(|s| s.eq_ignore_ascii_case("always"));
    Some(SolidVerdict::Row(SolidRowFacts {
        half_x: milli(half_x),
        half_z: milli(half_z),
        off_x: milli(num(
            root,
            &["entity_blueprint_ext", "simbox", "offset", "x"],
        )),
        off_z: milli(num(
            root,
            &["entity_blueprint_ext", "simbox", "offset", "z"],
        )),
        half_height: milli(num(root, &["entity_blueprint_ext", "simbox", "scale", "y"])),
        tier,
        hp: if mortal {
            num(root, &["health_ext", "hitpoints"])
        } else {
            0.0
        },
        shot_blocking: flag(root, &["line_of_sight_ext", "is_shot_blocking"]),
        sight_blocking: sight,
    }))
}

/// One [`poz2_map::RETAIL_SOLID_PROPS`] source line for `stem`.
pub fn solid_row_source(stem: &str, f: &SolidRowFacts) -> String {
    format!(
        "    (\"{stem}\", {:?}, {:?}, {:?}, {:?}, {:?}, CrushTier::{:?}, {:?}, {}, {}),",
        f.half_x,
        f.half_z,
        f.off_x,
        f.off_z,
        f.half_height,
        f.tier,
        f.hp,
        f.shot_blocking,
        f.sight_blocking
    )
}
