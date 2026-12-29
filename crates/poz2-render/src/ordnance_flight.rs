//! How every mortar bomb, shell, rocket and off-map round flies.
//!
//! Each retail projectile has its own ballistics (`projectile_ext.speed`, `acceleration`
//! and the `artillery` block), so a Katyusha rocket climbs less than a Panzerwerfer's and a
//! le.IG 18 bomb goes far higher than a 105 mm shell. A round here follows the parabola
//! those numbers give for its own range, over the sim's flight time, in full view and with
//! its nose on the tangent. Before, a mortar bomb hid for three quarters of its flight,
//! towed howitzers threw the same finned bomb, every rocket flew one 22 m arc, and an
//! off-map shell showed for the last half second on a straight line.
//!
//! Everything is a function of the round and the seconds left on its fuse, so a caller
//! that leads the fuse between ticks (`ordnance_models::lead_grenade`) gets a round that moves
//! every frame. A [`RoundPlan`] is worked out once per round and kept by what draws it:
//! reading a round's name for its gun and shell every frame would cost milliseconds under
//! a 96-shell barrage.

use bevy::prelude::Vec3;

use crate::ShellPose;
use crate::munitions::{Munition, munition_of_round};
use poz2_sim::indirect::indirect_fire::ARC_MIN_GRAVITY;
use poz2_sim::indirect::shell_flight::{ArtilleryArc, MORTAR_FLIGHT_MAX_SECS};
use poz2_sim::indirect::shell_arcs::arc_apex_m;
use poz2_sim::{ActiveGrenade, SimWorld, SquadRole};

/// What an indirect round is drawn as.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum RoundBody {
    /// A finned mortar bomb.
    MortarBomb,
    /// A 75 or 76 mm shell.
    LightShell,
    /// A 25-pounder, 105, 128, 150, 152 or 155 mm shell.
    HeavyShell,
    /// A 203 mm, 240 mm or 80 cm shell.
    SuperHeavyShell,
    /// A rocket under its exhaust flame.
    Rocket,
    /// A falling aircraft bomb.
    Bomb,
}

/// Where a round spends its fuse, and how high it goes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct RoundFlight {
    /// Seconds from the order until it leaves the tube (or comes into view, off-map).
    pub wait_secs: f32,
    /// Seconds in the air (in view, for an off-map round).
    pub air_secs: f32,
    /// Seconds it lies where it fell, in sight, before a delayed fuse goes off.
    pub buried_secs: f32,
    /// Height of the muzzle or rail over the ground (m).
    pub muzzle_m: f32,
    /// Peak over the line from the muzzle to the target (m).
    pub apex_m: f32,
    /// Height over the target it bursts at (an airburst, an illumination shell); 0 on the
    /// ground.
    pub burst_m: f32,
    /// It falls out of the sky from beyond the map.
    pub offmap: bool,
}

/// One round's whole flight, worked out once.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct RoundPlan {
    pub flight: RoundFlight,
    pub body: RoundBody,
    pub munition: Munition,
    start: (f32, f32),
    target: (f32, f32),
    fuse_total: f32,
    /// PT-30 / PT-35: `start` and `muzzle_m` are the end of the drawn tube, not the middle of
    /// the crew.
    from_tube: bool,
    /// #132: a tank's or an assault gun's aimed shot, not a barrage: a blunt shell with the spot
    /// of a tracer.
    pub from_gun: bool,
}

/// Free fall (m/s^2): no round flies flatter than this over the time it is in the air, unless
/// its own projectile says how it flies.
const FREE_FALL_MPS2: f32 = 9.81;
/// Highest a round whose projectile is not known is drawn over its line of fire (m).
const MAX_APEX_M: f32 = 60.0;
/// #47: a mortar bomb is drawn as if it left the tube at least this steeply (degrees). Retail's
/// projectiles leave at 47 to 58, lower the farther they go. On purpose higher, and only to the
/// eye: the flight takes as long and lands as retail's does. See [`mortar_apex_m`].
const MORTAR_LAUNCH_MIN_DEG: f32 = 60.0;
/// The sim's kit-barrage flight: 25 m/s between these limits (s).
const KIT_FLIGHT_MIN_SECS: f32 = 1.6;
const KIT_FLIGHT_MAX_SECS: f32 = 4.0;
const KIT_FLIGHT_MPS: f32 = 25.0;
/// Seconds a delayed-fuse bomb lies on the ground when the world cannot tell which weapon
/// fired it (`poz2_sim` `DELAYED_FUSE_EXTRA_SECS`); see [`RoundPlan::in_world`].
pub(crate) const DELAYED_FUSE_SECS: f32 = 1.0;
/// Seconds an off-map shell is in view, falling.
pub(crate) const OFFMAP_FALL_SECS: f32 = 1.3;

const fn arc(speed: f32, gravity: f32, speed_per_m: f32, speed_increment: f32, high_angle: bool) -> ArtilleryArc {
    ArtilleryArc { speed, gravity, speed_per_m, speed_increment, high_angle }
}

