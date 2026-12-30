//! Team weapon tests: the team weapon arc states, the gunner's seat at every
//! army's machine gun, and the weapon tray on the squad banner.

use super::*;
use poz2_sim::SquadUpgrade;
use team_weapon_phase::TeamWeaponPhase as Phase;

fn team_weapon(role: SquadRole, faction: Faction, sbps: &str) -> poz2_sim::Squad {
    let mut w = super::m20_replay_tests::flat_world(70);
    let id = w.spawn_squad(0, role).expect("team weapon");
    let sq = w.squads.get_mut(&id).unwrap();
    sq.origin_faction = faction;
    sq.retail_squad = sbps.to_string();
    sq.cur_speed = 0.0;
    sq.target_pos = None;
    sq.waypoints.clear();
    sq.desired_facing = None;
    sq.packup_timer_secs = 0.0;
    sq.setup_progress = 1.0;
    sq.clone()
}

/// Every machine gun team of the five armies.
const HMG_TEAMS: [(Faction, &str, UnitArtKind); 6] = [
    (Faction::Wehrmacht, "mg42_heavy_machine_gun_squad_mp", UnitArtKind::GermanHmgGun),
    (Faction::Okw, "mg34_heavy_machine_gun_squad_mp", UnitArtKind::OkwHmgGun),
    (Faction::British, "british_machine_gun_squad_mp", UnitArtKind::BritishHmgGun),
    (Faction::Soviet, "m1910_maxim_heavy_machine_gun_squad_mp", UnitArtKind::SovietHmgGun),
    (Faction::Soviet, "dshk_38_hmg_squad_mp", UnitArtKind::SovietDshk),
    (Faction::UsForces, "m2hb_50cal_hmg_squad_mp", UnitArtKind::UsfHmgGun),
];

const AT_TEAMS: [(Faction, &str); 4] = [
    (Faction::Wehrmacht, "pak40_75mm_at_gun_squad_mp"),
    (Faction::Soviet, "zis-3_76mm_field_gun_squad_mp"),
    (Faction::UsForces, "m1_57mm_at_gun_squad_mp"),
    (Faction::British, "6_pounder_at_gun_squad_mp"),
];

/// BUG-296: the arc on the weapon shows only while it is set up or being set up; a drag
/// preview draws its own arc at the cursor instead; teardown and walking show none.
#[test]
fn bug296_firing_arc_shows_only_for_drag_setup_and_set_up() {
    let teams: Vec<poz2_sim::Squad> = HMG_TEAMS
        .iter()
        .map(|&(f, n, _)| team_weapon(SquadRole::MachineGun, f, n))
        .chain(AT_TEAMS.iter().map(|&(f, n)| team_weapon(SquadRole::AtGun, f, n)))
        .collect();
    for base in teams {
        let n = base.retail_squad.clone();
        let sel: HashSet<SquadId> = [base.id].into_iter().collect();
        let shown = |sq: &poz2_sim::Squad| squad_firing_cone_shown(sq, &sel, false, false);

        // Set up.
        assert_eq!(team_weapon_phase::team_weapon_phase(&base), Phase::SetUp, "{n}");
        assert!(shown(&base), "{n}: set up");
        // Drag preview: the arc at the cursor replaces the one on the gun.
        assert!(!squad_firing_cone_shown(&base, &sel, false, true), "{n}: the drag draws its own arc");

        // Setting up, from its first moment to its last.
        for p in [0.0, 0.1, 0.5, 0.95] {
            let mut sq = base.clone();
            sq.setup_progress = p;
            assert_eq!(team_weapon_phase::team_weapon_phase(&sq), Phase::SettingUp, "{n} at {p}");
            assert!(shown(&sq), "{n}: setting up at {p}");
        }

        // Tearing down, ordered off or only to a new facing.
        for target in [None, Some((60.0, 60.0))] {
            let mut sq = base.clone();
            sq.packup_timer_secs = 0.6;
            sq.setup_progress = 0.0;
            sq.target_pos = target;
            assert_eq!(team_weapon_phase::team_weapon_phase(&sq), Phase::TearingDown, "{n}");
            assert!(!shown(&sq), "{n}: teardown");
        }

        // Walking, coasting to a stop, retreating.
        let mut walk = base.clone();
        walk.setup_progress = 0.0;
        walk.target_pos = Some((60.0, 60.0));
        walk.cur_speed = 2.0;
        let mut coast = base.clone();
        coast.setup_progress = 0.0;
        coast.cur_speed = 0.8;
        let mut flee = base.clone();
        flee.setup_progress = 0.0;
        flee.retreating = true;
        for sq in [walk, coast, flee] {
            assert_eq!(team_weapon_phase::team_weapon_phase(&sq), Phase::Mobile, "{n}");
            assert!(!shown(&sq), "{n}: on the move");
            assert!(!squad_firing_cone_shown(&sq, &sel, false, true), "{n}: only the drag preview");
        }
    }

    // An AT gun wheeling its carriage round with the trails up is repositioning.
    let mut pak = team_weapon(SquadRole::AtGun, Faction::Wehrmacht, "pak40_75mm_at_gun_squad_mp");
    pak.setup_progress = 0.0;
    pak.desired_facing = Some(2.0);
    if pak.at_gun_motion_state().is_some() {
        assert_eq!(team_weapon_phase::team_weapon_phase(&pak), Phase::Mobile);
    }
    // Mortars keep their range rings on the move.
    let mut mortar = team_weapon(SquadRole::Mortar, Faction::Wehrmacht, "mortar_team_81mm_mp");
    mortar.target_pos = Some((60.0, 60.0));
    assert!(team_weapon_phase::team_weapon_arc_live(&mortar));
}

