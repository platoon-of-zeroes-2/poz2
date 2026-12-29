use super::*;
use crate::lobby::{LobbyState, M41LobbyText};

fn entry(path: &str, name: &str) -> MapCatalogEntry {
    MapCatalogEntry {
        scenario_path: path.into(),
        display_name: name.into(),
        max_players: 8,
        is_winter: false,
        lobby_visible: true,
        vp_count: 3,
        fuel_count: 2,
        mun_count: 2,
        minimap_path: None,
    }
}

const STEPPES: &str = "8p_coh2_thesteppes_frontline";

fn catalog() -> Vec<MapCatalogEntry> {
    vec![
        entry("data/scenarios/mp/8p_other/8p_other.sgb", "Another One"),
        entry("data/scenarios/mp/8p_primary/8p_coh2_thesteppes_frontline.sgb", "Its Own Name"),
        entry("data/scenarios/mp/2p_blank/2p_blank.sgb", "  "),
    ]
}

/// The name the lobby's map list shows, whatever the case of the file. Without one, the file's.
#[test]
fn a_map_goes_by_its_own_name_and_else_by_its_file() {
    let catalog = catalog();
    assert_eq!(map_name(&catalog, STEPPES), "Its Own Name");
    assert_eq!(map_name(&catalog, &STEPPES.to_uppercase()), "Its Own Name");
    assert_eq!(map_name(&catalog, "2p_blank"), "Blank");
    assert_eq!(map_name(&catalog, "2p_langres"), "Langres");
    // Part of a file's name is not that file.
    assert_eq!(map_name(&catalog, "thesteppes_frontline"), "The Steppes Frontline");
    assert_eq!(map_name(&[], STEPPES), "The Steppes Frontline");
}

#[test]
fn an_article_run_into_the_name_is_a_word_of_its_own() {
    for (stem, want) in [
        ("8p_thesteppes", "The Steppes"),
        ("4p_thebridge_winter", "The Bridge Winter"),
        ("theoder", "The Oder"),
        ("therapids", "The Rapids"),
        ("theresistance", "The Resistance"),
        ("themission", "The Mission"),
        ("the_rhine", "The Rhine"),
        // Real words.
        ("theatre_of_war", "Theatre Of War"),
        ("2p_theater", "Theater"),
        ("thermal_baths", "Thermal Baths"),
        ("4p_thermopylae", "Thermopylae"),
        ("thessaloniki", "Thessaloniki"),
        ("theresienstadt", "Theresienstadt"),
        ("theodorshof", "Theodorshof"),
        ("theory", "Theory"),
        ("their_land", "Their Land"),
        ("then", "Then"),
        ("the", "The"),
        // Only at the head of the name.
        ("across_therhine", "Across Therhine"),
        ("bathe", "Bathe"),
    ] {
        assert_eq!(map_stem_title(stem), want, "{stem}");
    }
}

/// Every map the ranked pools and this repository's tests name, by its file alone: the letters
/// stay, and only the Steppes gain a space no underscore gave.
#[test]
fn every_stock_map_has_a_readable_name() {
    let others = [
        "2p_angoville_farms", "2p_arnhem_checkpoint", "2p_bryansk_forest", "2p_caen", "2p_coh2_resistance", "2p_halbe",
        "2p_kholodnaya_ferma_battlefield", "2p_la_gleize_breakout", "2p_minsk_pocket_frontline", "2p_road_to_ligneuville",
        "2p_semois_winter", "2p_sturzdorf", "4p_across_the_rhine", "4p_another_city", "4p_baugnez_outskirts",
        "4p_bystraya_voda", "4p_heidelberg_crossings", "4p_hurtgen_forest", "4p_lisores_river", "4p_poltawa",
        "4p_prypiat_battlefield", "4p_rothe_erde_station", "4p_semois", "4p_semois_attrition", "4p_trois_pont",
        "6p_coh2_pavlov_s_house", "6p_general_mud", "6p_lazenrath_ambush", "6p_montherme", "8p_achelous_river",
        "8p_coh2_city_17_winter", "8p_essen_steelworks", "8p_la_gleize", "8p_lorch_assault", "8p_nordwind",
        "8p_stalingrad", "8p_tundra", "8p_west_wall", "8p_whiteball_express", STEPPES,
    ];
    let mut seen = std::collections::BTreeSet::new();
    for stem in poz2_map::RETAIL_AUTOMATCH_LINEUP.iter().map(|(stem, _)| *stem).chain(others) {
        let title = map_stem_title(stem);
        seen.insert(stem);
        if ["crossroadswx", "highwaybaku", "roadtoarnhem", "aod"].contains(&stem) {
            continue;
        }
        let capital = |w: &str| w.starts_with(|c: char| c.is_ascii_uppercase() || c.is_ascii_digit());
        assert!(title.split(' ').all(capital), "{stem}: {title}");
        if stem == STEPPES {
            assert_eq!(title, "The Steppes Frontline");
            continue;
        }
        let head = stem.strip_suffix(&title.to_lowercase().replace(' ', "_"));
        let head = head.unwrap_or_else(|| panic!("{stem}: {title}")).trim_end_matches("coh2_");
        assert!(["", "2p_", "4p_", "6p_", "8p_"].contains(&head), "{stem}: {title}");
    }
    assert!(seen.len() > poz2_map::RETAIL_AUTOMATCH_LINEUP.len());
}

/// With the game installed, every map of the ranked pools has a name of its own, and no two maps
/// of one pool share it.
#[test]
fn live_the_ranked_maps_go_by_their_own_names() {
    let Some(vfs) = crate::british_model_tests::live_vfs() else { return };
    let Ok(root) = poz2_vfs::discover_coh2_install(None) else { return };
    let Ok(ucs) = poz2_rgd::UcsTable::load_from_coh2_dir(&root, "english") else { return };
    let catalog = poz2_map::scan_all_mp_maps(&vfs, Some(&|id| ucs.get(id as i32).map(str::to_string)));
    for bracket in poz2_map::AutomatchBracket::ALL {
        let stems = poz2_map::catalog::automatch_lineup(bracket);
        let names: std::collections::BTreeSet<String> = stems.iter().map(|stem| map_name(&catalog, stem)).collect();
        assert_eq!(names.len(), stems.len(), "{names:?}");
        assert!(names.iter().all(|name| !name.contains(['_', '$']) && !name.starts_with("The Steppes")), "{names:?}");
    }
}

/// The draft's rows and its news speak of a map as the map list does.
#[test]
fn a_draft_names_its_maps_as_the_map_list_does() {
    let pool = poz2_net::ranked_map_pool(poz2_net::TeamSize::FourVFour);
    let at = pool.iter().position(|stem| stem == STEPPES).expect("the Steppes are ranked");
    let mut state = LobbyState::new(catalog(), "data/scenarios/mp/8p_other/8p_other.sgb", true);
    state.ranked.size = poz2_net::TeamSize::FourVFour;
    assert_eq!(state.m41_text(M41LobbyText::DraftMap(at as u8)), "Its Own Name");
}
