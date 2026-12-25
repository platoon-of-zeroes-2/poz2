//! How weapons, wrecks and building health are drawn:
//! regression tests for the howitzer-tank lob shells (BUG-150), hold-fire guns (BUG-147),
//! minimum-range rings (BUG-149), grenade-assault volleys (BUG-154), the heavy Gammon
//! bomb (BUG-080), native wreck parsing (BUG-123 / BUG-155) and retail building health
//! by army (BUG-152).
//!
//! Live tests read the installed game and skip (pass) without it.

use std::collections::HashMap;

use poz2_sim::indirect::shell_arcs::ShellArc;
use poz2_sim::{ActiveGrenade, BuildingKind, Faction, GrenadePayload, SimWorld, SquadId, SquadRole};

use crate::munitions::{Munition, RoundMemory, munition_by_projectile};
use crate::{
    capture_push_building, crew_gun_traverse, crew_min_range_ring, grenade_volley_rank, holds_fire_idle,
    is_heavy_gammon, is_tank_lob_shell, parse_wreck_rgm, primary_holds_fire, tank_lob_shell_timing,
    tank_lobbed_this_tick, volley_grenade_in_hand, volley_thrower_slot,
};

fn world() -> SimWorld {
    SimWorld::from_map(crate::fog::tests::flat_map(), 7)
}

fn live_vfs() -> Option<poz2_vfs::Vfs> {
    let dir = poz2_vfs::discover_coh2_install(None).ok()?;
    poz2_vfs::Vfs::mount(&dir, "english").ok()
}

fn grenade(id: u32, squad: Option<SquadId>, role: SquadRole, payload: GrenadePayload, fuse_total: f32) -> ActiveGrenade {
    ActiveGrenade {
        id,
        owner_team: 0,
        start_x: 0.0,
        start_z: 0.0,
        target_x: 30.0,
        target_z: 10.0,
        fuse_total,
        fuse_remaining: fuse_total,
        payload,
        source_player: 0,
        source_name: String::new(),
        source_role: role,
        source_mortar: false,
        source_squad: squad,
    }
}

const SHELL: GrenadePayload = GrenadePayload::Shell { radius_dm: 40, damage: 160 };

fn arc(id: u32, stem: &str, flight: f32) -> ShellArc {
    ShellArc {
        grenade_id: id,
        projectile_stem: stem.to_string(),
        from: (0.0, 0.0),
        to: (30.0, 10.0),
        flight_secs: flight,
        apex_m: 4.0,
        low_angle: true,
    }
}

/// A lobbed tank round as `m58_fire_lob_shell` makes it: mortar-tagged, on a shell arc.
fn tank_lob(id: u32, squad: SquadId, fuse: f32) -> ActiveGrenade {
    let mut g = grenade(id, Some(squad), SquadRole::LightTank, SHELL, fuse);
    g.source_mortar = true;
    g
}

// ---------------------------------------------------------------- R5 (BUG-150)

#[test]
fn m58_r5_only_a_vehicle_shell_on_an_arc_is_a_tank_lob() {
    let a = arc(1, "brummbar_150mm_he_shell_mp", 1.4);
    assert!(is_tank_lob_shell(&tank_lob(1, 5, 1.4), Some(&a)));
    assert!(!is_tank_lob_shell(&tank_lob(1, 5, 1.4), None), "no arc: an ordinary cannon round");
    let mortar = grenade(1, Some(5), SquadRole::Mortar, SHELL, 1.4);
    assert!(!is_tank_lob_shell(&mortar, Some(&a)), "a mortar keeps the mortar path");
    let rockets = grenade(1, Some(5), SquadRole::RocketArtillery, SHELL, 1.4);
    assert!(!is_tank_lob_shell(&rockets, Some(&a)), "a rocket launcher keeps the rocket path");
    let frag = grenade(1, Some(5), SquadRole::LightTank, GrenadePayload::Blast, 1.4);
    assert!(!is_tank_lob_shell(&frag, Some(&a)));
    let offmap = grenade(1, None, SquadRole::LightTank, SHELL, 1.4);
    assert!(!is_tank_lob_shell(&offmap, Some(&a)), "an off-map shell has no gun to leave");
}

/// M85: by the retail munition of the round the gun fires, not by the crew's name.
#[test]
fn m58_r5_lob_impacts_burst_by_calibre() {
    for (stem, want) in [
        ("brummbar_150mm_he_shell_mp", Some(Munition::Artillery)),
        ("aef_105mm_sherman_tank_shell_mp", Some(Munition::LightArtillery)),
        ("su76_he_76mm_shell_mp", Some(Munition::LightArtillery)),
        ("zis3_he_76mm_shell_mp", Some(Munition::LightArtillery)),
        ("kwk37_stug_75mm_arced_mp", Some(Munition::Shell75)),
        (poz2_sim::vehicles::howitzer_motor_carriage::M8_SHELL_PROJECTILE, Some(Munition::Shell75)),
        ("", None),
    ] {
        assert_eq!(munition_by_projectile(stem), want, "{stem}");
    }
}