/// BUG-296: the whole sequence the sim runs for a move order: arc on, off through teardown
/// and the walk, on again for the new setup.
#[test]
fn bug296_arc_follows_a_real_move_order() {
    let mut w = super::m20_replay_tests::flat_world(71);
    // The Wehrmacht's MG42: a Maxim on its wheels has no teardown.
    let id = w.spawn_squad(1, SquadRole::MachineGun).expect("mg");
    w.squads.get_mut(&id).unwrap().setup_progress = 1.0;
    let sel: HashSet<SquadId> = [id].into_iter().collect();
    let (x, z) = (w.squads[&id].x, w.squads[&id].z);
    assert!(squad_firing_cone_shown(&w.squads[&id], &sel, false, false));
    w.apply_commands(1, &[SimCommand::Move { squad_id: id, x: x + 6.0, z: z + 6.0, facing: None }]);
    let mut phases = vec![Phase::SetUp];
    for _ in 0..400 {
        let sq = &w.squads[&id];
        let p = team_weapon_phase::team_weapon_phase(sq);
        assert_eq!(
            squad_firing_cone_shown(sq, &sel, false, false),
            matches!(p, Phase::SetUp | Phase::SettingUp),
            "{p:?}"
        );
        if phases.last() != Some(&p) {
            phases.push(p);
        }
        if p == Phase::SetUp && phases.len() > 2 {
            break;
        }
        w.step();
    }
    assert_eq!(phases, [Phase::SetUp, Phase::TearingDown, Phase::Mobile, Phase::SettingUp, Phase::SetUp]);
}

/// BUG-296: at every army's machine gun the gun stands at its retail station from the
/// gunner along the facing, and its barrel tip is ahead of both.
#[test]
fn bug296_every_hmg_stands_at_its_gunners_retail_station() {
    for (faction, name, kind) in HMG_TEAMS {
        let sq = team_weapon(SquadRole::MachineGun, faction, name);
        assert_eq!(units::squad_crew_weapon_kind(&sq), Some(kind), "{name}");
        assert!(units::is_hmg(&sq), "{name}");
        let station = anim::hmg_gunner_station(&sq).expect("station");
        assert_eq!(station.y < -0.5, !units::is_tripod_hmg(&sq), "{name}: low guns lie further back");
        let slot = Vec2::from(sq.slot_offsets[0]);
        for yaw in [0.0f32, 0.9, -2.3, PI] {
            let fwd = Vec2::new(yaw.sin(), yaw.cos());
            let gun = crew_gun_local_offset(&sq, yaw, false);
            let d = gun - slot;
            assert!((d.dot(fwd) + station.y).abs() < 1e-4, "{name}: {d:?}");
            assert!(d.perp_dot(fwd).abs() < 0.07, "{name}: gunner in line with the barrel");
            let left = team_weapon_phase::body_to_world(Vec2::X, yaw);
            assert!((left.dot(fwd)).abs() < 1e-5);
            // The loader kneels level with the gunner, on the gun's left.
            let loader = team_weapon_phase::body_to_world(anim::HMG_LOADER_STATION, yaw);
            assert!(loader.dot(left) > 0.6 && loader.dot(fwd).abs() < 0.3, "{name}");
        }
        assert_eq!(anim::crew_seat(&sq, 0).map(|s| s.1), Some(anim::CrewSeat::Gunner), "{name}");
        assert!(!crew_weapon_carried(&sq), "{name}");
        // Out of the mount the gun rides in the crew's arms and nobody sits.
        let mut up = sq.clone();
        up.setup_progress = 0.2;
        assert!(crew_weapon_carried(&up) && anim::crew_seat(&up, 0).is_none(), "{name}");
        // They take it off the mount where it stands, whether they are to go or to run.
        for flees in [false, true] {
            let mut down = sq.clone();
            (down.setup_progress, down.packup_timer_secs) = (0.0, 0.5);
            (down.target_pos, down.retreating) = (Some((60.0, 60.0)), flees);
            down.turret_yaw = down.facing_yaw + 0.4;
            assert!(!crew_weapon_carried(&down) && anim::crew_seat(&down, 0).is_some(), "{name}");
            let swung = team_weapon_traverse(&down, down.facing_yaw, down.turret_yaw);
            assert!((swung - 0.4).abs() < 1e-4, "{name}: still where it pointed: {swung}");
            down.packup_timer_secs = 0.0;
            assert!(crew_weapon_carried(&down) && anim::crew_seat(&down, 0).is_none(), "{name}");
            assert_eq!(team_weapon_traverse(&down, down.facing_yaw, down.turret_yaw), 0.0, "{name}");
        }
    }
    // A Raketenwerfer is no machine gun, whatever role its archive path gave it.
    let puppchen = team_weapon(SquadRole::MachineGun, Faction::Okw, "raketenwerfer43_88mm_puppchen_antitank_gun_squad_mp");
    assert!(anim::hmg_gunner_station(&puppchen).is_none());
}

