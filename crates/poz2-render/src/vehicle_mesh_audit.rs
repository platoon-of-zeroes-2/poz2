//! Every vehicle of the five armies, stock and with each of its
//! upgrades, against the mesh sets, animator defaults and spawn actions of the live
//! archives (BUG-299). The expected look is worked out here from the retail files alone, then
//! compared with what the renderer's toggles show.

use crate::hull_plates::{HullPlates, HullSide};
use crate::vehicle_meshes::{self, DEFAULT_STATES_SET};
use crate::units::{self, PreloadedUnitArt, ToggleCtx, UnitArtKind, VehiclePartMeta, VisualToggle};
use poz2_art::RgoMeshSet;
use poz2_sim::{ArmyStatsDb, MatchSetup, SimWorld, Squad};
use std::collections::{BTreeMap, BTreeSet, HashMap};

fn live_vfs() -> Option<poz2_vfs::Vfs> {
    let dir = poz2_vfs::discover_coh2_install(None).ok()?;
    poz2_vfs::Vfs::mount(&dir, "english").ok()
}

struct Hull {
    names: Vec<String>,
    metas: Vec<VehiclePartMeta>,
    sets: Vec<RgoMeshSet>,
    baked: Vec<poz2_sim::PintleVisualKind>,
}

impl Hull {
    fn load(vfs: &poz2_vfs::Vfs, kind: UnitArtKind, path: &'static str) -> Self {
        let mut art = PreloadedUnitArt::load_targets(vfs, [(kind, path)]);
        let model = art.models.remove(&kind).unwrap_or_else(|| panic!("{path} loads"));
        let sets = art.mesh_sets.remove(&kind).unwrap_or_default();
        let baked = units::baked_pintle_kinds(&model.submeshes);
        Self {
            names: model.submeshes.iter().map(|s| s.name.clone()).collect(),
            metas: model.submeshes.iter().map(|s| units::vehicle_part_meta(s, &sets, &baked)).collect(),
            sets,
            baked,
        }
    }

    /// Optional parts shown on `sq`.
    fn shown(&self, sq: &Squad) -> BTreeSet<String> {
        let vs = units::render_visual_states(sq);
        let ctx = ToggleCtx::for_squad(sq, &vs);
        self.names
            .iter()
            .zip(&self.metas)
            .filter(|(_, m)| m.toggle.as_ref().is_some_and(|t| t.visible(&ctx)))
            .map(|(n, _)| n.clone())
            .collect()
    }

    fn defaults(&self) -> BTreeMap<String, String> {
        self.sets
            .iter()
            .filter(|s| s.name == DEFAULT_STATES_SET)
            .flat_map(|s| &s.conditions)
            .map(|c| (c.machine.clone(), c.state.clone().unwrap_or_default()))
            .collect()
    }

    /// `rgo:` parts the retail animator shows in `states`. Parts a pintle machine decides
    /// are left out: the fitted weapon sets those, not an animator action.
    fn retail_shown(&self, states: &BTreeMap<String, String>) -> BTreeSet<String> {
        let holds = |set: &RgoMeshSet| {
            let machines: BTreeSet<&str> = set.conditions.iter().map(|c| c.machine.as_str()).collect();
            machines.into_iter().all(|m| {
                let now = match m {
                    "damage_state" => Some("healthy"),
                    _ => states.get(m).map(String::as_str),
                };
                let mine = || set.conditions.iter().filter(|c| c.machine == m && c.state.is_some());
                let is = |c: &poz2_art::RgoCondition| c.state.as_deref() == now;
                let positive = mine().filter(|c| !c.negate).count() == 0 || mine().any(|c| !c.negate && is(c));
                positive && !mine().any(|c| c.negate && is(c))
            })
        };
        self.names
            .iter()
            .filter(|n| !self.pintle_driven(n))
            .filter_map(|n| n.strip_prefix("rgo:").map(|keys| (n, keys)))
            .filter(|(_, keys)| keys.split('+').any(|k| self.sets.iter().any(|s| s.name == k && holds(s))))
            .map(|(n, _)| n.clone())
            .collect()
    }

