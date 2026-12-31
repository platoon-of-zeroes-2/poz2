//! A man who is killed falls where he stood.
//!
//! His body used to be laid where the *last* man on the squad's list had stood, facing as the
//! squad did give or take a third of a right angle, a head taller, and upright whatever he had
//! been doing: one soldier vanished and a stranger rose a few metres off and fell over. Now
//! the dead are known by name ([`crate::walk_motion::Footsteps`]) and each starts to fall in the
//! spot, the facing and the pose he was last drawn in. He falls the way the blow pushed him,
//! and comes to rest on the slope he fell on.

use std::collections::HashMap;

use bevy::prelude::*;
use poz2_sim::{SimWorld, Squad, SquadId};

use crate::{
    BattlefieldCorpse, SharedAssets, UnitArtKind, air_drops::Jump, anim::SoldierClipId, ground_sheets::LiesOnGround,
    soldier_pose::BodyEase,
    walk_motion::{feet, same_men}, wrap_pi,
};

/// Blood on the ground: what its texture is multiplied by, how much it hides of what is under it
/// and how rough it is.
///
/// Retail's splatter is a dull brown (sRGB 59, 32, 18) that its own shader colours. Multiplied by
/// a dark red it was all but black on snow, so the tint makes up for it: red well over one. At
/// six times it shone on mud and snow alike; at three or so it is wet and red and lies on the ground
/// (v0.98: four, before the grade opened the shade; and a little less of the snow shows through).
#[derive(Debug, Clone, Copy)]
pub(crate) struct Blood {
    pub tint: LinearRgba,
    pub roughness: f32,
}

/// Under a man who was shot.
pub(crate) const BLOOD: Blood = Blood { tint: LinearRgba::new(3.1, 0.15, 0.36, 0.985), roughness: 0.42 };

/// Under a man an explosion killed: thinner, darker and soaked in.
pub(crate) const BLAST_BLOOD: Blood = Blood { tint: LinearRgba::new(2.5, 0.17, 0.40, 0.965), roughness: 0.78 };

/// #46: the same blood gone brown: dried into the ground, darker and dull.
const DRIED_BLOOD: Blood = Blood { tint: LinearRgba::new(1.2, 0.68, 1.04, 0.92), roughness: 0.92 };
const DRIED_BLAST_BLOOD: Blood = Blood { tint: LinearRgba::new(0.96, 0.62, 0.96, 0.86), roughness: 0.95 };

/// Blood dries from crimson to a brownish maroon in this time and fades out after it. On purpose
/// longer than retail leaves it (`casualty_ext/splat_seconds_after_death_or_rescue`): it stays
/// when the body has gone, and tells where men died.
const BLOOD_DRY_SECS: f32 = 105.0;
const BLOOD_FADE_SECS: f32 = 12.0;
pub(crate) const BLOOD_LIFE_SECS: f32 = BLOOD_DRY_SECS + BLOOD_FADE_SECS;
const DRY_STEPS: usize = 12;
const FADE_STEPS: usize = 6;
/// The materials of one kind of blood, by its age: every pool of an age wears the same one.
pub(crate) const BLOOD_STEPS: usize = DRY_STEPS + FADE_STEPS;

/// Which of the [`BLOOD_STEPS`] blood this many seconds old wears.
pub(crate) fn blood_step(age: f32) -> usize {
    let at = if age < BLOOD_DRY_SECS {
        (age.max(0.0) / BLOOD_DRY_SECS * DRY_STEPS as f32) as usize
    } else {
        DRY_STEPS + ((age - BLOOD_DRY_SECS) / BLOOD_FADE_SECS * FADE_STEPS as f32) as usize
    };
    at.min(BLOOD_STEPS - 1)
}

/// The blood of a man who was shot, or of one a `blast` killed, at one of its steps.
pub(crate) fn aged_blood(blast: bool, step: usize) -> Blood {
    let (fresh, dried) = if blast { (BLAST_BLOOD, DRIED_BLAST_BLOOD) } else { (BLOOD, DRIED_BLOOD) };
    let dry = (step as f32 / (DRY_STEPS - 1) as f32).min(1.0);
    let left = 1.0 - (step + 1).saturating_sub(DRY_STEPS) as f32 / (FADE_STEPS + 1) as f32;
    let mut tint = fresh.tint.mix(&dried.tint, dry);
    tint.alpha *= left;
    Blood { tint, roughness: fresh.roughness.lerp(dried.roughness, dry) }
}

