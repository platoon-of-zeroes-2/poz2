//! British emplacements, forward assemblies and wind-up throws, drawn from the sim.
//!
//! * BUG-238: the British posts draw the base 25-pounders `SimWorld::british_base_guns`
//!   fixes to them, one per standing post, none on a wreck.
//! * BUG-239 / 248: an armed emplacement ability aims with its range ring and blast
//!   circle; ground clicks out of range are refused; Piercing Shot fires at once; Hold
//!   Fire toggles.
//! * BUG-228: the Forward Assembly upgrades send `UpgradeForwardAssembly`, one per
//!   assembly.
//! * BUG-245: a British emplacement ghost outside friendly territory is red, and the
//!   HUD says why.
//! * BUG-244: the thrower of a wind-up faces the target and holds its aim clip.

use super::*;
use poz2_sim::abilities::at_snares::{ThrowWindup, ThrowWindupKind};
use poz2_sim::base::forward_assembly::ForwardAssemblyUpgrade;
use poz2_sim::construction::emplacement_abilities::EmplacementAbility;
use poz2_sim::{
    ArmyStatsDb, BaseModuleKind, BunkerUpgrade, FieldDefense, FieldDefenseKind, GrenadePayload, MatchSetup,
    PendingThrow, SIM_TICK_HZ, SquadRole, TechUpgrade,
};

/// A British (player 0) against Wehrmacht world on the flat 256 m test map, rich.
fn brit_world() -> SimWorld {
    brit_world_on(crate::fog::tests::flat_map())
}

fn brit_world_on(map: poz2_map::ScenarioMap) -> SimWorld {
    let setup = MatchSetup { seed: 6666, players: vec![(0, Faction::British), (1, Faction::Wehrmacht)] };
    let mut w = SimWorld::from_map_with_setup(map, ArmyStatsDb::defaults(), &setup);
    for p in &mut w.players {
        p.resources.manpower = 5000.0;
        p.resources.munitions = 2000.0;
        p.resources.fuel = 2000.0;
        p.popcap_max = 500;
    }
    w
}

fn step_secs(w: &mut SimWorld, secs: u32) {
    for _ in 0..(secs * SIM_TICK_HZ) {
        w.step();
    }
}

/// Player 0's commander brings Improved Fortification, and with it the pits' white phosphorus.
pub(crate) fn grant_improved_fortification(w: &mut SimWorld) {
    let unlock = poz2_sim::doctrine::DoctrineUnlock::ImprovedFortification;
    let row = unlock.rows().next().expect("a commander has it");
    w.players[0].doctrine_unlocks.insert(row.rgd_path.to_string());
}

/// A finished British emplacement of player 0 at `(x, z)`.
pub(crate) fn emplacement(w: &mut SimWorld, kind: FieldDefenseKind, x: f32, z: f32) -> u32 {
    let id = 8800 + w.field_defenses.len() as u32;
    let team = w.players[0].team;
    w.field_defenses.push(FieldDefense {
        id,
        owner: 0,
        team,
        faction: Faction::British,
        kind,
        x,
        z,
        yaw: 0.0,
        hp: kind.max_hp(),
        max_hp: kind.max_hp(),
        build_progress: 1.0,
        build_time_secs: 30.0,
        fire_cd: 0.0,
        destroyed: false,
        bunker_upgrade: BunkerUpgrade::None,
        point_index: None,
        squares_built: 0,
        squares_target: 0,
        square_mines: Vec::new(),
    });
    id
}

/// [`brit_world`] with four territory sectors in a row: a base round each HQ (player 0
/// starts at x = -80, player 1 at +80) and the ground before it.
fn brit_world_split() -> SimWorld {
    let mut map = crate::fog::tests::flat_map();
    map.territory = Some(poz2_map::TerritoryGrid { width: 4, height: 1, sectors: vec![1, 3, 4, 2] });
    let mut w = brit_world_on(map);
    // Player 0 also owns the ground between its base and the middle line.
    w.points.push(poz2_sim::CapturePoint {
        id: 103,
        kind: poz2_sim::PointKind::Strategic,
        x: -32.0,
        z: 60.0,
        sector_id: 3,
        owner_team: Some(w.players[0].team),
        capture_progress: 1.0,
        capturing_team: None,
        contested: false,
    });
    // Supply lines reach the new sector on the next step.
    w.step();
    assert!(w.players[0].hq_x < 0.0 && w.players[1].hq_x > 0.0, "player 0 holds the west sector");
    w
}

