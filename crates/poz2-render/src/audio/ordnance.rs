//! What indirect fire sounds like, from the order to the burst.
//!
//! JD: "make them graphically nice (match base game) and sound right and time them
//! correctly". What was wrong:
//!
//! - One frame's blasts made one sound: only the newest entry of `SimWorld::explosions`
//!   played, and only when the list had grown, so most of a barrage landed in silence.
//! - Every blast was one of two clips, split at a 5.5 m radius: an 81 mm bomb and a 75 mm
//!   shell sounded alike, and so did a 105 mm shell and the 80 cm railway gun.
//! - Rockets never launched. A barrage makes no `ShotEvent`, and the launch whoosh was left
//!   to one, so a Katyusha's sixteen rockets were a few screams.
//! - Rounds queued by one order all fired at the order, seconds before they left.
//! - A strike's guns opened at the click, five seconds before its plane arrived, each of its
//!   cannon rounds whistled in like a howitzer shell, and no commander strike, loitering
//!   patrol, paradrop or supply drop had an engine at all.
//!
//! Now each round is heard leaving when it leaves ([`voice_launches`]), coming down
//! ([`voice_incoming`]) and bursting as its own munition ([`voice_blasts`]), and each strike
//! plane is heard passing when it passes ([`voice_aircraft`]).
//!
//! The clips are the ones retail's own `.bsc` scripts name for each `fx_munition_name`
//! (`mortar_sml.bsc`, `artillery_impact.bsc`, `artillery_railway_impact.bsc`, ...), read off
//! the installed game on 2026-12-22; `m85_every_burst_clip_is_in_the_retail_script_of_its_munition`
//! checks every one against it, and `ordnance_audit` listens to every weapon and call-in.
//! No retail file is stored.

use super::*;
use crate::battle_fx::{self, StrikeOrdnanceKind, StrikeSnapshot};
use crate::ordnance_flight::RoundPlan;
use crate::munitions::{BlastWatch, Munition, RoundMemory};
use crate::recon_planes::{COMES_SECS, ReconKey, ReconKind, ReconWatch, WARNING_FLARE_GAP_SECS, warning_flare_spot};
use crate::rounds_in_flight::{STAND_IN_ROUND, loose_shells};
use poz2_sim::commanders::directional_air_strikes::{ActiveDirectionalStrike, AircraftKind};
use poz2_sim::construction::emplacement_abilities::{EmplacementRoundInFlight, RoundKind};
use poz2_sim::{ActiveGrenade, ExplosionEvent, KitImpact};

// ---------------------------------------------------------------------------------------
// The clips
// ---------------------------------------------------------------------------------------

/// `data/sound/wav/<path>.smf`.
macro_rules! wavs {
    ($($p:literal),+ $(,)?) => { &[$(concat!("data/sound/wav/", $p, ".smf")),+] };
}

/// One playlist of a retail impact script.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum OrdClip {
    /// `mortar_sml.bsc`, `mortar_lrg.bsc`, `panzerwerfer_impact.bsc`: the small sharp burst.
    GrenadeBody,
    /// `mortar_sml.bsc`: the 81 mm body.
    MediumBlast,
    /// `artillery_impact*.bsc`: the howitzer shell's close body.
    ArtilleryClose,
    /// The extra-large shell impact under every heavy burst.
    ShellXl,
    /// `medium_shell_impacts_dirt.bsc`: a 75 mm shell.
    ShellLarge,
    /// `shell_autocannon_impact_dirt.bsc`: a strafing round kicking up the ground.
    CannonDirt,
    /// `artillery_railway_impact.bsc`: the 80 cm gun's own recording.
    Railway,
    /// Its second layer, and a 500 lb bomb's: the wide stereo impact.
    StereoImpact,
    /// `he_shell_impacts.bsc`: heavy and hollow-charge HE.
    HeShell,
    /// `mortar_incediary.bsc`, `artillery_impact_incendiary.bsc`.
    Incendiary,
    /// `white_phosphorous_shell_impact.bsc`.
    Phosphorus,
    /// `explosions/artillery/airburst.bsc`.
    Airburst,
    /// `propaganda_explosion.bsc`: a leaflet shell opening.
    Leaflets,
    /// `small_explosion_dirt.bsc`: gravel pattering down.
    DirtSmall,
    /// `medium_shell_impacts_dirt.bsc`.
    DirtMedium,
    /// `large_explosion_dirt.bsc`.
    DirtLarge,
    /// `artillery_explosion_dirt.bsc`: heavy clods.
    DirtHeavy,
    /// The distant part of every artillery script.
    DistantBlast,
    /// Its low rumble.
    DistantRumble,
    /// `artillery_railway_incoming.bsc`: a super-heavy shell coming down.
    RailwayIncoming,
    /// `aef_sherman_smoke_mortar_fire_close.bsc`: the 2-inch smoke mortar in a tank's roof.
    SmokeMortar,
}

impl OrdClip {
    pub(crate) const ALL: [Self; 21] = [
        Self::GrenadeBody,
        Self::MediumBlast,
        Self::ArtilleryClose,
        Self::ShellXl,
        Self::ShellLarge,
        Self::CannonDirt,
        Self::Railway,
        Self::StereoImpact,
        Self::HeShell,
        Self::Incendiary,
        Self::Phosphorus,
        Self::Airburst,
        Self::Leaflets,
        Self::DirtSmall,
        Self::DirtMedium,
        Self::DirtLarge,
        Self::DirtHeavy,
        Self::DistantBlast,
        Self::DistantRumble,
        Self::RailwayIncoming,
        Self::SmokeMortar,
    ];

    /// The retail clips of this playlist and the most a bank keeps; none for a playlist
    /// another bank already holds ([`OrdnanceBank::pool`]).
    pub(crate) fn clips(self) -> (&'static [&'static str], usize) {
        match self {
            Self::GrenadeBody | Self::ArtilleryClose | Self::ShellXl | Self::StereoImpact | Self::DistantRumble => {
                (&[], 0)
            }
            Self::MediumBlast => (
                wavs![
                    "explosions/medium_explosions/medium_explosion_01",
                    "explosions/medium_explosions/medium_explosion_02",
                    "explosions/medium_explosions/medium_explosion_03",
                    "explosions/medium_explosions/medium_explosion_04",
                    "explosions/medium_explosions/medium_explosion_05",
                    "explosions/medium_explosions/medium_explosion_06",
                ],
                5,
            ),
            Self::ShellLarge => (
                wavs![
                    "impacts/shell_impact_layer/impact_shell_large",
                    "impacts/shell_impact_layer/impact_shell_large_1",
                    "impacts/shell_impact_layer/impact_shell_large_2",
                    "impacts/shell_impact_layer/impact_shell_large_3",
                    "impacts/shell_impact_layer/impact_shell_large_4",
                    "impacts/shell_impact_layer/impact_shell_large_5",
                ],
                4,
            ),
            Self::CannonDirt => (
                wavs![
                    "bullethits/dirt/bullet_dirt_large_01",
                    "bullethits/dirt/bullet_dirt_large_02",
                    "bullethits/dirt/bullet_dirt_large_03",
                    "bullethits/dirt/bullet_dirt_large_04",
                    "bullethits/dirt/bullet_dirt_large_05",
                ],
                5,
            ),
            Self::Railway => (wavs!["weapons/artillery/artillery_railway/dora_impact_01"], 1),
            Self::HeShell => (
                wavs![
                    "impacts/he_shell_impacts/he_shell_impacts_01",
                    "impacts/he_shell_impacts/he_shell_impacts_02",
                    "impacts/he_shell_impacts/he_shell_impacts_03",
                    "impacts/he_shell_impacts/he_shell_impacts_04",
                    "impacts/he_shell_impacts/he_shell_impacts_05",
                ],
                3,
            ),
            Self::Incendiary => (
                wavs![
                    "impacts/incendiary_artillery/incendiary_arty_01",
                    "impacts/incendiary_artillery/incendiary_arty_02",
                    "impacts/incendiary_artillery/incendiary_arty_03",
                    "impacts/incendiary_artillery/incendiary_arty_04",
                    "impacts/incendiary_artillery/incendiary_arty_05",
                    "impacts/incendiary_artillery/incendiary_arty_06",
                    "impacts/incendiary_artillery/incendiary_arty_07",
                ],
                4,
            ),
            Self::Phosphorus => (
                wavs![
                    "impacts/phosphorous_impacts/shells/white_phosphorous_impacts_01",
                    "impacts/phosphorous_impacts/shells/white_phosphorous_impacts_02",
                    "impacts/phosphorous_impacts/shells/white_phosphorous_impacts_03",
                    "impacts/phosphorous_impacts/shells/white_phosphorous_impacts_04",
                    "impacts/phosphorous_impacts/shells/white_phosphorous_impacts_05",
                    "impacts/phosphorous_impacts/shells/white_phosphorous_impacts_06",
                ],
                4,
            ),
            Self::Airburst => (
                wavs!["weapons/artilary/overwatch/overwatch_explo_1", "weapons/artilary/overwatch/overwatch_explo_2"],
                2,
            ),
            Self::Leaflets => (
                wavs![
                    "special_effects/booby_traps_explo/booby_trap_explo_03",
                    "special_effects/booby_traps_explo/booby_trap_explo_04",
                    "special_effects/booby_traps_explo/booby_trap_explo_05",
                    "special_effects/booby_traps_explo/booby_trap_explo_06",
                ],
                2,
            ),
            Self::DirtSmall => (
                wavs![
                    "explosions/explosion_material/gravel/debris_grvl_sml_2",
                    "explosions/explosion_material/gravel/debris_grvl_sml_3",
                    "explosions/explosion_material/gravel/debris_grvl_sml_4",
                    "explosions/explosion_material/gravel/debris_grvl_sml_5",
                    "explosions/explosion_material/gravel/debris_grvl_sml_6",
                ],
                4,
            ),
            Self::DirtMedium => (
                wavs![
                    "weapons/coh2_weapons_impacts_medium/dirt/imp_drt_med_01",
                    "weapons/coh2_weapons_impacts_medium/dirt/imp_drt_med_02",
                    "weapons/coh2_weapons_impacts_medium/dirt/imp_drt_med_03",
                    "weapons/coh2_weapons_impacts_medium/dirt/imp_drt_med_04",
                    "weapons/coh2_weapons_impacts_medium/dirt/imp_drt_med_05",
                    "weapons/coh2_weapons_impacts_medium/dirt/imp_drt_med_06",
                    "weapons/coh2_weapons_impacts_medium/dirt/imp_drt_med_07",
                ],
                4,
            ),
            Self::DirtLarge => (
                wavs![
                    "weapons/coh2_weapons_impacts_large/dirt/imp_drt_lrg_01",
                    "weapons/coh2_weapons_impacts_large/dirt/imp_drt_lrg_02",
                    "weapons/coh2_weapons_impacts_large/dirt/imp_drt_lrg_03",
                    "weapons/coh2_weapons_impacts_large/dirt/imp_drt_lrg_04",
                    "weapons/coh2_weapons_impacts_large/dirt/imp_drt_lrg_05",
                    "weapons/coh2_weapons_impacts_large/dirt/imp_drt_lrg_06",
                    "weapons/coh2_weapons_impacts_large/dirt/imp_drt_lrg_07",
                ],
                4,
            ),
            Self::DirtHeavy => (
                wavs![
                    "explosions/explosion_material/gravel/debris_grvl_lrg_1",
                    "explosions/explosion_material/gravel/debris_grvl_lrg_2",
                    "explosions/explosion_material/gravel/debris_grvl_lrg_3",
                    "explosions/explosion_material/gravel/debris_grvl_lrg_4",
                    "explosions/explosion_material/gravel/debris_grvl_lrg_5",
                ],
                4,
            ),
            Self::DistantBlast => (
                wavs![
                    "weapons/artillery/artilleryimpactmono/distant_explo_1",
                    "weapons/artillery/artilleryimpactmono/distant_explo_2",
                    "weapons/artillery/artilleryimpactmono/distant_explo_4",
                    "weapons/artillery/artilleryimpactmono/distant_explo_5",
                    "weapons/artillery/artilleryimpactmono/distant_explo_6",
                    "weapons/artillery/artilleryimpactmono/distant_explo_7",
                    "weapons/artillery/artilleryimpactmono/distant_explo_8",
                ],
                5,
            ),
            Self::RailwayIncoming => (
                wavs![
                    "weapons/artillery/artilery_railway_shell_incoming/railway_shell_incoming_mono",
                    "weapons/artillery/artilery_railway_shell_incoming/railway_artillery_dist_air",
                ],
                2,
            ),
            Self::SmokeMortar => (
                wavs!["weapons/mortars/smoke_mortar/smoke_mortar_fire_01", "weapons/mortars/smoke_mortar/smoke_mortar_fire_02"],
                2,
            ),
        }
    }
}

