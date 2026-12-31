//! The jet of a flamethrower, for as long as it burns.
//!
//! The sim opens a burst with one shot and lands its damage over the seconds that follow, so a
//! shot opens a stream that pours out of the nozzle, from wherever the shooter is drawn, until
//! the burst is over. The jet itself is one unbroken band along the arc of the fuel: a white-hot
//! heart inside a ragged skin. Off it peel billows and licks of fire, sparks and soot, and where
//! it lands the ground burns, glows and cools. It all goes on the [`FxCanvas`] frame by frame.

use bevy::prelude::*;
use poz2_sim::combat::soldier_fire_cycles::ShotShooter;
use poz2_sim::{ShotEvent, SimWorld, SquadId};

use crate::battlefield_jump::BattleTime;
use crate::fx_canvas::{FxCanvas, FxLight, Sheet, SpinePoint, Sprite};
use crate::graphics_presets::GraphicsQuality;
use crate::ice_surface::SurfaceHeight as _;
use crate::{
    CombatVfxState, DrawnSoldierSpots, GameOptions, MapScopedEntity, PuffSpec, SharedAssets, SimPoseInterpolation, SimResource,
    SmokeTone, battle_fx, soldier_shot_muzzle, spawn_burn_mark, spawn_volumetric_puff, vehicle_flame_nozzle,
};

/// Speed of the fuel (m/s).
const FUEL_SPEED: f32 = 34.0;
/// Fall of the fuel (m/s²): a stream, not a shell.
const FUEL_FALL: f32 = 7.0;
/// Shortest and longest a stream lasts (s).
const STREAM_SECS: std::ops::RangeInclusive<f32> = 0.9..=6.0;
/// How long the nozzle flares up as it lights (s).
const IGNITION_SECS: f32 = 0.28;
/// How fast the jet swings round to a new target (share of the way a second).
const SWING_PER_SEC: f32 = 9.0;
/// Seconds burning ground takes to come to full glow, and to cool again.
const GROUND_HEATS_SECS: f32 = 0.7;
const GROUND_COOLS_SECS: f32 = 4.5;
/// Burning spots kept, the oldest given up first.
const MAX_HOT_SPOTS: usize = 14;

const TURN: f32 = std::f32::consts::TAU;

/// Glow of a lick of burning fuel: past what the screen shows as full orange, so it stands out
/// by day too.
pub(crate) const FLAME_GLOW: [f32; 3] = [6.5, 2.5, 0.45];

/// Burning fuel with `glow`. Unlit, so the glow is its colour.
pub(crate) fn flame_material(texture: Option<Handle<Image>>, glow: [f32; 3]) -> StandardMaterial {
    StandardMaterial {
        base_color: Color::linear_rgb(glow[0], glow[1], glow[2]),
        base_color_texture: texture,
        alpha_mode: AlphaMode::Add,
        unlit: true,
        cull_mode: None,
        double_sided: true,
        ..default()
    }
}

/// A flamethrower that is burning.
#[derive(Component, Debug, Clone)]
pub(crate) struct FlameStream {
    squad: SquadId,
    /// The soldier with the flamethrower; `None` for a vehicle's.
    who: Option<ShotShooter>,
    shot: ShotEvent,
    /// When it lit and when its burst is over, on the match's clock (s).
    lit: f64,
    until: f64,
    /// Nozzle and landing place as last drawn.
    drawn: Option<(Vec3, Vec3)>,
    /// When the nozzle closed: what fuel is in the air still lands.
    shut: Option<f64>,
    /// Fractions of a billow, lick, spark, ground fire and puff of soot still owed.
    owed: [f32; 5],
}

/// Size of the stream: a man's, or a vehicle's.
fn stream_size(portable: bool) -> f32 {
    if portable { 1.0 } else { 1.55 }
}

/// The clock of the match, between its ticks (s). It stands still in a pause, runs with the speed
/// of a replay and jumps with it.
pub(crate) fn match_secs(world: &SimWorld, interp: Option<&SimPoseInterpolation>) -> f64 {
    world.tick as f64 * f64::from(poz2_sim::SIM_DT) + f64::from(interp.map_or(0.0, |i| i.ordnance_lead))
}