#[test]
fn m58_r5_tank_lob_leaves_the_gun_at_once_and_its_blast_is_remembered() {
    let mut w = world();
    let tank = w.spawn_squad(0, SquadRole::LightTank).expect("tank spawns");
    let g = tank_lob(900, tank, 1.6);
    w.m53.shell_arcs.insert(900, arc(900, "brummbar_150mm_he_shell_mp", 1.6));
    w.grenades.push(g.clone());

    assert_eq!(tank_lob_shell_timing(&w, &g), Some((0.0, 1.6)), "launch now, fly the arc's time");
    assert!(tank_lobbed_this_tick(&w, &w.squads[&tank]), "the gun recoils on the tick it fires");

    let mut rounds = RoundMemory::default();
    rounds.track(&w, 1.0 / 60.0);
    assert_eq!(rounds.landed_at(30.0, 10.0), None, "still in flight");

    // A tick later the gun no longer counts as firing.
    w.grenades[0].fuse_remaining -= 0.2;
    assert!(!tank_lobbed_this_tick(&w, &w.squads[&tank]));

    // The round lands: it leaves `world.grenades` and its blast is a 150 mm shell's.
    w.grenades.clear();
    rounds.track(&w, 1.0 / 60.0);
    assert_eq!(rounds.landed_at(30.5, 10.5), Some(Munition::Artillery));
    assert_eq!(rounds.landed_at(40.0, 10.0), None, "another blast keeps its own class");

    // Forgotten a second later.
    rounds.track(&w, 1.1);
    assert_eq!((rounds.landed_at(30.0, 10.0), rounds.len()), (None, 0));
}

#[test]
fn m58_r5_field_gun_and_mortar_rounds_are_not_tank_lobs() {
    let mut w = world();
    let mortar = w.spawn_squad(0, SquadRole::Mortar).expect("mortar spawns");
    let mut g = grenade(901, Some(mortar), SquadRole::Mortar, SHELL, 2.0);
    g.source_mortar = true;
    w.m53.shell_arcs.insert(901, arc(901, "mortar_81mm_shell", 2.0));
    w.grenades.push(g.clone());
    assert_eq!(tank_lob_shell_timing(&w, &g), None);
    assert!(!tank_lobbed_this_tick(&w, &w.squads[&mortar]));
}

// ---------------------------------------------------------------- R6 (BUG-147)

fn squad_with(w: &mut SimWorld, role: SquadRole, retail_squad: &str) -> SquadId {
    let id = w.spawn_squad(0, role).expect("squad spawns");
    let sq = w.squads.get_mut(&id).unwrap();
    sq.retail_squad = retail_squad.to_string();
    sq.weapon.weapon_stem.clear();
    id
}

#[test]
fn m58_r6_hold_fire_guns_rest_until_their_barrage() {
    let mut w = world();
    let howitzer = squad_with(&mut w, SquadRole::AtGun, "howitzer_105mm_le_fh18_artillery_mp");
    let enemy = w.spawn_squad(1, SquadRole::LineInfantry).expect("enemy spawns");
    w.squads.get_mut(&howitzer).unwrap().focus_target = Some(enemy);
    let sq = &w.squads[&howitzer];
    assert!(primary_holds_fire(sq), "the leFH 18 never picks its own target");
    assert!(holds_fire_idle(&w, sq), "no barrage under way");
    assert_eq!(crew_gun_traverse(&w, sq, 0.0, 1.2), 0.0, "the barrel stays at rest");

    // A gun with a normal primary keeps tracking.
    let pak = squad_with(&mut w, SquadRole::AtGun, "");
    assert!(!primary_holds_fire(&w.squads[&pak]));
    assert!(!holds_fire_idle(&w, &w.squads[&pak]));

    // A rocket launcher without a rule row holds its fire as well.
    let rockets = squad_with(&mut w, SquadRole::RocketArtillery, "");
    assert!(primary_holds_fire(&w.squads[&rockets]));
    // The Brummbär's 150 mm does pick targets (auto_target true).
    let brummbar = squad_with(&mut w, SquadRole::LightTank, "brummbar_squad_mp");
    assert!(!primary_holds_fire(&w.squads[&brummbar]));
}

// ---------------------------------------------------------------- R7 (BUG-149)