/// The decoded clips, one pool per [`OrdClip::ALL`].
#[derive(Default)]
pub(super) struct RawOrdnancePools(Vec<Vec<Vec<u8>>>);

impl RawOrdnancePools {
    pub(super) fn load(vfs: &Vfs) -> Self {
        Self(
            OrdClip::ALL
                .iter()
                .map(|c| {
                    let (paths, cap) = c.clips();
                    read_listed_clips(vfs, paths, cap)
                })
                .collect(),
        )
    }

    pub(super) fn clip_count(&self) -> usize {
        self.0.iter().map(Vec::len).sum()
    }

    pub(super) fn upload(&mut self, up: &mut impl FnMut(&mut Vec<Vec<u8>>) -> Vec<Handle<AudioSource>>) -> OrdnanceBank {
        OrdnanceBank(self.0.iter_mut().map(up).collect())
    }
}

#[derive(Default)]
pub(super) struct OrdnanceBank(Vec<Vec<Handle<AudioSource>>>);

/// The loaded clips of a playlist, wherever they are kept.
fn clip_pool(bank: &AudioBank, clip: OrdClip) -> &[Handle<AudioSource>] {
    match clip {
        OrdClip::GrenadeBody => &bank.explosion_grenade,
        OrdClip::ArtilleryClose => &bank.explosion_artillery,
        OrdClip::ShellXl => &bank.m66.mine_at_impact,
        OrdClip::StereoImpact => bank.m38.pool(M38Key::Scape(Scape::BombImpact)),
        OrdClip::DistantRumble => bank.m38.pool(M38Key::Scape(Scape::SeismicRumble)),
        _ => OrdClip::ALL
            .iter()
            .position(|c| *c == clip)
            .and_then(|i| bank.ordnance.0.get(i))
            .map_or(&[], Vec::as_slice),
    }
}

// ---------------------------------------------------------------------------------------
// Bursts
// ---------------------------------------------------------------------------------------

/// The sound of one munition's burst: the parts of its retail script heard close in, and
/// the distant part that takes over from them.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct BurstSound {
    /// `(playlist, gain)`, body first.
    pub near: &'static [(OrdClip, f32)],
    pub range: SoundRange,
    /// Gain of the distant layer once the burst is far off.
    pub far: f32,
}

/// The burst of `munition`. Gains are set from the clips' measured loudness, so each step up
/// in calibre is heard as one: `m85_every_burst_is_louder_than_the_calibre_below_it`.
pub(crate) fn burst_sound(munition: Munition) -> BurstSound {
    use Munition as M;
    use OrdClip as C;
    let (near, range, far): (&'static [(OrdClip, f32)], SoundRange, f32) = match munition {
        M::StrafeGun => (&[(C::CannonDirt, 0.46)], SoundRange::Near, 0.0),
        M::StrafeCannon => (&[(C::CannonDirt, 0.80)], SoundRange::Near, 0.0),
        M::Bomblet => (&[(C::GrenadeBody, 0.52), (C::DirtSmall, 0.60)], SoundRange::Medium, 0.0),
        M::Propaganda => (&[(C::Leaflets, 0.42)], SoundRange::Medium, 0.0),
        M::WhitePhosphorus => (&[(C::Phosphorus, 0.88), (C::DirtMedium, 0.32)], SoundRange::Medium, 0.30),
        M::Mortar => (
            &[(C::GrenadeBody, 0.62), (C::MediumBlast, 0.50), (C::DirtSmall, 0.62)],
            SoundRange::Medium,
            0.42,
        ),
        M::AircraftRocket => (
            &[(C::ShellXl, 0.34), (C::HeShell, 0.74), (C::DirtMedium, 0.42)],
            SoundRange::Medium,
            0.40,
        ),
        M::Shell75 => (&[(C::ShellLarge, 0.52), (C::DirtMedium, 0.42)], SoundRange::Medium, 0.46),
        M::Incendiary => (&[(C::Incendiary, 0.90), (C::GrenadeBody, 0.66)], SoundRange::Medium, 0.46),
        M::MortarHeavy => (
            &[(C::MediumBlast, 0.60), (C::GrenadeBody, 0.50), (C::DirtLarge, 0.36)],
            SoundRange::Far,
            0.55,
        ),
        M::LightArtillery => (
            &[(C::ArtilleryClose, 0.55), (C::ShellLarge, 0.42), (C::DirtMedium, 0.42)],
            SoundRange::Far,
            0.58,
        ),
        M::HeavyHe => (
            &[(C::ShellXl, 0.44), (C::HeShell, 0.80), (C::DirtLarge, 0.46)],
            SoundRange::Far,
            0.60,
        ),
        M::Rocket => (
            &[(C::ArtilleryClose, 0.70), (C::GrenadeBody, 0.50), (C::DirtLarge, 0.40)],
            SoundRange::Far,
            0.64,
        ),
        M::Airburst => (&[(C::Airburst, 0.72)], SoundRange::Far, 0.64),
        M::Artillery => (
            &[(C::ArtilleryClose, 0.80), (C::ShellXl, 0.42), (C::DirtLarge, 0.40)],
            SoundRange::Far,
            0.76,
        ),
        M::Rocket280 => (
            &[(C::Railway, 0.80), (C::StereoImpact, 0.74), (C::DirtHeavy, 0.85)],
            SoundRange::Far,
            0.90,
        ),
        M::HeavyArtillery => (
            &[(C::ArtilleryClose, 0.88), (C::ShellXl, 0.60), (C::DirtHeavy, 0.85)],
            SoundRange::Far,
            0.86,
        ),
        M::Bomb => (
            &[(C::ArtilleryClose, 0.84), (C::StereoImpact, 0.60), (C::DirtLarge, 0.42)],
            SoundRange::Far,
            0.88,
        ),
        M::Rocket380 => (
            &[(C::Railway, 0.86), (C::StereoImpact, 0.76), (C::ShellXl, 0.40), (C::DirtHeavy, 0.85)],
            SoundRange::Far,
            0.92,
        ),
        M::BombHeavy => (
            &[(C::Railway, 0.90), (C::StereoImpact, 0.80), (C::DirtLarge, 0.52)],
            SoundRange::Far,
            0.94,
        ),
        M::Railway => (
            &[(C::Railway, 0.96), (C::StereoImpact, 0.86), (C::ArtilleryClose, 0.70), (C::DirtHeavy, 0.90)],
            SoundRange::Far,
            0.96,
        ),
    };
    BurstSound { near, range, far }
}

/// Metres over which a burst turns from its close parts into the distant one.
const BURST_DISTANT_FADE_M: (f32, f32) = (45.0, 105.0);
/// Share of the close parts left once the burst is a distant one.
const BURST_CLOSE_LEFT: f32 = 0.30;