// ------------------------------------------------------------------ BUG-295

/// `(army, role, retail weapon name, upgrade, silhouette)` of the eight reported weapons.
fn reported_weapons() -> Vec<(Faction, &'static str, Option<SquadUpgrade>, &'static str)> {
    use SquadUpgrade as U;
    vec![
        (Faction::Wehrmacht, "grenadier_mg42lmg_mp", Some(U::Mg42Lmg), "Icons_weapons_weapon_mg42"),
        (Faction::UsForces, "riflemen_bar_30_06_light_machine_gun_mp", Some(U::Bar), "Icons_weapons_weapon_m1918a2_browning"),
        (Faction::Wehrmacht, "panzerschreck_panzer_grenadier_mp", Some(U::Panzerschreck), "Icons_weapons_weapon_panzerschreck"),
        (Faction::Soviet, "ptrs_at_rifle_mp", Some(U::Ptrs), "Icons_weapons_weapon_ptrs"),
        (Faction::British, "tommy_bren_light_machine_gun_mp", Some(U::Bren), "Icons_weapons_weapon_bren"),
        (Faction::British, "commando_vickers_k_light_machine_gun_mp", None, "Icons_weapons_weapon_vickers_lmg"),
        (Faction::Wehrmacht, "flamethrower_pioneer_mp", Some(U::Flamethrower), "Icons_weapons_weapon_flamethrower"),
        (Faction::Soviet, "engineer_minesweeper_mp", Some(U::MineSweeper), "Icons_weapons_weapon_minesweeper"),
    ]
}

fn arm(sq: &mut poz2_sim::Squad, name: &str, upgrade: Option<SquadUpgrade>) {
    let mut weapon = sq.weapon.clone();
    weapon.name = name.to_string();
    sq.slot_weapons.push(poz2_sim::SlotWeapon {
        upgrade: None,
        commander_upgrade: None,
        weapon,
        carriers: 1,
        cooldown_secs: 0.0,
        mag_remaining: 1,
        fixed: false,
        item_slots: 1,
    });
    // The same weapon also recorded as an installed upgrade, the way that drew it twice.
    if let Some(u) = upgrade {
        sq.squad_upgrades.push(u);
        sq.has_minesweeper |= u == SquadUpgrade::MineSweeper;
        sq.has_flamethrower |= u == SquadUpgrade::Flamethrower;
    }
}

/// BUG-295: the tray is as wide as the retail one to its shield, holds its silhouettes at
/// the retail 3:1, is centred, and overlaps the shield's point: no gap, nothing beside it.
#[test]
fn bug295_the_weapon_tray_is_docked_into_the_shield() {
    assert!(weapon_silhouettes::weapon_tray_rect(0).is_none(), "no weapon, no tray");
    assert_eq!(weapon_silhouettes::weapon_tray_lift_px(0), 0.0);
    let (w, h) = weapon_silhouettes::OVERHEAD_WEAPON_ICON_PX;
    assert!((w / h - 3.0).abs() < 0.02, "the 48 x 16 icon keeps its shape");
    // M75 (BUG-426): a little under the retail icon-to-shield width.
    let want = 48.0 / 40.0 * weapon_silhouettes::OVERHEAD_WEAPON_ICON_SHRINK;
    assert!((w / weapon_silhouettes::BANNER_SHIELD_PX.x - want).abs() < 0.03, "icon to shield width");
    assert!(w < 39.0 && h < 13.0, "smaller than the M70 tray's 39 x 13");
    for n in 1..=weapon_silhouettes::OVERHEAD_WEAPON_SLOTS {
        let (at, size) = weapon_silhouettes::weapon_tray_rect(n).unwrap();
        assert!((at.x + size.x * 0.5 - weapon_silhouettes::BANNER_SHIELD_PX.x * 0.5).abs() < 1e-3, "centred");
        assert!(at.y < weapon_silhouettes::BANNER_SHIELD_PX.y - 4.0, "overlaps the shield's point");
        assert!(at.y > weapon_silhouettes::BANNER_SHIELD_PX.y * 0.75, "clear of the HP bar and the unit symbol");
        assert!(size.y >= h * n as f32, "every silhouette inside the plate");
        assert!((weapon_silhouettes::weapon_tray_lift_px(n) - (at.y + size.y - weapon_silhouettes::BANNER_SHIELD_PX.y)).abs() < 1e-3);
    }
}

