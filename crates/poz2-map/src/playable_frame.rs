//! The white and black dashed line retail draws round the battlefield.
//!
//! * **#33** A scenario's `mapsize` is not where units may go. Its terrain, territory and
//!   passability grids run on for 10 to 80 m past the line painted on the scenario's own
//!   minimap, and retail lets nobody but arriving, leaving and flying units over that line.
//!
//! The scenario files hold the line only as paint: neither the `.info`, the `.options` nor a
//! chunk of the `.sgb` was found to carry it. [`RETAIL_PLAYABLE_FRAMES`] is that line measured
//! on the installed game's minimap pictures (patch 4.0.24336.0), in metres in from each side
//! of the `mapsize` rect. One minimap pixel is 0.4 to 1.1 m, so a side is good to about a
//! metre; where the pictures of one map disagree, the shallower one is used.

use serde::{Deserialize, Serialize};

use crate::ScenarioMap;

/// The rect units on the battlefield stay inside, in engine world metres.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct PlayableBounds {
    /// West edge.
    pub min_x: f32,
    /// East edge.
    pub max_x: f32,
    /// North edge (the top of the minimap).
    pub min_z: f32,
    /// South edge.
    pub max_z: f32,
}

impl PlayableBounds {
    /// The rect centred on the map that reaches `half_w` and `half_h` to each side.
    pub fn centred(half_w: f32, half_h: f32) -> Self {
        Self { min_x: -half_w, max_x: half_w, min_z: -half_h, max_z: half_h }
    }

    /// `(x, z)` lies in the rect or on its edge. False for a point that is not a number.
    pub fn contains(&self, x: f32, z: f32) -> bool {
        x >= self.min_x && x <= self.max_x && z >= self.min_z && z <= self.max_z
    }

    /// The rect `m` metres in from every edge; an axis with no room for it shrinks to its
    /// middle.
    pub fn inset(&self, m: f32) -> Self {
        let axis = |lo: f32, hi: f32| {
            if lo + m <= hi - m { (lo + m, hi - m) } else { ((lo + hi) * 0.5, (lo + hi) * 0.5) }
        };
        let (min_x, max_x) = axis(self.min_x, self.max_x);
        let (min_z, max_z) = axis(self.min_z, self.max_z);
        Self { min_x, max_x, min_z, max_z }
    }

    /// The part of this rect that is inside `other` too.
    pub fn within(&self, other: &Self) -> Self {
        Self {
            min_x: self.min_x.max(other.min_x),
            max_x: self.max_x.min(other.max_x),
            min_z: self.min_z.max(other.min_z),
            max_z: self.max_z.min(other.max_z),
        }
    }

    /// The spot in the rect nearest to `(x, z)`. A coordinate that is not a number stays so.
    pub fn clamp(&self, x: f32, z: f32) -> (f32, f32) {
        let axis = |v: f32, lo: f32, hi: f32| if v.is_finite() { v.max(lo).min(hi) } else { v };
        (axis(x, self.min_x, self.max_x), axis(z, self.min_z, self.max_z))
    }

    /// Half extents of the largest rect centred on the map that fits inside.
    pub fn centred_half_extents(&self) -> (f32, f32) {
        ((-self.min_x).min(self.max_x), (-self.min_z).min(self.max_z))
    }

    /// `(distance, outward normal)` from a point inside to the west, east, north and south
    /// edge. A distance is negative past that edge.
    pub fn edges_from(&self, x: f32, z: f32) -> [(f32, (f32, f32)); 4] {
        [
            (x - self.min_x, (-1.0, 0.0)),
            (self.max_x - x, (1.0, 0.0)),
            (z - self.min_z, (0.0, -1.0)),
            (self.max_z - z, (0.0, 1.0)),
        ]
    }
}

impl From<(f32, f32)> for PlayableBounds {
    fn from((half_w, half_h): (f32, f32)) -> Self {
        Self::centred(half_w, half_h)
    }
}

/// The painted frame of the scenario at `vfs_base` whose `mapsize` is `width` by `height`, or
/// `None` for a map whose frame is not known: a community map, or a copy of an official one
/// cut to another size. Units have the whole `mapsize` rect there.
pub fn retail_playable_frame(vfs_base: &str, width: f32, height: f32) -> Option<PlayableBounds> {
    let base = vfs_base.replace('\\', "/").to_ascii_lowercase();
    let stem = base.rsplit('/').next().unwrap_or(&base).trim_end_matches(".sgb");
    let i = RETAIL_PLAYABLE_FRAMES.binary_search_by(|(name, ..)| (*name).cmp(stem)).ok()?;
    let (_, size, [west, north, east, south]) = RETAIL_PLAYABLE_FRAMES[i];
    ((size[0] - width).abs() < 1.0 && (size[1] - height).abs() < 1.0).then_some(PlayableBounds {
        min_x: west - width * 0.5,
        max_x: width * 0.5 - east,
        min_z: north - height * 0.5,
        max_z: height * 0.5 - south,
    })
}