fn smooth(x: f32) -> f32 {
    let x = x.clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

/// `(close, distant)` gains of `burst` heard from `dist` metres: the close parts lead near
/// the camera, the retail distant boom from a hundred metres on.
pub(crate) fn burst_gains(burst: &BurstSound, dist: f32) -> (f32, f32) {
    let d = if dist.is_finite() { dist.max(0.0) } else { return (0.0, 0.0) };
    let away = smooth((d - BURST_DISTANT_FADE_M.0) / (BURST_DISTANT_FADE_M.1 - BURST_DISTANT_FADE_M.0));
    let close = range_gain(burst.range, d) * (1.0 - (1.0 - BURST_CLOSE_LEFT) * away);
    (close, range_gain(SoundRange::Far, d) * away * burst.far)
}

/// Most bursts begun in one frame, and how fast the allowance comes back. Retail caps its
/// explosion voices too; past about nine a second they only smear into noise.
const BURSTS_PER_FRAME: usize = 3;
const BURST_ALLOWANCE: f32 = 5.0;
const BURSTS_PER_SEC: f32 = 9.0;

/// Play the burst of `munition` at `(x, z)`. Whether anything sounded.
fn play_burst(
    commands: &mut Commands,
    director: &mut AudioDirector,
    bank: &AudioBank,
    ear: CameraEar,
    munition: Munition,
    (x, z): (f32, f32),
) -> bool {
    let sound = burst_sound(munition);
    let dist = ear.distance(x, z);
    let (close, distant) = burst_gains(&sound, dist);
    let pan = ear.bearing(x, z);
    let mut played = false;
    if close > INAUDIBLE_GAIN {
        for &(clip, gain) in sound.near {
            let pool = clip_pool(bank, clip);
            if !pool.is_empty() {
                let h = director.pick(pool);
                play_at(commands, h, close * gain, pan);
                played = true;
            }
        }
        if !played {
            // An install without this script's clips keeps the two old banks.
            let heavy = munition.spec().scale >= 1.4;
            let (pool, gain) = if heavy {
                (&bank.explosion_artillery, MIX_EXPLOSION_HEAVY_GAIN)
            } else {
                (&bank.explosion_grenade, MIX_EXPLOSION_GAIN)
            };
            let h = director.pick(pool);
            played = h.is_some();
            play_at(commands, h, close * gain, pan);
        }
    }
    if distant > INAUDIBLE_GAIN {
        let pool = clip_pool(bank, OrdClip::DistantBlast);
        if !pool.is_empty() {
            let h = director.pick(pool);
            play_at(commands, h, distant, pan);
            played = true;
        }
        if munition.spec().scale >= 2.3 {
            let h = director.pick(clip_pool(bank, OrdClip::DistantRumble));
            play_at(commands, h, distant * MIX_SEISMIC_GAIN, pan);
        }
    }
    played
}

/// What the director remembers of rounds, blasts and planes between frames (M85).
#[derive(Default)]
pub(super) struct OrdnanceEar {
    /// Rounds in the air and just landed, for what each blast was.
    rounds: RoundMemory,
    blasts: BlastWatch,
    heard_at: f32,
    allowance: f32,
    /// Rounds not heard leaving yet, and seconds after their order they do.
    waiting: HashMap<u32, f32>,
    /// Rounds not heard coming down yet.
    incoming: HashMap<u32, IncomingCue>,
    /// Smoke and flare shells of kit barrages on their way, by squad and landing point.
    kit: HashMap<(u32, u32, u32), KitHeard>,
    /// Propaganda shells and called-in screens on their way, by landing point.
    loose: HashMap<(u32, u32), LooseHeard>,
    /// Mortar pits' shells in the air, by pit and landing point.
    pit: HashMap<(u32, u32, u32), PitHeard>,
    /// Strikes in the air: which of [`strike_cues`] have been played.
    strikes: HashMap<u32, u8>,
    /// Patrolling planes: whether each has been heard coming (the first of them is), and
    /// seconds into the patrol of its next pass.
    patrols: HashMap<(u32, usize), (bool, f32)>,
    /// Passes each patrolling bomber had left when its last stick was heard falling.
    falling: HashMap<(u32, usize), u8>,
    /// Clock until which a patrol's guns are already heard.
    guns_until: HashMap<u32, f32>,
    /// Paratroop drops by squad: parachutes heard opening.
    sticks: HashMap<u32, usize>,
    /// Supply crates: whether each has landed.
    crates: HashMap<u32, bool>,
    /// Reconnaissance calls under way.
    recon: ReconWatch,
    /// Seconds into each one it was last looked at, and at which its plane is next heard
    /// coming round or its next flare opens.
    recon_due: HashMap<ReconKey, (f32, f32)>,
    /// Active sim-flown recon aircraft (`SimWorld::recon_flight`): next audio clock at which
    /// each plane's engine pass-by is heard.
    recon_flights: HashMap<u32, f32>,
    /// Clock at which each of the last two mortar whines started ([`whine_allowed`]).
    whines: [Option<f32>; 2],
}

/// Seconds between the starts of two mortar whines.
pub(crate) const WHINE_GAP_SECS: f32 = 0.35;

/// Whether one more mortar whine may start at `clock`: two at once at most, and not on top
/// of each other, so a mixed salvo never piles up into a roar.
pub(crate) fn whine_allowed(last: &mut [Option<f32>; 2], clock: f32) -> bool {
    let since = |t: Option<f32>| t.map_or(f32::MAX, |t| if clock < t { f32::MAX } else { clock - t });
    if since(last[1]) < WHINE_GAP_SECS || since(last[0]) < INCOMING_WHISTLE_LEAD_SECS {
        return false;
    }
    *last = [last[1], Some(clock)];
    true
}

/// A smoke or flare shell of a kit barrage on its way.
struct KitHeard {
    /// Its whistle, until it has been heard.
    cue: Option<IncomingCue>,
    flare: bool,
}

/// A shell the sim keeps only as a place and a time ([`loose_shells`]).
struct LooseHeard {
    munition: Munition,
    /// The report of the guns, and the shriek, have been heard.
    report: bool,
    shriek: bool,
    /// Seconds it had left when last seen.
    due: f32,
}

/// A mortar pit's shell coming down ([`SimWorld::emplacement_rounds_in_flight`]).
struct PitHeard {
    kind: RoundKind,
    /// The whine it still has to make.
    whine: Option<IncomingVoice>,
    /// Seconds it had left when last seen.
    due: f32,
}

/// What a pit's round is heard as on its way down; a Bofors round is too fast to be heard.
fn pit_voice(kind: RoundKind) -> Option<IncomingVoice> {
    match kind {
        RoundKind::MortarHe | RoundKind::MortarHeavyHe | RoundKind::MortarAutoHe => Some(IncomingVoice::Mortar),
        RoundKind::MortarSmoke | RoundKind::MortarPhosphorus => Some(IncomingVoice::Smoke),
        RoundKind::BoforsSuppressive | RoundKind::TankSmoke => None,
    }
}

/// A shell gone from the sky with more than this to fly (seconds) was skipped over in a replay,
/// not heard to land. Two seconds pass in one frame at the highest speed.
const LANDED_WITHIN_SECS: f32 = 2.0;

impl OrdnanceEar {
    /// Learn the world without a sound (a muted game), so unmuting does not replay it.
    pub(super) fn learn(&mut self, world: &SimWorld, clock: f32) {
        self.rounds.track(world, clock - self.heard_at);
        self.heard_at = clock;
        self.blasts.fresh_floor(world.tick);
        self.waiting.clear();
        self.incoming.clear();
        self.kit = world
            .m23
            .impacts
            .iter()
            .map(|i| (kit_key(i), KitHeard { cue: None, flare: i.archetype == poz2_sim::AbilityArchetype::BarrageFlare }))
            .collect();
        self.loose = loose_shells(world)
            .iter()
            .map(|s| (s.key(), LooseHeard { munition: s.munition, report: true, shriek: true, due: s.secs }))
            .collect();
        self.pit = world
            .emplacement_rounds_in_flight()
            .map(|r| (pit_key(&r), PitHeard { kind: r.kind, whine: None, due: r.secs_left }))
            .collect();
        self.strikes = world.active_directional_strikes().iter().map(|s| (s.id, u8::MAX)).collect();
        self.sticks = world.active_paratrooper_drops().iter().map(|d| (d.squad_id, usize::MAX)).collect();
        self.crates = world.supply_crates.iter().map(|c| (c.id, c.fall_remaining <= 0.0)).collect();
        self.recon.update(world);
        self.recon_due =
            self.recon.calls().iter().map(|c| (c.key, (c.elapsed(), c.elapsed() + recon_gap_secs(c.kind)))).collect();
        self.recon_flights = world
            .active_aircraft
            .iter()
            .filter(|a| world.recon_flight(a.id).is_some())
            .map(|a| (a.id, clock + PATROL_PASS_SECS))
            .collect();
    }

    /// Whether another burst may start now.
    fn afford(&mut self) -> bool {
        if self.allowance < 1.0 {
            return false;
        }
        self.allowance -= 1.0;
        true
    }
}

/// How hard a burst pushes the music toward combat.
fn burst_punch(munition: Munition) -> f32 {
    (0.12 + 0.07 * munition.spec().scale).min(0.42)
}

/// Every blast that is new since the last look, each once and as what it was: an indirect
/// round as its munition, a satchel, grenade or mine as its own retail bank, anything else
/// (a tank's shell) by its size. `mines` went off this frame; `voiced_mines` have sounded.
pub(super) fn voice_blasts(
    commands: &mut Commands,
    director: &mut AudioDirector,
    bank: &AudioBank,
    sim: &SimResource,
    ear: CameraEar,
    mines: usize,
    voiced_mines: &[(f32, f32)],
) {
    let world = &sim.world;
    let clock = director.clock;
    let dt = (clock - director.ordnance.heard_at).max(0.0);
    director.ordnance.heard_at = clock;
    director.ordnance.allowance = (director.ordnance.allowance + dt * BURSTS_PER_SEC).min(BURST_ALLOWANCE);
    director.ordnance.rounds.track(world, dt);
    let Some(floor) = director.ordnance.blasts.fresh_floor(world.tick) else {
        return;
    };
    let mut fresh: Vec<(f32, ExplosionEvent, Option<Munition>)> = world
        .explosions
        .iter()
        .filter(|e| e.remaining_secs >= floor)
        .map(|e| {
            let munition = director.ordnance.rounds.munition_at(world, e.x, e.z);
            let dist = ear.distance(e.x, e.z);
            let loud = match munition {
                Some(m) => {
                    let (close, distant) = burst_gains(&burst_sound(m), dist);
                    (close + distant) * (0.4 + m.spec().scale)
                }
                None => range_gain(blast_range(e.radius), dist) * (0.4 + e.radius * 0.25),
            };
            (loud, *e, munition)
        })
        .collect();
    fresh.sort_by(|a, b| b.0.total_cmp(&a.0));
    let mut begun = 0usize;
    for (_, ex, munition) in fresh {
        let Spot { gain: atten, pan } = ear.locate(blast_range(ex.radius), ex.x, ex.z);
        if atten >= 0.15 || explosion_near_us(sim, ex.x, ex.z) {
            let punch = munition.map_or(if ex.radius >= 5.5 { 0.30 } else { 0.18 }, burst_punch);
            bump_combat(director, punch);
        }
        if munition.is_none() && crate::explosion_is_incendiary_splash(world, ex.x, ex.z) {
            if director.molotov_cd <= 0.0 {
                let g = director.pick(&bank.m21.molotov_glass);
                play_at(commands, g, atten * 0.78, pan);
                let b = director.pick(&bank.m21.molotov_burst);
                play_at(commands, b, atten * 0.6, pan);
                director.molotov_cd = 0.15;
            }
            continue;
        }
        // BUG-248a: the mine's own retail blast already played.
        if munition.is_none() && voiced_mines.iter().any(|&(mx, mz)| (mx - ex.x).hypot(mz - ex.z) < 4.0) {
            continue;
        }
        if begun >= BURSTS_PER_FRAME || !director.ordnance.afford() {
            continue;
        }
        if let Some(m) = munition {
            if play_burst(commands, director, bank, ear, m, (ex.x, ex.z)) {
                begun += 1;
            }
            continue;
        }
        begun += 1;
        // M38: a satchel, bundle or frag grenade bursts with its own bank. A mine the ticker
        // scan could not voice keeps the M38 mine bank.
        let mine = mines > 0 && voiced_mines.is_empty();
        let kind = m38_explosive_at(director, mine, ex.x, ex.z)
            .filter(|k| !bank.m38.pool(M38Key::Weapon(*k)).is_empty());
        play_scape_blast_layers(commands, director, bank, ear, &ex, kind == Some(WeaponSound::Satchel));
        if let Some(kind) = kind {
            let h = director.pick(bank.m38.pool(M38Key::Weapon(kind)));
            play_at(commands, h, atten * explosive_gain(kind), pan);
            if matches!(kind, WeaponSound::Satchel | WeaponSound::Mine) {
                let body = director.pick(&bank.explosion_artillery);
                play_at(commands, body, atten * MIX_EXPLOSION_GAIN * 0.8, pan);
            }
        } else {
            let (pool, gain) = if ex.radius >= 5.5 {
                (&bank.explosion_artillery, MIX_EXPLOSION_HEAVY_GAIN)
            } else {
                (&bank.explosion_grenade, MIX_EXPLOSION_GAIN)
            };
            let h = director.pick(pool);
            play_at(commands, h, atten * gain, pan);
        }
        director.explosion_cd = 0.18;
    }
}

/// How far a blast of no known munition carries.
fn blast_range(radius: f32) -> SoundRange {
    if radius >= 5.5 { SoundRange::Far } else { SoundRange::Medium }
}

// ---------------------------------------------------------------------------------------
// Launches
// ---------------------------------------------------------------------------------------

/// Seconds the guns beyond the map are heard before their shell lands: the report, then the
/// shriek ([`INCOMING_WHISTLE_LEAD_SECS`]), then the burst.
pub(crate) const OFFMAP_REPORT_LEAD_SECS: f32 = 2.6;

/// Seconds after its order that `g` is heard leaving its tube, its rail, a wing or the guns
/// beyond the map; `None` for what a plane drops or fires, which is heard as the plane.
pub(crate) fn launch_due_secs(world: &SimWorld, g: &ActiveGrenade) -> Option<f32> {
    let Some(plan) = RoundPlan::in_world(world, g) else {
        return Some(0.0);
    };
    match plan.munition {
        Munition::AircraftRocket => Some((g.fuse_total - battle_fx::air_rocket_secs(world, g)).max(0.0)),
        m if m.is_aircraft_ordnance() => None,
        _ if battle_fx::is_air_strike_round(world, g) => None,
        _ => Some(match plan.launch_after_secs() {
            Some(due) => due,
            None => (g.fuse_total - OFFMAP_REPORT_LEAD_SECS).max(0.0),
        }),
    }
}

/// Whether `shot` is the order of a barrage whose rounds are each heard as they leave. The
/// sim notes one shot per round at the order, all at once.
pub(super) fn is_barrage_order(world: &SimWorld, seen: &HashSet<u32>, shot: &ShotEvent, shooter: Option<u32>) -> bool {
    shot.is_cannon
        && shooter.is_some()
        && world.grenades.iter().any(|g| {
            g.source_squad == shooter
                && !seen.contains(&g.id)
                && (g.start_x, g.start_z) == shot.from
                && (g.target_x, g.target_z) == shot.to
                && (is_rocket_salvo(g)
                    || tube_artillery_sound(g).is_some()
                    || matches!(tube_of(world, g, Faction::Soviet), Tube::Gun(_)))
        })
}

/// The tube a lobbed round leaves.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Tube {
    /// A mortar with a bank of its own.
    Mortar(WeaponSound),
    /// A light howitzer, or a tank's own gun lobbing smoke.
    Gun(WeaponSound),
    /// The 2-inch smoke mortar in a Sherman's turret roof.
    SmokeMortar,
    Unknown,
}