/// 81/82 mm and 3-inch bombs (`grw_34_81mm_mortar_round_mp` and the rest).
const ARC_MORTAR: ArtilleryArc = arc(26.0, 25.0, 0.1, 0.5, true);
/// `russian_hm_38_120mm_mortar_round_mp`.
const ARC_MORTAR_120: ArtilleryArc = arc(27.0, 50.0, 0.1, 0.5, true);
/// `west_german_75mm_ig_18_isg_projectile_high_angle_mp`.
const ARC_LEIG: ArtilleryArc = arc(25.0, 8.0, 0.05, 0.2, true);
/// `aef_pack_howitzer_75mm_round_mp`.
const ARC_PACK_HOWITZER: ArtilleryArc = arc(15.0, 8.0, 0.2, 0.5, true);
/// `german_105cm_artillery_mp`, `soviet_ml20_152mm_round_mp`, `british_88mm_he_artillery_mp`,
/// `m7b1_priest_he_105mm_shell_mp`.
const ARC_HOWITZER: ArtilleryArc = arc(29.0, 30.0, 0.1, 0.5, false);
/// `203mm_b-4_projectile_mp`.
const ARC_B4: ArtilleryArc = arc(35.0, 5.0, 0.05, 0.5, false);
/// `aef_105mm_sherman_tank_shell_mp`, `aef_m8a1_hmc_he_75mm_shell_angle_distance_fire_mp`.
const ARC_TANK_HOWITZER: ArtilleryArc = arc(29.0, 40.0, 0.2, 0.5, false);
/// `brummbar_150mm_he_shell_mp`.
const ARC_BRUMMBAR: ArtilleryArc = arc(29.0, 20.0, 0.2, 0.5, false);
/// `pak44_128mm_supporting_fire_shell_mp`.
const ARC_JAGDTIGER: ArtilleryArc = arc(100.0, 30.0, 0.2, 0.5, false);
/// `katyusha_rocket_mp`, `aef_calliope_rocket_mp`.
const ARC_KATYUSHA: ArtilleryArc = arc(29.0, 50.0, 0.1, 0.5, false);
/// `panzerwerfer_rocket_mp`.
const ARC_PANZERWERFER: ArtilleryArc = arc(20.0, 30.0, 0.2, 3.0, true);
/// `walking_stuka_rocket_mp`.
const ARC_WALKING_STUKA: ArtilleryArc = arc(25.0, 30.0, 0.2, 3.0, true);
/// `landmattress_rocket_mp`.
const ARC_LAND_MATTRESS: ArtilleryArc = arc(25.0, 30.0, 0.2, 3.0, false);
/// The Sturmtiger's 380 mm rocket: a slow, low lob (its retail projectile flies under its
/// own thrust, `acceleration` 1).
const ARC_STURMTIGER: ArtilleryArc = arc(25.0, 12.0, 0.1, 0.5, false);

/// The retail ballistics of a round fired by `name`, for one the world cannot tell the weapon of
/// (`arc_of_shell`): a kit barrage of the simulation's own, or a picture of one.
pub(crate) fn retail_arc(name: &str, munition: Munition) -> ArtilleryArc {
    let n = name.to_lowercase();
    let has = |k: &str| n.contains(k);
    if has("katyusha") || has("bm-13") || has("calliope") {
        ARC_KATYUSHA
    } else if has("panzerwerfer") || has("nebelwerfer") {
        ARC_PANZERWERFER
    } else if has("stuka zu fu") || has("walking stuka") {
        ARC_WALKING_STUKA
    } else if has("mattress") {
        ARC_LAND_MATTRESS
    } else if has("sturmtiger") {
        ARC_STURMTIGER
    } else if has("ig 18") || has("ig18") {
        ARC_LEIG
    } else if has("pack howitzer") {
        ARC_PACK_HOWITZER
    } else if has("b-4") || has("203mm") {
        ARC_B4
    } else if has("hm-38") || has("120mm") {
        ARC_MORTAR_120
    } else if has("brummb") {
        ARC_BRUMMBAR
    } else if has("jagdtiger") {
        ARC_JAGDTIGER
    } else if has("bulldozer") || has("m8a1") || has("zis-3") || has("su-76") {
        ARC_TANK_HOWITZER
    } else {
        match munition {
            Munition::Rocket | Munition::AircraftRocket => ARC_KATYUSHA,
            Munition::Rocket280 | Munition::Rocket380 => ARC_WALKING_STUKA,
            Munition::Artillery
            | Munition::HeavyArtillery
            | Munition::Railway
            | Munition::LightArtillery
            | Munition::Airburst => ARC_HOWITZER,
            _ => ARC_MORTAR,
        }
    }
}

/// The arc of the projectile round `g` is (`projectile_ext/speed`, `/acceleration`,
/// `/artillery/*`), when the world knows the weapon that fired it. A flare or a smoke pot that
/// hardly falls has none.
fn arc_of_shell(world: &SimWorld, g: &ActiveGrenade) -> Option<ArtilleryArc> {
    let weapon = world.shell_weapon(g.id)?;
    world.indirect_shell(weapon)?.arc.filter(|a| a.gravity >= ARC_MIN_GRAVITY)
}

/// The least a mortar bomb climbs over `dist` metres: a parabola's peak is a quarter of its
/// range times the tangent of its launch.
fn mortar_apex_m(dist: f32) -> f32 {
    dist * MORTAR_LAUNCH_MIN_DEG.to_radians().tan() / 4.0
}

/// Height (m) of the muzzle, tube or launch rail a round leaves.
fn muzzle_height_m(body: RoundBody, g: &ActiveGrenade) -> f32 {
    match body {
        RoundBody::MortarBomb if g.source_role.is_vehicle() || g.source_role == SquadRole::RocketArtillery => 2.2,
        RoundBody::MortarBomb => 1.1,
        RoundBody::LightShell => 1.3,
        RoundBody::HeavyShell => 1.9,
        RoundBody::SuperHeavyShell => 2.6,
        RoundBody::Rocket => 2.4,
        RoundBody::Bomb => 0.0,
    }
}