#[test]
fn bug295_each_weapon_upgrade_shows_one_silhouette() {
    for (faction, name, upgrade, icon) in reported_weapons() {
        let mut sq = team_weapon(SquadRole::LineInfantry, faction, "");
        sq.slot_weapons.clear();
        assert!(weapon_silhouettes::squad_weapon_silhouettes(&sq, faction).is_empty(), "{name}: nothing before the upgrade");
        arm(&mut sq, name, upgrade);
        assert_eq!(weapon_silhouettes::squad_weapon_silhouettes(&sq, faction), [icon], "{name}");
    }
    // An army kit icon and the slot weapon's own icon for one gun count as one.
    let mut us = team_weapon(SquadRole::LineInfantry, Faction::UsForces, "");
    us.slot_weapons.clear();
    arm(&mut us, "flamethrower_rear_echelon_mp", Some(SquadUpgrade::Flamethrower));
    assert_eq!(weapon_silhouettes::squad_weapon_silhouettes(&us, Faction::UsForces).len(), 1);
    // Two different weapons are two rows of one tray.
    arm(&mut us, "m9_bazooka_mp", Some(SquadUpgrade::Bazooka));
    assert_eq!(weapon_silhouettes::squad_weapon_silhouettes(&us, Faction::UsForces).len(), 2);
}

/// The KV-8 looks like a KV-1, so its banner says what it is, with either gun up.
#[test]
fn a_kv_8_wears_a_flamethrower_on_its_banner_and_a_kv_1_does_not() {
    use poz2_sim::vehicles::kv8_weapons::{kv8_45mm_weapon, kv8_flamethrower_weapon};
    let tank = |stem: &str, name: &str| {
        let mut sq = team_weapon(SquadRole::LightTank, Faction::Soviet, "");
        sq.slot_weapons.clear();
        (sq.retail_squad, sq.display_name) = (stem.into(), name.into());
        sq
    };
    let mut kv8 = tank("kv-8_mp", "KV-8");
    for gun in [kv8_flamethrower_weapon(), kv8_45mm_weapon()] {
        kv8.weapon = gun;
        let badge = weapon_silhouettes::squad_weapon_silhouettes(&kv8, Faction::Soviet);
        assert_eq!(badge, [weapon_silhouettes::KV8_FLAMETHROWER_ICON]);
    }
    assert!(weapon_silhouettes::RETAIL_WEAPON_SILHOUETTES.contains(&weapon_silhouettes::KV8_FLAMETHROWER_ICON));
    let kv1 = tank("kv-1_mp", "KV-1");
    assert!(weapon_silhouettes::squad_weapon_silhouettes(&kv1, Faction::Soviet).is_empty());
}