    fn pintle_driven(&self, name: &str) -> bool {
        name.strip_prefix("rgo:").is_some_and(|keys| {
            keys.split('+').any(|k| {
                self.sets
                    .iter()
                    .any(|s| s.name == k && s.conditions.iter().any(|c| units::is_pintle_machine(&c.machine)))
            })
        })
    }
}

/// Every vehicle blueprint the five armies field, by retail squad.
fn vehicle_blueprints(db: &ArmyStatsDb) -> BTreeMap<String, poz2_sim::UnitBlueprintStats> {
    let mut out = BTreeMap::new();
    let named = [
        &db.soviet_t34,
        &db.german_panzer4,
        &db.soviet_t34_85,
        &db.soviet_kv8,
        &db.soviet_kv1,
        &db.soviet_is2,
        &db.german_tiger,
        &db.aef_sherman,
        &db.aef_pershing,
        &db.okw_panzer4,
        &db.okw_king_tiger,
        &db.british_cromwell,
        &db.british_churchill,
    ];
    let all = db.roster_units.values().chain(db.doctrine_units.values()).chain(db.extended_roster.values()).chain(named);
    for bp in all {
        if bp.role.is_vehicle() && !bp.retail_squad.is_empty() {
            out.entry(bp.retail_squad.clone()).or_insert_with(|| bp.clone());
        }
    }
    out
}

/// `animator_set_state` actions below `t`, lowercase, in order.
fn animator_actions(t: &poz2_rgd::RgdTable, out: &mut Vec<(String, String)>) {
    let s = |k: &str| t.get(k).and_then(poz2_rgd::RgdValue::as_str).unwrap_or("").to_ascii_lowercase();
    if s("$REF").ends_with("animator_set_state.lua") {
        out.push((s("state_machine_name"), s("do_action_state_name")));
    }
    for e in &t.entries {
        if let Some(sub) = e.value.as_table() {
            animator_actions(sub, out);
        }
    }
}

/// Spawn actions of the vehicle entity of each retail squad.
struct SpawnActions<'a> {
    vfs: &'a poz2_vfs::Vfs,
    sbps: HashMap<String, String>,
    ebps: HashMap<String, String>,
}

impl<'a> SpawnActions<'a> {
    fn new(vfs: &'a poz2_vfs::Vfs) -> Self {
        let index = |dir: &str| -> HashMap<String, String> {
            vfs.iter()
                .filter(|e| e.vfs_path.starts_with(&format!("attrib/{dir}/")) && e.vfs_path.ends_with(".rgd"))
                .filter_map(|e| {
                    let stem = e.vfs_path.rsplit('/').next()?.strip_suffix(".rgd")?;
                    Some((stem.to_string(), e.vfs_path.clone()))
                })
                .collect()
        };
        Self { vfs, sbps: index("sbps"), ebps: index("ebps") }
    }

    fn read(&self, path: &str) -> poz2_rgd::RgdTable {
        poz2_rgd::RgdFile::parse(&self.vfs.read(path).expect(path)).expect(path).root
    }

    fn of(&self, squad: &str) -> Vec<(String, String)> {
        let mut out = Vec::new();
        let Some(path) = self.sbps.get(squad) else { return out };
        let root = self.read(path);
        let Some(list) = root.get_path(&["squad_loadout_ext", "unit_list"]).and_then(poz2_rgd::RgdValue::as_table) else {
            return out;
        };
        for e in &list.entries {
            let ty = e.value.as_table().and_then(|t| t.get("type")).and_then(poz2_rgd::RgdValue::as_str);
            let Some(entity) = ty.and_then(|t| self.ebps.get(&t.to_ascii_lowercase())) else { continue };
            let root = self.read(entity);
            if let Some(t) = root.get_path(&["action_apply_ext", "actions"]).and_then(poz2_rgd::RgdValue::as_table) {
                animator_actions(t, &mut out);
            }
        }
        out
    }
}

/// Every vehicle's squad on an empty map.
fn live_vehicles(db: &ArmyStatsDb) -> BTreeMap<String, Squad> {
    let setup = MatchSetup {
        seed: 299,
        players: vec![(0, poz2_sim::Faction::Soviet), (1, poz2_sim::Faction::Wehrmacht)],
    };
    let mut world = SimWorld::from_map_with_setup(crate::fog::tests::flat_map(), db.clone(), &setup);
    world.players[0].popcap_max = 10_000;
    let mut out = BTreeMap::new();
    for (name, bp) in vehicle_blueprints(db) {
        if let Some(id) = world.spawn_blueprint(0, bp) {
            out.insert(name, world.squads.remove(&id).expect("spawned"));
        }
    }
    out
}

