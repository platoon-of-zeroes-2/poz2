//! Cover from the front only, none at point-blank range, and the shield of an AT gun.
use poz2_map::portable_math::PortableMath;
use crate::combat::at_guns_and_beacons_tests::finished_defense;
use crate::*;

/// An empty field: a sandbag wall along x at the origin if `wall`, and riflemen 1.2 m south
/// of it.
fn field(wall: bool) -> (SimWorld, SquadId) {
    let mut w = SimWorld::from_map_with_setup(
        gameplay_tests::test_map(false),
        ArmyStatsDb::defaults(),
        &MatchSetup {
            seed: 5,
            players: vec![(0, Faction::Soviet), (1, Faction::Wehrmacht)],
        },
    );
    w.squads.clear();
    w.map_mut().cover.objects.clear();
    w.map_mut().cover.cells.fill(0);
    if wall {
        finished_defense(&mut w, 0, FieldDefenseKind::Sandbags, 0.0, 0.0, 0.0);
    }
    let men = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    gameplay_tests::place(&mut w, men, 0.0, -1.2);
    let sq = w.squads.get_mut(&men).unwrap();
    for (i, o) in sq.slot_offsets.iter_mut().enumerate() {
        *o = ((i as f32 - 2.0) * 0.6, 0.0);
    }
    sq.cover = if wall {
        CoverLevel::Heavy
    } else {
        CoverLevel::Open
    };
    (w, men)
}

fn against(w: &SimWorld, id: SquadId, x: f32, z: f32) -> CoverLevel {
    w.effective_cover_against(&w.squads[&id], x, z).0
}

#[test]
fn a_wall_is_green_cover_against_the_front_only() {
    let (w, men) = field(true);
    assert_eq!(against(&w, men, 0.0, 25.0), CoverLevel::Heavy, "in front");
    assert_eq!(
        against(&w, men, 8.0, 25.0),
        CoverLevel::Heavy,
        "a little aside"
    );
    assert_eq!(
        against(&w, men, 0.0, -25.0),
        CoverLevel::Open,
        "behind them"
    );
    assert_eq!(
        against(&w, men, 25.0, -1.2),
        CoverLevel::Open,
        "on their flank"
    );
    assert_eq!(
        against(&w, men, -25.0, -6.0),
        CoverLevel::Open,
        "behind the flank"
    );
}

/// Men turn to whoever shoots at them; the wall does not.
#[test]
fn looking_at_the_flanker_does_not_turn_the_wall() {
    let (mut w, men) = field(true);
    for facing in [0.0, 1.5, std::f32::consts::PI, -1.5] {
        let sq = w.squads.get_mut(&men).unwrap();
        sq.facing_yaw = facing;
        sq.cover_facing = Some(facing);
        // A step off the wall's band, where no man touches it, its side still decides.
        for z in [-1.2, -3.8] {
            w.squads.get_mut(&men).unwrap().z = z;
            assert_eq!(
                against(&w, men, 0.0, -25.0),
                CoverLevel::Open,
                "{facing} {z}"
            );
            assert_eq!(
                against(&w, men, 0.0, 25.0),
                CoverLevel::Heavy,
                "{facing} {z}"
            );
        }
    }
}

/// Retail `tuning.rgd` `combat.point_blank_range` 10 m.
#[test]
fn close_range_negates_directional_cover() {
    let (w, men) = field(true);
    let point_blank = w.stats.tuning.point_blank_range_m;
    for near in [2.0, 4.9, point_blank - 1.5] {
        assert_eq!(against(&w, men, 0.0, near), CoverLevel::Open, "{near} m");
    }
    assert_eq!(
        against(&w, men, 0.0, point_blank),
        CoverLevel::Heavy
    );
}

#[test]
fn a_crater_shelters_from_every_side_but_not_at_point_blank() {
    let (mut w, men) = field(false);
    w.craters.push(ShellCrater {
        id: 1,
        x: 0.0,
        z: -1.2,
        radius: 3.0,
        heavy_cover: true,
        depth: 0.5,
    });
    for (x, z) in [(0.0, 25.0), (0.0, -25.0), (25.0, 0.0), (-25.0, 0.0)] {
        assert_eq!(against(&w, men, x, z), CoverLevel::Heavy, "({x}, {z})");
    }
    assert_eq!(against(&w, men, 0.0, 3.0), CoverLevel::Open);
}

