//! The retail camera's constants.
//!
//! * the camera: `data/camera.lua` (there is no `attrib/camera` blueprint in the
//!   archives): `DistMax=38`, `DistMin=1`, `DistMinGround=2`, `FieldOfView=59`,
//!   `DefaultHeight=38`, `DefaultDeclination=40`, `DeclAbove=80`, `DeclBelow=1`,
//!   `DefaultAngle=-45`.
//!
//! Retail numbers come from `AttribArchive.sga`, patch 4.0.24336.0.

use poz2_map::portable_math::PortableMath;
use std::collections::BTreeMap;

// ---------------------------------------------------------------------------------------
// 3. Retail camera
// ---------------------------------------------------------------------------------------

/// `data/camera.lua` `DistMin`: the closest zoom (m) when focused on an entity.
pub const RETAIL_CAMERA_DIST_MIN_M: f32 = 1.0;
/// `DistMinGround`: the closest zoom (m) when focused on the terrain.
pub const RETAIL_CAMERA_DIST_MIN_GROUND_M: f32 = 2.0;
/// `DistMax`: the retail default maximum zoom distance (m), eye to focus point.
pub const RETAIL_CAMERA_DIST_MAX_M: f32 = 38.0;
/// `DefaultHeight`: the zoom a match starts at (m), the same as the maximum.
pub const RETAIL_CAMERA_DEFAULT_DIST_M: f32 = 38.0;
/// `FieldOfView` (degrees; read as the vertical angle).
pub const RETAIL_CAMERA_FOV_DEG: f32 = 59.0;
/// `DefaultDeclination`: degrees above the ground the camera looks down from at start.
pub const RETAIL_CAMERA_DEFAULT_DECLINATION_DEG: f32 = 40.0;
/// `DeclAbove`: the steepest declination the player can tilt to (degrees).
pub const RETAIL_CAMERA_DECL_ABOVE_DEG: f32 = 80.0;
/// `DeclBelow`: the flattest declination (degrees).
pub const RETAIL_CAMERA_DECL_BELOW_DEG: f32 = 1.0;
/// `DefaultAngle`: the starting heading (degrees).
pub const RETAIL_CAMERA_DEFAULT_HEADING_DEG: f32 = -45.0;
/// The maximum zoom with Options → "Extended Camera Zoom" on (m, at the retail field of
/// view): 68 m frames the same ground as poz2's old 92 m ceiling at a 45° lens, so
/// players used to the old height keep it.
pub const EXTENDED_CAMERA_DIST_MAX_M: f32 = 68.0;

/// The camera keys of `data/camera.lua` that the constants above pin.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RetailCameraConfig {
    pub dist_min: f32,
    pub dist_min_ground: f32,
    pub dist_max: f32,
    pub default_height: f32,
    pub fov_deg: f32,
    pub default_declination_deg: f32,
    pub decl_above_deg: f32,
    pub decl_below_deg: f32,
    pub default_heading_deg: f32,
}

impl RetailCameraConfig {
    /// The constants above.
    pub const RETAIL: RetailCameraConfig = RetailCameraConfig {
        dist_min: RETAIL_CAMERA_DIST_MIN_M,
        dist_min_ground: RETAIL_CAMERA_DIST_MIN_GROUND_M,
        dist_max: RETAIL_CAMERA_DIST_MAX_M,
        default_height: RETAIL_CAMERA_DEFAULT_DIST_M,
        fov_deg: RETAIL_CAMERA_FOV_DEG,
        default_declination_deg: RETAIL_CAMERA_DEFAULT_DECLINATION_DEG,
        decl_above_deg: RETAIL_CAMERA_DECL_ABOVE_DEG,
        decl_below_deg: RETAIL_CAMERA_DECL_BELOW_DEG,
        default_heading_deg: RETAIL_CAMERA_DEFAULT_HEADING_DEG,
    };

    /// Read `key=value` lines of a retail camera Lua file (comments after `--` ignored).
    /// `None` when a key is missing.
    pub fn parse_lua(text: &str) -> Option<Self> {
        let mut vals: BTreeMap<String, f32> = BTreeMap::new();
        for line in text.lines() {
            let line = line.split("--").next().unwrap_or("").trim();
            let Some((k, v)) = line.split_once('=') else {
                continue;
            };
            if let Ok(v) = v.trim().parse::<f32>() {
                vals.insert(k.trim().to_string(), v);
            }
        }
        let g = |k: &str| vals.get(k).copied();
        Some(Self {
            dist_min: g("DistMin")?,
            dist_min_ground: g("DistMinGround")?,
            dist_max: g("DistMax")?,
            default_height: g("DefaultHeight")?,
            fov_deg: g("FieldOfView")?,
            default_declination_deg: g("DefaultDeclination")?,
            decl_above_deg: g("DeclAbove")?,
            decl_below_deg: g("DeclBelow")?,
            default_heading_deg: g("DefaultAngle")?,
        })
    }

    /// `data/camera.lua` from the mounted archives.
    pub fn load_from_vfs(vfs: &poz2_vfs::Vfs) -> Option<Self> {
        let bytes = vfs.read("data/camera.lua").ok()?;
        Self::parse_lua(&String::from_utf8_lossy(&bytes))
    }
}

/// The eye distance at a `render_vfov_deg` lens that frames the same ground as
/// `retail_dist_m` at the retail [`RETAIL_CAMERA_FOV_DEG`] (38 m retail is about 52 m at
/// a 45° lens).
pub fn camera_distance_for_fov(retail_dist_m: f32, render_vfov_deg: f32) -> f32 {
    let half = |deg: f32| (deg.to_radians() * 0.5).ptan().max(1e-4);
    retail_dist_m * half(RETAIL_CAMERA_FOV_DEG) / half(render_vfov_deg)
}
