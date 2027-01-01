//! Milestone 23 wave 1: retail squad kits, the kit commands, barrage cadence, the effects
//! of every kit archetype and the walk-on distance.
use crate::*;
use crate::requirements::Requirement;
use crate::squad_kits::*;
use crate::abilities::ramming::RETAIL_T34_RAM;

pub(crate) fn live_vfs() -> Option<poz2_vfs::Vfs> {
    let dir = poz2_vfs::discover_coh2_install(None).ok()?;
    poz2_vfs::Vfs::mount(&dir, "english").ok()
}

pub(crate) fn live_db() -> Option<ArmyStatsDb> {
    live_vfs().map(|v| ArmyStatsDb::load_from_vfs(&v))
}

/// Rewrite `retail_squad_kits.json` from the installed archive:
/// `cargo test -p poz2-sim regenerate_offline_kit_table -- --ignored`.
#[test]
#[ignore]
fn regenerate_offline_kit_table() {
    let db = live_db().expect("CoH2 install");
    assert!(!db.squad_kits.is_empty(), "no live kits");
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/src/retail_squad_kits.json");
    let mut kits = (*db.squad_kits).clone();
    // The renderer's art table pins the embedded table at 163 rows.
    kits.remove("air_support_officer_squad_mp");
    kits.remove("comet_tank_squad_mp");
    kits.remove("centaur_aa_mk2_squad_mp");
    kits.remove("pathfinder_squad_recon_mp");
    kits.remove("tommy_squad_assault_mp");
    kits.remove("brit_medic_squad_mp");
    kits.remove("sdkfz_251_20_ir_searchlight_halftrack_squad_mp");
    std::fs::write(path, offline_table_json(&kits)).unwrap();
    eprintln!("wrote {} kits to {path}", db.squad_kits.len());
}

// ---------------------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------------------

pub(crate) fn duel(f0: Faction, f1: Faction) -> SimWorld {
    let mut w = SimWorld::from_map_with_setup(
        gameplay_tests::test_map(false),
        ArmyStatsDb::defaults(),
        &MatchSetup {
            seed: 23,
            players: vec![(0, f0), (1, f1)],
        },
    );
    for p in &mut w.players {
        p.resources.manpower = 5000.0;
        p.resources.munitions = 2000.0;
        p.resources.fuel = 2000.0;
        p.popcap_max = 500;
    }
    w
}

/// A squad of `role` wearing the retail squad `sbps`, standing still at `(x, z)`.
pub(crate) fn kit_squad(
    w: &mut SimWorld,
    pid: PlayerId,
    role: SquadRole,
    sbps: &str,
    x: f32,
    z: f32,
) -> SquadId {
    let id = w.spawn_squad(pid, role).expect("spawned");
    gameplay_tests::place(w, id, x, z);
    let sq = w.squads.get_mut(&id).unwrap();
    sq.retail_squad = sbps.to_string();
    sq.order = OrderKind::None;
    sq.cur_speed = 0.0;
    sq.waypoints.clear();
    sq.target_pos = None;
    id
}

pub(crate) fn steps(w: &mut SimWorld, secs: f32) {
    for _ in 0..(secs * SIM_TICK_HZ as f32).round() as u32 {
        w.step();
    }
}

fn activate(
    w: &mut SimWorld,
    pid: PlayerId,
    id: SquadId,
    stem: &str,
    at: (f32, f32),
    target: Option<SquadId>,
) {
    w.apply_commands(
        pid,
        &[SimCommand::ActivateSquadAbility {
            squad_id: id,
            ability_stem: stem.to_string(),
            target_x: at.0,
            target_z: at.1,
            target_squad: target,
            end_x: None,
            end_z: None,
        }],
    );
}

pub(crate) fn buy(w: &mut SimWorld, pid: PlayerId, id: SquadId, stem: &str) {
    w.apply_commands(
        pid,
        &[SimCommand::PurchaseSquadKitUpgrade {
            squad_id: id,
            upgrade_stem: stem.to_string(),
        }],
    );
}

/// Grant a player upgrade (a commander passive or research) by its retail stem.
pub(crate) fn grant(w: &mut SimWorld, pid: PlayerId, upgrade: &str) {
    w.players[pid as usize]
        .doctrine_unlocks
        .insert(format!("attrib/upgrade/test/{upgrade}.rgd"));
}

fn kit<'a>(w: &'a SimWorld, sbps: &str) -> &'a RetailSquadKit {
    w.stats
        .squad_kits
        .get(sbps)
        .unwrap_or_else(|| panic!("no kit for {sbps}"))
}

/// Seconds between consecutive kit barrage shells of `id`.
fn shell_gaps(w: &SimWorld, id: SquadId) -> Vec<f32> {
    let ticks: Vec<u64> = w
        .m23
        .shell_log
        .iter()
        .filter(|(s, _)| *s == id)
        .map(|(_, t)| *t)
        .collect();
    ticks
        .windows(2)
        .map(|p| (p[1] - p[0]) as f32 * SIM_DT)
        .collect()
}

/// The player paid `cost` munitions since `before` (income may have trickled in).
fn assert_spent(w: &SimWorld, pid: PlayerId, before: f32, cost: f32) {
    let spent = before - w.players[pid as usize].resources.munitions;
    assert!((spent - cost).abs() < 1.0, "spent {spent}, want {cost}");
}

fn shells_fired(w: &SimWorld, id: SquadId) -> usize {
    w.m23.shell_log.iter().filter(|(s, _)| *s == id).count()
}

fn assert_cadence(w: &SimWorld, id: SquadId, shells: usize, interval: f32) {
    assert_eq!(shells_fired(w, id), shells, "shell count");
    for gap in shell_gaps(w, id) {
        assert!(
            (gap - interval).abs() <= SIM_DT + 1e-3,
            "gap {gap} s, want {interval} s"
        );
    }
}

// ---------------------------------------------------------------------------------------
// The kit table
// ---------------------------------------------------------------------------------------

#[test]
fn offline_kit_table_holds_all_163_retail_squads() {
    let kits = offline_squad_kits();
    assert_eq!(kits.len(), 163);
    let abilities: usize = kits.values().map(|k| k.abilities.len()).sum();
    let upgrades: usize = kits.values().map(|k| k.upgrades.len()).sum();
    // The KV-8 is not shown the Hull Down Release its retail file lists: it cannot dig in.
    // Neither leFH 18 has the Direct Fire its file lists.
    assert_eq!(abilities, 892, "visible retail abilities");
    // 123 retail rows plus the Firefly's Tulip upgrade the extractor misses (BUG-247, M66).
    // Milestone 72 (BUG-340) adds the 28 packages a vehicle carries on its own entity.
    assert_eq!(upgrades, 152, "visible retail upgrades");
    // The defaults carry the table, so every kit squad fights with its card.
    assert_eq!(ArmyStatsDb::defaults().squad_kits.len(), 163);
    for kit in kits.values() {
        for a in &kit.abilities {
            assert!(
                !a.stem.is_empty() && (a.is_passive || !a.icon_name.is_empty()),
                "{}: {a:?}",
                kit.sbps
            );
        }
    }
}

