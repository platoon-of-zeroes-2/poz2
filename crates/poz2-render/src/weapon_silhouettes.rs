//! The weapon silhouettes on a squad's banner.
//!
//! - BUG-258: the retail white silhouettes (`Icons_weapons_*`), one for each weapon upgrade or
//!   picked-up weapon.
//! - BUG-295: they are docked in a tray that is part of the banner's shield, one per weapon,
//!   redrawn crisp white with a thin dark outline. Nothing is drawn behind or round them.

use bevy::math::Vec2;
use poz2_sim::{Faction, SquadUpgrade};

/// Every retail white weapon silhouette in the live `coh2ui.gfx` (`Icons_weapons_*`, 50
/// symbols, each a 48 x 16 sub-image of the HUD atlas), inventoried from patch
/// 4.0.24336.0.
pub const RETAIL_WEAPON_SILHOUETTES: [&str; 50] = [
    "Icons_weapons_blow_torch",
    "Icons_weapons_churchill_crocodile",
    "Icons_weapons_dshk_hmg",
    "Icons_weapons_fg_42_lmg",
    "Icons_weapons_hetzer_flamethrower",
    "Icons_weapons_improved_fortification",
    "Icons_weapons_indicator_land_mattress_empty",
    "Icons_weapons_m1_thompson_sub_machine_gun",
    "Icons_weapons_m2_flamethrower",
    "Icons_weapons_m2hb_pintle",
    "Icons_weapons_mp40_weapon",
    "Icons_weapons_mp44_volk",
    "Icons_weapons_pickup_intelligence",
    "Icons_weapons_ppsh41",
    "Icons_weapons_ppsh_41",
    "Icons_weapons_smg_mp44_infrared",
    "Icons_weapons_svt40",
    "Icons_weapons_svt_weapon",
    "Icons_weapons_tank_flamethrower",
    "Icons_weapons_tank_kwk",
    "Icons_weapons_tank_mg42",
    "Icons_weapons_tank_quad",
    "Icons_weapons_tank_vision",
    "Icons_weapons_weapon_bar",
    "Icons_weapons_weapon_boys_at_gun",
    "Icons_weapons_weapon_bren",
    "Icons_weapons_weapon_dp_28_lmg",
    "Icons_weapons_weapon_empty_mattress",
    "Icons_weapons_weapon_firefly_tulip_rocket",
    "Icons_weapons_weapon_flamethrower",
    "Icons_weapons_weapon_gewehr43",
    "Icons_weapons_weapon_gewehr43_noscope",
    "Icons_weapons_weapon_kv_8_flamethrower",
    "Icons_weapons_weapon_lmg_mg34",
    "Icons_weapons_weapon_m1918a2_browning",
    "Icons_weapons_weapon_m1919a6",
    "Icons_weapons_weapon_m9_bazooka",
    "Icons_weapons_weapon_mg42",
    "Icons_weapons_weapon_minesweeper",
    "Icons_weapons_weapon_mp40",
    "Icons_weapons_weapon_mp44",
    "Icons_weapons_weapon_panzerfaust",
    "Icons_weapons_weapon_panzerschreck",
    "Icons_weapons_weapon_piat",
    "Icons_weapons_weapon_pps",
    "Icons_weapons_weapon_ptrs",
    "Icons_weapons_weapon_rifle_grenadier",
    "Icons_weapons_weapon_roks_3_flamethrower",
    "Icons_weapons_weapon_vickers_lmg",
    "Icons_weapons_weapon_wrench",
];

/// M75 (BUG-426, JD: "slightly smaller"): the tray's silhouettes are drawn at this share of
/// the retail icon-to-shield proportion.
pub const OVERHEAD_WEAPON_ICON_SHRINK: f32 = 0.85;
/// Drawn size (UI px) of one overhead weapon silhouette. BUG-295: the retail 48 x 16 icon at
/// 3:1, docked under the shield; at the retail 1.2 shield widths it crowded the banner, so
/// M75 draws it [`OVERHEAD_WEAPON_ICON_SHRINK`] of that (about 1.02 shield widths).
pub const OVERHEAD_WEAPON_ICON_PX: (f32, f32) =
    (39.0 * OVERHEAD_WEAPON_ICON_SHRINK, 13.0 * OVERHEAD_WEAPON_ICON_SHRINK);
