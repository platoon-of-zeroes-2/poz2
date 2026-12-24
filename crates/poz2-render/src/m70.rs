//! Milestone 70 Lane B: the render and UI half of the M70 playtest fixes.
//!
//! - BUG-295: weapon upgrade silhouettes docked in a tray that is part of the squad
//!   banner's shield, one per weapon, redrawn crisp white with a thin dark outline.
//! - BUG-296: what a team weapon's crew is doing with it, for the firing arc and the
//!   gunner's seat.

use bevy::math::Vec2;
use poz2_sim::m68::AtGunPhase;
use poz2_sim::{Squad, SquadRole};

// =======================================================================================
// BUG-296: team weapon phases
// =======================================================================================

/// What the crew of a machine gun, AT gun or mortar is doing with it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TeamWeaponPhase {
    /// Walking, retreating, wheeling a gun round, or carrying it.
    Mobile,
    /// Taking the weapon off its mount before a move.
    TearingDown,
    /// Standing at the new position and getting the weapon down.
    SettingUp,
    /// On its mount, ready to fire.
    SetUp,
}

/// Speed (m/s) above which a team weapon counts as walking.
const TEAM_WEAPON_WALK_SPEED: f32 = 0.05;

/// The [`TeamWeaponPhase`] of `sq`, from the sim's pack-up timer, orders and setup. An AT
/// gun follows `Squad::at_gun_motion_state`, whose carriage also wheels round on the spot
/// with its trails up before the crew drops them.
pub fn team_weapon_phase(sq: &Squad) -> TeamWeaponPhase {
    if sq.packup_timer_secs > 0.0 {
        return TeamWeaponPhase::TearingDown;
    }
    if sq.retreating || sq.target_pos.is_some() || sq.cur_speed > TEAM_WEAPON_WALK_SPEED {
        return TeamWeaponPhase::Mobile;
    }
    if sq.is_deployed() {
        return TeamWeaponPhase::SetUp;
    }
    let wheeling = sq.at_gun_motion_state().is_some_and(|g| g.phase == AtGunPhase::Mobile && g.carriage_pivoting);
    if wheeling { TeamWeaponPhase::Mobile } else { TeamWeaponPhase::SettingUp }
}

/// BUG-296: whether the firing arc of a team weapon may draw on the weapon itself: while it
/// is being set up and once it is set up, never during teardown or a walk. Mortars have no
/// arc, only range rings, which stay readable on the move.
pub fn team_weapon_arc_live(sq: &Squad) -> bool {
    !matches!(sq.role, SquadRole::MachineGun | SquadRole::AtGun)
        || matches!(team_weapon_phase(sq), TeamWeaponPhase::SettingUp | TeamWeaponPhase::SetUp)
}

/// `(left, forward)` of a body facing `yaw`, as a world `(x, z)` offset (the sim's sense:
/// forward is `(sin yaw, cos yaw)`).
pub fn body_to_world(local: Vec2, yaw: f32) -> Vec2 {
    let (s, c) = yaw.sin_cos();
    Vec2::new(local.x * c + local.y * s, -local.x * s + local.y * c)
}

// =======================================================================================
// BUG-295: the banner's weapon tray
// =======================================================================================

/// Drawn size (UI px) of the banner's shield.
pub const BANNER_SHIELD_PX: Vec2 = Vec2::new(32.0, 42.0);
/// Padding round the silhouettes inside the tray, its border, and the gap between them.
pub const TRAY_PAD_PX: f32 = 1.0;
pub const TRAY_BORDER_PX: f32 = 1.0;
pub const TRAY_ROW_GAP_PX: f32 = 1.0;
/// Top of the tray from the shield's top. The retail `SquadDecorator` movie draws its
/// 48 x 16 weapon icon 49 px down a 40 x 56 shield, over the shield's lower point; at this
/// banner's size that is 36.75 px.
pub const TRAY_TOP_PX: f32 = 36.0;