// ---- BUG-238: the British base guns -----------------------------------------------------

/// BUG-238: each standing post draws exactly the 25-pounder the sim fires from it, at the
/// post's retail gun origin, and a wrecked post draws none.
#[test]
fn british_posts_draw_the_25_pounders_the_sim_fixes_to_them() {
    let mut w = brit_world();
    w.apply_commands(0, &[SimCommand::ResearchUpgrade { upgrade: TechUpgrade::BritishPlatoonPost }]);
    step_secs(&mut w, 20);
    w.apply_commands(0, &[SimCommand::ResearchUpgrade { upgrade: TechUpgrade::BritishCompanyPost }]);
    step_secs(&mut w, 120);
    let guns = w.british_base_guns(0);
    assert_eq!(guns.len(), 2, "one 25-pounder per post");
    let posts: Vec<poz2_sim::BaseModule> = w
        .base_modules
        .iter()
        .filter(|m| {
            m.owner == 0 && matches!(m.kind, BaseModuleKind::BritishPlatoonPost | BaseModuleKind::BritishCompanyPost)
        })
        .cloned()
        .collect();
    assert_eq!(posts.len(), 2, "both posts stand");
    let mut drawn = 0;
    for m in &posts {
        let pieces = british_post_gun_pieces(&w, m);
        assert_eq!(pieces.len(), 1, "{:?}: one gun drawn", m.kind);
        let (art, local, yaw) = pieces[0];
        assert_eq!(art, UnitArtKind::British25Pounder);
        let reference = base_module_extras(m.kind);
        assert!((local - reference[0].1).length() < 0.01, "{:?}: at the retail origin {local:?}", m.kind);
        // Back to the world: the drawn gun stands where the sim fires it from.
        let b = w.buildings.iter().find(|b| Some(b.id) == m.building_id).expect("the post's building");
        let g = guns.iter().find(|g| g.building_id == b.id).expect("the post's gun");
        let (fx, fz) = (b.yaw.sin(), b.yaw.cos());
        let (rx, rz) = (fz, -fx);
        let (wx, wz) = (b.x + local.x * rx + local.y * fx, b.z + local.x * rz + local.y * fz);
        assert!((wx - g.x).abs() < 0.01 && (wz - g.z).abs() < 0.01, "drawn at ({wx}, {wz}), fires from ({}, {})", g.x, g.z);
        assert!((yaw - (g.yaw - b.yaw)).abs() < 1e-4);
        drawn += pieces.len();
    }
    assert_eq!(drawn, guns.len(), "the drawn guns match the gun count");

    // A wrecked post draws no gun (and the sim fires none from it).
    let wrecked = posts[0].building_id.unwrap();
    w.buildings.iter_mut().find(|b| b.id == wrecked).unwrap().hp = 0.0;
    assert!(british_post_gun_pieces(&w, &posts[0]).is_empty());
    assert_eq!(british_post_gun_pieces(&w, &posts[1]).len(), 1, "the other post keeps its gun");
    // Other armies' modules carry none.
    assert!(base_module_extras(BaseModuleKind::UsfWeaponRack).is_empty());
}

// ---- BUG-239 / 248: emplacement abilities ---------------------------------------------------