impl ScenarioMap {
    /// The painted frame round this scenario's battlefield ([`retail_playable_frame`]).
    pub fn playable_frame(&self) -> Option<PlayableBounds> {
        retail_playable_frame(&self.vfs_base, self.info.playable_width, self.info.playable_height)
    }

    /// Where units on this map may go: the painted frame, or the whole playable rect.
    pub fn playable_bounds(&self) -> PlayableBounds {
        self.playable_frame().unwrap_or_else(|| {
            PlayableBounds::centred(
                self.info.playable_width * 0.5,
                self.info.playable_height * 0.5,
            )
        })
    }
}

/// `(scenario stem, mapsize, metres from the [west, north, east, south] side to the frame)`,
/// by stem.
///
/// Sides whose paint cannot be read, set by hand to a line that leaves all ground in play
/// open: Faymonville Approach west; Elst Outskirts west and east; Across the Rhine north; Port
/// of Hamburg north and south; Ettelbruck Station (the picture fades out instead; its sides
/// are where passable ground ends); Lorch Assault south; Winter Crossroads west and east (0:
/// the whole rect).
///
/// The `_mm_high` pictures of `2p_crossing_in_the_woods`, `2_4_tereklines`,
/// `4p_semois_attrition` and `volga_timber_yard` are upside down against the ground; their
/// rows are turned the right way round.
#[rustfmt::skip]
pub const RETAIL_PLAYABLE_FRAMES: &[(&str, [f32; 2], [f32; 4])] = &[
    ("(2-4)_compound", [512.0, 352.0], [27.0, 28.3, 25.7, 30.3]),
    ("2-4_langres_winter", [352.0, 352.0], [44.2, 54.5, 57.8, 47.2]),
    ("2_4_tereklines", [352.0, 352.0], [52.2, 40.3, 45.6, 31.2]),
    ("2p_angoville_farms", [320.0, 320.0], [31.9, 29.4, 23.5, 31.0]),
    ("2p_arnhem_checkpoint", [352.0, 352.0], [17.6, 30.5, 20.4, 19.0]),
    ("2p_bayeux", [256.0, 288.0], [14.7, 11.6, 12.9, 7.1]),
    ("2p_bryansk_forest", [352.0, 352.0], [33.0, 58.2, 67.4, 44.9]),
    ("2p_caen", [448.0, 448.0], [65.3, 96.0, 62.4, 82.2]),
    ("2p_coh2_resistance", [384.0, 384.0], [53.0, 64.8, 59.5, 63.5]),
    ("2p_crossing_in_the_woods", [352.0, 352.0], [32.5, 54.8, 68.1, 47.9]),
    ("2p_divide", [448.0, 384.0], [23.6, 54.9, 23.3, 50.8]),
    ("2p_don_river_v2", [384.0, 384.0], [33.2, 45.5, 33.0, 45.5]),
    ("2p_faymonville_approach", [384.0, 320.0], [20.0, 35.2, 34.0, 32.8]),
    ("2p_halbe", [384.0, 384.0], [66.5, 76.0, 72.2, 72.8]),
    ("2p_karelia", [352.0, 352.0], [29.8, 28.2, 30.2, 22.5]),
    ("2p_kholodnaya_ferma_battlefield", [384.0, 384.0], [65.0, 64.5, 64.8, 66.0]),
    ("2p_kholodnaya_ferma_spring_frontline", [384.0, 384.0], [64.8, 64.5, 64.5, 65.8]),
    ("2p_la_gleize_breakout", [320.0, 320.0], [26.9, 28.5, 19.2, 34.0]),
    ("2p_minsk_pocket_frontline", [320.0, 416.0], [26.2, 28.2, 26.2, 23.3]),
    ("2p_novgorodoutskirts", [320.0, 320.0], [30.0, 30.0, 30.0, 30.0]),
    ("2p_road_to_kharkov", [352.0, 480.0], [62.6, 45.3, 63.2, 75.9]),
    ("2p_road_to_ligneuville", [448.0, 384.0], [39.7, 41.2, 36.2, 35.4]),
    ("2p_semois_winter", [480.0, 480.0], [34.4, 62.5, 12.8, 53.8]),
    ("2p_sturzdorf", [320.0, 352.0], [28.5, 33.2, 31.9, 29.6]),
    ("4_6_lemberg_fall", [480.0, 608.0], [93.5, 64.5, 63.5, 64.5]),
    ("4p_across_the_rhine", [512.0, 448.0], [28.3, 53.0, 25.0, 50.3]),
    ("4p_baugnez_outskirts", [416.0, 384.0], [31.1, 32.0, 29.2, 30.6]),
    ("4p_belgorod", [384.0, 384.0], [24.0, 33.5, 24.5, 27.0]),
    ("4p_bystraya_voda", [320.0, 320.0], [30.0, 29.8, 32.9, 32.3]),
    ("4p_coh2_okariver_frontline", [512.0, 576.0], [66.2, 72.8, 59.9, 64.1]),
    ("4p_crossing_in_the_woods", [352.0, 352.0], [30.2, 49.5, 64.2, 45.8]),
    ("4p_dreux_scout", [416.0, 416.0], [26.0, 22.5, 34.4, 27.9]),
    ("4p_einhoven_country", [320.0, 352.0], [23.9, 22.5, 23.9, 20.6]),
    ("4p_elst_outskirts", [512.0, 512.0], [61.0, 61.3, 56.0, 62.3]),
    ("4p_fields_of_winnekendonk", [448.0, 480.0], [69.1, 71.2, 74.8, 70.9]),
    ("4p_heidelberg_crossings", [416.0, 512.0], [26.0, 28.0, 31.0, 27.3]),
    ("4p_hurtgen_forest", [384.0, 384.0], [28.8, 30.8, 28.8, 32.5]),
    ("4p_lisores_river", [384.0, 448.0], [36.2, 38.2, 25.7, 33.0]),
    ("4p_minsk_pocket_frontline", [320.0, 416.0], [26.5, 28.4, 26.5, 23.6]),
    ("4p_moscow_outskirts_fall_frontline", [448.0, 384.0], [29.2, 31.6, 24.8, 14.7]),
    ("4p_moscow_outskirts_frontline", [448.0, 384.0], [29.2, 31.6, 25.1, 14.7]),
    ("4p_poltawa", [480.0, 352.0], [64.1, 61.3, 64.7, 61.0]),
    ("4p_prypiat_battlefield", [512.0, 352.0], [46.3, 50.7, 40.3, 38.3]),
    ("4p_prypiat_winter_frontline", [512.0, 352.0], [46.7, 50.7, 40.7, 38.3]),
    ("4p_rails_and_metal", [576.0, 384.0], [15.3, 47.6, 15.3, 47.6]),
    ("4p_road_to_kharkov", [352.0, 480.0], [62.6, 45.3, 63.2, 75.9]),
    ("4p_rzhev_frontline", [480.0, 320.0], [30.9, 30.6, 30.6, 31.2]),
    ("4p_semois", [480.0, 480.0], [40.6, 66.9, 73.1, 64.1]),
    ("4p_semois_attrition", [480.0, 480.0], [40.6, 66.9, 73.1, 64.1]),
    ("4p_semois_winter", [480.0, 480.0], [46.9, 63.8, 67.5, 67.2]),
    ("4p_trois_pont", [384.0, 416.0], [40.3, 37.1, 44.1, 37.9]),
    ("4p_vaux_farmlands", [416.0, 416.0], [31.1, 29.0, 44.1, 33.9]),
    ("6p_across_the_rhine", [512.0, 448.0], [28.3, 53.0, 25.0, 50.3]),
    ("6p_angermuende", [640.0, 384.0], [60.8, 44.7, 55.4, 46.7]),
    ("6p_bulligen_spearhead_2", [512.0, 384.0], [26.0, 16.7, 29.7, 25.0]),
    ("6p_coh2_pavlov_s_house", [448.0, 576.0], [24.1, 46.9, 24.1, 49.9]),
    ("6p_ettelbruck_station", [448.0, 512.0], [79.0, 27.0, 32.0, 12.3]),
    ("6p_fields_of_winnekendonk", [448.0, 480.0], [69.1, 71.2, 74.8, 70.9]),
    ("6p_general_mud", [512.0, 512.0], [46.0, 29.7, 50.3, 58.7]),
    ("6p_hill_331", [512.0, 512.0], [18.7, 25.3, 18.0, 21.0]),
    ("6p_hill_400", [512.0, 512.0], [62.0, 60.5, 63.5, 59.7]),
    ("6p_lazenrath_ambush", [544.0, 448.0], [15.6, 29.2, 18.4, 22.1]),
    ("6p_montherme", [640.0, 544.0], [57.1, 61.6, 63.8, 59.9]),
    ("6p_mudroad311", [512.0, 512.0], [46.0, 29.7, 50.3, 58.7]),
    ("6p_port_of_hamburg", [480.0, 480.0], [28.4, 28.4, 28.4, 20.6]),
    ("6p_rzhev_frontline", [576.0, 416.0], [67.9, 72.6, 76.9, 62.9]),
    ("6p_swamps", [512.0, 512.0], [21.0, 20.3, 16.3, 20.7]),
    ("8p_achelous_river", [384.0, 384.0], [26.2, 29.8, 30.5, 26.0]),
    ("8p_anklet", [640.0, 544.0], [69.2, 62.4, 73.3, 61.2]),
    ("8p_coh2_city_17_spring_frontline", [544.0, 608.0], [46.4, 57.0, 46.4, 47.5]),
    ("8p_coh2_city_17_winter_battlefield", [544.0, 608.0], [46.4, 57.0, 46.4, 47.1]),
    ("8p_coh2_thesteppes_frontline", [512.0, 448.0], [11.3, 27.3, 25.7, 9.3]),
    ("8p_essen_steelworks", [480.0, 480.0], [32.2, 32.5, 35.6, 31.9]),
    ("8p_general_mud", [512.0, 512.0], [46.0, 29.7, 50.3, 58.7]),
    ("8p_hill_400", [512.0, 512.0], [62.0, 60.5, 63.5, 59.7]),
    ("8p_la_gleize", [480.0, 512.0], [16.7, 26.7, 16.0, 29.3]),
    ("8p_lazenrath_ambush", [544.0, 448.0], [15.6, 29.2, 18.4, 22.1]),
    ("8p_lienne_forest", [480.0, 480.0], [36.3, 51.7, 38.0, 38.0]),
    ("8p_lienne_forest_winter", [512.0, 512.0], [52.3, 67.7, 54.7, 53.7]),
    ("8p_lorch_assault", [512.0, 480.0], [26.3, 31.0, 27.7, 3.7]),
    ("8p_montargis_region", [512.0, 512.0], [11.4, 12.8, 14.9, 12.8]),
    ("8p_narva_v2", [672.0, 704.0], [97.0, 75.2, 80.1, 73.3]),
    ("8p_nordwind", [480.0, 480.0], [35.6, 44.7, 22.5, 28.8]),
    ("8p_port_of_hamburg", [480.0, 480.0], [28.4, 28.4, 28.4, 20.6]),
    ("8p_redball_express", [544.0, 384.0], [35.4, 28.7, 24.4, 29.4]),
    ("8p_sittard_2", [448.0, 704.0], [60.4, 93.5, 61.3, 61.0]),
    ("8p_west_wall", [512.0, 512.0], [35.0, 32.0, 30.0, 33.0]),
    ("8p_whiteball_express", [544.0, 384.0], [26.9, 29.1, 25.5, 29.1]),
    ("amilly_fields", [320.0, 320.0], [35.2, 36.5, 31.9, 32.7]),
    ("aod", [512.0, 288.0], [61.7, 21.0, 48.7, 17.3]),
    ("bocage", [352.0, 352.0], [30.9, 31.4, 30.5, 47.4]),
    ("crossroads", [320.0, 320.0], [28.1, 16.0, 27.7, 13.1]),
    ("crossroadswx", [320.0, 320.0], [0.0, 18.8, 0.0, 15.4]),
    ("deutz", [320.0, 320.0], [32.3, 34.2, 32.3, 32.1]),
    ("donriveraibattle", [384.0, 384.0], [33.2, 45.5, 33.0, 45.5]),
    ("highwaybaku", [416.0, 352.0], [43.9, 53.1, 48.2, 48.2]),
    ("ladoga_karelia", [384.0, 384.0], [41.0, 33.2, 49.5, 34.2]),
    ("langres", [352.0, 352.0], [28.0, 47.4, 71.3, 49.0]),
    ("mill_road", [352.0, 352.0], [42.4, 66.2, 63.0, 41.0]),
    ("nexus", [320.0, 320.0], [24.8, 25.8, 26.0, 24.0]),
    ("overgrowth", [352.0, 352.0], [28.2, 28.9, 28.4, 28.0]),
    ("ploiesti", [320.0, 320.0], [14.8, 14.2, 16.5, 15.0]),
    ("refinery", [256.0, 320.0], [30.3, 29.8, 32.4, 31.9]),
    ("roadtoarnhem", [512.0, 512.0], [48.0, 44.7, 44.7, 38.0]),
    ("southern_alblasserwaard", [320.0, 320.0], [29.4, 33.8, 30.4, 28.5]),
    ("vilshanka", [352.0, 352.0], [62.8, 61.6, 63.0, 61.6]),
    ("volga_timber_yard", [608.0, 416.0], [64.5, 99.1, 64.5, 55.2]),
    ("wolfheze", [416.0, 416.0], [61.8, 66.9, 56.9, 54.7]),
    ("wolfs_lair", [480.0, 352.0], [28.8, 28.2, 28.4, 30.7]),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_frame_table_is_sorted_and_leaves_a_battlefield() {
        assert!(RETAIL_PLAYABLE_FRAMES.windows(2).all(|w| w[0].0 < w[1].0));
        for (stem, [w, h], [west, north, east, south]) in RETAIL_PLAYABLE_FRAMES {
            assert!([west, north, east, south].iter().all(|m| **m >= 0.0), "{stem}");
            assert!(west + east < w * 0.55 && north + south < h * 0.65, "{stem}");
        }
    }

    #[test]
    fn every_ranked_map_has_a_frame() {
        for (stem, _) in crate::RETAIL_AUTOMATCH_LINEUP {
            assert!(RETAIL_PLAYABLE_FRAMES.iter().any(|(name, ..)| name == stem), "{stem}");
        }
    }

    #[test]
    fn a_frame_sits_where_the_picture_has_it() {
        let f = retail_playable_frame("data/scenarios/mp/nexus/nexus", 320.0, 320.0);
        let size = RETAIL_PLAYABLE_FRAMES.iter().find(|r| r.0 == "nexus").unwrap().1;
        assert_eq!(f.is_some(), size == [320.0, 320.0]);
        let f = retail_playable_frame("DATA\\Scenarios\\MP\\Nexus\\nexus.sgb", size[0], size[1])
            .expect("nexus");
        assert!((f.min_x - (24.8 - size[0] * 0.5)).abs() < 1e-3);
        assert!((f.max_z - (size[1] * 0.5 - 24.0)).abs() < 1e-3);
        assert!(retail_playable_frame("nexus", size[0] + 64.0, size[1]).is_none());
        assert!(retail_playable_frame("a_community_map", 256.0, 256.0).is_none());
    }

    #[test]
    fn bounds_clamp_and_inset() {
        let b = PlayableBounds { min_x: -10.0, max_x: 20.0, min_z: -5.0, max_z: 8.0 };
        assert!(b.contains(20.0, -5.0) && !b.contains(20.1, 0.0) && !b.contains(f32::NAN, 0.0));
        assert_eq!(b.clamp(-50.0, 50.0), (-10.0, 8.0));
        assert_eq!(b.centred_half_extents(), (10.0, 5.0));
        assert_eq!(b.inset(1.0), PlayableBounds { min_x: -9.0, max_x: 19.0, min_z: -4.0, max_z: 7.0 });
        assert_eq!(b.inset(7.0).min_z, b.inset(7.0).max_z);
        assert_eq!(b.edges_from(18.0, 0.0)[1], (2.0, (1.0, 0.0)));
    }

    /// Every start and capture point of an official map lies inside its frame.
    #[test]
    fn live_every_point_lies_inside_the_frame() {
        let Ok(dir) = poz2_vfs::discover_coh2_install(None) else {
            return;
        };
        let Ok(vfs) = poz2_vfs::Vfs::mount(&dir, "english") else {
            return;
        };
        let mut seen = 0;
        for (stem, _) in crate::RETAIL_AUTOMATCH_LINEUP {
            let map = ScenarioMap::load_from_vfs(&vfs, &format!("/{stem}.sgb"))
                .unwrap_or_else(|e| panic!("{stem}: {e}"));
            let frame = map.playable_frame().unwrap_or_else(|| panic!("{stem}: no frame"));
            seen += 1;
            for p in &map.info.points {
                let point = p.ebp_name.contains("starting_position") || p.ebp_name.contains("point");
                assert!(
                    !point || p.ebp_name.contains("entry") || frame.contains(p.x, p.y),
                    "{}: {} at {:.0}, {:.0} is outside {frame:?}", stem, p.ebp_name, p.x, p.y
                );
            }
        }
        assert_eq!(seen, crate::RETAIL_AUTOMATCH_LINEUP.len());
    }
}
