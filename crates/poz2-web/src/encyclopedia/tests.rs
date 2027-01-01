use super::*;

/// The catalog of a site without a stats file.
fn catalog() -> &'static Catalog {
    Codex::default().catalog()
}

fn curve(unit: &Value, target: &str) -> Vec<f64> {
    unit["fire"][target].as_array().into_iter().flatten().filter_map(Value::as_f64).collect()
}

#[test]
fn every_army_has_units_of_every_role_with_curves() {
    let index: Value = serde_json::from_slice(&catalog().index()).unwrap();
    let units = index["units"].as_array().unwrap();
    assert_eq!(units.len(), catalog().units().len());
    for army in ARMIES.map(|a| army_names(a).0) {
        let of: Vec<_> = units.iter().filter(|u| u["army"] == army).collect();
        for (_, role, _) in ROLES {
            assert!(of.iter().any(|u| u["roles"].as_array().unwrap().iter().any(|r| r == role)), "{army}: no {role}");
        }
        let hurts = |target: &str| of.iter().filter(|u| curve(u, target).iter().any(|d| *d > 0.0)).count();
        assert!(hurts("infantry") * 2 > of.len() && hurts("armor") > 3, "{army}");
    }
}

/// The curves are the simulation's, not something that looks like them.
#[test]
fn the_figures_are_those_of_the_simulation() {
    let catalog = catalog();
    let index: Value = serde_json::from_slice(&catalog.index()).unwrap();
    for (entry, unit) in index["units"].as_array().unwrap().iter().zip(catalog.units()) {
        assert_eq!(entry["id"], unit.id);
        let it = catalog.sheet(unit, Stance::default());
        for (at, says) in curve(entry, "infantry").into_iter().enumerate() {
            let is = it.dps(SOLDIER, curve_distance(it.reach(), at));
            assert!((says as f32 - is).abs() <= 0.0051, "{} step {at}: {says}, not {is}", unit.id);
        }
        assert_eq!(entry["base"]["squad_hp"].as_f64().unwrap() as f32, it.squad_hp.round(), "{}", unit.id);
    }
}