fn with_upgrade(base: &Squad, stem: &str) -> Squad {
    let mut sq = base.clone();
    sq.installed_upgrades.push(stem.to_string());
    if stem.contains("72k_aa_gun") {
        sq.has_quad_fifty = true;
    }
    sq
}

/// Upgrades `base` can fit: its kit's, and every one its visuals or weapons read.
fn upgrades_of(db: &ArmyStatsDb, name: &str, base: &Squad) -> BTreeSet<String> {
    let v = &base.retail_visuals;
    let mut out: BTreeSet<String> =
        db.squad_kits.get(name).map_or(&[][..], |k| k.upgrades.as_slice()).iter().map(|u| u.stem.clone()).collect();
    out.extend(v.upgrade_states.iter().map(|(u, _)| u.clone()));
    out.extend(v.upgrade_pintles.iter().map(|(u, _)| u.clone()));
    out.extend(base.secondary_weapons.iter().filter_map(|w| w.required_upgrade.clone()));
    out
}

/// The renderer against the retail state machines, for every vehicle and upgrade.
#[test]
fn bug299_every_vehicle_and_upgrade_shows_its_retail_mesh_sets() {
    let Some(vfs) = live_vfs() else { return };
    let db = ArmyStatsDb::load_from_vfs(&vfs);
    let spawns = SpawnActions::new(&vfs);
    let mut hulls: HashMap<UnitArtKind, Hull> = HashMap::new();
    let (mut wrong, mut looks, mut vehicles) = (Vec::new(), 0, 0);
    for (name, base) in live_vehicles(&db) {
        let kind = UnitArtKind::for_squad_unit(base.origin_faction.code(), &base);
        let Some(path) = units::retail_rgm_of(kind).filter(|p| units::is_ground_vehicle_rgm(p)) else { continue };
        let hull = hulls.entry(kind).or_insert_with(|| Hull::load(&vfs, kind, path));
        vehicles += 1;
        let mut stock = hull.defaults();
        for (machine, state) in spawns.of(&name) {
            stock.insert(machine, state);
        }
        // The Carrier's `.rgo` reads `variety_name`, its upgrade writes `variant`.
        let has_variant = stock.contains_key("variant");
        let fit = |states: &mut BTreeMap<String, String>, up: &str| {
            for (_, s) in base.retail_visuals.upgrade_states.iter().filter(|(u, _)| u == up) {
                let machine = s.machine.to_ascii_lowercase();
                let machine = if machine == "variant" && !has_variant { "variety_name".into() } else { machine };
                states.insert(machine, s.state.to_ascii_lowercase());
            }
            if up.contains("72k_aa_gun") {
                states.insert("upgrade_quad50cal".into(), "true".into());
            }
        };
        // Some squads spawn with an upgrade fitted (the 222's 20 mm turret).
        for s in &base.retail_visuals.spawn_states {
            stock.insert(s.machine.to_ascii_lowercase(), s.state.to_ascii_lowercase());
        }
        let mut check = |label: &str, sq: &Squad, states: &BTreeMap<String, String>| {
            looks += 1;
            let want = hull.retail_shown(states);
            let got: BTreeSet<String> =
                hull.shown(sq).into_iter().filter(|n| n.starts_with("rgo:") && !hull.pintle_driven(n)).collect();
            if want != got {
                let missing: Vec<_> = want.difference(&got).collect();
                let extra: Vec<_> = got.difference(&want).collect();
                wrong.push(format!("{name} [{kind:?}] {label}: missing {missing:?}, extra {extra:?}"));
            }
        };
        check("stock", &base, &stock);
        for up in upgrades_of(&db, &name, &base) {
            let mut states = stock.clone();
            fit(&mut states, &up);
            check(&up, &with_upgrade(&base, &up), &states);
        }
    }
    assert!(vehicles > 60 && looks > 100, "{vehicles} vehicles, {looks} looks");
    assert!(wrong.is_empty(), "{} of {looks} looks differ from retail:\n{}", wrong.len(), wrong.join("\n"));
}