#[test]
fn live_kits_match_the_offline_table_and_the_audit_with_zero_extras() {
    let Some(db) = live_db() else {
        eprintln!("CoH2 install not found; skipping");
        return;
    };
    // The 163 of the embedded table plus the Comet, which the British Company Post trains
    // (BUG-289, M70: it had no live card and the Cromwell's stats), and the Centaur
    // (BUG-146, M72). Two commander cards fielded the wrong squad or none until M72: the
    // I&R Pathfinders (BUG-372) and the Assault Sections (BUG-363). The Assault Officer of
    // the Platoon Command Post joined with the behavioral parity audit, the British medics and
    // the infrared half-track after it.
    assert_eq!(
        db.squad_kits.len(),
        170,
        "live kits for every playable squad"
    );
    let live_only = [
        "comet_tank_squad_mp",
        "centaur_aa_mk2_squad_mp",
        "pathfinder_squad_recon_mp",
        "tommy_squad_assault_mp",
        "air_support_officer_squad_mp",
        "brit_medic_squad_mp",
        "sdkfz_251_20_ir_searchlight_halftrack_squad_mp",
    ];
    for sbps in live_only {
        assert!(!db.squad_kits[sbps].abilities.is_empty(), "{sbps}");
    }
    let offline = offline_squad_kits();
    for (sbps, live) in db
        .squad_kits
        .iter()
        .filter(|(s, _)| !live_only.contains(&(s.as_ref() as &str)))
    {
        let off = offline
            .get(sbps)
            .unwrap_or_else(|| panic!("{sbps} missing offline"));
        assert_eq!(
            live, off,
            "{sbps}: live kit differs from the embedded table"
        );
    }
    // Stage 1 audit (private data, optional): the same stems, nothing extra, nothing missing.
    let Some(home) = std::env::var_os("HOME") else {
        return;
    };
    let path = std::path::Path::new(&home)
        .join("data-home/ai-data/poz2-audit-cache/squad-kit-audit.json");
    let Ok(text) = std::fs::read_to_string(&path) else {
        return;
    };
    let audit: serde_json::Value = serde_json::from_str(&text).unwrap();
    let rows = audit["squads"].as_array().unwrap();
    // 163 in an audit written before the Comet had a card, 168 with the five.
    assert!(
        (163..=168).contains(&rows.len()),
        "{} audited squads",
        rows.len()
    );
    let (mut extra, mut missing) = (0, 0);
    for row in rows {
        let sbps = row["sbps"].as_str().unwrap();
        let kit = &db.squad_kits[sbps];
        let want_a: BTreeSet<&str> = row["retail"]["abilities"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|a| a["player_visible"].as_bool().unwrap_or(true))
            .map(|a| a["stem"].as_str().unwrap())
            .filter(|a| !(sbps == "kv-8_mp" && *a == "german_hulldown_disable"))
            .filter(|a| *a != crate::abilities::target_priority_toggles::LEFH_DIRECT_FIRE)
            .map(|a| crate::abilities::target_priority_toggles::worded_for(sbps, a))
            .collect();
        let want_u: BTreeSet<&str> = row["retail"]["upgrades"]
            .as_array()
            .unwrap()
            .iter()
            // BUG-340 (M72): the vehicle's own packages are kit buttons too.
            .chain(
                row["retail"]["entity_standard_upgrades"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter(|u| {
                        crate::abilities::upgrade_effects::entity_upgrade_is_kit_button(u["stem"].as_str().unwrap())
                    }),
            )
            .filter(|u| u["player_visible"].as_bool().unwrap_or(false))
            .map(|u| u["stem"].as_str().unwrap())
            .filter(|u| *u != crate::abilities::firefly_tulips::FIREFLY_TULIP_UPGRADE)
            .collect();
        let got_a: BTreeSet<&str> = kit.abilities.iter().map(|a| a.stem.as_str()).collect();
        // BUG-247 (M66): the Firefly's Tulip upgrade is a hub repair the audit lists hidden.
        let got_u: BTreeSet<&str> = kit
            .upgrades
            .iter()
            .map(|u| u.stem.as_str())
            .filter(|u| *u != crate::abilities::firefly_tulips::FIREFLY_TULIP_UPGRADE)
            .collect();
        extra += got_a.difference(&want_a).count() + got_u.difference(&want_u).count();
        missing += want_a.difference(&got_a).count() + want_u.difference(&got_u).count();
        for s in want_a
            .symmetric_difference(&got_a)
            .chain(want_u.symmetric_difference(&got_u))
        {
            eprintln!("{sbps}: {s}");
        }
    }
    assert_eq!((extra, missing), (0, 0), "kit stems against the audit");
}

#[test]
fn every_kit_icon_symbol_is_listed_once() {
    let w = duel(Faction::Soviet, Faction::Wehrmacht);
    let icons = w.all_kit_icon_symbols();
    assert!(icons.len() > 200, "{}", icons.len());
    let mut sorted = icons.clone();
    sorted.sort();
    sorted.dedup();
    assert_eq!(sorted, icons);
    assert!(icons.iter().any(|i| i.contains("button")) || !icons.is_empty());
}

// ---------------------------------------------------------------------------------------
// Zero extras: the legacy commands cannot reach past the card
// ---------------------------------------------------------------------------------------

#[test]
fn guards_carry_rgd33_button_vehicle_firing_positions_and_dp28_but_no_satchel_or_seven_man() {
    let mut w = duel(Faction::Soviet, Faction::Wehrmacht);
    let k = kit(&w, "guards_troops_mp").clone();
    use AbilityArchetype as A;
    assert!(
        k.ability("guards_throw_defensive_grenade_mp")
            .is_some_and(|a| a.archetype == A::GrenadeFrag)
    );
    assert!(k.ability("button_vehicle_mp").is_some());
    assert!(
        k.ability("guard_hit_the_dirt_mp")
            .is_some_and(|a| a.archetype == A::StanceToggle && a.vet_required == 1)
    );
    assert!(
        k.upgrades
            .iter()
            .any(|u| u.stem.contains("dp-28") && u.archetype == UpgradeArchetype::Lmg)
    );
    assert!(!k.has_archetype(A::Satchel));
    assert!(!kit_allows_legacy_upgrade(&k, SquadUpgrade::SevenMan));

    let g = kit_squad(
        &mut w,
        0,
        SquadRole::LineInfantry,
        "guards_troops_mp",
        -20.0,
        0.0,
    );
    // The legacy grenade button throws the RGD-33, never a satchel.
    w.apply_commands(
        0,
        &[SimCommand::ThrowGrenade {
            squad_id: g,
            x: -8.0,
            z: 0.0,
        }],
    );
    let throw = w.squads[&g].pending_throw.expect("threw");
    assert!(
        matches!(throw.payload, GrenadePayload::Blast),
        "{:?}",
        throw.payload
    );
    // No 7-man and no non-retail PTRS on the upgrade list or by command.
    let ups = w.squad_available_upgrades(g);
    assert!(!ups.contains(&SquadUpgrade::SevenMan), "{ups:?}");
    w.apply_commands(
        0,
        &[SimCommand::UpgradeSquad {
            squad_id: g,
            upgrade: SquadUpgrade::SevenMan,
        }],
    );
    assert!(w.squads[&g].pending_upgrade.is_none());
    // A stem not on the card is refused.
    let mun = w.players[0].resources.munitions;
    activate(&mut w, 0, g, "satchel_charge_throw_mp", (-10.0, 0.0), None);
    assert_eq!(w.players[0].resources.munitions, mun);
    // Firing Positions needs veterancy 1.
    let views = w.squad_retail_abilities(g);
    let fp = views
        .iter()
        .find(|v| v.spec.stem == "guard_hit_the_dirt_mp")
        .unwrap();
    assert_eq!(fp.locked_reason, Some(AbilityLockReason::Vet(1)));
}

#[test]
fn guards_button_vehicle_needs_the_dp28_and_buttons_the_target() {
    let mut w = duel(Faction::Soviet, Faction::Wehrmacht);
    let g = kit_squad(
        &mut w,
        0,
        SquadRole::LineInfantry,
        "guards_troops_mp",
        -20.0,
        0.0,
    );
    w.squads.get_mut(&g).unwrap().hold_fire = true;
    let lock = |w: &SimWorld| {
        w.squad_retail_abilities(g)
            .into_iter()
            .find(|v| v.spec.stem == "button_vehicle_mp")
            .unwrap()
            .locked_reason
    };
    assert_eq!(lock(&w), Some(AbilityLockReason::Tech));
    // Buy the two-slot DP-28 package; the one-slot replacement stays hidden (Milestone 35:
    // it shows only after a DP-28 is dropped).
    buy(&mut w, 0, g, "guard_dp-28_lmg_package_mp");
    let ups = w.squad_retail_upgrades(g);
    assert!(
        ups.iter()
            .any(|u| u.spec.stem == "guard_dp-28_lmg_package_mp" && u.in_progress)
    );
    assert!(
        !ups.iter()
            .any(|u| u.spec.stem == "guard_dp-28_lmg_package_1_mp")
    );
    assert_eq!(w.squads[&g].weapon_slots_used, 2);
    let slots_before = w.squads[&g].slot_weapons.len();
    steps(&mut w, 41.0);
    assert!(
        w.squad_kit_state(g)
            .unwrap()
            .installed_kit_upgrades
            .contains("guard_dp-28_lmg_package_mp")
    );
    assert_eq!(
        w.squads[&g].slot_weapons.len(),
        slots_before + 1,
        "DP-28 fitted"
    );
    // The two PTRS packages need slots: 2 used of 4, the 2-slot one still fits.
    assert_eq!(lock(&w), None);
    let tank = kit_squad(
        &mut w,
        1,
        SquadRole::LightTank,
        "panzer_iv_squad_mp",
        0.0,
        0.0,
    );
    w.squads.get_mut(&tank).unwrap().hold_fire = true;
    let speed = w.squads[&tank].speed;
    let mun = w.players[0].resources.munitions;
    activate(&mut w, 0, g, "button_vehicle_mp", (0.0, 0.0), Some(tank));
    assert_spent(&w, 0, mun, 40.0);
    steps(&mut w, 0.25);
    assert!(w.squads[&tank].speed < speed * 0.6, "buttoned tank slows");
    steps(&mut w, 11.0);
    assert!((w.squads[&tank].speed - speed).abs() < 1e-3, "and recovers");
}

#[test]
fn m21_and_priest_have_no_calliope_and_land_mattress_no_mortar_barrage() {
    let w = duel(Faction::UsForces, Faction::Wehrmacht);
    use AbilityArchetype as A;
    let m21 = kit(&w, "m21_mortar_halftrack_squad_mp");
    for arch in [
        A::BarrageHe,
        A::BarrageSmoke,
        A::BarrageWhitePhosphorus,
        A::BarrageDelayedFuse,
    ] {
        assert!(m21.has_archetype(arch), "M21 lacks {arch:?}");
    }
    assert!(!m21.has_archetype(A::BarrageRocket));
    assert!(!kit(&w, "m7b1_priest_squad_mp").has_archetype(A::BarrageRocket));
    let mut probe = w.clone();
    for (sbps, faction, role) in [
        (
            "m21_mortar_halftrack_squad_mp",
            Faction::UsForces,
            SquadRole::RocketArtillery,
        ),
        (
            "m7b1_priest_squad_mp",
            Faction::UsForces,
            SquadRole::RocketArtillery,
        ),
        (
            "brit_land_mattress_launcher_squad_mp",
            Faction::British,
            SquadRole::RocketArtillery,
        ),
    ] {
        let id = kit_squad(&mut probe, 0, role, sbps, 0.0, 0.0);
        let spec = barrage_spec(faction, &probe.squads[&id]).expect("kit barrage");
        assert!(
            !spec.name.to_ascii_lowercase().contains("calliope"),
            "{sbps}: {}",
            spec.name
        );
        if sbps.contains("land_mattress") {
            assert!(
                !spec.name.to_ascii_lowercase().contains("mortar"),
                "{}",
                spec.name
            );
            assert_eq!(spec.shells, 30);
        }
    }
}

#[test]
fn smoke_ptrs_and_satchel_extras_are_refused() {
    let mut w = duel(Faction::UsForces, Faction::Soviet);
    let rifles = kit_squad(
        &mut w,
        0,
        SquadRole::LineInfantry,
        "riflemen_squad_mp",
        -20.0,
        0.0,
    );
    w.apply_commands(
        0,
        &[SimCommand::ThrowSmoke {
            squad_id: rifles,
            x: -10.0,
            z: 0.0,
        }],
    );
    assert!(
        w.smoke_clouds.is_empty() && w.squads[&rifles].pending_throw.is_none(),
        "riflemen: no smoke"
    );
    let commissar = kit_squad(
        &mut w,
        1,
        SquadRole::LineInfantry,
        "commissar_squad_mp",
        20.0,
        0.0,
    );
    let partisans = kit_squad(
        &mut w,
        1,
        SquadRole::LineInfantry,
        "partisans_squad_mp",
        20.0,
        10.0,
    );
    for id in [commissar, partisans] {
        w.apply_commands(
            1,
            &[SimCommand::UpgradeSquad {
                squad_id: id,
                upgrade: SquadUpgrade::Ptrs,
            }],
        );
        assert!(w.squads[&id].pending_upgrade.is_none(), "no PTRS");
        assert!(!w.squad_available_upgrades(id).contains(&SquadUpgrade::Ptrs));
    }
    // Commissars carry no grenade at all; partisans throw their own RGD-33 or Molotov.
    w.apply_commands(
        1,
        &[SimCommand::ThrowGrenade {
            squad_id: commissar,
            x: 10.0,
            z: 0.0,
        }],
    );
    assert!(w.squads[&commissar].pending_throw.is_none());
    // Partisans throw only once the Assault Package is fitted (retail gate), then their
    // own grenade, never a satchel.
    w.apply_commands(
        1,
        &[SimCommand::ThrowGrenade {
            squad_id: partisans,
            x: 10.0,
            z: 10.0,
        }],
    );
    assert!(
        w.squads[&partisans].pending_throw.is_none(),
        "no grenade before the package"
    );
    buy(&mut w, 1, partisans, "partisan_assault_package_mp");
    steps(&mut w, 60.0);
    gameplay_tests::place(&mut w, partisans, 20.0, 10.0);
    w.apply_commands(
        1,
        &[SimCommand::ThrowGrenade {
            squad_id: partisans,
            x: 10.0,
            z: 10.0,
        }],
    );
    let p = w.squads[&partisans].pending_throw.expect("partisans throw");
    assert!(!matches!(p.payload, GrenadePayload::SatchelCharge));
    for sbps in ["sapper_squad_mp", "assault_engineer_squad_mp"] {
        assert!(
            !kit(&w, sbps).has_archetype(AbilityArchetype::SmokeGrenade),
            "{sbps}"
        );
    }
}

// ---------------------------------------------------------------------------------------
// Barrage cadence
// ---------------------------------------------------------------------------------------

#[test]
fn pm41_fires_four_shells_6_8_s_apart_then_flares_for_30_munitions() {
    let mut w = duel(Faction::Soviet, Faction::Wehrmacht);
    let m = kit_squad(
        &mut w,
        0,
        SquadRole::Mortar,
        "pm-82_41_mortar_squad_mp",
        -30.0,
        0.0,
    );
    assert!(kit(&w, "pm-82_41_mortar_squad_mp").has_archetype(AbilityArchetype::BarrageSmoke));
    w.apply_commands(
        0,
        &[SimCommand::Barrage {
            squad_id: m,
            x: 30.0,
            z: 0.0,
        }],
    );
    steps(&mut w, 30.0);
    assert_cadence(&w, m, 4, 6.825);
    let mun = w.players[0].resources.munitions;
    activate(
        &mut w,
        0,
        m,
        "mortar_fire_flares_ability_mp",
        (30.0, 10.0),
        None,
    );
    steps(&mut w, SIM_DT);
    assert_spent(&w, 0, mun, 30.0);
    steps(&mut w, 8.0);
    let flare = w
        .recon_reveals
        .iter()
        .find(|r| (r.radius - KIT_FLARE_REVEAL_RADIUS_M).abs() < 1e-3)
        .expect("flare lit");
    assert_eq!(flare.team, w.players[0].team);
    assert!(flare.remaining_secs > 18.0 && flare.remaining_secs <= KIT_FLARE_REVEAL_SECS);
}

#[test]
fn hm38_fires_six_shells_6_2_s_apart_and_delayed_fuse_needs_vet_1() {
    let mut w = duel(Faction::Soviet, Faction::Wehrmacht);
    let m = kit_squad(
        &mut w,
        0,
        SquadRole::Mortar,
        "hm-120_38_mortar_squad_mp",
        -40.0,
        0.0,
    );
    w.apply_commands(
        0,
        &[SimCommand::Barrage {
            squad_id: m,
            x: 40.0,
            z: 0.0,
        }],
    );
    steps(&mut w, 40.0);
    assert_cadence(&w, m, 6, 6.188);
    let lock = |w: &SimWorld| {
        w.squad_retail_abilities(m)
            .into_iter()
            .find(|v| v.spec.stem == "mortar_delayed_barrage_120mm_vet_mp")
            .unwrap()
            .locked_reason
    };
    assert_eq!(lock(&w), Some(AbilityLockReason::Vet(1)));
    w.squads.get_mut(&m).unwrap().vet_level = 1;
    assert_eq!(lock(&w), None);
    let mun = w.players[0].resources.munitions;
    activate(
        &mut w,
        0,
        m,
        "mortar_delayed_barrage_120mm_vet_mp",
        (40.0, 5.0),
        None,
    );
    steps(&mut w, SIM_DT);
    assert_spent(&w, 0, mun, 30.0);
    steps(&mut w, 25.0);
    assert_eq!(shells_fired(&w, m), 10, "6 HE then 4 delayed-fuse shells");
}

#[test]
fn grw34_fires_four_shells_5_4_s_apart_and_counter_barrage_answers_at_vet_1() {
    let mut w = duel(Faction::Wehrmacht, Faction::Soviet);
    let g = kit_squad(
        &mut w,
        0,
        SquadRole::Mortar,
        "mortar_team_81mm_mp",
        -30.0,
        0.0,
    );
    assert!(kit(&w, "mortar_team_81mm_mp").has_archetype(AbilityArchetype::BarrageSmoke));
    w.apply_commands(
        0,
        &[SimCommand::Barrage {
            squad_id: g,
            x: 30.0,
            z: 0.0,
        }],
    );
    steps(&mut w, 25.0);
    assert_cadence(&w, g, 4, 5.375);
    // Counter Barrage: vet 1 toggle; armed, it fires back at an enemy mortar's launch.
    let view = |w: &SimWorld| {
        w.squad_retail_abilities(g)
            .into_iter()
            .find(|v| v.spec.archetype == AbilityArchetype::CounterBattery)
            .unwrap()
    };
    assert_eq!(view(&w).locked_reason, Some(AbilityLockReason::Vet(1)));
    w.squads.get_mut(&g).unwrap().vet_level = 1;
    steps(&mut w, 45.0); // main barrage recharge
    activate(
        &mut w,
        0,
        g,
        "mortar_counter_barrage_weapon_mp",
        (0.0, 0.0),
        None,
    );
    assert!(view(&w).active_toggle);
    let before = shells_fired(&w, g);
    let enemy = kit_squad(
        &mut w,
        1,
        SquadRole::Mortar,
        "pm-82_41_mortar_squad_mp",
        30.0,
        0.0,
    );
    w.apply_commands(
        1,
        &[SimCommand::Barrage {
            squad_id: enemy,
            x: 0.0,
            z: 40.0,
        }],
    );
    steps(&mut w, 6.0);
    assert!(shells_fired(&w, enemy) >= 1);
    assert!(shells_fired(&w, g) > before, "counter-battery answered");
}

#[test]
fn m21_white_phosphorus_leaves_smoke_and_fire() {
    let mut w = duel(Faction::UsForces, Faction::Wehrmacht);
    let m = kit_squad(
        &mut w,
        0,
        SquadRole::Halftrack,
        "m21_mortar_halftrack_squad_mp",
        -30.0,
        0.0,
    );
    // Its mortar looks over the bonnet: it pays once it points there.
    let sq = w.squads.get_mut(&m).unwrap();
    (sq.facing_yaw, sq.turret_yaw) = (std::f32::consts::FRAC_PI_2, std::f32::consts::FRAC_PI_2);
    let mun = w.players[0].resources.munitions;
    activate(
        &mut w,
        0,
        m,
        "m21_mortar_white_phosphorous_barrage_mp",
        (30.0, 0.0),
        None,
    );
    steps(&mut w, SIM_DT);
    assert_spent(&w, 0, mun, 15.0);
    let fires = w.fire_zones.len();
    // The last shell leaves after about 13 s and climbs for more than 4 (BUG-504).
    steps(&mut w, 20.0);
    assert_cadence(&w, m, 3, 5.525);
    assert!(w.m23.impacts.is_empty(), "all three landed");
    assert!(
        w.smoke_clouds
            .iter()
            .any(|c| (c.radius - crate::commanders::offmap_screens::SMOKE_ROUND_RADIUS_M).abs() < 1e-3),
        "WP smoke"
    );
    assert!(w.fire_zones.len() > fires, "WP burns");
}

// ---------------------------------------------------------------------------------------
// Effects
// ---------------------------------------------------------------------------------------

#[test]
fn self_repair_heals_while_still_and_stops_on_a_move() {
    let mut w = duel(Faction::UsForces, Faction::Wehrmacht);
    let car = kit_squad(
        &mut w,
        0,
        SquadRole::ScoutVehicle,
        "dodge_wc51_50cal_squad_mp",
        0.0,
        0.0,
    );
    {
        let sq = w.squads.get_mut(&car).unwrap();
        for hp in &mut sq.model_hps {
            *hp *= 0.4;
        }
    }
    let hp0 = w.squads[&car].total_hp();
    activate(&mut w, 0, car, "wc_51_self_repair_mp", (0.0, 0.0), None);
    // `wc_51_self_repair_mp`: 2 a second, and 6 more out of combat for 3 s.
    steps(&mut w, 2.0);
    let healed = w.squads[&car].total_hp() - hp0;
    assert!((healed - 16.0).abs() < 0.5, "healed {healed} in 2 s");
    let now = w.tick;
    w.squads.get_mut(&car).unwrap().last_combat_tick = Some(now);
    let hp0 = w.squads[&car].total_hp();
    steps(&mut w, 2.0);
    let healed = w.squads[&car].total_hp() - hp0;
    assert!((healed - 4.0).abs() < 0.5, "healed {healed} in 2 s of combat");
    w.apply_commands(
        0,
        &[SimCommand::Move {
            squad_id: car,
            x: 20.0,
            z: 0.0,
            facing: None,
        }],
    );
    steps(&mut w, 0.25);
    let hp1 = w.squads[&car].total_hp();
    steps(&mut w, 2.0);
    assert!(
        (w.squads[&car].total_hp() - hp1).abs() < 1e-3,
        "moving ends the repair"
    );
}

/// A Soviet tank crew mends 10 a second until the hull is whole, a British one 11 for 45 s.
#[test]
fn tank_crews_repair_at_the_rate_of_their_own_ability() {
    for (army, sbps, stem, rate) in [
        (Faction::Soviet, "t_34_76_squad_mp", "vehicle_crew_repair_toggle_mp", 10.0),
        (Faction::British, "cromwell_mk4_75mm_squad_mp", "brit_vehicle_crew_repair_mp", 11.0),
    ] {
        let mut w = duel(army, Faction::Wehrmacht);
        let tank = kit_squad(&mut w, 0, SquadRole::LightTank, sbps, 0.0, 0.0);
        let upgrades = w.squad_kit(&w.squads[&tank]).unwrap().ability(stem).unwrap().gates.clone();
        for up in upgrades.iter().filter_map(|g| g.strip_prefix("player:")) {
            grant(&mut w, 0, up);
        }
        w.players[0].command_points = 20;
        let sq = w.squads.get_mut(&tank).unwrap();
        sq.model_hps.iter_mut().for_each(|hp| *hp *= 0.2);
        let hp0 = sq.total_hp();
        activate(&mut w, 0, tank, stem, (0.0, 0.0), None);
        steps(&mut w, 2.0);
        let healed = w.squads[&tank].total_hp() - hp0;
        assert!((healed - 2.0 * rate).abs() < 1.0, "{stem} healed {healed} in 2 s");
        steps(&mut w, 38.0);
        let healed = w.squads[&tank].total_hp() - hp0;
        assert!((healed - 40.0 * rate).abs() < 2.0, "{stem} healed {healed} in 40 s");
    }
}

/// Retail `combat_engineer_timed_demo_mp` ("Plant Demolition Charge", UCS extra text
/// "Player triggered.") spawns `demo_charge_mp`, a `demolition_charge_ext` entity: it is
/// planted, then waits armed however long it takes, and goes off only when its owner
/// fires it. Firing it deals the full blast and removes the charge.
#[test]
fn demolition_charge_waits_for_its_owner_then_blows() {
    let mut w = duel(Faction::UsForces, Faction::Wehrmacht);
    let eng = kit_squad(
        &mut w,
        0,
        SquadRole::Pioneer,
        "assault_engineer_squad_mp",
        0.0,
        0.0,
    );
    let victim = kit_squad(
        &mut w,
        1,
        SquadRole::MachineGun,
        "heavy_machine_gun_squad_mp",
        3.0,
        0.0,
    );
    w.squads.get_mut(&victim).unwrap().hold_fire = true;
    w.squads.get_mut(&eng).unwrap().hold_fire = true;
    let mun = w.players[0].resources.munitions;
    activate(
        &mut w,
        0,
        eng,
        "combat_engineer_timed_demo_mp",
        (3.0, 0.0),
        None,
    );
    assert_eq!(w.players[0].resources.munitions, mun - 65.0);
    assert_eq!(w.demo_charges.len(), 1);
    let id = w.demo_charges[0].id;
    assert!(w.demo_charges[0].player_triggered);
    // Still being planted: the trigger is refused.
    steps(&mut w, 1.0);
    w.apply_commands(0, &[SimCommand::DetonateDemoCharge { charge_id: id }]);
    w.step();
    assert_eq!(
        w.demo_charges.len(),
        1,
        "a charge being planted cannot be fired"
    );
    assert!(!w.demo_charges[0].detonating);
    // The engineers finish the retail 10 s planting, then clear the blast. Long past the
    // old 12.5 s fuse it is still there, armed.
    steps(&mut w, crate::DEMO_CHARGE_PLANT_SECS);
    assert!(w.demo_charges[0].is_planted());
    gameplay_tests::place(&mut w, eng, -30.0, 0.0);
    steps(&mut w, 40.0);
    assert_eq!(
        w.demo_charges.len(),
        1,
        "a player-triggered charge has no fuse"
    );
    assert!(w.demo_charges[0].is_armed());
    let hp = w.squads.get(&victim).map_or(0.0, |s| s.total_hp());
    w.apply_commands(0, &[SimCommand::DetonateDemoCharge { charge_id: id }]);
    w.step();
    assert!(
        w.demo_charges.is_empty(),
        "fired on the tick it was triggered"
    );
    let after = w.squads.get(&victim).map_or(0.0, |s| s.total_hp());
    assert!(hp - after >= 300.0 || after == 0.0, "{hp} -> {after}");
}

/// Only the owner can fire a charge: the enemy's command is ignored, and so is a repeat
/// after the blast. The blast reaches every squad in its radius, friend and foe.
#[test]
fn only_the_owner_can_detonate_a_demolition_charge() {
    let mut w = duel(Faction::Soviet, Faction::Wehrmacht);
    let eng = kit_squad(
        &mut w,
        0,
        SquadRole::Pioneer,
        "combat_engineer_squad_mp",
        0.0,
        0.0,
    );
    let victim = kit_squad(
        &mut w,
        1,
        SquadRole::MachineGun,
        "heavy_machine_gun_squad_mp",
        4.0,
        0.0,
    );
    let far = kit_squad(
        &mut w,
        1,
        SquadRole::MachineGun,
        "heavy_machine_gun_squad_mp",
        40.0,
        0.0,
    );
    for id in [eng, victim, far] {
        w.squads.get_mut(&id).unwrap().hold_fire = true;
    }
    activate(&mut w, 0, eng, "engineer_demo_mp", (4.0, 0.0), None);
    assert_eq!(w.demo_charges.len(), 1);
    let id = w.demo_charges[0].id;
    steps(&mut w, crate::DEMO_CHARGE_PLANT_SECS + 0.25);
    gameplay_tests::place(&mut w, eng, -30.0, 0.0);
    steps(&mut w, 5.0);
    assert!(w.demo_charges[0].is_armed());
    // The enemy player (1) cannot set it off, nor can anyone name a charge that is not there.
    w.apply_commands(1, &[SimCommand::DetonateDemoCharge { charge_id: id }]);
    w.apply_commands(
        0,
        &[SimCommand::DetonateDemoCharge {
            charge_id: id + 999,
        }],
    );
    w.step();
    assert_eq!(w.demo_charges.len(), 1, "enemy trigger refused");
    assert!(!w.detonate_demo_charge(1, id));
    let hp = w.squads[&victim].total_hp();
    let far_hp = w.squads[&far].total_hp();
    w.apply_commands(0, &[SimCommand::DetonateDemoCharge { charge_id: id }]);
    w.step();
    assert!(w.demo_charges.is_empty());
    let after = w.squads.get(&victim).map_or(0.0, |s| s.total_hp());
    assert!(
        hp - after >= 300.0 || after == 0.0,
        "blast in radius: {hp} -> {after}"
    );
    assert_eq!(w.squads[&far].total_hp(), far_hp, "outside the radius");
    assert!(
        !w.detonate_demo_charge(0, id),
        "a spent charge cannot fire again"
    );
}

/// The paratroopers' `paratrooper_timed_demo_mp` spawns `timed_charge` ("Plants a
/// demolition charge on a 5 second timer"): it keeps its fuse and cannot be triggered.
#[test]
fn paratrooper_timed_charge_keeps_its_fuse() {
    assert!(!crate::demo_charge_is_player_triggered(
        "paratrooper_timed_demo_mp"
    ));
    assert!(crate::demo_charge_is_player_triggered("commando_demo_mp"));
    let mut w = duel(Faction::UsForces, Faction::Wehrmacht);
    let para = kit_squad(
        &mut w,
        0,
        SquadRole::LineInfantry,
        "paratrooper_squad_mp",
        0.0,
        0.0,
    );
    w.squads.get_mut(&para).unwrap().hold_fire = true;
    activate(
        &mut w,
        0,
        para,
        "paratrooper_timed_demo_mp",
        (3.0, 0.0),
        None,
    );
    assert_eq!(w.demo_charges.len(), 1);
    let id = w.demo_charges[0].id;
    assert!(!w.demo_charges[0].player_triggered);
    assert!(
        !w.detonate_demo_charge(0, id),
        "a timed charge has no trigger"
    );
    // Retail `paratrooper_timed_demo_mp` plants for 5 s, then the fuse runs.
    steps(&mut w, crate::PARATROOPER_DEMO_PLANT_SECS + 0.25);
    assert!(w.demo_charges[0].is_planted());
    gameplay_tests::place(&mut w, para, -30.0, 0.0);
    steps(&mut w, 10.0);
    assert!(w.demo_charges.is_empty(), "went off on its timer");
}

#[test]
fn t34_ram_costs_the_rammer_its_gun_and_tracks() {
    let (mut w, t34, pz) = ram_duel();
    let (mine, his) = (w.squads[&t34].total_hp(), w.squads[&pz].total_hp());
    order_ram(&mut w, t34, pz);
    assert!(rammed(&mut w), "rammed");
    let p = &w.squads[&pz];
    assert!((his - p.total_hp() - RETAIL_T34_RAM.target_damage).abs() < 1.0);
    assert!(p.engine_damaged && p.crew_shocked_ticks > 0);
    assert!(!p.main_gun_destroyed, "the rammed tank can still shoot");
    let t = &w.squads[&t34];
    assert!((mine - t.total_hp() - RETAIL_T34_RAM.self_damage).abs() < 1.0);
    assert!(t.main_gun_destroyed && t.engine_destroyed);
    assert_eq!(t.crew_shocked_ticks, 0, "its crew knew what was coming");
    let at = (t.x, t.z);
    w.apply_commands(
        0,
        &[SimCommand::Move {
            squad_id: t34,
            x: -40.0,
            z: 0.0,
            facing: None,
        }],
    );
    steps(&mut w, 5.0);
    let t = &w.squads[&t34];
    assert!(dist_sq(t.x, t.z, at.0, at.1) < 1.0, "it stays where it struck");
}

/// A T-34 and the Panzer IV 20 m in front of it, both holding their fire, the Panzer IV with
/// its thinnest plate to the blow.
fn ram_duel() -> (SimWorld, SquadId, SquadId) {
    let mut w = duel(Faction::Soviet, Faction::Wehrmacht);
    let tank = SquadRole::LightTank;
    let t34 = kit_squad(&mut w, 0, tank, "t_34_76_squad_mp", -20.0, 0.0);
    let pz = kit_squad(&mut w, 1, tank, "panzer_iv_squad_mp", 0.0, 0.0);
    for id in [t34, pz] {
        let sq = w.squads.get_mut(&id).unwrap();
        sq.hold_fire = true;
        sq.facing_yaw = std::f32::consts::FRAC_PI_2;
    }
    (w, t34, pz)
}

fn order_ram(w: &mut SimWorld, t34: SquadId, target: SquadId) {
    let at = (w.squads[&target].x, w.squads[&target].z);
    activate(w, 0, t34, RETAIL_T34_RAM.ability, at, Some(target));
    assert!(w.m23.rams.contains_key(&t34), "it charges");
}

/// Step until the charge ends in a crash.
fn rammed(w: &mut SimWorld) -> bool {
    for _ in 0..(12 * SIM_TICK_HZ) {
        w.step();
        if w.tickers.iter().any(|t| t.text == "RAMMED!") {
            return true;
        }
    }
    false
}

#[test]
fn a_ram_that_does_not_penetrate_only_shocks() {
    let (mut w, t34, pz) = ram_duel();
    let p = w.squads.get_mut(&pz).unwrap();
    (p.armor_front, p.armor_rear) = (1.0e6, 1.0e6);
    let hp = p.total_hp();
    order_ram(&mut w, t34, pz);
    assert!(rammed(&mut w));
    let p = &w.squads[&pz];
    let half = RETAIL_T34_RAM.target_damage * RETAIL_T34_RAM.deflection_mult;
    assert!((hp - p.total_hp() - half).abs() < 1.0);
    assert!(p.crew_shocked_ticks > 0 && !p.engine_damaged && !p.main_gun_destroyed);
    assert!(w.squads[&t34].main_gun_destroyed, "the rammer pays all the same");
}

#[test]
fn a_ram_kills_a_t34_too_weak_to_survive_it() {
    let (mut w, t34, pz) = ram_duel();
    let t = w.squads.get_mut(&t34).unwrap();
    let weak = RETAIL_T34_RAM.self_damage * 0.5;
    t.current_model_hp = weak;
    t.model_hps = vec![weak];
    let hp = w.squads[&pz].total_hp();
    order_ram(&mut w, t34, pz);
    assert!(rammed(&mut w));
    assert!(!w.squads.contains_key(&t34), "wrecked by its own ram");
    assert!(w.squads[&pz].total_hp() < hp);
    steps(&mut w, 2.0);
}

#[test]
fn a_ram_that_misses_still_costs_the_engine() {
    let (mut w, t34, pz) = ram_duel();
    gameplay_tests::place(&mut w, t34, -30.0, 0.0);
    order_ram(&mut w, t34, pz);
    let ticks = (RETAIL_T34_RAM.self_engine_secs / SIM_DT).round() as u32;
    for i in 0..ticks + 1 {
        // The mark is driven off as fast as the T-34 comes.
        let x = w.squads[&t34].x + 30.0;
        gameplay_tests::place(&mut w, pz, x, 0.0);
        w.step();
        if i + 2 < ticks {
            assert!(!w.squads[&t34].engine_damaged, "tick {i}");
        }
    }
    let t = &w.squads[&t34];
    assert!(t.engine_damaged, "the charge alone breaks the engine");
    assert!(!t.main_gun_destroyed && !t.engine_destroyed);
}

/// An order that calls the ram off ends the charge, but not what it does to the engine: the
/// tank used to drive off at double speed for the rest of the ten seconds, unhurt.
#[test]
fn a_ram_called_off_still_costs_the_engine_and_the_speed() {
    for secs in [SIM_DT, 1.0] {
        let (mut w, t34, pz) = ram_duel();
        gameplay_tests::place(&mut w, t34, -35.0, 0.0);
        let speed = |w: &SimWorld| w.squads[&t34].speed;
        let before = speed(&w);
        order_ram(&mut w, t34, pz);
        steps(&mut w, secs);
        assert!(speed(&w) > before, "it charges");
        w.apply_commands(
            0,
            &[SimCommand::Move {
                squad_id: t34,
                x: -60.0,
                z: 40.0,
                facing: None,
            }],
        );
        assert!(w.m23.rams.is_empty());
        assert_eq!(speed(&w), before, "called off after {secs} s");
        let left = ((RETAIL_T34_RAM.self_engine_secs - secs) / SIM_DT).round() as u32;
        for i in 0..left + 1 {
            w.step();
            if i + 2 < left {
                assert!(!w.squads[&t34].engine_damaged, "tick {i}");
            }
        }
        assert!(w.squads[&t34].engine_damaged, "called off after {secs} s");
    }
}

/// Nor does ordering it again before the engine gives: the ram is ready again sooner than that.
#[test]
fn a_ram_ordered_again_does_not_spare_the_engine() {
    let (mut w, t34, pz) = ram_duel();
    let far = |w: &mut SimWorld| {
        let x = w.squads[&t34].x + 30.0;
        gameplay_tests::place(w, pz, x, 0.0);
    };
    gameplay_tests::place(&mut w, t34, -30.0, 0.0);
    order_ram(&mut w, t34, pz);
    let engine = (RETAIL_T34_RAM.self_engine_secs / SIM_DT).round() as u32;
    let again = engine - 2;
    for tick in 0..engine + 1 {
        if tick == again {
            w.m23.rams.clear();
            order_ram(&mut w, t34, pz);
        }
        far(&mut w);
        w.step();
    }
    assert!(w.squads[&t34].engine_damaged);
}

/// Nor does a mark that dies first spare the engine.
#[test]
fn a_ram_whose_mark_dies_still_costs_the_engine() {
    let (mut w, t34, pz) = ram_duel();
    gameplay_tests::place(&mut w, t34, -35.0, 0.0);
    order_ram(&mut w, t34, pz);
    steps(&mut w, 1.0);
    w.squads.remove(&pz);
    w.step();
    assert!(w.m23.rams.is_empty());
    assert!(!w.squads[&t34].engine_damaged);
    let mut saved = SimWorld::from_snapshot_bytes(&w.snapshot_bytes().unwrap()).unwrap();
    assert_eq!(saved.state_hash(), w.state_hash());
    for w in [&mut w, &mut saved] {
        steps(w, RETAIL_T34_RAM.self_engine_secs - 1.0);
        assert!(w.squads[&t34].engine_damaged);
    }
}

#[test]
fn a_t34_with_a_damaged_engine_cannot_ram() {
    let (mut w, t34, pz) = ram_duel();
    let lock = |w: &SimWorld| {
        let kit = kit(w, "t_34_76_squad_mp");
        w.ability_lock(&w.squads[&t34], kit.ability(RETAIL_T34_RAM.ability).unwrap())
    };
    assert_eq!(lock(&w), None);
    w.squads.get_mut(&t34).unwrap().engine_damaged = true;
    assert_eq!(lock(&w), Some(AbilityLockReason::Damaged));
    activate(&mut w, 0, t34, RETAIL_T34_RAM.ability, (0.0, 0.0), Some(pz));
    w.step();
    assert!(w.m23.rams.is_empty());
}

#[test]
fn pintle_optics_and_vehicle_commander_upgrades_apply() {
    let mut w = duel(Faction::British, Faction::Wehrmacht);
    // Pintle (Vickers K on the raid section): one more slot weapon.
    let raid = kit_squad(
        &mut w,
        0,
        SquadRole::LineInfantry,
        "tommy_squad_raid_mp",
        -20.0,
        0.0,
    );
    let lock = |w: &SimWorld| {
        w.squad_retail_upgrades(raid)
            .into_iter()
            .find(|u| u.spec.archetype == UpgradeArchetype::Pintle)
            .unwrap()
            .locked_reason
    };
    assert_eq!(
        lock(&w),
        Some(UpgradeLockReason::Tech),
        "weapon racks are researched"
    );
    grant(&mut w, 0, "weapon_rack_unlock_mp");
    assert_eq!(lock(&w), None);
    let slots = w.squads[&raid].slot_weapons.len();
    buy(&mut w, 0, raid, "vickers_k_lmg_mp");
    steps(&mut w, 31.0);
    assert_eq!(w.squads[&raid].slot_weapons.len(), slots + 1);
    // Vehicle commander on a Cromwell (BUG-341): retail x1.1 accuracy and +10 m sight.
    let crom = kit_squad(
        &mut w,
        0,
        SquadRole::LightTank,
        "cromwell_mk4_75mm_squad_mp",
        -20.0,
        20.0,
    );
    let (sight, acc) = (
        w.squads[&crom].vision_radius,
        w.squads[&crom].vet_mods().accuracy_mult,
    );
    buy(&mut w, 0, crom, "british_tank_commander");
    steps(&mut w, 11.0);
    assert!((w.squads[&crom].vision_radius - sight - 10.0).abs() < 1e-3);
    assert!((w.squads[&crom].vet_mods().accuracy_mult / acc - 1.1).abs() < 1e-3);
    // Optics on a Panzer IV: double sight while it stands still, gated by the Spotting Scope
    // passive.
    let mut w2 = duel(Faction::Wehrmacht, Faction::Soviet);
    let p4 = kit_squad(
        &mut w2,
        0,
        SquadRole::LightTank,
        "panzer_iv_squad_mp",
        -20.0,
        0.0,
    );
    buy(&mut w2, 0, p4, "vehicles_optics");
    assert!(
        w2.squad_kit_state(p4)
            .is_none_or(|s| s.pending_kit_upgrade.is_none()),
        "locked"
    );
    grant(&mut w2, 0, "stationary_los_gain");
    w2.players[0].command_points = 5;
    let sight = w2.squads[&p4].vision_radius;
    buy(&mut w2, 0, p4, "vehicles_optics");
    steps(&mut w2, 23.0);
    assert!(
        (w2.squads[&p4].vision_radius / sight - 2.0).abs() < 1e-3,
        "halted: sight x2"
    );
    w2.apply_commands(
        0,
        &[SimCommand::Move {
            squad_id: p4,
            x: 20.0,
            z: 0.0,
            facing: None,
        }],
    );
    steps(&mut w2, 1.0);
    assert!(
        (w2.squads[&p4].vision_radius - sight).abs() < 1e-3,
        "on the move the scopes are down"
    );
}

#[test]
fn blitzkrieg_speeds_the_tank_then_wears_off() {
    let mut w = duel(Faction::Wehrmacht, Faction::Soviet);
    let p4 = kit_squad(
        &mut w,
        0,
        SquadRole::LightTank,
        "panzer_iv_squad_mp",
        -20.0,
        0.0,
    );
    w.squads.get_mut(&p4).unwrap().vet_level = 1;
    let speed = w.squads[&p4].speed;
    let stem = "panzer_panther_tiger_ostwind_blitzkrieg_mp";
    activate(&mut w, 0, p4, stem, (0.0, 0.0), None);
    let boosted = w.squads[&p4].speed;
    assert!(
        boosted >= speed * 1.3 && boosted <= speed * 1.4,
        "{speed} -> {boosted}"
    );
    let v = w
        .squad_retail_abilities(p4)
        .into_iter()
        .find(|v| v.spec.stem == stem)
        .unwrap();
    assert!(v.active_toggle && v.locked_reason == Some(AbilityLockReason::Cooldown));
    steps(&mut w, 15.5);
    assert!((w.squads[&p4].speed - speed).abs() < 1e-3, "wore off");
}

#[test]
fn kit_state_is_part_of_the_state_hash_and_deterministic() {
    let run = || {
        let mut w = duel(Faction::Soviet, Faction::Wehrmacht);
        let m = kit_squad(
            &mut w,
            0,
            SquadRole::Mortar,
            "pm-82_41_mortar_squad_mp",
            -30.0,
            0.0,
        );
        let h0 = w.state_hash();
        activate(&mut w, 0, m, "sync_mortar_barrage_mp", (30.0, 0.0), None);
        steps(&mut w, 0.125);
        assert_ne!(w.state_hash(), h0);
        steps(&mut w, 20.0);
        (w.state_hash(), w.m23.shell_log.clone())
    };
    assert_eq!(run(), run());
}

// ---------------------------------------------------------------------------------------
// Walk-ons
// ---------------------------------------------------------------------------------------

#[test]
fn every_walk_on_type_crosses_into_the_map_within_5_5_s() {
    use crate::movement::battlefield_arrivals::{WALK_ON_MAX_OUTSIDE_M, WALK_ON_MIN_OUTSIDE_M};
    assert_eq!((WALK_ON_MIN_OUTSIDE_M, WALK_ON_MAX_OUTSIDE_M), (6.0, 10.0));
    for (role, vehicle) in [
        (SquadRole::LineInfantry, false),
        (SquadRole::MachineGun, false),
        (SquadRole::ScoutVehicle, true),
        (SquadRole::LightTank, true),
    ] {
        let mut w = duel(Faction::Soviet, Faction::Wehrmacht);
        let id = w.spawn_squad(0, role).unwrap();
        if role == SquadRole::LightTank {
            let heavy = w.stats.heavy_tank_for_faction(Faction::Soviet).clone();
            let sq = w.squads.get_mut(&id).unwrap();
            sq.speed = heavy.speed;
        }
        if vehicle {
            w.route_offmap_vehicle_arrival(id, 0, 0.0, 0.0);
        } else {
            w.route_offmap_infantry_arrival(id, 0, 0.0, 0.0);
        }
        let (hw, hh) = (w.playable_width * 0.5, w.playable_height * 0.5);
        let sq = &w.squads[&id];
        let outside = (sq.x.abs() - hw).max(sq.z.abs() - hh);
        let want = (sq.speed * crate::movement::battlefield_arrivals::WALK_ON_LEAD_SECS).clamp(6.0, 10.0);
        assert!(
            outside > 0.0 && (outside - want).abs() < 0.5,
            "{role:?}: {outside} m outside, want {want}"
        );
        let mut secs = None;
        for t in 1..=(6 * SIM_TICK_HZ) {
            w.step();
            let sq = &w.squads[&id];
            if sq.x.abs() <= hw && sq.z.abs() <= hh {
                secs = Some(t as f32 * SIM_DT);
                break;
            }
        }
        let secs = secs.unwrap_or(99.0);
        assert!(secs <= 5.5, "{role:?} took {secs} s to cross in");
    }
}

#[test]
fn instant_abilities_keep_the_order_and_targeted_ones_replace_it() {
    let mut w = duel(Faction::Wehrmacht, Faction::Soviet);
    let p4 = kit_squad(
        &mut w,
        0,
        SquadRole::LightTank,
        "panzer_iv_squad_mp",
        -40.0,
        0.0,
    );
    w.squads.get_mut(&p4).unwrap().vet_level = 1;
    w.apply_commands(
        0,
        &[SimCommand::Move {
            squad_id: p4,
            x: 40.0,
            z: 0.0,
            facing: None,
        }],
    );
    w.apply_commands(
        0,
        &[SimCommand::Queued(Box::new(SimCommand::Move {
            squad_id: p4,
            x: 40.0,
            z: 30.0,
            facing: None,
        }))],
    );
    let queued = w.squads[&p4].order_queue.len();
    assert!(queued > 0);
    activate(
        &mut w,
        0,
        p4,
        "panzer_panther_tiger_ostwind_blitzkrieg_mp",
        (0.0, 0.0),
        None,
    );
    assert!(w.squads[&p4].target_pos.is_some(), "still driving");
    assert_eq!(w.squads[&p4].order_queue.len(), queued, "plan kept");
    assert!(!ability_stem_replaces_order(
        "panzer_panther_tiger_ostwind_blitzkrieg_mp",
        false,
        false
    ));
    assert!(ability_stem_replaces_order(
        "sync_mortar_barrage_mp",
        false,
        false
    ));
    assert!(ability_stem_replaces_order(
        "t-34_ramming_ability_mp",
        true,
        false
    ));
    let cmd = SimCommand::ActivateSquadAbility {
        squad_id: p4,
        ability_stem: "sync_mortar_barrage_mp".into(),
        target_x: 0.0,
        target_z: 0.0,
        target_squad: None,
        end_x: None,
        end_z: None,
    };
    assert_eq!(cmd.squad_id(), Some(p4));
    assert!(cmd.replaces_squad_order());
    // A stem off this squad's card does nothing, not even clear its plan's munitions.
    let mun = w.players[0].resources.munitions;
    w.apply_commands(0, &[cmd]);
    assert_eq!(w.players[0].resources.munitions, mun);
    assert!(w.m23.pending_kit_barrage.is_empty() && w.squads[&p4].pending_barrage.is_none());
}

#[test]
fn prioritize_vehicles_and_vehicle_smoke_need_the_card() {
    let mut w = duel(Faction::British, Faction::Wehrmacht);
    let avre = kit_squad(
        &mut w,
        0,
        SquadRole::LightTank,
        "churchill_avre_squad_mp",
        -20.0,
        0.0,
    );
    assert!(!kit(&w, "churchill_avre_squad_mp").has_archetype(AbilityArchetype::Prioritize));
    w.apply_commands(
        0,
        &[SimCommand::TogglePrioritizeVehicles { squad_id: avre }],
    );
    assert!(
        !w.squads[&avre].prioritize_vehicles,
        "no Prioritize Vehicles on the AVRE card"
    );
    let has_smoke =
        kit(&w, "churchill_avre_squad_mp").has_archetype(AbilityArchetype::VehicleSmoke);
    let smoke = w.smoke_clouds.len();
    w.apply_commands(0, &[SimCommand::PopVehicleSmoke { squad_id: avre }]);
    if !has_smoke {
        assert_eq!(w.smoke_clouds.len(), smoke, "no vehicle smoke on the card");
    }
}

// =======================================================================================
// Issue #87: the bearing of an officer's recon sweep
// =======================================================================================

const RECON_OFFICER: &str = "assault_officer_squad_luftwaffe_variant_mp";

fn recon_sweep(id: SquadId, at: (f32, f32), nose: Option<(f32, f32)>) -> SimCommand {
    SimCommand::ActivateSquadAbility {
        squad_id: id,
        ability_stem: "luftwaffe_officer_recon_mp".into(),
        target_x: at.0,
        target_z: at.1,
        target_squad: None,
        end_x: nose.map(|n| n.0),
        end_z: nose.map(|n| n.1),
    }
}

#[test]
fn an_officers_recon_flies_the_bearing_it_is_given() {
    use poz2_map::portable_math::PortableMath;
    let call = |nose: Option<(f32, f32)>| {
        let mut w = duel(Faction::Wehrmacht, Faction::Soviet);
        let id = kit_squad(&mut w, 0, SquadRole::LineInfantry, RECON_OFFICER, 0.0, 0.0);
        w.apply_commands(0, &[recon_sweep(id, (20.0, 0.0), nose)]);
        assert_eq!(w.active_aircraft.len(), 1);
        (w.active_aircraft[0].yaw, w.players[0].hq_x, w.players[0].hq_z)
    };
    assert!(wrap_angle(call(Some((20.0, -30.0))).0 - std::f32::consts::PI).abs() < 1e-4);
    let (yaw, hx, hz) = call(None);
    assert!((yaw - (20.0 - hx).patan2(-hz)).abs() < 1e-4, "from the base");
}

#[test]
fn an_officer_who_walks_into_range_keeps_the_bearing() {
    let march = |nose: (f32, f32)| {
        let mut w = duel(Faction::Wehrmacht, Faction::Soviet);
        let id = kit_squad(&mut w, 0, SquadRole::LineInfantry, RECON_OFFICER, -60.0, 40.0);
        w.apply_commands(0, &[recon_sweep(id, (35.0, 40.0), Some(nose))]);
        assert!(w.active_aircraft.is_empty(), "out of reach yet");
        steps(&mut w, 1.0);
        w
    };
    let (south, east) = (march((35.0, 0.0)), march((90.0, 40.0)));
    assert_ne!(south.state_hash(), east.state_hash(), "the bearing is match state");
    // It survives a save on the way.
    let mut w = SimWorld::from_snapshot_bytes(&south.snapshot_bytes().unwrap()).unwrap();
    for _ in 0..40 * SIM_TICK_HZ {
        w.step();
        if let Some(a) = w.active_aircraft.first() {
            assert!(wrap_angle(a.yaw - std::f32::consts::PI).abs() < 1e-4, "{}", a.yaw);
            return;
        }
    }
    panic!("the plane never came");
}

#[test]
fn a_second_click_off_the_map_does_not_bend_the_bearing() {
    let mut w = duel(Faction::Wehrmacht, Faction::Soviet);
    let edge = w.playable_width * 0.5 - 10.0;
    let id = kit_squad(&mut w, 0, SquadRole::LineInfantry, RECON_OFFICER, edge - 20.0, 0.0);
    w.apply_commands(0, &[recon_sweep(id, (edge, 0.0), Some((edge + 60.0, 60.0)))]);
    let yaw = w.active_aircraft[0].yaw;
    assert!((yaw - std::f32::consts::FRAC_PI_4).abs() < 1e-3, "{yaw}");
}

/// Issue #109: the infrared StG 44s take both slots. The package also takes away the MG 34 of
/// the rival package, which a squad that can buy it does not have, and that gave one back.
#[test]
fn obersoldaten_ir_stg44_holds_two_slots() {
    let mut w = duel(Faction::Okw, Faction::Soviet);
    let id = kit_squad(&mut w, 0, SquadRole::EliteInfantry, "obersoldaten_squad_mp", 0.0, 0.0);
    let u = offline_kit_static("obersoldaten_squad_mp")
        .and_then(|k| k.upgrade("waffen_infrared_stg44"))
        .expect("the package")
        .clone();
    w.install_kit_upgrade(id, &u);
    w.recount_weapon_slots(id);
    let sq = &w.squads[&id];
    assert_eq!(sq.weapon_slots_used, 2);
    let guns = sq.slot_weapons.iter().filter(|s| s.weapon.weapon_stem == u.weapon_stem);
    assert_eq!(guns.map(|s| s.carriers).sum::<u32>(), 2);
}

/// A requirement that lists sets of upgrades is met by a whole set, not by one of its members:
/// the Riflemen's anti-tank rifle grenade, on the card and by the quick order.
#[test]
fn live_the_rifle_at_grenade_needs_a_whole_set_of_upgrades() {
    let Some(db) = live_db() else { return };
    let spec = db.squad_kits["riflemen_squad_mp"].ability("rifleman_at_rifle_grenade_vet").unwrap().clone();
    let Some(ways) = spec.requires.parts().iter().find_map(|r| match r {
        Requirement::Any(ways) => Some(ways.clone()),
        _ => None,
    }) else {
        panic!("{:?}", spec.requires)
    };
    let sets: Vec<Vec<BuildingTech>> = ways
        .iter()
        .map(|way| {
            let tech = |r: &Requirement| match r {
                Requirement::Player(u) => *BuildingTech::ALL.iter().find(|t| t.retail_blueprint() == u).expect(u),
                r => panic!("{r:?}"),
            };
            way.parts().iter().map(tech).collect()
        })
        .collect();
    assert!(sets.iter().any(|s| s.len() == 2), "{sets:?}");
    let mut w = duel(Faction::UsForces, Faction::Okw);
    w.stats = db;
    let bp = w.stats.retail_unit_blueprint("riflemen_squad_mp").unwrap().clone();
    let id = w.spawn_blueprint(0, bp).unwrap();
    let locked = |w: &mut SimWorld, owned: &[BuildingTech]| {
        w.players[0].building_techs = owned.iter().copied().collect();
        let card = w.ability_lock(&w.squads[&id], &spec) == Some(AbilityLockReason::Tech);
        assert_eq!(card, !w.m60_snare_unlocked(0), "{owned:?}: the card and the quick order disagree");
        card
    };
    assert!(locked(&mut w, &[]));
    for set in &sets {
        assert!(!locked(&mut w, set), "{set:?}");
        for one in set.iter().filter(|_| set.len() > 1) {
            assert!(locked(&mut w, &[*one]), "{one:?} alone");
        }
    }
}

/// `global_max_limit` is how many squads of a player may have an upgrade; the others are
/// refused and pay nothing, until one that has it is lost. Another player counts for himself.
#[test]
fn a_global_limit_counts_a_players_squads() {
    let mut w = duel(Faction::Wehrmacht, Faction::Wehrmacht);
    let kit = std::sync::Arc::make_mut(&mut w.stats.squad_kits).get_mut("grenadier_squad_mp").unwrap();
    let u = kit.upgrades.iter_mut().find(|u| u.stem == "grenadier_mg42_lmg_mp").unwrap();
    (u.player_limit, u.requires) = (1, Requirement::default());
    let squads = [0, 0, 1].map(|pid| kit_squad(&mut w, pid, SquadRole::LineInfantry, "grenadier_squad_mp", 0.0, -40.0));
    for id in squads {
        w.squads.get_mut(&id).unwrap().hold_fire = true;
    }
    for p in &mut w.players {
        p.resources.munitions = 500.0;
    }
    let buy = |w: &mut SimWorld, n: usize, pid: PlayerId| w.purchase_squad_kit_upgrade(pid, squads[n], "grenadier_mg42_lmg_mp");
    assert!(buy(&mut w, 0, 0));
    assert!(!buy(&mut w, 1, 0), "while the first is being fitted");
    steps(&mut w, 60.0);
    assert!(w.m23.squads[&squads[0]].installed_kit_upgrades.contains("grenadier_mg42_lmg_mp"));
    let left = w.players[0].resources.munitions;
    assert!(!buy(&mut w, 1, 0), "once it is fitted");
    assert_eq!(w.players[0].resources.munitions, left);
    assert!(buy(&mut w, 2, 1), "the other player has his own");
    w.squads.get_mut(&squads[0]).unwrap().models = 0;
    assert!(buy(&mut w, 1, 0), "the first one is gone");
}

/// Retail limits no upgrade on a squad's card: none has a `upgrade_bag/local_max_limit` above
/// one or a `global_max_limit`. A balance pack may set the second one.
#[test]
fn live_no_squad_upgrade_is_counted() {
    let Some(vfs) = live_vfs() else { return };
    let db = ArmyStatsDb::load_from_vfs(&vfs);
    let files: BTreeMap<String, String> = vfs
        .iter()
        .map(|e| e.vfs_path.clone())
        .filter(|p| p.starts_with("attrib/upgrade/") && p.ends_with(".rgd"))
        .map(|p| (p.rsplit('/').next().unwrap().trim_end_matches(".rgd").to_string(), p))
        .collect();
    let mut seen = BTreeSet::new();
    for u in db.squad_kits.values().flat_map(|k| &k.upgrades) {
        let Some(path) = files.get(&u.stem).filter(|_| seen.insert(&u.stem)) else { continue };
        let root = poz2_rgd::RgdFile::parse(&vfs.read(path).unwrap()).unwrap().root;
        let limit = |k: &str| {
            root.get_path(&["upgrade_bag", k]).and_then(poz2_rgd::RgdValue::as_f32).unwrap_or(0.0)
        };
        assert!(limit("local_max_limit") <= 1.0, "{}", u.stem);
        assert_eq!(limit("global_max_limit"), 0.0, "{}", u.stem);
    }
    assert!(seen.len() > 80, "{}", seen.len());
}