#[test]
fn ids_are_short_unique_and_forgiving() {
    let catalog = catalog();
    let mut seen = std::collections::HashSet::new();
    for (at, unit) in catalog.units().iter().enumerate() {
        assert!(unit.id.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_'), "{}", unit.id);
        assert!(unit.id.len() <= 60 && seen.insert(unit.id.clone()), "{}", unit.id);
        assert_eq!(catalog.find(&unit.id), Some(at));
    }
    for id in ["soviet_conscripts", "ostheer_grenadiers", "okw_volksgrenadiers", "usf_riflemen", "british_infantry_section"] {
        assert!(seen.contains(id), "no {id}");
    }
    let conscripts = catalog.find("soviet_conscripts");
    for like in ["soviet_conscript", "soviet-conscript-squad", "Soviet_Conscripts", "conscript_squad_mp"] {
        assert_eq!(catalog.find(like), conscripts, "{like}");
    }
    for unknown in ["", "soviet", "conscripts", "<script>", &"x".repeat(5000)] {
        assert_eq!(catalog.find(unknown), None, "{unknown:.20}");
    }
    for (stem, title) in TITLES {
        assert!(catalog.units().iter().any(|u| u.unit.retail_squad == stem && u.name == title), "{stem}");
    }
}

#[test]
fn every_stance_is_there() {
    let catalog = catalog();
    for id in ["okw_volksgrenadiers", "soviet_t_70m_light_tank"] {
        let at = catalog.find(id).unwrap();
        let unit = &catalog.units()[at];
        let all: Value = serde_json::from_slice(&catalog.stances(at)).unwrap();
        let (stances, fires) = (all["stances"].as_array().unwrap(), all["fires"].as_array().unwrap());
        let models = unit.unit.models as usize;
        assert_eq!(stances.len(), (unit.max_vet() as usize + 1) * COVERS.len() * models);
        assert!(stances.iter().all(|s| (s["fire"].as_u64().unwrap() as usize) < fires.len()));
        let stance = |vet: usize, cover: usize, fallen: usize| &stances[(vet * COVERS.len() + cover) * models + fallen];
        if models > 1 {
            let (whole, half, heavy) = (stance(0, 0, 0), stance(0, 0, models / 2), stance(0, 2, 0));
            assert!(half["squad_hp"].as_f64() < whole["squad_hp"].as_f64());
            assert!(half["fire"] != whole["fire"], "fewer rifles");
            assert!(heavy["effective_hp"].as_f64() > whole["effective_hp"].as_f64());
            assert_eq!(whole["effective_hp"], whole["squad_hp"]);
        } else {
            assert_ne!(stance(3, 0, 0), stance(0, 0, 0), "{id} learns something");
        }
    }
}

/// Whoever has no figures of their own is found out; those they borrow from borrow nothing.
#[test]
fn stand_ins_are_named() {
    let catalog = catalog();
    let unit = |id: &str| &catalog.units()[catalog.find(id).unwrap()];
    assert_eq!(unit("soviet_conscripts").shared, Shared::default());
    assert!(!unit("ostheer_osttruppen_squad").shared.gun.is_empty());
    assert!(unit("british_commando_glider").shared.body.iter().any(|name| name.contains("Cromwell")));
}

#[test]
fn a_duel_is_fought_once_and_has_a_mirror() {
    let catalog = catalog();
    let corner = |id: &str| {
        let unit = catalog.find(id).unwrap();
        Corner { unit, vet: 0, cover: 0, models: catalog.units()[unit].unit.models }
    };
    let (a, b) = (corner("soviet_conscripts"), corner("ostheer_grenadiers"));
    let fight = |sides| {
        let duel = Duel { sides, range: Some(15) };
        let report = catalog.fight(&duel, &AtomicBool::new(false)).unwrap();
        assert_eq!(catalog.fought(&duel), Some(report.clone()));
        serde_json::from_slice::<Value>(&report).unwrap()
    };
    let (one, other) = (fight([a, b]), fight([b, a]));
    assert_eq!(one["fights"], DUEL_FIGHTS);
    assert_eq!((&one["a"], &one["b"], &one["secs"]), (&other["b"], &other["a"], &other["secs"]));
    let wins = |side: &str| one[side]["wins"].as_u64().unwrap();
    assert_eq!(wins("a") + wins("b") + one["draws"].as_u64().unwrap(), u64::from(DUEL_FIGHTS));

    let stopped = catalog.fight(&Duel { sides: [a, b], range: Some(16) }, &AtomicBool::new(true));
    assert_eq!(stopped, Err(DuelError::Cancelled));
}

/// The figures of `catalog`, without the names of the guns.
fn figures(catalog: &Catalog) -> Vec<String> {
    let mut all: Vec<String> = Vec::new();
    for (at, unit) in catalog.units().iter().enumerate() {
        let mut stances: Value = serde_json::from_slice(&catalog.stances(at)).unwrap();
        for fire in stances["fires"].as_array_mut().unwrap() {
            fire["guns"].as_array_mut().unwrap().iter_mut().for_each(|gun| gun["name"] = Value::Null);
        }
        stances["id"] = json!(unit.unit.retail_squad);
        all.push(stances.to_string());
    }
    all.sort();
    all
}

/// With the stats of an installed game nobody borrows figures, ranks count for everybody who has
/// them, and a duel ends as it does with the game itself.
#[test]
fn live_the_exported_stats_are_the_games() {
    let Ok(dir) = poz2_vfs::discover_coh2_install(None) else { return };
    let game = ArmyStatsDb::load_from_vfs(&poz2_vfs::Vfs::mount(&dir, "English").unwrap());
    let path = std::env::temp_dir().join(format!("poz2-web-live-stats-{}.json", std::process::id()));
    std::fs::write(&path, stats_export::to_json(&game).unwrap()).unwrap();
    let codex = Codex::open(&path);
    std::fs::remove_file(&path).unwrap();
    let catalog = codex.unwrap().catalog();
    assert_eq!(catalog.source(), Source::Retail);

    // Every unit the site knows without the game is there, under the same address.
    let gone = |u: &&Unit| catalog.find(&u.id).is_none_or(|at| catalog.units()[at].unit.retail_squad != u.unit.retail_squad);
    let gone: Vec<_> = Codex::default().catalog().units().iter().filter(gone).map(|u| (&u.id, &u.unit.retail_squad)).collect();
    assert!(gone.is_empty(), "{gone:?}");
    assert!(catalog.units().iter().all(|u| u.shared == Shared::default()));
    let has_ranks = catalog.units().iter().filter(|u| !u.unit.vet_ranks.is_empty()).count();
    assert!(has_ranks * 10 > catalog.units().len() * 9, "{has_ranks} of {}", catalog.units().len());

    let unit = |catalog: &Catalog, stem: &str| catalog.find(stem).unwrap_or_else(|| panic!("no {stem}"));
    let gun = |stem: &str| catalog.units()[unit(catalog, stem)].unit.weapon.weapon_stem.clone();
    let rifles = ["conscript_squad_mp", "grenadier_squad_mp", "ostruppen_squad_mp", "volksgrenadier_squad_mp"].map(gun);
    assert!(rifles.iter().enumerate().all(|(i, a)| !a.is_empty() && !rifles[..i].contains(a)), "{rifles:?}");

    let whole = with_room(|| Catalog::new(game, Source::Retail)).unwrap();
    let mut known = figures(&whole);
    known.retain(|f| catalog.units().iter().any(|u| f.contains(&format!("\"id\":\"{}\"", u.unit.retail_squad))));
    let exported = figures(catalog);
    assert!(known.iter().all(|f| exported.contains(f)), "the export changes what a unit does");

    let fight = |catalog: &Catalog| {
        let side = |stem: &str| {
            let unit = unit(catalog, stem);
            Corner { unit, vet: 3, cover: 1, models: catalog.units()[unit].unit.models }
        };
        let duel = Duel { sides: [side("conscript_squad_mp"), side("grenadier_squad_mp")], range: Some(20) };
        let report: Value = serde_json::from_slice(&catalog.fight(&duel, &AtomicBool::new(false)).unwrap()).unwrap();
        (report["rounds"].clone(), report["a"]["damage"].clone(), report["b"]["damage"].clone())
    };
    assert_eq!(fight(catalog), fight(&whole));
}