/// [`vehicle_meshes::spawn_variant_states`] holds every spawn action that moves a hull's
/// variant off its `.rgo` default, and nothing else.
#[test]
fn bug299_spawn_variant_table_matches_the_live_blueprints() {
    let Some(vfs) = live_vfs() else { return };
    let db = ArmyStatsDb::load_from_vfs(&vfs);
    let spawns = SpawnActions::new(&vfs);
    let mut covered = 0;
    for (name, base) in live_vehicles(&db) {
        let kind = UnitArtKind::for_squad_unit(base.origin_faction.code(), &base);
        let Some(path) = units::retail_rgm_of(kind).filter(|p| units::is_ground_vehicle_rgm(p)) else { continue };
        let sets = units::read_mesh_sets(&vfs, path);
        let read: BTreeSet<&str> = sets
            .iter()
            .filter(|s| s.name != DEFAULT_STATES_SET)
            .flat_map(|s| &s.conditions)
            .map(|c| c.machine.as_str())
            .collect();
        let default = |m: &str| {
            let d = sets.iter().find(|s| s.name == DEFAULT_STATES_SET)?;
            d.conditions.iter().find(|c| c.machine == m)?.state.clone()
        };
        let want: BTreeSet<(String, String)> = spawns
            .of(&name)
            .into_iter()
            .filter(|(m, s)| {
                let kept_by_sim = poz2_sim::AnimatorState { machine: m.clone(), state: s.clone() }.is_skirts();
                vehicle_meshes::uses_rgo_default(m)
                    && !kept_by_sim
                    && read.contains(m.as_str())
                    && default(m).as_ref() != Some(s)
            })
            .collect();
        let got: BTreeSet<(String, String)> = vehicle_meshes::spawn_variant_states(&name)
            .iter()
            .map(|(m, s)| ((*m).to_string(), (*s).to_string()))
            .collect();
        covered += got.len();
        assert_eq!(got, want, "{name}");
    }
    assert!(covered >= 12, "{covered} spawn states");
}

/// Every roof or pintle machine gun an upgrade fits shows its retail gun model.
#[test]
fn bug299_every_top_gunner_upgrade_shows_its_gun() {
    let Some(vfs) = live_vfs() else { return };
    let db = ArmyStatsDb::load_from_vfs(&vfs);
    let mut hulls: HashMap<UnitArtKind, Hull> = HashMap::new();
    let mut fitted = BTreeSet::new();
    for (name, base) in live_vehicles(&db) {
        let kind = UnitArtKind::for_squad_unit(base.origin_faction.code(), &base);
        let Some(path) = units::retail_rgm_of(kind).filter(|p| units::is_ground_vehicle_rgm(p)) else { continue };
        // The 251's flamethrowers sit on the same mounts but are hull parts, not gun models
        // (`bug299_shared_hulls_draw_one_variant_each` covers them).
        let gunners = base.secondary_weapons.iter().filter(|w| {
            w.mount == poz2_sim::SecondaryMount::Pintle && !w.weapon_stem.contains("flame") && !w.weapon_stem.contains("flammen")
        });
        for up in gunners.filter_map(|w| w.required_upgrade.clone()) {
            let hull = hulls.entry(kind).or_insert_with(|| Hull::load(&vfs, kind, path));
            assert!(!hull.baked.is_empty(), "{name}: {path} bakes a pintle gun");
            let gun = |sq: &Squad| hull.shown(sq).iter().any(|n| n.starts_with("pintle:"));
            assert!(gun(&with_upgrade(&base, &up)), "{name} shows the gun of {up}");
            if base.retail_visuals.stock_pintle.is_none() {
                assert!(!gun(&base), "{name} carries no gun before {up}");
            }
            fitted.insert(format!("{kind:?}"));
        }
    }
    for hull in ["UsfSherman76", "GermanTank", "GermanPanther", "GermanStug", "GermanHeavyTank", "SovietHeavyTank"] {
        assert!(fitted.contains(hull), "{hull} in {fitted:?}");
    }
}