/// How long the burst that `shot` opens keeps burning (s).
pub(crate) fn burst_secs(world: &SimWorld, squad: SquadId, who: Option<&ShotShooter>, shot: &ShotEvent) -> Option<f32> {
    let sq = world.squads.get(&squad)?;
    let weapon = match who {
        Some(who) => who.slot.and_then(|i| sq.slot_weapons.get(i as usize)).map_or(&sq.weapon, |s| &s.weapon),
        None => &sq.weapon,
    };
    let dist = Vec2::new(shot.to.0 - shot.from.0, shot.to.1 - shot.from.1).length();
    Some(weapon.burst_secs(dist, false).clamp(*STREAM_SECS.start(), *STREAM_SECS.end()))
}

/// Opens (or keeps open) the stream of a flamethrower that just fired `shot`.
pub(crate) fn open_stream(
    commands: &mut Commands,
    streams: &mut Query<&mut FlameStream>,
    world: &SimWorld,
    squad: SquadId,
    who: Option<&ShotShooter>,
    shot: &ShotEvent,
) {
    let Some(secs) = burst_secs(world, squad, who, shot) else { return };
    let now = match_secs(world, None);
    let until = now + f64::from(secs);
    let model = |w: Option<&ShotShooter>| w.map(|w| w.model_index);
    if let Some(mut open) =
        streams.iter_mut().find(|s| s.squad == squad && s.shut.is_none() && model(s.who.as_ref()) == model(who))
    {
        open.shot = *shot;
        open.until = open.until.max(until);
        return;
    }
    let who = who.cloned();
    commands.spawn((
        FlameStream { squad, who, shot: *shot, lit: now, until, drawn: None, shut: None, owed: [1.0; 5] },
        MapScopedEntity,
    ));
}

/// Where fuel that leaves `nozzle` for `land` flies: its first velocity and its seconds in the
/// air, falling at [`FUEL_FALL`].
pub(crate) fn fuel_flight(nozzle: Vec3, land: Vec3) -> (Vec3, f32) {
    let secs = (nozzle.distance(land) / FUEL_SPEED).clamp(0.16, 0.9);
    ((land - nozzle) / secs + Vec3::Y * 0.5 * FUEL_FALL * secs, secs)
}

fn fuel_at(nozzle: Vec3, vel: Vec3, t: f32) -> Vec3 {
    nozzle + vel * t - Vec3::Y * 0.5 * FUEL_FALL * t * t
}

// ---------------------------------------------------------------------------------------
// Fire that has left the jet
// ---------------------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BitKind {
    /// Rolling fire peeling off the jet and bursting up where it lands.
    Billow,
    /// A tongue torn off along the jet.
    Lick,
    /// A burning drop: bright, drifting, long-lived.
    Spark,
    /// A flame standing on the ground.
    Tongue,
}

#[derive(Debug, Clone, Copy)]
struct Bit {
    kind: BitKind,
    at: Vec3,
    vel: Vec3,
    age: f32,
    life: f32,
    size: (f32, f32),
    roll: f32,
    spin: f32,
    seed: f32,
}

/// Ground a jet has played on.
#[derive(Debug, Clone, Copy)]
struct HotSpot {
    at: Vec3,
    radius: f32,
    turn: f32,
    /// How hot (0..1).
    heat: f32,
    fed: bool,
}

/// Loose fire in the air and burning ground.
#[derive(Resource, Default)]
pub(crate) struct LooseFire {
    bits: Vec<Bit>,
    spots: Vec<HotSpot>,
    /// Match clock of the last frame.
    clock: f64,
}

/// What a graphics quality spends on fire: share of the sprites, the most of them at once, and
/// pieces along a jet.
fn fire_budget(quality: GraphicsQuality) -> (f32, usize, usize) {
    match quality {
        GraphicsQuality::UltraLow => (0.3, 90, 8),
        GraphicsQuality::Low => (0.4, 140, 10),
        GraphicsQuality::Medium => (0.7, 300, 14),
        GraphicsQuality::High => (1.0, 520, 20),
    }
}