/// What a round is drawn as: its munition, then its crew for the finned bombs and the
/// 75 mm shells that share a burst with something else.
pub(crate) fn round_body(g: &ActiveGrenade, munition: Munition) -> RoundBody {
    use Munition as M;
    let n = g.source_name.to_lowercase();
    let has = |needles: &[&str]| needles.iter().any(|k| n.contains(k));
    if has(&["break supply", "stuka bombing strike"]) || munition.is_bomb() {
        return RoundBody::Bomb;
    }
    if has(&["stuka zu fu", "walking stuka", "mattress", "katyusha", "bm-13", "panzerwerfer", "nebelwerfer", "calliope", "sturmtiger"]) {
        return RoundBody::Rocket;
    }
    // The bulldozer Sherman's 105 mm howitzer bursts as `shell_light_artillery`.
    if has(&["bulldozer", "105mm"]) {
        return RoundBody::HeavyShell;
    }
    if has(&["pack howitzer", "ig 18", "ig18", "m8a1", "zis-3", "su-76", "stug", "light artillery barrage"]) {
        return RoundBody::LightShell;
    }
    if has(&["mortar", "hm-38", "grw", "250/7"]) {
        return RoundBody::MortarBomb;
    }
    match munition {
        M::Rocket | M::Rocket280 | M::Rocket380 | M::AircraftRocket => RoundBody::Rocket,
        M::Railway | M::HeavyArtillery => RoundBody::SuperHeavyShell,
        M::Mortar | M::MortarHeavy => RoundBody::MortarBomb,
        M::Shell75 | M::LightArtillery | M::StrafeCannon | M::StrafeGun => RoundBody::LightShell,
        _ => RoundBody::HeavyShell,
    }
}

/// The shell a gun's projectile is, by the bore in its retail name; `None` when it has none.
pub(crate) fn shell_of_bore(projectile: &str) -> Option<RoundBody> {
    Some(match crate::weapon_caliber_mm(projectile)? {
        mm if mm >= 200.0 => RoundBody::SuperHeavyShell,
        mm if mm >= crate::gun_shells::HEAVY_BORE_MM => RoundBody::HeavyShell,
        _ => RoundBody::LightShell,
    })
}

/// Whether a round comes from beyond the map: a commander card's, or one a squad on the
/// ground called for but did not fire (the Major's 105 mm guns, the Artillery Officer's
/// mortars, the Command Valentine's Sextons).
pub(crate) fn falls_from_offmap(g: &ActiveGrenade) -> bool {
    use poz2_sim::GrenadePayload as P;
    if !matches!(g.payload, P::Shell { .. } | P::IncendiaryShell | P::Blast) {
        return false;
    }
    if crate::is_offmap_artillery_shell(g) {
        return true;
    }
    if g.source_squad.is_none() || !matches!(g.payload, P::Shell { .. } | P::IncendiaryShell) {
        return false;
    }
    calls_from_offmap(g.source_role, g.source_mortar, &g.source_name)
}

/// Whether a squad's barrage is fired from beyond the map: riflemen and officers have no
/// tube of their own, and the Command Valentine only spots for the Sextons.
pub(crate) fn calls_from_offmap(role: SquadRole, mortar: bool, name: &str) -> bool {
    let caller =
        matches!(role, SquadRole::LineInfantry | SquadRole::EliteInfantry | SquadRole::Pioneer | SquadRole::Sniper);
    (caller && !mortar) || name.to_lowercase().contains("valentine")
}

impl RoundPlan {
    /// The flight of `g`, or `None` for something thrown (a grenade, a satchel).
    pub(crate) fn of(g: &ActiveGrenade) -> Option<Self> {
        Self::resting(g, None)
    }

    /// [`Self::of`] for a round known to lie on the ground for `rest` seconds before it bursts;
    /// `None` when nobody knows, and its fuse has to tell.
    pub(crate) fn resting(g: &ActiveGrenade, rest: Option<f32>) -> Option<Self> {
        Self::flown(g, rest, None)
    }

    /// [`Self::resting`] on the arc its retail projectile flies, when that is known.
    fn flown(g: &ActiveGrenade, rest: Option<f32>, arc: Option<ArtilleryArc>) -> Option<Self> {
        let munition = munition_of_round(g)?;
        let body = round_body(g, munition);
        Some(Self {
            flight: round_flight(g, munition, body, rest, arc),
            body,
            munition,
            start: (g.start_x, g.start_z),
            target: (g.target_x, g.target_z),
            fuse_total: g.fuse_total.max(0.05),
            from_tube: false,
            from_gun: false,
        })
    }

    /// [`Self::of`] with what only the world knows: an Anvil airburst is queued by name as
    /// one more 25-pounder shell, but it comes from beyond the map and bursts overhead. M86:
    /// and how long the retail weapon's delayed fuse leaves the round on the ground
    /// ([`SimWorld::shell_ground_secs`]): 3 s for the HM-38's, 2 s for the M1 81 mm's.
    pub(crate) fn in_world(world: &SimWorld, g: &ActiveGrenade) -> Option<Self> {
        let rest = world.shell_weapon(g.id).map(|_| world.shell_ground_secs(g.id));
        let mut plan = Self::flown(g, rest, arc_of_shell(world, g))?;
        if let Some(arc) = world.shell_arc(g.id).filter(|a| crate::is_tank_lob_shell(g, Some(a))) {
            // #132: by the projectile the gun fires, not by what its crew is called.
            plan.from_gun = true;
            plan.body = shell_of_bore(&arc.projectile_stem).unwrap_or(plan.body);
        }
        if is_anvil_airburst(world, g) {
            plan.munition = Munition::Airburst;
            plan.body = RoundBody::HeavyShell;
            plan.flight = offmap_flight(plan.fuse_total, Munition::Airburst);
        }
        Some(plan.out_of_the_tube(world, g))
    }