/// BUG-295 end to end: every armed squad's banner has exactly one tray, a child of its
/// shield node, with exactly one visible silhouette in it.
#[test]
fn bug295_banners_draw_one_docked_tray_and_no_loose_badge() {
    let mut w = super::m20_replay_tests::flat_world(295);
    w.players[0].popcap_max = 500;
    let mut armed = Vec::new();
    for (_, name, upgrade, _) in reported_weapons() {
        let id = w.spawn_squad(0, SquadRole::LineInfantry).expect("squad");
        let sq = w.squads.get_mut(&id).unwrap();
        sq.slot_weapons.clear();
        arm(sq, name, upgrade);
        armed.push(id);
    }
    let plain = w.spawn_squad(0, SquadRole::LineInfantry).expect("squad");
    w.squads.get_mut(&plain).unwrap().slot_weapons.clear();

    let mut world = World::new();
    world.insert_resource(super::m21_render_clarity_tests::sim_with(w, FogPov::ObserverAll));
    world.init_resource::<SimPoseInterpolation>();
    world.init_resource::<PlayerControlState>();
    world.init_resource::<Time>();
    let mut handles = HashMap::new();
    for (_, _, _, icon) in reported_weapons() {
        handles.insert(weapon_silhouettes::banner_icon_key(icon), crate::handle_from_u128(handles.len() as u128 + 1));
    }
    world.insert_resource(UiIconBank { handles });
    world.spawn((Camera::default(), GlobalTransform::default(), RtsCamera { focus: Vec3::ZERO, distance: 40.0, yaw: 0.0, pitch: 0.9, bounds_half_x: 128.0, bounds_half_z: 128.0, base_elevation: 0.0 }));
    let mut schedule = Schedule::default();
    schedule.add_systems(sync_overhead_health_bars);
    schedule.run(&mut world);
    schedule.run(&mut world);

    let trays: Vec<(SquadId, Display, Entity)> = world
        .query::<(&OverheadWeaponTray, &Node, &ChildOf)>()
        .iter(&world)
        .map(|(t, n, p)| (t.squad_id, n.display, p.parent()))
        .collect();
    let pips: HashMap<SquadId, Entity> = world
        .query::<(&OverheadModelPip, &ChildOf)>()
        .iter(&world)
        .map(|(p, parent)| (p.squad_id, parent.parent()))
        .collect();
    for id in armed.iter().chain([&plain]) {
        let mine: Vec<_> = trays.iter().filter(|t| t.0 == *id).collect();
        assert_eq!(mine.len(), 1, "one tray");
        let want = if *id == plain { Display::None } else { Display::Flex };
        assert_eq!(mine[0].1, want);
        // The HP bar's track and the tray hang from the same shield node.
        let shield = world.get::<ChildOf>(pips[id]).unwrap().parent();
        assert_eq!(mine[0].2, shield, "the tray is part of the shield");
    }
    let mut lit: HashMap<SquadId, usize> = HashMap::new();
    for (slot, node) in world.query::<(&OverheadUpgradeSlot, &Node)>().iter(&world) {
        *lit.entry(slot.squad_id).or_default() += usize::from(node.display == Display::Flex);
    }
    for id in &armed {
        assert_eq!(lit[id], 1, "one silhouette");
    }
    assert_eq!(lit[&plain], 0);
    for (tag, node) in world.query::<(&OverheadUpgradeTag, &Node)>().iter(&world) {
        assert_eq!(node.display, Display::None, "no text tag beside the icon of {}", tag.squad_id);
    }
}

/// BUG-295 live: the banner copy of every reported silhouette is mostly white inside a
/// dark edge (the raw art averages under a third).
#[test]
fn bug295_live_silhouettes_turn_crisp_white() {
    let Some(vfs) = poz2_vfs::discover_coh2_install(None).ok().and_then(|d| Vfs::mount(&d, "english").ok()) else {
        eprintln!("skipping: CoH2 install not found");
        return;
    };
    let atlas = poz2_art::GfxIconAtlas::parse_from_vfs(&vfs).expect("coh2ui.gfx");
    let names: Vec<&str> = reported_weapons().iter().map(|w| w.3).collect();
    let icons = atlas.load_icons(&vfs, &names);
    for name in names {
        let i = &icons[name];
        let crisp = weapon_silhouettes::crisp_silhouette(&i.rgba, i.width, i.height);
        let solid = |b: &[u8]| b.as_chunks::<4>().0.iter().filter(|p| p[3] > 160).map(|p| p[0]).collect::<Vec<_>>();
        let (raw, new) = (solid(&i.rgba), solid(&crisp));
        assert_eq!(raw.len(), new.len(), "{name}: same outline");
        let bright = |v: &[u8]| v.iter().filter(|&&p| p > 170).count() as f32 / v.len() as f32;
        assert!(bright(&new) > 0.42, "{name}: {:.2} white", bright(&new));
        assert!(bright(&new) >= bright(&raw) - 0.05, "{name}: {:.2} from {:.2}", bright(&new), bright(&raw));
        let dark = |v: &[u8]| v.iter().filter(|&&p| p < 30).count();
        eprintln!("{name}: {} px, white {:.2} -> {:.2}, dark {} -> {}", new.len(), bright(&raw), bright(&new), dark(&raw), dark(&new));
        assert!(dark(&new) > new.len() / 6, "{name}: a dark edge");
    }
}

// =======================================================================================
// BUG-299: emplacement ghosts and the M7 mine
// =======================================================================================