/// The aim overlay of an armed mortar barrage: range ring on the pit, a 6 m circle at the
/// cursor, red past 120 m; smoke draws its 10 m grey screen.
#[test]
fn an_armed_emplacement_ability_aims_with_its_range_and_blast() {
    let mut w = brit_world();
    // With its heavy barrage, which comes with Anvil or Hammer (BUG-511).
    w.players[0].building_techs.insert(poz2_sim::BuildingTech::BritishAnvilSpec);
    let pit = emplacement(&mut w, FieldDefenseKind::MortarPit, -60.0, 0.0);
    let mut ctrl = PlayerControlState { selected_defense: Some(pit), ..Default::default() };
    assert!(emplacement_aim_preview(&w, 0, &ctrl, Some((0.0, 0.0))).is_none(), "nothing armed");
    assert!(input::arm_emplacement_ability(&w, 0, &mut ctrl, 0), "Targeted Barrage arms");
    assert_eq!(ctrl.arm_emplacement_ability, Some((pit, EmplacementAbility::MortarBarrage)));
    let p = emplacement_aim_preview(&w, 0, &ctrl, Some((20.0, 0.0))).expect("aim overlay");
    assert_eq!(p.origin, (-60.0, 0.0));
    assert_eq!(p.range_m, 120.0);
    assert_eq!(p.radius_m, 6.0);
    assert!(p.in_range && !p.smoke);
    let far = emplacement_aim_preview(&w, 0, &ctrl, Some((70.0, 0.0))).unwrap();
    assert!(!far.in_range, "130 m is past the 120 m range");
    assert!(emplacement_aim_preview(&w, 0, &ctrl, None).is_none(), "no cursor, no overlay");
    // Pressing it again disarms; smoke arms in its place.
    assert!(!input::arm_emplacement_ability(&w, 0, &mut ctrl, 0));
    assert_eq!(ctrl.arm_emplacement_ability, None);
    assert!(input::arm_emplacement_ability(&w, 0, &mut ctrl, 2));
    let smoke = emplacement_aim_preview(&w, 0, &ctrl, Some((40.0, 0.0))).unwrap();
    assert!(smoke.smoke && smoke.radius_m == 10.0 && smoke.range_m == 150.0);
    // The enemy cannot aim it.
    assert!(emplacement_aim_preview(&w, 1, &ctrl, Some((0.0, 0.0))).is_none());
}

/// A ground click with an armed barrage: in range it sends `EmplacementAbility`, out of
/// range it is refused with the HUD text; the sim then runs the recharge.
#[test]
fn emplacement_ground_clicks_send_in_range_and_refuse_beyond() {
    let mut w = brit_world();
    let pit = emplacement(&mut w, FieldDefenseKind::MortarPit, -60.0, 0.0);
    assert_eq!(
        input::emplacement_ability_click(&w, 0, pit, EmplacementAbility::MortarBarrage, 70.0, 0.0),
        Err(input::EMPLACEMENT_OUT_OF_RANGE_TEXT)
    );
    let cmd = input::emplacement_ability_click(&w, 0, pit, EmplacementAbility::MortarBarrage, 20.0, 0.0)
        .expect("in range");
    assert_eq!(
        cmd,
        SimCommand::EmplacementAbility { defense_id: pit, ability: EmplacementAbility::MortarBarrage, x: 20.0, z: 0.0 }
    );
    // The heavy barrage reaches 150 m.
    assert!(input::emplacement_ability_click(&w, 0, pit, EmplacementAbility::MortarHeavyBarrage, 70.0, 0.0).is_ok());
    w.apply_commands(0, &[cmd]);
    let (_, view) = input::emplacement_ability_view(&w, 0, Some(pit), 0).unwrap();
    assert!((view.cooldown_secs - 20.0).abs() < 0.01, "20 s recharge: {}", view.cooldown_secs);
    let block = input::emplacement_ability_block(&w, pit, &view).expect("recharging blocks it");
    assert!(block.starts_with("Recharging"), "{block}");
    // Recharging: the tile no longer arms.
    let mut ctrl = PlayerControlState { selected_defense: Some(pit), ..Default::default() };
    assert!(!input::arm_emplacement_ability(&w, 0, &mut ctrl, 0));
    // Someone else's emplacement, or a wrecked one, takes no click.
    assert!(input::emplacement_ability_click(&w, 1, pit, EmplacementAbility::MortarBarrage, 20.0, 0.0).is_err());
}