#[test]
fn m58_r7_crew_weapons_ring_their_retail_minimum_range() {
    let mut w = world();
    let brit_mortar = squad_with(&mut w, SquadRole::Mortar, "brit_3_inch_mortar_team_mp");
    assert_eq!(crew_min_range_ring(&w.squads[&brit_mortar]), Some(25.0));

    let unlisted = squad_with(&mut w, SquadRole::Mortar, "");
    w.squads.get_mut(&unlisted).unwrap().weapon.is_mortar = true;
    assert_eq!(crew_min_range_ring(&w.squads[&unlisted]), Some(poz2_sim::squads::retail_roster_tables::UNLISTED_MORTAR_MIN_RANGE_M));

    let howitzer = squad_with(&mut w, SquadRole::AtGun, "howitzer_105mm_le_fh18_artillery_mp");
    assert_eq!(crew_min_range_ring(&w.squads[&howitzer]), Some(35.0));

    let rifles = squad_with(&mut w, SquadRole::LineInfantry, "");
    w.squads.get_mut(&rifles).unwrap().weapon.is_mortar = false;
    assert_eq!(crew_min_range_ring(&w.squads[&rifles]), None, "no dead zone, no ring");
}

// ---------------------------------------------------------------- R8 (BUG-154)

/// A three-man grenade assault as `m58_throw_volley` lays it down.
fn volley(squad: SquadId) -> Vec<ActiveGrenade> {
    (0..3u32)
        .map(|i| {
            let fuse = 1.0 + i as f32 * poz2_sim::abilities::grenade_volleys::VOLLEY_STAGGER_SECS;
            let mut g = grenade(20 + i, Some(squad), SquadRole::LineInfantry, GrenadePayload::Blast, fuse);
            g.target_x += i as f32;
            g
        })
        .collect()
}

#[test]
fn m58_r8_volley_grenades_rank_by_id_and_lone_throws_do_not() {
    let gs = volley(7);
    for (i, g) in gs.iter().enumerate() {
        assert_eq!(grenade_volley_rank(&gs, g), Some((i, 3)));
    }
    let lone = [gs[0].clone()];
    assert_eq!(grenade_volley_rank(&lone, &lone[0]), None);

    let mut others = gs.clone();
    others[2].source_squad = Some(8);
    assert_eq!(grenade_volley_rank(&others, &others[2]), None, "another squad's grenade");
    assert_eq!(grenade_volley_rank(&others, &others[1]), Some((1, 2)));

    let mut mortar = gs.clone();
    for g in &mut mortar {
        g.source_mortar = true;
    }
    assert_eq!(grenade_volley_rank(&mortar, &mortar[1]), None, "mortar rounds are no volley");

    let mut satchels = gs;
    for g in &mut satchels {
        g.payload = GrenadePayload::SatchelCharge;
    }
    assert_eq!(grenade_volley_rank(&satchels, &satchels[1]), None);
}

#[test]
fn m58_r8_each_man_throws_his_own_grenade_on_his_beat() {
    let mut w = world();
    let id = w.spawn_squad(0, SquadRole::LineInfantry).expect("squad spawns");
    {
        let sq = w.squads.get_mut(&id).unwrap();
        sq.models = 3;
        sq.model_hps = vec![80.0, 80.0, 80.0];
        sq.slot_offsets = vec![(0.0, 0.0), (1.0, 0.0), (2.0, 0.5)];
    }
    let gs = volley(id);
    let sq = &w.squads[&id];

    // The third man's grenade, the instant the volley appears: still in his hand.
    let (g, waiting) = volley_grenade_in_hand(&gs[2], Some(sq), 2);
    assert!(waiting);
    assert!((g.start_x - 2.0).abs() < 1e-5 && (g.start_z - 0.5).abs() < 1e-5, "from his own slot");
    assert!((g.fuse_total - 1.0).abs() < 1e-5, "the hand grenade's own flight");
    assert!((g.fuse_remaining - 1.0).abs() < 1e-5);

    // Once his beat has passed it is in the air.
    let mut later = gs[2].clone();
    later.fuse_remaining = 0.9;
    let (g, waiting) = volley_grenade_in_hand(&later, Some(sq), 2);
    assert!(!waiting);
    assert!((g.fuse_remaining - 0.9).abs() < 1e-5);

    // The first man throws at once, from his own slot.
    let (g, waiting) = volley_grenade_in_hand(&gs[0], Some(sq), 0);
    assert!(!waiting);
    assert!(g.start_x.abs() < 1e-5);

    // A dead man is skipped: the next living one throws.
    w.squads.get_mut(&id).unwrap().model_hps[0] = 0.0;
    assert_eq!(volley_thrower_slot(&w.squads[&id], 0), Some(1));
    assert_eq!(volley_thrower_slot(&w.squads[&id], 2), None);
}

// ---------------------------------------------------------------- R9 (BUG-080)