/// Most weapon silhouettes stacked in one squad banner's tray.
pub const OVERHEAD_WEAPON_SLOTS: usize = 3;

/// The retail weapon silhouette of a squad weapon upgrade, or `None` for an upgrade that
/// is no hand weapon (seven-man squad, Quad .50 half-track package, ambush camouflage).
pub fn upgrade_weapon_silhouette(faction: Faction, upgrade: SquadUpgrade) -> Option<&'static str> {
    Some(match upgrade {
        SquadUpgrade::SevenMan | SquadUpgrade::QuadFifty | SquadUpgrade::AmbushCamo => return None,
        SquadUpgrade::MineSweeper => "Icons_weapons_weapon_minesweeper",
        SquadUpgrade::Flamethrower => match faction {
            Faction::Soviet => "Icons_weapons_weapon_roks_3_flamethrower",
            Faction::Wehrmacht | Faction::Okw => "Icons_weapons_weapon_flamethrower",
            Faction::UsForces | Faction::British => "Icons_weapons_m2_flamethrower",
        },
        SquadUpgrade::Ptrs => "Icons_weapons_weapon_ptrs",
        SquadUpgrade::Dp28 => "Icons_weapons_weapon_dp_28_lmg",
        SquadUpgrade::Mg42Lmg => "Icons_weapons_weapon_mg42",
        SquadUpgrade::Panzerschreck => "Icons_weapons_weapon_panzerschreck",
        SquadUpgrade::Bar => "Icons_weapons_weapon_m1918a2_browning",
        SquadUpgrade::Bazooka => "Icons_weapons_weapon_m9_bazooka",
        SquadUpgrade::Stg44 => match faction {
            Faction::Okw => "Icons_weapons_mp44_volk",
            _ => "Icons_weapons_weapon_mp44",
        },
        SquadUpgrade::Bren => "Icons_weapons_weapon_bren",
        SquadUpgrade::Piat => "Icons_weapons_weapon_piat",
    })
}

/// The retail weapon silhouette of a slot weapon by its retail weapon name (picked-up
/// weapons and commander upgrades carry no [`SquadUpgrade`]).
pub fn weapon_name_silhouette(name: &str) -> Option<&'static str> {
    let n = name.to_ascii_lowercase();
    let has = |k: &[&str]| k.iter().any(|k| n.contains(k));
    Some(if has(&["minesweeper", "mine_sweeper", "mine_detector"]) {
        "Icons_weapons_weapon_minesweeper"
    } else if has(&["roks"]) {
        "Icons_weapons_weapon_roks_3_flamethrower"
    } else if has(&["m2_flame", "m2flame", "aef_flame", "lifebuoy", "wasp"]) {
        "Icons_weapons_m2_flamethrower"
    } else if has(&["flame"]) {
        "Icons_weapons_weapon_flamethrower"
    } else if has(&["mg34", "mg_34"]) {
        "Icons_weapons_weapon_lmg_mg34"
    } else if has(&["mg42", "mg_42", "lmg42"]) {
        "Icons_weapons_weapon_mg42"
    } else if has(&["dp-28", "dp_28", "dp28"]) {
        "Icons_weapons_weapon_dp_28_lmg"
    } else if has(&["bren"]) {
        "Icons_weapons_weapon_bren"
    } else if has(&["vickers"]) {
        "Icons_weapons_weapon_vickers_lmg"
    } else if has(&["m1919"]) {
        "Icons_weapons_weapon_m1919a6"
    } else if has(&["bar_", "_bar", "m1918", "browning_automatic"]) {
        "Icons_weapons_weapon_m1918a2_browning"
    } else if has(&["fg42", "fg_42", "fg-42"]) {
        "Icons_weapons_fg_42_lmg"
    } else if has(&["bazooka", "m9_"]) {
        "Icons_weapons_weapon_m9_bazooka"
    } else if has(&["schreck"]) {
        "Icons_weapons_weapon_panzerschreck"
    } else if has(&["panzerfaust"]) {
        "Icons_weapons_weapon_panzerfaust"
    } else if has(&["ptrs"]) {
        "Icons_weapons_weapon_ptrs"
    } else if has(&["piat"]) {
        "Icons_weapons_weapon_piat"
    } else if has(&["boys"]) {
        "Icons_weapons_weapon_boys_at_gun"
    } else if has(&["infrared", "vampir", "sturmgewehr_ir"]) {
        "Icons_weapons_smg_mp44_infrared"
    } else if has(&["volksgrenadier_mp44", "volk"]) && has(&["mp44", "stg"]) {
        "Icons_weapons_mp44_volk"
    } else if has(&["mp44", "stg44", "stg_44", "stg 44", "sturmgewehr"]) {
        "Icons_weapons_weapon_mp44"
    } else if has(&["thompson"]) {
        "Icons_weapons_m1_thompson_sub_machine_gun"
    } else if has(&["ppsh"]) {
        "Icons_weapons_ppsh_41"
    } else if has(&["pps"]) {
        "Icons_weapons_weapon_pps"
    } else if has(&["mp40", "mp_40"]) {
        "Icons_weapons_weapon_mp40"
    } else if has(&["g43", "gewehr43", "gewehr_43"]) {
        "Icons_weapons_weapon_gewehr43"
    } else if has(&["svt"]) {
        "Icons_weapons_svt40"
    } else {
        return None;
    })
}