    /// PT-30 / PT-35: the same flight from the mouth of the mortar or infantry gun that fired
    /// `g`, while its crew stands where the round began.
    pub(crate) fn out_of_the_tube(mut self, world: &SimWorld, g: &ActiveGrenade) -> Self {
        if self.flight.offmap || world.shell_arc(g.id).is_some() {
            return self;
        }
        let gun = g
            .source_squad
            .and_then(|id| world.squads.get(&id))
            .filter(|sq| (sq.x - g.start_x).hypot(sq.z - g.start_z) < 2.0);
        if let Some((at, height)) = gun.and_then(crate::tube_muzzle_of) {
            self.start = at;
            self.flight.muzzle_m = height;
            self.from_tube = true;
        }
        self
    }

    /// The mouth of the tube a round leaves (ground point and height), when it is known.
    pub(crate) fn tube(&self) -> Option<((f32, f32), f32)> {
        self.from_tube.then_some((self.start, self.flight.muzzle_m))
    }

    /// An illumination round fired from `start` that pops `pop_m` over `target` after `secs`.
    pub(crate) fn flare(start: (f32, f32), target: (f32, f32), secs: f32, pop_m: f32) -> Self {
        let air = secs.max(0.05);
        Self {
            flight: RoundFlight {
                wait_secs: 0.0,
                air_secs: air,
                buried_secs: 0.0,
                muzzle_m: 1.3,
                apex_m: (FREE_FALL_MPS2 * air * air / 8.0).clamp(1.0, MAX_APEX_M),
                burst_m: pop_m,
                offmap: false,
            },
            body: RoundBody::MortarBomb,
            munition: Munition::Mortar,
            start,
            target,
            fuse_total: air,
            from_tube: false,
            from_gun: false,
        }
    }

    /// A round from beyond the map that comes down on `target` in `secs`, from the side of
    /// `start`, and bursts `burst_m` up.
    pub(crate) fn called(start: (f32, f32), target: (f32, f32), secs: f32, munition: Munition, burst_m: f32) -> Self {
        let fuse_total = secs.max(0.05);
        Self {
            flight: RoundFlight { burst_m, ..offmap_flight(fuse_total, munition) },
            body: RoundBody::HeavyShell,
            munition,
            start,
            target,
            fuse_total,
            from_tube: false,
            from_gun: false,
        }
    }

    /// Where the round is drawn `fuse_left` seconds before it bursts, and how far along its
    /// flight it is (0 at the muzzle, 1 on the ground).
    pub(crate) fn pose(&self, fuse_left: f32) -> (ShellPose, f32) {
        let f = &self.flight;
        let left = fuse_left.clamp(0.0, self.fuse_total);
        let prog = ((f.air_secs + f.buried_secs - left) / f.air_secs).clamp(0.0, 1.0);
        (self.pose_with_left(left), prog)
    }

    /// Seconds since the order at which the round leaves its tube or rail; `None` for an
    /// off-map round (nobody on the map fires it).
    pub(crate) fn launch_after_secs(&self) -> Option<f32> {
        (!self.flight.offmap).then_some(self.flight.wait_secs)
    }

    /// Drawn size of the body against its mesh (an 81 mm bomb, a 105 mm shell and a
    /// 500 lb bomb are 1).
    pub(crate) fn body_scale(&self) -> f32 {
        match (self.body, self.munition) {
            (RoundBody::MortarBomb, Munition::MortarHeavy | Munition::HeavyHe) => 1.4,
            (RoundBody::SuperHeavyShell, Munition::Railway) => 1.9,
            (RoundBody::SuperHeavyShell, _) => 1.5,
            // Larger than life, to be followed all the way.
            (RoundBody::Rocket, Munition::Rocket280 | Munition::Rocket380) => 1.35,
            (RoundBody::Bomb, Munition::Bomblet) => 0.35,
            (RoundBody::Bomb, Munition::Bomb) => 0.75,
            _ => 1.0,
        }
    }

    /// Where the round is `left` seconds before it bursts.
    fn pose_with_left(&self, left: f32) -> ShellPose {
        let f = &self.flight;
        let (dx, dz) = (self.target.0 - self.start.0, self.target.1 - self.start.1);
        if f.offmap {
            let r = left.clamp(0.0, f.air_secs);
            let len = dx.hypot(dz).max(1.0e-3);
            let (ux, uz) = (dx / len, dz / len);
            let (across, sink, fall) = offmap_fall(self.body, self.munition);
            return ShellPose {
                x: self.target.0 - ux * across * r,
                z: self.target.1 - uz * across * r,
                lift: f.burst_m + (sink * r - 0.5 * fall * r * r).max(0.0),
                visible: left <= f.air_secs,
                scale: 1.0,
            };
        }
        let flown = f.air_secs - (left - f.buried_secs);
        let p = (flown / f.air_secs).clamp(0.0, 1.0);
        ShellPose {
            x: self.start.0 + dx * p,
            z: self.start.1 + dz * p,
            lift: f.muzzle_m * (1.0 - p) + f.burst_m * p + 4.0 * f.apex_m * p * (1.0 - p),
            // In the tube before it is fired; gone once it has burst. A delayed fuse leaves it
            // lying where it fell, for all to see and run from.
            visible: flown >= 0.0 && (flown <= f.air_secs || f.buried_secs > 0.0),
            scale: 1.0,
        }
    }
}