/// Piercing Shot fires at once (60 munitions); Hold Fire toggles the sim's flag; a braced
/// 17-pounder refuses its ability.
#[test]
fn piercing_shot_is_instant_and_hold_fire_toggles() {
    let mut w = brit_world();
    let gun = emplacement(&mut w, FieldDefenseKind::SeventeenPounder, -40.0, 0.0);
    let cmd = input::emplacement_instant_command(&w, 0, Some(gun), 0).expect("Piercing Shot is instant");
    assert!(matches!(cmd, SimCommand::EmplacementAbility { ability: EmplacementAbility::PiercingShot, .. }));
    let mut ctrl = PlayerControlState { selected_defense: Some(gun), ..Default::default() };
    assert!(!input::arm_emplacement_ability(&w, 0, &mut ctrl, 0), "an untargeted ability never arms the cursor");
    let mun = w.players[0].resources.munitions;
    w.apply_commands(0, &[cmd]);
    assert!((mun - w.players[0].resources.munitions - 60.0).abs() < 0.01);
    assert!(input::emplacement_instant_command(&w, 0, Some(gun), 0).is_none(), "running, then recharging");
    // Broke: refused.
    let gun2 = emplacement(&mut w, FieldDefenseKind::SeventeenPounder, -40.0, 30.0);
    w.players[0].resources.munitions = 10.0;
    assert!(input::emplacement_instant_command(&w, 0, Some(gun2), 0).is_none());

    let hold = input::emplacement_hold_fire_command(&w, 0, Some(gun)).expect("hold fire");
    assert_eq!(hold, SimCommand::ToggleEmplacementHoldFire { defense_id: gun });
    w.apply_commands(0, std::slice::from_ref(&hold));
    assert!(w.emplacement_hold_fire(gun));
    w.apply_commands(0, &[hold]);
    assert!(!w.emplacement_hold_fire(gun));
    // Sandbags and bunkers carry no hold fire.
    let bags = emplacement(&mut w, FieldDefenseKind::Sandbags, 0.0, 30.0);
    assert!(input::emplacement_hold_fire_command(&w, 0, Some(bags)).is_none());
}

// ---- BUG-228: Forward Assembly ---------------------------------------------------------------

/// A finished Forward Assembly of player 0 at `(x, z)`, laid out by a Royal Engineer.
fn forward_assembly(w: &mut SimWorld, x: f32, z: f32) -> u32 {
    w.players[0].unlocked_platoon_post = true;
    let sap = w.spawn_squad(0, SquadRole::Pioneer).unwrap();
    let n = w.field_defenses.len();
    w.apply_commands(
        0,
        &[SimCommand::BuildRetailConstruction { squad_id: sap, ebp: "brit_forward_hq_mp".into(), x, z, yaw: 0.0 }],
    );
    assert_eq!(w.field_defenses.len(), n + 1, "the Forward Assembly is laid out");
    let d = w.field_defenses.last_mut().unwrap();
    d.build_progress = 1.0;
    d.hp = d.max_hp;
    let id = d.id;
    assert!(w.is_forward_assembly(id));
    id
}

/// The two Forward Assembly upgrades are exclusive: one sends, then neither does.
#[test]
fn forward_assembly_upgrades_send_once_and_exclude_each_other() {
    let mut w = brit_world();
    let fa = forward_assembly(&mut w, -60.0, 10.0);
    assert!(w.bunker_upgrades_offered(fa).is_empty(), "no bunker upgrades on its card");
    assert!(input::forward_assembly_target(&w, 0, Some(fa)).is_some());
    w.players[0].unlocked_company_post = false;
    assert!(input::forward_assembly_command(&w, 0, Some(fa), ForwardAssemblyUpgrade::RetreatPoint).is_none());
    assert!(input::forward_assembly_command(&w, 0, Some(fa), ForwardAssemblyUpgrade::MedicStation).is_some());
    w.players[0].unlocked_company_post = true;
    let cmd = input::forward_assembly_command(&w, 0, Some(fa), ForwardAssemblyUpgrade::RetreatPoint).expect("open");
    assert_eq!(cmd, SimCommand::UpgradeForwardAssembly { defense_id: fa, upgrade: ForwardAssemblyUpgrade::RetreatPoint });
    w.apply_commands(0, &[cmd]);
    assert!(input::forward_assembly_command(&w, 0, Some(fa), ForwardAssemblyUpgrade::RetreatPoint).is_none());
    assert!(input::forward_assembly_command(&w, 0, Some(fa), ForwardAssemblyUpgrade::MedicStation).is_none());
    // Broke: a second assembly cannot pay for the retreat point.
    let fa2 = forward_assembly(&mut w, -60.0, -30.0);
    w.players[0].resources.manpower = 100.0;
    assert!(input::forward_assembly_command(&w, 0, Some(fa2), ForwardAssemblyUpgrade::RetreatPoint).is_none());
    // An unfinished assembly takes no upgrade.
    w.field_defenses.iter_mut().find(|d| d.id == fa2).unwrap().build_progress = 0.4;
    assert!(w.bunker_upgrades_offered(fa2).is_empty());
    assert!(input::forward_assembly_target(&w, 0, Some(fa2)).is_none());
    // A plain emplacement is no assembly.
    let pit = emplacement(&mut w, FieldDefenseKind::MortarPit, -60.0, 40.0);
    assert!(input::forward_assembly_target(&w, 0, Some(pit)).is_none());
}