/// Retail's own silhouette of the KV-8's flamethrower.
pub const KV8_FLAMETHROWER_ICON: &str = "Icons_weapons_weapon_kv_8_flamethrower";

/// The weapon silhouettes a squad's banner shows: one per equipped slot weapon (upgrade
/// or pickup), then any weapon upgrade not yet in a slot (a minesweeper or flamethrower
/// kit), in order, at most [`OVERHEAD_WEAPON_SLOTS`]. BUG-295: one per weapon, so an
/// upgrade and the slot weapon it put in the squad's hands never both show.
#[cfg(test)]
pub fn squad_weapon_silhouettes(sq: &poz2_sim::Squad, faction: Faction) -> Vec<&'static str> {
    squad_weapon_badges(sq, faction).into_iter().map(|badge| badge.icon).collect()
}

/// One weapon of a squad's banner, and how many of its soldiers carry it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WeaponBadge {
    pub icon: &'static str,
    pub carriers: u32,
}

impl WeaponBadge {
    /// `2x` where more than one soldier has it, else nothing.
    pub fn multiplier(self) -> String {
        if self.carriers > 1 { format!("{}x", self.carriers) } else { String::new() }
    }

    /// `2x PTRS`, where the install has no picture of the weapon.
    pub fn tag(self) -> String {
        format!("{} {}", self.multiplier(), silhouette_short_tag(self.icon)).trim_start().to_string()
    }
}

/// [`squad_weapon_silhouettes`] with the number of soldiers who carry each: two of a kind
/// picked up one by one count together, and nobody carries what the squad has no one left for.
pub fn squad_weapon_badges(sq: &poz2_sim::Squad, faction: Faction) -> Vec<WeaponBadge> {
    let carriers_of = |icon: &str| {
        let same = sq.slot_weapons.iter().filter(|sw| {
            slot_weapon_silhouette(sw, faction).is_some_and(|i| silhouette_family(i) == silhouette_family(icon))
        });
        same.map(|sw| sw.carriers).sum::<u32>().min(sq.models).max(1)
    };
    let badge = |icon| WeaponBadge { icon, carriers: carriers_of(icon) };
    banner_silhouettes(sq, faction).into_iter().map(badge).collect()
}

/// The silhouette of a slot weapon that was bought or picked up.
fn slot_weapon_silhouette(sw: &poz2_sim::SlotWeapon, faction: Faction) -> Option<&'static str> {
    // M79: built-in stock entity weapons (e.g. a stock USF Captain's Thompson) carry
    // `fixed: true` with no upgrade or commander upgrade; overhead weapon silhouettes
    // represent purchased upgrades and picked-up weapons only.
    if sw.fixed && sw.upgrade.is_none() && sw.commander_upgrade.is_none() {
        return None;
    }
    sw.upgrade.and_then(|u| upgrade_weapon_silhouette(faction, u)).or_else(|| weapon_name_silhouette(&sw.weapon.name))
}