#[test]
fn a_garrison_keeps_its_cover_at_any_range() {
    let (mut w, men) = field(false);
    let sq = w.squads.get_mut(&men).unwrap();
    sq.garrisoned_in = Some(1);
    sq.cover = CoverLevel::Heavy;
    for d in [2.0, 8.0, 30.0] {
        assert_eq!(against(&w, men, d, 0.0), CoverLevel::Heavy, "{d} m");
    }
}

/// The crew of a set-up gun is behind its shield from the front, and from nowhere else.
#[test]
fn a_gun_shield_covers_the_crew_from_the_front() {
    let (mut w, _) = field(false);
    let gun = w.spawn_squad(0, SquadRole::AtGun).unwrap();
    gameplay_tests::place(&mut w, gun, 40.0, 0.0);
    let sq = w.squads.get_mut(&gun).unwrap();
    sq.facing_yaw = 0.0;
    sq.setup_progress = 1.0;
    sq.cover = CoverLevel::Open;
    let at = |w: &SimWorld, deg: f32| {
        let r = f32::to_radians(deg);
        against(w, gun, 40.0 + 30.0 * r.psin(), 30.0 * r.pcos())
    };
    for deg in [0.0, 25.0, -48.0] {
        assert_eq!(
            at(&w, deg),
            CoverLevel::Heavy,
            "{deg} degrees off the barrel"
        );
    }
    for deg in [55.0, -90.0, 180.0] {
        assert_eq!(
            at(&w, deg),
            CoverLevel::Open,
            "{deg} degrees off the barrel"
        );
    }
    w.squads.get_mut(&gun).unwrap().setup_progress = 0.9;
    assert_eq!(at(&w, 0.0), CoverLevel::Open, "not down yet");
    assert!(!w.behind_gun_shield(&w.squads[&gun], 40.0, 30.0));
}

/// Lays `pieces` of map prop `stem` end to end along x, centred on the origin, with the cover
/// cells the map loader stamps round each.
fn lay_props(w: &mut SimWorld, stem: &str, pieces: usize) {
    const CELL_M: f32 = 2.0;
    let class = poz2_map::classify_cover_prop(stem, None).expect(stem);
    let (width, height) = (w.playable_width, w.playable_height);
    let cover = &mut w.map_mut().cover;
    (cover.width, cover.height) = ((width / CELL_M) as usize, (height / CELL_M) as usize);
    cover.cells = vec![0; cover.width * cover.height];
    for i in 0..pieces {
        let x = (i as f32 - (pieces as f32 - 1.0) * 0.5) * 2.0 * class.half_len;
        cover.objects.push(poz2_map::CoverObject {
            entity_id: 500 + i as u32,
            x,
            half_len: class.half_len,
            half_depth: class.half_depth,
            level: class.level,
            directional: class.directional,
            shoot_through: class.shoot_through,
            halo_m: class.radius_m - class.half_len.min(class.half_depth),
            ..Default::default()
        });
        for (c, cell) in cover.cells.iter_mut().enumerate() {
            let cx = ((c % cover.width) as f32 + 0.5) * CELL_M - width * 0.5;
            let cz = ((c / cover.width) as f32 + 0.5) * CELL_M - height * 0.5;
            if dist_sq(cx, cz, x, 0.0) <= class.radius_m * class.radius_m {
                *cell = (*cell).max(class.level);
            }
        }
    }
}