/// The Bofors and 17-pounder ghosts bring the pit the placed gun stands in; other ghosts
/// bring none.
#[test]
fn bug299_emplacement_ghosts_show_their_pit() {
    let pit = |k| placement_ghost_pit(PlacementMode::BuildDefense(k));
    assert_eq!(pit(FieldDefenseKind::Bofors), Some(UnitArtKind::BritishPitSmall));
    assert_eq!(pit(FieldDefenseKind::SeventeenPounder), Some(UnitArtKind::BritishPitLarge));
    for k in [FieldDefenseKind::Pak43, FieldDefenseKind::Bunker, FieldDefenseKind::MortarPit, FieldDefenseKind::Sandbags] {
        assert_eq!(pit(k), None, "{k:?}");
    }
    assert_eq!(placement_ghost_pit(PlacementMode::AttackMove), None);
    // The retail build-menu entries reach the same pits.
    let mut retail = Vec::new();
    for index in 0..=u16::MAX {
        let Some(ebp) = input::retail_construction_ebp(index) else { break };
        if let Some(art) = placement_ghost_pit(PlacementMode::BuildRetail(index)) {
            retail.push((ebp, art));
        }
    }
    assert!(retail.iter().any(|(_, a)| *a == UnitArtKind::BritishPitSmall), "{retail:?}");
    assert!(retail.iter().any(|(_, a)| *a == UnitArtKind::BritishPitLarge), "{retail:?}");
    // The outline hugs the widest side of the pit.
    assert_eq!(placement_pit_ring_radius((Vec3::new(-5.0, 0.0, -6.5), Vec3::new(5.5, 2.0, 6.0))), 6.5);
}

/// The Rear Echelon's mine is its own M7, not the Soviet TM-35.
#[test]
fn bug299_rear_echelon_lays_the_retail_m7() {
    let ebp = poz2_sim::defense_marker_ebp(Faction::UsForces, FieldDefenseKind::LandMine);
    assert_eq!(ebp, "m7_mines_mp");
    assert_eq!(construction_art_for_ebp(FieldDefenseKind::LandMine, ebp), Some(UnitArtKind::M7LightMine));
    assert_eq!(units::retail_rgm_of(UnitArtKind::M7LightMine), Some(units::M7_LIGHT_MINE_RGM));
    let index = input::retail_construction_index("m7_mines_mp").expect("in the build menu");
    assert_eq!(
        placement_ghost_art(
            PlacementMode::BuildRetail(index),
            Faction::UsForces,
            &british_model_tests::lib_with(&[UnitArtKind::M7LightMine])
        ),
        Some(UnitArtKind::M7LightMine)
    );
    let Some(vfs) = british_model_tests::live_vfs() else { return };
    assert_eq!(british_model_tests::ebps_animator_rgm(&vfs, "m7_mines_mp"), units::M7_LIGHT_MINE_RGM);
    let art = units::PreloadedUnitArt::load_targets(&vfs, [(UnitArtKind::M7LightMine, units::M7_LIGHT_MINE_RGM)]);
    let model = &art.models[&UnitArtKind::M7LightMine];
    let tris: usize = model.submeshes.iter().map(|s| s.indices.len() / 3).sum();
    assert!(tris > 20, "the mine has a mesh: {tris} triangles");
    let top = model.submeshes.iter().flat_map(|s| &s.positions).map(|p| p[1]).fold(f32::MIN, f32::max);
    assert!((0.02..0.6).contains(&top), "it lies flat: {top} m");
}

// =======================================================================================
// BUG-297: aims drawn in the base game's sprites
// =======================================================================================

/// Strikes are red, smoke and support green, refused points red; a barrage marks its dead
/// zone inside its range.
#[test]
fn bug297_aims_take_the_retail_colours() {
    let w = super::m20_replay_tests::flat_world(297);
    let aim = |in_range, smoke| {
        let mut ink = ReticleCanvas::default();
        let p = EmplacementAimPreview { origin: (0.0, 0.0), range_m: 60.0, min_m: 0.0, at: (20.0, 0.0), radius_m: 6.0, in_range, smoke };
        draw_emplacement_aim(&mut ink, &w, &p);
        ink
    };
    let strike = aim(true, false);
    assert_eq!(strike.quads(ReticleSprite::ArrowRed), 8, "the 81 mm pattern");
    assert_eq!(strike.quads(ReticleSprite::ArrowGreen), 0);
    let smoke = aim(true, true);
    assert_eq!((smoke.quads(ReticleSprite::ArrowGreen), smoke.quads(ReticleSprite::ArrowRed)), (8, 0));
    let refused = aim(false, true);
    assert_eq!((refused.quads(ReticleSprite::ArrowRed), refused.quads(ReticleSprite::DotWhite)), (8, 0));

    let mut ink = ReticleCanvas::default();
    let bounds = input::BarrageAimBounds { squad_id: 1, from: (0.0, 0.0), min: 25.0, max: 80.0 };
    draw_min_max_range_rings(&mut ink, &w, &bounds);
    let want = reticle::range_ring_ticks(80.0) + reticle::range_ring_ticks(25.7);
    assert_eq!(ink.quads(ReticleSprite::TickRed), want);
    assert!(ink.batches.contains_key(&ReticleSprite::RingRed), "the dead zone glows");
}