/// F4 takes a British player to their forward bases, one after another; with none standing, and
/// for an army that has none, it does nothing.
#[test]
fn f4_selects_the_forward_bases_in_turn() {
    let mut app = App::new();
    app.insert_resource(Time::<()>::default())
        .insert_resource(ButtonInput::<KeyCode>::default())
        .insert_resource(ButtonInput::<MouseButton>::default())
        .insert_resource(crate::gui::m31_lane_c_hud_tests::sim_resource(brit_world()))
        .insert_resource(PlayerControlState::default())
        .insert_resource(KeybindConfig::default())
        .insert_resource(LobbyState::new(Vec::new(), "test.sgb", false))
        .add_message::<GameSfx>()
        .add_systems(Update, input::handle_player_rts_input);
    let press = |app: &mut App| {
        let mut keys = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
        keys.reset_all();
        keys.press(KeyCode::F4);
        app.update();
        app.world().resource::<PlayerControlState>().selected_defense
    };
    assert_eq!(press(&mut app), None);
    let mut sim = app.world_mut().resource_mut::<SimResource>();
    let first = forward_assembly(&mut sim.world, -60.0, 10.0);
    let second = forward_assembly(&mut sim.world, -60.0, -30.0);
    emplacement(&mut sim.world, FieldDefenseKind::MortarPit, -60.0, 40.0);
    app.world_mut().resource_mut::<PlayerControlState>().selected_building = Some(1);
    assert_eq!([press(&mut app), press(&mut app), press(&mut app)], [Some(first), Some(second), Some(first)]);
    assert_eq!(app.world().resource::<PlayerControlState>().selected_building, None);
    // F1 takes the card back to the Headquarters.
    let mut keys = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
    keys.reset_all();
    keys.press(KeyCode::F1);
    app.update();
    let ctrl = app.world().resource::<PlayerControlState>();
    assert_eq!(ctrl.selected_defense, None);
    let world = &app.world().resource::<SimResource>().world;
    let chosen = world.buildings.iter().find(|b| Some(b.id) == ctrl.selected_building).expect("a building");
    assert_eq!((chosen.owner, chosen.kind), (0, poz2_sim::BuildingKind::Hq));
    // One still going up is not to be had yet.
    let mut sim = app.world_mut().resource_mut::<SimResource>();
    sim.world.field_defenses.iter_mut().find(|d| d.id == second).unwrap().build_progress = 0.4;
    assert_eq!(press(&mut app), Some(first));
    assert_eq!(input::forward_bases(&app.world().resource::<SimResource>().world, 1).count(), 0, "the enemy has none");
}

// ---- BUG-245: territory ------------------------------------------------------------------

/// A mortar pit (or a retail Forward Assembly) ghosts red in enemy territory and the HUD
/// says why; at home it is green; sandbags go anywhere.
#[test]
fn emplacement_ghosts_turn_red_outside_friendly_territory() {
    let w = brit_world_split();
    let (own_x, enemy_x) = (w.playable_width * -0.125, w.playable_width * 0.125);
    let pit = PlacementMode::BuildDefense(FieldDefenseKind::MortarPit);
    assert!(input::placement_territory_block(&w, 0, pit, enemy_x, 0.0).is_some());
    assert!(input::placement_territory_block(&w, 0, pit, own_x, 0.0).is_none());
    let bags = PlacementMode::BuildDefense(FieldDefenseKind::Sandbags);
    assert!(input::placement_territory_block(&w, 0, bags, enemy_x, 0.0).is_none(), "sandbags go anywhere");
    let fa_index = input::retail_construction_index("brit_forward_hq_mp").expect("the FA is a retail construction");
    let fa = PlacementMode::BuildRetail(fa_index);
    assert_eq!(input::placement_field_kind(fa), Some(FieldDefenseKind::Bunker));
    assert!(input::placement_territory_block(&w, 0, fa, enemy_x, 0.0).is_some(), "no Forward Assembly in enemy ground");
    assert!(input::placement_territory_block(&w, 0, fa, own_x, 0.0).is_none());
    assert!(input::placement_territory_block(&w, 0, PlacementMode::Normal, enemy_x, 0.0).is_none(), "not a structure");

    let lib = UnitRenderLibrary::default();
    let mut ctrl = PlayerControlState { mode: pit, ..Default::default() };
    ctrl.hover_world = Some(Vec3::new(enemy_x, 0.0, 0.0));
    let sites = placement_ghost_sites(&w, 0, &ctrl, Faction::British, &lib);
    assert_eq!(sites.len(), 1);
    assert!(!sites[0].valid, "red in enemy territory");
    ctrl.hover_world = Some(Vec3::new(own_x, 0.0, 0.0));
    let sites = placement_ghost_sites(&w, 0, &ctrl, Faction::British, &lib);
    assert!(sites[0].valid, "green at home");

    // The HUD line: the hover flag, then the flash a refused click leaves.
    let mut hud = PlayerControlState { territory_hover: Some(poz2_sim::TerritoryBlock::NotFriendly), ..Default::default() };
    assert_eq!(crate::gui::placement_refusal_text(&hud), Some("Must be built in friendly territory"));
    hud.territory_hover = None;
    assert_eq!(crate::gui::placement_refusal_text(&hud), None);
    hud.refusal_flash = Some((input::EMPLACEMENT_OUT_OF_RANGE_TEXT, 1.0));
    assert_eq!(crate::gui::placement_refusal_text(&hud), Some(input::EMPLACEMENT_OUT_OF_RANGE_TEXT));
    hud.refusal_flash = Some((input::EMPLACEMENT_OUT_OF_RANGE_TEXT, 0.0));
    assert_eq!(crate::gui::placement_refusal_text(&hud), None, "the flash fades");
}