/// Issue #124: a long map wall sheltered men from fire out of their own back field when they
/// stood on its outer cover cells, a step off the wall itself.
#[test]
fn a_long_wall_does_not_cover_from_behind_at_any_step() {
    for stem in ["rough_m_01", "farmfence_01", "sandbag_section_02", "plain_s_01"] {
        let (mut w, men) = field(false);
        lay_props(&mut w, stem, 5);
        let mut covered = 0;
        for step in 0..15 {
            let z = -(1.0 + step as f32 * 0.25);
            for x in [0.0, 0.5, 1.0, 1.5] {
                let level = w.cover_at(x, z);
                let sq = w.squads.get_mut(&men).unwrap();
                (sq.x, sq.z) = (x, z);
                sq.cover = level;
                assert_eq!(
                    against(&w, men, x, z - 25.0),
                    CoverLevel::Open,
                    "{stem}: behind the men at ({x}, {z})"
                );
                if level != CoverLevel::Open {
                    let front = against(&w, men, x, 25.0);
                    assert_eq!(front, level, "{stem}: from the front at ({x}, {z})");
                    covered += 1;
                }
            }
        }
        assert!(covered >= 16, "{stem}: {covered} of 60 places on cover cells");
    }
}

/// Retail gives stacked barrels and bushes cover with no side.
#[test]
fn a_prop_without_a_side_covers_all_round() {
    for (stem, level) in [
        ("fuel_barrel_stack_02", CoverLevel::Heavy),
        ("bush_row_01", CoverLevel::Light),
    ] {
        let (mut w, men) = field(false);
        lay_props(&mut w, stem, 1);
        for k in 0..8 {
            let turn = k as f32 * std::f32::consts::FRAC_PI_4;
            let at = |d: f32| (d * turn.psin(), -1.2 + d * turn.pcos());
            let (far, near) = (at(25.0), at(5.0));
            assert_eq!(against(&w, men, far.0, far.1), level, "{stem} from {k}");
            assert_eq!(against(&w, men, near.0, near.1), CoverLevel::Open, "{stem} from {k}");
        }
    }
}

#[test]
fn a_tank_trap_covers_only_across_itself() {
    let (mut w, men) = field(false);
    finished_defense(&mut w, 0, FieldDefenseKind::TankTrap, 0.0, 0.0, 0.0);
    let sq = w.squads.get_mut(&men).unwrap();
    for (i, o) in sq.slot_offsets.iter_mut().enumerate() {
        *o = ((i as f32 - 2.0) * 0.4, 0.0);
    }
    assert_eq!(against(&w, men, 0.0, 25.0), CoverLevel::Heavy, "the trap between them");
    assert_eq!(against(&w, men, 0.0, -25.0), CoverLevel::Open, "from their own side");
    assert_eq!(against(&w, men, 25.0, -2.0), CoverLevel::Open, "past its end");
}

/// The shot line has to meet the wall. One that passes a step off its end does not.
#[test]
fn the_shot_must_cross_the_wall_itself() {
    let (mut w, men) = field(false);
    w.map_mut().cover.objects.push(poz2_map::CoverObject {
        half_len: 3.0,
        half_depth: 0.4,
        level: 2,
        ..Default::default()
    });
    let sq = w.squads.get_mut(&men).unwrap();
    sq.slot_offsets.iter_mut().for_each(|o| *o = (2.0, 0.0));
    // The men stand at (2, -1.2), and the wall ends at x = 3.
    assert_eq!(against(&w, men, 2.0, 25.0), CoverLevel::Heavy, "across it");
    assert_eq!(against(&w, men, 25.0, 13.0), CoverLevel::Open, "round its end");
}

/// Retail `behaviour.point_blank` is a flag of the weapon: small arms have it, and hardly any
/// cannon does. Its shell meets the wall or the crater's rim at any range.
#[test]
fn a_cannon_at_point_blank_still_meets_the_wall() {
    let (w, men) = field(true);
    let (mut pit, dug) = field(false);
    pit.craters.push(ShellCrater {
        id: 1,
        x: 0.0,
        z: -1.2,
        radius: 3.0,
        heavy_cover: true,
        depth: 0.5,
    });
    for (w, men, what) in [(&w, men, "a wall"), (&pit, dug, "a crater")] {
        let near = |point_blank| w.cover_against_shot(&w.squads[&men], 0.0, 8.0, point_blank).0;
        assert_eq!(near(false), CoverLevel::Heavy, "{what} against a cannon");
        assert_eq!(near(true), CoverLevel::Open, "{what} against a rifle");
    }
}