/// What `g` leaves. The le.IG 18, the pack howitzer and every tank's smoke shells used to
/// thump like a Soviet 120 mm mortar.
pub(crate) fn tube_of(world: &SimWorld, g: &ActiveGrenade, faction: Faction) -> Tube {
    if let Some(s) = g.source_squad.and_then(|id| world.squads.get(&id)) {
        if g.id == STAND_IN_ROUND && s.role.is_vehicle() && s.retail_squad.contains("sherman") {
            return Tube::SmokeMortar;
        }
        if let Some(r) = weapon_route_for_stem(&s.weapon.weapon_stem, faction, &s.retail_squad)
            && r.family.is_cannon()
        {
            return Tube::Gun(r.sound);
        }
    }
    mortar_launch_sound(world, g, faction).map_or(Tube::Unknown, Tube::Mortar)
}

/// A light howitzer's report against a 105 mm's ([`MIX_HOWITZER_LAUNCH_GAIN`]).
const LIGHT_HOWITZER_SHARE: f32 = 0.85;

/// The guns beyond the map: far behind the line, so heard everywhere, louder near the target
/// they are ranging on.
pub(super) fn offmap_report(
    commands: &mut Commands,
    director: &mut AudioDirector,
    bank: &AudioBank,
    ear: CameraEar,
    railway: bool,
    (x, z): (f32, f32),
) {
    let clock = director.clock;
    if !director.scape.gate(ScapeGate::Offmap, clock) {
        return;
    }
    let pool = |s: Scape| bank.m38.pool(M38Key::Scape(s));
    let boom = if railway { or_pool(pool(Scape::RailwayBoom), pool(Scape::OffmapBoom)) } else { pool(Scape::OffmapBoom) };
    let at = ear.locate(SoundRange::Far, x, z);
    let h = director.pick(boom);
    play_at(commands, h, (0.45 + 0.55 * at.gain) * MIX_OFFMAP_BOOM_GAIN, at.pan);
}

/// Rounds new in the air, and every round leaving its tube, rail or battery this frame.
pub(super) fn voice_launches(
    commands: &mut Commands,
    director: &mut AudioDirector,
    bank: &AudioBank,
    sim: &SimResource,
    ear: CameraEar,
) {
    let world = &sim.world;
    for g in &world.grenades {
        if director.seen_grenade_ids.contains(&g.id) {
            continue;
        }
        // M58 R5: a howitzer tank's lob is its main gun's report, not a mortar thump.
        // BUG-172: a ZiS-3 HE barrage shell is the gun's report too, not a mortar thump.
        if field_gun_launch_timing(world, g).is_some() {
            // The report plays when the shell leaves the barrel, not now.
            director.pending_field_launch.insert(g.id);
        } else if let Some(due) = launch_due_secs(world, g) {
            director.ordnance.waiting.insert(g.id, due);
        }
        if let Some(cue) = incoming_cue(sim, g) {
            director.ordnance.incoming.insert(g.id, cue);
        }
    }
    director.seen_grenade_ids = world.grenades.iter().map(|g| g.id).collect();
    if !director.ordnance.waiting.is_empty() {
        let mut waiting = std::mem::take(&mut director.ordnance.waiting);
        waiting.retain(|id, _| director.seen_grenade_ids.contains(id));
        for g in &world.grenades {
            let Some(&due) = waiting.get(&g.id) else { continue };
            if g.fuse_total - g.fuse_remaining + 1.0e-3 >= due {
                waiting.remove(&g.id);
                voice_launch(commands, director, bank, sim, ear, g);
            }
        }
        director.ordnance.waiting = waiting;
    }

    // A kit barrage's smoke and flare shells are no grenades of the sim.
    let mut kit = std::mem::take(&mut director.ordnance.kit);
    kit.retain(|k, h| {
        let flying = world.m23.impacts.iter().any(|i| kit_key(i) == *k);
        if !flying && h.flare {
            // It opens, and burns as it sinks under its parachute.
            let (x, z) = (f32::from_bits(k.1), f32::from_bits(k.2));
            play_scape_cue(commands, director, bank, ear, ScapeCue::Flare { x, z });
        }
        flying
    });
    for imp in &world.m23.impacts {
        let flare = imp.archetype == poz2_sim::AbilityArchetype::BarrageFlare;
        if !flare && imp.archetype != poz2_sim::AbilityArchetype::BarrageSmoke {
            continue;
        }
        let heard = kit.entry(kit_key(imp)).or_insert_with(|| {
            let (round, plan) = crate::rounds_in_flight::kit_round(world, imp);
            if flare {
                voice_flare(commands, director, bank, sim, ear, &round, plan.flight.offmap);
                // It opens high overhead: nothing comes down.
                return KitHeard { cue: None, flare };
            }
            voice_launch(commands, director, bank, sim, ear, &round);
            // A smoke shell, whatever round stands in for it.
            let cue = incoming_cue(sim, &round).map(|c| IncomingCue { voice: IncomingVoice::Smoke, ..c });
            KitHeard { cue, flare }
        });
        // Its whistle, by the seconds it has left.
        if let Some(c) = heard.cue
            && imp.secs <= c.lands - c.at
        {
            heard.cue = None;
            play_incoming(commands, director, bank, ear, c.voice, (imp.x, imp.z), imp.secs);
        }
    }
    director.ordnance.kit = kit;
    voice_loose_shells(commands, director, bank, sim, ear);
    voice_pit_rounds(commands, director, bank, sim, ear);
}