// ---- BUG-244: wind-ups -------------------------------------------------------------------

/// The thrower turns to face the wind-up target; the rest of the squad keeps its yaw.
#[test]
fn the_thrower_faces_the_windup_target() {
    let mut w = brit_world();
    let id = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    let sq = w.squads.get_mut(&id).unwrap();
    assert_eq!(windup_member_yaw(sq, 0, Vec2::ZERO, 0.3), 0.3, "no wind-up: unchanged");
    sq.pending_throw = Some(PendingThrow {
        target_x: 10.0,
        target_z: 0.0,
        windup_remaining: 0.6,
        payload: GrenadePayload::Blast,
        fuse_secs: 0.0,
    });
    let thrower = anim::windup_thrower_slot(sq).expect("a living thrower");
    let yaw = windup_member_yaw(sq, thrower, Vec2::ZERO, 0.3);
    assert!((yaw - std::f32::consts::FRAC_PI_2).abs() < 1e-4, "faces +x: {yaw}");
    let other = (0..sq.models as usize).find(|&s| s != thrower).expect("a second soldier");
    assert_eq!(windup_member_yaw(sq, other, Vec2::ZERO, 0.3), 0.3, "the others keep their yaw");
}

/// The wind-up clips: the shot of each clip falls on the end of the wind-up, a grenade is
/// thrown over it and follows through.
#[test]
fn windup_clips_fire_when_the_windup_ends() {
    use crate::handheld_at::AtRound;
    use anim::SoldierClipId as C;
    let snare = ThrowWindup {
        kind: ThrowWindupKind::AtSnare,
        target: (10.0, 0.0),
        remaining_secs: 1.0,
        total_secs: Some(1.655),
    };
    for (round, want, shot_u) in [
        (AtRound::Panzerfaust, C::PanzerfaustFire, anim::PANZERFAUST_SHOT_U),
        (AtRound::RifleGrenade, C::RifleGrenadeFire, anim::RIFLE_GRENADE_SHOT_U),
        (AtRound::HandGrenade, C::GrenadeThrow, anim::THROW_RELEASE_U),
    ] {
        let (clip, secs) = anim::windup_clip(&snare, None, Some(round));
        assert_eq!(clip, want);
        assert!((secs * shot_u - 1.655).abs() < 1e-3, "{round:?}: fires {} s in", secs * shot_u);
    }
    // The Panzerfaust's own clip, 3.7 s long, plays at its own pace.
    let (_, secs) = anim::windup_clip(&snare, None, Some(AtRound::Panzerfaust));
    assert!((3.3..3.9).contains(&secs), "{secs}");
    let rifle = ThrowWindup { kind: ThrowWindupKind::RifleGrenade, total_secs: None, ..snare };
    assert_eq!(anim::windup_clip(&rifle, Some(GrenadePayload::RifleGrenade), None).0, C::RifleGrenadeFire);
    let nade = ThrowWindup { kind: ThrowWindupKind::Grenade, remaining_secs: 0.6, total_secs: None, ..snare };
    let (clip, secs) = anim::windup_clip(&nade, Some(GrenadePayload::Molotov), None);
    assert_eq!(clip, C::MolotovThrow);
    assert!((secs * anim::THROW_RELEASE_U - 0.6).abs() < 1e-4, "the hand opens as the wind-up ends");
    assert_eq!(anim::windup_clip(&nade, None, None).0, C::GrenadeThrow);
}