/// A strike run shows its lane, its chevrons and where it hits; smoke drops are five green
/// circles on a green arrow.
#[test]
fn bug297_smoke_run_is_five_green_circles_on_an_arrow() {
    let w = super::m20_replay_tests::flat_world(298);
    let mut ink = ReticleCanvas::default();
    draw_smoke_run_arrow(&mut ink, &w, (-30.0, 0.0), (30.0, 0.0));
    assert!(ink.quads(ReticleSprite::ChevronGreen) > 8);
    assert!(!ink.batches.contains_key(&ReticleSprite::ChevronRed));
    // #130: dashes, no glow.
    assert!(!ink.batches.contains_key(&ReticleSprite::RingGreen));
    let rim = &ink.batches[&ReticleSprite::DotWhite];
    let reach = rim.positions.iter().map(|p| p[0].abs()).fold(0.0, f32::max);
    assert!((reach - 30.0 - poz2_sim::SMOKE_RUN_RADIUS_M).abs() < 0.2, "{reach}");
}

/// The M70 systems' parameters never alias: Bevy would panic on the client's first frame.
#[test]
fn m70_systems_have_disjoint_queries() {
    let mut world = World::new();
    let mut schedule = Schedule::default();
    schedule.add_systems((
        draw_tactical_gizmos,
        draw_kit_ability_targeting,
        sync_placement_ghost,
        reticle::flush_reticle_canvas,
        lobby::sync_lobby_commander_card,
        lobby::sync_team_header_colors,
        lobby::sync_loading_screen,
        gui::sync_commander_preview_card,
        hud_panels::bevel_hud_panels,
        hud_panels::embolden_hud_titles,
    ));
    schedule.initialize(&mut world).expect("systems must have disjoint queries");
}

/// What one frame of the battlefield overlays draws: the colours of the ground fills on show
/// and of the thin lines, for `ctrl` under "Selected Only" arcs or with every own arc shown.
fn arcs_drawn(sim: SimResource, ctrl: PlayerControlState, weapon_arcs_always: bool) -> (Vec<Color>, Vec<LinearRgba>, World) {
    use bevy::gizmos::{AppGizmoBuilder, GizmoAsset, config::DefaultGizmoConfigGroup};
    let mut app = App::new();
    app.add_plugins((MinimalPlugins, AssetPlugin::default()))
        .init_asset::<Mesh>()
        .init_asset::<StandardMaterial>()
        .init_asset::<GizmoAsset>()
        .init_gizmo_group::<DefaultGizmoConfigGroup>()
        .insert_resource(sim)
        .insert_resource(ctrl)
        .insert_resource(GameOptions { weapon_arcs_always, ..GameOptions::default() })
        .init_resource::<SimPoseInterpolation>()
        .init_resource::<ReticleCanvas>()
        .add_systems(Update, draw_tactical_gizmos);
    app.update();
    let mut world = std::mem::take(app.world_mut());
    let mut fills = world.query_filtered::<(&MeshMaterial3d<StandardMaterial>, &Visibility), With<TacticalDecal>>();
    let materials = world.resource::<Assets<StandardMaterial>>();
    let fills = fills
        .iter(&world)
        .filter(|(_, v)| **v == Visibility::Visible)
        .map(|(m, _)| materials.get(&m.0).unwrap().base_color)
        .collect();
    let lines = world.resource::<Assets<GizmoAsset>>().iter().flat_map(|(_, g)| [g.buffer().list_colors.clone(), g.buffer().strip_colors.clone()].concat()).collect();
    (fills, lines, world)
}

/// A 4v4 in which seats 2 (`ALLY`), 4 and 0 hold set-up guns on one side, seat 1 on the other.
fn guns_of_both_sides(local: u8) -> (SimResource, [SquadId; 5]) {
    let mut sim = crate::observer_hud::tests::four_v_four();
    sim.local_player_id = local;
    let mut gun = |pid: u8, role, x: f32| {
        sim.world.players[usize::from(pid)].popcap_max = 200;
        let id = sim.world.spawn_squad(pid, role).unwrap();
        let sq = sim.world.squads.get_mut(&id).unwrap();
        (sq.x, sq.z, sq.setup_progress, sq.packup_timer_secs, sq.cur_speed) = (x, 0.0, 1.0, 0.0, 0.0);
        (sq.target_pos, sq.desired_facing) = (None, None);
        sq.waypoints.clear();
        id
    };
    let guns = [
        gun(0, SquadRole::MachineGun, -40.0),
        gun(2, SquadRole::MachineGun, -10.0),
        gun(4, SquadRole::AtGun, 10.0),
        gun(6, SquadRole::Mortar, 25.0),
        gun(1, SquadRole::MachineGun, 40.0),
    ];
    sim.fog_pov = FogPov::ObserverAll;
    (sim, guns)
}