/// Every step of one kind of blood.
pub(crate) fn blood_materials(
    blast: bool,
    splatter: &Handle<Image>,
    materials: &mut Assets<StandardMaterial>,
) -> [Handle<StandardMaterial>; BLOOD_STEPS] {
    std::array::from_fn(|step| materials.add(blood_material(aged_blood(blast, step), splatter.clone())))
}

/// Where blood comes among the sheets on the ground ([`LiesOnGround`]), in metres of depth bias.
/// Those lie about the middle of the map and blood where a man died, so it takes more than half a
/// map to have it after every road, stamp and border, however far off he fell. The fog sheet
/// comes after all of them and darkens blood with the ground. Blood used to be sorted by where it
/// lay: nearer to the camera than the middle of the map it was painted over the fog, bright red.
pub(crate) const BLOOD_DEPTH_BIAS: f32 = 1024.0;
/// The burnt ground under a man an explosion killed comes just before his blood.
const SCORCH_DEPTH_BIAS: f32 = BLOOD_DEPTH_BIAS - 8.0;

/// What an explosion burns on the ground under those it kills: `burn`, laid under their blood.
/// Spawn it with [`LiesOnGround`].
pub(crate) fn scorch_under_blood(burn: StandardMaterial) -> StandardMaterial {
    StandardMaterial { depth_bias: SCORCH_DEPTH_BIAS, ..burn }
}

/// A pool or a spatter of blood under a dead man, a child of his [`BattlefieldCorpse`].
#[derive(Component)]
#[require(LiesOnGround)]
pub(crate) struct BloodPool {
    pub blast: bool,
    pub step: usize,
}

/// The blood on the ground dries: a pool takes the next shared material when its time comes.
pub(crate) fn dry_blood(
    shared: Res<SharedAssets>,
    dead: Query<(&BattlefieldCorpse, &Children)>,
    mut pools: Query<(&mut BloodPool, &mut MeshMaterial3d<StandardMaterial>)>,
) {
    for (corpse, children) in &dead {
        let step = blood_step(corpse.age_secs);
        for &child in children {
            let Ok((mut pool, mut worn)) = pools.get_mut(child) else { continue };
            if pool.step != step {
                pool.step = step;
                let kind = if pool.blast { &shared.mat_blood_dark } else { &shared.mat_blood };
                worn.0 = kind[step].clone();
            }
        }
    }
}

pub(crate) fn blood_material(blood: Blood, splatter: Handle<Image>) -> StandardMaterial {
    StandardMaterial {
        base_color: blood.tint.into(),
        base_color_texture: Some(splatter),
        alpha_mode: AlphaMode::Blend,
        perceptual_roughness: blood.roughness,
        depth_bias: BLOOD_DEPTH_BIAS,
        ..default()
    }
}

/// A soldier gone from his squad since the last frame, as he was drawn in it.
#[derive(Debug, Clone)]
pub(crate) struct FallenMan {
    /// His place on the squad's list when he was last drawn.
    pub slot: usize,
    pub feet: Vec3,
    /// Which way he faced, and his lean.
    pub stance: Quat,
    /// His body, when a skeleton drove it.
    pub kind: Option<UnitArtKind>,
    /// He lay on the ground.
    pub lying: bool,
    /// Every joint of his skeleton, in the skeleton's order, and the way they were going.
    pub pose: Vec<Transform>,
    pub ease: BodyEase,
    /// The rest of his jump: he was shot on his lines, or lands where nobody can.
    pub jump: Option<Jump>,
}

impl FallenMan {
    /// Where he stood and the way he faced, on the map.
    pub fn spot(&self) -> (f32, f32, f32) {
        let ahead = self.stance * Vec3::Z;
        (self.feet.x, self.feet.z, ahead.x.atan2(ahead.z))
    }
}

/// Everybody who left his squad since the last frame, for `sync_corpses_and_gore`.
#[derive(Resource, Default)]
pub(crate) struct Fallen(HashMap<SquadId, Vec<FallenMan>>);

impl Fallen {
    pub fn clear(&mut self) {
        self.0.clear();
    }

    pub fn add(&mut self, squad: SquadId, man: FallenMan) {
        self.0.entry(squad).or_default().push(man);
    }