fn banner_silhouettes(sq: &poz2_sim::Squad, faction: Faction) -> Vec<&'static str> {
    let mut out: Vec<&'static str> = Vec::new();
    let mut push = |icon: Option<&'static str>| {
        if let Some(i) = icon
            && !out.iter().any(|o| crate::weapon_silhouettes::silhouette_family(o) == crate::weapon_silhouettes::silhouette_family(i))
            && out.len() < OVERHEAD_WEAPON_SLOTS
        {
            out.push(i);
        }
    };
    // A KV-8 and a KV-1 are the same tank to look at; what sets the KV-8 apart is its
    // flamethrower, so its banner always carries one, whichever of its guns is up.
    if poz2_sim::vehicles::kv8_weapons::is_kv8(sq) {
        push(Some(KV8_FLAMETHROWER_ICON));
    }
    // The detector changes what the squad can do right now (it walks slower and finds mines),
    // so it is never the one that drops off a full tray.
    if sq.has_minesweeper {
        push(upgrade_weapon_silhouette(faction, SquadUpgrade::MineSweeper));
    }
    for sw in &sq.slot_weapons {
        push(slot_weapon_silhouette(sw, faction));
    }
    for up in sq.installed_upgrades() {
        push(upgrade_weapon_silhouette(faction, up));
    }
    // PT-28: the Jaeger Light Infantry's and Panzerfusiliers' G43 package trades in the
    // squad's own rifles, so no slot and no `SquadUpgrade` names it.
    if sq.carries_gewehr_43() && sq.installed_upgrades.iter().any(|stem| stem.contains("g43")) {
        push(Some(poz2_sim::commanders::commander_weapon_packages::GEWEHR_43_ICON));
    }
    out
}

/// A short ASCII tag for a weapon silhouette, drawn only where the install lacks the icon
/// (`Icons_weapons_weapon_mg42` -> `MG42`).
pub fn silhouette_short_tag(icon: &str) -> String {
    let stem = icon.trim_start_matches("Icons_weapons_").trim_start_matches("weapon_");
    let word = stem.split('_').find(|w| w.len() > 1 && !matches!(*w, "m1" | "m2" | "lmg" | "smg")).unwrap_or(stem);
    word.chars().take(5).collect::<String>().to_ascii_uppercase()
}

// =======================================================================================
// BUG-295: the banner's weapon tray
// =======================================================================================