#[test]
fn m58_r9_british_satchel_throws_are_heavy_gammon_bombs() {
    let mut w = world();
    let brit = w.spawn_squad(0, SquadRole::LineInfantry).expect("squad spawns");
    let sov = w.spawn_squad(1, SquadRole::LineInfantry).expect("squad spawns");
    w.squads.get_mut(&brit).unwrap().origin_faction = Faction::British;
    w.squads.get_mut(&sov).unwrap().origin_faction = Faction::Soviet;

    let gammon = grenade(30, Some(brit), SquadRole::LineInfantry, GrenadePayload::SatchelCharge, 1.0);
    assert!(is_heavy_gammon(&w, &gammon));
    let satchel = grenade(31, Some(sov), SquadRole::LineInfantry, GrenadePayload::SatchelCharge, 1.0);
    assert!(!is_heavy_gammon(&w, &satchel), "a Soviet satchel stays a satchel");
    let frag = grenade(32, Some(brit), SquadRole::LineInfantry, GrenadePayload::Blast, 1.0);
    assert!(!is_heavy_gammon(&w, &frag), "a British frag is no Gammon");

    // Without a living squad the thrower's army decides.
    w.players[0].faction = Faction::British;
    let orphan = grenade(33, None, SquadRole::LineInfantry, GrenadePayload::SatchelCharge, 1.0);
    assert!(is_heavy_gammon(&w, &orphan));
}

#[test]
fn m58_r9_gammon_bomb_loads_its_retail_model() {
    use crate::units::{GAMMON_BOMB_RGM, PreloadedUnitArt, UnitArtKind};
    let targets: HashMap<UnitArtKind, &str> = PreloadedUnitArt::retail_targets().into_iter().collect();
    assert_eq!(targets.get(&UnitArtKind::GammonBomb).copied(), Some(GAMMON_BOMB_RGM));
    let Some(vfs) = live_vfs() else {
        eprintln!("skipping: CoH2 install not found");
        return;
    };
    assert!(vfs.read(GAMMON_BOMB_RGM).is_ok(), "{GAMMON_BOMB_RGM} is not in the archive");
    let art = PreloadedUnitArt::load_targets(&vfs, [(UnitArtKind::GammonBomb, GAMMON_BOMB_RGM)]);
    let model = art.models.get(&UnitArtKind::GammonBomb).expect("the Gammon bomb loads");
    let verts: usize = model.submeshes.iter().map(|s| s.positions.len()).sum();
    assert!(verts >= 20, "{GAMMON_BOMB_RGM}: {verts} vertices");
}

// ---------------------------------------------------------------- R10 (BUG-123 / BUG-155)

#[test]
fn m58_r10_wreck_parser_refuses_bytes_with_no_model() {
    assert!(parse_wreck_rgm(b"").is_none());
    assert!(parse_wreck_rgm(b"not an rgm file at all").is_none());
}

#[test]
fn m58_r10_live_every_vehicle_prop_wreck_parses_natively() {
    let Some(vfs) = live_vfs() else {
        eprintln!("skipping: CoH2 install not found");
        return;
    };
    let mut parsed = 0;
    let mut bad = Vec::new();
    for prop in poz2_map::RETAIL_VEHICLE_PROPS {
        let Ok(bytes) = vfs.read(prop.rgm) else {
            continue;
        };
        match parse_wreck_rgm(&bytes) {
            Some(_) => parsed += 1,
            None => bad.push(prop.rgm),
        }
    }
    assert!(parsed > 0, "no vehicle prop model in the archive");
    assert!(bad.is_empty(), "{} vehicle props parse to nothing: {bad:#?}", bad.len());
}

// ---------------------------------------------------------------- R11 (BUG-152)

#[test]
fn m58_r11_captured_buildings_take_their_armys_retail_health() {
    let mut w = world();
    w.players[0].faction = Faction::Okw;
    w.players[1].faction = Faction::Soviet;
    let cases = [
        (0u8, BuildingKind::Barracks, Faction::Okw, 1920.0),
        (0, BuildingKind::SupportDepot, Faction::Okw, 1920.0),
        (0, BuildingKind::MotorPool, Faction::Okw, 1600.0),
        (1, BuildingKind::Barracks, Faction::Soviet, poz2_sim::building_max_hp(BuildingKind::Barracks)),
    ];
    for (owner, kind, faction, hp) in cases {
        let id = capture_push_building(&mut w, owner, kind, 10.0, 10.0, 0.0);
        let b = w.buildings.iter().find(|b| b.id == id).expect("pushed");
        assert_eq!(b.max_hp, hp, "{faction:?} {kind:?}");
        assert_eq!(b.hp, b.max_hp);
        assert_eq!(b.max_hp, poz2_sim::building_max_hp_for_faction(faction, kind));
    }
}