    /// The `killed` among those who left `squad`. `walked` more went over to another squad
    /// alive: the simulation sends the last men on the list.
    pub fn take(&mut self, squad: SquadId, killed: usize, walked: usize) -> Vec<FallenMan> {
        let mut men = self.0.remove(&squad).unwrap_or_default();
        men.sort_by_key(|m| m.slot);
        men.truncate(men.len().saturating_sub(walked).min(killed));
        men
    }
}

/// Where every soldier of `sq` stands, from the middle of the squad, in the order of its list.
pub(crate) fn places(sq: &Squad) -> Vec<Vec2> {
    (0..sq.models as usize).map(|slot| feet(sq, slot) - Vec2::new(sq.x, sq.z)).collect()
}

/// M86: which places on a squad's list the `killed` who were not on the screen ([`Fallen`]) had:
/// it stood at `was` a frame ago and stands at `now` (nowhere, when it is gone). The simulation
/// takes a dead man off the list wherever he is on it and the rest move up, so he is the one
/// whose place nobody has now, not the last on the list. `walked` more left alive, from the end
/// of the list, and the men at `seen` are laid already.
pub(crate) fn places_of_the_unseen(was: &[Vec2], now: &[Vec2], killed: usize, walked: usize, seen: &[usize]) -> Vec<usize> {
    let alive = same_men(was, now);
    let mut gone: Vec<usize> = (0..was.len()).filter(|&slot| !alive.contains(&Some(slot))).collect();
    gone.truncate(gone.len().saturating_sub(walked).min(killed + seen.len()));
    gone.retain(|slot| !seen.contains(slot));
    gone.truncate(killed);
    gone
}

/// How near (m) a shot has to end to a man to be the one that killed him.
const BLOW_REACH_M: f32 = 1.6;

/// Which way the blow that killed the man at `at` pushed him: along the shot, or away from the
/// blast. `None` when nothing the simulation tells about came near him.
pub(crate) fn blow(world: &SimWorld, at: Vec2) -> Option<Vec2> {
    let shot = world
        .last_shots
        .iter()
        .filter(|s| !s.is_cannon)
        .map(|s| (Vec2::from(s.to).distance(at), Vec2::from(s.to) - Vec2::from(s.from)))
        .filter(|(d, _)| *d < BLOW_REACH_M)
        .min_by(|a, b| a.0.total_cmp(&b.0));
    if let Some((_, push)) = shot {
        return push.try_normalize();
    }
    world
        .explosions
        .iter()
        .map(|e| (Vec2::new(e.x, e.z), e.radius))
        .filter(|(c, r)| c.distance(at) < r + 2.0)
        .min_by(|a, b| a.0.distance(at).total_cmp(&b.0.distance(at)))
        .and_then(|(c, _)| (at - c).try_normalize())
}

/// The fall of a man facing `yaw` pushed towards `push`, by retail's own table
/// (`death/directional/death_stopped_normal_*`: forward at 0 and 45 degrees, to his right at
/// 90 and 135, back at 180 and 225, to his left at 270 and 315). `variant` picks where nobody
/// knows what hit him, and between the two forward falls.
pub(crate) fn fall_for(yaw: f32, push: Option<Vec2>, variant: usize) -> SoldierClipId {
    let forward = if variant.is_multiple_of(2) { SoldierClipId::DeathForward1 } else { SoldierClipId::DeathForward2 };
    let Some(push) = push else {
        return if variant % 3 == 2 { SoldierClipId::DeathBack1 } else { forward };
    };
    // Degrees round from the way he faces towards his right hand, which is at +x when he
    // faces +z (retail's own axes; the clips are checked against this in the tests below).
    let turn = wrap_pi(push.x.atan2(push.y) - yaw).to_degrees().rem_euclid(360.0);
    match ((turn + 22.5).rem_euclid(360.0) / 90.0) as usize {
        0 => forward,
        1 => SoldierClipId::DeathRight1,
        2 => SoldierClipId::DeathBack1,
        _ => SoldierClipId::DeathLeft1,
    }
}

/// Steepest ground a body is laid along; on anything steeper it lies as on this.
const LIE_ALONG_UP_TO: f32 = 35.0;