/// The flag reaches the damage: the same gun kills men behind a wall sooner with it.
#[test]
fn the_shooters_own_weapon_decides_at_point_blank() {
    let matchup = |point_blank: bool| {
        let (mut w, men) = field(true);
        let gun = w.spawn_squad(1, SquadRole::LineInfantry).unwrap();
        gameplay_tests::place(&mut w, gun, 0.0, 8.0);
        w.squads.get_mut(&gun).unwrap().weapon.point_blank = point_blank;
        w.matchup(gun, men).expect("two enemies").cover
    };
    assert_eq!(matchup(true), CoverLevel::Open);
    assert_eq!(matchup(false), CoverLevel::Heavy);
}

#[test]
fn negative_ground_still_hurts_at_point_blank() {
    let (mut w, men) = field(false);
    w.squads.get_mut(&men).unwrap().negative_cover = true;
    for point_blank in [true, false] {
        let shot = w.cover_against_shot(&w.squads[&men], 0.0, 5.0, point_blank);
        assert_eq!(shot, (CoverLevel::Open, true), "{point_blank}");
    }
}

/// Retail `is_shoot_through`: a bush on the way is light cover for men in the open far behind
/// it, from both sides, but not for a shot that passes it by or comes from point-blank range.
#[test]
fn a_bush_between_them_is_light_cover_in_the_open() {
    let (mut w, men) = field(false);
    lay_props(&mut w, "bush_row_01", 1);
    gameplay_tests::place(&mut w, men, 0.0, -20.0);
    assert_eq!(against(&w, men, 0.0, 10.0), CoverLevel::Light, "through the bush");
    assert_eq!(against(&w, men, 10.0, 10.0), CoverLevel::Open, "past its end");
    assert_eq!(against(&w, men, 0.0, -45.0), CoverLevel::Open, "from the other side");
    gameplay_tests::place(&mut w, men, 0.0, -5.0);
    assert_eq!(against(&w, men, 0.0, 4.0), CoverLevel::Open, "point blank");
    // Red ground under the men no longer counts: yellow cover goes before it.
    gameplay_tests::place(&mut w, men, 0.0, -20.0);
    w.squads.get_mut(&men).unwrap().negative_cover = true;
    let shot = w.effective_cover_against(&w.squads[&men], 0.0, 10.0);
    assert_eq!(shot, (CoverLevel::Light, false));
}

#[test]
fn a_solid_fence_far_from_the_men_is_no_cover() {
    let (mut w, men) = field(false);
    lay_props(&mut w, "rough_m_01", 3);
    gameplay_tests::place(&mut w, men, 0.0, -20.0);
    assert_eq!(against(&w, men, 0.0, 10.0), CoverLevel::Open);
}

/// A shooter 25 m from the men, `deg` degrees off the straight line across their wall.
fn aside(men: (f32, f32), deg: f32) -> (f32, f32) {
    let turn = f32::to_radians(deg);
    (men.0 + 25.0 * turn.psin(), men.1 + 25.0 * turn.pcos())
}

/// A fence of short pieces is one fence: a slanting shot that meets the piece next to the one a
/// man stands behind meets his cover all the same.
#[test]
fn the_pieces_of_a_wall_shelter_as_one() {
    for stem in ["fence_01", "fence_long", "farmfence_01", "rough_m_01"] {
        let (mut w, men) = field(false);
        lay_props(&mut w, stem, 40);
        let depth = w.map().cover.objects[0].half_depth;
        for back in [0.62, 1.2, 1.5] {
            let at = (0.3, -(depth + back));
            let level = w.cover_at(at.0, at.1);
            let sq = w.squads.get_mut(&men).unwrap();
            (sq.x, sq.z) = at;
            assert_ne!(level, CoverLevel::Open, "{stem}: {back} m behind it");
            for deg in [0.0, 45.0, 60.0, -60.0, 70.0, -70.0] {
                let (x, z) = aside(at, deg);
                assert_eq!(against(&w, men, x, z), level, "{stem}: {back} m back, {deg} degrees");
            }
            for deg in [90.0, 100.0, 135.0, 180.0, -100.0, -90.0] {
                let (x, z) = aside(at, deg);
                assert_eq!(
                    against(&w, men, x, z),
                    CoverLevel::Open,
                    "{stem}: {back} m back, {deg} degrees"
                );
            }
        }
    }
}