/// A teammate's gun that is clicked shows its field of fire in that teammate's colour, with
/// "Selected Only" arcs too, and never one the player did not click.
#[test]
fn an_inspected_allied_gun_shows_its_arc_in_its_owners_colour() {
    for always in [false, true] {
        for (which, owner) in [(1, 2u8), (2, 4)] {
            let (sim, guns) = guns_of_both_sides(0);
            let ctrl = PlayerControlState { inspected_ally: Some(guns[which]), ..default() };
            let color = player_color_srgb(owner, 0, 0, 0);
            let (fills, lines, _) = arcs_drawn(sim, ctrl, always);
            assert!(fills.contains(&color.with_alpha(ALLY_ARC_FILL_ALPHA)), "seat {owner}, always {always}: {fills:?}");
            assert!(lines.contains(&color.with_alpha(ALLY_ARC_ALPHA).to_linear()), "seat {owner}: no outline");
            // With every own arc on, the local player's machine gun has its own look beside it.
            assert_eq!(fills.contains(&srgba4(CONE_FILL_FRIENDLY)), always);
            assert_eq!(fills.len(), 1 + usize::from(always));
        }
        let (sim, _) = guns_of_both_sides(0);
        let (fills, _, _) = arcs_drawn(sim, PlayerControlState::default(), always);
        assert_eq!(fills.len(), usize::from(always), "nothing of a teammate's until it is clicked");
    }
}

/// The other side's seats see the same for their teammates, and nothing of it for the enemy.
#[test]
fn allied_arcs_follow_the_viewers_side() {
    let (sim, guns) = guns_of_both_sides(3);
    let enemy = PlayerControlState { inspected_enemy: Some(guns[1]), ..default() };
    let (fills, ..) = arcs_drawn(sim, enemy, false);
    assert_eq!(fills, [srgba4(CONE_FILL_ENEMY)], "an enemy's stays red");
    // A stale click on what is no teammate's gives nothing away.
    let (sim, guns) = guns_of_both_sides(3);
    let (fills, ..) = arcs_drawn(sim, PlayerControlState { inspected_ally: Some(guns[1]), ..default() }, false);
    assert!(fills.is_empty(), "{fills:?}");
    let (sim, guns) = guns_of_both_sides(3);
    let (fills, ..) = arcs_drawn(sim, PlayerControlState { inspected_ally: Some(guns[4]), ..default() }, false);
    assert_eq!(fills, [player_color_srgb(1, 1, 3, 1).with_alpha(ALLY_ARC_FILL_ALPHA)]);
}

/// An allied mortar's reach is a circle in its owner's colour, with the red dead zone inside;
/// a gun that is packed up covers nothing.
#[test]
fn an_inspected_allied_mortar_shows_its_reach_and_a_packed_gun_nothing() {
    let (sim, guns) = guns_of_both_sides(0);
    let (fills, lines, world) = arcs_drawn(sim, PlayerControlState { inspected_ally: Some(guns[3]), ..default() }, false);
    assert!(fills.is_empty());
    assert!(lines.contains(&player_color_srgb(6, 0, 0, 0).with_alpha(ALLY_ARC_ALPHA).to_linear()));
    assert!(world.resource::<ReticleCanvas>().batches.contains_key(&ReticleSprite::RingRed), "the dead zone");

    let (mut sim, guns) = guns_of_both_sides(0);
    sim.world.squads.get_mut(&guns[1]).unwrap().packup_timer_secs = 1.0;
    let (fills, ..) = arcs_drawn(sim, PlayerControlState { inspected_ally: Some(guns[1]), ..default() }, false);
    assert!(fills.is_empty(), "{fills:?}");
}

/// A teammate's base bunker shows its arc the same way.
#[test]
fn an_inspected_allied_bunker_shows_its_arc_in_its_owners_colour() {
    let (mut sim, _) = guns_of_both_sides(0);
    let owner = sim
        .world
        .buildings
        .iter()
        .find(|b| b.kind == BuildingKind::BaseBunker && b.team == 0 && b.owner != 0)
        .map(|b| b.owner);
    let id = match owner {
        Some(owner) => sim.world.buildings.iter().find(|b| b.kind == BuildingKind::BaseBunker && b.owner == owner).unwrap().id,
        None => {
            let mut b = sim.world.buildings.iter().find(|b| b.team == 0).unwrap().clone();
            (b.id, b.kind, b.owner, b.hp) = (99_001, BuildingKind::BaseBunker, 2, 500.0);
            sim.world.buildings.push(b);
            99_001
        }
    };
    let b = sim.world.buildings.iter().find(|b| b.id == id).unwrap();
    let color = player_color_srgb(b.owner, 0, 0, 0);
    let (_, lines, _) = arcs_drawn(sim, PlayerControlState { inspected_allied_building: Some(id), ..default() }, false);
    assert!(lines.contains(&color.with_alpha(ALLY_ARC_ALPHA).to_linear()));
}