/// Drawn size (UI px) of the banner's shield.
pub const BANNER_SHIELD_PX: Vec2 = Vec2::new(32.0, 42.0);
/// Space round the silhouettes inside the tray, and the gap between them.
pub const TRAY_PAD_PX: f32 = 2.0;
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
    let (w, h) = crate::weapon_silhouettes::OVERHEAD_WEAPON_ICON_PX;
    let edge = 2.0 * TRAY_PAD_PX;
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui_font::tests::retail_vfs;

    #[test]
    fn bug258_every_weapon_upgrade_maps_to_a_retail_silhouette() {
        use SquadUpgrade as U;
        let weapons = [
            U::MineSweeper, U::Flamethrower, U::Ptrs, U::Dp28, U::Mg42Lmg, U::Panzerschreck, U::Bar,
            U::Bazooka, U::Stg44, U::Bren, U::Piat,
        ];
        for f in [Faction::Soviet, Faction::Wehrmacht, Faction::UsForces, Faction::Okw, Faction::British] {
            for u in weapons {
                let icon = upgrade_weapon_silhouette(f, u).expect("weapon silhouette");
                assert!(RETAIL_WEAPON_SILHOUETTES.contains(&icon), "{icon}");
            }
            for u in [U::SevenMan, U::QuadFifty, U::AmbushCamo] {
                assert!(upgrade_weapon_silhouette(f, u).is_none());
            }
        }
        assert_eq!(upgrade_weapon_silhouette(Faction::Wehrmacht, U::Mg42Lmg), Some("Icons_weapons_weapon_mg42"));
        for (name, icon) in [
            ("grenadier_mg42lmg_mp", "Icons_weapons_weapon_mg42"),
            ("guard_troop_dp-28_light_machine_gun_mp", "Icons_weapons_weapon_dp_28_lmg"),
            ("tommy_bren_light_machine_gun_mp", "Icons_weapons_weapon_bren"),
            ("riflemen_bar_30_06_light_machine_gun_mp", "Icons_weapons_weapon_m1918a2_browning"),
            ("volksgrenadier_mp44_smg_mp", "Icons_weapons_mp44_volk"),
            ("fallschirmjager_fg42_mp", "Icons_weapons_fg_42_lmg"),
            ("m1_thompson_sub_machine_gun_mp", "Icons_weapons_m1_thompson_sub_machine_gun"),
            ("panzerschreck_obersoldaten", "Icons_weapons_weapon_panzerschreck"),
            ("ppsh41_shock", "Icons_weapons_ppsh_41"),
        ] {
            assert_eq!(weapon_name_silhouette(name), Some(icon), "{name}");
        }
        assert!(weapon_name_silhouette("kar98k_rifle").is_none());
        assert_eq!(silhouette_short_tag("Icons_weapons_weapon_mg42"), "MG42");
        assert_eq!(silhouette_short_tag("Icons_weapons_m2_flamethrower"), "FLAME");
        assert_eq!(silhouette_short_tag("Icons_weapons_weapon_bren"), "BREN");
    }

    /// BUG-258 live: all 50 retail `Icons_weapons_*` silhouettes are in `coh2ui.gfx`,
    /// 48 x 16 each, and decode to a white weapon in a black outline.
    #[test]
    fn bug258_live_retail_weapon_silhouettes_are_in_coh2ui_gfx() {
        let Some(vfs) = retail_vfs() else {
            eprintln!("skipping: CoH2 install not found");
            return;
        };
        let atlas = poz2_art::GfxIconAtlas::parse_from_vfs(&vfs).expect("coh2ui.gfx");
        let mut live: Vec<&str> = atlas.symbol_names().into_iter().filter(|s| s.starts_with("Icons_weapons_")).collect();
        live.sort_unstable();
        live.dedup();
        let mut want = RETAIL_WEAPON_SILHOUETTES.to_vec();
        want.sort_unstable();
        assert_eq!(live, want, "the full retail weapon silhouette set");
        for name in RETAIL_WEAPON_SILHOUETTES {
            assert_eq!(atlas.sub_image_size(name), Some((48, 16)), "{name}");
        }
        let icons = atlas.load_icons(&vfs, &RETAIL_WEAPON_SILHOUETTES);
        assert_eq!(icons.len(), RETAIL_WEAPON_SILHOUETTES.len());
        let mg = &icons["Icons_weapons_weapon_mg42"];
        let lit: Vec<&[u8; 4]> = mg.rgba.as_chunks::<4>().0.iter().filter(|p| p[3] > 128).collect();
        assert!(lit.len() > 40, "a real silhouette, {} opaque px", lit.len());
        // Retail draws each weapon white inside a 1 px black outline: every opaque pixel
        // is neutral, the fill white, the rest the outline.
        let neutral = lit.iter().filter(|p| (p[0] as i32 - p[2] as i32).abs() < 30).count();
        let white = lit.iter().filter(|p| p[0] > 200 && p[1] > 200 && p[2] > 200).count();
        let black = lit.iter().filter(|p| p[0] < 40 && p[1] < 40 && p[2] < 40).count();
        assert_eq!(neutral, lit.len(), "no tint");
        assert!(white * 4 >= lit.len(), "white fill: {white}/{}", lit.len());
        assert_eq!(white + black, lit.len(), "white fill and black outline only");
    }

    /// PT-28: the Jaeger Light Infantry's G43 replaces their own rifles, so no slot shows it.
    #[test]
    fn jaeger_light_infantry_show_the_gewehr_43_once_fitted() {
        let mut world = crate::m20_replay_tests::flat_world(28);
        let id = world.spawn_squad(0, poz2_sim::SquadRole::EliteInfantry).expect("squad");
        let sq = world.squads.get_mut(&id).unwrap();
        sq.slot_weapons.clear();
        sq.retail_squad = "jaeger_light_infantry_recon_squad_mp".into();
        assert!(squad_weapon_silhouettes(sq, Faction::Okw).is_empty(), "their own rifles");
        sq.weapon.weapon_stem = "jaeger_light_recon_g43".into();
        sq.installed_upgrades.push("light_infantry_sniper_g43_mp".into());
        assert_eq!(squad_weapon_silhouettes(sq, Faction::Okw), ["Icons_weapons_weapon_gewehr43"]);
    }

    /// Two guns of a kind say so on the banner, bought together or picked up one by one, and
    /// no more than there are soldiers left to hold them.
    #[test]
    fn playtest_fix_a_banner_counts_the_guns_of_a_kind() {
        let mut world = crate::m20_replay_tests::flat_world(83);
        let id = world.spawn_squad(0, poz2_sim::SquadRole::LineInfantry).expect("squad");
        let mut sq = world.squads[&id].clone();
        sq.slot_weapons.clear();
        let arm = |sq: &mut poz2_sim::Squad, name: &str, carriers: u32| {
            let mut weapon = sq.weapon.clone();
            weapon.name = name.into();
            sq.slot_weapons.push(poz2_sim::SlotWeapon {
                upgrade: None,
                commander_upgrade: None,
                weapon,
                carriers,
                cooldown_secs: 0.0,
                mag_remaining: 1,
                fixed: false,
                item_slots: 1,
            });
        };
        let badges = |sq: &poz2_sim::Squad| squad_weapon_badges(sq, Faction::Soviet);
        arm(&mut sq, "guard_troop_dp-28_light_machine_gun_mp", 1);
        assert_eq!(badges(&sq)[0].multiplier(), "", "one gun needs no number");
        arm(&mut sq, "guard_troop_dp-28_light_machine_gun_mp", 1);
        assert_eq!(badges(&sq).len(), 1, "still one picture");
        assert_eq!(badges(&sq)[0].multiplier(), "2x");
        sq.slot_weapons.clear();
        arm(&mut sq, "guard_troops_ptrs_at_rifle_mp", 2);
        assert_eq!(badges(&sq)[0].tag(), format!("2x {}", silhouette_short_tag(badges(&sq)[0].icon)));
        sq.models = 1;
        assert_eq!(badges(&sq)[0].carriers, 1, "one man left");
    }

    /// M79: a stock USF Captain's fixed Thompson never shows an overhead weapon silhouette,
    /// while a purchased BAR upgrade or picked-up weapon does.
    #[test]
    fn m79_stock_captain_hides_fixed_thompson_silhouette() {
        let mut world = crate::m20_replay_tests::flat_world(79);
        let id = world.spawn_squad(0, poz2_sim::SquadRole::LineInfantry).expect("squad");
        let mut sq = world.squads[&id].clone();
        sq.slot_weapons.clear();
        let mut thompson = sq.weapon.clone();
        thompson.name = "M1A1 Thompson SMG".into();
        sq.slot_weapons.push(poz2_sim::SlotWeapon {
            upgrade: None,
            commander_upgrade: None,
            weapon: thompson,
            carriers: 1,
            cooldown_secs: 0.0,
            mag_remaining: 30,
            fixed: true,
            item_slots: 0,
        });
        assert!(
            squad_weapon_silhouettes(&sq, Faction::UsForces).is_empty(),
            "stock fixed Thompson must not show a silhouette"
        );
        // Adding a BAR upgrade shows the BAR silhouette only.
        let mut bar = sq.weapon.clone();
        bar.name = "M1918A2 BAR".into();
        sq.slot_weapons.push(poz2_sim::SlotWeapon {
            upgrade: Some(SquadUpgrade::Bar),
            commander_upgrade: None,
            weapon: bar,
            carriers: 1,
            cooldown_secs: 0.0,
            mag_remaining: 20,
            fixed: false,
            item_slots: 1,
        });
        assert_eq!(
            squad_weapon_silhouettes(&sq, Faction::UsForces),
            vec!["Icons_weapons_weapon_m1918a2_browning"]
        );
    }
}