/// An illumination round going up: the guns beyond the map for a tank's
/// (`artillery_flare_offmap_fire.bsc`), a mortar's tube, or an infantryman's flare pistol.
fn voice_flare(
    commands: &mut Commands,
    director: &mut AudioDirector,
    bank: &AudioBank,
    sim: &SimResource,
    ear: CameraEar,
    g: &ActiveGrenade,
    offmap: bool,
) {
    if offmap {
        offmap_report(commands, director, bank, ear, false, (g.target_x, g.target_z));
    } else if g.source_mortar {
        voice_launch(commands, director, bank, sim, ear, g);
    } else {
        let at = ear.locate(SoundRange::Medium, g.start_x, g.start_z);
        let h = director.pick(bank.m38.pool(M38Key::Scape(Scape::FlareLaunch)));
        play_at(commands, h, at.gain * MIX_FLARE_POP_GAIN, at.pan);
    }
}

/// Propaganda shells and called-in screens: the guns' report, the shriek, and what the sim
/// leaves no explosion for, a leaflet shell opening and a phosphorus one bursting (#54). A
/// smoke shell is heard by its cloud.
fn voice_loose_shells(
    commands: &mut Commands,
    director: &mut AudioDirector,
    bank: &AudioBank,
    sim: &SimResource,
    ear: CameraEar,
) {
    let shells = loose_shells(&sim.world);
    let mut heard = std::mem::take(&mut director.ordnance.loose);
    heard.retain(|key, h| {
        let flying = shells.iter().any(|s| s.key() == *key);
        if !flying
            && h.due <= LANDED_WITHIN_SECS
            && matches!(h.munition, Munition::Propaganda | Munition::WhitePhosphorus)
        {
            let at = (f32::from_bits(key.0), f32::from_bits(key.1));
            play_burst(commands, director, bank, ear, h.munition, at);
        }
        flying
    });
    for s in &shells {
        let h = heard
            .entry(s.key())
            .or_insert(LooseHeard { munition: s.munition, report: false, shriek: false, due: s.secs });
        h.due = s.secs;
        if !h.report && s.secs <= OFFMAP_REPORT_LEAD_SECS {
            h.report = true;
            offmap_report(commands, director, bank, ear, false, (s.x, s.z));
        }
        if !h.shriek && s.secs <= IncomingVoice::Artillery.lead_secs() {
            h.shriek = true;
            // A smoke screen's shell is the one loose shell that comes as plain artillery.
            let voice =
                if s.munition == Munition::Artillery { IncomingVoice::Smoke } else { IncomingVoice::Artillery };
            play_incoming(commands, director, bank, ear, voice, (s.x, s.z), s.secs);
        }
    }
    director.ordnance.loose = heard;
}

/// The shells of the British mortar pits (#54): each one's whine as it comes down, and the burst
/// of a phosphorus shell, which has no blast. A high-explosive shell bursts with its explosion
/// ([`voice_blasts`], which knows it by [`RoundMemory`]), and each one's report is the shot the
/// simulation shows.
fn voice_pit_rounds(
    commands: &mut Commands,
    director: &mut AudioDirector,
    bank: &AudioBank,
    sim: &SimResource,
    ear: CameraEar,
) {
    let mut heard = std::mem::take(&mut director.ordnance.pit);
    let flying: HashSet<_> = sim.world.emplacement_rounds_in_flight().map(|r| pit_key(&r)).collect();
    heard.retain(|key, h| {
        let up = flying.contains(key);
        if !up && h.kind == RoundKind::MortarPhosphorus && h.due <= LANDED_WITHIN_SECS {
            let at = (f32::from_bits(key.1), f32::from_bits(key.2));
            play_burst(commands, director, bank, ear, Munition::WhitePhosphorus, at);
        }
        up
    });
    for r in sim.world.emplacement_rounds_in_flight() {
        let new = PitHeard { kind: r.kind, whine: pit_voice(r.kind), due: r.secs_left };
        let h = heard.entry(pit_key(&r)).or_insert(new);
        h.due = r.secs_left;
        if let Some(voice) = h.whine
            && r.secs_left <= voice.lead_secs()
        {
            h.whine = None;
            play_incoming(commands, director, bank, ear, voice, r.at, r.secs_left);
        }
    }
    director.ordnance.pit = heard;
}

/// Two shells of one pit land on two spots.
fn pit_key(r: &EmplacementRoundInFlight) -> (u32, u32, u32) {
    (r.defense_id, r.at.0.to_bits(), r.at.1.to_bits())
}

/// ZiS-3, AT-gun and howitzer-tank barrage shells: a loud gun report the moment each one
/// leaves the barrel, and a short incoming whistle over the target.
pub(super) fn voice_field_guns(
    commands: &mut Commands,
    director: &mut AudioDirector,
    bank: &AudioBank,
    sim: &SimResource,
    ear: CameraEar,
) {
    if director.pending_field_launch.is_empty() {
        return;
    }
    let mut fired: Vec<u32> = Vec::new();
    for g in &sim.world.grenades {
        if !director.pending_field_launch.contains(&g.id) {
            continue;
        }
        let Some((launch_at, flight)) = field_gun_launch_timing(&sim.world, g) else {
            continue;
        };
        if g.fuse_total - g.fuse_remaining + 1.0e-3 < launch_at {
            continue;
        }
        fired.push(g.id);
        let at = ear.locate(SoundRange::Medium, g.start_x, g.start_z);
        let faction = faction_for_shot(sim, g.owner_team, Some(g.source_player));
        let dist = ear.distance(g.start_x, g.start_z);
        // M85: a tank's lob is its own gun's report (`Tube::Gun`), a towed gun's its AT bank.
        match tube_of(&sim.world, g, faction) {
            Tube::Gun(sound) if g.source_role != SquadRole::AtGun && !m38_weapon_pool(bank, sound).is_empty() => {
                let far = ear.locate(SoundRange::Far, g.start_x, g.start_z);
                let h = director.pick(m38_weapon_pool(bank, sound));
                play_at(commands, h, far.gain * MIX_HOWITZER_LAUNCH_GAIN, far.pan);
            }
            _ => {
                let kind = at_gun_kind(faction, barrage_gun_name(&sim.world, g));
                let key = g.source_squad.unwrap_or(g.id) ^ 0x5A00_0000;
                play_at_gun_report(commands, director, bank, faction, kind, key, at, dist);
            }
        }
        // Retail `shell_medium` in its `artillery` state: the incoming shriek, not the
        // mortar loop.
        let target = ear.locate(SoundRange::Medium, g.target_x, g.target_z);
        let whistle = director.pick(field_gun_incoming_pool(bank));
        play_timed(commands, whistle, target.gain * MIX_FIELD_GUN_WHISTLE_GAIN, flight.clamp(0.6, 2.0), target.pan);
    }
    let d = &mut *director;
    d.pending_field_launch.retain(|id| !fired.contains(id) && d.seen_grenade_ids.contains(id));
}

fn kit_key(i: &KitImpact) -> (u32, u32, u32) {
    (i.squad_id, i.x.to_bits(), i.z.to_bits())
}