mod slit_trench_tests {
    use super::*;
    use crate::attack_stance::tests::world;

    fn slit_trench(w: &mut SimWorld, id: u32, team: u8, build_progress: f32) {
        use poz2_sim::{BunkerUpgrade, FieldDefense, FieldDefenseKind};
        w.field_defenses.push(FieldDefense {
            id,
            owner: team,
            team,
            faction: Faction::British,
            kind: FieldDefenseKind::SlitTrench,
            x: 0.0,
            z: 0.0,
            yaw: 0.0,
            hp: 600.0,
            max_hp: 600.0,
            build_progress,
            build_time_secs: 5.0,
            fire_cd: 0.0,
            destroyed: false,
            bunker_upgrade: BunkerUpgrade::None,
            point_index: None,
            squares_built: 0,
            squares_target: 0,
            square_mines: Vec::new(),
        });
    }

    /// BUG-411: a right click on a finished friendly slit trench seats one selected
    /// infantry or machine-gun squad (`GarrisonFightingPosition`) and shows the load cursor;
    /// an unfinished or enemy trench, a vehicle or a mortar does not.
    #[test]
    fn m75b_right_click_on_a_slit_trench_seats_a_squad() {
        use crate::input::{fighting_position_at, fighting_position_click};
        let mut w = world();
        let inf = w.spawn_squad(0, SquadRole::LineInfantry).expect("a section");
        let mg = w.spawn_squad(0, SquadRole::MachineGun).expect("a Vickers");
        let mortar = w.spawn_squad(0, SquadRole::Mortar).expect("a mortar");
        for id in [inf, mg, mortar] {
            let s = w.squads.get_mut(&id).unwrap();
            (s.x, s.z) = (0.0, -10.0);
        }
        slit_trench(&mut w, 9101, 0, 0.5);
        assert!(fighting_position_click(&w, 0, &[inf], 0.0, 0.0).is_none(), "still being dug");
        w.field_defenses[0].build_progress = 1.0;
        assert!(w.is_garrisonable_position(9101));
        // Anywhere along the dug trench, not only its middle; not far off it.
        for (x, z) in [(0.0, 0.0), (3.5, 0.5), (-3.5, -0.5)] {
            let along = fighting_position_click(&w, 0, &[inf], x, z);
            assert!(along.is_some(), "a click at ({x}, {z}) on the trench");
        }
        assert!(fighting_position_click(&w, 0, &[inf], 0.0, 9.0).is_none());
        let (_, _, cmd) = fighting_position_click(&w, 0, &[mortar, inf], 0.0, 0.0).unwrap();
        assert_eq!(cmd, SimCommand::GarrisonFightingPosition { squad_id: inf, defense_id: 9101 });
        let (_, _, cmd) = fighting_position_click(&w, 0, &[mg], 0.0, 0.0).unwrap();
        assert_eq!(cmd, SimCommand::GarrisonFightingPosition { squad_id: mg, defense_id: 9101 }, "the MG too");
        assert!(fighting_position_click(&w, 0, &[mortar], 0.0, 0.0).is_none(), "no mortar");
        assert!(fighting_position_at(&w, 0, &HashSet::from([mortar]), 0.0, 0.0).is_none(), "no load cursor");
        assert!(fighting_position_at(&w, 1, &HashSet::new(), 0.0, 0.0).is_none(), "not the enemy's");
        // The sim takes the order and seats the squad; then the trench is full to others.
        w.apply_commands(0, &[cmd]);
        for _ in 0..(10 * poz2_sim::SIM_TICK_HZ) {
            w.step();
        }
        assert!(w.in_fighting_position(mg), "seated");
        assert!(fighting_position_at(&w, 0, &HashSet::from([inf]), 0.0, 0.0).is_none(), "full");
        let held = fighting_position_click(&w, 0, &[inf, mg], 0.0, 0.0).unwrap();
        assert_eq!(held.2.squad_id(), Some(mg), "the squad already in it keeps it");
    }
}