/// How `g` spends its fuse, `rest` seconds of it on the ground if that is known, and how high it
/// goes: as its projectile's own `arc` does, or that of the like of it.
fn round_flight(
    g: &ActiveGrenade,
    munition: Munition,
    body: RoundBody,
    rest: Option<f32>,
    arc: Option<ArtilleryArc>,
) -> RoundFlight {
    let fuse = g.fuse_total.max(0.05);
    if falls_from_offmap(g) {
        return offmap_flight(fuse, munition);
    }
    let dist = (g.target_x - g.start_x).hypot(g.target_z - g.start_z);
    let ballistics = arc.unwrap_or_else(|| retail_arc(&g.source_name, munition));
    let kit = (dist / KIT_FLIGHT_MPS).clamp(KIT_FLIGHT_MIN_SECS, KIT_FLIGHT_MAX_SECS);
    // A delayed-fuse bomb lands on time and goes off later. Without its weapon's word for it, a
    // heavy bomb whose fuse is a second longer than its flight is taken for one.
    let rest = rest.unwrap_or_else(|| {
        let delayed = munition == Munition::HeavyHe
            && body == RoundBody::MortarBomb
            && (fuse - kit - DELAYED_FUSE_SECS).abs() < 0.05;
        if delayed { DELAYED_FUSE_SECS } else { 0.0 }
    });
    let (wait, air, buried) = if rest > 0.0 && rest < fuse {
        (0.0, fuse - rest, rest)
    } else {
        // An older barrage order queues every shell at once with a staggered fuse: each
        // one waits in the tube until its own flight is due.
        // PT-30: its whole flight. Held to 4 s, a pack howitzer's or le.IG 18's 8 s lob hid in
        // the tube for half of it and came into view high over its target.
        let natural = kit.max(ballistics.flight_secs(dist).min(MORTAR_FLIGHT_MAX_SECS));
        if fuse <= natural + 0.35 { (0.0, fuse, 0.0) } else { (fuse - natural, natural, 0.0) }
    };
    let peak = arc_apex_m(&ballistics, dist);
    let peak = if arc.is_some() { peak } else { peak.max(FREE_FALL_MPS2 * air * air / 8.0).min(MAX_APEX_M) };
    let peak = if body == RoundBody::MortarBomb { peak.max(mortar_apex_m(dist)) } else { peak };
    RoundFlight {
        wait_secs: wait,
        air_secs: air.max(0.05),
        buried_secs: buried,
        muzzle_m: muzzle_height_m(body, g),
        apex_m: peak.max(1.0),
        burst_m: 0.0,
        offmap: false,
    }
}

/// The last second or so of a round fired from beyond the map.
fn offmap_flight(fuse: f32, munition: Munition) -> RoundFlight {
    let air = OFFMAP_FALL_SECS.min(fuse);
    RoundFlight {
        wait_secs: fuse - air,
        air_secs: air,
        buried_secs: 0.0,
        muzzle_m: 0.0,
        apex_m: 0.0,
        burst_m: munition.spec().burst_m,
        offmap: true,
    }
}

/// Whether `g` is one of the Royal Artillery's Anvil airbursts. The sim queues them under the
/// base guns' own name, but from the headquarters itself: no gun stands there.
pub(crate) fn is_anvil_airburst(world: &SimWorld, g: &ActiveGrenade) -> bool {
    g.source_squad.is_none()
        && g.source_name == "25-Pounder Howitzer"
        && world
            .players
            .get(g.source_player as usize)
            .is_some_and(|p| (p.hq_x - g.start_x).abs() < 0.05 && (p.hq_z - g.start_z).abs() < 0.05)
}

/// `(ground speed, sink speed at the ground, fall)` of an off-map round (m/s, m/s, m/s^2):
/// howitzer shells come in at about 60 degrees, a dive-bomber's bomb steeper and the
/// railway gun's 7 t shell slower and heavier.
fn offmap_fall(body: RoundBody, munition: Munition) -> (f32, f32, f32) {
    match body {
        RoundBody::Bomb => (24.0, 74.0, 24.0),
        RoundBody::SuperHeavyShell => (40.0, 72.0, 15.0),
        RoundBody::Rocket => (52.0, 70.0, 22.0),
        RoundBody::MortarBomb => (20.0, 62.0, 25.0),
        _ if munition == Munition::Propaganda => (30.0, 60.0, 20.0),
        _ => (46.0, 82.0, 30.0),
    }
}

/// Where an indirect round is drawn with its fuse as it stands, what it is drawn as, and
/// how far along its flight it is.
#[cfg(test)]
pub(crate) fn round_pose(g: &ActiveGrenade) -> Option<(ShellPose, RoundBody, f32)> {
    let plan = RoundPlan::of(g)?;
    let (pose, prog) = plan.pose(g.fuse_remaining);
    Some((pose, plan.body, prog))
}