/// The looks JD's report names, part by part.
#[test]
fn bug299_shared_hulls_draw_one_variant_each() {
    let Some(vfs) = live_vfs() else { return };
    let db = ArmyStatsDb::load_from_vfs(&vfs);
    let squads = live_vehicles(&db);
    let look = |name: &str, upgrade: Option<&str>| {
        let base = squads.get(name).unwrap_or_else(|| panic!("{name} is fielded"));
        let sq = upgrade.map_or_else(|| base.clone(), |u| with_upgrade(base, u));
        let kind = UnitArtKind::for_squad_unit(sq.origin_faction.code(), &sq);
        Hull::load(&vfs, kind, units::retail_rgm_of(kind).expect("rgm")).shown(&sq)
    };
    let cases: &[(&str, Option<&str>, &[&str], &[&str])] = &[
        ("m4a3_sherman_squad_mp", None, &["healthy_maingun_75mm"], &["healthy_dozer", "healthy_maingun_105mm"]),
        (
            "m4a3_76mm_sherman_bulldozer_squad_mp",
            None,
            &["healthy_dozer", "healthy_maingun_105mm"],
            &["healthy_maingun_75mm"],
        ),
        ("churchill_default_squad_mp", None, &["healthy_frontcaps", "healthy_maingun_barrel"], &["healthy_avre", "healthy_crocodile"]),
        ("churchill_avre_squad_mp", None, &["healthy_avre"], &["healthy_crocodile", "healthy_maingun_barrel", "healthy_frontcaps"]),
        ("churchill_crocodile_mp", None, &["healthy_crocodile", "healthy_maingun_barrel"], &["healthy_avre", "healthy_hull_mg"]),
        ("stug_iii_squad_mp", None, &["healthy_weapon_b"], &["healthy_weapon_a"]),
        ("stug_iii_e_commander_squad_mp", None, &["healthy_weapon_a"], &["healthy_weapon_b"]),
        ("panzer_iv_squad_mp", None, &["healthy_maingun"], &["healthy_maingun_variant", "healthy_armor"]),
        ("kv-8_mp", None, &["healthy_kv8", "healthy_fueltank"], &["healthy_kv1"]),
        ("scout_car_sdkfz221_mp", None, &["healthy_pintle_nest"], &["healthy_maingun_nest", "healthy_maingun"]),
        ("katyusha_bm-13n_squad_mp", None, &["healthy_katyusha"], &["healthy_supply"]),
        (
            "sdkfz_251_halftrack_squad_mp",
            Some("sdkfz_251_halftrack_flammpanzerwagen_upgrade_mp"),
            &["healthy_flame_thrower_left", "healthy_flame_thrower_right"],
            &["mg42_front_shield", "tarp_front_open"],
        ),
    ];
    for (name, upgrade, shown, hidden) in cases {
        let parts = look(name, *upgrade);
        for s in *shown {
            assert!(parts.contains(&format!("rgo:{s}")), "{name} shows {s}: {parts:?}");
        }
        for h in *hidden {
            assert!(!parts.contains(&format!("rgo:{h}")), "{name} hides {h}: {parts:?}");
        }
    }
    // The Flammpanzerwagen trades both MG 42s for its flamethrowers.
    let flame = look("sdkfz_251_halftrack_squad_mp", Some("sdkfz_251_halftrack_flammpanzerwagen_upgrade_mp"));
    assert!(!flame.iter().any(|n| n.starts_with("pintle:")), "{flame:?}");
    let stock = look("sdkfz_251_halftrack_squad_mp", None);
    assert!(stock.contains("pintle:gunner_pintle") && stock.contains("pintle:gunner_pintle_rear"), "{stock:?}");
    let kind = UnitArtKind::GermanHalftrack;
    let mut art = PreloadedUnitArt::load_targets(&vfs, [(kind, units::retail_rgm_of(kind).expect("rgm"))]);
    let model = art.models.remove(&kind).expect("251");
    let z = |name: &str| {
        let zs: Vec<f32> = model
            .submeshes
            .iter()
            .filter(|s| s.name == name)
            .flat_map(|s| s.positions.iter().map(|p| p[2] + s.pivot[2]))
            .collect();
        (zs.iter().copied().fold(f32::MAX, f32::min), zs.iter().copied().fold(f32::MIN, f32::max))
    };
    let (front, rear) = (z("pintle:gunner_pintle"), z("pintle:gunner_pintle_rear"));
    assert!(rear.1 < front.0 && rear.0 < -1.5, "front {front:?} rear {rear:?}");
}