/// Cooling from white through orange to a dull red as `u` runs to 1.
fn fire_tint(u: f32) -> [f32; 3] {
    const RAMP: [(f32, [f32; 3]); 4] =
        [(0.0, [3.4, 2.4, 1.15]), (0.25, [2.5, 1.20, 0.28]), (0.6, [1.65, 0.55, 0.07]), (1.0, [0.55, 0.15, 0.02])];
    let u = u.clamp(0.0, 1.0);
    let k = RAMP.windows(2).position(|w| u <= w[1].0).unwrap_or(RAMP.len() - 2);
    let ((ua, a), (ub, b)) = (RAMP[k], RAMP[k + 1]);
    let f = (u - ua) / (ub - ua);
    std::array::from_fn(|i| a[i] + (b[i] - a[i]) * f)
}

fn smooth(a: f32, b: f32, x: f32) -> f32 {
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

impl Bit {
    /// Moves it on by `dt`; `false` once it has burnt out.
    fn step(&mut self, dt: f32) -> bool {
        self.age += dt;
        let (drag, lift) = match self.kind {
            BitKind::Billow => (2.6, 3.2),
            BitKind::Lick => (1.4, 0.6),
            BitKind::Spark => (0.9, -2.2),
            BitKind::Tongue => (0.0, 0.0),
        };
        self.vel *= (-drag * dt).exp();
        self.vel.y += lift * dt;
        if self.kind == BitKind::Spark {
            // The updraught tosses them about.
            let t = self.age * 5.0 + self.seed * TURN;
            self.vel += Vec3::new((t * 1.3).sin(), 0.5 * (t * 0.9).cos(), (t * 1.1 + 1.7).cos()) * 7.0 * dt;
        }
        self.at += self.vel * dt;
        self.roll += self.spin * dt;
        self.age < self.life
    }

    fn draw(&self, canvas: &mut FxCanvas) {
        let u = self.age / self.life;
        let grown = 1.0 - (1.0 - u) * (1.0 - u);
        let size = self.size.0 + (self.size.1 - self.size.0) * grown;
        let base = Sprite { at: self.at, u, seed: self.seed, roll: self.roll, ..default() };
        match self.kind {
            BitKind::Billow => canvas.sprite(
                Sheet::Billow,
                Sprite {
                    size: Vec2::splat(size),
                    tint: fire_tint(0.12 + 0.8 * u),
                    fade: smooth(0.0, 0.10, u) * (1.0 - smooth(0.55, 1.0, u)) * 0.85,
                    cover: 0.55,
                    ..base
                },
            ),
            BitKind::Lick => canvas.sprite(
                Sheet::Lick,
                Sprite {
                    size: Vec2::new(size * 1.9, size),
                    axis: Some(self.vel),
                    tint: fire_tint(0.15 + 0.6 * u),
                    fade: smooth(0.0, 0.12, u) * (1.0 - smooth(0.6, 1.0, u)) * 0.8,
                    cover: 0.45,
                    ..base
                },
            ),
            BitKind::Spark => {
                let speed = self.vel.length();
                let glow = (1.0 - u).powf(0.7) * (0.65 + 0.35 * (self.age * 31.0 + self.seed * 40.0).sin());
                canvas.sprite(
                    Sheet::Glow,
                    Sprite {
                        size: Vec2::new(size * (1.0 + speed * 0.16).min(3.4), size),
                        axis: Some(self.vel),
                        tint: [7.0, 3.0 - 1.6 * u, 0.9 - 0.7 * u],
                        fade: glow,
                        cover: 0.5,
                        ..base
                    },
                );
            }
            BitKind::Tongue => {
                let lean = Vec3::new((self.roll).sin() * 0.25, 1.0, self.roll.cos() * 0.25);
                canvas.sprite(
                    Sheet::Lick,
                    Sprite {
                        at: self.at + Vec3::Y * size * 0.42,
                        size: Vec2::new(size * 1.15, size * 0.8),
                        axis: Some(lean),
                        tint: fire_tint(0.18 + 0.5 * u),
                        fade: smooth(0.0, 0.15, u) * (1.0 - smooth(0.6, 1.0, u)) * 0.9,
                        cover: 0.4,
                        ..base
                    },
                );
            }
        }
    }
}

impl LooseFire {
    /// Lets the oldest go first, so a new jet is never short of fire.
    fn hold_to(&mut self, most: usize) {
        if self.bits.len() > most {
            let extra = self.bits.len() - most;
            self.bits.sort_by(|a, b| (b.age / b.life).total_cmp(&(a.age / a.life)));
            self.bits.drain(..extra);
        }
    }

    /// Heats the ground at `land`; `true` where nothing burnt before.
    fn heat(&mut self, land: Vec3, size: f32, turn: f32, dt: f32) -> bool {
        let radius = 1.9 * size;
        if let Some(spot) = self.spots.iter_mut().find(|s| s.at.distance(land) < radius * 0.6) {
            spot.heat = (spot.heat + dt / GROUND_HEATS_SECS).min(1.0);
            spot.radius = (spot.radius + dt * 0.5).min(radius);
            spot.fed = true;
            return false;
        }
        if self.spots.len() >= MAX_HOT_SPOTS {
            self.spots.remove(0);
        }
        self.spots.push(HotSpot { at: land, radius: radius * 0.6, turn, heat: dt / GROUND_HEATS_SECS, fed: true });
        true
    }
}

// ---------------------------------------------------------------------------------------
// The jet
// ---------------------------------------------------------------------------------------

/// What a jet looks like this frame.
struct Jet {
    nozzle: Vec3,
    land: Vec3,
    size: f32,
    /// Seconds since it lit, and the stretch of its flight (0..1) that has fuel in it.
    age: f32,
    from: f32,
    to: f32,
    seed: f32,
}

impl Jet {
    /// How far the fire has strayed from the arc by `s` of the way: more and more, and rolling
    /// along with the fuel.
    fn stray(&self, s: f32) -> Vec3 {
        let k = s * s * 0.42 * self.size;
        let t = self.age * 13.0 - s * 9.0 + self.seed * 40.0;
        Vec3::new((t * 1.0).sin() + 0.5 * (t * 2.3).sin(), 0.7 * (t * 1.4 + 1.0).sin(), (t * 1.2 + 2.0).cos()) * k
    }

    fn draw(&self, canvas: &mut FxCanvas, pieces: usize) {
        if self.to - self.from < 0.01 {
            return;
        }
        let (vel, secs) = fuel_flight(self.nozzle, self.land);
        let length = self.nozzle.distance(self.land).max(1.0);
        let band = |wide: fn(f32) -> f32, picture_m: f32, look: &dyn Fn(f32) -> ([f32; 3], f32, f32)| -> Vec<SpinePoint> {
            (0..=pieces)
                .map(|i| {
                    let s = self.from + (self.to - self.from) * i as f32 / pieces as f32;
                    let (tint, fade, cover) = look(s);
                    // The front and the cut-off tail are ragged, not sliced.
                    let ends = smooth(-0.01, 0.10, s - self.from + if self.from > 0.0 { 0.0 } else { 0.1 })
                        * smooth(-0.01, 0.16, self.to - s + if self.to < 1.0 { 0.0 } else { 0.1 });
                    SpinePoint {
                        at: fuel_at(self.nozzle, vel, s * secs) + self.stray(s),
                        width: wide(s) * self.size,
                        u: (s * length - self.age * FUEL_SPEED * 0.8) / picture_m + self.seed,
                        tint,
                        fade: fade * ends,
                        cover,
                    }
                })
                .collect()
        };
        let pulse = 0.92 + 0.08 * (self.age * 37.0 + self.seed * 9.0).sin();
        // Skin first: wide, ragged, orange going to red.
        let skin = band(|s| 0.34 + 2.3 * s.powf(1.15), 7.0 * self.size, &|s| {
            (fire_tint(0.18 + 0.52 * s), smooth(0.0, 0.10, s) * pulse, 0.7)
        });
        canvas.ribbon(Sheet::Sheath, &skin);
        // A second, slower one, turned over, breaks up the repeat.
        let mut veil = band(|s| 0.2 + 1.7 * s, 4.6 * self.size, &|s| (fire_tint(0.1 + 0.45 * s), 0.6 * smooth(0.05, 0.3, s), 0.4));
        for (i, p) in veil.iter_mut().enumerate() {
            p.u = -p.u * 0.83 + 0.37;
            p.at.y += 0.12 * (i as f32 * 1.7 + self.age * 9.0).sin() * self.size;
        }
        canvas.ribbon(Sheet::Sheath, &veil);
        // The heart: narrow, white-hot, burnt out before it lands.
        let heart = band(|s| 0.24 + 0.85 * s, 3.4 * self.size, &|s| {
            let cool = smooth(0.35, 1.0, s);
            ([5.5 - 2.8 * cool, 4.2 - 2.9 * cool, 2.4 - 2.0 * cool], (1.0 - 0.55 * cool) * pulse, 0.8)
        });
        canvas.ribbon(Sheet::Core, &heart);
    }
}

/// The nozzle of `stream` now, from where its shooter is drawn; `None` when he can fire no more.
fn nozzle_of(
    stream: &FlameStream,
    world: &SimWorld,
    interp: &SimPoseInterpolation,
    drawn: Option<&DrawnSoldierSpots>,
) -> Option<Vec3> {
    let sq = world.squads.get(&stream.squad).filter(|sq| sq.models > 0 && !sq.retreating)?;
    match &stream.who {
        Some(who) => (who.model_index < sq.models).then(|| soldier_shot_muzzle(drawn, world, &stream.shot, who)),
        None => {
            let (x, z, ..) = interp.squad_pose(sq);
            let here = ShotEvent { from: (sq.x, sq.z), ..stream.shot };
            vehicle_flame_nozzle(world, &here).map(|(nozzle, _)| nozzle + Vec3::new(x - sq.x, 0.0, z - sq.z))
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn pour_flame_streams(
    mut commands: Commands,
    time: BattleTime,
    sim: Res<SimResource>,
    interp: Res<SimPoseInterpolation>,
    shared: Res<SharedAssets>,
    drawn: Option<Res<DrawnSoldierSpots>>,
    options: Option<Res<GameOptions>>,
    mut canvas: ResMut<FxCanvas>,
    mut fire: ResMut<LooseFire>,
    mut vfx: ResMut<CombatVfxState>,
    mut streams: Query<(Entity, &mut FlameStream)>,
) {
    let world = &sim.world;
    let now = match_secs(world, Some(&interp));
    let dt = if sim.paused { 0.0 } else { time.frame_secs(0.1) };
    // Another match, or a replay that jumped: what burnt then is not burning now.
    if now < fire.clock - 0.5 || now > fire.clock + 2.0 {
        fire.bits.clear();
        fire.spots.clear();
    }
    fire.clock = now;
    let quality = battle_fx::quality_of(options.as_deref());
    let (share, most, pieces) = fire_budget(quality);
    // Many jets at once share the sprites instead of cutting each other's short.
    let share = share * (4.0 / streams.iter().len().max(1) as f32).min(1.0).sqrt();
    fire.spots.iter_mut().for_each(|s| s.fed = false);

    for (entity, mut stream) in &mut streams {
        let stale = now < stream.lit - 0.5 || now > stream.until + 2.0;
        let nozzle = nozzle_of(&stream, world, &interp, drawn.as_deref());
        if stale || (nozzle.is_none() && stream.drawn.is_none()) {
            commands.entity(entity).despawn();
            continue;
        }
        if stream.shut.is_none() && (nozzle.is_none() || now >= stream.until) {
            stream.shut = Some(now);
        }
        let (tx, tz) = stream.shot.to;
        let aim = Vec3::new(tx, world.surface_at(tx, tz) + 0.35, tz);
        // Once shut, the last of the fuel flies where it was sent.
        let (nozzle, land) = match (stream.shut, nozzle, stream.drawn) {
            (None, Some(nozzle), Some((_, was))) => (nozzle, was.lerp(aim, 1.0 - (-SWING_PER_SEC * dt).exp())),
            (None, Some(nozzle), None) => (nozzle, aim),
            (_, _, Some(last)) => last,
            _ => continue,
        };
        stream.drawn = Some((nozzle, land));
        let (vel, secs) = fuel_flight(nozzle, land);
        let age = (now - stream.lit) as f32;
        let through = |since: f64| ((now - since) as f32 / secs).clamp(0.0, 1.0);
        let (to, from) = (through(stream.lit), stream.shut.map_or(0.0, through));
        if from >= 1.0 {
            commands.entity(entity).despawn();
            continue;
        }
        let size = stream_size(stream.who.is_some());
        let seed = entity.index_u32() as f32 * 0.618_034 % 1.0;
        Jet { nozzle, land, size, age, from, to, seed }.draw(&mut canvas, pieces);

        let pouring = stream.shut.is_none();
        let landing = to >= 1.0;
        let dir = vel.normalize_or(Vec3::Z);
        let mut roll = || vfx.next_f32();
        // Billow, lick, spark, ground fire, soot: how many a second.
        let rates = [
            if landing { 46.0 } else { 26.0 },
            if pouring { 16.0 } else { 0.0 },
            52.0,
            if landing { 9.0 } else { 0.0 },
            if landing && quality > GraphicsQuality::Low { 2.4 } else { 0.0 },
        ];
        for (kind, rate) in rates.into_iter().enumerate() {
            stream.owed[kind] += dt * rate * share;
            while stream.owed[kind] >= 1.0 {
                stream.owed[kind] -= 1.0;
                let any = Vec3::new(roll() - 0.5, roll() - 0.5, roll() - 0.5) * 2.0;
                let s = from + (to - from) * roll();
                let on_jet = fuel_at(nozzle, vel, s * secs);
                let new = |kind, at, vel, life, size: (f32, f32), roll: f32, seed| Bit {
                    kind,
                    at,
                    vel,
                    age: 0.0,
                    life,
                    size,
                    roll: roll * TURN,
                    spin: (roll - 0.5) * 2.4,
                    seed,
                };
                match kind {
                    // Two in five burst up where it lands, the others roll off the jet.
                    0 if landing && roll() < 0.42 => {
                        let at = land + Vec3::new(any.x, 0.25 + 0.3 * any.y.abs(), any.z) * 0.9 * size;
                        let vel = (dir * Vec3::new(3.6, 0.0, 3.6) + any * 1.6 + Vec3::Y * (1.2 + 1.6 * roll())) * size.sqrt();
                        fire.bits.push(new(BitKind::Billow, at, vel, 0.65 + 0.45 * roll(), (0.9 * size, 2.7 * size), roll(), roll()));
                    }
                    0 => {
                        let s = s.max(0.22);
                        let at = fuel_at(nozzle, vel, s.min(to) * secs) + any * 0.25 * s * size;
                        let v = vel * 0.42 + any * 1.4 * s + Vec3::Y * 0.8;
                        let wide = (0.35 + 1.0 * s) * size;
                        fire.bits.push(new(BitKind::Billow, at, v, 0.38 + 0.3 * roll(), (wide, wide * 1.9), roll(), roll()));
                    }
                    1 => {
                        let v = vel * 0.75 + any * 2.6 * (0.3 + s);
                        let wide = (0.45 + 0.9 * s) * size;
                        fire.bits.push(new(BitKind::Lick, on_jet, v, 0.24 + 0.2 * roll(), (wide, wide * 1.7), roll(), roll()));
                    }
                    2 => {
                        let (at, v) = if landing && roll() < 0.6 {
                            (land + any * 0.5 * size, dir * 3.0 + any * 3.2 + Vec3::Y * (3.0 + 4.5 * roll()))
                        } else {
                            (on_jet, vel * (0.35 + 0.3 * roll()) + any * 2.6 + Vec3::Y * 1.6)
                        };
                        let wide = 0.11 + 0.09 * roll();
                        fire.bits.push(new(BitKind::Spark, at, v, 0.8 + 1.1 * roll(), (wide, wide * 0.55), roll(), roll()));
                    }
                    3 => {
                        let (a, r) = (roll() * TURN, 1.7 * roll().sqrt() * size);
                        let (x, z) = (land.x + a.cos() * r, land.z + a.sin() * r);
                        let at = Vec3::new(x, world.surface_at(x, z), z);
                        let tall = (0.9 + 0.9 * roll()) * size;
                        fire.bits.push(new(BitKind::Tongue, at, Vec3::ZERO, 0.8 + 1.4 * roll(), (tall, tall * 0.6), roll(), roll()));
                    }
                    _ => {
                        let spec = PuffSpec::new(SmokeTone::DarkSoot, 2.0 + 1.2 * roll(), 0.8 * size, 3.0 * size)
                            .vel(Vec3::new(0.5 * dir.x, 2.0 + roll(), 0.5 * dir.z))
                            .buoyancy(0.5)
                            .drag(0.25)
                            .fade_in(0.25)
                            .opacity(0.2)
                            .turbulence(0.6)
                            .spin((roll() - 0.5) * 0.6);
                        spawn_volumetric_puff(&mut commands, &shared, land + Vec3::Y * 1.9 * size, spec, roll());
                    }
                }
            }
        }

        // The burst it lights with.
        let flare = if pouring { 1.0 - smooth(0.0, IGNITION_SECS, age) } else { 0.0 };
        let flicker = 0.86 + 0.09 * (age * 41.0 + seed * 7.0).sin() + 0.05 * (age * 67.0).cos();
        let halo = |at: Vec3, wide: f32, fade: f32| Sprite {
            at,
            size: Vec2::splat(wide * size),
            tint: [1.0, 0.46, 0.14],
            fade: fade * flicker,
            ..default()
        };
        if pouring {
            canvas.sprite(Sheet::Glow, halo(nozzle, 1.3 + 2.6 * flare, 0.9 + 1.6 * flare));
            canvas.sprite(Sheet::Glow, Sprite { tint: [5.0, 4.0, 2.4], ..halo(nozzle, 0.35 + 0.9 * flare, 0.8) });
        }
        canvas.sprite(Sheet::Glow, halo(fuel_at(nozzle, vel, 0.5 * (from + to) * secs), 5.5, 0.16));
        if landing {
            canvas.sprite(Sheet::Glow, halo(land + Vec3::Y * 0.6 * size, 7.0, 0.30));
            if fire.heat(land, size, seed * TURN, dt) && !sim.paused {
                spawn_burn_mark(&mut commands, &shared, &mut vfx, land - Vec3::Y * 0.35, 1.7 * size);
            }
        }
        let key = entity.to_bits();
        let lights = 0.5 * (from + to) + 0.22 * (to - from);
        canvas.light(FxLight {
            key,
            at: fuel_at(nozzle, vel, lights * secs) + Vec3::Y * 2.0 * size,
            color: [1.0, 0.45, 0.13],
            lumens: 3_000_000.0 * size * size * flicker * (0.45 + 0.55 * (to - from)) * (1.0 + 0.8 * flare),
            range: 20.0 * size.sqrt(),
            needed: false,
        });
    }

    let LooseFire { bits, spots, .. } = &mut *fire;
    bits.retain_mut(|b| b.step(dt));
    for spot in spots.iter_mut().filter(|s| !s.fed) {
        spot.heat -= dt / GROUND_COOLS_SECS;
    }
    spots.retain(|s| s.heat > 0.0);
    fire.hold_to(most);
    for bit in &fire.bits {
        bit.draw(&mut canvas);
    }
    let ground = |x: f32, z: f32| world.surface_at(x, z);
    for (i, s) in fire.spots.iter().enumerate() {
        let at = Vec2::new(s.at.x, s.at.z);
        let glow = s.heat * s.heat * (0.85 + 0.15 * (now as f32 * 7.0 + i as f32 * 2.1).sin());
        let hue = fire_tint(0.95 - 0.7 * s.heat);
        canvas.patch(Sheet::Crust, at, s.radius, s.turn, ground, hue, (s.heat * 1.4).min(1.0), 0.25);
        // Light on the ground round about: all there is of it where the quality has no lamps.
        let spill = if quality <= GraphicsQuality::Low { 0.34 } else { 0.13 };
        canvas.patch(Sheet::Glow, at, s.radius * 2.9, 0.0, ground, [1.0, 0.36, 0.09], glow * spill, 0.0);
    }
}

#[cfg(test)]
#[path = "flame_streams_tests.rs"]
mod tests;