/// Points `gap_m` apart along the step a round took this frame, for the smoke it leaves.
/// `carry_m` is the distance flown since the last one, so the ribbon is as even at 30
/// frames a second as at 144 (a clock left one puff a frame, 6 m apart behind a fast
/// shell). A long step is thinned to `cap` points.
pub(crate) fn trail_points(from: Vec3, to: Vec3, gap_m: f32, carry_m: &mut f32, cap: usize) -> Vec<Vec3> {
    let step = to - from;
    let len = step.length();
    let gap = gap_m.max(0.05);
    if !len.is_finite() || len < 1.0e-5 || cap == 0 {
        return Vec::new();
    }
    let due = ((*carry_m + len) / gap).floor() as usize;
    if due > cap {
        *carry_m = 0.0;
        return (1..=cap).map(|k| from + step * (k as f32 / cap as f32)).collect();
    }
    let first = gap - *carry_m;
    *carry_m += len - due as f32 * gap;
    (0..due).map(|k| from + step * ((first + k as f32 * gap) / len).clamp(0.0, 1.0)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use poz2_sim::{GrenadePayload, SIM_DT};

    #[test]
    fn trail_puffs_are_evenly_spaced_at_any_frame_rate() {
        for fps in [24.0f32, 60.0, 144.0] {
            let speed = 95.0;
            let mut carry = 0.0;
            let mut all: Vec<f32> = Vec::new();
            for k in 0..(fps as usize) {
                let x = |i: usize| Vec3::X * (speed * i as f32 / fps);
                all.extend(trail_points(x(k), x(k + 1), 2.0, &mut carry, 12).iter().map(|p| p.x));
            }
            assert!((all.len() as f32 - speed / 2.0).abs() <= 1.0, "{fps} fps: {} puffs", all.len());
            for w in all.windows(2) {
                assert!((w[1] - w[0] - 2.0).abs() < 0.02, "{fps} fps: {} then {}", w[0], w[1]);
            }
        }
        let mut carry = 0.5;
        assert!(trail_points(Vec3::ZERO, Vec3::ZERO, 1.0, &mut carry, 8).is_empty(), "standing still");
        assert_eq!(trail_points(Vec3::ZERO, Vec3::X * 60.0, 1.0, &mut carry, 8).len(), 8, "a hitch is thinned");
    }

    fn round(name: &str, role: SquadRole, mortar: bool, to: (f32, f32), fuse: f32, r: u16, d: u16) -> ActiveGrenade {
        ActiveGrenade {
            id: 11,
            owner_team: 0,
            start_x: 0.0,
            start_z: 0.0,
            target_x: to.0,
            target_z: to.1,
            fuse_total: fuse,
            fuse_remaining: fuse,
            payload: GrenadePayload::Shell { radius_dm: r, damage: d },
            source_player: 0,
            source_name: name.to_string(),
            source_role: role,
            source_mortar: mortar,
            source_squad: Some(4),
        }
    }

    fn at(g: &ActiveGrenade, left: f32) -> (ShellPose, RoundBody, f32) {
        let mut h = g.clone();
        h.fuse_remaining = left;
        round_pose(&h).expect("an indirect round")
    }

    /// Every weapon a squad fires indirectly, with the sim's flight for the range.
    fn squad_rounds() -> Vec<ActiveGrenade> {
        use SquadRole as R;
        let kit = |d: f32| (d / 25.0).clamp(1.6, 4.0);
        let rocket = |d: f32| (d / 52.0).clamp(0.9, 2.4);
        let mut out = Vec::new();
        for d in [32.0f32, 58.0, 92.0] {
            for (name, role, mortar, r, dmg) in [
                ("GrW 34 Mortar Team", R::Mortar, true, 40, 80),
                ("PM-41 82mm Mortar Squad", R::Mortar, true, 40, 80),
                ("M21 Mortar Half-track", R::RocketArtillery, true, 40, 80),
                ("HM-38 120mm Mortar Squad", R::MachineGun, true, 60, 80),
                ("3-Inch Mortar Emplacement", R::Mortar, true, 40, 80),
                ("7.5cm le.IG 18 Infantry Support Gun", R::Mortar, true, 40, 80),
                ("M1 75mm Pack Howitzer", R::Mortar, true, 50, 80),
                ("10.5cm leFH 18 Artillery", R::Mortar, true, 80, 160),
                ("ML-20 152mm Gun-Howitzer", R::Mortar, true, 80, 200),
                ("B-4 203mm Howitzer", R::Mortar, true, 120, 400),
            ] {
                out.push(round(name, role, mortar, (d * 0.6, d * 0.8), kit(d), r, dmg));
            }
            for (name, r, dmg) in [
                ("BM-13 Katyusha Rocket Truck", 60, 80),
                ("Panzerwerfer 42 Multiple Rocket Launcher", 60, 80),
                ("SdKfz 251 \"Stuka zu Fuß\" Half-track", 55, 95),
                ("M4 Sherman Calliope", 50, 80),
                ("'Land Mattress' Multiple Rocket Launcher", 60, 80),
            ] {
                out.push(round(name, R::RocketArtillery, false, (d * 0.6, d * 0.8), rocket(d), r, dmg));
            }
        }
        out
    }

    /// A parabola: constant ground speed, constant fall, launched from the muzzle and
    /// landing on its target, in view from start to finish.
    #[test]
    fn every_squad_round_flies_one_visible_parabola() {
        for g in squad_rounds() {
            let n = 60;
            let poses: Vec<ShellPose> =
                (0..=n).map(|k| at(&g, g.fuse_total * (1.0 - k as f32 / n as f32)).0).collect();
            let name = &g.source_name;
            assert!(poses.iter().all(|p| p.visible), "{name}: hidden in flight");
            assert!((poses[0].x.hypot(poses[0].z)) < 0.01 && poses[0].lift > 0.9 && poses[0].lift < 3.0, "{name}");
            let end = poses[n];
            assert!((end.x - g.target_x).hypot(end.z - g.target_z) < 0.01 && end.lift < 0.05, "{name}");
            // Second difference of the height is the same all the way: one constant fall.
            let fall: Vec<f32> = poses.windows(3).map(|w| w[0].lift - 2.0 * w[1].lift + w[2].lift).collect();
            let (lo, hi) = fall.iter().fold((f32::MAX, f32::MIN), |(a, b), v| (a.min(*v), b.max(*v)));
            assert!(hi < 0.0, "{name}: always falling, {hi}");
            assert!((hi - lo).abs() < 0.02, "{name}: {lo}..{hi} is no parabola");
            let step: Vec<f32> = poses.windows(2).map(|w| (w[1].x - w[0].x).hypot(w[1].z - w[0].z)).collect();
            assert!(step.iter().all(|s| (s - step[0]).abs() < 0.02), "{name}: uneven ground speed");
        }
    }

    /// The peak of a round matches its retail projectile's, and the calibres differ.
    #[test]
    fn apexes_follow_the_retail_projectiles() {
        let peak = |name: &str| {
            let g = squad_rounds().into_iter().filter(|g| g.source_name.contains(name)).nth(1).unwrap();
            RoundPlan::of(&g).unwrap().flight.apex_m
        };
        let near = |name: &str, want: f32| {
            let p = peak(name);
            assert!((p - want).abs() < want * 0.12, "{name}: {p} m, retail {want} m at 58 m");
        };
        near("le.IG 18", 43.9);
        near("Pack Howitzer", 38.7);
        near("leFH 18", 13.3);
        near("Katyusha", 12.7);
        near("Panzerwerfer", 21.6);
        near("Land Mattress", 11.4);
        assert!(peak("Panzerwerfer") > 1.4 * peak("Katyusha"), "the Panzerwerfer lobs, the Katyusha skims");
    }

    /// #47: every mortar bomb goes up steeply at any range, and never lower than retail's does.
    #[test]
    fn issue47_squad_mortars_lob_high() {
        let mut seen = 0;
        for g in squad_rounds() {
            let plan = RoundPlan::of(&g).unwrap();
            if plan.body != RoundBody::MortarBomb {
                continue;
            }
            seen += 1;
            let dist = g.target_x.hypot(g.target_z);
            let climbs = (4.0 * plan.flight.apex_m / dist).atan().to_degrees();
            assert!((59.9..85.0).contains(&climbs), "{} at {dist} m leaves at {climbs} degrees", g.source_name);
            let retail = arc_apex_m(&retail_arc(&g.source_name, plan.munition), dist);
            assert!(plan.flight.apex_m >= retail - 1.0e-3, "{}: {} m, retail {retail}", g.source_name, plan.flight.apex_m);
        }
        assert!(seen >= 9, "{seen}");
    }

    /// A round queued with a long fuse waits in its tube, unseen, then flies.
    #[test]
    fn a_queued_shell_waits_in_the_tube() {
        let g = round("GrW 34 Mortar Team", SquadRole::Mortar, true, (30.0, 40.0), 9.0, 40, 80);
        let plan = RoundPlan::of(&g).unwrap();
        let f = plan.flight;
        assert!(f.wait_secs > 5.5 && f.air_secs < 3.0, "{f:?}");
        assert!((f.wait_secs + f.air_secs + f.buried_secs - 9.0).abs() < 1.0e-4);
        let waiting = at(&g, 9.0 - f.wait_secs * 0.5).0;
        assert!(!waiting.visible && waiting.x.hypot(waiting.z) < 0.01, "{waiting:?}");
        let flying = at(&g, f.air_secs * 0.5).0;
        assert!(flying.visible && flying.lift > 10.0, "{flying:?}");
        assert!((plan.launch_after_secs().unwrap() - f.wait_secs).abs() < 1.0e-6);
    }

    /// A delayed-fuse bomb lands a second before it goes off and lies in sight till then.
    #[test]
    fn a_delayed_fuse_bomb_lands_then_bursts() {
        let fuse = 73.0f32 / 25.0 + DELAYED_FUSE_SECS;
        let g = round("HM-38 120mm Mortar Squad", SquadRole::MachineGun, true, (73.0, 0.0), fuse, 50, 160);
        let RoundPlan { flight: f, body, .. } = RoundPlan::of(&g).unwrap();
        assert_eq!(body, RoundBody::MortarBomb);
        assert!((f.buried_secs - 1.0).abs() < 1.0e-6 && (f.air_secs - 2.92).abs() < 0.01, "{f:?}");
        let down = at(&g, 1.0 + 0.02).0;
        assert!(down.visible && down.lift < 1.6 && (down.x - 73.0).abs() < 1.0, "{down:?}");
        let lying = at(&g, 0.5).0;
        assert!(lying.visible && lying.lift < 0.01 && (lying.x - 73.0).abs() < 0.01, "{lying:?}");
    }

    /// M86: the weapon's own delay wins over the guess, whatever it is: a bomb with a 2 or 3 s
    /// fuse flies the rest of its time, not all but a second of it, and a round known to have
    /// no delay flies to its last moment.
    #[test]
    fn m86_a_round_rests_for_as_long_as_its_weapon_says() {
        for (name, role, rest) in [
            ("HM-38 120mm Mortar Squad", SquadRole::MachineGun, 3.0f32),
            ("M21 Mortar Half-track", SquadRole::RocketArtillery, 2.0),
        ] {
            let g = round(name, role, true, (60.0, 0.0), 2.5 + rest, 50, 160);
            let plan = RoundPlan::resting(&g, Some(rest)).unwrap();
            let f = plan.flight;
            assert!(f.wait_secs == 0.0 && (f.air_secs - 2.5).abs() < 1.0e-4 && f.buried_secs == rest, "{name}: {f:?}");
            let half_way = plan.pose(rest + 1.25);
            assert!(half_way.0.visible && half_way.0.lift > 5.0 && (half_way.0.x - 30.0).abs() < 0.01, "{name}");
            for k in 0..=20 {
                let (p, prog) = plan.pose(rest * k as f32 / 20.0);
                assert!(p.visible && p.lift.abs() < 0.01 && (p.x - 60.0).abs() < 0.01 && prog == 1.0, "{name}: {p:?}");
            }
        }
        let g = round("HM-38 120mm Mortar Squad", SquadRole::MachineGun, true, (73.0, 0.0), 73.0 / 25.0 + 1.0, 50, 160);
        assert_eq!(RoundPlan::of(&g).unwrap().flight.buried_secs, DELAYED_FUSE_SECS, "the guess");
        assert_eq!(RoundPlan::resting(&g, Some(0.0)).unwrap().flight.buried_secs, 0.0, "the weapon knows better");
    }

    /// An off-map shell comes down out of the sky in view for over a second, faster and
    /// faster, onto its target; it used to show for half a second on a straight line.
    #[test]
    fn offmap_shells_fall_on_a_curve_in_view() {
        let mut g = round("152mm Artillery Strike", SquadRole::LineInfantry, true, (0.0, 20.0), 6.92, 80, 200);
        g.source_squad = None;
        let plan = RoundPlan::of(&g).unwrap();
        let (f, body) = (plan.flight, plan.body);
        assert!(f.offmap && body == RoundBody::HeavyShell, "{f:?} {body:?}");
        assert!(!at(&g, 3.0).0.visible, "not in view yet");
        let mut last = f32::MAX;
        let mut speed = 0.0;
        for k in 0..=26 {
            let left = f.air_secs * (1.0 - k as f32 / 26.0);
            let p = at(&g, left).0;
            assert!(p.visible, "{left}");
            assert!(p.lift < last, "always falling");
            if last < f32::MAX {
                let v = last - p.lift;
                assert!(v > speed - 1.0e-3, "and faster: {v} after {speed}");
                speed = v;
            }
            last = p.lift;
        }
        let top = at(&g, f.air_secs).0;
        assert!(top.lift > 60.0 && top.z < -20.0, "from high over the caller's side: {top:?}");
        let end = at(&g, 0.0).0;
        assert!(end.lift < 0.01 && end.z == 20.0);
        assert_eq!(plan.launch_after_secs(), None, "no gun on the map fires it");
    }

    /// The step a round takes from one 60 Hz frame to the next never jumps, across sim ticks
    /// too: the drawn fuse runs on between them.
    #[test]
    fn rounds_step_evenly_from_frame_to_frame() {
        let frame = 1.0 / 60.0;
        for g in squad_rounds() {
            let mut prev: Option<ShellPose> = None;
            let mut steps: Vec<f32> = Vec::new();
            let mut t = 0.0f32;
            while t < g.fuse_total - frame {
                let ticks = (t / SIM_DT).floor();
                let mut h = g.clone();
                h.fuse_remaining = g.fuse_total - ticks * SIM_DT;
                let led = crate::ordnance_models::lead_grenade(&h, t - ticks * SIM_DT);
                let p = round_pose(&led).unwrap().0;
                if let Some(q) = prev {
                    steps.push(((p.x - q.x).powi(2) + (p.z - q.z).powi(2) + (p.lift - q.lift).powi(2)).sqrt());
                }
                prev = Some(p);
                t += frame;
            }
            assert!(steps.iter().all(|s| *s > 0.05), "{}: stood still for a frame", g.source_name);
            for w in steps.windows(2) {
                let jump = (w[1] - w[0]).abs();
                assert!(jump < 0.06 + 0.06 * w[0], "{}: step {} then {}", g.source_name, w[0], w[1]);
            }
        }
    }

    #[test]
    fn bodies_match_the_weapon() {
        use SquadRole as R;
        for (name, role, mortar, r, d, want) in [
            ("M21 Mortar Half-track", R::RocketArtillery, true, 40, 80, RoundBody::MortarBomb),
            ("10.5cm leFH 18 Artillery", R::Mortar, true, 80, 160, RoundBody::HeavyShell),
            ("7.5cm le.IG 18 Infantry Support Gun", R::Mortar, true, 40, 80, RoundBody::LightShell),
            ("M1 75mm Pack Howitzer", R::Mortar, true, 50, 80, RoundBody::LightShell),
            ("B-4 203mm Howitzer", R::Mortar, true, 120, 400, RoundBody::SuperHeavyShell),
            ("Sturmtiger", R::RocketArtillery, false, 140, 580, RoundBody::Rocket),
            ("SdKfz 251 \"Stuka zu Fuß\" Half-track", R::RocketArtillery, false, 100, 10, RoundBody::Rocket),
            ("SdKfz 250/7 Mortar Half-track", R::Halftrack, true, 40, 80, RoundBody::MortarBomb),
        ] {
            let g = round(name, role, mortar, (40.0, 40.0), 2.3, r, d);
            let m = munition_of_round(&g).unwrap();
            assert_eq!(round_body(&g, m), want, "{name}");
        }
    }
}