#[test]
fn bug299_undecided_variant_machines_fall_back_to_the_rgo_default() {
    let cond = |m: &str, s: &str| poz2_art::RgoCondition { machine: m.into(), state: Some(s.into()), negate: false };
    let sets = [
        RgoMeshSet { name: "blade".into(), strips: vec![], conditions: vec![cond("tank_variation", "dozer")] },
        RgoMeshSet { name: "short".into(), strips: vec![], conditions: vec![cond("vehicle_variant", "f1")] },
        RgoMeshSet {
            name: DEFAULT_STATES_SET.into(),
            strips: vec![],
            conditions: vec![cond("main_gun_state", "aim"), cond("vehicle_variant", "f2")],
        },
    ];
    let conditions = vec![sets[1].conditions.clone()];
    let defaults = vehicle_meshes::defaults_for(&sets, &conditions);
    assert_eq!(defaults.len(), 1, "only the machines the part reads: {defaults:?}");
    let short = VisualToggle::Sets { tag: units::toggle_tag(&conditions[0]), sets: conditions, defaults };
    let mut vs = poz2_sim::SquadVisualStates::default();
    let shown = |vs: &poz2_sim::SquadVisualStates| {
        short.visible(&ToggleCtx { vs, profile: None, has_quad_fifty: false })
    };
    assert!(!shown(&vs), "the default is the long gun");
    vehicle_meshes::add_spawn_variant_states("panzer_iv_command_squad_mp", &mut vs.animator_states);
    assert!(shown(&vs), "the command tank spawns with the short one");
    assert!(vehicle_meshes::parse_rgo_defaults(b"not an rgo").is_empty());
}

/// Every fielded vehicle's armour is found on all four sides, on the metal a round flying in
/// level at it meets first, so a hit never glows in the air in front of a hull.
#[test]
fn live_every_hulls_armour_is_measured_on_its_metal() {
    let Some(vfs) = live_vfs() else { return };
    let db = ArmyStatsDb::load_from_vfs(&vfs);
    let mut seen = BTreeSet::new();
    let mut wrong = Vec::new();
    for (name, base) in live_vehicles(&db) {
        let kind = UnitArtKind::for_squad_unit(base.origin_faction.code(), &base);
        let Some(path) = units::retail_rgm_of(kind).filter(|p| units::is_ground_vehicle_rgm(p)) else { continue };
        // A glider is wood and cloth, and a Goliath stands lower than the first row measured.
        if ["glider", "goliath"].iter().any(|n| name.contains(n)) || !seen.insert(path) {
            continue;
        }
        let mut art = PreloadedUnitArt::load_targets(&vfs, [(kind, path)]);
        let model = art.models.remove(&kind).unwrap_or_else(|| panic!("{path} loads"));
        let Some(plates) = HullPlates::of(&model.submeshes) else {
            wrong.push(format!("{name}: no armour found"));
            continue;
        };
        for side in HullSide::ALL {
            match plates.near(side, 0.5, 0.5) {
                Some(p) if p.normal.dot(side.faces()) >= 0.0 && p.at.is_finite() => {}
                p => wrong.push(format!("{name} {side:?}: {p:?}")),
            }
        }
    }
    // The Panther's glacis slopes back far behind the front of its simbox (3.7 m).
    let path = units::retail_rgm_of(UnitArtKind::GermanPanther).expect("a Panther");
    let mut art = PreloadedUnitArt::load_targets(&vfs, [(UnitArtKind::GermanPanther, path)]);
    let panther = HullPlates::of(&art.models.remove(&UnitArtKind::GermanPanther).unwrap().submeshes).unwrap();
    let glacis = panther.near(HullSide::Front, 0.5, 0.5).unwrap();
    assert!((2.8..3.4).contains(&glacis.at.z) && glacis.normal.y > 0.6, "{glacis:?}");
    assert!(seen.len() > 40, "{} hulls", seen.len());
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}