/// Only what stands in one line with a man's own piece counts: not the fence behind a gap, not
/// one that runs off at a corner, and not the far side of the yard he stands in.
#[test]
fn a_gap_a_corner_or_the_far_side_of_a_yard_is_no_part_of_his_wall() {
    // Pieces 1.6 m long, `(x, z, whether it runs along x)`.
    let fences = |pieces: &[(f32, f32, bool)]| {
        let (mut w, men) = field(false);
        w.map_mut().cover.objects = pieces
            .iter()
            .enumerate()
            .map(|(i, &(x, z, along_x))| {
                let (t, n) = if along_x { ((1.0, 0.0), (0.0, 1.0)) } else { ((0.0, 1.0), (1.0, 0.0)) };
                poz2_map::CoverObject {
                    entity_id: 500 + i as u32,
                    x,
                    z,
                    tangent_x: t.0,
                    tangent_z: t.1,
                    normal_x: n.0,
                    normal_z: n.1,
                    half_len: 0.8,
                    half_depth: 0.1,
                    level: 1,
                    ..Default::default()
                }
            })
            .collect();
        (w, men)
    };
    // The men stand at (0, -1.2), and the shots cross the line of their piece near x = 3.3.
    let (x, z) = aside((0.0, -1.2), 70.0);
    let row = |xs: &[f32]| xs.iter().map(|&x| (x, 0.0, true)).collect::<Vec<_>>();
    for (what, pieces, level) in [
        ("a whole fence", row(&[0.0, 1.6, 3.2]), CoverLevel::Light),
        ("one with a piece blown out", row(&[0.0, 3.2, 4.8]), CoverLevel::Open),
        ("the next fence past a gate", row(&[0.0, 4.0, 5.6]), CoverLevel::Open),
        ("one that turns a corner", vec![(0.0, 0.0, true), (1.6, 0.0, true), (2.4, -0.8, false)], CoverLevel::Open),
    ] {
        let (mut w, men) = fences(&pieces);
        let sq = w.squads.get_mut(&men).unwrap();
        sq.slot_offsets.iter_mut().for_each(|o| *o = (0.0, 0.0));
        assert_eq!(against(&w, men, x, z), level, "{what}");
    }
    // A yard 4.8 m square: whoever fires in over the far fence fires at their backs.
    let mut yard = row(&[-1.6, 0.0, 1.6]);
    yard.extend([-1.6, 0.0, 1.6].map(|x| (x, -4.8, true)));
    yard.extend([-4.0, -2.4, -0.8].map(|z| (-2.4, z, false)));
    yard.extend([-4.0, -2.4, -0.8].map(|z| (2.4, z, false)));
    let (w, men) = fences(&yard);
    assert_eq!(against(&w, men, 0.0, 25.0), CoverLevel::Light, "in front");
    assert_eq!(against(&w, men, 0.0, -25.0), CoverLevel::Open, "behind");
    assert_eq!(against(&w, men, 3.0, -25.0), CoverLevel::Open, "behind, a little aside");
    assert_eq!(against(&w, men, 25.0, -2.0), CoverLevel::Open, "on the flank");
}

/// A man sits up to 0.15 m past the end of a line of cover, and the preview calls that covered.
#[test]
fn a_man_at_the_very_end_of_a_short_prop_is_behind_it() {
    let (mut w, men) = field(false);
    w.map_mut().cover.objects.push(poz2_map::CoverObject {
        half_len: 0.8,
        half_depth: 0.2,
        level: 2,
        ..Default::default()
    });
    let sq = w.squads.get_mut(&men).unwrap();
    sq.slot_offsets.iter_mut().for_each(|o| *o = (0.95, 0.4));
    assert_eq!(against(&w, men, 0.95, 25.0), CoverLevel::Heavy, "straight ahead");
    assert_eq!(against(&w, men, 0.95, -25.0), CoverLevel::Open, "behind him");
    let sq = w.squads.get_mut(&men).unwrap();
    sq.slot_offsets.iter_mut().for_each(|o| *o = (1.2, 0.4));
    assert_eq!(against(&w, men, 1.2, 25.0), CoverLevel::Open, "beside it");
}