/// One round leaving: a rocket off its rail, a shell out of its tube or from the guns beyond
/// the map, a rocket off a wing.
fn voice_launch(
    commands: &mut Commands,
    director: &mut AudioDirector,
    bank: &AudioBank,
    sim: &SimResource,
    ear: CameraEar,
    g: &ActiveGrenade,
) {
    let munition = crate::munitions::munition_in_world(&sim.world, g);
    let faction = faction_for_shot(sim, g.owner_team, Some(g.source_player));
    if munition == Some(Munition::AircraftRocket) {
        if director.rocket_cd <= 0.0 {
            let at = air_spot(ear, g.target_x, g.target_z);
            let h = director.pick(rocket_launch_pool(bank, faction));
            play_at(commands, h, at.gain * MIX_ROCKET_LAUNCH_GAIN, at.pan);
            director.rocket_cd = 0.12;
        }
        return;
    }
    // A battery of launchers beyond the map: the howl of its rails, far off.
    if munition.is_some_and(Munition::is_rocket) && crate::ordnance_flight::falls_from_offmap(g) {
        if director.scape.gate(ScapeGate::Offmap, director.clock) {
            let at = ear.locate(SoundRange::Far, g.target_x, g.target_z);
            let h = director.pick(or_pool(
                bank.m38.pool(M38Key::Scape(Scape::NebelLaunch)),
                bank.m38.pool(M38Key::Scape(Scape::OffmapBoom)),
            ));
            play_at(commands, h, (0.35 + 0.45 * at.gain) * MIX_OFFMAP_BOOM_GAIN, at.pan);
        }
        return;
    }
    // BUG-248b: a Sexton or Priest shell is a gun's, never a rocket salvo.
    let rocket = is_rocket_salvo(g);
    if rocket {
        play_rocket_launch(commands, director, bank, sim, ear, g, faction);
    }
    // M38b: rocket screams, off-map guns and squad howitzers.
    let voiced = play_scape_launch(commands, director, bank, ear, g, munition);
    let travel = (g.target_x - g.start_x).hypot(g.target_z - g.start_z);
    let mortar_shell = (g.fuse_total - 2.1).abs() < 0.08 && matches!(g.payload, GrenadePayload::Blast);
    let kit = g.id == STAND_IN_ROUND;
    if (travel > 26.0 || mortar_shell || kit) && !rocket && !voiced {
        // M62: the tube that fired it, not the Soviet 120 mm for every army.
        let (pool, range, gain) = match tube_of(&sim.world, g, faction) {
            Tube::Mortar(sound) => (m38_weapon_pool(bank, sound), SoundRange::Medium, MIX_MORTAR_LAUNCH_GAIN),
            Tube::Gun(sound) => {
                (m38_weapon_pool(bank, sound), SoundRange::Far, MIX_HOWITZER_LAUNCH_GAIN * LIGHT_HOWITZER_SHARE)
            }
            Tube::SmokeMortar => (clip_pool(bank, OrdClip::SmokeMortar), SoundRange::Medium, MIX_MORTAR_LAUNCH_GAIN),
            Tube::Unknown => (&bank.mortar_launch[..], SoundRange::Medium, MIX_MORTAR_LAUNCH_GAIN),
        };
        let at = ear.locate(range, g.start_x, g.start_z);
        let h = director.pick(or_pool(pool, &bank.mortar_launch));
        play_at(commands, h, at.gain * gain, at.pan);
    }
}

/// A Katyusha, Panzerwerfer, Calliope, Walking Stuka, Land Mattress or Sturmtiger rocket
/// leaving its rail. The salvo ripples because each rocket is heard at its own launch.
fn play_rocket_launch(
    commands: &mut Commands,
    director: &mut AudioDirector,
    bank: &AudioBank,
    sim: &SimResource,
    ear: CameraEar,
    g: &ActiveGrenade,
    faction: Faction,
) {
    if director.rocket_cd > 0.0 {
        return;
    }
    let retail = g.source_squad.and_then(|id| sim.world.squads.get(&id)).map_or("", |s| s.retail_squad.as_str());
    let at = ear.locate(SoundRange::Far, g.start_x, g.start_z);
    let is_sturmtiger = [g.source_name.as_str(), retail].iter().any(|n| n.to_ascii_lowercase().contains("sturmtiger"));
    let named = if is_sturmtiger {
        // `wg_sturmtiger_380mm_rocket_fire.bsc`: the mortar's own blast, not a rail's whoosh.
        Some((m38_weapon_pool(bank, WeaponSound::Mortar380Sturmtiger), MIX_ROCKET_LAUNCH_GAIN))
    } else {
        rocket_launch_scape(&g.source_name, retail).map(|s| (bank.m38.pool(M38Key::Scape(s)), rocket_launch_gain(s)))
    }
    .filter(|(p, _)| !p.is_empty());
    let (pool, gain) = match named {
        Some(named) => named,
        None => (rocket_launch_pool(bank, faction), 0.95),
    };
    let h = director.pick(pool);
    play_at(commands, h, (at.gain.max(0.16) * gain).min(1.0), at.pan);
    director.rocket_cd = 0.07;
    if g.owner_team == local_team(&sim.world, sim.local_player_id) || at.gain >= 0.2 {
        bump_combat(director, 0.10);
    }
}

// ---------------------------------------------------------------------------------------
// Incoming
// ---------------------------------------------------------------------------------------

/// What is heard of a round coming down.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum IncomingVoice {
    /// The mortar bomb's whine.
    Mortar,
    /// A smoke shell: the same whine, quieter. It is no threat, so it never shrieks.
    Smoke,
    /// The howitzer shell's shriek.
    Artillery,
    /// The 240 mm and 80 cm shells' long tearing rush.
    Railway,
    /// The Stuka's dive on its bomb run (`abilities/stuka_dive.bsc`).
    Siren,
    /// A falling 500 lb bomb.
    BombWhistle,
    /// A rocket from beyond the map.
    RocketScream,
    /// A Walking Stuka's rocket: heard where it was fired, and again where it comes down.
    WalkingStuka,
}

impl IncomingVoice {
    /// Seconds before the round lands that the sound starts. The siren and the bomb rise to
    /// their loudest 8.6 s and 4.3 s into their clips.
    pub(crate) fn lead_secs(self) -> f32 {
        match self {
            Self::Mortar | Self::Smoke | Self::Artillery => INCOMING_WHISTLE_LEAD_SECS,
            Self::Railway => 2.7,
            Self::Siren => 8.4,
            Self::BombWhistle => 4.4,
            Self::RocketScream => 1.6,
            Self::WalkingStuka => 1.8,
        }
    }
}

/// When a round is heard coming down: seconds after its order, and when it lands.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct IncomingCue {
    pub at: f32,
    pub lands: f32,
    pub voice: IncomingVoice,
}

/// The incoming sound of `g`, or `None` for rockets fired on the map (they scream from the
/// launch; a Walking Stuka's from both ends), field guns (heard with their report) and what a strike plane fires.
pub(crate) fn incoming_cue(sim: &SimResource, g: &ActiveGrenade) -> Option<IncomingCue> {
    let world = &sim.world;
    let plan = RoundPlan::in_world(world, g)?;
    let lands = (g.fuse_total - plan.flight.buried_secs).max(0.0);
    let german = matches!(
        faction_for_shot(sim, g.owner_team, Some(g.source_player)),
        Faction::Wehrmacht | Faction::Okw
    );
    let voice = match plan.munition {
        // What a strike's plane drops or fires is heard with the plane.
        _ if battle_fx::is_air_strike_round(world, g) => return None,
        Munition::Bomb | Munition::BombHeavy if german && lands >= IncomingVoice::Siren.lead_secs() - 1.0 => {
            IncomingVoice::Siren
        }
        // Dropped from a formation overhead, a fraction of a second before it lands.
        Munition::Bomb | Munition::BombHeavy if lands < 1.0 => return None,
        Munition::Bomb | Munition::BombHeavy => IncomingVoice::BombWhistle,
        m if m.is_aircraft_ordnance() => return None,
        Munition::Railway => IncomingVoice::Railway,
        m if m.is_rocket() => {
            if !plan.flight.offmap && rocket_scream_scape(&g.source_name) == Scape::WalkingStukaScream {
                return Some(IncomingCue {
                    at: (lands - IncomingVoice::WalkingStuka.lead_secs()).max(0.0),
                    lands,
                    voice: IncomingVoice::WalkingStuka,
                });
            }
            if !plan.flight.offmap {
                return None;
            }
            IncomingVoice::RocketScream
        }
        _ => match incoming_whistle_kind(g)? {
            IncomingWhistle::Mortar => IncomingVoice::Mortar,
            IncomingWhistle::Artillery => IncomingVoice::Artillery,
        },
    };
    Some(IncomingCue { at: (lands - voice.lead_secs()).max(0.0), lands, voice })
}

/// Every round heard coming down from this frame on.
pub(super) fn voice_incoming(
    commands: &mut Commands,
    director: &mut AudioDirector,
    bank: &AudioBank,
    sim: &SimResource,
    ear: CameraEar,
) {
    if director.ordnance.incoming.is_empty() {
        return;
    }
    let mut incoming = std::mem::take(&mut director.ordnance.incoming);
    incoming.retain(|id, _| director.seen_grenade_ids.contains(id));
    for g in &sim.world.grenades {
        let Some(&cue) = incoming.get(&g.id) else { continue };
        let elapsed = g.fuse_total - g.fuse_remaining;
        if elapsed + 1.0e-3 < cue.at {
            continue;
        }
        incoming.remove(&g.id);
        director.whistled_grenade_ids.insert(g.id);
        play_incoming(commands, director, bank, ear, cue.voice, (g.target_x, g.target_z), cue.lands - elapsed);
    }
    director.ordnance.incoming = incoming;
}