/// The tray's rectangle from the shield's top-left corner (`(left, top)`, `(width,
/// height)`) with `n` weapons in it; `None` with no weapon, so a plain squad has no tray.
pub fn weapon_tray_rect(n: usize) -> Option<(Vec2, Vec2)> {
    if n == 0 {
        return None;
    }
    let (w, h) = crate::m68_lane_c::OVERHEAD_WEAPON_ICON_PX;
    let edge = 2.0 * (TRAY_PAD_PX + TRAY_BORDER_PX);
    let size = Vec2::new(w + edge, h * n as f32 + TRAY_ROW_GAP_PX * (n - 1) as f32 + edge);
    Some((Vec2::new((BANNER_SHIELD_PX.x - size.x) * 0.5, TRAY_TOP_PX), size))
}

/// How far a banner with `n` weapons rises so its tray never covers the soldier under it.
pub fn weapon_tray_lift_px(n: usize) -> f32 {
    weapon_tray_rect(n).map_or(0.0, |(at, size)| (at.y + size.y - BANNER_SHIELD_PX.y).max(0.0))
}

/// One weapon under several retail icons: the army's kit icon and the slot weapon's own
/// name can pick different ones, which drew the same gun twice on the banner.
pub fn silhouette_family(icon: &str) -> &str {
    let has = |k: &str| icon.contains(k);
    if has("flamethrower") {
        "flamethrower"
    } else if has("mp44") {
        "mp44"
    } else if has("mg42") {
        "mg42"
    } else if has("m1918") || has("bar_") || icon.ends_with("_bar") {
        "bar"
    } else if has("ppsh") {
        "ppsh"
    } else if has("gewehr43") {
        "gewehr43"
    } else if has("vickers") {
        "vickers"
    } else if has("bazooka") {
        "bazooka"
    } else {
        icon
    }
}

/// `UiIconBank` key of the crisp banner copy of weapon silhouette `icon`.
pub fn banner_icon_key(icon: &str) -> String {
    format!("{icon}#banner")
}

/// Whether the banner draws its own copy of `icon` ([`crisp_silhouette`]).
pub fn is_weapon_silhouette(icon: &str) -> bool {
    icon.starts_with("Icons_weapons_")
}

/// Alpha above which a silhouette pixel is the weapon or its outline. The MG42, PTRS and
/// minesweeper art adds a soft shadow at alpha 128 round the outline, which is neither.
const SILHOUETTE_SOLID_ALPHA: u8 = 160;

/// Redraw a retail weapon silhouette (RGBA8) for banner size: white inside, one dark pixel
/// round the edge. The retail art is a thin white core in a two pixel near-black outline,
/// meant for its native 48 x 16; scaled down, the outline swallowed the core and the gun
/// read as a dark smudge. Inner detail (the MG42's barrel slots) stays as light grey.
pub fn crisp_silhouette(rgba: &[u8], width: u32, height: u32) -> Vec<u8> {
    let (w, h) = (width as i32, height as i32);
    let mut out = rgba.to_vec();
    if rgba.len() != (w * h * 4) as usize {
        return out;
    }
    let solid = |x: i32, y: i32| {
        x >= 0 && y >= 0 && x < w && y < h && rgba[((y * w + x) * 4 + 3) as usize] > SILHOUETTE_SOLID_ALPHA
    };
    for y in 0..h {
        for x in 0..w {
            let i = ((y * w + x) * 4) as usize;
            if rgba[i + 3] == 0 {
                continue;
            }
            let lum = (rgba[i] as f32 + rgba[i + 1] as f32 + rgba[i + 2] as f32) / (3.0 * 255.0);
            let inside = solid(x, y) && solid(x - 1, y) && solid(x + 1, y) && solid(x, y - 1) && solid(x, y + 1);
            // A core pixel the art itself draws white is gun even on the edge (the Bren's
            // one pixel bipod); everything else on the edge is outline.
            let v = if inside {
                0.70 + 0.30 * (lum * 1.6).min(1.0)
            } else if lum > 0.55 {
                0.95
            } else {
                0.05
            };
            let v = (v * 255.0).round() as u8;
            out[i..i + 3].copy_from_slice(&[v, v, v]);
        }
    }
    out
}