/// The turn that lays something flat on level ground flat on the ground at `(x, z)`.
pub(crate) fn along_the_ground(ground: impl Fn(f32, f32) -> f32, x: f32, z: f32) -> Quat {
    const REACH_M: f32 = 0.7;
    let rise = |dx: f32, dz: f32| (ground(x + dx, z + dz) - ground(x - dx, z - dz)) / (2.0 * REACH_M);
    let slope = Vec2::new(rise(REACH_M, 0.0), rise(0.0, REACH_M)).clamp_length_max(LIE_ALONG_UP_TO.to_radians().tan());
    if !slope.is_finite() {
        return Quat::IDENTITY;
    }
    Quat::from_rotation_arc(Vec3::Y, Vec3::new(-slope.x, 1.0, -slope.y).normalize())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn man(slot: usize) -> FallenMan {
        FallenMan {
            slot,
            feet: Vec3::new(slot as f32, 0.5, 2.0),
            stance: Quat::from_rotation_y(1.0),
            kind: None,
            lying: false,
            pose: Vec::new(),
            ease: BodyEase::default(),
            jump: None,
        }
    }

    /// How the two bloods look on sunlit snow and on snow in the shade, under the battlefield's
    /// own tone curve and winter grade: the mean of the middle of the pool.
    fn blood_on_snow() -> Option<[[[i32; 3]; 2]; 2]> {
        const PX: u32 = 128;
        let vfs = crate::building_texture_audit::modded_vfs()?;
        let mut stage = crate::test_pictures::Stage::new(PX, PX, |_| {})?;
        let world = stage.app.world_mut();
        let splatter = {
            let mut images = world.resource_mut::<Assets<Image>>();
            crate::load_vfs_rgt_handle(&vfs, "data/art/fx/textures/blood/blood_big_splatter.rgt", &mut images)?
        };
        let camera = stage.look(Transform::from_xyz(0.0, 0.0, 5.0), 1.0, 1.0);
        let world = stage.app.world_mut();
        world.entity_mut(camera).insert(bevy::camera::Hdr);
        let grade = crate::sky_ibl::SkyIblConfig { snow_depth: 0.4, ..crate::sky_ibl::SkyIblConfig::langres_default() }.color_grading();
        world.entity_mut(camera).insert((crate::sky_ibl::TONE_CURVE, grade));
        let card = world.resource_mut::<Assets<Mesh>>().add(Rectangle::new(1.0, 1.0));
        let mut shoot = |blood: Blood, light: f32| {
            let world = stage.app.world_mut();
            let mut mats = world.resource_mut::<Assets<StandardMaterial>>();
            // Lit by hand: what falls on the snow falls on the blood.
            let snow = mats.add(StandardMaterial {
                base_color: LinearRgba::rgb(0.75 * light, 0.77 * light, 0.80 * light).into(),
                unlit: true,
                ..default()
            });
            let t = blood.tint;
            let lit = Blood { tint: LinearRgba::new(t.red * light, t.green * light, t.blue * light, t.alpha), ..blood };
            let red = mats.add(StandardMaterial { unlit: true, ..blood_material(lit, splatter.clone()) });
            let cards = [(snow, 0.0), (red, 0.1)].map(|(mat, z)| {
                world.spawn((Mesh3d(card.clone()), MeshMaterial3d(mat), Transform::from_xyz(0.0, 0.0, z))).id()
            });
            let picture = stage.shoot();
            for card in cards {
                stage.app.world_mut().despawn(card);
            }
            let mut seen: Vec<[i32; 3]> = (0..PX * PX).map(|i| picture.at(i % PX, i / PX)).collect();
            seen.sort_by_key(|p| p[1]);
            let pool = &seen[..seen.len() / 20];
            [0, 1, 2].map(|i| pool.iter().map(|p| p[i]).sum::<i32>() / pool.len() as i32)
        };
        Some([BLOOD, BLAST_BLOOD].map(|blood| [0.93, 0.25].map(|light| shoot(blood, light))))
    }

    #[test]
    fn blood_on_snow_is_deep_crimson_and_neither_black_nor_bright() {
        let Some(seen) = blood_on_snow() else {
            eprintln!("skipping: no install or no graphics card");
            return;
        };
        println!("shot [sun, shade], blast [sun, shade]: {seen:?}");
        let [[shot, shot_shade], [blast, blast_shade]] = seen;
        assert!((75..=105).contains(&shot[0]), "deep, not bright: {shot:?}");
        for (name, [r, g, b], times) in
            [("shot", shot, 2.5), ("in the shade", shot_shade, 2.5), ("blast", blast, 1.6), ("blast in the shade", blast_shade, 1.6)]
        {
            assert!(r >= 26 && r as f32 > times * g.max(b) as f32, "{name}: red and not black: {r} {g} {b}");
        }
        assert!(blast[0] <= shot[0], "an explosion's is no brighter: {blast:?}, {shot:?}");
    }

    /// Blood in the fog of war is as dark as the ground it lies on, nearer to the camera than the
    /// middle of the map and beyond it, on a road and on the burnt ground of a blast.
    #[test]
    fn blood_goes_dark_under_the_fog_wherever_it_lies() {
        const PX: u32 = 192;
        const VIEW_M: f32 = 48.0;
        let Some(mut stage) = crate::test_pictures::Stage::new(PX, PX, |app| {
            app.add_plugins(crate::ground_sheets::GroundSheetsPlugin);
        }) else {
            return;
        };
        let camera = stage.look(Transform::from_xyz(0.0, 60.0, 60.0).looking_at(Vec3::ZERO, Vec3::Y), VIEW_M, VIEW_M);
        let world = stage.app.world_mut();
        let sheet = world.resource_mut::<Assets<Mesh>>().add(Plane3d::default().mesh().size(90.0, 90.0));
        let disc = world.resource_mut::<Assets<Mesh>>().add(Plane3d::default().mesh().size(2.4, 2.4));
        let white = world.resource_mut::<Assets<Image>>().add(Image::default());
        let mut mats = world.resource_mut::<Assets<StandardMaterial>>();
        let flat = |color: Color, depth_bias: f32| StandardMaterial {
            base_color: color,
            unlit: true,
            alpha_mode: AlphaMode::Blend,
            depth_bias,
            ..default()
        };
        let road = mats.add(flat(Color::srgb(0.3, 0.6, 0.3), crate::terrain::ROAD_RIBBON_DEPTH_BIAS));
        let fog = mats.add(flat(Color::srgba_u8(3, 6, 11, 224), 8.0));
        let burnt = mats.add(scorch_under_blood(flat(Color::srgb(0.02, 0.02, 0.02), 0.0)));
        // Red alone, as bright as a screen shows it.
        let blood = Blood { tint: LinearRgba::new(1.0, 0.0, 0.0, 1.0), ..BLOOD };
        let blood = mats.add(StandardMaterial { unlit: true, ..blood_material(blood, white) });
        world.spawn((Mesh3d(sheet.clone()), MeshMaterial3d(road), Transform::default(), LiesOnGround));
        let spots = [(0.0, 16.0), (-10.0, 4.0), (10.0, -4.0), (0.0, -16.0)];
        for (x, z) in spots {
            let at = |y: f32, size: f32| Transform::from_xyz(x, y, z).with_scale(Vec3::new(size, 1.0, size));
            world.spawn((Mesh3d(disc.clone()), MeshMaterial3d(burnt.clone()), at(0.03, 2.1), LiesOnGround));
            let pool = BloodPool { blast: true, step: 0 };
            world.spawn((Mesh3d(disc.clone()), MeshMaterial3d(blood.clone()), at(0.05, 1.2), pool));
        }
        let pixel = |stage: &mut crate::test_pictures::Stage, (x, z): (f32, f32)| {
            let world = stage.app.world();
            let up = world.get::<Transform>(camera).unwrap().rotation * Vec3::Y;
            let (right, up) = (x, Vec3::new(x, 0.05, z).dot(up));
            [right, -up].map(|m| ((m / VIEW_M + 0.5) * PX as f32) as u32)
        };
        let look = |stage: &mut crate::test_pictures::Stage| {
            let at = spots.map(|spot| pixel(stage, spot));
            let picture = stage.shoot();
            at.map(|[x, y]| picture.at(x, y))
        };
        let clear = look(&mut stage);
        assert!(clear.iter().all(|p| p[0] > 240 && p[1] < 12), "on top of the road and the burn: {clear:?}");
        stage.app.world_mut().spawn((Mesh3d(sheet), MeshMaterial3d(fog), Transform::from_xyz(0.0, 0.48, 0.0)));
        let dark = look(&mut stage);
        assert!(dark.iter().all(|p| p[0] < 110 && p[0] > 2 * p[1]), "dark, and still red: {dark:?}");
        assert!(dark.iter().all(|p| p[0].abs_diff(dark[0][0]) <= 2), "the same everywhere: {dark:?}");
    }

    /// #46: crimson goes brown first and only then fades, and never turns back.
    #[test]
    fn blood_dries_from_crimson_to_maroon_and_then_fades() {
        // The mean of retail's splatter, which the tint is multiplied by.
        let splatter = Color::srgb_u8(59, 32, 18).to_linear();
        for (blast, fresh) in [(false, BLOOD), (true, BLAST_BLOOD)] {
            let first = aged_blood(blast, 0);
            assert_eq!((first.tint, first.roughness), (fresh.tint, fresh.roughness));
            let looks: Vec<LinearRgba> = (0..BLOOD_STEPS)
                .map(|step| {
                    let t = aged_blood(blast, step).tint;
                    LinearRgba::new(t.red * splatter.red, t.green * splatter.green, t.blue * splatter.blue, t.alpha)
                })
                .collect();
            for (a, b) in looks[..DRY_STEPS].iter().zip(&looks[1..DRY_STEPS]) {
                assert!(b.red < a.red && b.red / b.green < a.red / a.green, "browner: {a:?} {b:?}");
            }
            for (a, b) in looks[DRY_STEPS - 1..].iter().zip(&looks[DRY_STEPS..]) {
                assert!(b.alpha < a.alpha && b.red == a.red, "it only thins: {a:?} {b:?}");
            }
            let dried = looks[DRY_STEPS - 1];
            assert!(dried.red > 2.0 * dried.green && dried.red > 2.0 * dried.blue, "still maroon: {dried:?}");
            assert!(dried.red < 0.4 * looks[0].red, "and dark: {dried:?}");
            assert!(dried.alpha > 0.8 && looks[BLOOD_STEPS - 1].alpha > 0.0);
        }
        let steps: Vec<usize> = (0..=BLOOD_LIFE_SECS as usize).map(|s| blood_step(s as f32)).collect();
        assert!(steps.windows(2).all(|w| w[0] <= w[1]));
        assert_eq!((steps[0], *steps.last().unwrap()), (0, BLOOD_STEPS - 1));
        assert!((90.0..=120.0).contains(&BLOOD_DRY_SECS) && blood_step(89.0) < DRY_STEPS);
    }

    /// #46: a man is shot. His body sinks away and is gone, his blood stays where it is, takes the
    /// colour of its age and goes last.
    #[test]
    fn blood_outlives_the_body_and_dries() {
        use bevy::ecs::system::RunSystemOnce;
        let mut w = crate::m20_replay_tests::flat_world(46);
        let id = w.spawn_squad(0, poz2_sim::SquadRole::LineInfantry).unwrap();
        let mut film = crate::soldier_film_tests::Stage::new(w, id);
        let mut shared = SharedAssets::default();
        shared.mat_blood = std::array::from_fn(|step| crate::handle_from_u128(0x46_00 + step as u128));
        film.world.insert_resource(shared);
        film.roll(0.2, 30.0);
        film.kill(0);
        film.roll(0.2, 30.0);
        let world = &mut film.world;
        let mut dead = world.query::<(Entity, &BattlefieldCorpse, &Transform, &Children)>();
        let (root, lay_at, men) = {
            let (root, _, at, men) = dead.single(world).unwrap();
            (root, *at, men.iter().collect::<Vec<_>>())
        };
        let (blood, body) = (men[0], *men.last().unwrap());
        assert!(world.get::<BloodPool>(blood).is_some() && world.get::<BloodPool>(body).is_none());

        let mut worn = Vec::new();
        let mut body_gone = None;
        for tenth in 0..1400 {
            world.resource_mut::<Time>().advance_by(std::time::Duration::from_millis(100));
            world.run_system_once(crate::sync_corpses_and_gore).unwrap();
            world.run_system_once(dry_blood).unwrap();
            if world.get_entity(body).is_err() {
                body_gone.get_or_insert(tenth);
            }
            if world.get_entity(root).is_err() {
                break;
            }
            assert_eq!(*world.get::<Transform>(root).unwrap(), lay_at, "the ground under him does not sink");
            let mat = world.get::<MeshMaterial3d<StandardMaterial>>(blood).expect("his blood is there").0.clone();
            if worn.last() != Some(&mat) {
                worn.push(mat);
            }
        }
        assert!(world.get_entity(root).is_err() && world.get_entity(blood).is_err(), "nothing is left for good");
        assert!(body_gone.is_some_and(|t| t < 800), "{body_gone:?}");
        let every: Vec<_> = (0..BLOOD_STEPS).map(|step| crate::handle_from_u128(0x46_00 + step as u128)).collect();
        assert_eq!(worn, every, "every colour in turn");
    }

    /// A blow from any side throws a man away from it, whichever way he faces.
    #[test]
    fn m85_a_man_falls_the_way_he_was_pushed() {
        use SoldierClipId::*;
        for yaw in [0.0f32, 0.7, 2.5, -1.9, 3.1] {
            for (round, falls) in
                [(0.0f32, DeathForward1), (45.0, DeathForward1), (90.0, DeathRight1), (135.0, DeathRight1), (180.0, DeathBack1), (225.0, DeathBack1), (270.0, DeathLeft1), (315.0, DeathLeft1)]
            {
                let way = yaw + round.to_radians();
                let push = Vec2::new(way.sin(), way.cos());
                assert_eq!(fall_for(yaw, Some(push), 0), falls, "facing {yaw}, pushed {round} degrees to his right");
            }
        }
        // Two forward falls, so that a squad cut down together does not fall in step.
        assert_eq!(fall_for(0.0, Some(Vec2::Y), 1), DeathForward2);
        // Nobody knows what hit him: he falls all the same.
        for v in 0..12 {
            assert!(matches!(fall_for(0.3, None, v), DeathForward1 | DeathForward2 | DeathBack1));
        }
    }

    /// Retail's clips carry a man where the table says: checked on the clips themselves.
    #[test]
    fn m85_retail_falls_go_where_the_table_sends_them() {
        use SoldierClipId::*;
        let Some(vfs) = crate::building_texture_audit::modded_vfs() else { return };
        let bones = crate::soldier_film_tests::soldier_bones(&vfs);
        let bank = crate::SoldierAnimBank::load_from_vfs(&vfs);
        let hips = bones.iter().position(|b| b.name.to_ascii_lowercase().ends_with("pelvis")).expect("he has hips");
        for (clip, way) in [
            (DeathForward1, Vec2::Y),
            (DeathForward2, Vec2::Y),
            (DeathBack1, Vec2::NEG_Y),
            (DeathRight1, Vec2::X),
            (DeathLeft1, Vec2::NEG_X),
        ] {
            let c = bank.clips.get(&clip).unwrap_or_else(|| panic!("{clip:?} is in the install"));
            let at = |u: f32| {
                let p = crate::soldier_film_tests::posed(&bones, c, u)[hips];
                (Vec2::new(p.x, p.z), p.y)
            };
            let ((from, up), (to, down)) = (at(0.0), at(1.0));
            assert!((to - from).normalize().dot(way) > 0.75, "{clip:?} goes {:?}", to - from);
            assert!(up > 0.8 && down < 0.35, "{clip:?} starts {up} m and ends {down} m up");
            assert_eq!(fall_for(0.0, Some(way), usize::from(clip == DeathForward2)), clip);
        }
    }

    /// The shot that ended nearest him pushed him along, else the blast he was in.
    #[test]
    fn m85_the_blow_is_the_shot_or_the_blast_that_reached_him() {
        let mut w = crate::m20_replay_tests::flat_world(85);
        let at = Vec2::new(4.0, 6.0);
        assert_eq!(blow(&w, at), None);
        w.explosions.push(poz2_sim::ExplosionEvent { x: 4.0, z: 3.0, radius: 5.0, remaining_secs: 0.4 });
        assert!(blow(&w, at).unwrap().distance(Vec2::Y) < 1.0e-5, "away from the blast");
        assert_eq!(blow(&w, Vec2::new(40.0, 6.0)), None, "a blast far away is none of his");
        let shot = |is_cannon: bool, to: (f32, f32)| poz2_sim::ShotEvent {
            from: (-20.0, 6.0),
            to,
            team: 1,
            is_cannon,
            hit: true,
            penetrated: false,
            is_sniper: false,
            sniper_kill: false,
            weapon_stem: Default::default(),
            ..Default::default()
        };
        w.last_shots.push(shot(false, (12.0, 6.0)));
        assert!(blow(&w, at).unwrap().distance(Vec2::Y) < 1.0e-5, "that shot went by");
        w.last_shots.push(shot(false, (4.3, 6.0)));
        assert!(blow(&w, at).unwrap().distance(Vec2::X) < 1.0e-5, "along the shot");
    }

    /// Of those who left, the first on the list were killed: the simulation moves the last
    /// ones to another squad.
    #[test]
    fn m85_the_dead_are_told_from_those_who_walked_over() {
        let mut f = Fallen::default();
        for slot in [4, 1, 5] {
            f.add(7, man(slot));
        }
        let slots = |men: Vec<FallenMan>| men.iter().map(|m| m.slot).collect::<Vec<_>>();
        assert_eq!(slots(f.take(7, 1, 2)), [1]);
        assert!(f.take(7, 3, 0).is_empty(), "each is taken once");
        f.add(7, man(2));
        f.add(7, man(0));
        assert_eq!(slots(f.take(7, 2, 0)), [0, 2]);
        f.add(7, man(3));
        f.clear();
        assert!(f.take(7, 1, 0).is_empty());
        let (x, z, yaw) = man(3).spot();
        assert!((x - 3.0).abs() < 1.0e-6 && (z - 2.0).abs() < 1.0e-6 && (yaw - 1.0).abs() < 1.0e-5);
    }

    /// M86: the dead whom nobody saw are the ones missing from the list, wherever they were on it.
    #[test]
    fn m86_the_unseen_dead_are_the_ones_missing_from_the_list() {
        let was: Vec<Vec2> = (0..6).map(|i| Vec2::new((i % 3) as f32 * 1.8, (i / 3) as f32 * 1.8)).collect();
        // Everybody but `dead`, a step on from where he was.
        let without = |dead: &[usize]| -> Vec<Vec2> {
            (0..6).filter(|i| !dead.contains(i)).map(|i| was[i] + Vec2::new(0.1, -0.05)).collect()
        };
        for a in 0..6 {
            assert_eq!(places_of_the_unseen(&was, &without(&[a]), 1, 0, &[]), [a]);
            for b in a + 1..6 {
                assert_eq!(places_of_the_unseen(&was, &without(&[a, b]), 2, 0, &[]), [a, b]);
                // One of the two was on the screen: only the other is left to lay.
                assert_eq!(places_of_the_unseen(&was, &without(&[a, b]), 1, 0, &[a]), [b]);
                assert_eq!(places_of_the_unseen(&was, &without(&[a, b]), 1, 0, &[b]), [a]);
            }
        }
        // The last two went over to a gun alive as the second man was killed.
        assert_eq!(places_of_the_unseen(&was, &without(&[1, 4, 5]), 1, 2, &[]), [1]);
        // The squad is gone: all of them.
        assert_eq!(places_of_the_unseen(&was, &[], 6, 0, &[]), [0, 1, 2, 3, 4, 5]);
        // A new man came in the moment another died.
        let mut now = without(&[2, 3]);
        now.push(Vec2::new(-9.0, 4.0));
        assert_eq!(places_of_the_unseen(&was, &now, 1, 0, &[]), [2]);
    }

    /// A body lies along the ground: level on level ground, along a slope, and never steeper
    /// than [`LIE_ALONG_UP_TO`].
    #[test]
    fn m85_a_body_lies_along_the_ground() {
        assert!(along_the_ground(|_, _| 3.0, 5.0, 5.0).angle_between(Quat::IDENTITY) < 1.0e-4);
        for deg in [8.0f32, 20.0, 34.0] {
            let rise = deg.to_radians().tan();
            for way in [Vec2::X, Vec2::NEG_X, Vec2::Y, Vec2::new(0.6, -0.8)] {
                let q = along_the_ground(|x, z| rise * Vec2::new(x, z).dot(way), 12.0, -7.0);
                let (up_hill, level) = (q * Vec3::new(way.x, 0.0, way.y), q * Vec3::new(way.y, 0.0, -way.x));
                assert!((up_hill.y.asin().to_degrees() - deg).abs() < 0.05, "{deg} degrees towards {way}: {up_hill}");
                assert!(level.y.abs() < 1.0e-4, "across the slope he lies level: {level}");
            }
        }
        let wall = along_the_ground(|x, _| 50.0 * x, 0.0, 0.0);
        assert!((wall * Vec3::X).y.asin().to_degrees() < LIE_ALONG_UP_TO + 0.1);
        assert_eq!(along_the_ground(|_, _| f32::NAN, 0.0, 0.0), Quat::IDENTITY);
    }
}