/// Sound `voice` over `(x, z)`, where the round lands in `left` seconds.
fn play_incoming(
    commands: &mut Commands,
    director: &mut AudioDirector,
    bank: &AudioBank,
    ear: CameraEar,
    voice: IncomingVoice,
    (x, z): (f32, f32),
    left: f32,
) {
    let scape = |s: Scape| bank.m38.pool(M38Key::Scape(s));
    let clock = director.clock;
    let (pool, range, gain): (&[Handle<AudioSource>], _, _) = match voice {
        IncomingVoice::Siren => {
            if director.scape.gate(ScapeGate::Dive, clock) {
                play_scape_cue(commands, director, bank, ear, ScapeCue::Dive { x, z });
            }
            return;
        }
        // Never the howitzer's shriek: without the retail whine a bomb falls unheard.
        IncomingVoice::Mortar | IncomingVoice::Smoke => {
            let gain = if voice == IncomingVoice::Smoke { MIX_SMOKE_WHISTLE_GAIN } else { MIX_MORTAR_WHISTLE_GAIN };
            if ear.locate(SoundRange::Near, x, z).gain * gain <= 0.01 || !whine_allowed(&mut director.ordnance.whines, clock) {
                return;
            }
            (&bank.mortar_incoming, SoundRange::Near, gain)
        }
        IncomingVoice::Artillery => (
            or_pool(&bank.artillery_incoming, &bank.mortar_incoming),
            SoundRange::Far,
            MIX_ARTILLERY_WHISTLE_GAIN,
        ),
        IncomingVoice::Railway => (
            or_pool(clip_pool(bank, OrdClip::RailwayIncoming), &bank.artillery_incoming),
            SoundRange::Far,
            MIX_RAILWAY_INCOMING_GAIN,
        ),
        IncomingVoice::BombWhistle => {
            if !director.scape.gate(ScapeGate::Bomb, clock) {
                return;
            }
            (or_pool(scape(Scape::BombWhistle), &bank.artillery_incoming), SoundRange::Far, MIX_BOMB_WHISTLE_GAIN)
        }
        IncomingVoice::RocketScream => (
            or_pool(scape(Scape::WalkingStukaScream), scape(Scape::RocketTrail)),
            SoundRange::Far,
            MIX_ROCKET_SCREAM_GAIN,
        ),
        IncomingVoice::WalkingStuka => (
            or_pool(scape(Scape::WalkingStukaScream), scape(Scape::RocketTrail)),
            SoundRange::Far,
            MIX_WALKING_STUKA_SCREAM_GAIN,
        ),
    };
    let at = ear.locate(range, x, z);
    let h = director.pick(pool);
    play_timed_once(commands, h, at.gain * gain, left.clamp(0.2, voice.lead_secs()) + 0.12, at.pan);
}

/// The super-heavy shell's rush: louder than a howitzer's shriek.
pub(crate) const MIX_RAILWAY_INCOMING_GAIN: f32 = 0.92;

// ---------------------------------------------------------------------------------------
// Aircraft
// ---------------------------------------------------------------------------------------

/// Seconds into its pass-by clip that a fighter is overhead, and a transport.
const PASS_PEAK_SECS: f32 = 3.0;
const TRANSPORT_PEAK_SECS: f32 = 6.0;
/// Seconds before its guns open that a plane is first heard, far off and from the side it
/// comes from.
const HEARD_COMING_SECS: f32 = 3.0;
/// Seconds between two passes of a plane circling its patrol.
const PATROL_PASS_SECS: f32 = 6.2;
/// A cue this late (a match joined, a game unmuted) is dropped, not played late.
const CUE_LATE_SECS: f32 = 0.7;

/// What of a strike is heard.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum StrikeCue {
    /// The engines, loudest as the plane crosses the target.
    Pass,
    /// The engines, far off where the plane is by then.
    Coming { from: Vec2 },
    /// The Stuka's siren, loudest at the bombs.
    Siren,
    /// Bombs falling, cut as the first bursts.
    Whistle { secs: f32 },
    /// The guns, for as long as they fire.
    Guns { secs: f32 },
}

pub(crate) fn plane_of(kind: AircraftKind) -> PlaneKind {
    match kind {
        AircraftKind::Il2 => PlaneKind::Il2,
        AircraftKind::Stuka => PlaneKind::Stuka,
        AircraftKind::P47 => PlaneKind::P47,
        AircraftKind::Typhoon => PlaneKind::Typhoon,
        // Retail's twin-engined drone: the transport's.
        AircraftKind::Heinkel => PlaneKind::Transport,
    }
}

/// What is heard of `s` and when, in seconds after the call. A cue due before the call
/// starts with it.
pub(crate) fn strike_cues(s: &ActiveDirectionalStrike) -> Vec<(f32, StrikeCue)> {
    let snap = StrikeSnapshot::of(s);
    let peak = if plane_of(s.aircraft_kind) == PlaneKind::Transport { TRANSPORT_PEAK_SECS } else { PASS_PEAK_SECS };
    let pass = (snap.over_target_secs() - peak).max(0.0);
    let mut cues = vec![(pass, StrikeCue::Pass)];
    let coming = (snap.opens_secs() - HEARD_COMING_SECS).max(0.0);
    // Two of them at once are one.
    if pass - coming > ScapeGate::Flyby.gap() {
        cues.push((coming, StrikeCue::Coming { from: snap.over(coming) }));
    }
    let first = snap.first;
    match battle_fx::strike_ordnance_kind(&snap.weapon) {
        StrikeOrdnanceKind::Guns => {
            let at = snap.opens_secs().max(0.0);
            cues.push((at, StrikeCue::Guns { secs: (snap.last - at).max(0.4) }));
        }
        StrikeOrdnanceKind::Bombs => {
            let siren = IncomingVoice::Siren.lead_secs();
            if s.aircraft_kind == AircraftKind::Stuka && first >= siren - 1.0 {
                cues.push(((first - siren).max(0.0), StrikeCue::Siren));
            } else {
                let at = (first - IncomingVoice::BombWhistle.lead_secs()).max(0.0);
                cues.push((at, StrikeCue::Whistle { secs: first - at }));
            }
        }
        // Each rocket is heard off the wing (`launch_due_secs`).
        StrikeOrdnanceKind::Rockets => {}
    }
    cues
}

/// Whether the plane called to `at` is one [`voice_aircraft`] follows.
pub(super) fn flies_in_later(world: &SimWorld, at: (f32, f32)) -> bool {
    let here = |x: f32, z: f32| (x - at.0).hypot(z - at.1) < 1.0;
    world.active_directional_strikes().iter().any(|s| here(s.x, s.z)) || world.m57.loiters.iter().any(|l| here(l.x, l.z))
}

/// Seconds between two passes of a recon plane, or two flares of a warning.
fn recon_gap_secs(kind: ReconKind) -> f32 {
    match kind {
        ReconKind::Pass => f32::INFINITY,
        ReconKind::Circle => PATROL_PASS_SECS,
        ReconKind::Flares => WARNING_FLARE_GAP_SECS,
    }
}

/// Seconds from a reconnaissance call to the first that is heard of it: a plane is loudest as
/// it comes over.
fn recon_first_secs(kind: ReconKind) -> f32 {
    match kind {
        ReconKind::Pass | ReconKind::Circle => COMES_SECS - PASS_PEAK_SECS,
        ReconKind::Flares => 0.0,
    }
}

/// Reconnaissance: the plane each time it comes over, or the flares of Early Warning, fired
/// by guns behind the lines.
fn voice_recon(commands: &mut Commands, director: &mut AudioDirector, bank: &AudioBank, world: &SimWorld, ear: CameraEar) {
    let mut recon = std::mem::take(&mut director.ordnance.recon);
    let mut due = std::mem::take(&mut director.ordnance.recon_due);
    recon.update(world);
    due.retain(|k, _| recon.calls().iter().any(|c| c.key == *k));
    for c in recon.calls() {
        let t = c.elapsed();
        let first = recon_first_secs(c.kind).max(t);
        let (last, next) = due.entry(c.key).or_insert((t, first));
        if t + 0.5 < *last {
            // Called again on the same spot.
            *next = first;
        }
        *last = t;
        if t + 1.0e-3 < *next {
            continue;
        }
        *next = t + recon_gap_secs(c.kind);
        match c.kind {
            ReconKind::Flares => {
                let (x, z) = warning_flare_spot(c, (t / WARNING_FLARE_GAP_SECS) as u32);
                offmap_report(commands, director, bank, ear, false, (x, z));
                play_scape_cue(commands, director, bank, ear, ScapeCue::Flare { x, z });
            }
            // Turning for home.
            ReconKind::Circle if c.left < PASS_PEAK_SECS => {}
            ReconKind::Circle | ReconKind::Pass => {
                // A flight is its army's own fighter.
                if let Some(owner) = world.players.iter().find(|p| p.team == c.team)
                    && director.scape.gate(ScapeGate::Flyby, director.clock)
                {
                    let kind = c.plane.map_or_else(|| plane_kind(owner.faction, ""), |p| plane_of(p.kind));
                    play_scape_cue(commands, director, bank, ear, ScapeCue::Flyby { kind, x: c.x, z: c.z });
                }
            }
        }
    }
    director.ordnance.recon = recon;
    director.ordnance.recon_due = due;

    // Sim-flown recon planes (`SimWorld::recon_flight` on `SimWorld::active_aircraft`):
    // play their army's fighter flyby as they pass over, and once per lap while loitering.
    let clock = director.clock;
    let mut flights = std::mem::take(&mut director.ordnance.recon_flights);
    flights.retain(|id, _| world.active_aircraft.iter().any(|a| a.id == *id) && world.recon_flight(*id).is_some());
    for a in &world.active_aircraft {
        let Some(flight) = world.recon_flight(a.id) else {
            continue;
        };
        let next = flights.entry(a.id).or_insert_with(|| {
            if a.flown_m <= poz2_sim::SMOKE_PLANE_LEAD_IN_M + 10.0 {
                clock + (COMES_SECS - PASS_PEAK_SECS).max(0.0)
            } else {
                clock
            }
        });
        if clock + 1.0e-3 < *next {
            continue;
        }
        // Once a loitering plane finishes its laps and heads out, let it leave quietly.
        if flight.orbit.is_some_and(|o| o.left <= 0.0 && a.flown_m > o.joins_at_m + 1.0) {
            *next = f32::INFINITY;
            continue;
        }
        *next = if flight.orbit.is_some() { clock + PATROL_PASS_SECS } else { f32::INFINITY };
        if director.scape.gate(ScapeGate::Flyby, clock) {
            let faction = world
                .players
                .get(a.owner as usize)
                .map_or(Faction::Soviet, |p| p.faction);
            let kind = plane_of(crate::recon_planes::recon_plane_of(faction).kind);
            let (x, z) = flight.orbit.map_or((a.x, a.z), |o| (o.x, o.z));
            play_scape_cue(commands, director, bank, ear, ScapeCue::Flyby { kind, x, z });
        }
    }
    director.ordnance.recon_flights = flights;
}