/// Retail `tp_defcover` has cover level 0: a lamp post in the line of fire, or a snow edge
/// underfoot, is the open. Both were heavy cover.
#[test]
fn a_lamp_post_and_a_snow_edge_shelter_nobody() {
    for stem in ["lamp_simple_01", "snow_clumpy_edge_01", "castle_pillar", "concrete_bunker_01"] {
        let (mut w, men) = field(false);
        lay_props(&mut w, stem, 1);
        gameplay_tests::place(&mut w, men, 0.0, -20.0);
        assert_eq!(against(&w, men, 0.0, 10.0), CoverLevel::Open, "{stem} between them");
        gameplay_tests::place(&mut w, men, 0.0, -1.2);
        assert_eq!(against(&w, men, 0.0, 25.0), CoverLevel::Open, "{stem} in front of them");
    }
}

/// In play: an MG firing past a lamp post pins men as fast as over bare ground.
#[test]
fn a_lamp_post_slows_no_suppression() {
    let pinned = |prop: Option<&str>| {
        let (mut w, men) = field(false);
        if let Some(stem) = prop {
            lay_props(&mut w, stem, 1);
        }
        gameplay_tests::place(&mut w, men, 0.0, -20.0);
        let mg = w.spawn_squad(1, SquadRole::MachineGun).unwrap();
        gameplay_tests::place(&mut w, mg, 0.0, 10.0);
        let gun = w.squads.get_mut(&mg).unwrap();
        gun.facing_yaw = std::f32::consts::PI;
        gun.setup_progress = 1.0;
        let mut most = 0.0f32;
        for _ in 0..(4 * SIM_TICK_HZ) {
            w.step();
            most = most.max(w.squads.get(&men).map_or(0.0, |s| s.suppression));
        }
        most
    };
    let open = pinned(None);
    assert!(open > 0.0, "the gun fires at them");
    assert_eq!(pinned(Some("lamp_simple_01")), open);
    assert!(pinned(Some("bush_row_01")) < open, "a bush does help");
}

/// Each gun covers its crew as its own file says: a shield to the front, all round, or not at
/// all.
#[test]
fn guns_cover_their_crews_by_their_own_files() {
    let front = [CoverLevel::Heavy, CoverLevel::Open, CoverLevel::Open];
    let round = [CoverLevel::Heavy; 3];
    let none = [CoverLevel::Open; 3];
    for (stem, want) in [
        ("m1_57mm_at_gun_squad_mp", front),
        ("brit_6_pounder_at_gun_squad_mp", front),
        ("m1942_zis-3_76mm_at_gun_squad_mp", front),
        ("le_ig_18_inf_support_gun_squad_mp", front),
        ("howitzer_105mm_le_fh18_artillery_mp", round),
        ("m1937_152mm_ml_20_artillery_mp", round),
        ("raketenwerfer43_88mm_puppchen_antitank_gun_squad_mp", none),
        ("m1_75mm_pack_howitzer_squad_mp", none),
        ("mg42_heavy_machine_gun_squad_mp", none),
    ] {
        let (mut w, _) = field(false);
        let gun = w.spawn_squad(0, SquadRole::AtGun).unwrap();
        gameplay_tests::place(&mut w, gun, 40.0, 0.0);
        assert!(w.stats.squad_kits.contains_key(stem), "{stem}");
        let sq = w.squads.get_mut(&gun).unwrap();
        sq.retail_squad = stem.to_string();
        sq.facing_yaw = 0.0;
        sq.setup_progress = 1.0;
        sq.cover = CoverLevel::Open;
        let got = [(40.0, 25.0), (65.0, 0.0), (40.0, -25.0)].map(|(x, z)| against(&w, gun, x, z));
        assert_eq!(got, want, "{stem} from front, flank and rear");
    }
}