/// Seconds between two passes of plane `k` of patrol `l`: some [`PATROL_PASS_SECS`], so that
/// one of them is the one of its next attack.
fn patrol_pass_secs(l: &poz2_sim::commanders::loiter_strikes::LoiterStrike, k: usize) -> f32 {
    let gap = match poz2_sim::commanders::commander_cards::air_plan(&l.ability) {
        Some(plan) => plan.sorties.get(k).map_or(0.0, |s| s.gap),
        None => poz2_sim::commanders::loiter_strikes::P47_ROCKET_LOITER.attack_gap_secs,
    };
    if gap < PATROL_PASS_SECS * 0.8 { PATROL_PASS_SECS } else { gap / (gap / PATROL_PASS_SECS).round() }
}

/// Whether the planes of patrol `ability` drop bombs.
fn drops_bombs(ability: &str) -> bool {
    poz2_sim::commanders::commander_cards::AIR_PLANS
        .iter()
        .filter(|p| p.key == ability)
        .flat_map(|p| p.sorties)
        .any(|s| battle_fx::patrol_ordnance(s.gun.aoe, s.gun.damage) == StrikeOrdnanceKind::Bombs)
}

/// Strike planes, loitering patrols, paratroop and supply transports and recon flights,
/// heard as they pass.
pub(super) fn voice_aircraft(
    commands: &mut Commands,
    director: &mut AudioDirector,
    bank: &AudioBank,
    sim: &SimResource,
    ear: CameraEar,
) {
    let world = &sim.world;
    let clock = director.clock;
    // `false`: another engine has only just been started.
    let pass = |commands: &mut Commands, director: &mut AudioDirector, kind: PlaneKind, x: f32, z: f32| {
        let free = director.scape.gate(ScapeGate::Flyby, clock);
        if free {
            play_scape_cue(commands, director, bank, ear, ScapeCue::Flyby { kind, x, z });
        }
        free
    };

    // ---- directional strikes ----
    let strikes = world.active_directional_strikes();
    director.ordnance.strikes.retain(|id, _| strikes.iter().any(|s| s.id == *id));
    for s in strikes {
        let done = director.ordnance.strikes.get(&s.id).copied().unwrap_or(0);
        if done == u8::MAX {
            continue;
        }
        let mut now = done;
        let kind = plane_of(s.aircraft_kind);
        for (i, (at, cue)) in strike_cues(s).into_iter().enumerate() {
            let bit = 1u8 << i;
            if now & bit != 0 || s.elapsed_secs + 1.0e-3 < at {
                continue;
            }
            now |= bit;
            let late = s.elapsed_secs - at;
            match cue {
                StrikeCue::Guns { secs } if late < secs - 0.2 => {
                    if let Some(guns) = strafe_scape(kind) {
                        let spot = air_spot(ear, s.x, s.z);
                        let h = director.pick(bank.m38.pool(M38Key::Scape(guns)));
                        play_timed(commands, h, spot.gain * MIX_AIR_STRAFE_GAIN, secs - late, spot.pan);
                        bump_combat(director, 0.2);
                    }
                }
                _ if late > CUE_LATE_SECS => {}
                StrikeCue::Pass => {
                    pass(commands, director, kind, s.x, s.z);
                }
                StrikeCue::Coming { from } => {
                    pass(commands, director, kind, from.x, from.y);
                }
                StrikeCue::Siren => {
                    play_incoming(commands, director, bank, ear, IncomingVoice::Siren, (s.x, s.z), 0.0);
                }
                StrikeCue::Whistle { secs } => {
                    play_incoming(commands, director, bank, ear, IncomingVoice::BombWhistle, (s.x, s.z), secs - late);
                }
                StrikeCue::Guns { .. } => {}
            }
        }
        director.ordnance.strikes.insert(s.id, now);
    }

    // ---- loitering patrols ----
    let patrols = &world.m57.loiters;
    let flies = |id: u32, k: usize| patrols.iter().any(|l| l.id == id && l.planes.len() > k);
    director.ordnance.patrols.retain(|(id, k), _| flies(*id, *k));
    director.ordnance.falling.retain(|(id, k), _| flies(*id, *k));
    director.ordnance.guns_until.retain(|id, _| flies(*id, 0));
    let views = if patrols.is_empty() { Vec::new() } else { world.active_loiter_strikes() };
    for l in patrols {
        let Some(view) = views.iter().find(|v| v.id == l.id) else { continue };
        let first_kind = plane_of(view.aircraft_kind);
        let bombs = drops_bombs(&l.ability);
        let arrival = l.planes.iter().map(|p| p.arrive_secs).fold(f32::MAX, f32::min);
        for (k, plane) in l.planes.iter().enumerate() {
            let kind = plane_of(battle_fx::patrol_aircraft(l, k));
            let peak = if kind == PlaneKind::Transport { TRANSPORT_PEAK_SECS } else { PASS_PEAK_SECS };
            // Far off as the first comes, loudest over its target, then once every time it
            // comes round.
            let over = plane.arrive_secs + crate::aircraft_flight::secs_to_target(l, k);
            let every = patrol_pass_secs(l, k);
            let first = (over - peak).max(0.0);
            // The first that is still to come, for who joins the match later.
            let first = first + ((l.elapsed_secs - first - CUE_LATE_SECS) / every).ceil().max(0.0) * every;
            let late = l.elapsed_secs - (plane.arrive_secs - HEARD_COMING_SECS).max(0.0);
            let follows = plane.arrive_secs > arrival;
            let known = director.ordnance.patrols.get(&(l.id, k)).copied();
            let (mut heard, mut next) = known.unwrap_or((follows || late > CUE_LATE_SECS, first));
            if !heard && late > -1.0e-3 {
                heard = true;
                let ahead = plane.arrive_secs - l.elapsed_secs;
                if first - l.elapsed_secs > ScapeGate::Flyby.gap()
                    && let Some(from) = crate::aircraft_flight::way_in(world, l, k, ahead)
                {
                    pass(commands, director, kind, from.x, from.y);
                }
            } else if l.elapsed_secs + 1.0e-3 >= next
                && l.elapsed_secs < plane.leave_secs
                && (pass(commands, director, kind, l.x, l.z) || l.elapsed_secs - next > CUE_LATE_SECS)
            {
                next += every;
            }
            director.ordnance.patrols.insert((l.id, k), (heard, next));
            // The stick it is about to drop.
            let due = plane.next_attack_secs - l.elapsed_secs;
            if bombs
                && plane.attacks_left > 0
                && due > 0.0
                && due <= IncomingVoice::BombWhistle.lead_secs()
                && director.ordnance.falling.insert((l.id, k), plane.attacks_left) != Some(plane.attacks_left)
            {
                play_incoming(commands, director, bank, ear, IncomingVoice::BombWhistle, (l.x, l.z), due);
            }
        }
        // Its guns, for as long as the rounds of this pass keep landing.
        if director.ordnance.guns_until.get(&l.id).is_some_and(|t| clock < *t) {
            continue;
        }
        let secs = world
            .grenades
            .iter()
            .filter(|g| battle_fx::is_round_of_patrol(l, g) && battle_fx::patrol_ordnance_of(g) == StrikeOrdnanceKind::Guns)
            .map(|g| g.fuse_remaining)
            .fold(0.0, f32::max);
        if secs > 0.0
            && let Some(guns) = strafe_scape(first_kind)
        {
            let secs = secs.max(0.4);
            director.ordnance.guns_until.insert(l.id, clock + secs);
            let spot = air_spot(ear, l.x, l.z);
            let h = director.pick(bank.m38.pool(M38Key::Scape(guns)));
            play_timed(commands, h, spot.gain * MIX_AIR_STRAFE_GAIN, secs, spot.pan);
            bump_combat(director, 0.2);
        }
    }

    // ---- paratroopers ----
    let drops = world.active_paratrooper_drops();
    director.ordnance.sticks.retain(|id, _| drops.iter().any(|d| d.squad_id == *id));
    for d in drops {
        let opened = match director.ordnance.sticks.get(&d.squad_id) {
            Some(&n) => n,
            None => {
                pass(commands, director, PlaneKind::Transport, d.centre_x, d.centre_z);
                director.ordnance.sticks.insert(d.squad_id, 0);
                0
            }
        };
        // One canopy after another down the stick.
        let due = (d.elapsed_secs / CHUTE_GAP_SECS) as usize + 1;
        if opened < due.min(d.models.len().min(CHUTES_HEARD)) {
            director.ordnance.sticks.insert(d.squad_id, opened + 1);
            let at = ear.locate(SoundRange::Medium, d.centre_x, d.centre_z);
            let h = director.pick(bank.m38.pool(M38Key::Scape(Scape::ParachuteOpen)));
            play_at(commands, h, at.gain * MIX_SCAPE_FOLEY_GAIN, at.pan);
        }
    }

    // ---- supply crates ----
    let crates = &world.supply_crates;
    director.ordnance.crates.retain(|id, _| crates.iter().any(|c| c.id == *id));
    for c in crates {
        let down = c.fall_remaining <= 0.0;
        match director.ordnance.crates.insert(c.id, down) {
            None if !down => {
                pass(commands, director, PlaneKind::Transport, c.x, c.z);
                if director.scape.gate(ScapeGate::Chute, clock) {
                    play_scape_cue(commands, director, bank, ear, ScapeCue::ParachuteOpen { x: c.x, z: c.z });
                }
            }
            Some(false) if down && director.scape.gate(ScapeGate::Crate, clock) => {
                play_scape_cue(commands, director, bank, ear, ScapeCue::CrateLand { x: c.x, z: c.z });
            }
            _ => {}
        }
    }

    voice_recon(commands, director, bank, world, ear);
}

/// Seconds between two parachutes of a stick heard opening, and the most heard.
const CHUTE_GAP_SECS: f32 = 0.45;
const CHUTES_HEARD: usize = 4;

#[cfg(test)]
#[path = "ordnance_tests.rs"]
pub(crate) mod tests;
