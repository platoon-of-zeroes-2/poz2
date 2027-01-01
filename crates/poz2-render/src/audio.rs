use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;

use bevy::audio::{PlaybackSettings, SpatialAudioSink, SpatialListener, SpatialScale, Volume};
use bevy::prelude::*;
use poz2_sim::{
    BuildingKind, Faction, FieldDefenseKind, GrenadePayload, STARTING_VP, ShotEvent, SimWorld, Squad, SquadRole,
    SuppressionStatus, TeamId,
};
use poz2_vfs::Vfs;

use crate::SimResource;
use crate::net_status::LobbyChime;
use crate::spatial_audio::Bearing;
use crate::speech_tuning::SpeechTuning;
use crate::voice_alerts::{self, AlertQueue, HullWatch, Watched};
use crate::camera::{
    DEFAULT_CAMERA_DISTANCE, MAX_CAMERA_DISTANCE, MIN_CAMERA_DISTANCE, RtsCamera,
};

/// Strip Relic's 16-byte `fssm` wrapper from a CoH2 `.smf` file, returning standard
/// `RIFF....WAVE` (PCM) or `OggS` (Vorbis) bytes playable natively by Bevy's `rodio` backend.
pub fn decode_smf(raw: &[u8]) -> Option<Vec<u8>> {
    if raw.len() <= 20 || &raw[0..4] != b"fssm" {
        return None;
    }
    let payload = &raw[16..];
    if payload.starts_with(b"RIFF") || payload.starts_with(b"OggS") {
        Some(payload.to_vec())
    } else {
        None
    }
}

/// A retail MP40 burst loop, the clips `mp40_fire.bsc` plays.
fn is_mp40_burst_loop(p: &str) -> bool {
    p.starts_with("data/sound/wav/weapons/mp40/mp40_shots/mp_40_shot_105ms_lp_")
}

/// A retail PPSh-41 burst loop, the clips `ppsh_41_fire.bsc` plays.
fn is_ppsh_burst_loop(p: &str) -> bool {
    p.starts_with("data/sound/wav/weapons/ppsh_41/ppsh_41_fire/ppsh_41_lp")
}

/// The retail lobby clip behind `chime` (`ui/new_button_clicks/`).
pub fn lobby_chime_clip(chime: LobbyChime) -> &'static str {
    match chime {
        LobbyChime::Joined => "ui/new_button_clicks/player_slot_appear.smf",
        LobbyChime::Left => "ui/new_button_clicks/player_slot_disappear.smf",
        LobbyChime::Ready => "ui/new_button_clicks/start_begin_button.smf",
        LobbyChime::NotReady => "ui/new_button_clicks/cust_skin_remove.smf",
        LobbyChime::MatchStart => "ui/new_button_clicks/big_hit_start_game.smf",
    }
}

#[derive(Message, Debug, Clone)]
pub enum GameSfx {
    UiClick,
    EventCue,
    /// A technology, Battle Phase or upgrade was just ordered: retail's short, crisp
    /// `upgrade_commence` confirmation, so the click is heard to have been taken.
    ResearchStarted,
    /// Attack-here / map ping. Crisp UI chime, not a unit bark.
    MapPing,
    /// M72: someone joined, left, readied up, or the match starts.
    Lobby(LobbyChime),
    /// This many seconds are left before a match: in the lobby once everybody is ready, and on
    /// the battlefield before the first order. Each of the last three sounds higher.
    CountdownTick(u8),
    /// The count is over: the match begins.
    BattleCommences,
    TrainUnit(SquadRole),
    UnitSelect {
        role: SquadRole,
        name: String,
        is_mortar: bool,
        /// Retail sbps stem (`kv-1_mp`): picks the vehicle's own crew bank.
        retail_squad: String,
    },
    UnitOrder {
        role: SquadRole,
        name: String,
        is_mortar: bool,
        /// Retail sbps stem (`kv-1_mp`): picks the vehicle's own crew bank.
        retail_squad: String,
    },
    UnitRetreat,
    UnitMolotov,
    UnitAtGrenade,
    CommanderIl2,
    /// A window or other glass pane shatters at world `(x, z)` (M31). Plays a retail
    /// `destruction/glass/glassshatter0N` clip, attenuated by distance from the camera.
    /// `main.rs` sends one per pane in the sim's `last_glass_breaks`; until it is wired
    /// only the tests construct it.
    #[allow(dead_code)]
    GlassBreak {
        x: f32,
        z: f32,
    },
    /// M85: the signal smoke of a call-in pops at world `(x, z)` and burns for `secs`,
    /// with a `flare` under it when the call is a strike.
    SignalSmoke {
        x: f32,
        z: f32,
        flare: bool,
        secs: f32,
    },
}

/// Marker kept on every music entity so mute / music-toggle still finds both stems.
#[derive(Component)]
pub struct BackgroundMusicTrack;

/// Looping ambient orchestral stem. Crossfades against [`CombatMusicTrack`].
#[derive(Component)]
pub struct AmbientMusicTrack;

/// Looping combat orchestral stem, started in sync with the ambient track.
#[derive(Component)]
pub struct CombatMusicTrack;

/// Persistent diesel loop. Heard only while a living tank is moving near the camera.
#[derive(Component)]
pub struct TankEngineLoop;

/// Short-lived looping one-shots (fire crackle, incoming whistle) despawned by the director.
#[derive(Component)]
pub struct TimedSfx {
    life: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AnnouncerCue {
    Conscript,
    Engineer,
    Maxim,
    Mortar,
    AtGun,
    T34,
    /// T-70M completion line (`sb_int_unc_t70gen`), not the T-34.
    T70,
    /// Armored car / scout car (`sb_int_unc_arcgen`).
    Scout,
    /// Half-track (`sb_int_unc_hftgen`).
    Halftrack,
    Guards,
    Shocks,
    Kv1,
    Is2,
    PointLost,
    SectorLost,
    Enemy300,
    Enemy200,
    Enemy100,
    Enemy50,
    Enemy25,
    Friendly300,
    Friendly200,
    Friendly100,
    Friendly50,
    Friendly25,
    Victory,
    Defeat,
    HqUnderAttack,
    AbilityReady,
    /// A fresh squad's own "unit ready" line: announcer army and `_unc_` code.
    UnitReady(Faction, &'static str),
    /// An M38 intelligence line (squad lost, population cap) in that army's voice.
    Intel(Faction, IntelLine),
}

const ANNOUNCER_COOLDOWN: f32 = 3.5;
const CHATTER_COOLDOWN: f32 = 9.0;

/// Select / order / ability barks plus the four compact announcer cues for one faction.
#[derive(Default)]
struct RawFactionSpeech {
    line_sel: Vec<Vec<u8>>,
    line_ord: Vec<Vec<u8>>,
    line_grenade: Vec<Vec<u8>>,
    line_at_grenade: Vec<Vec<u8>>,
    line_retreat: Vec<Vec<u8>>,
    pioneer_sel: Vec<Vec<u8>>,
    pioneer_ord: Vec<Vec<u8>>,
    tank_sel: Vec<Vec<u8>>,
    tank_ord: Vec<Vec<u8>>,
    ann_ready: Vec<Vec<u8>>,
    ann_lost: Vec<Vec<u8>>,
    ann_victory: Vec<Vec<u8>>,
    ann_defeat: Vec<Vec<u8>>,
}

struct FactionSpeech {
    line_sel: Vec<Handle<AudioSource>>,
    line_ord: Vec<Handle<AudioSource>>,
    line_grenade: Vec<Handle<AudioSource>>,
    line_at_grenade: Vec<Handle<AudioSource>>,
    line_retreat: Vec<Handle<AudioSource>>,
    pioneer_sel: Vec<Handle<AudioSource>>,
    pioneer_ord: Vec<Handle<AudioSource>>,
    tank_sel: Vec<Handle<AudioSource>>,
    tank_ord: Vec<Handle<AudioSource>>,
    ann_ready: Vec<Handle<AudioSource>>,
    ann_lost: Vec<Handle<AudioSource>>,
    ann_victory: Vec<Handle<AudioSource>>,
    ann_defeat: Vec<Handle<AudioSource>>,
}

impl RawFactionSpeech {
    fn upload(
        &mut self,
        up: &mut dyn FnMut(&mut Vec<Vec<u8>>) -> Vec<Handle<AudioSource>>,
    ) -> FactionSpeech {
        FactionSpeech {
            line_sel: up(&mut self.line_sel),
            line_ord: up(&mut self.line_ord),
            line_grenade: up(&mut self.line_grenade),
            line_at_grenade: up(&mut self.line_at_grenade),
            line_retreat: up(&mut self.line_retreat),
            pioneer_sel: up(&mut self.pioneer_sel),
            pioneer_ord: up(&mut self.pioneer_ord),
            tank_sel: up(&mut self.tank_sel),
            tank_ord: up(&mut self.tank_ord),
            ann_ready: up(&mut self.ann_ready),
            ann_lost: up(&mut self.ann_lost),
            ann_victory: up(&mut self.ann_victory),
            ann_defeat: up(&mut self.ann_defeat),
        }
    }

    fn clip_count(&self) -> usize {
        self.line_sel.len()
            + self.line_ord.len()
            + self.line_grenade.len()
            + self.line_at_grenade.len()
            + self.line_retreat.len()
            + self.pioneer_sel.len()
            + self.pioneer_ord.len()
            + self.tank_sel.len()
            + self.tank_ord.len()
            + self.ann_ready.len()
            + self.ann_lost.len()
            + self.ann_victory.len()
            + self.ann_defeat.len()
    }
}

#[derive(Default)]
struct RawAudioPools {
    music_ambient: Vec<Vec<u8>>,
    music_combat: Vec<Vec<u8>>,
    rifle: Vec<Vec<u8>>,
    /// Retail Mosin sniper crack (`m9130_sniper_rifle_shot`), louder than the rifle body.
    sniper_crack: Vec<Vec<u8>>,
    smg: Vec<Vec<u8>>,
    /// Retail `mp40_fire` loops (`mp_40_shot_105ms_lp_*`), the MP40's whole burst.
    mp40_burst: Vec<Vec<u8>>,
    kar98: Vec<Vec<u8>>,
    ppsh: Vec<Vec<u8>>,
    /// Retail `ppsh_41_fire` loops (`ppsh_41_lp*`), the PPSh's whole burst.
    ppsh_burst: Vec<Vec<u8>>,
    ptrs: Vec<Vec<u8>>,
    hmg_maxim: Vec<Vec<u8>>,
    hmg_mg42: Vec<Vec<u8>>,
    cannon_soviet: Vec<Vec<u8>>,
    cannon_german: Vec<Vec<u8>>,
    mortar_launch: Vec<Vec<u8>>,
    mortar_incoming: Vec<Vec<u8>>,
    /// Retail heavy-artillery incoming shriek (`shells_incoming/artillery_incoming_*.smf`).
    artillery_incoming: Vec<Vec<u8>>,
    shell_ricochet: Vec<Vec<u8>>,
    shell_impact: Vec<Vec<u8>>,
    /// A shell going through armour (retail `shell_impact_armor`): a heavy metal crunch.
    armor_pierced: Vec<Vec<u8>>,
    explosion_grenade: Vec<Vec<u8>>,
    explosion_artillery: Vec<Vec<u8>>,
    fire_loop: Vec<Vec<u8>>,
    il2_flyby: Vec<Vec<u8>>,
    t34_engine: Vec<Vec<u8>>,
    ui_click: Vec<Vec<u8>>,
    ui_event: Vec<Vec<u8>>,
    ui_research: Vec<Vec<u8>>,
    ui_ping: Vec<Vec<u8>>,
    ui_train: Vec<Vec<u8>>,
    /// The retail lobby's own clips, one per [`LobbyChime::ALL`] entry that has one.
    ui_lobby: Vec<(LobbyChime, Vec<u8>)>,
    // Authentic Soviet English unit speech (Ogg Vorbis from SoundSpeechEnglish.sga)
    voice_conscript_sel: Vec<Vec<u8>>,
    voice_conscript_ord: Vec<Vec<u8>>,
    voice_conscript_mol: Vec<Vec<u8>>,
    voice_conscript_ret: Vec<Vec<u8>>,
    voice_engineer_sel: Vec<Vec<u8>>,
    voice_engineer_ord: Vec<Vec<u8>>,
    voice_hmg_sel: Vec<Vec<u8>>,
    voice_hmg_ord: Vec<Vec<u8>>,
    voice_mortar_sel: Vec<Vec<u8>>,
    voice_mortar_ord: Vec<Vec<u8>>,
    voice_atgun_sel: Vec<Vec<u8>>,
    voice_atgun_ord: Vec<Vec<u8>>,
    voice_tank_sel: Vec<Vec<u8>>,
    voice_tank_ord: Vec<Vec<u8>>,
    voice_t70_sel: Vec<Vec<u8>>,
    voice_t70_ord: Vec<Vec<u8>>,
    voice_scout_sel: Vec<Vec<u8>>,
    voice_scout_ord: Vec<Vec<u8>>,
    voice_guards_sel: Vec<Vec<u8>>,
    voice_guards_ord: Vec<Vec<u8>>,
    voice_shocks_sel: Vec<Vec<u8>>,
    voice_shocks_ord: Vec<Vec<u8>>,
    voice_il2: Vec<Vec<u8>>,
    battle_chatter: Vec<Vec<u8>>,
    ann_conscript: Vec<Vec<u8>>,
    ann_engineer: Vec<Vec<u8>>,
    ann_maxim: Vec<Vec<u8>>,
    ann_mortar: Vec<Vec<u8>>,
    ann_at: Vec<Vec<u8>>,
    ann_t34: Vec<Vec<u8>>,
    ann_t70: Vec<Vec<u8>>,
    ann_scout: Vec<Vec<u8>>,
    ann_halftrack: Vec<Vec<u8>>,
    ann_guards: Vec<Vec<u8>>,
    ann_shocks: Vec<Vec<u8>>,
    ann_kv1: Vec<Vec<u8>>,
    ann_is2: Vec<Vec<u8>>,
    ann_point_lost: Vec<Vec<u8>>,
    ann_sector_lost: Vec<Vec<u8>>,
    ann_enemy_300: Vec<Vec<u8>>,
    ann_enemy_200: Vec<Vec<u8>>,
    ann_enemy_100: Vec<Vec<u8>>,
    ann_enemy_50: Vec<Vec<u8>>,
    ann_friendly_300: Vec<Vec<u8>>,
    ann_friendly_200: Vec<Vec<u8>>,
    ann_friendly_100: Vec<Vec<u8>>,
    ann_friendly_50: Vec<Vec<u8>>,
    ann_victory: Vec<Vec<u8>>,
    ann_defeat: Vec<Vec<u8>>,
    ann_hq: Vec<Vec<u8>>,
    ann_ability: Vec<Vec<u8>>,
    // Western-front signature weapons. Eastern pools above stay as they are.
    garand: Vec<Vec<u8>>,
    hmg_50cal: Vec<Vec<u8>>,
    cannon_us: Vec<Vec<u8>>,
    enfield: Vec<Vec<u8>>,
    vickers: Vec<Vec<u8>>,
    cannon_british: Vec<Vec<u8>>,
    mp44: Vec<Vec<u8>>,
    cannon_okw: Vec<Vec<u8>>,
    weh: RawFactionSpeech,
    us: RawFactionSpeech,
    okw: RawFactionSpeech,
    british: RawFactionSpeech,
    /// OKW MG34 body. Retail `wg_lmg_mg34_fire.bsc` points at the slower MG42 shots loop.
    hmg_mg34: Vec<Vec<u8>>,
    /// Soviet tank coaxial DT. Retail `vehicle_soviet_coaxial_hull_fire.bsc`.
    hmg_dt: Vec<Vec<u8>>,
    mg_impact: Vec<Vec<u8>>,
    voice_pin_sov: Vec<Vec<u8>>,
    voice_pin_weh: Vec<Vec<u8>>,
    voice_pin_us: Vec<Vec<u8>>,
    voice_pin_okw: Vec<Vec<u8>>,
    voice_pin_uk: Vec<Vec<u8>>,
    /// Retail AT-gun reports, rocket-artillery launches and Molotov glass (M21).
    m21: RawM21Pools,
    /// Per-vehicle crew barks (M25): the KV-1 crew, the Tiger crew and the rest.
    vehicle_voice: RawVehicleVoicePools,
    /// Per-squad "unit ready" announcer lines for all five armies (M26).
    unit_ready: RawUnitReadyPools,
    /// Per-gun HMG banks, glass, under-fire speech, alert chime, engine sputter (M31).
    m31: RawM31Pools,
    /// Voice triggers, unit casts, per-weapon reports, engines and foley (M38).
    m38: RawM38Pools,
    /// Retail cannon body layers, mine blasts and the 25-pounder's layers (M66).
    m66: RawM66Pools,
    /// The bursts and incoming shells of every retail munition (M85).
    ordnance: ordnance::RawOrdnancePools,
    flames: flame_roar::RawFlameRoars,
}

#[derive(Resource, Default)]
pub struct PreloadedAudioBank {
    pools: RawAudioPools,
    pub clip_count: usize,
}

/// Retail Mosin sniper cracks only. `kar98_sniper` is a `.bsc` with no `.smf`, and
/// `sniper_rifle_reload_*` is foley, not the shot.
fn is_mosin_sniper_crack(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path);
    name.starts_with("m9130_sniper_rifle_shot_") && !name.contains("reload")
}

/// Retail G43 sniper cracks (`g43_sniper_fire_`), not reload foley.
fn is_g43_sniper_crack(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path);
    name.starts_with("g43_sniper_fire_") && !name.contains("reload")
}

/// Retail Lee-Enfield sniper cracks, not the quiet Enfield body or reload foley.
fn is_enfield_sniper_crack(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path);
    name.starts_with("lee_enfield_sniper_rifle_fire_") && !name.contains("reload")
}

impl PreloadedAudioBank {
    /// Load authentic CoH2 `.smf` SFX, music, and faction speech directly from the mounted VFS.
    pub fn load(vfs: &Vfs) -> Self {
        let mut pools = RawAudioPools::default();

        let all_smf: Vec<String> = vfs
            .iter()
            .filter(|e| e.vfs_path.ends_with(".smf"))
            .map(|e| e.vfs_path.clone())
            .collect();

        let load_matching = |dst: &mut Vec<Vec<u8>>, max_n: usize, pred: &dyn Fn(&str) -> bool| {
            for p in &all_smf {
                if dst.len() >= max_n {
                    break;
                }
                if pred(p)
                    && let Ok(raw) = vfs.read(p)
                        && let Some(decoded) = decode_smf(&raw) {
                            dst.push(decoded);
                        }
            }
        };

        // 1. Orchestral CoH2 soundtrack: ambient + combat live mixes (1 track each, kept tiny).
        load_matching(&mut pools.music_ambient, 1, &|p| {
            p.ends_with("coh2_m01_ambient_live.smf") || p.ends_with("coh2_m02_ambient_new_live.smf")
        });
        load_matching(&mut pools.music_combat, 1, &|p| {
            p.contains("/combat/") && p.ends_with("coh2_m01_combat_live.smf")
        });

        // 2. Authentic weapon SFX pools
        load_matching(&mut pools.rifle, 6, &|p| {
            p.starts_with("data/sound/wav/weapons/m9130/fire/m9130_rifle_")
        });
        // BUG-113: the Mosin sniper crack (`m9130_sniper_rifle_shot`), not the quiet
        // `m9130/fire/` body shots, not reload foley, and not `kar98_sniper.bsc`
        // (there is no Kar98 sniper `.smf`). German and British cracks live in the
        // M38 G43 and Lee-Enfield banks.
        load_matching(&mut pools.sniper_crack, 5, &is_mosin_sniper_crack);
        load_matching(&mut pools.smg, 5, &|p| {
            p.starts_with("data/sound/wav/weapons/mp40/mp40_shots/mp_40_shot_")
                && !p.contains("ringout")
        });
        load_matching(&mut pools.kar98, 5, &|p| {
            p.starts_with("data/sound/wav/weapons/kar_98/kar_98_shot_0")
        });
        // M31: `ppsh_41_shot_0` also matched `shot_01_ringout`, `shot_02_ringout` and
        // `shot_03_ringout`, the quiet stop tails (-22 to -24 dBFS RMS, peaks at -8 to
        // -10 dBFS), so three of every four Shock Troop bursts were a faint tail.
        load_matching(&mut pools.ppsh, 4, &|p| {
            p.starts_with("data/sound/wav/weapons/ppsh_41/ppsh_41_fire/ppsh_41_shot_0")
                && !p.contains("ringout")
        });
        // BUG-084: the retail `mp40_fire.bsc` and `ppsh_41_fire.bsc` (class
        // `weapon_lmg`) play only these loops, about 18 rounds at 105 ms each. The
        // single-shot pools above are one round and a 1.5 s tail: through the 1.35 s
        // burst gate an MP40 squad sounded like one round a second.
        load_matching(&mut pools.mp40_burst, 2, &is_mp40_burst_loop);
        load_matching(&mut pools.ppsh_burst, 4, &is_ppsh_burst_loop);
        load_matching(&mut pools.ptrs, 3, &|p| {
            p.starts_with("data/sound/wav/weapons/ptrs_at_rifle/ptrs_41_fire/ptrs_41_fire_0")
        });
        // Sustained automatic-fire bodies from the retail fire banks.
        // The old Maxim load kept `maxim_1910_v1_01`–style one-shots (and skipped every
        // `*_lp_*`), and the MG42 directory load also pulled ringout tails. Those read as
        // a single pop. The fire `.bsc` files loop the clips below for the whole burst.
        load_matching(&mut pools.hmg_maxim, 2, &|p| {
            p.starts_with("data/sound/wav/weapons/maxim_1910/maxim_1910_fire/maxim_1910_v1_104_lp_")
        });
        load_matching(&mut pools.hmg_mg42, 2, &|p| {
            p.starts_with("data/sound/wav/weapons/mg42/mg_42_shots/mg_42_fast_fire_lp_")
        });
        load_matching(&mut pools.hmg_mg34, 2, &|p| {
            p.starts_with("data/sound/wav/weapons/mg42/mg_42_shots/mg_42_shots_lp_")
        });
        load_matching(&mut pools.hmg_dt, 2, &|p| {
            p.starts_with("data/sound/wav/weapons/dp-28_lmg/dp_28_shots/dp_28_shots_125ms_lp_")
        });
        load_matching(&mut pools.mg_impact, 3, &|p| {
            p.starts_with("data/sound/wav/impacts/50cal/50calimpactdirt/dirthit50cal0")
        });
        load_matching(&mut pools.voice_pin_sov, 2, &|p| pin_voice_file(Faction::Soviet, p));
        load_matching(&mut pools.voice_pin_weh, 2, &|p| pin_voice_file(Faction::Wehrmacht, p));
        load_matching(&mut pools.voice_pin_us, 2, &|p| pin_voice_file(Faction::UsForces, p));
        load_matching(&mut pools.voice_pin_okw, 2, &|p| pin_voice_file(Faction::Okw, p));
        load_matching(&mut pools.voice_pin_uk, 2, &|p| pin_voice_file(Faction::British, p));
        load_matching(&mut pools.cannon_soviet, 5, &|p| {
            p.starts_with("data/sound/wav/weapons/cannon/soviet/") && p.contains("body")
        });
        load_matching(&mut pools.cannon_german, 3, &|p| {
            p.starts_with("data/sound/wav/weapons/cannon/german/sfx_panzeriv_75mm_fire_")
        });
        load_matching(&mut pools.mortar_launch, 3, &|p| {
            p.starts_with("data/sound/wav/weapons/mortars/m1938_120mm_mortar/")
        });
        load_matching(&mut pools.mortar_incoming, 1, &|p| {
            p.ends_with("weapons/artillery/mortar_incoming/mortar_shell_incoming_lp.smf")
        });
        pools.mortar_incoming = pools.mortar_incoming.iter().filter_map(|wav| shape_mortar_whine(wav)).collect();
        load_matching(&mut pools.artillery_incoming, 2, &|p| {
            is_artillery_incoming_clip(p)
        });

        // 3. Armor ricochets, impacts, grenades, artillery, and fire loops
        load_matching(&mut pools.shell_ricochet, 7, &|p| {
            p.starts_with("data/sound/wav/impacts/shell_deflect_armor/")
        });
        load_matching(&mut pools.shell_impact, 4, &|p| {
            p.starts_with("data/sound/wav/impacts/he_shell_impacts/")
        });
        load_matching(&mut pools.armor_pierced, 7, &|p| {
            p.starts_with("data/sound/wav/impacts/shell_impact_armor/")
        });
        load_matching(&mut pools.explosion_grenade, 4, &|p| {
            p.starts_with("data/sound/wav/explosions/grenade/explosion_grenade_sml_")
                || p.starts_with("data/sound/wav/explosions/grenade/crack_explode_")
        });
        load_matching(&mut pools.explosion_artillery, 3, &|p| {
            p.starts_with("data/sound/wav/explosions/artillery/artillery_explosion_")
        });
        load_matching(&mut pools.fire_loop, 3, &|p| {
            p.starts_with("data/sound/wav/fire/fire_loops/fireloopa")
        });

        // 4. Vehicles: IL-2 pass-by and a looping T-34 drive gear.
        // Verified loop: `sov_tank_diesel_first_lp.smf` (fallback `diesel_tank_lp__first_gear.smf`).
        load_matching(&mut pools.il2_flyby, 3, &|p| {
            p.starts_with("data/sound/wav/vehicles/il_2_aircraft/il_2_passbys_0")
        });
        load_matching(&mut pools.t34_engine, 1, &|p| {
            p.ends_with("soviet_medium_diesel_tank_2/sov_tank_diesel_first_lp.smf")
        });
        if pools.t34_engine.is_empty() {
            load_matching(&mut pools.t34_engine, 1, &|p| {
                p.ends_with("diesel_tank/diesel_tank_lp__first_gear.smf")
            });
        }
        if pools.t34_engine.is_empty() {
            load_matching(&mut pools.t34_engine, 1, &|p| {
                p.ends_with("soviet_medium_diesel_tank_2/sov_tank_diesel_lowend_lp.smf")
            });
        }

        // 5. UI foley & event cues
        load_matching(&mut pools.ui_click, 3, &|p| {
            p.starts_with("data/sound/wav/ui/gun_foley_ui_sfx/x_x_ui_gunfoley_0")
        });
        load_matching(&mut pools.ui_event, 2, &|p| {
            p.ends_with("event_notification_generic.smf") || p.ends_with("unit_reveal_v2.smf")
        });
        load_matching(&mut pools.ui_research, 2, &is_research_started_clip);
        load_matching(&mut pools.ui_ping, 1, &|p| {
            p.ends_with("ui/in_game/attack_here_ping.smf")
        });
        if pools.ui_ping.is_empty() {
            load_matching(&mut pools.ui_ping, 1, &|p| {
                p.ends_with("event_notification_generic.smf")
            });
        }
        load_matching(&mut pools.ui_train, 2, &|p| {
            p.ends_with("building_select_hq_01.smf") || p.ends_with("building_select_tanks_01.smf")
        });
        for chime in LobbyChime::ALL {
            let mut clip = Vec::new();
            load_matching(&mut clip, 1, &|p| p.ends_with(lobby_chime_clip(chime)));
            pools.ui_lobby.extend(clip.pop().map(|clip| (chime, clip)));
        }

        // 6. Authentic Soviet unit English voice lines (Ogg Vorbis).
        // Select is `_sel_genge0` / `_slc_gengen` only. `_sel_` also hits cover (`_genc`),
        // garrison (`_gengep`, `_gar`) and building (`_bld`) lines, which sort first.
        // Order is `_akn_gengen` plus generic move `_mov_genge0`, never `_atk` / `_cap`.
        // Weapon crews are split: Maxim `_hmg`, mortar `_mtr`, ZiS-3 `_ant`.
        // T-34 select is `_sel_t34` only. `_sel_` in tank_medium starts at SU-76 (`_s76`).
        let sp_base = "data/sound/wav/speech/gameplay/soviet/order_confirmation/";
        let conscript_dir = format!("{sp_base}conscript_squad_2/");
        let engineer_dir = format!("{sp_base}combat_engineers/");
        let crew_dir = format!("{sp_base}weapon_crew/");
        let tank_dir = format!("{sp_base}tank_medium/");
        let guards_dir = format!("{sp_base}guard_troops/");
        let shocks_dir = format!("{sp_base}shock_troops/");
        load_matching(&mut pools.voice_conscript_sel, 5, &|p| {
            p.starts_with(&conscript_dir) && generic_select_line(p)
        });
        load_matching(&mut pools.voice_conscript_ord, 3, &|p| {
            p.starts_with(&conscript_dir) && p.contains("_akn_gengen") && generic_order_line(p)
        });
        load_matching(&mut pools.voice_conscript_ord, 6, &|p| {
            p.starts_with(&conscript_dir) && p.contains("_mov_genge0") && generic_order_line(p)
        });
        load_matching(&mut pools.voice_conscript_mol, 4, &|p| {
            p.starts_with(&conscript_dir) && p.contains("_abt_mol")
        });
        load_matching(&mut pools.voice_conscript_ret, 4, &|p| {
            p.starts_with(&conscript_dir) && p.contains("_ret_gengen")
        });
        load_matching(&mut pools.voice_engineer_sel, 4, &|p| {
            p.starts_with(&engineer_dir) && generic_select_line(p)
        });
        load_matching(&mut pools.voice_engineer_ord, 3, &|p| {
            p.starts_with(&engineer_dir) && p.contains("_akn_gengen") && generic_order_line(p)
        });
        load_matching(&mut pools.voice_engineer_ord, 5, &|p| {
            p.starts_with(&engineer_dir) && p.contains("_mov_genge0") && generic_order_line(p)
        });
        load_matching(&mut pools.voice_hmg_sel, 4, &|p| {
            p.starts_with(&crew_dir) && p.contains("_sel_hmg") && !banned_voice_line(p)
        });
        load_matching(&mut pools.voice_hmg_ord, 3, &|p| {
            p.starts_with(&crew_dir) && p.contains("_mov_hmg") && !banned_voice_line(p)
        });
        load_matching(&mut pools.voice_hmg_ord, 4, &|p| {
            p.starts_with(&crew_dir) && p.contains("_akn_gengen") && generic_order_line(p)
        });
        load_matching(&mut pools.voice_mortar_sel, 4, &|p| {
            p.starts_with(&crew_dir) && p.contains("_sel_mtr") && !banned_voice_line(p)
        });
        load_matching(&mut pools.voice_mortar_ord, 3, &|p| {
            p.starts_with(&crew_dir) && p.contains("_mov_mtr") && !banned_voice_line(p)
        });
        load_matching(&mut pools.voice_mortar_ord, 4, &|p| {
            p.starts_with(&crew_dir) && p.contains("_akn_gengen") && generic_order_line(p)
        });
        load_matching(&mut pools.voice_atgun_sel, 4, &|p| {
            p.starts_with(&crew_dir) && p.contains("_sel_ant") && !banned_voice_line(p)
        });
        load_matching(&mut pools.voice_atgun_ord, 3, &|p| {
            p.starts_with(&crew_dir) && p.contains("_mov_ant") && !banned_voice_line(p)
        });
        load_matching(&mut pools.voice_atgun_ord, 4, &|p| {
            p.starts_with(&crew_dir) && p.contains("_akn_gengen") && generic_order_line(p)
        });
        load_matching(&mut pools.voice_tank_sel, 4, &|p| {
            p.starts_with(&tank_dir) && p.contains("_sel_t34") && !banned_voice_line(p)
        });
        load_matching(&mut pools.voice_tank_ord, 3, &|p| {
            p.starts_with(&tank_dir) && p.contains("_akn_gengen") && generic_order_line(p)
        });
        load_matching(&mut pools.voice_tank_ord, 5, &|p| {
            p.starts_with(&tank_dir)
                && !banned_voice_line(p)
                && (p.contains("_mov_genge0")
                    || p.contains("_mov_gengen")
                    || p.contains("_mov_t34"))
        });
        // `banned_voice_line` strips every `t70` stem so the T-34 pool stays a T-34.
        // The T-70M needs its own select and move lines from the same folder.
        load_matching(&mut pools.voice_t70_sel, 4, &|p| {
            p.starts_with(&tank_dir)
                && p.contains("t70")
                && p.contains("_sel_")
                && dedicated_vehicle_line(p)
        });
        load_matching(&mut pools.voice_t70_ord, 4, &|p| {
            p.starts_with(&tank_dir)
                && p.contains("t70")
                && (p.contains("_mov_") || p.contains("_akn_"))
                && dedicated_vehicle_line(p)
        });
        let armored_dir = format!("{sp_base}armored_car/");
        load_matching(&mut pools.voice_scout_sel, 4, &|p| {
            p.starts_with(&armored_dir) && p.contains("_sel_") && dedicated_vehicle_line(p)
        });
        load_matching(&mut pools.voice_scout_ord, 4, &|p| {
            p.starts_with(&armored_dir)
                && (p.contains("_mov_") || p.contains("_akn_"))
                && dedicated_vehicle_line(p)
        });
        load_matching(&mut pools.voice_guards_sel, 4, &|p| {
            p.starts_with(&guards_dir) && generic_select_line(p)
        });
        load_matching(&mut pools.voice_guards_ord, 3, &|p| {
            p.starts_with(&guards_dir) && p.contains("_akn_gengen") && generic_order_line(p)
        });
        load_matching(&mut pools.voice_guards_ord, 5, &|p| {
            p.starts_with(&guards_dir) && p.contains("_mov_genge0") && generic_order_line(p)
        });
        load_matching(&mut pools.voice_shocks_sel, 4, &|p| {
            p.starts_with(&shocks_dir) && generic_select_line(p)
        });
        load_matching(&mut pools.voice_shocks_ord, 3, &|p| {
            p.starts_with(&shocks_dir) && p.contains("_akn_gengen") && generic_order_line(p)
        });
        load_matching(&mut pools.voice_shocks_ord, 5, &|p| {
            p.starts_with(&shocks_dir) && p.contains("_mov_genge0") && generic_order_line(p)
        });
        load_matching(&mut pools.voice_il2, 4, &|p| {
            p.starts_with(&format!("{sp_base}il2_pilot/"))
        });

        load_matching(&mut pools.battle_chatter, 6, &|p| {
            p.starts_with("data/sound/wav/speech/gameplay/soviet/battle_chatter/")
                && (p.contains("soviet_generic_soldier_1/") || p.contains("squad_battle_chatter/"))
                && general_chatter(p)
        });
        if pools.battle_chatter.len() < 6 {
            load_matching(&mut pools.battle_chatter, 6, &|p| {
                p.starts_with("data/sound/wav/speech/gameplay/soviet/battle_chatter/")
                    && !p.contains("soviet_generic_soldier_1/")
                    && !p.contains("squad_battle_chatter/")
                    && general_chatter(p)
            });
        }

        // 7. Soviet Intelligence Officer (multiplayer announcer)
        let ann =
            "data/sound/wav/speech/gameplay/soviet/order_confirmation/soviet_intelligence_officer/";
        load_matching(&mut pools.ann_conscript, 2, &|p| {
            p.starts_with(ann) && p.contains("sb_int_unc_cnsgen")
        });
        load_matching(&mut pools.ann_engineer, 2, &|p| {
            p.starts_with(ann) && p.contains("sb_int_unc_enggen")
        });
        load_matching(&mut pools.ann_maxim, 2, &|p| {
            p.starts_with(ann) && p.contains("sb_int_unc_maxgen")
        });
        load_matching(&mut pools.ann_mortar, 2, &|p| {
            p.starts_with(ann) && p.contains("sb_int_unc_mtrgen")
        });
        load_matching(&mut pools.ann_at, 2, &|p| {
            p.starts_with(ann) && p.contains("sb_int_unc_antgen")
        });
        load_matching(&mut pools.ann_t34, 2, &|p| {
            p.starts_with(ann) && p.contains("sb_int_unc_t34gen")
        });
        load_matching(&mut pools.ann_t70, 2, &|p| {
            p.starts_with(ann) && p.contains("sb_int_unc_t70gen")
        });
        load_matching(&mut pools.ann_scout, 2, &|p| {
            p.starts_with(ann) && p.contains("sb_int_unc_arcgen")
        });
        load_matching(&mut pools.ann_halftrack, 2, &|p| {
            p.starts_with(ann) && p.contains("sb_int_unc_hftgen")
        });
        load_matching(&mut pools.ann_guards, 2, &|p| {
            p.starts_with(ann) && p.contains("sb_int_unc_grdgen")
        });
        load_matching(&mut pools.ann_shocks, 2, &|p| {
            p.starts_with(ann) && p.contains("sb_int_unc_shkgen")
        });
        load_matching(&mut pools.ann_kv1, 2, &|p| {
            p.starts_with(ann) && p.contains("sb_int_unc_kv1gen")
        });
        load_matching(&mut pools.ann_is2, 2, &|p| {
            p.starts_with(ann) && p.contains("sb_int_unc_is2gen")
        });
        load_matching(&mut pools.ann_point_lost, 3, &|p| {
            p.starts_with(ann) && p.contains("sb_int_lsp_gengen")
        });
        load_matching(&mut pools.ann_sector_lost, 3, &|p| {
            p.starts_with(ann) && p.contains("sb_int_lts_gengen")
        });
        load_matching(&mut pools.ann_enemy_300, 2, &|p| {
            p.starts_with(ann) && p.contains("sb_int_ets_300gen")
        });
        load_matching(&mut pools.ann_enemy_200, 2, &|p| {
            p.starts_with(ann) && p.contains("sb_int_ets_200gen")
        });
        load_matching(&mut pools.ann_enemy_100, 1, &|p| {
            p.starts_with(ann) && p.contains("sb_int_ets_100gen")
        });
        load_matching(&mut pools.ann_enemy_50, 1, &|p| {
            p.starts_with(ann) && p.contains("sb_int_ets_050gen")
        });
        load_matching(&mut pools.ann_friendly_300, 2, &|p| {
            p.starts_with(ann) && p.contains("sb_int_fts_300gen")
        });
        load_matching(&mut pools.ann_friendly_200, 2, &|p| {
            p.starts_with(ann) && p.contains("sb_int_fts_200gen")
        });
        load_matching(&mut pools.ann_friendly_100, 1, &|p| {
            p.starts_with(ann) && p.contains("sb_int_fts_100gen")
        });
        load_matching(&mut pools.ann_friendly_50, 1, &|p| {
            p.starts_with(ann) && p.contains("sb_int_fts_050gen")
        });
        load_matching(&mut pools.ann_victory, 2, &|p| {
            p.starts_with(ann) && p.contains("sb_int_gmo_wingen")
        });
        load_matching(&mut pools.ann_defeat, 2, &|p| {
            p.starts_with(ann) && p.contains("sb_int_gmo_losgen")
        });
        load_matching(&mut pools.ann_hq, 2, &|p| {
            p.starts_with(ann) && p.contains("sb_int_hqa_gengen")
        });
        load_matching(&mut pools.ann_ability, 2, &|p| {
            p.starts_with(ann) && p.contains("sb_int_par_gengen")
        });

        load_new_faction_audio(vfs, &all_smf, &mut pools);

        // Fallbacks if `_sel_` tag was named differently for a given unit
        if pools.voice_conscript_sel.is_empty() {
            pools.voice_conscript_sel = pools.voice_conscript_ord.clone();
        }
        if pools.voice_engineer_sel.is_empty() {
            pools.voice_engineer_sel = pools.voice_engineer_ord.clone();
        }
        if pools.voice_hmg_sel.is_empty() {
            pools.voice_hmg_sel = pools.voice_hmg_ord.clone();
        }
        if pools.voice_mortar_sel.is_empty() {
            pools.voice_mortar_sel = pools.voice_mortar_ord.clone();
        }
        if pools.voice_atgun_sel.is_empty() {
            pools.voice_atgun_sel = pools.voice_atgun_ord.clone();
        }
        if pools.voice_tank_sel.is_empty() {
            pools.voice_tank_sel = pools.voice_tank_ord.clone();
        }
        if pools.voice_t70_sel.is_empty() {
            pools.voice_t70_sel = pools.voice_t70_ord.clone();
        }
        if pools.voice_scout_sel.is_empty() {
            pools.voice_scout_sel = pools.voice_scout_ord.clone();
        }
        // A missing sniper crack stays silent. Cloning the rifle body made the
        // shot the quiet foley BUG-113 is about.
        if pools.voice_guards_sel.is_empty() {
            pools.voice_guards_sel = pools.voice_guards_ord.clone();
        }
        if pools.voice_shocks_sel.is_empty() {
            pools.voice_shocks_sel = pools.voice_shocks_ord.clone();
        }

        pools.m21 = RawM21Pools::load(vfs, &all_smf);
        pools.vehicle_voice = RawVehicleVoicePools::load(vfs, &all_smf);
        pools.unit_ready = RawUnitReadyPools::load(vfs, &all_smf);
        pools.m31 = RawM31Pools::load(vfs, &all_smf);
        pools.m38 = RawM38Pools::load(vfs, &all_smf);
        pools.m66 = RawM66Pools::load(vfs);
        pools.ordnance = ordnance::RawOrdnancePools::load(vfs);
        pools.flames = flame_roar::RawFlameRoars::load(vfs);

        let clip_count = count_raw_clips(&pools);
        Self { pools, clip_count }
    }
}

fn count_raw_clips(pools: &RawAudioPools) -> usize {
    pools.music_ambient.len()
        + pools.music_combat.len()
        + pools.rifle.len()
        + pools.sniper_crack.len()
        + pools.smg.len()
        + pools.mp40_burst.len()
        + pools.kar98.len()
        + pools.ppsh.len()
        + pools.ppsh_burst.len()
        + pools.ptrs.len()
        + pools.hmg_maxim.len()
        + pools.hmg_mg42.len()
        + pools.cannon_soviet.len()
        + pools.cannon_german.len()
        + pools.mortar_launch.len()
        + pools.mortar_incoming.len()
        + pools.artillery_incoming.len()
        + pools.shell_ricochet.len()
        + pools.shell_impact.len()
        + pools.armor_pierced.len()
        + pools.explosion_grenade.len()
        + pools.explosion_artillery.len()
        + pools.fire_loop.len()
        + pools.il2_flyby.len()
        + pools.t34_engine.len()
        + pools.ui_click.len()
        + pools.ui_event.len()
        + pools.ui_research.len()
        + pools.ui_ping.len()
        + pools.ui_train.len()
        + pools.ui_lobby.len()
        + pools.voice_conscript_sel.len()
        + pools.voice_conscript_ord.len()
        + pools.voice_conscript_mol.len()
        + pools.voice_conscript_ret.len()
        + pools.voice_engineer_sel.len()
        + pools.voice_engineer_ord.len()
        + pools.voice_hmg_sel.len()
        + pools.voice_hmg_ord.len()
        + pools.voice_mortar_sel.len()
        + pools.voice_mortar_ord.len()
        + pools.voice_atgun_sel.len()
        + pools.voice_atgun_ord.len()
        + pools.voice_tank_sel.len()
        + pools.voice_tank_ord.len()
        + pools.voice_t70_sel.len()
        + pools.voice_t70_ord.len()
        + pools.voice_scout_sel.len()
        + pools.voice_scout_ord.len()
        + pools.voice_guards_sel.len()
        + pools.voice_guards_ord.len()
        + pools.voice_shocks_sel.len()
        + pools.voice_shocks_ord.len()
        + pools.voice_il2.len()
        + pools.battle_chatter.len()
        + pools.ann_conscript.len()
        + pools.ann_engineer.len()
        + pools.ann_maxim.len()
        + pools.ann_mortar.len()
        + pools.ann_at.len()
        + pools.ann_t34.len()
        + pools.ann_t70.len()
        + pools.ann_scout.len()
        + pools.ann_halftrack.len()
        + pools.ann_guards.len()
        + pools.ann_shocks.len()
        + pools.ann_kv1.len()
        + pools.ann_is2.len()
        + pools.ann_point_lost.len()
        + pools.ann_sector_lost.len()
        + pools.ann_enemy_300.len()
        + pools.ann_enemy_200.len()
        + pools.ann_enemy_100.len()
        + pools.ann_enemy_50.len()
        + pools.ann_friendly_300.len()
        + pools.ann_friendly_200.len()
        + pools.ann_friendly_100.len()
        + pools.ann_friendly_50.len()
        + pools.ann_victory.len()
        + pools.ann_defeat.len()
        + pools.ann_hq.len()
        + pools.ann_ability.len()
        + pools.garand.len()
        + pools.hmg_50cal.len()
        + pools.cannon_us.len()
        + pools.enfield.len()
        + pools.vickers.len()
        + pools.cannon_british.len()
        + pools.mp44.len()
        + pools.cannon_okw.len()
        + pools.weh.clip_count()
        + pools.us.clip_count()
        + pools.okw.clip_count()
        + pools.british.clip_count()
        + pools.hmg_mg34.len()
        + pools.hmg_dt.len()
        + pools.mg_impact.len()
        + pools.voice_pin_sov.len()
        + pools.voice_pin_weh.len()
        + pools.voice_pin_us.len()
        + pools.voice_pin_okw.len()
        + pools.voice_pin_uk.len()
        + pools.m21.clip_count()
        + pools.vehicle_voice.clip_count()
        + pools.unit_ready.clip_count()
        + pools.m31.clip_count()
        + pools.m38.clip_count()
        + pools.m66.clip_count()
        + pools.ordnance.clip_count()
        + pools.flames.clip_count()
}

type ClipPred = Box<dyn Fn(&str) -> bool>;

fn push_dir_tag(
    specs: &mut Vec<(usize, ClipPred)>,
    max_n: usize,
    dir: &'static str,
    tag: &'static str,
) {
    specs.push((
        max_n,
        Box::new(move |p: &str| p.starts_with(dir) && p.contains(tag)),
    ));
}

/// Action-specific barks that a loose `_sel_` / `_akn_` search also matches.
/// `s76` / `s85` / `t70` are the SU-76, SU-85 and T-70 lines mixed into `tank_medium/`.
/// T-70 and scout lines live beside action barks. Drop the action tags without
/// the `t70` ban that keeps those stems out of the T-34 pool.
fn dedicated_vehicle_line(path: &str) -> bool {
    const BAD: &[&str] = &["_nw_", "_atk", "_gar", "_bld", "_cap", "_bkr", "_tnc"];
    !BAD.iter().any(|tok| path.contains(tok))
}

fn banned_voice_line(path: &str) -> bool {
    const BAD: &[&str] = &[
        "_gar", "_bld", "_cap", "_atk", "_bkr", "_tnc", "_veh", "_gengep", "_genc0", "_gencs",
        "_gencw", "_nw_", "s76", "su76", "s85", "su85", "_kv", "t70", "_cplgen", "_flt",
    ];
    BAD.iter().any(|tok| path.contains(tok))
}

/// Generic selection only. Verified stem is `_sel_genge0` (there is no `_sel_gengen`
/// on these squads). `_slc_gengen` is accepted where an archive still uses it.
fn generic_select_line(path: &str) -> bool {
    if banned_voice_line(path) {
        return false;
    }
    path.contains("_sel_genge0")
        || path.contains("_sel_gengen")
        || path.contains("_slc_genge0")
        || path.contains("_slc_gengen")
}

/// Generic acknowledge / move. Verified stems are `_akn_gengen` and `_mov_genge0`.
fn generic_order_line(path: &str) -> bool {
    if banned_voice_line(path) {
        return false;
    }
    path.contains("_akn_gengen") || path.contains("_mov_genge0") || path.contains("_mov_gengen")
}

fn push_generic_sel(specs: &mut Vec<(usize, ClipPred)>, max_n: usize, dir: &'static str) {
    push_pred(specs, max_n, move |p: &str| {
        p.starts_with(dir) && generic_select_line(p)
    });
}

fn push_generic_ord(specs: &mut Vec<(usize, ClipPred)>, max_n: usize, dir: &'static str) {
    push_pred(specs, max_n, move |p: &str| {
        p.starts_with(dir) && generic_order_line(p)
    });
}

fn push_pred(
    specs: &mut Vec<(usize, ClipPred)>,
    max_n: usize,
    pred: impl Fn(&str) -> bool + 'static,
) {
    specs.push((max_n, Box::new(pred)));
}

/// One VFS pass. Each pool keeps the first `max_n` files that decode, in archive order.
fn fill_pools(vfs: &Vfs, all_smf: &[String], specs: &[(usize, ClipPred)]) -> Vec<Vec<Vec<u8>>> {
    let n = specs.len();
    let mut buckets = vec![Vec::new(); n];
    let mut open = n;
    for path in all_smf {
        if open == 0 {
            break;
        }
        if !path.contains("/weapons/") && !path.contains("/speech/") {
            continue;
        }
        for (i, (max_n, pred)) in specs.iter().enumerate() {
            if buckets[i].len() >= *max_n || !pred(path) {
                continue;
            }
            let Ok(raw) = vfs.read(path) else {
                continue;
            };
            let Some(decoded) = decode_smf(&raw) else {
                continue;
            };
            buckets[i].push(decoded);
            if buckets[i].len() == *max_n {
                open -= 1;
            }
        }
    }
    buckets
}

fn take_bucket(iter: &mut std::vec::IntoIter<Vec<Vec<u8>>>) -> Vec<Vec<u8>> {
    iter.next().unwrap_or_default()
}

fn take_weh_speech(iter: &mut std::vec::IntoIter<Vec<Vec<u8>>>) -> RawFactionSpeech {
    RawFactionSpeech {
        line_sel: take_bucket(iter),
        line_ord: take_bucket(iter),
        line_grenade: take_bucket(iter),
        line_at_grenade: take_bucket(iter),
        line_retreat: take_bucket(iter),
        pioneer_sel: take_bucket(iter),
        pioneer_ord: take_bucket(iter),
        tank_sel: take_bucket(iter),
        tank_ord: take_bucket(iter),
        ann_ready: take_bucket(iter),
        ann_lost: take_bucket(iter),
        ann_victory: take_bucket(iter),
        ann_defeat: take_bucket(iter),
    }
}

fn take_line_tank_speech(iter: &mut std::vec::IntoIter<Vec<Vec<u8>>>) -> RawFactionSpeech {
    RawFactionSpeech {
        line_sel: take_bucket(iter),
        line_ord: take_bucket(iter),
        line_grenade: Vec::new(),
        line_at_grenade: Vec::new(),
        line_retreat: Vec::new(),
        pioneer_sel: Vec::new(),
        pioneer_ord: Vec::new(),
        tank_sel: take_bucket(iter),
        tank_ord: take_bucket(iter),
        ann_ready: take_bucket(iter),
        ann_lost: take_bucket(iter),
        ann_victory: take_bucket(iter),
        ann_defeat: take_bucket(iter),
    }
}

/// Signature weapons plus compact select/order and announcer cues for the
/// factions that are not already covered by the Soviet speech bank.
///
/// Caps are sized so the whole preload stays under 310 clips: eastern-front
/// pools max out near 210 once Maxim, mortar and ZiS-3 each have their own
/// barks, and these specs add at most 90.
fn load_new_faction_audio(vfs: &Vfs, all_smf: &[String], pools: &mut RawAudioPools) {
    const N_WEAPON: usize = 3;
    const N_LINE_SEL: usize = 3;
    const N_LINE_ORD: usize = 2;
    const N_PIO: usize = 3;
    const N_TANK: usize = 2;
    const N_ANN_END: usize = 2;
    const N_ANN_STATUS: usize = 1;

    const WEH_GRE: &str =
        "data/sound/wav/speech/gameplay/german/event_confirmation/german_grenadiers/";
    const WEH_PIO: &str =
        "data/sound/wav/speech/gameplay/german/event_confirmation/german_pioneer_squad/";
    const WEH_TANK: &str =
        "data/sound/wav/speech/gameplay/german/event_confirmation/german_medium_tank/";
    const WEH_ANN: &str = "data/sound/wav/speech/gameplay/german/event_confirmation/german_intel/";

    const US_RIFLE: &str = "data/sound/wav/speech/xp1/gameplay/aef/event_confirmation/rifleman_1/";
    const US_TANK: &str = "data/sound/wav/speech/xp1/gameplay/aef/event_confirmation/tank_medium/";
    const US_ANN: &str = "data/sound/wav/speech/xp1/gameplay/aef/event_confirmation/intel/";

    const OKW_VOLK: &str =
        "data/sound/wav/speech/xp1/gameplay/west_german/event_confirmation/volksgrenadier/";
    const OKW_TANK: &str =
        "data/sound/wav/speech/xp1/gameplay/west_german/event_confirmation/tank_medium/";
    const OKW_ANN: &str =
        "data/sound/wav/speech/xp1/gameplay/west_german/event_confirmation/wgerman_intel/";

    const UK_INF: &str = "data/sound/wav/speech/xp2/gameplay/tommy/";
    const UK_TANK: &str = "data/sound/wav/speech/xp2/gameplay/medium_tank/";
    const UK_ANN: &str = "data/sound/wav/speech/xp2/gameplay/intel/";

    let mut specs: Vec<(usize, ClipPred)> = Vec::with_capacity(42);

    push_pred(&mut specs, N_WEAPON, |p| {
        p.starts_with("data/sound/wav/weapons/aef/m1_garand/") && p.contains("rifle_shot")
    });
    push_pred(&mut specs, N_WEAPON, |p| {
        // Retail `aef_m2hb_firing.bsc` / `vehicle_m2hb_50cal_fire.bsc`. Ringouts are the
        // stop tail, which is what made the .50 cal sound like a weak single shot.
        p.starts_with("data/sound/wav/weapons/aef/hmg_50cal_alt/mg_50cal_fire_v2_115ms_lp_")
    });
    // M31: the US tank cannon was `57mm_ap_round_fire_0N` (-23 to -24 dBFS RMS), a
    // distant-sounding AP round; the Sherman's report is `sherman_75mm_fire_0N`
    // (-14 dBFS RMS, peak 0 dBFS).
    push_pred(&mut specs, N_WEAPON, |p| {
        p.starts_with("data/sound/wav/weapons/cannon/aef/sherman_75mm_fire_")
    });
    push_pred(&mut specs, N_WEAPON, |p| {
        p.starts_with("data/sound/wav/weapons/british/enfield_rifle/lee_enfield_rifle_fire_")
    });
    push_pred(&mut specs, N_WEAPON, |p| {
        // Retail `uk_vickers_hmg_fire.bsc` body. `uk_vickers_fire_0N` are single shots.
        p.starts_with("data/sound/wav/weapons/british/vickers_mg/uk_vickers_120ms_lp_")
            && !p.contains("mech")
    });
    push_pred(&mut specs, N_WEAPON, |p| {
        p.starts_with("data/sound/wav/weapons/cannon/british/british_75mm_fire_")
    });
    // M31: the StG 44 pool held only `mp_44_fire_0N_ringout`, the quiet stop tails
    // (-25 to -27 dBFS RMS, peaks near -9 dBFS); the shots are the 1.9 s
    // `mp_44_fire_100ms_lp_1/2` bursts (-10 dBFS RMS, peak -0.2 dBFS).
    push_pred(&mut specs, N_WEAPON, |p| {
        p.starts_with("data/sound/wav/weapons/mp_44/mp_44_shots/mp_44_fire_100ms_lp_")
    });
    push_pred(&mut specs, N_WEAPON, |p| {
        p.starts_with("data/sound/wav/weapons/cannon/west_german/")
            && p.contains("king_tiger_fire_body")
    });

    push_generic_sel(&mut specs, N_LINE_SEL, WEH_GRE);
    push_generic_ord(&mut specs, N_LINE_ORD, WEH_GRE);
    push_dir_tag(&mut specs, 3, WEH_GRE, "xb_gre_abt_riggen");
    push_dir_tag(&mut specs, 3, WEH_GRE, "xb_gre_abt_pzfgen");
    push_dir_tag(&mut specs, 3, WEH_GRE, "xb_gre_ret_gengen");
    push_generic_sel(&mut specs, N_PIO, WEH_PIO);
    push_generic_ord(&mut specs, N_PIO, WEH_PIO);
    push_generic_sel(&mut specs, N_TANK, WEH_TANK);
    push_generic_ord(&mut specs, N_TANK, WEH_TANK);
    push_dir_tag(&mut specs, N_ANN_STATUS, WEH_ANN, "xb_gan_par_gengen");
    push_dir_tag(&mut specs, N_ANN_STATUS, WEH_ANN, "xb_gan_lsp_");
    push_dir_tag(&mut specs, N_ANN_END, WEH_ANN, "xb_gan_gmo_wingen");
    push_dir_tag(&mut specs, N_ANN_END, WEH_ANN, "xb_gan_gmo_losgen");

    push_generic_sel(&mut specs, N_LINE_SEL, US_RIFLE);
    push_generic_ord(&mut specs, N_LINE_ORD, US_RIFLE);
    push_generic_sel(&mut specs, N_TANK, US_TANK);
    push_generic_ord(&mut specs, N_TANK, US_TANK);
    push_dir_tag(&mut specs, N_ANN_STATUS, US_ANN, "ab_int_par_gengen");
    push_dir_tag(&mut specs, N_ANN_STATUS, US_ANN, "ab_int_lsp_");
    push_dir_tag(&mut specs, N_ANN_END, US_ANN, "ab_int_gmo_wingen");
    push_dir_tag(&mut specs, N_ANN_END, US_ANN, "ab_int_gmo_losgen");

    push_generic_sel(&mut specs, N_LINE_SEL, OKW_VOLK);
    push_generic_ord(&mut specs, N_LINE_ORD, OKW_VOLK);
    push_generic_sel(&mut specs, N_TANK, OKW_TANK);
    push_generic_ord(&mut specs, N_TANK, OKW_TANK);
    push_dir_tag(&mut specs, N_ANN_STATUS, OKW_ANN, "wb_int_par_gengen");
    push_dir_tag(&mut specs, N_ANN_STATUS, OKW_ANN, "wb_int_lsp_");
    push_dir_tag(&mut specs, N_ANN_END, OKW_ANN, "wb_int_gmo_wingen");
    push_dir_tag(&mut specs, N_ANN_END, OKW_ANN, "wb_int_gmo_losgen");

    push_generic_sel(&mut specs, N_LINE_SEL, UK_INF);
    push_generic_ord(&mut specs, N_LINE_ORD, UK_INF);
    push_generic_sel(&mut specs, N_TANK, UK_TANK);
    push_generic_ord(&mut specs, N_TANK, UK_TANK);
    push_dir_tag(&mut specs, N_ANN_STATUS, UK_ANN, "cb_int_par_gengen");
    push_dir_tag(&mut specs, N_ANN_STATUS, UK_ANN, "cb_int_lsp_");
    push_dir_tag(&mut specs, N_ANN_END, UK_ANN, "cb_int_gmo_wingen");
    push_dir_tag(&mut specs, N_ANN_END, UK_ANN, "cb_int_gmo_losgen");

    assert_eq!(
        specs.len(),
        45,
        "faction audio spec count drifted from the takes"
    );
    let buckets = fill_pools(vfs, all_smf, &specs);
    let mut iter = buckets.into_iter();
    pools.garand = take_bucket(&mut iter);
    pools.hmg_50cal = take_bucket(&mut iter);
    pools.cannon_us = take_bucket(&mut iter);
    pools.enfield = take_bucket(&mut iter);
    pools.vickers = take_bucket(&mut iter);
    pools.cannon_british = take_bucket(&mut iter);
    pools.mp44 = take_bucket(&mut iter);
    pools.cannon_okw = take_bucket(&mut iter);
    pools.weh = take_weh_speech(&mut iter);
    pools.us = take_line_tank_speech(&mut iter);
    pools.okw = take_line_tank_speech(&mut iter);
    pools.british = take_line_tank_speech(&mut iter);
    assert!(
        iter.next().is_none(),
        "faction audio buckets were not fully consumed"
    );
}

#[derive(Resource)]
pub struct AudioBank {
    /// No retail speech is loaded: alerts ring [`voice_alerts::warning_tone`] instead.
    speechless: bool,
    music_ambient: Vec<Handle<AudioSource>>,
    music_combat: Vec<Handle<AudioSource>>,
    rifle: Vec<Handle<AudioSource>>,
    sniper_crack: Vec<Handle<AudioSource>>,
    smg: Vec<Handle<AudioSource>>,
    mp40_burst: Vec<Handle<AudioSource>>,
    kar98: Vec<Handle<AudioSource>>,
    ppsh: Vec<Handle<AudioSource>>,
    ppsh_burst: Vec<Handle<AudioSource>>,
    ptrs: Vec<Handle<AudioSource>>,
    hmg_maxim: Vec<Handle<AudioSource>>,
    hmg_mg42: Vec<Handle<AudioSource>>,
    cannon_soviet: Vec<Handle<AudioSource>>,
    cannon_german: Vec<Handle<AudioSource>>,
    mortar_launch: Vec<Handle<AudioSource>>,
    mortar_incoming: Vec<Handle<AudioSource>>,
    artillery_incoming: Vec<Handle<AudioSource>>,
    shell_ricochet: Vec<Handle<AudioSource>>,
    shell_impact: Vec<Handle<AudioSource>>,
    armor_pierced: Vec<Handle<AudioSource>>,
    explosion_grenade: Vec<Handle<AudioSource>>,
    explosion_artillery: Vec<Handle<AudioSource>>,
    fire_loop: Vec<Handle<AudioSource>>,
    il2_flyby: Vec<Handle<AudioSource>>,
    t34_engine: Vec<Handle<AudioSource>>,
    ui_click: Vec<Handle<AudioSource>>,
    ui_event: Vec<Handle<AudioSource>>,
    /// Retail `upgrade_commence`, played when a technology is ordered.
    ui_research: Vec<Handle<AudioSource>>,
    ui_ping: Vec<Handle<AudioSource>>,
    ui_train: Vec<Handle<AudioSource>>,
    ui_lobby: HashMap<LobbyChime, Handle<AudioSource>>,
    countdown_ticks: [Handle<AudioSource>; COUNTDOWN_PITCHES.len()],
    /// The start of a match, a sound nothing else makes. Retail's hit already tells of the launch.
    opening_drum: Handle<AudioSource>,
    voice_conscript_sel: Vec<Handle<AudioSource>>,
    voice_conscript_ord: Vec<Handle<AudioSource>>,
    voice_conscript_mol: Vec<Handle<AudioSource>>,
    voice_conscript_ret: Vec<Handle<AudioSource>>,
    voice_engineer_sel: Vec<Handle<AudioSource>>,
    voice_engineer_ord: Vec<Handle<AudioSource>>,
    voice_hmg_sel: Vec<Handle<AudioSource>>,
    voice_hmg_ord: Vec<Handle<AudioSource>>,
    voice_mortar_sel: Vec<Handle<AudioSource>>,
    voice_mortar_ord: Vec<Handle<AudioSource>>,
    voice_atgun_sel: Vec<Handle<AudioSource>>,
    voice_atgun_ord: Vec<Handle<AudioSource>>,
    voice_tank_sel: Vec<Handle<AudioSource>>,
    voice_tank_ord: Vec<Handle<AudioSource>>,
    voice_t70_sel: Vec<Handle<AudioSource>>,
    voice_t70_ord: Vec<Handle<AudioSource>>,
    voice_scout_sel: Vec<Handle<AudioSource>>,
    voice_scout_ord: Vec<Handle<AudioSource>>,
    voice_guards_sel: Vec<Handle<AudioSource>>,
    voice_guards_ord: Vec<Handle<AudioSource>>,
    voice_shocks_sel: Vec<Handle<AudioSource>>,
    voice_shocks_ord: Vec<Handle<AudioSource>>,
    voice_il2: Vec<Handle<AudioSource>>,
    battle_chatter: Vec<Handle<AudioSource>>,
    ann_conscript: Vec<Handle<AudioSource>>,
    ann_engineer: Vec<Handle<AudioSource>>,
    ann_maxim: Vec<Handle<AudioSource>>,
    ann_mortar: Vec<Handle<AudioSource>>,
    ann_at: Vec<Handle<AudioSource>>,
    ann_t34: Vec<Handle<AudioSource>>,
    ann_t70: Vec<Handle<AudioSource>>,
    ann_scout: Vec<Handle<AudioSource>>,
    ann_halftrack: Vec<Handle<AudioSource>>,
    ann_guards: Vec<Handle<AudioSource>>,
    ann_shocks: Vec<Handle<AudioSource>>,
    ann_kv1: Vec<Handle<AudioSource>>,
    ann_is2: Vec<Handle<AudioSource>>,
    ann_point_lost: Vec<Handle<AudioSource>>,
    ann_sector_lost: Vec<Handle<AudioSource>>,
    ann_enemy_300: Vec<Handle<AudioSource>>,
    ann_enemy_200: Vec<Handle<AudioSource>>,
    ann_enemy_100: Vec<Handle<AudioSource>>,
    ann_enemy_50: Vec<Handle<AudioSource>>,
    ann_friendly_300: Vec<Handle<AudioSource>>,
    ann_friendly_200: Vec<Handle<AudioSource>>,
    ann_friendly_100: Vec<Handle<AudioSource>>,
    ann_friendly_50: Vec<Handle<AudioSource>>,
    ann_victory: Vec<Handle<AudioSource>>,
    ann_defeat: Vec<Handle<AudioSource>>,
    ann_hq: Vec<Handle<AudioSource>>,
    ann_ability: Vec<Handle<AudioSource>>,
    garand: Vec<Handle<AudioSource>>,
    hmg_50cal: Vec<Handle<AudioSource>>,
    cannon_us: Vec<Handle<AudioSource>>,
    enfield: Vec<Handle<AudioSource>>,
    vickers: Vec<Handle<AudioSource>>,
    cannon_british: Vec<Handle<AudioSource>>,
    mp44: Vec<Handle<AudioSource>>,
    cannon_okw: Vec<Handle<AudioSource>>,
    weh: FactionSpeech,
    us: FactionSpeech,
    okw: FactionSpeech,
    british: FactionSpeech,
    hmg_mg34: Vec<Handle<AudioSource>>,
    hmg_dt: Vec<Handle<AudioSource>>,
    mg_impact: Vec<Handle<AudioSource>>,
    voice_pin_sov: Vec<Handle<AudioSource>>,
    voice_pin_weh: Vec<Handle<AudioSource>>,
    voice_pin_us: Vec<Handle<AudioSource>>,
    voice_pin_okw: Vec<Handle<AudioSource>>,
    voice_pin_uk: Vec<Handle<AudioSource>>,
    m21: M21Bank,
    vehicle_voice: VehicleVoiceClips,
    unit_ready: HashMap<(Faction, &'static str), Vec<Handle<AudioSource>>>,
    m31: M31Bank,
    m38: M38Bank,
    m66: M66Bank,
    ordnance: ordnance::OrdnanceBank,
    flames: flame_roar::FlameBank,
}

/// The bytes of clips, each held once however many pools play it.
#[derive(Default)]
struct SharedClips {
    clips: HashSet<Arc<[u8]>>,
}

impl SharedClips {
    fn bytes_of(&mut self, clip: Vec<u8>) -> Arc<[u8]> {
        if let Some(same) = self.clips.get(clip.as_slice()) {
            return same.clone();
        }
        let bytes: Arc<[u8]> = clip.into();
        self.clips.insert(bytes.clone());
        bytes
    }

    /// Bytes held for all clips.
    fn held(&self) -> usize {
        self.clips.iter().map(|clip| clip.len()).sum()
    }
}

impl AudioBank {
    pub fn upload(pre: &mut PreloadedAudioBank, assets: &mut Assets<AudioSource>) -> Self {
        let mut shared = SharedClips::default();
        let mut up = |raws: &mut Vec<Vec<u8>>| -> Vec<Handle<AudioSource>> {
            // The bank keeps the clips from here on: no pool stays behind with its capacity.
            std::mem::take(raws).into_iter().map(|clip| assets.add(AudioSource { bytes: shared.bytes_of(clip) })).collect()
        };
        let p = &mut pre.pools;
        // Without an install nobody speaks and nothing rings: a made-up tone still warns.
        let speechless = p.m38.clips.is_empty() && p.m31.clip_count() == 0;
        if speechless {
            p.m31.alert_chime = vec![voice_alerts::warning_tone()];
        }
        let mut made_up = |wav: Vec<u8>| up(&mut vec![wav]).pop().unwrap_or_default();
        let (countdown_ticks, opening_drum) = (COUNTDOWN_PITCHES.map(|hz| made_up(countdown_tick_wav(hz))), made_up(opening_drum_wav()));
        let bank = Self {
            speechless,
            countdown_ticks,
            opening_drum,
            music_ambient: up(&mut p.music_ambient),
            music_combat: up(&mut p.music_combat),
            rifle: up(&mut p.rifle),
            sniper_crack: up(&mut p.sniper_crack),
            smg: up(&mut p.smg),
            mp40_burst: up(&mut p.mp40_burst),
            kar98: up(&mut p.kar98),
            ppsh: up(&mut p.ppsh),
            ppsh_burst: up(&mut p.ppsh_burst),
            ptrs: up(&mut p.ptrs),
            hmg_maxim: up(&mut p.hmg_maxim),
            hmg_mg42: up(&mut p.hmg_mg42),
            cannon_soviet: up(&mut p.cannon_soviet),
            cannon_german: up(&mut p.cannon_german),
            mortar_launch: up(&mut p.mortar_launch),
            mortar_incoming: up(&mut p.mortar_incoming),
            artillery_incoming: up(&mut p.artillery_incoming),
            shell_ricochet: up(&mut p.shell_ricochet),
            shell_impact: up(&mut p.shell_impact),
            armor_pierced: up(&mut p.armor_pierced),
            explosion_grenade: up(&mut p.explosion_grenade),
            explosion_artillery: up(&mut p.explosion_artillery),
            fire_loop: up(&mut p.fire_loop),
            il2_flyby: up(&mut p.il2_flyby),
            t34_engine: up(&mut p.t34_engine),
            ui_click: up(&mut p.ui_click),
            ui_event: up(&mut p.ui_event),
            ui_research: up(&mut p.ui_research),
            ui_ping: up(&mut p.ui_ping),
            ui_train: up(&mut p.ui_train),
            ui_lobby: std::mem::take(&mut p.ui_lobby)
                .into_iter()
                .filter_map(|(chime, clip)| Some((chime, up(&mut vec![clip]).pop()?)))
                .collect(),
            voice_conscript_sel: up(&mut p.voice_conscript_sel),
            voice_conscript_ord: up(&mut p.voice_conscript_ord),
            voice_conscript_mol: up(&mut p.voice_conscript_mol),
            voice_conscript_ret: up(&mut p.voice_conscript_ret),
            voice_engineer_sel: up(&mut p.voice_engineer_sel),
            voice_engineer_ord: up(&mut p.voice_engineer_ord),
            voice_hmg_sel: up(&mut p.voice_hmg_sel),
            voice_hmg_ord: up(&mut p.voice_hmg_ord),
            voice_mortar_sel: up(&mut p.voice_mortar_sel),
            voice_mortar_ord: up(&mut p.voice_mortar_ord),
            voice_atgun_sel: up(&mut p.voice_atgun_sel),
            voice_atgun_ord: up(&mut p.voice_atgun_ord),
            voice_tank_sel: up(&mut p.voice_tank_sel),
            voice_tank_ord: up(&mut p.voice_tank_ord),
            voice_t70_sel: up(&mut p.voice_t70_sel),
            voice_t70_ord: up(&mut p.voice_t70_ord),
            voice_scout_sel: up(&mut p.voice_scout_sel),
            voice_scout_ord: up(&mut p.voice_scout_ord),
            voice_guards_sel: up(&mut p.voice_guards_sel),
            voice_guards_ord: up(&mut p.voice_guards_ord),
            voice_shocks_sel: up(&mut p.voice_shocks_sel),
            voice_shocks_ord: up(&mut p.voice_shocks_ord),
            voice_il2: up(&mut p.voice_il2),
            battle_chatter: up(&mut p.battle_chatter),
            ann_conscript: up(&mut p.ann_conscript),
            ann_engineer: up(&mut p.ann_engineer),
            ann_maxim: up(&mut p.ann_maxim),
            ann_mortar: up(&mut p.ann_mortar),
            ann_at: up(&mut p.ann_at),
            ann_t34: up(&mut p.ann_t34),
            ann_t70: up(&mut p.ann_t70),
            ann_scout: up(&mut p.ann_scout),
            ann_halftrack: up(&mut p.ann_halftrack),
            ann_guards: up(&mut p.ann_guards),
            ann_shocks: up(&mut p.ann_shocks),
            ann_kv1: up(&mut p.ann_kv1),
            ann_is2: up(&mut p.ann_is2),
            ann_point_lost: up(&mut p.ann_point_lost),
            ann_sector_lost: up(&mut p.ann_sector_lost),
            ann_enemy_300: up(&mut p.ann_enemy_300),
            ann_enemy_200: up(&mut p.ann_enemy_200),
            ann_enemy_100: up(&mut p.ann_enemy_100),
            ann_enemy_50: up(&mut p.ann_enemy_50),
            ann_friendly_300: up(&mut p.ann_friendly_300),
            ann_friendly_200: up(&mut p.ann_friendly_200),
            ann_friendly_100: up(&mut p.ann_friendly_100),
            ann_friendly_50: up(&mut p.ann_friendly_50),
            ann_victory: up(&mut p.ann_victory),
            ann_defeat: up(&mut p.ann_defeat),
            ann_hq: up(&mut p.ann_hq),
            ann_ability: up(&mut p.ann_ability),
            garand: up(&mut p.garand),
            hmg_50cal: up(&mut p.hmg_50cal),
            cannon_us: up(&mut p.cannon_us),
            enfield: up(&mut p.enfield),
            vickers: up(&mut p.vickers),
            cannon_british: up(&mut p.cannon_british),
            mp44: up(&mut p.mp44),
            cannon_okw: up(&mut p.cannon_okw),
            weh: p.weh.upload(&mut up),
            us: p.us.upload(&mut up),
            okw: p.okw.upload(&mut up),
            british: p.british.upload(&mut up),
            hmg_mg34: up(&mut p.hmg_mg34),
            hmg_dt: up(&mut p.hmg_dt),
            mg_impact: up(&mut p.mg_impact),
            voice_pin_sov: up(&mut p.voice_pin_sov),
            voice_pin_weh: up(&mut p.voice_pin_weh),
            voice_pin_us: up(&mut p.voice_pin_us),
            voice_pin_okw: up(&mut p.voice_pin_okw),
            voice_pin_uk: up(&mut p.voice_pin_uk),
            m21: p.m21.upload(&mut up),
            vehicle_voice: p.vehicle_voice.upload(&mut up),
            unit_ready: p.unit_ready.upload(&mut up),
            m31: p.m31.upload(&mut up),
            m38: p.m38.upload(&mut up),
            m66: p.m66.upload(&mut up),
            ordnance: p.ordnance.upload(&mut up),
            flames: p.flames.upload(&mut up),
        };
        info!("Sound: {} different clips, {} MiB", shared.clips.len(), shared.held() >> 20);
        bank
    }

    /// Spawn the ambient and combat stems together so they stay bar-aligned.
    pub fn spawn_music(&self, commands: &mut Commands) {
        if let Some(track) = self.music_ambient.first() {
            commands.spawn((
                AudioPlayer::new(track.clone()),
                PlaybackSettings::LOOP.with_volume(Volume::Linear(MIX_MUSIC_AMBIENT_GAIN)),
                (FlatSound(MIX_MUSIC_AMBIENT_GAIN), AudioBus::Music),
                BackgroundMusicTrack,
                AmbientMusicTrack,
            ));
        }
        if let Some(track) = self.music_combat.first() {
            commands.spawn((
                AudioPlayer::new(track.clone()),
                PlaybackSettings::LOOP.with_volume(Volume::Linear(0.0)),
                BackgroundMusicTrack,
                CombatMusicTrack,
            ));
        }
        self.spawn_tank_engines(commands);
    }

    /// One drive-gear loop. Stays at volume 0 until a tank is actually moving.
    fn spawn_tank_engines(&self, commands: &mut Commands) {
        let Some(drive) = self.t34_engine.first() else {
            return;
        };
        commands.spawn((
            AudioPlayer::new(drive.clone()),
            PlaybackSettings::LOOP.with_volume(Volume::Linear(0.0)),
            TankEngineLoop,
        ));
    }
}

#[derive(Resource)]
pub struct AudioDirector {
    pub muted: bool,
    pub music_enabled: bool,
    /// Until the next button click may sound.
    click_cd: f32,
    rng: u64,
    last_sim_tick: u64,
    last_ticker_id: u32,
    seen_grenade_ids: HashSet<u32>,
    /// Shells whose pre-impact incoming whistle has played (M27).
    whistled_grenade_ids: HashSet<u32>,
    /// Non-explosive throwables (Molotovs) in flight and where they land; the sim makes no
    /// explosion for them, so their glass-and-flame sound plays when they leave the air.
    flame_bottles: HashMap<u32, (f32, f32)>,
    seen_fire_ids: HashSet<u32>,
    /// Rounds, blasts and strike planes already heard (M85).
    ordnance: ordnance::OrdnanceEar,
    flames: flame_roar::FlameEar,
    last_point_owners: Vec<Option<TeamId>>,
    voice_cd: f32,
    rifle_cd: f32,
    /// Own clock so a sniper crack is not swallowed by the shared rifle gate.
    sniper_cd: f32,
    hmg_cd: f32,
    cannon_cd: f32,
    explosion_cd: f32,
    /// 0 = exploration ambient, 1 = full combat orchestra. Decays over ~10s of quiet.
    combat_intensity: f32,
    announcer_cd: f32,
    chatter_cd: f32,
    ptrs_cd: f32,
    /// Smoothed drive-loop gain for [`TankEngineLoop`]. Zero while every tank is stopped.
    engine_level: f32,
    fire_cd: f32,
    flyby_cd: f32,
    /// The local player's squads already announced (or present at the first look).
    known_own_squads: HashSet<u32>,
    squads_seeded: bool,
    /// Demolition-charge craters (`heavy_cover`) already heard, by crater id.
    heard_demo_craters: HashSet<u32>,
    prev_vp: [i32; 2],
    outcome_announced: bool,
    last_hq_hp: f32,
    hq_seen: bool,
    last_command_points: u32,
    last_cooling_count: usize,
    cp_seeded: bool,
    announcer_queue: VecDeque<AnnouncerCue>,
    /// Seconds left on each gun's sustained burst, keyed by squad id (or a bunker key).
    hmg_burst_left: HashMap<u32, f32>,
    suppress_state: HashMap<u32, SuppressionStatus>,
    suppress_cd: f32,
    hmg_impact_cd: f32,
    /// Per-gun gate for AT-gun reports, keyed by squad id. Never shared with tanks.
    at_gun_left: HashMap<u32, f32>,
    /// Gate between two rocket launch whooshes of one salvo.
    rocket_cd: f32,
    /// Field-gun barrage shells still in the tube (launch report not played yet).
    pending_field_launch: HashSet<u32>,
    molotov_cd: f32,
    /// Seconds of audio time, for the M31 throttles.
    clock: f32,
    /// Each local squad's health, models and suppression at the last tick (M31).
    under_fire_vitals: HashMap<u32, crate::minimap::SquadVitals>,
    under_fire_calls: voice_alerts::UnderFireCalls,
    glass_cd: f32,
    /// Phase of the damaged-engine knock and the gap to its next backfire pop.
    engine_phase: f32,
    engine_sputter_cd: f32,
    engine_sputter_count: u32,
    /// Voice-trigger gates, click spam, explosion and foley state (M38).
    m38: M38State,
    /// Alerts waiting for their turn, and the own hulls close to breaking up.
    alerts: AlertQueue,
    hulls: HullWatch,
    /// Air, artillery, destruction, foley and ambience state (M38b).
    scape: ScapeState,
}

impl Default for AudioDirector {
    fn default() -> Self {
        Self {
            muted: false,
            music_enabled: true,
            click_cd: 0.0,
            rng: 0x9e37_79b9_7f4a_7c15,
            last_sim_tick: 0,
            last_ticker_id: 0,
            seen_grenade_ids: HashSet::new(),
            whistled_grenade_ids: HashSet::new(),
            flame_bottles: HashMap::new(),
            seen_fire_ids: HashSet::new(),
            ordnance: ordnance::OrdnanceEar::default(),
            flames: flame_roar::FlameEar::default(),
            last_point_owners: Vec::new(),
            voice_cd: 0.0,
            rifle_cd: 0.0,
            sniper_cd: 0.0,
            hmg_cd: 0.0,
            cannon_cd: 0.0,
            explosion_cd: 0.0,
            combat_intensity: 0.0,
            announcer_cd: 0.0,
            chatter_cd: 1.5,
            ptrs_cd: 0.0,
            engine_level: 0.0,
            fire_cd: 0.0,
            flyby_cd: 0.0,
            known_own_squads: HashSet::new(),
            squads_seeded: false,
            heard_demo_craters: HashSet::new(),
            prev_vp: [STARTING_VP, STARTING_VP],
            outcome_announced: false,
            last_hq_hp: 1200.0,
            hq_seen: false,
            last_command_points: 0,
            last_cooling_count: 0,
            cp_seeded: false,
            announcer_queue: VecDeque::new(),
            hmg_burst_left: HashMap::new(),
            suppress_state: HashMap::new(),
            suppress_cd: 0.0,
            hmg_impact_cd: 0.0,
            at_gun_left: HashMap::new(),
            rocket_cd: 0.0,
            pending_field_launch: HashSet::new(),
            molotov_cd: 0.0,
            clock: 0.0,
            under_fire_vitals: HashMap::new(),
            under_fire_calls: voice_alerts::UnderFireCalls::default(),
            glass_cd: 0.0,
            engine_phase: 0.0,
            engine_sputter_cd: 0.0,
            engine_sputter_count: 0,
            m38: M38State::default(),
            alerts: AlertQueue::default(),
            hulls: HullWatch::default(),
            scape: ScapeState::default(),
        }
    }
}

impl AudioDirector {
    fn pick(&mut self, pool: &[Handle<AudioSource>]) -> Option<Handle<AudioSource>> {
        if pool.is_empty() {
            return None;
        }
        self.rng = self
            .rng
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        let idx = ((self.rng >> 33) as usize) % pool.len();
        Some(pool[idx].clone())
    }
}

// ---------------------------------------------------------------------------
// M30 retail mix. Every layer's gain at the camera (distance attenuation `1`); one-shots
// fade with [`range_gain`] (M47), loops scale by `looping_volume` and the master volume.
// The hierarchy an intense 4v4 needs: explosions and incoming artillery on top, then
// speech and the announcer, then the cannons, small arms as a lively bed under the
// speech, and music and engines underneath it all. Nothing is above 1.0, so no layer
// clips on its own.
// ---------------------------------------------------------------------------
/// Grenade and mortar impacts.
pub(crate) const MIX_EXPLOSION_GAIN: f32 = 0.88;
/// Artillery and other heavy blasts (radius 5.5 m and up). Demolition charges use
/// [`demo_blast_gain`], up to 1.0.
pub(crate) const MIX_EXPLOSION_HEAVY_GAIN: f32 = 0.96;
/// Incoming howitzer shells, scaled by the impact point's distance: clearly over the gunfire.
pub(crate) const MIX_ARTILLERY_WHISTLE_GAIN: f32 = 0.82;
/// A mortar bomb's whine (PT-30): a warning under the gunfire, not a jet engine over it. Its
/// clip is already shaped and levelled by [`shape_mortar_whine`].
pub(crate) const MIX_MORTAR_WHISTLE_GAIN: f32 = 0.50;
/// A smoke shell's whine.
pub(crate) const MIX_SMOKE_WHISTLE_GAIN: f32 = 0.30;
/// The short whistle over a field-gun barrage target.
pub(crate) const MIX_FIELD_GUN_WHISTLE_GAIN: f32 = 0.76;
/// Tank main guns: a punchy boom (AT guns: [`AT_GUN_GAIN`]).
pub(crate) const MIX_TANK_CANNON_GAIN: f32 = 0.86;
/// A 76 mm shell's landing, by where it lands ([`shell_landing_gain`] sizes it to the bore).
pub(crate) const MIX_SHELL_IMPACT_GAIN: f32 = 0.70;
/// Unit speech: selection, orders, and the urgent shouts (retreat, grenade, IL-2).
pub(crate) const MIX_UNIT_SELECT_GAIN: f32 = 0.82;
pub(crate) const MIX_UNIT_ORDER_GAIN: f32 = 0.84;
pub(crate) const MIX_UNIT_SHOUT_GAIN: f32 = 0.88;
/// The announcer (`unitcreated`, point and sector lost, combat warnings).
pub(crate) const MIX_ANNOUNCER_GAIN: f32 = 0.90;
/// "We're pinned!" and other suppression barks.
pub(crate) const MIX_SUPPRESSION_VOICE_GAIN: f32 = 0.82;
/// Background music stems: an atmospheric bed under the combat.
pub(crate) const MIX_MUSIC_AMBIENT_GAIN: f32 = 0.28;
pub(crate) const MIX_MUSIC_COMBAT_GAIN: f32 = 0.30;
/// Tank drive loop at the camera.
pub(crate) const MIX_ENGINE_LOOP_GAIN: f32 = 0.40;
/// Tank coaxial and pintle MG bursts.
pub(crate) const MIX_COAX_GAIN: f32 = 0.58;
/// Guards PTRS anti-tank rifle report.
pub(crate) const MIX_PTRS_GAIN: f32 = 0.62;
/// SMG and assault-rifle reports sit a touch over bolt-action rifles.
pub(crate) const MIX_SMG_LIFT: f32 = 0.04;

/// Distance at which the M26 rolloff curve is at half gain. M47 replaced that one
/// long curve with the per-class [`SoundRange`] curves; it stays as a test reference.
#[cfg(test)]
pub(crate) const ROLLOFF_REF_M: f32 = 40.0;
/// M26 rolloff steepness: `1 / (1 + (d / ref)^1.45)`.
#[cfg(test)]
pub(crate) const ROLLOFF_EXP: f32 = 1.45;
/// Past this the M26 curve eases (smoothstep) to silence at [`AUDIBLE_EDGE_M`].
#[cfg(test)]
const ROLLOFF_FADE_START_M: f32 = 210.0;
/// Nothing positional is heard past this, whatever its [`SoundRange`].
pub(crate) const AUDIBLE_EDGE_M: f32 = 340.0;
/// Below this gain a one-shot is not worth spawning. The curve reaches it smoothly,
/// so skipping it is not an audible cutoff.
pub(crate) const INAUDIBLE_GAIN: f32 = 0.012;

/// Ids of the demolition-charge craters on the map.
fn demo_crater_ids(world: &poz2_sim::SimWorld) -> HashSet<u32> {
    world
        .craters
        .iter()
        .filter(|c| c.heavy_cover)
        .map(|c| c.id)
        .collect()
}

/// A demolition charge is heard across the map: the AT-gun curve at full gain.
pub(crate) fn demo_blast_gain(atten: f32) -> f32 {
    if atten <= 0.0 {
        0.0
    } else {
        atten.powf(0.4).min(1.0)
    }
}

/// M26 smooth distance rolloff: no step anywhere, 1 at the listener, 0 at the edge.
/// Playback uses the M47 [`range_gain`] curves; this stays as the tests' reference.
#[cfg(test)]
pub(crate) fn rolloff_gain(dist: f32) -> f32 {
    if !dist.is_finite() || dist >= AUDIBLE_EDGE_M {
        return 0.0;
    }
    let dist = dist.max(0.0);
    let base = 1.0 / (1.0 + (dist / ROLLOFF_REF_M).powf(ROLLOFF_EXP));
    let t =
        ((dist - ROLLOFF_FADE_START_M) / (AUDIBLE_EDGE_M - ROLLOFF_FADE_START_M)).clamp(0.0, 1.0);
    base * (1.0 - t * t * (3.0 - 2.0 * t))
}

// ---------------------------------------------------------------------------
// M47: camera-relative distance classes and stereo placement. A sound's class sets how
// far from the camera focus it carries; its position left or right of the camera sets
// which ear hears it. UI, music, ambience and speech stay centred and non-spatial.
// ---------------------------------------------------------------------------

/// How far a positional battlefield sound carries from the camera focus (M47).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SoundRange {
    /// Small arms, SMGs, MGs, foley and small impacts: present on screen, silent past
    /// 68 m.
    Near,
    /// An StG 44's report: as present as any small arm up close, then a long even fade.
    /// Retail lets it carry to about 107 m; on the [`Self::Near`] curve it dropped away
    /// within a few metres of 50 m and was gone at 68 m.
    AssaultRifle,
    /// Tank cannons, AT guns, engines, grenades, glass and crushes: silent past 95 m.
    Medium,
    /// A sniper rifle's crack (BUG-113). Full nearby, still a sharp report past 100 m,
    /// silent at 125 m. It does not dip with the tactical zoom the way small arms do.
    SniperCrack,
    /// Heavy artillery, collapses, off-map strikes and aircraft: a soft distant rumble
    /// out to 190 m, full punch overhead.
    Far,
}

/// One range's curve: full presence out to `presence_m` (easing to `presence_floor`), an
/// inverse-power roll-off to `rolloff_floor` at `rolloff_m`, then a smoothstep fade to
/// silence at `edge_m`. Continuous everywhere, so no distance is an audible step.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct RangeCurve {
    pub presence_m: f32,
    pub presence_floor: f32,
    pub rolloff_m: f32,
    pub rolloff_floor: f32,
    pub edge_m: f32,
}

impl SoundRange {
    #[cfg(test)]
    pub(crate) const ALL: [Self; 5] = [Self::Near, Self::AssaultRifle, Self::Medium, Self::SniperCrack, Self::Far];

    pub(crate) const fn curve(self) -> RangeCurve {
        match self {
            Self::Near => RangeCurve {
                presence_m: 22.0,
                presence_floor: 0.80,
                rolloff_m: 55.0,
                rolloff_floor: 0.15,
                edge_m: 68.0,
            },
            Self::AssaultRifle => RangeCurve {
                presence_m: 22.0,
                presence_floor: 0.80,
                rolloff_m: 70.0,
                rolloff_floor: 0.15,
                edge_m: 107.0,
            },
            Self::Medium => RangeCurve {
                presence_m: 28.0,
                presence_floor: 0.80,
                rolloff_m: 78.0,
                rolloff_floor: 0.12,
                edge_m: 95.0,
            },
            // Presence holds a sharp crack out to 36 m, the roll-off is still audible
            // at 100–110 m, and the edge is 125 m (inside the 110–130 m retail reach).
            Self::SniperCrack => RangeCurve {
                presence_m: 36.0,
                presence_floor: 0.85,
                rolloff_m: 100.0,
                rolloff_floor: 0.18,
                edge_m: 125.0,
            },
            Self::Far => RangeCurve {
                presence_m: 40.0,
                presence_floor: 0.80,
                rolloff_m: 135.0,
                rolloff_floor: 0.20,
                edge_m: 190.0,
            },
        }
    }

    /// Small arms and foley follow the zoom (quieter from the tactical altitude).
    /// Engines follow it through [`CameraEar::engine_zoom`]; cannons, the sniper
    /// crack and artillery do not.
    fn zoom_scaled(self) -> bool {
        matches!(self, Self::Near | Self::AssaultRifle)
    }
}

/// Gain of a `range` sound `dist` metres from the camera focus (M47).
pub(crate) fn range_gain(range: SoundRange, dist: f32) -> f32 {
    if !dist.is_finite() {
        return 0.0;
    }
    let c = range.curve();
    let d = dist.max(0.0);
    if d >= c.edge_m || d >= AUDIBLE_EDGE_M {
        return 0.0;
    }
    if d <= c.presence_m {
        let t = d / c.presence_m;
        return 1.0 - (1.0 - c.presence_floor) * t * t;
    }
    if d <= c.rolloff_m {
        // `floor * (p / d)^n`, with `n` (about 1.8 for Near and Medium, near inverse
        // square) chosen so the curve lands on `rolloff_floor` at `rolloff_m`.
        let n = (c.presence_floor / c.rolloff_floor).ln() / (c.rolloff_m / c.presence_m).ln();
        return c.presence_floor * (c.presence_m / d).powf(n);
    }
    let t = (d - c.rolloff_m) / (c.edge_m - c.rolloff_m);
    c.rolloff_floor * (1.0 - t * t * (3.0 - 2.0 * t))
}

/// Small arms and engines at the tactical zoom-out drop to this share of their gain.
const ZOOM_FAR_DIP: f32 = 0.20;
/// Zoomed all the way in they gain this much, crisp and up close.
const ZOOM_CLOSE_LIFT: f32 = 0.06;

/// Zoom factor for small arms and engines: exactly 1 at the default zoom, up to
/// `1 + ZOOM_CLOSE_LIFT` zoomed in and down to `1 - ZOOM_FAR_DIP` at the farthest zoom.
pub(crate) fn zoom_presence(cam_distance: f32) -> f32 {
    if !cam_distance.is_finite() {
        return 1.0;
    }
    let d = cam_distance.clamp(MIN_CAMERA_DISTANCE, MAX_CAMERA_DISTANCE);
    if d <= DEFAULT_CAMERA_DISTANCE {
        1.0 + ZOOM_CLOSE_LIFT * (DEFAULT_CAMERA_DISTANCE - d)
            / (DEFAULT_CAMERA_DISTANCE - MIN_CAMERA_DISTANCE)
    } else {
        1.0 - ZOOM_FAR_DIP * (d - DEFAULT_CAMERA_DISTANCE)
            / (MAX_CAMERA_DISTANCE - DEFAULT_CAMERA_DISTANCE)
    }
}

/// The pan reaches a hard left or right at this share of the camera distance from
/// the focus, about the screen edge; beyond that it follows the bearing.
const PAN_WIDTH_PER_ZOOM: f32 = 0.7;
const PAN_WIDTH_MIN_M: f32 = 16.0;
const PAN_WIDTH_MAX_M: f32 = 70.0;

/// Where the player listens from: the camera's ground focus, its yaw and its zoom
/// (the `RtsCamera` distance).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct CameraEar {
    pub focus: Vec3,
    pub yaw: f32,
    pub zoom: f32,
}

/// A positional sound's gain from its [`SoundRange`], and where it is heard from: its pan,
/// -1 (left ear) to 1 (right ear), and its place on the map.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Spot {
    pub gain: f32,
    pub pan: Bearing,
}

impl CameraEar {
    /// A camera at `focus` facing north at the default zoom.
    pub(crate) fn at(focus: Vec3) -> Self {
        Self {
            focus,
            yaw: 0.0,
            zoom: DEFAULT_CAMERA_DISTANCE,
        }
    }

    pub(crate) fn from_camera(cam: &RtsCamera) -> Self {
        Self {
            focus: cam.focus,
            yaw: cam.yaw,
            zoom: cam.distance,
        }
    }

    /// Ground distance from the focus to `(x, z)`.
    pub(crate) fn distance(self, x: f32, z: f32) -> f32 {
        (x - self.focus.x).hypot(z - self.focus.z)
    }

    /// `(right, forward)` metres of `(x, z)` from the focus in the camera's ground frame;
    /// positive `right` is the right of the screen. The camera looks along
    /// `(-sin yaw, -cos yaw)`, so its right is `(cos yaw, -sin yaw)`.
    pub(crate) fn local(self, x: f32, z: f32) -> Vec2 {
        let (dx, dz) = (x - self.focus.x, z - self.focus.z);
        let (s, c) = self.yaw.sin_cos();
        Vec2::new(dx * c - dz * s, -dx * s - dz * c)
    }

    /// Stereo pan of `(x, z)`: linear across the screen, then the bearing's sine, so a
    /// fight far ahead and a little right stays near the centre.
    pub(crate) fn pan(self, x: f32, z: f32) -> f32 {
        let l = self.local(x, z);
        if !l.x.is_finite() || !l.y.is_finite() {
            return 0.0;
        }
        let zoom = if self.zoom.is_finite() {
            self.zoom
        } else {
            DEFAULT_CAMERA_DISTANCE
        };
        let width = (zoom * PAN_WIDTH_PER_ZOOM).clamp(PAN_WIDTH_MIN_M, PAN_WIDTH_MAX_M);
        (l.x / l.length().max(width)).clamp(-1.0, 1.0)
    }

    /// Whether `(x, z)` lies outside what a 16:9 screen shows round the focus.
    pub(crate) fn off_screen(self, x: f32, z: f32) -> bool {
        voice_alerts::off_screen(self.local(x, z), self.zoom)
    }

    /// The zoom factor engines share with small arms.
    pub(crate) fn engine_zoom(self) -> f32 {
        zoom_presence(self.zoom)
    }

    /// Gain of a `range` sound at `(x, z)`, the zoom included.
    pub(crate) fn gain(self, range: SoundRange, x: f32, z: f32) -> f32 {
        let g = range_gain(range, self.distance(x, z));
        if range.zoom_scaled() {
            g * zoom_presence(self.zoom)
        } else {
            g
        }
    }

    pub(crate) fn locate(self, range: SoundRange, x: f32, z: f32) -> Spot {
        Spot {
            gain: self.gain(range, x, z),
            pan: self.bearing(x, z),
        }
    }

    /// The pan of `(x, z)` together with the place itself.
    pub(crate) fn bearing(self, x: f32, z: f32) -> Bearing {
        Bearing { pan: self.pan(x, z), at: Some(Vec2::new(x, z)) }
    }
}

/// Ear gap of the [`GameAudioListener`]: its ears sit at x = -1 and x = 1.
pub(crate) const SPATIAL_EAR_GAP: f32 = 2.0;
/// A hard-panned emitter sits at x = +-2: one metre past its ear, the farthest out rodio
/// keeps the near ear at full gain, so the far ear is about 13 dB down.
pub(crate) const SPATIAL_EMITTER_REACH: f32 = 2.0;

/// The one spatial listener (M47). It stays at the origin: `audio.rs` works out each
/// sound's camera-relative pan itself and places the emitter around this listener, so
/// rodio only pans and never adds its own distance loss on top of [`range_gain`].
#[derive(Component)]
pub struct GameAudioListener;

/// A positional sound (M47): its mix gain before the pan compensation, and its pan.
#[derive(Component, Clone, Copy, Debug, PartialEq)]
pub struct SpatialEmitter {
    pub gain: f32,
    pub pan: f32,
    /// Where on the map it sounds, when it has a place: the pan then follows the camera
    /// and distance muffles it (`spatial_audio.rs`).
    pub at: Option<Vec2>,
}

/// The listener's two ear positions.
pub(crate) fn spatial_ears() -> (Vec3, Vec3) {
    let l = SpatialListener::new(SPATIAL_EAR_GAP);
    (l.left_ear_offset, l.right_ear_offset)
}

/// Emitter position for `pan` around the [`GameAudioListener`].
pub(crate) fn spatial_emitter_pos(pan: f32) -> Vec3 {
    let pan = if pan.is_finite() {
        pan.clamp(-1.0, 1.0)
    } else {
        0.0
    };
    Vec3::new(pan * SPATIAL_EMITTER_REACH, 0.0, 0.0)
}

/// rodio 0.19 `Spatial::set_positions`, line for line: the `(left, right)` channel
/// gains of a spatial sink. Its ear-difference term favours the far ear and its
/// `1 / d^2` term the near one; [`SPATIAL_EMITTER_REACH`] is chosen so the near ear
/// always wins.
pub(crate) fn rodio_channel_gains(emitter: Vec3, left: Vec3, right: Vec3) -> (f32, f32) {
    let left_dist_sq = left.distance_squared(emitter);
    let right_dist_sq = right.distance_squared(emitter);
    let max_diff = left.distance(right);
    let left_dist = left_dist_sq.sqrt();
    let right_dist = right_dist_sq.sqrt();
    let left_diff = (((left_dist - right_dist) / max_diff + 1.0) / 4.0 + 0.5).min(1.0);
    let right_diff = (((right_dist - left_dist) / max_diff + 1.0) / 4.0 + 0.5).min(1.0);
    let left_dist_mod = (1.0 / left_dist_sq).min(1.0);
    let right_dist_mod = (1.0 / right_dist_sq).min(1.0);
    (left_diff * left_dist_mod, right_diff * right_dist_mod)
}

/// The `(left, right)` gains rodio gives a sound spawned at `pan`.
pub(crate) fn pan_channel_gains(pan: f32) -> (f32, f32) {
    let (left, right) = spatial_ears();
    rodio_channel_gains(spatial_emitter_pos(pan), left, right)
}

/// Volume factor that keeps a panned sound at its mix gain: equal power, so a centred
/// sound plays both channels at exactly its pre-M47 level and panning only moves it.
pub(crate) fn spatial_compensation(pan: f32) -> f32 {
    let (l, r) = pan_channel_gains(pan);
    let rms = ((l * l + r * r) * 0.5).sqrt();
    if rms > 1e-4 { 1.0 / rms } else { 1.0 }
}

/// Everything a positional sound spawns with (M47).
fn spatial_bundle(
    handle: Handle<AudioSource>,
    gain: f32,
    Bearing { pan, at }: Bearing,
    settings: PlaybackSettings,
) -> impl Bundle {
    let gain = gain.clamp(0.01, 1.0);
    let pan = if pan.is_finite() {
        pan.clamp(-1.0, 1.0)
    } else {
        0.0
    };
    let pos = spatial_emitter_pos(pan);
    (
        AudioPlayer::new(handle),
        settings
            .with_volume(Volume::Linear(gain * spatial_compensation(pan)))
            .with_spatial(true)
            .with_spatial_scale(SpatialScale::new(1.0)),
        Transform::from_translation(pos),
        GlobalTransform::from_translation(pos),
        SpatialEmitter { gain, pan, at },
    )
}

/// Spawn the [`GameAudioListener`] unless one is already there.
fn ensure_listener(commands: &mut Commands, present: bool) {
    if !present {
        commands.spawn((
            GameAudioListener,
            SpatialListener::new(SPATIAL_EAR_GAP),
            Transform::IDENTITY,
            GlobalTransform::IDENTITY,
        ));
    }
}

/// Play a positional one-shot at `pan` (M47). `volume` already carries the distance.
fn play_at(
    commands: &mut Commands,
    handle: Option<Handle<AudioSource>>,
    volume: f32,
    pan: impl Into<Bearing>,
) {
    if volume <= 0.01 {
        return;
    }
    if let Some(h) = handle {
        commands.spawn(spatial_bundle(h, volume, pan.into(), PlaybackSettings::DESPAWN));
    }
}

/// Which range a weapon report carries (M47): its retail family when it has one, else
/// the legacy routing's class.
pub(crate) fn shot_range(
    is_cannon: bool,
    role: Option<SquadRole>,
    family: Option<WeaponFamily>,
) -> SoundRange {
    if let Some(f) = family {
        return f.range();
    }
    match role {
        Some(SquadRole::Sniper) => SoundRange::SniperCrack,
        Some(SquadRole::ScoutVehicle | SquadRole::Halftrack) => SoundRange::Near,
        Some(SquadRole::RocketArtillery) if is_cannon => SoundRange::Far,
        _ if is_cannon => SoundRange::Medium,
        _ => SoundRange::Near,
    }
}

fn bump_combat(director: &mut AudioDirector, amount: f32) {
    director.combat_intensity = (director.combat_intensity + amount).clamp(0.0, 1.0);
}

/// The Options slider a sound answers to, under the master volume.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AudioBus {
    /// The menu's and the match's music.
    Music,
    /// Speech and the alerts that report something: replies, callouts, the announcer.
    Voice,
    /// Everything else: weapons, engines, ambience and the interface's clicks.
    Sfx,
}

/// A sound without a place on the map, at its mix gain before the player's volumes.
#[derive(Component, Debug, Clone, Copy, PartialEq)]
pub(crate) struct FlatSound(pub f32);

/// Play a click, a chime or another centred effect once.
fn play_one_shot(commands: &mut Commands, handle: Option<Handle<AudioSource>>, volume: f32) {
    play_flat(commands, handle, volume, AudioBus::Sfx);
}

/// Speak a line, or sound the alert that goes with one.
fn play_voice(commands: &mut Commands, handle: Option<Handle<AudioSource>>, volume: f32) {
    play_flat(commands, handle, volume, AudioBus::Voice);
}

/// An "under attack" call. Every other voice is held down while one is on the air
/// ([`level_flat_sounds`]).
#[derive(Component, Debug, Clone, Copy)]
pub(crate) struct AttackAlertVoice;

/// How far the other voices are held down under an [`AttackAlertVoice`].
pub(crate) const UNDER_ALERT_DUCK: f32 = 0.35;

/// Speak an under-attack call, or ring the chime that opens it.
fn play_attack_alert(commands: &mut Commands, handle: Option<Handle<AudioSource>>, volume: f32) {
    if let Some(h) = handle {
        let gain = volume.clamp(0.01, 1.0);
        commands.spawn((
            AudioPlayer::new(h),
            PlaybackSettings::DESPAWN.with_volume(Volume::Linear(gain)),
            FlatSound(gain),
            AudioBus::Voice,
            AttackAlertVoice,
        ));
    }
}

fn play_flat(commands: &mut Commands, handle: Option<Handle<AudioSource>>, volume: f32, bus: AudioBus) {
    if volume <= 0.01 {
        return;
    }
    if let Some(h) = handle {
        let gain = volume.clamp(0.01, 1.0);
        commands.spawn((
            AudioPlayer::new(h),
            PlaybackSettings::DESPAWN.with_volume(Volume::Linear(gain)),
            FlatSound(gain),
            bus,
        ));
    }
}

/// Hold every centred sound at its mix gain times its [`AudioBus`]: before its first sample,
/// and again whenever the player moves a slider. A playing music stem is left to
/// [`update_game_audio`], which blends the two stems every frame.
pub(crate) fn level_flat_sounds(
    options: Option<Res<crate::GameOptions>>,
    master: Option<Res<GlobalVolume>>,
    alerts: Query<(), With<AttackAlertVoice>>,
    mut was_alert: Local<bool>,
    mut sounds: Query<(&FlatSound, &AudioBus, &mut PlaybackSettings, Option<&mut AudioSink>, Has<AttackAlertVoice>)>,
) {
    let alert = !alerts.is_empty();
    let turned = std::mem::replace(&mut *was_alert, alert) != alert;
    let moved = turned || options.as_ref().is_some_and(|o| o.is_changed()) || master.as_ref().is_some_and(|m| m.is_changed());
    let master = master.map_or(1.0, |m| m.volume.to_linear());
    for (sound, bus, mut settings, sink, is_alert) in &mut sounds {
        let duck = if alert && !is_alert && *bus == AudioBus::Voice { UNDER_ALERT_DUCK } else { 1.0 };
        let level = sound.0 * duck * options.as_ref().map_or(1.0, |o| o.bus_volume(*bus));
        match sink {
            // Bevy applies the master volume as a sound starts, and only then.
            Some(mut sink) if moved && *bus != AudioBus::Music => sink.set_volume(Volume::Linear(looping_volume(level, master))),
            Some(_) => {}
            None if matches!(settings.mode, bevy::audio::PlaybackMode::Remove) => {}
            None if settings.volume.to_linear() != level => settings.volume = Volume::Linear(level),
            None => {}
        }
    }
}

/// `level(t)` over `secs`, a 16-bit mono WAV that ends in silence.
fn made_up_wav(secs: f32, level: impl Fn(f32) -> f32) -> Vec<u8> {
    const RATE: u32 = 44_100;
    let count = (RATE as f32 * secs) as u32;
    let data = count * 2;
    let mut wav = Vec::with_capacity(44 + data as usize);
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(36 + data).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt ");
    wav.extend_from_slice(&16u32.to_le_bytes());
    // PCM, mono.
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&RATE.to_le_bytes());
    wav.extend_from_slice(&(RATE * 2).to_le_bytes());
    wav.extend_from_slice(&2u16.to_le_bytes());
    wav.extend_from_slice(&16u16.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&data.to_le_bytes());
    for i in 0..count {
        let t = i as f32 / RATE as f32;
        let sample = (level(t) * ((secs - t) / 0.08).clamp(0.0, 1.0)).clamp(-1.0, 1.0);
        wav.extend_from_slice(&((sample * f32::from(i16::MAX)) as i16).to_le_bytes());
    }
    wav
}

/// The count before a match climbs a chord of D: every second before the last three, then three,
/// two and one (Hz). [`opening_drum_wav`] lands on the D above.
const COUNTDOWN_PITCHES: [f32; 4] = [440.0, 587.33, 739.99, 880.0];

/// Which of [`COUNTDOWN_PITCHES`] sounds with `left` seconds to go.
fn countdown_step(left: u8) -> usize {
    COUNTDOWN_PITCHES.len().saturating_sub(usize::from(left.max(1)))
}

/// A second of the count before a match: the pip of a field radio, blown on a short horn. Nothing
/// else in the game sounds like it, so it calls a player back who is looking elsewhere.
fn countdown_tick_wav(hz: f32) -> Vec<u8> {
    use std::f32::consts::TAU;
    made_up_wav(0.30, |t| {
        // Brass is brightest as it is blown.
        let bright = 0.35 + 0.65 * (-9.0 * t).exp();
        let horn: f32 = (1..6).map(|n| (TAU * hz * n as f32 * t).sin() * bright.powi(n - 1) / n as f32).sum();
        let held = (t / 0.006).min(1.0) * ((0.17 - t) / 0.03).clamp(0.0, 1.0);
        let knock = (TAU * 2210.0 * t).sin() * (-90.0 * t).exp() * (t / 0.002).min(1.0);
        0.30 * horn * held + 0.16 * knock
    })
}

/// The start of a match: one deep drum under a rising fifth of horns, and the high D the count
/// was climbing to.
fn opening_drum_wav() -> Vec<u8> {
    use std::f32::consts::TAU;
    made_up_wav(1.8, |t| {
        // The skin gives as it is struck: the pitch falls from 110 to 55 Hz.
        let drum = (TAU * (55.0 * t + 55.0 / 14.0 * (1.0 - (-14.0 * t).exp()))).sin() * (-3.2 * t).exp();
        let horn = |hz: f32, from: f32| {
            let t = (t - from).max(0.0);
            let tone = (1..5).map(|n| (TAU * hz * n as f32 * t).sin() / (n * n) as f32).sum::<f32>();
            tone * (t / 0.05).min(1.0) * (-1.9 * t).exp()
        };
        0.55 * drum * (t / 0.003).min(1.0) + 0.17 * horn(146.83, 0.0) + 0.17 * horn(220.0, 0.12) + 0.12 * horn(1174.66, 0.02)
    })
}

/// Two rising bell strokes: the match-found chime without an install.
fn match_found_bells() -> Vec<u8> {
    /// `(start, pitch)`: a fourth up, D5 to G5.
    const STROKES: [(f32, f32); 2] = [(0.0, 587.33), (0.17, 783.99)];
    /// `(ratio, level, fade per second)`: the bright partials of a bell die first.
    const PARTIALS: [(f32, f32, f32); 4] = [(1.0, 1.0, 3.6), (2.0, 0.45, 5.5), (3.0, 0.28, 8.0), (4.2, 0.14, 13.0)];
    let level = |t: f32| -> f32 {
        let stroke = |(start, hz): (f32, f32)| {
            let t = t - start;
            if t < 0.0 {
                return 0.0;
            }
            let ring: f32 = PARTIALS
                .iter()
                .map(|(ratio, level, fade)| (std::f32::consts::TAU * hz * ratio * t).sin() * level * (-fade * t).exp())
                .sum();
            // A few milliseconds of attack, so the stroke does not click.
            ring * (t / 0.004).min(1.0)
        };
        STROKES.into_iter().map(stroke).sum::<f32>() * 0.30
    };
    made_up_wav(1.3, level)
}

/// The queue found a match: the retail lobby's big hit, or [`match_found_bells`] without an
/// install. `made_up` keeps the bells between calls. Silent while everything is muted.
pub(crate) fn play_match_found_chime(
    commands: &mut Commands,
    bank: Option<&AudioBank>,
    director: Option<&AudioDirector>,
    sources: &mut Assets<AudioSource>,
    made_up: &mut Option<Handle<AudioSource>>,
) {
    if director.is_some_and(|d| d.muted) {
        return;
    }
    let retail = bank.and_then(|b| b.ui_lobby.get(&LobbyChime::MatchStart).cloned());
    let clip = retail.unwrap_or_else(|| {
        made_up.get_or_insert_with(|| sources.add(AudioSource { bytes: match_found_bells().into() })).clone()
    });
    play_one_shot(commands, Some(clip), 0.85);
}

/// Seconds before impact that a mortar / artillery round's incoming whistle starts (M27).
pub(crate) const INCOMING_WHISTLE_LEAD_SECS: f32 = 1.1;

/// Loudest quarter second of the shaped mortar whine, dBFS. The raw loop is a flat -9.
pub(crate) const MORTAR_WHINE_PEAK_RMS_DB: f32 = -19.0;

/// The mortar whine as it is played: retail's `mortar_shell_incoming_lp` is 1.5 s of flat,
/// full-scale hiss that retail's sound engine fades, filters and bends as the bomb falls.
/// Played raw it began at full volume from nothing, which is the "jet sucking air" of PT-30.
/// Here it swells from silence over [`INCOMING_WHISTLE_LEAD_SECS`], falls in pitch and
/// darkens as it comes down, and ends in a short fade under the burst.
pub(crate) fn shape_mortar_whine(wav: &[u8]) -> Option<Vec<u8>> {
    let (rate, src) = pcm16_mono(wav)?;
    if src.len() < 64 || rate < 8000 {
        return None;
    }
    let dt = 1.0 / rate as f32;
    let tail = 0.12;
    let n = ((INCOMING_WHISTLE_LEAD_SECS + tail) * rate as f32) as usize;
    let (mut at, mut lp1, mut lp2, mut hp_in, mut hp) = (0.0f32, 0.0f32, 0.0f32, 0.0f32, 0.0f32);
    let mut out = Vec::with_capacity(n);
    for i in 0..n {
        let t = i as f32 * dt;
        let u = (t / INCOMING_WHISTLE_LEAD_SECS).min(1.0);
        // Falling pitch, by reading the loop slower and slower.
        let k = at as usize % src.len();
        let s = src[k] + (src[(k + 1) % src.len()] - src[k]) * at.fract();
        at = (at + 1.12 - 0.42 * u) % src.len() as f32;
        // Two poles take the hiss off the top, one takes the rumble off the bottom.
        let a = 1.0 - (-std::f32::consts::TAU * (2100.0 - 900.0 * u) * dt).exp();
        lp1 += a * (s - lp1);
        lp2 += a * (lp1 - lp2);
        hp = 0.96 * (hp + lp2 - hp_in);
        hp_in = lp2;
        let swell = u * u * (0.35 + 0.65 * u);
        let fade = ((n - i) as f32 * dt / tail).min(1.0);
        out.push(hp * swell * fade);
    }
    let win = rate as usize / 4;
    let loudest = out.chunks(win).map(|c| (c.iter().map(|v| v * v).sum::<f32>() / win as f32).sqrt()).fold(0.0, f32::max);
    if loudest <= 1.0e-5 {
        return None;
    }
    let peak = out.iter().fold(0.0f32, |a, v| a.max(v.abs()));
    let gain = (10.0f32.powf(MORTAR_WHINE_PEAK_RMS_DB / 20.0) / loudest).min(0.7 / peak);
    Some(pcm16_wav(rate, out.iter().map(|v| v * gain)))
}

/// Sample rate and samples of a 16-bit PCM WAV, channels averaged.
fn pcm16_mono(wav: &[u8]) -> Option<(u32, Vec<f32>)> {
    if wav.len() < 12 || &wav[0..4] != b"RIFF" || &wav[8..12] != b"WAVE" {
        return None;
    }
    let (mut i, mut fmt, mut data) = (12usize, None, None);
    while i + 8 <= wav.len() {
        let size = u32::from_le_bytes(wav[i + 4..i + 8].try_into().ok()?) as usize;
        let body = &wav[i + 8..(i + 8).saturating_add(size).min(wav.len())];
        match &wav[i..i + 4] {
            b"fmt " if body.len() >= 16 => {
                let half = |k: usize| u16::from_le_bytes([body[k], body[k + 1]]);
                let rate = u32::from_le_bytes(body[4..8].try_into().ok()?);
                fmt = Some((half(0), half(2) as usize, rate, half(14)));
            }
            b"data" => data = Some(body),
            _ => {}
        }
        i = (i + 8).saturating_add(size + (size & 1));
    }
    let (1, channels @ 1.., rate, 16) = fmt? else { return None };
    let samples = data?
        .chunks_exact(2 * channels)
        .map(|f| f.as_chunks::<2>().0.iter().map(|b| i16::from_le_bytes(*b) as f32).sum::<f32>() / (channels as f32 * 32768.0))
        .collect();
    Some((rate, samples))
}

/// A mono 16-bit PCM WAV.
fn pcm16_wav(rate: u32, samples: impl ExactSizeIterator<Item = f32>) -> Vec<u8> {
    let bytes = samples.len() as u32 * 2;
    let mut out = Vec::with_capacity(44 + bytes as usize);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + bytes).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&rate.to_le_bytes());
    out.extend_from_slice(&(rate * 2).to_le_bytes());
    out.extend_from_slice(&2u16.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&bytes.to_le_bytes());
    for s in samples {
        out.extend_from_slice(&((s.clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes());
    }
    out
}

/// Which incoming whistle a shell earns.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum IncomingWhistle {
    /// Light mortar round: the retail looping mortar whine.
    Mortar,
    /// Howitzer / off-map round: the retail heavy-artillery shriek.
    Artillery,
}

/// Retail heavy-artillery incoming clips in `Sound.sga`.
pub(crate) fn is_artillery_incoming_clip(path: &str) -> bool {
    path.starts_with("data/sound/wav/weapons/artillery/shells_incoming/artillery_incoming_")
        && path.ends_with(".smf")
}

/// The incoming whistle of `g`, or `None` for rockets, grenades and field-gun shells (the
/// field gun plays its own short whistle with its report).
pub(crate) fn incoming_whistle_kind(g: &poz2_sim::ActiveGrenade) -> Option<IncomingWhistle> {
    // BUG-172 (and the BUG-093 note): the sim tags a ZiS-3 barrage shell `source_mortar`,
    // so it was given the mortar whine on top of its own field-gun shriek.
    if is_at_gun_barrage_shell(g) {
        return None;
    }
    // BUG-248b: a tube howitzer's shell shrieks in as artillery whatever role its crew has.
    use crate::rounds_in_flight::ShellTrailKind as K;
    match audio_shell_kind(g)? {
        K::Mortar => Some(IncomingWhistle::Mortar),
        K::Offmap | K::Howitzer => Some(IncomingWhistle::Artillery),
        // A lobbed 75 mm bomb (le.IG 18, pack howitzer) whines like a mortar's.
        K::FieldGun if crate::field_gun_shell_timing(g).is_none() => Some(IncomingWhistle::Mortar),
        K::FieldGun => None,
    }
}

/// Play `handle` once at `pan`, cut after `life` seconds (an incoming whistle stops at
/// the burst).
fn play_timed_once(
    commands: &mut Commands,
    handle: Option<Handle<AudioSource>>,
    volume: f32,
    life: f32,
    pan: impl Into<Bearing>,
) {
    if volume <= 0.01 || life <= 0.05 {
        return;
    }
    if let Some(h) = handle {
        commands.spawn((
            // `ONCE` (not `DESPAWN`): the `TimedSfx` clock owns the despawn.
            spatial_bundle(h, volume, pan.into(), PlaybackSettings::ONCE),
            TimedSfx { life },
        ));
    }
}

/// Loop `handle` at `pan` for `life` seconds.
fn play_timed(
    commands: &mut Commands,
    handle: Option<Handle<AudioSource>>,
    volume: f32,
    life: f32,
    pan: impl Into<Bearing>,
) {
    if volume <= 0.01 || life <= 0.05 {
        return;
    }
    if let Some(h) = handle {
        commands.spawn((
            spatial_bundle(h, volume, pan.into(), PlaybackSettings::LOOP),
            TimedSfx { life },
        ));
    }
}

fn expire_timed_sfx(
    commands: &mut Commands,
    query: &mut Query<'_, '_, (Entity, &mut TimedSfx)>,
    dt: f32,
) {
    let mut expired = Vec::new();
    for (entity, mut timed) in query.iter_mut() {
        timed.life -= dt;
        if timed.life <= 0.0 {
            expired.push(entity);
        }
    }
    for entity in expired {
        commands.entity(entity).despawn();
    }
}

/// Pause or play a music stem, whatever paused it before. Asked every frame, so a stem that
/// starts while the game is muted waits, and none is left paused once it is not.
fn set_music_transport(paused: bool, sink: &impl AudioSinkPlayback) {
    if paused && !sink.is_paused() {
        sink.pause();
    } else if !paused && sink.is_paused() {
        sink.play();
    }
}

fn enqueue_announcer(director: &mut AudioDirector, cue: AnnouncerCue) {
    if matches!(cue, AnnouncerCue::Victory | AnnouncerCue::Defeat) {
        director.announcer_queue.clear();
        director.announcer_queue.push_front(cue);
        return;
    }
    if director.announcer_queue.contains(&cue) || director.announcer_queue.len() >= 4 {
        return;
    }
    director.announcer_queue.push_back(cue);
}

/// One clip per announcer code: about 90 codes across the five armies.
const UNIT_READY_CLIPS: usize = 1;

/// The intelligence officer's "unit ready" stem for each army (`<stem><code>gen_*.smf`).
fn unit_ready_stem(faction: Faction) -> &'static str {
    match faction {
        Faction::Soviet => "sb_int_unc_",
        Faction::Wehrmacht => "xb_gan_unc_",
        Faction::UsForces => "ab_int_unc_",
        Faction::Okw => "wb_int_unc_",
        Faction::British => "cb_int_unc_",
    }
}

/// `sbps` stem token (also tried against the display name) → announcer code, most
/// specific first. Codes are the retail `_int_unc_<code>gen` lines; a squad with no
/// dedicated line takes its role's line or the generic `gen` one, never another
/// vehicle's (an SU-85 is never announced as a T-34).
fn unit_ready_table(faction: Faction) -> &'static [(&'static str, &'static str)] {
    match faction {
        Faction::Soviet => &[
            ("su-85", "s85"),
            ("su_85", "s85"),
            ("su85", "s85"),
            ("su-76", "s76"),
            ("su_76", "s76"),
            ("su76", "s76"),
            ("isu-152", "isu"),
            ("isu_152", "isu"),
            ("is-2", "is2"),
            ("is_2", "is2"),
            ("kv-1", "kv1"),
            ("kv_1", "kv1"),
            ("t-70", "t70"),
            ("t_70", "t70"),
            ("t_34", "t34"),
            ("t-34", "t34"),
            ("katyusha", "kat"),
            ("m3a1", "arc"),
            ("scout car", "arc"),
            ("m5_halftrack", "hft"),
            ("m5 half", "hft"),
            ("shock", "shk"),
            ("guards", "grd"),
            ("penal", "pen"),
            ("sniper", "sni"),
            ("commissar", "com"),
            ("combat_engineer", "eng"),
            ("combat engineer", "eng"),
            ("conscript", "cns"),
            ("maxim", "max"),
            ("dshk", "max"),
            ("mortar", "mtr"),
            ("at_gun", "ant"),
            ("zis-3", "ant"),
        ],
        Faction::Wehrmacht => &[
            ("222", "222"),
            ("pak4", "ant"),
            ("howitzer", "art"),
            ("brummbar", "brm"),
            ("elefant", "ele"),
            ("sdkfz_251", "hft"),
            ("251", "hft"),
            ("mg42_heavy", "m42"),
            ("mg42 heavy", "m42"),
            ("mortar", "mtr"),
            ("officer", "ofc"),
            ("ostruppen", "ost"),
            ("pioneer", "pio"),
            ("panzerwerfer", "pzw"),
            ("panzer_iv", "pn4"),
            ("panzer iv", "pn4"),
            ("panther", "pnt"),
            ("sniper", "snx"),
            ("stug", "stu"),
            ("tiger", "tgr"),
            ("grenadier", "gre"),
        ],
        Faction::UsForces => &[
            ("ambulance", "amb"),
            ("bulldozer", "bdz"),
            ("dodge", "dod"),
            ("57mm", "ant"),
            ("captain", "cpt"),
            ("lieutenant", "ltn"),
            ("major", "maj"),
            ("greyhound", "gry"),
            ("m8a1", "hmc"),
            ("m21_mortar", "mht"),
            ("m3_halftrack", "hft"),
            ("aef_halftrack", "hft"),
            ("m3 half", "hft"),
            ("m1919", "hmg"),
            ("50cal", "hmg"),
            ("m10", "m10"),
            ("m20", "m20"),
            ("m36", "m36"),
            ("medic", "med"),
            ("mortar", "mrt"),
            ("pack_howitzer", "phw"),
            ("pack howitzer", "phw"),
            ("priest", "pst"),
            ("pathfinder", "pth"),
            ("rear_echelon", "ret"),
            ("rear echelon", "ret"),
            ("assault_engineer", "eng"),
            ("riflemen", "rfs"),
            ("stuart", "stu"),
            ("sherman", "she"),
        ],
        Faction::Okw => &[
            ("pak4", "ant"),
            ("fallschirm", "fal"),
            ("251_17", "flk"),
            ("flak", "flk"),
            ("251_20", "uhu"),
            ("searchlight", "uhu"),
            ("sws", "sws"),
            ("le_ig_18", "i18"),
            ("jagdpanzer", "jpz"),
            ("jagdtiger", "jtg"),
            ("king_tiger", "ktg"),
            ("king tiger", "ktg"),
            ("kubelwagen", "kub"),
            ("luchs", "llt"),
            ("mg34", "m34"),
            ("mg42", "hmg"),
            ("mortar", "mrt"),
            ("officer", "ofc"),
            ("panzerfusilier", "pfu"),
            ("pioneer", "pio"),
            ("panzer_iv", "pn4"),
            ("panzer iv", "pn4"),
            ("panther", "pnt"),
            ("sdkfz_234", "pum"),
            ("puma", "pum"),
            ("puppchen", "pup"),
            ("sturmtiger", "stg"),
            ("tiger", "tgr"),
            ("volksgrenadier", "vlk"),
        ],
        Faction::British => &[
            ("aec", "aec"),
            ("6_pounder", "ant"),
            ("17_pounder", "ant"),
            ("6-pounder", "ant"),
            ("17-pounder", "ant"),
            ("universal_carrier", "buc"),
            ("universal carrier", "buc"),
            ("crocodile", "ccr"),
            ("comet", "cmt"),
            ("cromwell", "cmw"),
            ("commando", "com"),
            ("sapper", "eng"),
            ("machine_gun", "hmg"),
            ("vickers", "hmg"),
            ("land_mattress", "lmt"),
            ("land mattress", "lmt"),
            ("firefly", "sfi"),
            ("sniper", "sni"),
            ("tommy", "tom"),
            ("infantry section", "tom"),
        ],
    }
}

/// Role line when the squad has no dedicated one. Vehicles never borrow a tank line.
fn unit_ready_role_code(faction: Faction, role: SquadRole, is_mortar: bool) -> &'static str {
    use Faction as F;
    let mortar = |f: Faction| match f {
        F::Soviet | F::Wehrmacht => "mtr",
        F::UsForces | F::Okw => "mrt",
        F::British => "gen",
    };
    if is_mortar || role == SquadRole::Mortar {
        return mortar(faction);
    }
    match (faction, role) {
        (_, SquadRole::AtGun) => "ant",
        (F::Soviet, SquadRole::MachineGun) => "max",
        (F::Wehrmacht, SquadRole::MachineGun) => "m42",
        (_, SquadRole::MachineGun) => "hmg",
        (F::Soviet | F::British, SquadRole::Pioneer) => "eng",
        (F::UsForces, SquadRole::Pioneer) => "ret",
        (F::Wehrmacht | F::Okw, SquadRole::Pioneer) => "pio",
        (F::Soviet, SquadRole::Sniper) => "sni",
        (F::Wehrmacht, SquadRole::Sniper) => "snx",
        (F::British, SquadRole::Sniper) => "sni",
        _ => "gen",
    }
}

/// The announcer code for a fresh squad: its `sbps` stem first, then its display
/// name, then its role, then the generic line.
pub(crate) fn unit_ready_code(
    faction: Faction,
    role: SquadRole,
    retail_squad: &str,
    display_name: &str,
    is_mortar: bool,
) -> &'static str {
    // Milestone 28: every playable squad's audited retail line (its own `speech_code_3`
    // line, the one whose subtitle names it, else `gen`), never another unit's.
    if let Some(code) =
        crate::gui::squad_asset_audit::retail_announcer_code(faction, retail_squad, display_name)
    {
        return code;
    }
    let table = unit_ready_table(faction);
    let lookup = |text: &str| {
        let text = text.to_ascii_lowercase();
        if text.is_empty() {
            return None;
        }
        table
            .iter()
            .find(|(tok, _)| text.contains(tok))
            .map(|&(_, code)| code)
    };
    lookup(retail_squad)
        .or_else(|| lookup(display_name))
        .unwrap_or_else(|| unit_ready_role_code(faction, role, is_mortar))
}

/// Every code an army's table or role fallback can name, plus `gen`.
pub(crate) fn unit_ready_codes(faction: Faction) -> Vec<&'static str> {
    let mut codes: Vec<&'static str> = unit_ready_table(faction)
        .iter()
        .map(|&(_, c)| c)
        .chain(
            [
                SquadRole::AtGun,
                SquadRole::MachineGun,
                SquadRole::Pioneer,
                SquadRole::Sniper,
                SquadRole::Mortar,
                SquadRole::LineInfantry,
            ]
            .map(|role| unit_ready_role_code(faction, role, false)),
        )
        .chain(["gen"])
        .chain(crate::gui::squad_asset_audit::retail_announcer_codes(faction))
        .collect();
    codes.sort_unstable();
    codes.dedup();
    codes
}

/// Decoded "unit ready" lines keyed by army and code.
#[derive(Default)]
struct RawUnitReadyPools {
    clips: Vec<(Faction, &'static str, Vec<Vec<u8>>)>,
    #[cfg(test)]
    paths: Vec<(Faction, &'static str, String)>,
}

impl RawUnitReadyPools {
    /// One pass over the speech paths finds each code's first lines; only those decode.
    fn load(vfs: &Vfs, all_smf: &[String]) -> Self {
        const CANDIDATES: usize = UNIT_READY_CLIPS + 2;
        let mut wanted: Vec<(Faction, &'static str, String, Vec<&str>)> = Vec::new();
        for faction in Faction::all() {
            let stem = unit_ready_stem(faction);
            for code in unit_ready_codes(faction) {
                wanted.push((faction, code, format!("{stem}{code}gen"), Vec::new()));
            }
        }
        for path in all_smf.iter().filter(|p| p.contains("/speech/")) {
            let file = path.rsplit('/').next().unwrap_or(path);
            if !file.contains("_unc_") {
                continue;
            }
            for (_, _, prefix, picks) in wanted.iter_mut() {
                if picks.len() < CANDIDATES && file.starts_with(prefix.as_str()) {
                    picks.push(path);
                }
            }
        }
        let mut out = Self::default();
        for (faction, code, _, picks) in wanted {
            let mut clips = Vec::new();
            for p in picks {
                if clips.len() >= UNIT_READY_CLIPS {
                    break;
                }
                if let Some(d) = vfs.read(p).ok().and_then(|raw| decode_smf(&raw)) {
                    clips.push(d);
                    #[cfg(test)]
                    out.paths.push((faction, code, p.to_string()));
                }
            }
            if !clips.is_empty() {
                out.clips.push((faction, code, clips));
            }
        }
        out
    }

    fn clip_count(&self) -> usize {
        self.clips.iter().map(|(_, _, c)| c.len()).sum()
    }

    fn upload(
        &mut self,
        up: &mut impl FnMut(&mut Vec<Vec<u8>>) -> Vec<Handle<AudioSource>>,
    ) -> HashMap<(Faction, &'static str), Vec<Handle<AudioSource>>> {
        self.clips
            .iter_mut()
            .map(|(f, code, clips)| ((*f, *code), up(clips)))
            .collect()
    }
}

/// The squad's own line, else the army's generic line.
fn unit_ready_pool<'a>(
    bank: &'a AudioBank,
    faction: Faction,
    code: &'static str,
) -> &'a [Handle<AudioSource>] {
    bank.unit_ready
        .get(&(faction, code))
        .or_else(|| bank.unit_ready.get(&(faction, "gen")))
        .map_or(&[][..], Vec::as_slice)
}

/// The pre-M26 Soviet pool behind a code, used only when the archive has no
/// dedicated `_unc_` clip loaded for it.
fn legacy_soviet_cue(code: &str) -> AnnouncerCue {
    match code {
        "cns" => AnnouncerCue::Conscript,
        "eng" => AnnouncerCue::Engineer,
        "max" => AnnouncerCue::Maxim,
        "mtr" => AnnouncerCue::Mortar,
        "ant" => AnnouncerCue::AtGun,
        "t34" => AnnouncerCue::T34,
        "t70" => AnnouncerCue::T70,
        "arc" => AnnouncerCue::Scout,
        "hft" => AnnouncerCue::Halftrack,
        "grd" => AnnouncerCue::Guards,
        "shk" => AnnouncerCue::Shocks,
        "kv1" => AnnouncerCue::Kv1,
        "is2" => AnnouncerCue::Is2,
        _ => AnnouncerCue::AbilityReady,
    }
}

/// The VP warning for `tier`: the enemy's tickets (`enemy`) or the local team's.
fn vp_cue(enemy: bool, tier: i32) -> AnnouncerCue {
    match (enemy, tier) {
        (true, 300) => AnnouncerCue::Enemy300,
        (true, 200) => AnnouncerCue::Enemy200,
        (true, 100) => AnnouncerCue::Enemy100,
        (true, 50) => AnnouncerCue::Enemy50,
        (true, _) => AnnouncerCue::Enemy25,
        (false, 300) => AnnouncerCue::Friendly300,
        (false, 200) => AnnouncerCue::Friendly200,
        (false, 100) => AnnouncerCue::Friendly100,
        (false, 50) => AnnouncerCue::Friendly50,
        (false, _) => AnnouncerCue::Friendly25,
    }
}

/// Whether `cue` is about something going wrong.
fn cue_is_warning(cue: AnnouncerCue) -> bool {
    use AnnouncerCue as A;
    matches!(
        cue,
        A::PointLost
            | A::SectorLost
            | A::HqUnderAttack
            | A::Friendly100
            | A::Friendly50
            | A::Friendly25
            | A::Intel(..)
    )
}

/// The intelligence line of a cue about the state of the match. Every army records its own;
/// all but the Soviet one used to answer a low ticket count with "we lost a point" or "that
/// ability is ready".
fn cue_intel(cue: AnnouncerCue) -> Option<IntelLine> {
    use AnnouncerCue as A;
    Some(match cue {
        A::PointLost => IntelLine::PointLost,
        A::SectorLost => IntelLine::SectorLost,
        A::HqUnderAttack => IntelLine::HqAttacked,
        A::Enemy300 => IntelLine::EnemyTickets(300),
        A::Enemy200 => IntelLine::EnemyTickets(200),
        A::Enemy100 => IntelLine::EnemyTickets(100),
        A::Enemy50 => IntelLine::EnemyTickets(50),
        A::Enemy25 => IntelLine::EnemyTickets(25),
        A::Friendly300 => IntelLine::OwnTickets(300),
        A::Friendly200 => IntelLine::OwnTickets(200),
        A::Friendly100 => IntelLine::OwnTickets(100),
        A::Friendly50 => IntelLine::OwnTickets(50),
        A::Friendly25 => IntelLine::OwnTickets(25),
        _ => return None,
    })
}

fn or_pool<'a>(
    primary: &'a [Handle<AudioSource>],
    fallback: &'a [Handle<AudioSource>],
) -> &'a [Handle<AudioSource>] {
    if primary.is_empty() {
        fallback
    } else {
        primary
    }
}

/// Team-weapon body for each army. OKW's HMG is the MG34; the others match their team weapon.
fn hmg_pool(bank: &AudioBank, faction: Faction) -> &[Handle<AudioSource>] {
    match faction {
        Faction::Soviet => &bank.hmg_maxim,
        Faction::UsForces => or_pool(&bank.hmg_50cal, &bank.hmg_maxim),
        Faction::British => or_pool(&bank.vickers, &bank.hmg_maxim),
        Faction::Wehrmacht => &bank.hmg_mg42,
        Faction::Okw => or_pool(&bank.hmg_mg34, &bank.hmg_mg42),
    }
}

/// Hull / coaxial gun. Soviet DT, German MG34, US M2HB, British Vickers.
fn coaxial_pool(bank: &AudioBank, faction: Faction) -> &[Handle<AudioSource>] {
    match faction {
        Faction::Soviet => or_pool(&bank.hmg_dt, &bank.hmg_maxim),
        Faction::UsForces => or_pool(&bank.hmg_50cal, &bank.hmg_maxim),
        Faction::British => or_pool(&bank.vickers, &bank.hmg_maxim),
        Faction::Wehrmacht | Faction::Okw => or_pool(&bank.hmg_mg34, &bank.hmg_mg42),
    }
}

/// Directory prefix of one army's pinned-by-fire barks. Never another army's folder.
fn pin_voice_prefix(faction: Faction) -> &'static str {
    match faction {
        Faction::Soviet => {
            "data/sound/wav/speech/gameplay/soviet/order_confirmation/conscript_squad_2/sb_cn2_pin_gengen_"
        }
        Faction::Wehrmacht => {
            "data/sound/wav/speech/gameplay/german/event_confirmation/german_grenadiers/xb_gre_pin_gengen_"
        }
        Faction::UsForces => {
            "data/sound/wav/speech/xp1/gameplay/aef/event_confirmation/rifleman_1/"
        }
        Faction::Okw => {
            "data/sound/wav/speech/xp1/gameplay/west_german/event_confirmation/volksgrenadier/"
        }
        Faction::British => "data/sound/wav/speech/xp2/gameplay/tommy/cb_tom_pin_gengen_",
    }
}

fn pin_voice_file(faction: Faction, path: &str) -> bool {
    let prefix = pin_voice_prefix(faction);
    match faction {
        Faction::UsForces | Faction::Okw => path.starts_with(prefix) && path.contains("_pin_gengen_"),
        _ => path.starts_with(prefix),
    }
}

fn pin_voice_pool(bank: &AudioBank, faction: Faction) -> &[Handle<AudioSource>] {
    match faction {
        Faction::Soviet => &bank.voice_pin_sov,
        Faction::Wehrmacht => &bank.voice_pin_weh,
        Faction::UsForces => &bank.voice_pin_us,
        Faction::Okw => &bank.voice_pin_okw,
        Faction::British => &bank.voice_pin_uk,
    }
}

/// The gun a shot's report is gated on. `mount` is the hardpoint of a vehicle's gun
/// (issue #98): its coaxial, hull and pintle guns each fire their own bursts, and one never
/// silences another.
fn burst_gate_key(squad_id: Option<u32>, mount: Option<u8>, x: f32, z: f32) -> u32 {
    if let Some(id) = squad_id {
        return (id.wrapping_mul(16) | u32::from(mount.unwrap_or(0) & 15)) & 0x1fff_ffff;
    }
    let qx = (x * 2.0) as i32 as u32;
    let qz = (z * 2.0) as i32 as u32;
    0x8000_0000 | qx.wrapping_mul(0x045d_9f3b) ^ qz.wrapping_mul(0x119d_e1f3)
}

/// Sustained-burst gain. The 0.40 body keeps a distant MG present; the last factor
/// eases it to silence at the edge of earshot instead of a 0.2 floor that cut off.
fn hmg_burst_gain(atten: f32, scale: f32) -> f32 {
    let edge = (atten / 0.06).clamp(0.0, 1.0);
    ((scale * (0.40 + 0.60 * atten)).min(1.0) * edge).max(0.0)
}

/// Start one sustained burst for this gun. A live gate swallows the retrigger so the
/// 2s loop is not stacked into a smear, and a second gun in the same tick can still speak.
#[allow(clippy::too_many_arguments)]
fn start_hmg_burst(
    commands: &mut Commands,
    director: &mut AudioDirector,
    pool: &[Handle<AudioSource>],
    mech: &[Handle<AudioSource>],
    impact_pool: &[Handle<AudioSource>],
    key: u32,
    atten: f32,
    pan: Bearing,
    gate: f32,
    gain_scale: f32,
    with_impact: bool,
) -> bool {
    if pool.is_empty() || atten <= INAUDIBLE_GAIN {
        return false;
    }
    if director.hmg_burst_left.get(&key).copied().unwrap_or(0.0) > 0.05 {
        return false;
    }
    let gain = hmg_burst_gain(atten, gain_scale);
    let handle = director.pick(pool);
    play_at(commands, handle, gain, pan);
    // Retail layers the gun's mechanism loop under the fire loop (M31).
    if !mech.is_empty() {
        let m = director.pick(mech);
        play_at(commands, m, gain * HMG_MECH_GAIN, pan);
    }
    director.hmg_burst_left.insert(key, gate.max(0.5));
    if with_impact && director.hmg_impact_cd <= 0.0 && !impact_pool.is_empty() {
        let impact = director.pick(impact_pool);
        play_at(commands, impact, (gain * 0.62).min(0.7), pan);
        director.hmg_impact_cd = 0.62;
    }
    true
}

/// The local player's army, or `None` when that player is not in the match.
/// Speech never invents Soviet for a missing player (BUG-114).
fn local_faction_known(sim: &SimResource) -> Option<Faction> {
    sim.world
        .players
        .get(sim.local_player_id as usize)
        .map(|player| player.faction)
}

/// Firing squad's army. `owner` is the index into `sim.world.players`.
fn faction_for_shot(sim: &SimResource, team: TeamId, owner: Option<u8>) -> Faction {
    if let Some(owner) = owner
        && let Some(player) = sim.world.players.get(owner as usize) {
            return player.faction;
        }
    sim.world
        .players
        .iter()
        .find(|player| player.team == team)
        .map(|player| player.faction)
        .unwrap_or(if team == 0 {
            Faction::Soviet
        } else {
            Faction::Wehrmacht
        })
}

fn faction_speech(bank: &AudioBank, faction: Faction) -> Option<&FactionSpeech> {
    match faction {
        Faction::Soviet => None,
        Faction::Wehrmacht => Some(&bank.weh),
        Faction::UsForces => Some(&bank.us),
        Faction::Okw => Some(&bank.okw),
        Faction::British => Some(&bank.british),
    }
}

fn cannon_pool(bank: &AudioBank, faction: Faction) -> &[Handle<AudioSource>] {
    let primary = match faction {
        Faction::Soviet => &bank.cannon_soviet,
        Faction::Wehrmacht => &bank.cannon_german,
        Faction::UsForces => &bank.cannon_us,
        Faction::Okw => &bank.cannon_okw,
        Faction::British => &bank.cannon_british,
    };
    if !primary.is_empty() {
        return primary;
    }
    if faction.is_allies() {
        &bank.cannon_soviet
    } else {
        &bank.cannon_german
    }
}

/// How long one sustained-burst clip holds the gun before the next burst may start.
/// The retail loops are about 1.7–2.3s of automatic fire. Restarting a little early
/// overlaps the tail so consecutive sim bursts sound like one sustained gun, not clicks.
const HMG_BURST_GATE: f32 = 1.35;
/// Close-range gain. Distance still scales it (a 0.40 body keeps a distant MG present).
/// M30: down from 0.85 so a sustained MG is a lively firefight bed under the speech
/// and the announcer, never on top of them.
const HMG_BURST_GAIN: f32 = 0.64;
/// BUG-231: a crew-served HMG (MG42, MG34, Maxim, DShK, M2HB, M1919, Vickers, a bunker
/// or halftrack MG) at the camera. JD heard the MG42 as far too quiet: it sat at 0.64,
/// 1.3 dB over a rifle, in the Near range that dips 20% at the tactical zoom and is gone
/// at 68 m. It now sits over every small arm and the autocannon and under the sniper
/// crack, carries the Medium range, and each gun keeps its own loudness trim and mech
/// layer, so the MG42's -6 dBFS retail loop is the loudest MG on the field.
pub(crate) const MIX_TEAM_HMG_GAIN: f32 = 0.76;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ArmClock {
    Hmg,
    Rifle,
    Ptrs,
    Sniper,
}

/// Which retail pool a shot draws from. Split from [`small_arm_play`] so tests
/// can check routing without an uploaded [`AudioBank`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum WeaponPool {
    TeamHmg,
    Coaxial,
    /// M2HB .50 cal loop. Scout cars and halftracks, never a tank cannon.
    ScoutHmg,
    SniperCrack,
    Ptrs,
    Ppsh,
    Kar98,
    Garand,
    Enfield,
    Mp44,
    Smg,
    Rifle,
}

struct ArmChoice {
    pool: WeaponPool,
    clock: ArmClock,
    set_cd: f32,
    volume: f32,
}

/// Close-range sniper crack (BUG-113). Above rifles (0.55) and the HMG bed (0.64),
/// under unit speech (0.82) and the announcer (0.90), and under 1.0 so the report
/// itself never clips. M30 had dropped this to 0.65, level with a scout MG.
const SNIPER_CRACK_GAIN: f32 = 0.78;
/// Scout / halftrack .50 cal: the top of the small-arms band, over the rifles.
const SCOUT_MG_GAIN: f32 = 0.65;
/// Small-arms report (M26: up from 0.36 so rifles read over the ambience; M30: 0.55, a
/// lively crackle that stays under unit speech).
pub(crate) const RIFLE_GAIN: f32 = 0.55;
/// Shared rifle clock between reports (M26: relaxed from 0.14-0.16 s so a firefight
/// is not thinned to one crack per volley).
pub(crate) const RIFLE_CD: f32 = 0.08;

fn arm_choice(faction: Faction, role: Option<SquadRole>, name: &str, want_ptrs: bool) -> ArmChoice {
    if matches!(role, Some(SquadRole::ScoutVehicle | SquadRole::Halftrack)) {
        return ArmChoice {
            pool: WeaponPool::ScoutHmg,
            clock: ArmClock::Hmg,
            set_cd: HMG_BURST_GATE,
            volume: SCOUT_MG_GAIN,
        };
    }
    if matches!(role, Some(SquadRole::Sniper)) {
        return ArmChoice {
            pool: WeaponPool::SniperCrack,
            clock: ArmClock::Sniper,
            set_cd: 0.45,
            volume: SNIPER_CRACK_GAIN,
        };
    }
    match (faction, role) {
        (_, Some(SquadRole::MachineGun)) => ArmChoice {
            pool: WeaponPool::TeamHmg,
            clock: ArmClock::Hmg,
            set_cd: HMG_BURST_GATE,
            volume: HMG_BURST_GAIN,
        },
        (_, Some(SquadRole::LightTank)) => ArmChoice {
            pool: WeaponPool::Coaxial,
            clock: ArmClock::Hmg,
            set_cd: HMG_BURST_GATE,
            volume: MIX_COAX_GAIN,
        },
        (Faction::Soviet, Some(SquadRole::LineInfantry)) if name.contains("Shock") => ArmChoice {
            pool: WeaponPool::Ppsh,
            clock: ArmClock::Rifle,
            set_cd: 0.07,
            volume: RIFLE_GAIN + MIX_SMG_LIFT,
        },
        (Faction::Soviet, Some(SquadRole::LineInfantry)) if name.contains("Guard") && want_ptrs => {
            ArmChoice {
                pool: WeaponPool::Ptrs,
                clock: ArmClock::Ptrs,
                set_cd: 0.42,
                volume: MIX_PTRS_GAIN,
            }
        }
        (Faction::Soviet, _) => ArmChoice {
            pool: WeaponPool::Rifle,
            clock: ArmClock::Rifle,
            set_cd: RIFLE_CD,
            volume: RIFLE_GAIN,
        },
        (Faction::Wehrmacht, Some(SquadRole::Pioneer)) => ArmChoice {
            pool: WeaponPool::Smg,
            clock: ArmClock::Rifle,
            set_cd: RIFLE_CD,
            volume: RIFLE_GAIN,
        },
        (Faction::Wehrmacht, _) => ArmChoice {
            pool: WeaponPool::Kar98,
            clock: ArmClock::Rifle,
            set_cd: RIFLE_CD + 0.01,
            volume: RIFLE_GAIN,
        },
        (Faction::UsForces, _) => ArmChoice {
            pool: WeaponPool::Garand,
            clock: ArmClock::Rifle,
            set_cd: RIFLE_CD,
            volume: RIFLE_GAIN,
        },
        (Faction::British, _) => ArmChoice {
            pool: WeaponPool::Enfield,
            clock: ArmClock::Rifle,
            set_cd: RIFLE_CD + 0.01,
            volume: RIFLE_GAIN,
        },
        (Faction::Okw, _) => ArmChoice {
            pool: WeaponPool::Mp44,
            clock: ArmClock::Rifle,
            set_cd: RIFLE_CD,
            volume: RIFLE_GAIN + MIX_SMG_LIFT,
        },
    }
}

struct ArmPlay<'a> {
    pool: &'a [Handle<AudioSource>],
    clock: ArmClock,
    set_cd: f32,
    volume: f32,
}

fn weapon_pool(
    bank: &AudioBank,
    faction: Faction,
    which: WeaponPool,
) -> &[Handle<AudioSource>] {
    match which {
        WeaponPool::TeamHmg => hmg_pool(bank, faction),
        WeaponPool::Coaxial => coaxial_pool(bank, faction),
        WeaponPool::ScoutHmg => or_pool(&bank.hmg_50cal, &bank.hmg_maxim),
        // No rifle-body stand-in: that pool is the quiet Mosin, not the crack.
        WeaponPool::SniperCrack => &bank.sniper_crack,
        WeaponPool::Ptrs => &bank.ptrs,
        WeaponPool::Ppsh => or_pool(&bank.ppsh, &bank.rifle),
        WeaponPool::Kar98 => or_pool(&bank.kar98, &bank.rifle),
        WeaponPool::Garand => or_pool(&bank.garand, &bank.rifle),
        WeaponPool::Enfield => or_pool(&bank.enfield, &bank.rifle),
        WeaponPool::Mp44 => or_pool(&bank.mp44, or_pool(&bank.smg, &bank.rifle)),
        WeaponPool::Smg => or_pool(&bank.smg, &bank.rifle),
        WeaponPool::Rifle => &bank.rifle,
    }
}

fn small_arm_play<'a>(
    bank: &'a AudioBank,
    faction: Faction,
    role: Option<SquadRole>,
    name: &str,
    want_ptrs: bool,
) -> ArmPlay<'a> {
    let choice = arm_choice(faction, role, name, want_ptrs);
    ArmPlay {
        pool: weapon_pool(bank, faction, choice.pool),
        clock: choice.clock,
        set_cd: choice.set_cd,
        volume: choice.volume,
    }
}

enum CrewVoice {
    Hmg,
    Mortar,
    AtGun,
}

fn crew_kind(name: &str, role: SquadRole, is_mortar: bool) -> CrewVoice {
    let n = name.to_ascii_lowercase();
    if is_mortar || n.contains("mortar") {
        CrewVoice::Mortar
    } else if role == SquadRole::AtGun
        || n.contains("zis")
        || n.contains("anti-tank")
        || n.contains("at gun")
    {
        CrewVoice::AtGun
    } else {
        CrewVoice::Hmg
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SovietVoiceKind {
    Conscript,
    Engineer,
    CrewHmg,
    CrewMortar,
    CrewAt,
    Tank,
    T70,
    Scout,
    Guards,
    Shocks,
}

fn soviet_voice_kind(role: SquadRole, name: &str, is_mortar: bool) -> SovietVoiceKind {
    let n = name.to_ascii_lowercase();
    if is_mortar || n.contains("mortar") {
        return SovietVoiceKind::CrewMortar;
    }
    if n.contains("t-70") || n.contains("t70") {
        return SovietVoiceKind::T70;
    }
    if matches!(role, SquadRole::ScoutVehicle | SquadRole::Halftrack) {
        return SovietVoiceKind::Scout;
    }
    match role {
        SquadRole::Pioneer => SovietVoiceKind::Engineer,
        SquadRole::MachineGun | SquadRole::AtGun | SquadRole::Mortar => {
            match crew_kind(name, role, role == SquadRole::Mortar) {
                CrewVoice::Hmg => SovietVoiceKind::CrewHmg,
                CrewVoice::Mortar => SovietVoiceKind::CrewMortar,
                CrewVoice::AtGun => SovietVoiceKind::CrewAt,
            }
        }
        r if r.is_vehicle() => SovietVoiceKind::Tank,
        SquadRole::LineInfantry | SquadRole::EliteInfantry if name.contains("Shock") => {
            SovietVoiceKind::Shocks
        }
        SquadRole::LineInfantry | SquadRole::EliteInfantry if name.contains("Guard") => {
            SovietVoiceKind::Guards
        }
        _ => SovietVoiceKind::Conscript,
    }
}

fn soviet_unit_voice<'a>(
    bank: &'a AudioBank,
    role: SquadRole,
    name: &str,
    is_mortar: bool,
    order: bool,
) -> &'a [Handle<AudioSource>] {
    let kind = soviet_voice_kind(role, name, is_mortar);
    let (sel, ord) = match kind {
        SovietVoiceKind::Conscript => (&bank.voice_conscript_sel, &bank.voice_conscript_ord),
        SovietVoiceKind::Engineer => (&bank.voice_engineer_sel, &bank.voice_engineer_ord),
        SovietVoiceKind::CrewHmg => (&bank.voice_hmg_sel, &bank.voice_hmg_ord),
        SovietVoiceKind::CrewMortar => (&bank.voice_mortar_sel, &bank.voice_mortar_ord),
        SovietVoiceKind::CrewAt => (&bank.voice_atgun_sel, &bank.voice_atgun_ord),
        SovietVoiceKind::Tank => (&bank.voice_tank_sel, &bank.voice_tank_ord),
        SovietVoiceKind::T70 => (&bank.voice_t70_sel, &bank.voice_t70_ord),
        SovietVoiceKind::Scout => (&bank.voice_scout_sel, &bank.voice_scout_ord),
        SovietVoiceKind::Guards => (&bank.voice_guards_sel, &bank.voice_guards_ord),
        SovietVoiceKind::Shocks => (&bank.voice_shocks_sel, &bank.voice_shocks_ord),
    };
    if order {
        if ord.is_empty() { sel } else { ord }
    } else if sel.is_empty() {
        ord
    } else {
        sel
    }
}

fn speech_role_pool(
    speech: &FactionSpeech,
    role: SquadRole,
    order: bool,
) -> &[Handle<AudioSource>] {
    let (sel, ord) = match role {
        SquadRole::Pioneer => (&speech.pioneer_sel, &speech.pioneer_ord),
        r if r.is_vehicle() => (&speech.tank_sel, &speech.tank_ord),
        _ => (&speech.line_sel, &speech.line_ord),
    };
    let primary = if order { ord } else { sel };
    if !primary.is_empty() {
        return primary;
    }
    let line = if order {
        &speech.line_ord
    } else {
        &speech.line_sel
    };
    if !line.is_empty() {
        return line;
    }
    if order {
        &speech.line_sel
    } else {
        &speech.line_ord
    }
}

fn unit_voice_pool<'a>(
    bank: &'a AudioBank,
    faction: Faction,
    role: SquadRole,
    name: &str,
    is_mortar: bool,
    order: bool,
) -> &'a [Handle<AudioSource>] {
    squad_voice_pool(bank, faction, role, "", name, is_mortar, order)
}

/// Where a squad's select / order barks come from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum VoiceRoute {
    /// A vehicle crew's own retail bank.
    Crew(VehicleVoiceBank),
    /// A Soviet unit bank (conscripts, Guards, the T-70 crew and so on).
    Soviet(SovietVoiceKind),
    /// The army's line / pioneer / tank role pool.
    Army(Faction),
}

impl VoiceRoute {
    /// The army whose voices this route plays.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn faction(self) -> Faction {
        match self {
            Self::Crew(bank) => bank.faction(),
            Self::Soviet(_) => Faction::Soviet,
            Self::Army(faction) => faction,
        }
    }
}

/// The voice sources of a `faction` squad, best first. Milestone 28: every one is that
/// army's own. A crew bank comes first (the KV-1 crew, not the T-34/76 one), then the
/// army's pools. Before, a British, US, OKW or Wehrmacht scout car or half-track, and
/// any squad whose army pool was empty, spoke Russian with the Soviet crews.
pub(crate) fn squad_voice_routes(
    faction: Faction,
    role: SquadRole,
    retail_squad: &str,
    name: &str,
    is_mortar: bool,
) -> [Option<VoiceRoute>; 2] {
    let crew = speech_bank_for_squad(faction, role, retail_squad, name).map(VoiceRoute::Crew);
    let army = if faction == Faction::Soviet {
        VoiceRoute::Soviet(soviet_voice_kind(role, name, is_mortar))
    } else {
        VoiceRoute::Army(faction)
    };
    [crew, Some(army)]
}

/// Select / order barks for a squad. The retail sbps stem (`kv-1_mp`) is tried before
/// the display name, so a KV-1 speaks with its own crew bank even when renamed. An army
/// with no clip for the squad stays silent rather than borrow another army's voice.
fn squad_voice_pool<'a>(
    bank: &'a AudioBank,
    faction: Faction,
    role: SquadRole,
    retail_squad: &str,
    name: &str,
    is_mortar: bool,
    order: bool,
) -> &'a [Handle<AudioSource>] {
    for route in squad_voice_routes(faction, role, retail_squad, name, is_mortar)
        .into_iter()
        .flatten()
    {
        let pool = match route {
            VoiceRoute::Crew(vb) => bank.vehicle_voice.pool(vb, order),
            VoiceRoute::Soviet(_) => soviet_unit_voice(bank, role, name, is_mortar, order),
            VoiceRoute::Army(f) => {
                faction_speech(bank, f).map_or(&[][..], |sp| speech_role_pool(sp, role, order))
            }
        };
        if !pool.is_empty() {
            return pool;
        }
    }
    &[]
}

/// A one-off squad shout the input layer raises for the local player's own squad.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Shout {
    /// Retreat order: "Fall back!"
    Retreat,
    /// Thrown grenade or Molotov.
    Molotov,
    /// Thrown anti-tank grenade.
    AtGrenade,
}

impl Shout {
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) const ALL: [Self; 3] = [Self::Retreat, Self::Molotov, Self::AtGrenade];
}

/// The pool a `faction` shout plays from. Only that army's own clips: the M38 cast line
/// first, then the army's legacy pool. The Soviet conscript pools serve the Soviets
/// alone; any other army with no clip stays silent (BUG-114, BUG-134).
fn shout_pool(bank: &AudioBank, faction: Faction, shout: Shout) -> &[Handle<AudioSource>] {
    if shout == Shout::Retreat {
        let m38 = m38_voice_pool(bank, m38_base_speaker(faction, false), VoiceLine::Retreat);
        if !m38.is_empty() {
            return m38;
        }
    }
    if faction == Faction::Soviet {
        return match shout {
            Shout::Retreat => &bank.voice_conscript_ret,
            Shout::Molotov | Shout::AtGrenade => &bank.voice_conscript_mol,
        };
    }
    let Some(sp) = faction_speech(bank, faction) else {
        return &[];
    };
    let own = match shout {
        Shout::Retreat => &sp.line_retreat,
        Shout::Molotov => &sp.line_grenade,
        Shout::AtGrenade => &sp.line_at_grenade,
    };
    if !own.is_empty() {
        return own;
    }
    unit_voice_pool(bank, faction, SquadRole::LineInfantry, "", false, true)
}

/// Radius around a local squad inside which an incoming shot makes it shout.
const CHATTER_TARGET_RADIUS: f32 = 8.0;

/// Whether a shot is the local player's own fight: fired by one of their squads, or
/// landing on one. Battle chatter is the local army's own soldiers talking, so a
/// firefight between other armies (an AI ally against the enemy, or two enemies)
/// that happens to be on camera stays quiet instead of borrowing a voice (BUG-134).
pub(crate) fn chatter_is_local_fight(
    world: &SimWorld,
    local: u8,
    shooter_owner: Option<u8>,
    to: (f32, f32),
) -> bool {
    if shooter_owner == Some(local) {
        return true;
    }
    world.squads.values().any(|s| {
        s.owner == local
            && s.models > 0
            && (s.x - to.0).hypot(s.z - to.1) <= CHATTER_TARGET_RADIUS
    })
}

fn combat_chatter_pool(bank: &AudioBank, faction: Faction) -> &[Handle<AudioSource>] {
    let Some(speech) = faction_speech(bank, faction) else {
        return &bank.battle_chatter;
    };
    if !speech.line_sel.is_empty() {
        &speech.line_sel
    } else if !speech.line_ord.is_empty() {
        &speech.line_ord
    } else {
        &[]
    }
}

fn announcer_pool(
    bank: &AudioBank,
    faction: Faction,
    cue: AnnouncerCue,
) -> &[Handle<AudioSource>] {
    if let AnnouncerCue::UnitReady(army, code) = cue {
        let own = unit_ready_pool(bank, army, code);
        if !own.is_empty() || army != Faction::Soviet {
            return own;
        }
        return soviet_announcer_pool(bank, legacy_soviet_cue(code));
    }
    if let AnnouncerCue::Intel(army, line) = cue {
        return m38_intel_pool(bank, army, line);
    }
    if let Some(line) = cue_intel(cue) {
        let own = m38_intel_pool(bank, faction, line);
        if !own.is_empty() {
            return own;
        }
    }
    let Some(speech) = faction_speech(bank, faction) else {
        return soviet_announcer_pool(bank, cue);
    };
    match cue {
        AnnouncerCue::Victory => &speech.ann_victory,
        AnnouncerCue::Defeat => &speech.ann_defeat,
        AnnouncerCue::PointLost | AnnouncerCue::SectorLost => &speech.ann_lost,
        // An army without the line stays silent: no other line says the same.
        AnnouncerCue::HqUnderAttack
        | AnnouncerCue::Enemy300
        | AnnouncerCue::Enemy200
        | AnnouncerCue::Enemy100
        | AnnouncerCue::Enemy50
        | AnnouncerCue::Enemy25
        | AnnouncerCue::Friendly300
        | AnnouncerCue::Friendly200
        | AnnouncerCue::Friendly100
        | AnnouncerCue::Friendly50
        | AnnouncerCue::Friendly25 => &[],
        AnnouncerCue::Conscript
        | AnnouncerCue::Engineer
        | AnnouncerCue::Maxim
        | AnnouncerCue::Mortar
        | AnnouncerCue::AtGun
        | AnnouncerCue::T34
        | AnnouncerCue::T70
        | AnnouncerCue::Scout
        | AnnouncerCue::Halftrack
        | AnnouncerCue::Guards
        | AnnouncerCue::Shocks
        | AnnouncerCue::Kv1
        | AnnouncerCue::Is2
        | AnnouncerCue::AbilityReady => &speech.ann_ready,
        AnnouncerCue::UnitReady(army, code) => unit_ready_pool(bank, army, code),
        AnnouncerCue::Intel(army, line) => m38_intel_pool(bank, army, line),
    }
}

fn soviet_announcer_pool(bank: &AudioBank, cue: AnnouncerCue) -> &[Handle<AudioSource>] {
    match cue {
        AnnouncerCue::Conscript => &bank.ann_conscript,
        AnnouncerCue::Engineer => &bank.ann_engineer,
        AnnouncerCue::Maxim => &bank.ann_maxim,
        AnnouncerCue::Mortar => &bank.ann_mortar,
        AnnouncerCue::AtGun => &bank.ann_at,
        AnnouncerCue::T34 => &bank.ann_t34,
        AnnouncerCue::T70 => &bank.ann_t70,
        AnnouncerCue::Scout => &bank.ann_scout,
        AnnouncerCue::Halftrack => &bank.ann_halftrack,
        AnnouncerCue::Guards => &bank.ann_guards,
        AnnouncerCue::Shocks => &bank.ann_shocks,
        AnnouncerCue::Kv1 => &bank.ann_kv1,
        AnnouncerCue::Is2 => &bank.ann_is2,
        AnnouncerCue::PointLost => &bank.ann_point_lost,
        AnnouncerCue::SectorLost => &bank.ann_sector_lost,
        AnnouncerCue::Enemy300 => &bank.ann_enemy_300,
        AnnouncerCue::Enemy200 => &bank.ann_enemy_200,
        AnnouncerCue::Enemy100 => &bank.ann_enemy_100,
        AnnouncerCue::Enemy50 => &bank.ann_enemy_50,
        AnnouncerCue::Enemy25 | AnnouncerCue::Friendly25 => &[],
        AnnouncerCue::Friendly300 => &bank.ann_friendly_300,
        AnnouncerCue::Friendly200 => &bank.ann_friendly_200,
        AnnouncerCue::Friendly100 => &bank.ann_friendly_100,
        AnnouncerCue::Friendly50 => &bank.ann_friendly_50,
        AnnouncerCue::Victory => &bank.ann_victory,
        AnnouncerCue::Defeat => &bank.ann_defeat,
        AnnouncerCue::HqUnderAttack => &bank.ann_hq,
        AnnouncerCue::AbilityReady => &bank.ann_ability,
        AnnouncerCue::UnitReady(army, code) => unit_ready_pool(bank, army, code),
        AnnouncerCue::Intel(army, line) => m38_intel_pool(bank, army, line),
    }
}

fn layer_il2_flyby(commands: &mut Commands, director: &mut AudioDirector, bank: &AudioBank) {
    if director.flyby_cd > 0.0 {
        return;
    }
    let flyby = director.pick(&bank.il2_flyby);
    play_one_shot(commands, flyby, 0.46);
    director.flyby_cd = 2.8;
}

fn approach(current: f32, target: f32, dt: f32) -> f32 {
    let blend = 1.0 - (-dt / 0.30).exp();
    let next = current + (target - current) * blend;
    if target == 0.0 && next < 0.005 {
        0.0
    } else {
        next
    }
}

/// Drive-gear loudness for a tank at `dist` meters: the M47 Medium curve, zero past
/// 95 m, with no step anywhere.
const ENGINE_ROLLOFF_SCALE: f32 = 1.5;

fn tank_engine_target(dist: f32) -> f32 {
    MIX_ENGINE_LOOP_GAIN * range_gain(SoundRange::Medium, dist)
}

/// Closest living tank that is actually rolling. A stopped tank, including one
/// that was only just given an order, contributes nothing.
fn nearest_moving_tank(sim: &SimResource, ear: CameraEar) -> Option<(f32, bool)> {
    let mut best: Option<(f32, bool)> = None;
    for squad in sim.world.squads.values() {
        if squad.role != SquadRole::LightTank || squad.models == 0 || squad.total_hp() <= 0.0 {
            continue;
        }
        if squad.cur_speed <= 0.35 {
            continue;
        }
        let dist = ear.distance(squad.x, squad.z);
        if best.map(|(prev, _)| dist < prev).unwrap_or(true) {
            best = Some((dist, squad.engine_damaged));
        }
    }
    best
}

fn silence_tank_engines(
    director: &mut AudioDirector,
    layers: &mut TankLoopQuery,
) {
    director.engine_level = 0.0;
    for mut sink in layers {
        sink.set_volume(Volume::Linear(0.0));
    }
}

fn update_tank_engines(
    director: &mut AudioDirector,
    sim: &SimResource,
    ear: CameraEar,
    dt: f32,
    master: f32,
    layers: &mut TankLoopQuery,
) {
    let nearest = nearest_moving_tank(sim, ear);
    let target = nearest
        .map(|(dist, _)| tank_engine_target(dist) * ear.engine_zoom())
        .unwrap_or(0.0);
    director.engine_level = approach(director.engine_level, target, dt);
    // A damaged engine (M31): louder, and knocking on an uneven beat.
    let factor = if nearest.is_some_and(|(_, damaged)| damaged) {
        damaged_engine_factor(director.engine_phase)
    } else {
        1.0
    };
    for mut sink in layers {
        sink.set_volume(Volume::Linear(looping_volume(director.engine_level * factor, master)));
    }
}

/// Volume for a long-lived looping sink (music stems, engine drone). Bevy applies
/// `GlobalVolume` only when a sound starts, so every per-frame `set_volume` on a loop
/// scales by the Options "Master Volume" itself; a change is heard on the next frame.
pub(crate) fn looping_volume(level: f32, master: f32) -> f32 {
    let master = if master.is_finite() {
        master.clamp(0.0, 1.0)
    } else {
        1.0
    };
    (level.max(0.0) * master).clamp(0.0, 1.0)
}

impl AudioDirector {
    /// Whether the world went back in time since the last look: another match began, or a
    /// replay was wound back.
    fn hears_another_match(&self, world: &SimWorld) -> bool {
        world.tick < self.last_sim_tick
    }

    /// Forget the match heard so far and keep only the player's own switches. Ids, the
    /// result and the score start again with every match: what was remembered of the last
    /// one kept the next one's tickers and its victory line silent.
    fn start_match_over(&mut self) {
        *self = Self { muted: self.muted, music_enabled: self.music_enabled, rng: self.rng, ..Self::default() };
    }
}

fn note_world_without_playing(director: &mut AudioDirector, sim: &SimResource) {
    if director.last_sim_tick != sim.world.tick {
        note_under_fire_without_playing(director, sim);
        director.hulls.look(&sim.world, sim.local_player_id);
        director.alerts.clear();
        // Learn the soundscape's world so unmuting does not replay it.
        let clock = director.clock;
        let _ = observe_soundscape(&mut director.scape, &sim.world, clock);
    }
    director.last_sim_tick = sim.world.tick;
    let clock = director.clock;
    director.ordnance.learn(&sim.world, clock);
    director.heard_demo_craters = demo_crater_ids(&sim.world);
    director.seen_grenade_ids = sim.world.grenades.iter().map(|g| g.id).collect();
    director.whistled_grenade_ids = director.seen_grenade_ids.clone();
    crate::landed_flame_bottles(&mut director.flame_bottles, &sim.world.grenades);
    director.seen_fire_ids = sim.world.fire_zones.iter().map(|z| z.id).collect();
    if let Some(newest) = sim.world.tickers.iter().map(|t| t.id).max() {
        director.last_ticker_id = director.last_ticker_id.max(newest);
    }
    director.last_point_owners = sim.world.points.iter().map(|p| p.owner_team).collect();
    director.prev_vp = sim.world.team_vp;
    director.hmg_burst_left.clear();
    director.suppress_state.clear();
    let local = sim.local_player_id;
    for squad in sim.world.squads.values() {
        if squad.owner == local {
            director.known_own_squads.insert(squad.id);
        }
        director
            .suppress_state
            .insert(squad.id, squad.suppression_status);
    }
    director.squads_seeded = true;
    director
        .known_own_squads
        .retain(|id| sim.world.squads.contains_key(id));
    if let Some(hq) = local_hq(&sim.world, local) {
        director.last_hq_hp = hq.hp;
        director.hq_seen = true;
    }
    if let Some(player) = sim.world.players.get(local as usize) {
        director.last_command_points = player.command_points;
        director.last_cooling_count = player
            .ability_cooldowns
            .values()
            .filter(|cd| **cd > 0.0)
            .count();
        director.cp_seeded = true;
    }
    director.announcer_queue.clear();
}

/// The local player's team. Team 0 when the local player is missing.
fn local_team(world: &SimWorld, local: u8) -> TeamId {
    world.players.get(local as usize).map_or(0, |p| p.team)
}

/// The local player's own HQ, else the first HQ of the local team.
fn local_hq(world: &SimWorld, local: u8) -> Option<&poz2_sim::PlacedBuilding> {
    let team = local_team(world, local);
    let hq = |b: &&poz2_sim::PlacedBuilding| b.kind == BuildingKind::Hq;
    world
        .buildings
        .iter()
        .filter(hq)
        .find(|b| b.owner == local)
        .or_else(|| world.buildings.iter().filter(hq).find(|b| b.team == team))
}

/// "Unit ready" cues for the local player's squads that are new since the last look.
/// Retail announces only your own units in your own announcer's voice: an allied AI
/// army's (or, for a player on team 1, the enemy's) fresh squads stay unannounced, and so
/// does an abandoned gun your soldiers recrew (M75, BUG-428). The first look only records
/// what is already on the field.
pub(crate) fn fresh_unit_ready_cues(
    world: &SimWorld,
    local: u8,
    faction: Faction,
    known: &mut HashSet<u32>,
    seeded: &mut bool,
) -> Vec<AnnouncerCue> {
    let mut fresh = Vec::new();
    // M75 (BUG-428): a team weapon or vehicle the player's soldiers just recrewed is no
    // new unit. Retail stays silent; the crew's own "manning it" bark is the cue.
    let recrewed: HashSet<u32> = world.last_recrew_transfers.iter().map(|t| t.crew).collect();
    for squad in world.squads.values() {
        // Every squad on the field is remembered, the enemy's and abandoned guns too, so
        // one that changes hands is not taken for a fresh one.
        let new = known.insert(squad.id);
        if squad.owner != local || recrewed.contains(&squad.id) {
            continue;
        }
        if new && *seeded {
            fresh.push(AnnouncerCue::UnitReady(
                faction,
                unit_ready_code(
                    faction,
                    squad.role,
                    &squad.retail_squad,
                    &squad.display_name,
                    squad.weapon.is_mortar,
                ),
            ));
        }
    }
    *seeded = true;
    known.retain(|id| world.squads.contains_key(id));
    fresh
}

fn observe_match_announcer(director: &mut AudioDirector, sim: &SimResource, faction: Faction) {
    let local = sim.local_player_id;
    let team = local_team(&sim.world, local);
    let fresh = fresh_unit_ready_cues(
        &sim.world,
        local,
        faction,
        &mut director.known_own_squads,
        &mut director.squads_seeded,
    );
    for cue in fresh {
        enqueue_announcer(director, cue);
    }

    let vp = sim.world.team_vp;
    for (t, &cur) in vp.iter().enumerate() {
        if let Some(tier) = voice_alerts::vp_tier_crossed(director.prev_vp[t], cur) {
            let cue = vp_cue(t != team as usize, tier);
            if tier <= voice_alerts::VP_URGENT_TIER {
                enqueue_announcer_front(director, cue);
            } else {
                enqueue_announcer(director, cue);
            }
        }
        director.prev_vp[t] = cur;
    }

    if !director.outcome_announced
        && let Some(winner) = sim.world.winner_team {
            director.outcome_announced = true;
            enqueue_announcer(
                director,
                if winner == team {
                    AnnouncerCue::Victory
                } else {
                    AnnouncerCue::Defeat
                },
            );
        }

    if let Some(hq) = local_hq(&sim.world, local) {
        if !director.hq_seen {
            director.last_hq_hp = hq.hp;
            director.hq_seen = true;
        } else if hq.hp > director.last_hq_hp {
            director.last_hq_hp = hq.hp;
        } else if director.last_hq_hp - hq.hp >= 40.0 && hq.hp > 0.0 {
            enqueue_announcer(director, AnnouncerCue::HqUnderAttack);
            director.last_hq_hp = hq.hp;
        }
    }

    if let Some(player) = sim.world.players.get(local as usize) {
        let cooling = player
            .ability_cooldowns
            .values()
            .chain(player.doctrine_cooldowns.values())
            .filter(|cd| **cd > 0.0)
            .count();
        if director.cp_seeded && cooling < director.last_cooling_count {
            enqueue_announcer(director, AnnouncerCue::AbilityReady);
        }
        if director.cp_seeded && player.command_points > director.last_command_points {
            let prev_cp = director.last_command_points;
            let now_cp = player.command_points;
            let crossed = |required: u32| required > prev_cp && required <= now_cp;
            let retail = player
                .active_retail_commander
                .and_then(poz2_sim::RetailCommander::by_server_id);
            let unlocked = if let Some(row) = retail {
                row.doctrine().iter().any(|ability| {
                    let required = sim
                        .world
                        .stats
                        .doctrine_ability(ability.rgd_path)
                        .map_or(ability.cp, |s| s.cp_required);
                    crossed(required)
                })
            } else if let Some(commander) = player.commander {
                commander
                    .abilities()
                    .iter()
                    .any(|ability| crossed(ability.spec().0))
            } else {
                false
            };
            if unlocked {
                enqueue_announcer(director, AnnouncerCue::AbilityReady);
            }
        }
        director.last_cooling_count = cooling;
        director.last_command_points = player.command_points;
        director.cp_seeded = true;
    }
}

fn drain_announcer(
    commands: &mut Commands,
    director: &mut AudioDirector,
    bank: &AudioBank,
    faction: Faction,
) {
    if director.announcer_cd > 0.0 {
        return;
    }
    let Some(cue) = director.announcer_queue.pop_front() else {
        return;
    };
    if bank.speechless {
        // No install: the warning tone stands in for the officer, but not for good news.
        let handle = cue_is_warning(cue).then(|| director.pick(&bank.m31.alert_chime)).flatten();
        play_voice(commands, handle, MIX_ALERT_CHIME_GAIN);
    } else {
        let handle = director.pick(announcer_pool(bank, faction, cue));
        play_voice(commands, handle, MIX_ANNOUNCER_GAIN);
    }
    director.announcer_cd = ANNOUNCER_COOLDOWN;
}

/// Whether something went off beside a squad or a building of the local player's side.
fn explosion_near_us(sim: &SimResource, x: f32, z: f32) -> bool {
    let our_team = local_team(&sim.world, sim.local_player_id);
    let near_unit = sim.world.squads.values().any(|squad| {
        squad.team == our_team && (squad.x - x).powi(2) + (squad.z - z).powi(2) <= 36.0 * 36.0
    });
    if near_unit {
        return true;
    }
    sim.world.buildings.iter().any(|building| {
        building.team == our_team && (building.x - x).powi(2) + (building.z - z).powi(2) <= 30.0 * 30.0
    })
}

/// What a match alone is heard by: engine loops, the ambience bed and every sound with a
/// place on the map. The music and the interface's clicks are not among them.
type BattlefieldSound =
    Or<(With<M38EngineLoop>, With<AmbienceBedLoop>, With<SpatialEmitter>, With<TimedSfx>)>;

/// A menu is open over the match: cut its sounds, and learn its world so that coming back
/// does not play what happened meanwhile.
fn leave_battlefield_sound(
    commands: &mut Commands,
    director: &mut AudioDirector,
    sim: &SimResource,
    sounds: &Query<Entity, BattlefieldSound>,
) {
    for sound in sounds {
        if let Ok(mut entity) = commands.get_entity(sound) {
            entity.despawn();
        }
    }
    director.m38.engine_squad = None;
    director.m38.engine_pending = None;
    director.scape.bed_pending = None;
    director.announcer_queue.clear();
    director.combat_intensity = 0.0;
    note_world_without_playing(director, sim);
}

/// Whether the music rests: everything is muted, it was switched off, or Options leave a match
/// without it. The menus keep theirs then.
fn music_is_off(director: &AudioDirector, in_menu: bool, options: Option<&crate::GameOptions>) -> bool {
    let wanted_here = in_menu || options.is_none_or(|o| o.in_match_music);
    director.muted || !director.music_enabled || !wanted_here
}

/// The shortest time between two button clicks.
const CLICK_GAP_SECS: f32 = 0.06;

#[allow(clippy::too_many_arguments)]
pub fn update_game_audio(
    mut commands: Commands,
    time: Res<Time>,
    keys: Res<ButtonInput<KeyCode>>,
    sim: Res<SimResource>,
    bank: Res<AudioBank>,
    mut director: ResMut<AudioDirector>,
    mut sfx_events: MessageReader<GameSfx>,
    chat: Option<Res<crate::chat_ping::ChatState>>,
    lobby: Option<Res<crate::lobby::LobbyState>>,
    cam_q: Query<&RtsCamera>,
    mut ambient_q: Query<&mut AudioSink, With<AmbientMusicTrack>>,
    mut combat_q: Query<&mut AudioSink, (With<CombatMusicTrack>, Without<AmbientMusicTrack>)>,
    mut engine_q: TankLoopQuery,
    mut timed_q: Query<(Entity, &mut TimedSfx)>,
    (global_volume, options, ctrl, keybinds): (
        Res<GlobalVolume>,
        Option<Res<crate::GameOptions>>,
        Option<Res<crate::input::PlayerControlState>>,
        Option<Res<crate::keybinds::KeybindConfig>>,
    ),
    // Bevy caps a system at 16 parameters: the per-vehicle engine loops, the M38b
    // ambience bed, the M47 spatial listener and the battlefield's sounds share one tuple.
    (mut m38_engine_q, mut bed_q, listener_q, battlefield_q): (
        EngineLoopQuery,
        AmbienceBedQuery,
        Query<(), With<GameAudioListener>>,
        Query<Entity, BattlefieldSound>,
    ),
) {
    ensure_listener(&mut commands, !listener_q.is_empty());
    let dt = time.delta_secs();
    let bus = |bus| global_volume.volume.to_linear() * options.as_ref().map_or(1.0, |o| o.bus_volume(bus));
    let (music, sfx) = (bus(AudioBus::Music), bus(AudioBus::Sfx));
    director.click_cd = (director.click_cd - dt).max(0.0);
    director.voice_cd = (director.voice_cd - dt).max(0.0);
    director.rifle_cd = (director.rifle_cd - dt).max(0.0);
    director.sniper_cd = (director.sniper_cd - dt).max(0.0);
    director.hmg_cd = (director.hmg_cd - dt).max(0.0);
    director.suppress_cd = (director.suppress_cd - dt).max(0.0);
    director.hmg_impact_cd = (director.hmg_impact_cd - dt).max(0.0);
    director.hmg_burst_left.retain(|_, left| {
        *left -= dt;
        *left > 0.0
    });
    director.cannon_cd = (director.cannon_cd - dt).max(0.0);
    director.rocket_cd = (director.rocket_cd - dt).max(0.0);
    director.molotov_cd = (director.molotov_cd - dt).max(0.0);
    director.glass_cd = (director.glass_cd - dt).max(0.0);
    director.clock += dt;
    director.m38.tick(dt);
    director.engine_phase = (director.engine_phase + dt) % 600.0;
    director.at_gun_left.retain(|_, left| {
        *left -= dt;
        *left > 0.0
    });
    director.explosion_cd = (director.explosion_cd - dt).max(0.0);
    director.announcer_cd = (director.announcer_cd - dt).max(0.0);
    director.chatter_cd = (director.chatter_cd - dt).max(0.0);
    director.ptrs_cd = (director.ptrs_cd - dt).max(0.0);
    director.fire_cd = (director.fire_cd - dt).max(0.0);
    director.flyby_cd = (director.flyby_cd - dt).max(0.0);
    director.combat_intensity = (director.combat_intensity - dt / 10.0).max(0.0);
    if director.hears_another_match(&sim.world) {
        director.start_match_over();
        leave_battlefield_sound(&mut commands, &mut director, &sim, &battlefield_q);
    }
    let in_menu = lobby.as_deref().is_some_and(|l| l.hides_the_battlefield());
    if in_menu {
        leave_battlefield_sound(&mut commands, &mut director, &sim, &battlefield_q);
    } else {
        expire_timed_sfx(&mut commands, &mut timed_q, dt);
    }

    // Hotkeys: [Ctrl+M] mute all audio, in the menus too, or a match left muted could not be
    // heard again from there; [N] toggle background music. Both stems pause together.
    let typing = chat.as_deref().is_some_and(|c| c.typing);
    if !typing && crate::mute_badge::mute_chord(&keys) {
        director.muted = !director.muted;
    }
    let taken = keybinds.is_some_and(|keybinds| keybinds.modal_open || keybinds.key_is_taken(KeyCode::KeyN));
    if !typing && !in_menu && !taken && keys.just_pressed(KeyCode::KeyN) {
        director.music_enabled = !director.music_enabled;
    }
    let paused = music_is_off(&director, in_menu, options.as_deref());
    for sink in ambient_q.iter().chain(&combat_q) {
        set_music_transport(paused, sink);
    }

    let music_gate = if paused { 0.0 } else { 1.0 };
    let blend = director.combat_intensity.clamp(0.0, 1.0);
    let ambient_vol = music_gate * MIX_MUSIC_AMBIENT_GAIN * (1.0 - blend * 0.78);
    let combat_vol = music_gate * MIX_MUSIC_COMBAT_GAIN * blend;
    for mut sink in &mut ambient_q {
        sink.set_volume(Volume::Linear(looping_volume(ambient_vol, music)));
    }
    for mut sink in &mut combat_q {
        sink.set_volume(Volume::Linear(looping_volume(combat_vol, music)));
    }

    if director.muted {
        silence_tank_engines(&mut director, &mut engine_q);
        silence_m38_engines(&mut m38_engine_q);
        silence_ambience_bed(&mut bed_q);
        note_world_without_playing(&mut director, &sim);
        sfx_events.clear();
        take_order_note();
        return;
    }

    let ear = cam_q
        .single()
        .map(CameraEar::from_camera)
        .unwrap_or_else(|_| CameraEar::at(Vec3::ZERO));
    // Speech stays silent when the local player is missing, instead of speaking Soviet.
    let speech_faction = local_faction_known(&sim);
    if in_menu {
        silence_tank_engines(&mut director, &mut engine_q);
    } else if bank.m38.has_engines() {
        // M38: each vehicle's own retail engine, idle or moving, replaces the one
        // shared T-34 drive loop.
        silence_tank_engines(&mut director, &mut engine_q);
        update_m38_engines(
            &mut commands,
            &mut director,
            &bank,
            &sim,
            ear,
            dt,
            sfx,
            &mut m38_engine_q,
        );
    } else {
        update_tank_engines(&mut director, &sim, ear, dt, sfx, &mut engine_q);
    }
    if !in_menu {
        update_engine_sputter(&mut commands, &mut director, &bank, &sim, ear, dt);
        update_ambience_bed(&mut commands, &mut director, &bank, &sim, dt, sfx, &mut bed_q);
    }

    // 1. Handle direct UI & unit speech events
    // M86: what was ordered, for the reply. An order whose event below does not speak for it
    // (command card, minimap) is answered after the loop.
    let mut order = if speech_faction.is_some() { take_order_note() } else { None };
    for ev in sfx_events.read() {
        match ev {
            // One press asked for twice (`crate::ui_clicks` and the button itself) clicks once.
            GameSfx::UiClick if director.click_cd > 0.0 => {}
            GameSfx::UiClick => {
                director.click_cd = CLICK_GAP_SECS;
                let h = director.pick(&bank.ui_click);
                play_one_shot(&mut commands, h, 0.36);
            }
            GameSfx::EventCue => {
                let h = director.pick(&bank.ui_event);
                play_one_shot(&mut commands, h, 0.45);
            }
            GameSfx::ResearchStarted => {
                let h = director.pick(&bank.ui_research).or_else(|| director.pick(&bank.ui_event));
                play_one_shot(&mut commands, h, RESEARCH_STARTED_GAIN);
            }
            GameSfx::MapPing => {
                let h = director.pick(&bank.ui_ping);
                play_one_shot(&mut commands, h, 0.70);
            }
            GameSfx::Lobby(chime) => {
                // An install without the clip still gets a sound: the generic event cue.
                let h = bank.ui_lobby.get(chime).cloned().or_else(|| director.pick(&bank.ui_event));
                play_one_shot(&mut commands, h, 0.60);
            }
            GameSfx::CountdownTick(left) => {
                let pip = bank.countdown_ticks[countdown_step(*left)].clone();
                play_one_shot(&mut commands, Some(pip), 0.85);
            }
            GameSfx::BattleCommences => {
                play_one_shot(&mut commands, Some(bank.opening_drum.clone()), 0.95);
            }
            GameSfx::TrainUnit(role) => {
                let h = if *role == SquadRole::LightTank {
                    bank.ui_train
                        .last()
                        .cloned()
                        .or_else(|| bank.ui_train.first().cloned())
                } else {
                    bank.ui_train.first().cloned()
                };
                play_one_shot(&mut commands, h, 0.42);
            }
            GameSfx::UnitSelect {
                role,
                name,
                is_mortar,
                retail_squad,
            } => {
                // M38: a long run of quick clicks on one squad earns its annoyed line.
                let clock = director.clock;
                let click_key = format!("{retail_squad}|{name}");
                if director.m38.clicks.click(&click_key, clock) {
                    let Some(faction) = speech_faction else {
                        continue;
                    };
                    let speaker =
                        speaker_for_squad(faction, *role, retail_squad, name, *is_mortar);
                    let pool = m38_voice_pool(&bank, speaker, VoiceLine::Annoyed);
                    if !pool.is_empty() {
                        let h = director.pick(pool);
                        play_voice(&mut commands, h, MIX_UNIT_SELECT_GAIN);
                        director.voice_cd = 1.65;
                        continue;
                    }
                }
                if director.voice_cd <= 0.0 {
                    let Some(faction) = speech_faction else {
                        continue;
                    };
                    let pool = m38_unit_voice_pool(
                        &bank,
                        faction,
                        *role,
                        retail_squad,
                        name,
                        *is_mortar,
                        false,
                    );
                    let h = director.pick(pool);
                    play_voice(&mut commands, h, MIX_UNIT_SELECT_GAIN);
                    director.voice_cd = 1.65;
                }
            }
            GameSfx::UnitOrder {
                role,
                name,
                is_mortar,
                retail_squad,
            } => {
                if director.voice_cd <= 0.0 {
                    let Some(faction) = speech_faction else {
                        continue;
                    };
                    let pool = match order.take_if(|o| o.voice != OrderVoice::Retreat) {
                        Some(note) => order_reply_pool(&bank, &sim.world, note),
                        None => m38_unit_voice_pool(
                            &bank,
                            faction,
                            *role,
                            retail_squad,
                            name,
                            *is_mortar,
                            true,
                        ),
                    };
                    let h = director.pick(pool);
                    play_voice(&mut commands, h, MIX_UNIT_ORDER_GAIN);
                    director.voice_cd = 1.75;
                }
            }
            GameSfx::UnitRetreat => {
                if director.voice_cd <= 0.3 {
                    let Some(faction) = speech_faction else {
                        continue;
                    };
                    // The squad told to run shouts it, not the army's line infantry.
                    let pool = match order.take_if(|o| o.voice == OrderVoice::Retreat) {
                        Some(note) => order_reply_pool(&bank, &sim.world, note),
                        None => shout_pool(&bank, faction, Shout::Retreat),
                    };
                    let h = director.pick(pool);
                    play_voice(&mut commands, h, MIX_UNIT_SHOUT_GAIN);
                    director.voice_cd = 1.5;
                }
            }
            GameSfx::UnitMolotov | GameSfx::UnitAtGrenade => {
                let Some(faction) = speech_faction else {
                    continue;
                };
                let shout = if matches!(ev, GameSfx::UnitMolotov) {
                    Shout::Molotov
                } else {
                    Shout::AtGrenade
                };
                let h = director.pick(shout_pool(&bank, faction, shout));
                play_voice(&mut commands, h, MIX_UNIT_SHOUT_GAIN);
                director.voice_cd = 1.5;
            }
            GameSfx::GlassBreak { x, z } => {
                play_glass_break(&mut commands, &mut director, &bank, ear, *x, *z);
            }
            GameSfx::SignalSmoke { x, z, flare, secs } => {
                play_signal_smoke(&mut commands, &mut director, &bank, ear, (*x, *z), *flare, *secs);
            }
            GameSfx::CommanderIl2 => {
                if speech_faction == Some(Faction::Soviet) {
                    let h = director.pick(&bank.voice_il2);
                    play_voice(&mut commands, h, MIX_UNIT_SHOUT_GAIN);
                }
                layer_il2_flyby(&mut commands, &mut director, &bank);
                director.voice_cd = 2.0;
            }
        }
    }
    if let Some(note) = order
        && director.voice_cd <= 0.0
    {
        let h = director.pick(order_reply_pool(&bank, &sim.world, note));
        if h.is_some() {
            play_voice(&mut commands, h, MIX_UNIT_ORDER_GAIN);
            director.voice_cd = 1.75;
        }
    }

    // A menu is heard by its own clicks alone.
    if in_menu {
        return;
    }

    // 2. React to newly fired weapon shots (once per sim tick, distance-attenuated!)
    if sim.world.tick != director.last_sim_tick {
        director.last_sim_tick = sim.world.tick;
        observe_under_fire(&mut commands, &mut director, &bank, &sim, ear, ctrl.as_deref().map(|c| &c.selected));
        observe_voice_triggers(&mut commands, &mut director, &bank, &sim, ear);
        observe_m38_foley(&mut commands, &mut director, &bank, &sim, ear);
        // M38b: planes, smoke, flares, collapses, vehicle deaths, crushing, ice, doors.
        let clock = director.clock;
        let cues = observe_soundscape(&mut director.scape, &sim.world, clock);
        for cue in cues {
            play_scape_cue(&mut commands, &mut director, &bank, ear, cue);
        }
        play_shell_landings(&mut commands, &mut director, &bank, &sim.world, ear);
        let mut played_this_tick = 0usize;
        let mut hmg_starts = 0usize;
        // The player's own side stirs the music from anywhere on the map, the enemy only near.
        let our_team = local_team(&sim.world, sim.local_player_id);
        // Cannons, AT guns and rocket launches first: a rifle volley earlier in
        // `last_shots` used to spend the 3-per-tick budget and silence the AT gun.
        let ordered = sim
            .world
            .last_shots
            .iter()
            .enumerate()
            .filter(|(_, s)| s.is_cannon)
            .chain(
                sim.world
                    .last_shots
                    .iter()
                    .enumerate()
                    .filter(|(_, s)| !s.is_cannon),
            );
        for (shot_idx, shot) in ordered {
            let is_crew_sidearm = sim
                .world
                .last_crew_shots
                .iter()
                .any(|c| c.shot_index == shot_idx);
            let dist_sq_fn = |a: (f32, f32), b: (f32, f32)| {
                (a.0 - b.0) * (a.0 - b.0) + (a.1 - b.1) * (a.1 - b.1)
            };
            // BUG-172 / M62: an emplacement or base defense fires its own weapon, never
            // the squad standing next to it.
            let emplaced = emplacement_weapon(&sim.world, shot);
            let shooter = if emplaced.is_some() {
                None
            } else {
                shot_shooter(&sim.world, shot)
            };
            let (role_opt, shooter_name, owner, shooter_id) = match (emplaced, shooter) {
                (Some(e), _) => (Some(e.weapon.role()), "", Some(e.owner), Some(e.key)),
                (None, Some(squad)) if is_crew_sidearm => (
                    Some(SquadRole::LineInfantry),
                    "",
                    Some(squad.owner),
                    Some(squad.id),
                ),
                (None, Some(squad)) => (
                    Some(squad.role),
                    squad.display_name.as_str(),
                    Some(squad.owner),
                    Some(squad.id),
                ),
                (None, None) => (None, "", None, None),
            };
            let mount = shooter.filter(|sq| sq.role.is_vehicle()).and(shot.hardpoint);
            // M85: a barrage's rounds are each heard as they leave, not all at the order.
            if ordnance::is_barrage_order(&sim.world, &director.seen_grenade_ids, shot, shooter_id) {
                continue;
            }
            let faction = faction_for_shot(&sim, shot.team, owner);
            let from_bunker = role_opt.is_none()
                && sim.world.buildings.iter().any(|b| {
                    b.kind == BuildingKind::BaseBunker && dist_sq_fn((b.x, b.z), shot.from) < 16.0
                });
            // M38: the weapon that fired picks its own retail report. AT guns and rocket
            // launchers keep their M21 reports; an unknown stem or an empty bank falls
            // through to the role routing below.
            let shooter_retail = shooter.map_or("", |s| s.retail_squad.as_str());
            let m38_route = match emplaced.map(|e| e.weapon) {
                Some(EmplacementWeapon::Route(r)) => Some(r),
                Some(_) => None,
                // BUG-248b: the sim files the Sexton and the Priest under rocket
                // artillery, which fired a Katyusha whoosh for a 25-pounder. A gun in
                // that role plays its own howitzer report; only real launchers whoosh.
                None if role_opt == Some(SquadRole::RocketArtillery) => tube_artillery_shot_route(
                    shot_weapon_route(shot, shooter, faction, is_crew_sidearm),
                    shooter_name,
                    shooter_retail,
                ),
                None => (role_opt != Some(SquadRole::AtGun))
                    .then(|| shot_weapon_route(shot, shooter, faction, is_crew_sidearm))
                    .flatten(),
            };
            // M47: the weapon's class sets how far its report carries, and where the
            // shooter sits left or right of the camera sets the ear. A squad howitzer's
            // report carries like the artillery it is.
            let range = match m38_route {
                Some(r) if is_howitzer_sound(r.sound) => SoundRange::Far,
                Some(r) if r.sound == WeaponSound::Stg44 => SoundRange::AssaultRifle,
                _ => shot_range(shot.is_cannon, role_opt, m38_route.map(|r| r.family)),
            };
            let Spot { gain: atten, pan } = ear.locate(range, shot.from.0, shot.from.1);
            let near_camera = atten >= 0.2;
            if shot.team == our_team || near_camera {
                let base = if shot.is_cannon { 0.26 } else { 0.13 };
                let scale = if near_camera { 1.0 } else { 0.62 };
                bump_combat(&mut director, base * scale);
            }
            // A burst of flame is a roar for as long as it burns, also for a camera that comes
            // to it later.
            if let Some(route) = m38_route.filter(|r| r.family == WeaponFamily::Flame) {
                let key = burst_gate_key(shooter_id, mount, shot.from.0, shot.from.1);
                flame_roar::hear_flame(&mut director.flames, &sim.world, shot, shot_idx, shooter_id, key, route.sound);
                continue;
            }
            // BUG-172: an AT gun past the report's reach still booms through its retail
            // distant layer.
            let shot_dist = ear.distance(shot.from.0, shot.from.1);
            let at_gun_far = shot.is_cannon
                && role_opt == Some(SquadRole::AtGun)
                && at_gun_distant_gain(shot_dist) > INAUDIBLE_GAIN;
            if atten <= INAUDIBLE_GAIN && !at_gun_far {
                continue;
            }
            let mut m38_handled = false;
            if let Some(route) = m38_route {
                let burst = route.family.is_burst();
                let over_budget = if burst {
                    hmg_starts >= 6
                } else if route.family.is_cannon() {
                    played_this_tick >= 4
                } else {
                    played_this_tick >= 3
                };
                if over_budget {
                    m38_handled = !m38_weapon_pool(&bank, route.sound).is_empty();
                } else {
                    let key = burst_gate_key(shooter_id, mount, shot.from.0, shot.from.1);
                    if let Some(played) = play_m38_shot(
                        &mut commands,
                        &mut director,
                        &bank,
                        shot,
                        route,
                        key,
                        Spot { gain: atten, pan },
                    ) {
                        m38_handled = true;
                        if played {
                            if burst {
                                hmg_starts += 1;
                            }
                            played_this_tick += 1;
                            if shot.team == our_team || near_camera {
                                let punch = if route.family.is_cannon() { 0.16 } else { 0.10 };
                                bump_combat(&mut director, punch);
                            }
                        }
                    }
                }
            }
            // Retail marks every vehicle shot `is_cannon`, so an M3A1 .50 was a
            // tank gun (or silence). Scout cars and halftracks fire the .50 cal loop.
            if m38_handled {
                // Played (or gated) through its own retail weapon bank.
            } else if matches!(
                role_opt,
                Some(SquadRole::ScoutVehicle | SquadRole::Halftrack)
            ) {
                if hmg_starts < 4 {
                    let key = burst_gate_key(shooter_id, mount, shot.from.0, shot.from.1);
                    if start_hmg_burst(
                        &mut commands,
                        &mut director,
                        or_pool(&bank.hmg_50cal, &bank.hmg_maxim),
                        &[],
                        &bank.mg_impact,
                        key,
                        atten,
                        pan,
                        HMG_BURST_GATE,
                        SCOUT_MG_GAIN,
                        true,
                    ) {
                        hmg_starts += 1;
                        played_this_tick += 1;
                        if shot.team == our_team || near_camera {
                            bump_combat(&mut director, 0.18);
                        }
                    }
                }
            } else if shot.is_cannon && role_opt == Some(SquadRole::AtGun) {
                // Towed AT guns and AT emplacements: their own retail report on every
                // shot, gated per gun only.
                let kind = match emplaced.map(|e| e.weapon) {
                    Some(EmplacementWeapon::Gun(k)) => k,
                    _ => at_gun_kind(faction, shooter_name),
                };
                let key = burst_gate_key(shooter_id, mount, shot.from.0, shot.from.1);
                if play_at_gun_report(
                    &mut commands,
                    &mut director,
                    &bank,
                    faction,
                    kind,
                    key,
                    Spot { gain: atten, pan },
                    shot_dist,
                ) {
                    played_this_tick += 1;
                    if shot.team == our_team || near_camera {
                        bump_combat(&mut director, 0.16);
                    }
                }
            } else if shot.is_cannon
                && role_opt == Some(SquadRole::RocketArtillery)
                && tube_artillery_shot_route(None, shooter_name, shooter_retail).is_none()
            {
                // A Katyusha / Panzerwerfer / Calliope launch is a rocket whoosh, never a
                // tank cannon and never a mortar tube.
                if director.rocket_cd <= 0.0 {
                    // M38b: the Walking Stuka, Nebelwerfer and Land Mattress fire their
                    // own retail launches; Katyusha, Panzerwerfer and Calliope keep M21's.
                    let named = rocket_launch_scape(shooter_name, shooter_retail)
                        .map(|s| (bank.m38.pool(M38Key::Scape(s)), rocket_launch_gain(s)))
                        .filter(|(p, _)| !p.is_empty());
                    let (pool, gain) = match named {
                        Some(named) => named,
                        None => (rocket_launch_pool(&bank, faction), 0.95),
                    };
                    let h = director.pick(pool);
                    play_at(&mut commands, h, (atten.max(0.16) * gain).min(1.0), pan);
                    director.rocket_cd = 0.07;
                    played_this_tick += 1;
                }
            } else if shot.is_cannon {
                if played_this_tick < 3 && director.cannon_cd <= 0.0 {
                    let pool = cannon_pool(&bank, faction);
                    let h = director.pick(pool);
                    play_at(&mut commands, h, atten * MIX_TANK_CANNON_GAIN, pan);
                    director.cannon_cd = 0.22;
                    played_this_tick += 1;
                }
                // Tank coaxial / pintle MG while the main gun is shooting infantry, for a shot
                // that names nobody: a tank's own machine guns are shots of their own.
                if shot.shooter_id.is_none() && role_opt == Some(SquadRole::LightTank) && hmg_starts < 3 {
                    let soft = sim.world.squads.values().any(|s| {
                        s.team != shot.team
                            && s.role != SquadRole::LightTank
                            && dist_sq_fn((s.x, s.z), shot.to) < 25.0
                    });
                    if soft {
                        let key = burst_gate_key(shooter_id, mount, shot.from.0, shot.from.1);
                        // The coaxial MG is a small arm: it carries the Near range.
                        let coax = ear.gain(SoundRange::Near, shot.from.0, shot.from.1);
                        if start_hmg_burst(
                            &mut commands,
                            &mut director,
                            coaxial_pool(&bank, faction),
                            &[],
                            &bank.mg_impact,
                            key,
                            coax,
                            pan,
                            HMG_BURST_GATE,
                            MIX_COAX_GAIN,
                            false,
                        ) {
                            hmg_starts += 1;
                            if shot.team == our_team || near_camera {
                                bump_combat(&mut director, 0.08);
                            }
                        }
                    }
                }
            } else if played_this_tick < 3
                || from_bunker
                || role_opt == Some(SquadRole::MachineGun)
                || role_opt == Some(SquadRole::LightTank)
                || role_opt == Some(SquadRole::Sniper)
            {
                let vs_vehicle = sim.world.squads.values().any(|s| {
                    s.team != shot.team
                        && s.role == SquadRole::LightTank
                        && dist_sq_fn((s.x, s.z), shot.to) < 16.0
                });
                let want_ptrs = faction == Faction::Soviet
                    && !bank.ptrs.is_empty()
                    && (vs_vehicle || director.ptrs_cd <= 0.0);
                let mut arm = small_arm_play(&bank, faction, role_opt, shooter_name, want_ptrs);
                if from_bunker {
                    arm = ArmPlay {
                        pool: hmg_pool(&bank, faction),
                        clock: ArmClock::Hmg,
                        set_cd: HMG_BURST_GATE,
                        volume: HMG_BURST_GAIN,
                    };
                }
                match arm.clock {
                    ArmClock::Hmg => {
                        let team_weapon = from_bunker || role_opt == Some(SquadRole::MachineGun);
                        // A team weapon's own retail fire bank (Maxim, DShK, MG42, MG34,
                        // M2HB, M1919, Vickers), loudness-matched, with its mech layer.
                        let voice = if team_weapon {
                            team_hmg_voice(&bank, faction, team_hmg_kind(faction, shooter_name))
                        } else {
                            HmgVoice {
                                body: arm.pool,
                                mech: &[],
                                trim: 1.0,
                            }
                        };
                        // Team weapons get their own budget, so tank coaxials and scout
                        // cars starting in the same tick never silence an HMG team.
                        let cap = if team_weapon { 6 } else { 3 };
                        if hmg_starts < cap {
                            let key = burst_gate_key(shooter_id, mount, shot.from.0, shot.from.1);
                            if start_hmg_burst(
                                &mut commands,
                                &mut director,
                                voice.body,
                                voice.mech,
                                &bank.mg_impact,
                                key,
                                atten,
                                pan,
                                arm.set_cd,
                                // BUG-231: a crew-served HMG sits over the small arms.
                                if team_weapon {
                                    MIX_TEAM_HMG_GAIN * voice.trim
                                } else {
                                    arm.volume
                                },
                                team_weapon,
                            ) {
                                hmg_starts += 1;
                                played_this_tick += 1;
                                if shot.team == our_team || near_camera {
                                    bump_combat(&mut director, 0.14);
                                }
                            }
                        }
                    }
                    ArmClock::Sniper => {
                        if director.sniper_cd <= 0.0 {
                            let h = director.pick(arm.pool);
                            play_at(&mut commands, h, atten * arm.volume, pan);
                            director.sniper_cd = arm.set_cd;
                            played_this_tick += 1;
                            if shot.team == our_team || near_camera {
                                bump_combat(&mut director, 0.16);
                            }
                        }
                    }
                    ArmClock::Rifle | ArmClock::Ptrs => {
                        if played_this_tick >= 3 {
                            continue;
                        }
                        let ready = director.rifle_cd <= 0.0;
                        if ready {
                            let h = director.pick(arm.pool);
                            play_at(&mut commands, h, atten * arm.volume, pan);
                            if matches!(arm.clock, ArmClock::Ptrs) {
                                director.ptrs_cd = 7.0;
                            }
                            director.rifle_cd = arm.set_cd;
                            played_this_tick += 1;
                        }
                    }
                }
            }
            if near_camera
                && director.chatter_cd <= 0.0
                && played_this_tick > 0
                && chatter_is_local_fight(&sim.world, sim.local_player_id, owner, shot.to)
            {
                let Some(faction) = speech_faction else {
                    continue;
                };
                let h = director.pick(combat_chatter_pool(&bank, faction));
                play_voice(&mut commands, h, (atten * 0.42).min(0.48));
                director.chatter_cd = CHATTER_COOLDOWN;
            }
        }
    }

    // 3. Newly launched mortar shells / grenades
    track_m38_grenades(&mut director, &sim);
    ordnance::voice_launches(&mut commands, &mut director, &bank, &sim, ear);
    // M27: each round is heard coming down before it lands, and its whistle cuts as it
    // bursts. M85: a bomb, a railway shell and a dive each have their own.
    ordnance::voice_incoming(&mut commands, &mut director, &bank, &sim, ear);
    ordnance::voice_aircraft(&mut commands, &mut director, &bank, &sim, ear);
    let live = &director.seen_grenade_ids;
    let keep: HashSet<u32> = director
        .whistled_grenade_ids
        .iter()
        .copied()
        .filter(|id| live.contains(id))
        .collect();
    director.whistled_grenade_ids = keep;
    // A Molotov (`GrenadePayload::is_explosive` false) never booms: it smashes and catches.
    let landed = crate::landed_flame_bottles(&mut director.flame_bottles, &sim.world.grenades);
    if let Some(&(x, z)) = landed.first()
        && director.molotov_cd <= 0.0
    {
        let at = ear.locate(SoundRange::Medium, x, z);
        let g = director.pick(&bank.m21.molotov_glass);
        play_at(&mut commands, g, at.gain * 0.78, at.pan);
        let b = director.pick(&bank.m21.molotov_burst);
        play_at(&mut commands, b, at.gain * 0.6, at.pan);
        director.molotov_cd = 0.15;
    }
    ordnance::voice_field_guns(&mut commands, &mut director, &bank, &sim, ear);

    // 4. Explosions (grenades, mortar impacts, tank blasts, building destruction!)
    // BUG-248a: a mine plays its own retail blast (`mine_at.bsc` / `mine_ap.bsc`) where
    // its ticker says it went off, each one, whatever else burst this frame. The old
    // path voiced only the frame's last explosion, with mine clips no retail mine plays.
    let mines = fresh_mine_blasts(&sim.world, director.last_ticker_id);
    let mut voiced_mines: Vec<(f32, f32)> = Vec::new();
    for &(blast, x, z) in mines.iter().take(3) {
        if play_mine_blast(&mut commands, &mut director, &bank, ear, blast, x, z) {
            voiced_mines.push((x, z));
            bump_combat(&mut director, 0.24);
        }
    }
    if !voiced_mines.is_empty() {
        director.explosion_cd = director.explosion_cd.max(0.12);
    }
    ordnance::voice_blasts(&mut commands, &mut director, &bank, &sim, ear, mines.len(), &voiced_mines);

    // 4b. Demolition charges: a new heavy-cover crater is the biggest blast in the game.
    for c in sim.world.craters.iter().filter(|c| c.heavy_cover) {
        if !director.heard_demo_craters.insert(c.id) {
            continue;
        }
        // A demolition charge brings buildings down: it carries the Far range.
        let Spot { gain: atten, pan } = ear.locate(SoundRange::Far, c.x, c.z);
        let gain = demo_blast_gain(atten);
        if gain <= INAUDIBLE_GAIN {
            continue;
        }
        bump_combat(&mut director, 0.55);
        let first = director.pick(&bank.explosion_artillery);
        play_at(&mut commands, first, gain, pan);
        let second = director.pick(&bank.explosion_artillery);
        play_at(&mut commands, second, gain * 0.9, pan);
        let crack = director.pick(&bank.explosion_grenade);
        play_at(&mut commands, crack, gain * 0.8, pan);
        // M38b: retail `demolition_charge.bsc` lays an extra-large impact crack under
        // the blast; the masonry it brings down rains after it.
        let xl = director.pick(bank.m38.pool(M38Key::Scape(Scape::DemoCrack)));
        play_at(&mut commands, xl, gain.min(1.0) * MIX_DEMO_CRACK_GAIN, pan);
        let debris = director.pick(bank.m38.pool(M38Key::Scape(Scape::DemoDebris)));
        play_at(&mut commands, debris, atten * MIX_DESTRUCTION_GAIN, pan);
        director.explosion_cd = director.explosion_cd.max(0.35);
    }

    // Molotovs and incendiary shells leave a fire zone. Crackle once as each one ignites.
    let active_fire_ids: HashSet<u32> = sim.world.fire_zones.iter().map(|z| z.id).collect();
    let mut fresh_fire = false;
    let mut best_fire = Spot::default();
    for zone in &sim.world.fire_zones {
        if director.seen_fire_ids.contains(&zone.id) {
            continue;
        }
        fresh_fire = true;
        let at = ear.locate(SoundRange::Near, zone.x, zone.z);
        if at.gain >= 0.15 || zone.owner_team == local_team(&sim.world, sim.local_player_id) {
            bump_combat(&mut director, 0.10);
        }
        if at.gain > best_fire.gain {
            best_fire = at;
        }
    }
    if fresh_fire && director.fire_cd <= 0.0 && best_fire.gain > INAUDIBLE_GAIN {
        let crackle = director.pick(&bank.fire_loop);
        play_timed(
            &mut commands,
            crackle,
            best_fire.gain * 0.40,
            4.8,
            best_fire.pan,
        );
        director.fire_cd = 1.15;
    }
    director.seen_fire_ids = active_fire_ids;

    // 5. Battlefield Tickers (Veterancy, IL-2 Attack Run, Deflected, Call-ins!)
    for t in &sim.world.tickers {
        if t.id > director.last_ticker_id {
            director.last_ticker_id = t.id;
            if t.text.contains("IL-2") {
                if speech_faction == Some(Faction::Soviet) {
                    let h = director.pick(&bank.voice_il2);
                    play_voice(&mut commands, h, MIX_UNIT_SHOUT_GAIN);
                }
                // M85: a strike's plane is heard when it gets there, not at the call.
                if !ordnance::flies_in_later(&sim.world, (t.x, t.z)) {
                    layer_il2_flyby(&mut commands, &mut director, &bank);
                }
            } else if t.text.contains("VETERANCY")
                || t.text.contains("DEPLOYED")
                || t.text.contains("ARRIVED")
                || t.text.contains("SUPPLY DROP")
            {
                let h = director.pick(&bank.ui_event);
                play_one_shot(&mut commands, h, 0.50);
                // M38b: a supply drop arrives under a transport plane.
                let clock = director.clock;
                if t.text.contains("SUPPLY DROP") && director.scape.gate(ScapeGate::Flyby, clock)
                {
                    let cue = ScapeCue::Flyby {
                        kind: PlaneKind::Transport,
                        x: t.x,
                        z: t.z,
                    };
                    play_scape_cue(&mut commands, &mut director, &bank, ear, cue);
                }
            }
        }
    }

    // 6. Territory capture chime, and the local faction's announcer when the local team loses a point or sector.
    if director.last_point_owners.len() != sim.world.points.len() {
        director.last_point_owners = sim.world.points.iter().map(|p| p.owner_team).collect();
    } else {
        let mut captured = false;
        let team = local_team(&sim.world, sim.local_player_id);
        for (i, pt) in sim.world.points.iter().enumerate() {
            let prev = director.last_point_owners[i];
            if prev == pt.owner_team {
                continue;
            }
            director.last_point_owners[i] = pt.owner_team;
            if pt.owner_team == Some(team) {
                captured = true;
            } else if prev == Some(team) {
                let sector = pt.sector_id;
                let sector_held = sim
                    .world
                    .points
                    .iter()
                    .any(|p| p.sector_id == sector && p.owner_team == Some(team));
                if sector_held {
                    enqueue_announcer(&mut director, AnnouncerCue::PointLost);
                } else {
                    enqueue_announcer(&mut director, AnnouncerCue::SectorLost);
                }
            }
        }
        if captured {
            let h = director.pick(&bank.ui_event);
            play_voice(&mut commands, h, 0.42);
        }
    }

    update_suppression_voices(&mut commands, &mut director, &bank, &sim, ear);
    if let Some(faction) = speech_faction {
        observe_match_announcer(&mut director, &sim, faction);
        drain_announcer(&mut commands, &mut director, &bank, faction);
    }
}

/// Whose pin line may play. Only the local player's own squads, and only when that
/// player's army is known. Team 0 used to win the score and, with a missing owner,
/// `faction_for_shot` invented Soviet, so a British player heard "Comrade, we need
/// to get out of here!" (BUG-114).
fn suppression_speaker(world: &SimWorld, local: u8, squad: &Squad) -> Option<(Faction, Speaker)> {
    if squad.owner != local {
        return None;
    }
    let faction = owner_faction(world, squad.owner)?;
    let speaker = speaker_for_squad(
        faction,
        squad.role,
        voice_stem(squad),
        &squad.display_name,
        false,
    );
    Some((faction, speaker))
}

fn update_suppression_voices(
    commands: &mut Commands,
    director: &mut AudioDirector,
    bank: &AudioBank,
    sim: &SimResource,
    ear: CameraEar,
) {
    let mut live = HashSet::new();
    let mut best: Option<(f32, u32, bool, Faction, Speaker)> = None;
    for squad in sim.world.squads.values() {
        live.insert(squad.id);
        let now = squad.suppression_status;
        let prev = director.suppress_state.insert(squad.id, now);
        let Some(prev) = prev else {
            continue;
        };
        let pinned = prev != SuppressionStatus::Pinned && now == SuppressionStatus::Pinned;
        let suppressed = prev == SuppressionStatus::Normal && now == SuppressionStatus::Suppressed;
        // #45: a squad running home is out of the player's hands.
        if squad.retreating || (!pinned && !suppressed) {
            continue;
        }
        let Some((faction, speaker)) = suppression_speaker(&sim.world, sim.local_player_id, squad)
        else {
            continue;
        };
        let calls = &director.m38.pin_calls;
        if !calls.allows(squad.id, pinned, director.clock)
            || calls.spoken_for((squad.x, squad.z), pinned, director.clock)
        {
            continue;
        }
        // A squad held down where the player is not looking is worth a call too, but only
        // once it is pinned.
        let unseen = pinned && ear.off_screen(squad.x, squad.z);
        let atten = ear.gain(SoundRange::Medium, squad.x, squad.z);
        if atten < 0.18 && !unseen {
            continue;
        }
        let mut score = if unseen { atten.max(voice_alerts::UNSEEN_PIN_SCORE) } else { atten };
        if pinned {
            score += 0.2;
        }
        let louder = best
            .as_ref()
            .map(|(prev_score, ..)| score > *prev_score)
            .unwrap_or(true);
        if louder {
            best = Some((score, squad.id, pinned, faction, speaker));
        }
    }
    director.suppress_state.retain(|id, _| live.contains(id));
    if director.suppress_cd > 0.0 {
        return;
    }
    let Some((_, squad, pinned, faction, speaker)) = best else {
        return;
    };
    // The squad's own pin line, then another speaker of the same army, then that
    // army's legacy pin pool. An empty pool stays silent.
    let own = m38_voice_pool(bank, speaker, VoiceLine::Pinned);
    let pool = if !own.is_empty() {
        own
    } else {
        pin_voice_pool(bank, faction)
    };
    let handle = director.pick(pool);
    play_voice(commands, handle, MIX_SUPPRESSION_VOICE_GAIN);
    director.suppress_cd = 3.4;
    let clock = director.clock;
    director.m38.pin_calls.spoke(squad, pinned, clock);
    if let Some(sq) = sim.world.squads.get(&squad) {
        director.m38.pin_calls.spoke_near((sq.x, sq.z), pinned, clock);
    }
}

/// M86: seconds before a squad calls out again that it is held down. A squad under a
/// machine gun wavers between moving and suppressed, and called out at every turn.
pub(crate) const PIN_CALL_SQUAD_GAP: f32 = 12.0;

/// When each squad last called out that it is held down, and whether it was pinned.
#[derive(Default)]
pub(crate) struct PinCalls {
    squads: HashMap<u32, (f32, bool)>,
    /// #90: where a squad said it is suppressed, and where one said it is pinned.
    suppressed_near: voice_alerts::AreaCalls,
    pinned_near: voice_alerts::AreaCalls,
}

impl PinCalls {
    /// Whether `squad` may call out now: once in [`PIN_CALL_SQUAD_GAP`], and once more at
    /// any time when it goes from suppressed to pinned.
    pub(crate) fn allows(&self, squad: u32, pinned: bool, clock: f32) -> bool {
        self.squads.get(&squad).is_none_or(|&(at, was_pinned)| {
            clock - at >= PIN_CALL_SQUAD_GAP || (pinned && !was_pinned)
        })
    }

    pub(crate) fn spoke(&mut self, squad: u32, pinned: bool, clock: f32) {
        self.squads.retain(|_, (at, _)| clock - *at < PIN_CALL_SQUAD_GAP);
        self.squads.insert(squad, (clock, pinned));
    }

    /// #90: whether a squad beside `place` has just said it for everybody. That one is
    /// suppressed is no answer for the squad that is pinned.
    pub(crate) fn spoken_for(&self, place: (f32, f32), pinned: bool, clock: f32) -> bool {
        self.pinned_near.spoken_for(place, clock) || (!pinned && self.suppressed_near.spoken_for(place, clock))
    }

    pub(crate) fn spoke_near(&mut self, place: (f32, f32), pinned: bool, clock: f32) {
        let calls = if pinned { &mut self.pinned_near } else { &mut self.suppressed_near };
        calls.spoke(place, clock);
    }
}

// ---------------------------------------------------------------------------
// M21: retail AT-gun reports, rocket-artillery launches and Molotov glass
// ---------------------------------------------------------------------------

/// Which retail anti-tank gun fired. Each has its own `.bsc` firing behaviour
/// (`data/sound/weapons/cannon/...`), checked against patch 4.0.24336.0: the gun's art
/// `.rgo` names its fire `.bsc` and its `_distance_cannon_*` layer, and each `.bsc`
/// lists the clips of its `PersistentRandomPlaylist`s ([`AtGunKind::retail_clips`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum AtGunKind {
    /// Soviet ZiS-3 76 mm divisional gun (`m1942_76mm_fire.bsc`, `_distance_cannon_medium`).
    Zis3,
    /// Soviet 53-K / M-42 45 mm AT gun (`m1942_45mm_fire.bsc`, `_distant_cannon_small`).
    Soviet45mm,
    /// Ostheer and OKW PaK 40 (`pak40_75mm_fire.bsc`, `_distance_cannon_medium`).
    Pak40,
    /// Ostheer PaK 43 88 mm, towed or emplaced (`pak43_88mm_fire.bsc`,
    /// `_distance_cannon_large`).
    Pak43,
    /// USF M1 57 mm (`aef_m1_57mm_at_gun_fire.bsc`, `_distant_cannon_small`).
    Usf57mm,
    /// British 6-pounder. Its blueprint uses the M1 57 mm art, so it fires the same
    /// clips (as `uk_6lb_at_gun_fire.bsc` does too).
    SixPounder,
    /// British 17-pounder emplacement (`uk_17lb_at_gun_fire.bsc`,
    /// `_distance_cannon_artillery`).
    SeventeenPounder,
    /// OKW Raketenwerfer 43 (`wg_raketenwerfer43_8_pt_8cm.bsc`: the Panzerschreck report).
    Raketenwerfer,
    /// M62: British Bofors 40 mm emplacement (`bofors.rgo` -> `uk_bofor_aa_gun_fire.bsc`:
    /// the Luchs 20 mm body under the `40mm_bofors_fire` crack, no distance layer).
    Bofors,
}

/// One AT gun's retail clips, as full `Sound.sga` paths.
#[derive(Clone, Copy, Debug)]
pub(crate) struct AtGunClips {
    /// The fire `.bsc`'s first playlist: the gun's body.
    pub body: &'static [&'static str],
    /// Its second playlist: the crack or boom retail plays with every shot.
    pub crack: &'static [&'static str],
    /// The `_distance_cannon_*` behaviour the gun's `.rgo` attaches: the boom that
    /// carries across the battlefield.
    pub distant: &'static [&'static str],
}

/// Full `Sound.sga` paths of retail weapon clips.
macro_rules! at_gun_wavs {
    ($($p:literal),* $(,)?) => {
        &[$(concat!("data/sound/wav/weapons/", $p, ".smf")),*]
    };
}

const ZIS3_76MM_BODY: &[&str] = at_gun_wavs![
    "cannon/soviet/sfx_m1942_76mm_fire_f1_01",
    "cannon/soviet/sfx_m1942_76mm_fire_f1_02",
    "cannon/soviet/sfx_m1942_76mm_fire_f1_03",
    "cannon/soviet/sfx_m1942_76mm_fire_f1_04",
];
const M1942_45MM_BODY: &[&str] = at_gun_wavs![
    "cannon/soviet/sfx_m1942_45mm_fire_f1_01",
    "cannon/soviet/sfx_m1942_45mm_fire_f1_02",
    "cannon/soviet/sfx_m1942_45mm_fire_f1_03",
    "cannon/soviet/sfx_m1942_45mm_fire_f1_04",
];
const PAK40_75MM_BODY: &[&str] = at_gun_wavs![
    "cannon/german/sfx_pak40_75mm_fire_f1_01",
    "cannon/german/sfx_pak40_75mm_fire_f1_02",
    "cannon/german/sfx_pak40_75mm_fire_f1_03",
    "cannon/german/sfx_pak40_75mm_fire_f1_04",
    "cannon/german/sfx_pak40_75mm_fire_f1_05",
];
const OSTWIND_37MM_CRACK: &[&str] = at_gun_wavs![
    "cannon/german/sfx_ostwind_37mm_fire_v4_01",
    "cannon/german/sfx_ostwind_37mm_fire_v4_02",
    "cannon/german/sfx_ostwind_37mm_fire_v4_03",
    "cannon/german/sfx_ostwind_37mm_fire_v4_04",
    "cannon/german/sfx_ostwind_37mm_fire_v4_05",
    "cannon/german/sfx_ostwind_37mm_fire_v4_06",
];
const SCOUT222_20MM_CRACK: &[&str] = at_gun_wavs![
    "cannon/german/sfx_scout222_20mm_fire_f1_01",
    "cannon/german/sfx_scout222_20mm_fire_f1_02",
    "cannon/german/sfx_scout222_20mm_fire_f1_03",
    "cannon/german/sfx_scout222_20mm_fire_f1_04",
    "cannon/german/sfx_scout222_20mm_fire_f1_05",
    "cannon/german/sfx_scout222_20mm_fire_f1_06",
];
/// `pak43_88mm_fire.bsc` plays only `_02` and `_03` of the 105 mm howitzer report.
const HOWITZER_105MM_BOOM: &[&str] = at_gun_wavs![
    "cannon/german/sfx_howitzer_105mm_fire_f1_02",
    "cannon/german/sfx_howitzer_105mm_fire_f1_03",
];
const M1_57MM_BODY: &[&str] = at_gun_wavs![
    "cannon/aef/sfx_aef_57mm_at_gun_fire_body_v5_01",
    "cannon/aef/sfx_aef_57mm_at_gun_fire_body_v5_02",
    "cannon/aef/sfx_aef_57mm_at_gun_fire_body_v5_03",
    "cannon/aef/sfx_aef_57mm_at_gun_fire_body_v5_04",
    "cannon/aef/sfx_aef_57mm_at_gun_fire_body_v5_05",
    "cannon/aef/sfx_aef_57mm_at_gun_fire_body_v5_06",
    "cannon/aef/sfx_aef_57mm_at_gun_fire_body_v5_07",
    "cannon/aef/sfx_aef_57mm_at_gun_fire_body_v5_08",
    "cannon/aef/sfx_aef_57mm_at_gun_fire_body_v5_09",
    "cannon/aef/sfx_aef_57mm_at_gun_fire_body_v5_10",
];
const M1_57MM_CRACK: &[&str] = at_gun_wavs![
    "cannon/aef/sfx_aef_57mm_at_gun_fire_crack_v4_01",
    "cannon/aef/sfx_aef_57mm_at_gun_fire_crack_v4_02",
    "cannon/aef/sfx_aef_57mm_at_gun_fire_crack_v4_03",
    "cannon/aef/sfx_aef_57mm_at_gun_fire_crack_v4_04",
    "cannon/aef/sfx_aef_57mm_at_gun_fire_crack_v4_05",
    "cannon/aef/sfx_aef_57mm_at_gun_fire_crack_v4_06",
    "cannon/aef/sfx_aef_57mm_at_gun_fire_crack_v4_07",
    "cannon/aef/sfx_aef_57mm_at_gun_fire_crack_v4_08",
    "cannon/aef/sfx_aef_57mm_at_gun_fire_crack_v4_09",
    "cannon/aef/sfx_aef_57mm_at_gun_fire_crack_v4_10",
];
/// `uk_17lb_at_gun_fire.bsc` skips `_05` and `_08` of the body.
const UK_17LB_BODY: &[&str] = at_gun_wavs![
    "cannon/aef/sfx_aef_75mm_sherman_fire_body_v2_01",
    "cannon/aef/sfx_aef_75mm_sherman_fire_body_v2_02",
    "cannon/aef/sfx_aef_75mm_sherman_fire_body_v2_03",
    "cannon/aef/sfx_aef_75mm_sherman_fire_body_v2_04",
    "cannon/aef/sfx_aef_75mm_sherman_fire_body_v2_06",
    "cannon/aef/sfx_aef_75mm_sherman_fire_body_v2_07",
    "cannon/aef/sfx_aef_75mm_sherman_fire_body_v2_09",
    "cannon/aef/sfx_aef_75mm_sherman_fire_body_v2_10",
];
const UK_17LB_CRACK: &[&str] = at_gun_wavs![
    "cannon/aef/sfx_aef_75mm_sherman_fire_crack_v3_01",
    "cannon/aef/sfx_aef_75mm_sherman_fire_crack_v3_02",
    "cannon/aef/sfx_aef_75mm_sherman_fire_crack_v3_03",
    "cannon/aef/sfx_aef_75mm_sherman_fire_crack_v3_04",
    "cannon/aef/sfx_aef_75mm_sherman_fire_crack_v3_05",
    "cannon/aef/sfx_aef_75mm_sherman_fire_crack_v3_06",
    "cannon/aef/sfx_aef_75mm_sherman_fire_crack_v3_07",
    "cannon/aef/sfx_aef_75mm_sherman_fire_crack_v3_08",
    "cannon/aef/sfx_aef_75mm_sherman_fire_crack_v3_09",
    "cannon/aef/sfx_aef_75mm_sherman_fire_crack_v3_10",
];
/// `uk_bofor_aa_gun_fire.bsc`, first playlist (`body`).
const LUCHS_20MM_BODY: &[&str] = at_gun_wavs![
    "cannon/west_german/sfx_wg_20mm_luchs_sdkfz_123_fire_body_v5_01",
    "cannon/west_german/sfx_wg_20mm_luchs_sdkfz_123_fire_body_v5_02",
    "cannon/west_german/sfx_wg_20mm_luchs_sdkfz_123_fire_body_v5_03",
    "cannon/west_german/sfx_wg_20mm_luchs_sdkfz_123_fire_body_v5_04",
    "cannon/west_german/sfx_wg_20mm_luchs_sdkfz_123_fire_body_v5_05",
    "cannon/west_german/sfx_wg_20mm_luchs_sdkfz_123_fire_body_v5_06",
];
/// `uk_bofor_aa_gun_fire.bsc`, second playlist (`crack`): the 40 mm report itself.
const BOFORS_40MM_CRACK: &[&str] = at_gun_wavs![
    "cannon/british/40mm_bofors_fire_01",
    "cannon/british/40mm_bofors_fire_02",
    "cannon/british/40mm_bofors_fire_03",
    "cannon/british/40mm_bofors_fire_04",
];
const PANZERSCHRECK_REPORT: &[&str] = at_gun_wavs![
    "panzerschreck/panzerschreck_01",
    "panzerschreck/panzerschreck_02",
    "panzerschreck/panzerschreck_03",
    "panzerschreck/panzerschreck_04",
    "panzerschreck/panzerschreck_05",
    "panzerschreck/panzerschreck_06",
];
/// `_distance_cannon_medium.bsc` (ZiS-3, PaK 40): class A distant booms.
const DISTANT_CANNON_MEDIUM: &[&str] = at_gun_wavs![
    "distanceboom/classa/distant_gun_22",
    "distanceboom/classa/distant_gun_23",
    "distanceboom/classa/distant_gun_24",
    "distanceboom/classa/distant_gun_25",
    "distanceboom/classa/distant_gun_30",
    "distanceboom/classa/distant_gun_31",
    "distanceboom/classa/distant_gun_33",
];
/// `_distance_cannon_large.bsc` (PaK 43): class B, without `_04`.
const DISTANT_CANNON_LARGE: &[&str] = at_gun_wavs![
    "distanceboom/classb/distant_gun_01",
    "distanceboom/classb/distant_gun_06",
    "distanceboom/classb/distant_gun_07",
    "distanceboom/classb/distant_gun_08",
];
/// `_distant_cannon_small.bsc` (45 mm, 57 mm, 6-pounder): class C distant cannons.
const DISTANT_CANNON_SMALL: &[&str] = at_gun_wavs![
    "distanceboom/classc/distantcannon1",
    "distanceboom/classc/distantcannon2",
    "distanceboom/classc/distantcannon3",
    "distanceboom/classc/distantcannon4",
];
/// `_distance_cannon_artillery.bsc` (17-pounder).
const DISTANT_CANNON_ARTILLERY: &[&str] = at_gun_wavs![
    "distanceboom/artillery/distant_gun_10",
    "distanceboom/artillery/distant_gun_11",
    "distanceboom/artillery/distant_gun_12",
    "distanceboom/artillery/distant_gun_13",
];

impl AtGunKind {
    pub(crate) const ALL: [AtGunKind; 9] = [
        AtGunKind::Zis3,
        AtGunKind::Soviet45mm,
        AtGunKind::Pak40,
        AtGunKind::Pak43,
        AtGunKind::Usf57mm,
        AtGunKind::SixPounder,
        AtGunKind::SeventeenPounder,
        AtGunKind::Raketenwerfer,
        AtGunKind::Bofors,
    ];

    /// Retail `.smf` prefixes: the gun body (report), then the optional crack layer.
    /// [`AtGunKind::retail_clips`] lists the exact clips under them. Since BUG-172 the
    /// player reads `retail_clips`; tests still check the prefixes against it.
    #[cfg(test)]
    pub(crate) fn clip_prefixes(self) -> (&'static str, Option<&'static str>) {
        match self {
            // M31: every second layer below is the second `PersistentRandomPlaylist`
            // of the gun's retail `.bsc`, read from the live `Sound.sga`. Retail plays
            // both playlists on every shot; the ZiS-3 used to play only its body.
            // `m1942_76mm_fire.bsc`: the 76 mm body plus the PaK 40 crack.
            AtGunKind::Zis3 => (
                "data/sound/wav/weapons/cannon/soviet/sfx_m1942_76mm_fire_f1_",
                Some("data/sound/wav/weapons/cannon/german/sfx_pak40_75mm_fire_f1_"),
            ),
            // `m1942_45mm_fire.bsc`: the 45 mm body plus the 222's 20 mm crack.
            AtGunKind::Soviet45mm => (
                "data/sound/wav/weapons/cannon/soviet/sfx_m1942_45mm_fire_f1_",
                Some("data/sound/wav/weapons/cannon/german/sfx_scout222_20mm_fire_f1_"),
            ),
            // `pak40_75mm_fire.bsc`: the PaK 40 body plus the Ostwind 37 mm crack.
            AtGunKind::Pak40 => (
                "data/sound/wav/weapons/cannon/german/sfx_pak40_75mm_fire_f1_",
                Some("data/sound/wav/weapons/cannon/german/sfx_ostwind_37mm_fire_v4_"),
            ),
            // `pak43_88mm_fire.bsc`: the PaK 40 body plus the 105 mm howitzer boom.
            AtGunKind::Pak43 => (
                "data/sound/wav/weapons/cannon/german/sfx_pak40_75mm_fire_f1_",
                Some("data/sound/wav/weapons/cannon/german/sfx_howitzer_105mm_fire_f1_"),
            ),
            AtGunKind::Usf57mm | AtGunKind::SixPounder => (
                "data/sound/wav/weapons/cannon/aef/sfx_aef_57mm_at_gun_fire_body_v5_",
                Some("data/sound/wav/weapons/cannon/aef/sfx_aef_57mm_at_gun_fire_crack_v4_"),
            ),
            // `uk_17lb_at_gun_fire.bsc`: the 75 mm Sherman body and crack.
            AtGunKind::SeventeenPounder => (
                "data/sound/wav/weapons/cannon/aef/sfx_aef_75mm_sherman_fire_body_v2_",
                Some("data/sound/wav/weapons/cannon/aef/sfx_aef_75mm_sherman_fire_crack_v3_"),
            ),
            // `wg_raketenwerfer43_8_pt_8cm.bsc`: the Panzerschreck report plus the
            // 20 mm crack.
            AtGunKind::Raketenwerfer => (
                "data/sound/wav/weapons/panzerschreck/panzerschreck_0",
                Some("data/sound/wav/weapons/cannon/german/sfx_scout222_20mm_fire_f1_"),
            ),
            // `uk_bofor_aa_gun_fire.bsc`: the Luchs 20 mm body plus the 40 mm crack.
            AtGunKind::Bofors => (
                "data/sound/wav/weapons/cannon/west_german/sfx_wg_20mm_luchs_sdkfz_123_fire_body_v5_",
                Some("data/sound/wav/weapons/cannon/british/40mm_bofors_fire_"),
            ),
        }
    }

    /// BUG-172: the exact clips of the gun's retail playlists and distance layer, as the
    /// live 4.0.24336.0 `.bsc` files list them.
    pub(crate) fn retail_clips(self) -> AtGunClips {
        let (body, crack, distant) = match self {
            AtGunKind::Zis3 => (ZIS3_76MM_BODY, PAK40_75MM_BODY, DISTANT_CANNON_MEDIUM),
            AtGunKind::Soviet45mm => (M1942_45MM_BODY, SCOUT222_20MM_CRACK, DISTANT_CANNON_SMALL),
            AtGunKind::Pak40 => (PAK40_75MM_BODY, OSTWIND_37MM_CRACK, DISTANT_CANNON_MEDIUM),
            AtGunKind::Pak43 => (PAK40_75MM_BODY, HOWITZER_105MM_BOOM, DISTANT_CANNON_LARGE),
            AtGunKind::Usf57mm | AtGunKind::SixPounder => {
                (M1_57MM_BODY, M1_57MM_CRACK, DISTANT_CANNON_SMALL)
            }
            AtGunKind::SeventeenPounder => (UK_17LB_BODY, UK_17LB_CRACK, DISTANT_CANNON_ARTILLERY),
            // The Raketenwerfer's `.rgo` attaches no distance layer.
            AtGunKind::Raketenwerfer => (PANZERSCHRECK_REPORT, SCOUT222_20MM_CRACK, &[][..]),
            // `bofors.rgo` attaches no `_distance_cannon_*` layer either.
            AtGunKind::Bofors => (LUCHS_20MM_BODY, BOFORS_40MM_CRACK, &[][..]),
        };
        AtGunClips {
            body,
            crack,
            distant,
        }
    }

    /// Clip bucket in [`RawM21Pools::at_body`] / [`M21Bank::at_body`]. The 6-pounder
    /// shares the 57 mm bucket like retail does.
    fn bucket(self) -> usize {
        match self {
            AtGunKind::Zis3 => 0,
            AtGunKind::Soviet45mm => 1,
            AtGunKind::Pak40 => 2,
            AtGunKind::Usf57mm | AtGunKind::SixPounder => 3,
            AtGunKind::Raketenwerfer => 4,
            AtGunKind::Pak43 => 5,
            AtGunKind::SeventeenPounder => 6,
            AtGunKind::Bofors => 7,
        }
    }
}

const AT_BUCKETS: usize = 8;

/// Retail AT gun behind a squad's display / sbps name, falling back to the faction's
/// standard gun (Soviet ZiS-3, Ostheer PaK 40, OKW Raketenwerfer, USF 57 mm, UKF 6-pdr).
pub(crate) fn at_gun_kind(faction: Faction, name: &str) -> AtGunKind {
    let n = name.to_ascii_lowercase();
    let has = |needles: &[&str]| needles.iter().any(|k| n.contains(k));
    if has(&["raketen", "rak 43", "rak43"]) {
        AtGunKind::Raketenwerfer
    } else if has(&[
        "17-pounder",
        "17 pounder",
        "17_pounder",
        "17pdr",
        "17-pdr",
        "17lb",
    ]) {
        AtGunKind::SeventeenPounder
    } else if has(&["pak 43", "pak43", "pak_43", "88mm", "88 mm"]) {
        // BUG-172: the PaK 43 matched "pak" and played the PaK 40's 37 mm crack.
        AtGunKind::Pak43
    } else if has(&["zis", "76mm", "76 mm", "m1942_76"]) {
        AtGunKind::Zis3
    } else if has(&["45mm", "45 mm", "53-k", "53k", "m-42", "m1937"]) {
        AtGunKind::Soviet45mm
    } else if has(&[
        "6-pounder",
        "6 pounder",
        "6pdr",
        "6-pdr",
        "6_pounder",
        "6lb",
    ]) {
        AtGunKind::SixPounder
    } else if has(&["57mm", "57 mm", "m1 57"]) {
        AtGunKind::Usf57mm
    } else if has(&["pak 40", "pak40", "pak_40", "pak"]) {
        AtGunKind::Pak40
    } else {
        match faction {
            Faction::Soviet => AtGunKind::Zis3,
            Faction::Wehrmacht => AtGunKind::Pak40,
            Faction::Okw => AtGunKind::Raketenwerfer,
            Faction::UsForces => AtGunKind::Usf57mm,
            Faction::British => AtGunKind::SixPounder,
        }
    }
}

/// BUG-172: an emplacement's shot leaves from its own centre and carries no weapon stem.
const EMPLACEMENT_SHOT_MATCH_M: f32 = 1.0;

/// What a field emplacement or base defense fires. None carries a weapon stem, so
/// without this their shots fell to the faction's generic tank cannon, or to whichever
/// friendly squad stood near (a sapper's rifle crack).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum EmplacementWeapon {
    /// PaK 43, 17-pounder and (M62) Bofors: their retail gun report.
    Gun(AtGunKind),
    /// M62: a weapon with its own retail bank: a mortar pit's tube, an OKW Flak
    /// emplacement's 20 mm.
    Route(WeaponRoute),
    /// M62: an MG bunker, nest or pit, and the Soviet, Ostheer, USF and British base
    /// bunkers: the army's team HMG.
    Hmg,
}

impl EmplacementWeapon {
    /// The role the shot path routes the emplacement as.
    fn role(self) -> SquadRole {
        match self {
            Self::Gun(_) => SquadRole::AtGun,
            Self::Route(r) if r.family == WeaponFamily::Mortar => SquadRole::Mortar,
            Self::Route(_) | Self::Hmg => SquadRole::MachineGun,
        }
    }
}

/// M62: both OKW Flak emplacements (`flak_emplacement`, `flak_emplacement_base`) use
/// `flak_gun_emplacement.rgo`, whose `wg_flak_emplacement_20mm_fire.bsc` is the Luchs
/// 20 mm body and crack.
pub(crate) const FLAK_EMPLACEMENT_ROUTE: WeaponRoute = WeaponRoute {
    sound: WeaponSound::Ac20Luchs,
    family: WeaponFamily::Autocannon,
};

/// M62: the tube of `faction`'s mortar pit (`FieldDefenseKind::display_name`): the
/// Soviet 120 mm pit, the British 3-inch (`3in_mortar.rgo` -> `uk_3_inch_mortar_fire`),
/// the GrW 34 pits and the USF 81 mm (`m1_81mm_mortar.rgo` -> `pm41_82mm_mortar_fire`).
pub(crate) fn mortar_pit_sound(faction: Faction) -> WeaponSound {
    match faction {
        Faction::Soviet => WeaponSound::Mortar120,
        Faction::British => WeaponSound::Mortar3Inch,
        Faction::Wehrmacht | Faction::Okw => WeaponSound::MortarGrw34,
        Faction::UsForces => WeaponSound::Mortar82,
    }
}

/// The emplacement or base defense that fired `shot`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Emplaced {
    /// Per-emplacement gate key.
    pub(crate) key: u32,
    pub(crate) owner: u8,
    pub(crate) weapon: EmplacementWeapon,
}

/// The field emplacement that fired `shot`, with what it fires.
pub(crate) fn field_emplacement_weapon<'a>(
    world: &'a SimWorld,
    shot: &ShotEvent,
) -> Option<(&'a poz2_sim::FieldDefense, EmplacementWeapon)> {
    if !shot.weapon_stem.is_empty() {
        return None;
    }
    world.field_defenses.iter().find_map(|d| {
        if d.destroyed
            || d.team != shot.team
            || (d.x - shot.from.0).hypot(d.z - shot.from.1) > EMPLACEMENT_SHOT_MATCH_M
        {
            return None;
        }
        let weapon = match (d.kind, shot.is_cannon) {
            (FieldDefenseKind::Pak43, true) => EmplacementWeapon::Gun(AtGunKind::Pak43),
            (FieldDefenseKind::SeventeenPounder, true) => {
                EmplacementWeapon::Gun(AtGunKind::SeventeenPounder)
            }
            (FieldDefenseKind::Bofors, true) => EmplacementWeapon::Gun(AtGunKind::Bofors),
            (FieldDefenseKind::MortarPit, true) => EmplacementWeapon::Route(WeaponRoute {
                sound: mortar_pit_sound(d.faction),
                family: WeaponFamily::Mortar,
            }),
            (_, false)
                if world
                    .retail_construction(d.id)
                    .is_some_and(|p| p.runtime == poz2_sim::ConstructionRuntime::Flak) =>
            {
                EmplacementWeapon::Route(FLAK_EMPLACEMENT_ROUTE)
            }
            (FieldDefenseKind::Bunker, false) => EmplacementWeapon::Hmg,
            _ => return None,
        };
        Some((d, weapon))
    })
}

/// The emplacement or base defense that fired `shot`. A base bunker's shot leaves from
/// its centre: the OKW one is the 20 mm Flak emplacement, the others an HMG nest.
pub(crate) fn emplacement_weapon(world: &SimWorld, shot: &ShotEvent) -> Option<Emplaced> {
    if let Some((d, weapon)) = field_emplacement_weapon(world, shot) {
        return Some(Emplaced {
            key: d.id ^ 0x4E00_0000,
            owner: d.owner,
            weapon,
        });
    }
    if shot.is_cannon || !shot.weapon_stem.is_empty() {
        return None;
    }
    world
        .buildings
        .iter()
        .find(|b| {
            b.kind == BuildingKind::BaseBunker
                && b.team == shot.team
                && (b.x - shot.from.0).hypot(b.z - shot.from.1) <= EMPLACEMENT_SHOT_MATCH_M
        })
        .map(|b| {
            let okw = owner_faction(world, b.owner).map(poz2_sim::BaseDefenseKind::for_faction)
                == Some(poz2_sim::BaseDefenseKind::OkwFlakEmplacement);
            Emplaced {
                key: b.id ^ 0x4B00_0000,
                owner: b.owner,
                weapon: if okw {
                    EmplacementWeapon::Route(FLAK_EMPLACEMENT_ROUTE)
                } else {
                    EmplacementWeapon::Hmg
                },
            }
        })
}

/// The AT gun of the weapon emplacement (PaK 43, 17-pounder, Bofors) that fired `shot`.
#[cfg(test)]
pub(crate) fn emplacement_at_gun<'a>(
    world: &'a SimWorld,
    shot: &ShotEvent,
) -> Option<(&'a poz2_sim::FieldDefense, AtGunKind)> {
    field_emplacement_weapon(world, shot).and_then(|(d, w)| match w {
        EmplacementWeapon::Gun(k) => Some((d, k)),
        _ => None,
    })
}

/// M62: the retail report of `shot`. A vehicle's main gun sounds through its own art
/// whatever round it loads, so a shot with no stem (Target Weak Point, attack-ground),
/// an ability round with no bank of its own (`pak43_critical_shot_mp`,
/// `panzer_iv_smoke_shot_mp`, `sdkfz_234_puma_aimed_shot_mp`) or a critical shot shared
/// across vehicles (`stug_elefant_pak40_pak43_brummbar_critical_shot_mp`, which played
/// the Brummbar's 150 mm from a StuG) takes the shooter's main gun. A weapon crew's
/// sidearm keeps its own stem.
pub(crate) fn shot_weapon_route(
    shot: &ShotEvent,
    shooter: Option<&Squad>,
    faction: Faction,
    crew_sidearm: bool,
) -> Option<WeaponRoute> {
    let squad = shooter.map_or("", |s| s.retail_squad.as_str());
    let stem = shot.weapon_stem.as_str();
    let own = weapon_route_for_stem(stem, faction, squad);
    let Some(s) = shooter.filter(|_| !crew_sidearm) else {
        return own;
    };
    let main = || {
        (s.weapon.is_cannon == shot.is_cannon && !s.weapon.weapon_stem.is_empty())
            .then(|| weapon_route_for_stem(&s.weapon.weapon_stem, faction, squad))
            .flatten()
    };
    if stem.is_empty() {
        return main();
    }
    let shared = stem.to_ascii_lowercase().contains("critical_shot");
    if shot.is_cannon && s.role.is_vehicle() && (own.is_none() || shared) {
        return main().or(own);
    }
    own
}

/// A towed AT gun's HE barrage shell (the ZiS-3's `at_76mm_he_barrage_ability_mp`). The
/// sim tags it `source_mortar`, so the field-gun path missed it and it launched with a
/// 120 mm mortar thump and the mortar whine (BUG-172).
pub(crate) fn is_at_gun_barrage_shell(g: &poz2_sim::ActiveGrenade) -> bool {
    matches!(g.payload, GrenadePayload::Shell { .. })
        && g.source_role == SquadRole::AtGun
        && g.source_squad.is_some()
        && !crate::is_rocket_artillery_grenade(g)
        && !crate::is_offmap_artillery_shell(g)
}

/// `(launch_at, flight)` of an AT-gun barrage shell: a shell on its `ShellArc` left the
/// barrel when it appeared; one queued by a `Barrage` order waits in the barrel until its
/// own flight is due (`ordnance_flight::RoundPlan`).
pub(crate) fn at_gun_barrage_shell_timing(
    world: &SimWorld,
    g: &poz2_sim::ActiveGrenade,
) -> Option<(f32, f32)> {
    if !is_at_gun_barrage_shell(g) {
        return None;
    }
    let total = g.fuse_total.max(0.05);
    Some(match world.shell_arc(g.id) {
        Some(arc) => (0.0, arc.flight_secs.clamp(0.05, total)),
        None => {
            let plan = crate::ordnance_flight::RoundPlan::of(g)?;
            (plan.launch_after_secs()?, plan.flight.air_secs)
        }
    })
}

/// `(launch_at, flight)` of any gun-fired shell whose report plays as it leaves the
/// barrel: field guns, howitzer-tank lobs and AT-gun barrages.
pub(crate) fn field_gun_launch_timing(
    world: &SimWorld,
    g: &poz2_sim::ActiveGrenade,
) -> Option<(f32, f32)> {
    crate::field_gun_shell_timing(g)
        .or_else(|| crate::tank_lob_shell_timing(world, g))
        .or_else(|| at_gun_barrage_shell_timing(world, g))
}

/// M62: the mortar tube behind a shell: the firing squad's weapon stem, else (an
/// offline profile, a squad already gone) its name and army. `None` for anything that
/// is not a mortar's shell.
pub(crate) fn mortar_launch_sound(
    world: &SimWorld,
    g: &poz2_sim::ActiveGrenade,
    faction: Faction,
) -> Option<WeaponSound> {
    let squad = g.source_squad.and_then(|id| world.squads.get(&id));
    let stem = squad.map_or("", |s| s.weapon.weapon_stem.as_str());
    let retail = squad.map_or("", |s| s.retail_squad.as_str());
    if let Some(r) = weapon_route_for_stem(stem, faction, retail) {
        return (r.family == WeaponFamily::Mortar).then_some(r.sound);
    }
    let mortar = g.source_mortar && g.source_role != SquadRole::AtGun
        || g.source_role == SquadRole::Mortar
        || squad.is_some_and(|s| s.weapon.is_mortar);
    if !mortar {
        return None;
    }
    let name = squad.map_or(g.source_name.as_str(), |s| s.display_name.as_str());
    if name.contains("120") {
        return Some(WeaponSound::Mortar120);
    }
    Some(match faction {
        Faction::Soviet | Faction::UsForces => WeaponSound::Mortar82,
        Faction::Wehrmacht | Faction::Okw => WeaponSound::MortarGrw34,
        Faction::British => WeaponSound::Mortar3Inch,
    })
}

/// The name the gun behind a barrage shell is routed by: its squad's, else the shell's.
fn barrage_gun_name<'a>(world: &'a SimWorld, g: &'a poz2_sim::ActiveGrenade) -> &'a str {
    g.source_squad
        .and_then(|id| world.squads.get(&id))
        .map_or(g.source_name.as_str(), |s| s.display_name.as_str())
}

/// Retail rocket-artillery launch clips: `katyusha_rocket_fire.bsc` (also what
/// `panzerwerfer_rocket_fire.bsc` points at) and the Calliope's `p47_rocket` whoosh.
const ROCKET_LAUNCH_PREFIX: &str = "data/sound/wav/weapons/katyusha/v2/katyusha_fire_";
const ROCKET_LAUNCH_US_PREFIX: &str = "data/sound/wav/weapons/p47_thunderbolt_rockets/p47_rocket";
/// Retail `molotov.bsc`: glass break, then the un-glassed fuel burst.
const MOLOTOV_GLASS_PREFIX: &str = "data/sound/wav/explosions/molotov_explosions/glass_";
const MOLOTOV_BURST_PREFIX: &str = "data/sound/wav/explosions/molotov_explosions/molotov_noglass";
/// BUG-172: the ZiS-3's (and SU-76's) HE round is `shell_medium` in its `artillery`
/// state, whose `artillery_shell_mono.bsc` plays this incoming shriek, not the mortar
/// loop (`shell_incoming_sml.bsc`, the `mortar` state).
pub(crate) const FIELD_GUN_INCOMING_CLIP: &str =
    "data/sound/wav/weapons/artillery/shells_incoming/artillery_incoming_mn.smf";

/// Close-range AT-gun report gain: a crisp crack level with the tank cannons' top end
/// (M30: down from 1.0, which sat over the explosions).
pub(crate) const AT_GUN_GAIN: f32 = 0.92;
/// The crack layer under the body, relative to the body.
pub(crate) const AT_GUN_CRACK_GAIN: f32 = 0.92;
/// AT reports fall off slower than the shared curve (`atten^0.5`): a gun just off
/// screen still cracks over the rifles, and it eases out at the edge with no floor.
pub(crate) const AT_GUN_ROLLOFF_POW: f32 = 0.5;
/// Seconds one gun's report holds before the same gun can sound again.
const AT_GUN_GATE: f32 = 0.6;
/// BUG-172: the retail distant boom (`weapon_cannon_distant`) under an AT gun's report.
pub(crate) const MIX_AT_GUN_DISTANT_GAIN: f32 = 0.90;
/// The distant boom is silent inside this distance and full past the second, so it
/// never stacks on the close report (no clipping on screen) and carries the gun to the
/// edge of the Far range.
pub(crate) const AT_GUN_DISTANT_FADE_M: (f32, f32) = (30.0, 75.0);

/// Gain for an AT-gun report at camera attenuation `atten`: full gain up close and a
/// slow, smooth fade to silence at the edge of earshot.
pub(crate) fn at_gun_report_gain(atten: f32) -> f32 {
    if atten <= 0.0 {
        0.0
    } else {
        (atten.powf(AT_GUN_ROLLOFF_POW) * AT_GUN_GAIN).min(1.0)
    }
}

/// Gain of an AT gun's distant boom `dist` metres from the camera focus: silent close
/// in, fading in over [`AT_GUN_DISTANT_FADE_M`], then the Far curve out to 190 m.
pub(crate) fn at_gun_distant_gain(dist: f32) -> f32 {
    if !dist.is_finite() {
        return 0.0;
    }
    let (start, full) = AT_GUN_DISTANT_FADE_M;
    let t = ((dist - start) / (full - start)).clamp(0.0, 1.0);
    let fade = t * t * (3.0 - 2.0 * t);
    range_gain(SoundRange::Far, dist) * fade * MIX_AT_GUN_DISTANT_GAIN
}

#[derive(Default)]
struct RawM21Pools {
    at_body: [Vec<Vec<u8>>; AT_BUCKETS],
    at_crack: [Vec<Vec<u8>>; AT_BUCKETS],
    at_distant: [Vec<Vec<u8>>; AT_BUCKETS],
    field_gun_incoming: Vec<Vec<u8>>,
    rocket_launch: Vec<Vec<u8>>,
    rocket_launch_us: Vec<Vec<u8>>,
    molotov_glass: Vec<Vec<u8>>,
    molotov_burst: Vec<Vec<u8>>,
}

/// Decode up to `max_n` of the listed retail clips, in order.
fn read_listed_clips(vfs: &Vfs, paths: &[&str], max_n: usize) -> Vec<Vec<u8>> {
    paths
        .iter()
        .filter_map(|p| vfs.read(p).ok().and_then(|raw| decode_smf(&raw)))
        .take(max_n)
        .collect()
}

impl RawM21Pools {
    fn load(vfs: &Vfs, all_smf: &[String]) -> Self {
        let mut out = Self::default();
        let take = |prefix: &str, max_n: usize| -> Vec<Vec<u8>> {
            let mut v = Vec::new();
            for p in all_smf.iter().filter(|p| p.starts_with(prefix)) {
                if v.len() >= max_n {
                    break;
                }
                if let Some(d) = vfs.read(p).ok().and_then(|raw| decode_smf(&raw)) {
                    v.push(d);
                }
            }
            v
        };
        for kind in AtGunKind::ALL {
            let b = kind.bucket();
            if !out.at_body[b].is_empty() {
                continue;
            }
            let clips = kind.retail_clips();
            out.at_body[b] = read_listed_clips(vfs, clips.body, 4);
            out.at_crack[b] = read_listed_clips(vfs, clips.crack, 3);
            out.at_distant[b] = read_listed_clips(vfs, clips.distant, 3);
        }
        out.field_gun_incoming = read_listed_clips(vfs, &[FIELD_GUN_INCOMING_CLIP], 1);
        out.rocket_launch = take(ROCKET_LAUNCH_PREFIX, 4);
        out.rocket_launch_us = take(ROCKET_LAUNCH_US_PREFIX, 3);
        out.molotov_glass = take(MOLOTOV_GLASS_PREFIX, 3);
        out.molotov_burst = take(MOLOTOV_BURST_PREFIX, 2);
        out
    }

    fn clip_count(&self) -> usize {
        self.at_body.iter().map(Vec::len).sum::<usize>()
            + self.at_crack.iter().map(Vec::len).sum::<usize>()
            + self.at_distant.iter().map(Vec::len).sum::<usize>()
            + self.field_gun_incoming.len()
            + self.rocket_launch.len()
            + self.rocket_launch_us.len()
            + self.molotov_glass.len()
            + self.molotov_burst.len()
    }

    fn upload(
        &mut self,
        up: &mut impl FnMut(&mut Vec<Vec<u8>>) -> Vec<Handle<AudioSource>>,
    ) -> M21Bank {
        M21Bank {
            at_body: std::array::from_fn(|i| up(&mut self.at_body[i])),
            at_crack: std::array::from_fn(|i| up(&mut self.at_crack[i])),
            at_distant: std::array::from_fn(|i| up(&mut self.at_distant[i])),
            field_gun_incoming: up(&mut self.field_gun_incoming),
            rocket_launch: up(&mut self.rocket_launch),
            rocket_launch_us: up(&mut self.rocket_launch_us),
            molotov_glass: up(&mut self.molotov_glass),
            molotov_burst: up(&mut self.molotov_burst),
        }
    }
}

struct M21Bank {
    at_body: [Vec<Handle<AudioSource>>; AT_BUCKETS],
    at_crack: [Vec<Handle<AudioSource>>; AT_BUCKETS],
    at_distant: [Vec<Handle<AudioSource>>; AT_BUCKETS],
    field_gun_incoming: Vec<Handle<AudioSource>>,
    rocket_launch: Vec<Handle<AudioSource>>,
    rocket_launch_us: Vec<Handle<AudioSource>>,
    molotov_glass: Vec<Handle<AudioSource>>,
    molotov_burst: Vec<Handle<AudioSource>>,
}

/// One AT gun's pools: body, crack and distant boom.
struct AtGunPools<'a> {
    body: &'a [Handle<AudioSource>],
    crack: &'a [Handle<AudioSource>],
    distant: &'a [Handle<AudioSource>],
}

/// Body, crack and distant pools for one AT gun, the body falling back to the faction
/// cannon when the archive lacks the gun's own clips.
fn at_gun_pools(bank: &AudioBank, faction: Faction, kind: AtGunKind) -> AtGunPools<'_> {
    let b = kind.bucket();
    AtGunPools {
        body: or_pool(&bank.m21.at_body[b], cannon_pool(bank, faction)),
        crack: &bank.m21.at_crack[b],
        distant: &bank.m21.at_distant[b],
    }
}

/// The incoming shriek over a field-gun or AT-gun barrage target: retail
/// `artillery_incoming_mn`, else any artillery incoming clip, else the mortar loop.
fn field_gun_incoming_pool(bank: &AudioBank) -> &[Handle<AudioSource>] {
    or_pool(
        &bank.m21.field_gun_incoming,
        or_pool(&bank.artillery_incoming, &bank.mortar_incoming),
    )
}

fn rocket_launch_pool(bank: &AudioBank, faction: Faction) -> &[Handle<AudioSource>] {
    if faction == Faction::UsForces && !bank.m21.rocket_launch_us.is_empty() {
        &bank.m21.rocket_launch_us
    } else {
        or_pool(&bank.m21.rocket_launch, &bank.mortar_launch)
    }
}

/// Play one AT gun's report (body plus crack layer, and the retail distant boom once
/// the gun is `dist` metres off) unless that gun is still gated. Returns whether it
/// sounded.
#[allow(clippy::too_many_arguments)]
fn play_at_gun_report(
    commands: &mut Commands,
    director: &mut AudioDirector,
    bank: &AudioBank,
    faction: Faction,
    kind: AtGunKind,
    gate_key: u32,
    at: Spot,
    dist: f32,
) -> bool {
    if director.at_gun_left.contains_key(&gate_key) {
        return false;
    }
    let pools = at_gun_pools(bank, faction, kind);
    let gain = at_gun_report_gain(at.gain);
    let far = if pools.distant.is_empty() {
        0.0
    } else {
        at_gun_distant_gain(dist)
    };
    if gain <= 0.0 && far <= INAUDIBLE_GAIN {
        return false;
    }
    if gain > 0.0 {
        let h = director.pick(pools.body);
        play_at(commands, h, gain, at.pan);
        if !pools.crack.is_empty() {
            let c = director.pick(pools.crack);
            play_at(commands, c, gain * AT_GUN_CRACK_GAIN, at.pan);
        }
    }
    if far > INAUDIBLE_GAIN {
        let d = director.pick(pools.distant);
        play_at(commands, d, far, at.pan);
    }
    director.at_gun_left.insert(gate_key, AT_GUN_GATE);
    true
}

/// A vehicle crew's own retail speech bank: the select and move barks a squad's
/// `sbps` (`speech_code` in its `squad_voice_ext`) points at, verified against the
/// 4.0.24336.0 archives. Squads without one keep their faction's role pool.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum VehicleVoiceBank {
    /// KV-1 (`speech_code_3 = htk / kv1`): `sb_htk_*_kv1ge0`.
    SovietKv1,
    SovietIs2,
    SovietIsu152,
    /// The heavy-tank crew's generic lines: KV-2 and KV-8 have no named barks.
    SovietHeavyCrew,
    SovietSu76,
    SovietSu85,
    SovietKatyusha,
    SovietTruck,
    WehTiger,
    WehElefant,
    WehPanther,
    WehBrummbar,
    WehOstwind,
    WehStug,
    WehPanzerIv,
    WehArmoredCar,
    WehSdkfz250,
    WehHalftrack,
    OkwKingTiger,
    OkwJagdtiger,
    OkwSturmtiger,
    /// OKW's heavy crew, generic lines (the OKW Tiger call-in).
    OkwHeavyCrew,
    OkwPanther,
    OkwJagdpanzer,
    OkwLuchs,
    OkwPanzerIv,
    OkwLightVehicle,
    UsfSherman,
    UsfStuart,
    UsfM10,
    /// USF has no heavy-tank folder: the Pershing uses the medium crew's generic lines.
    UsfTankCrew,
    UsfLightVehicle,
    UkHeavyCrew,
    UkLightVehicle,
    /// Milestone 28: dedicated retail crews found in the archive. Dodge WC51
    /// (`ab_lvh_*_dod`: "Where do you want us?").
    UsfWc51,
    /// M8 Greyhound (`ab_lvh_*_gry`).
    UsfGreyhound,
    /// OKW Sd.Kfz. 251 (`wb_lvh_*_251`: "Halftrack ready").
    OkwSdkfz251,
    /// Kubelwagen (`wb_lvh_*_kub`: "Wagen ready").
    OkwKubelwagen,
    /// Puma (`wb_lvh_*_pum`: "Puma ready").
    OkwPuma,
    /// Panzerwerfer (`xb_hft_*_pzw`: "Panzerwerfer is ready for action").
    WehPanzerwerfer,
    /// Churchill (`cb_htk_sel_chu`; moves on the heavy crew's generic lines).
    UkChurchill,
    /// Cromwell (`cb_mtk_sel_cmw`).
    UkCromwell,
    /// Sherman Firefly (`cb_mtk_sel_she`).
    UkSherman,
    /// The British medium crew's generic lines (`cb_mtk_*_gen`: M10 Achilles, Sexton,
    /// Valentine).
    UkTankCrew,
    /// AEC armoured car (`cb_lvh_sel_aec`).
    UkAec,
    /// Universal Carrier (`cb_lvh_sel_buc`).
    UkCarrier,
}

impl VehicleVoiceBank {
    pub(crate) const ALL: [Self; 46] = {
        use VehicleVoiceBank as B;
        [
            B::SovietKv1,
            B::SovietIs2,
            B::SovietIsu152,
            B::SovietHeavyCrew,
            B::SovietSu76,
            B::SovietSu85,
            B::SovietKatyusha,
            B::SovietTruck,
            B::WehTiger,
            B::WehElefant,
            B::WehPanther,
            B::WehBrummbar,
            B::WehOstwind,
            B::WehStug,
            B::WehPanzerIv,
            B::WehArmoredCar,
            B::WehSdkfz250,
            B::WehHalftrack,
            B::OkwKingTiger,
            B::OkwJagdtiger,
            B::OkwSturmtiger,
            B::OkwHeavyCrew,
            B::OkwPanther,
            B::OkwJagdpanzer,
            B::OkwLuchs,
            B::OkwPanzerIv,
            B::OkwLightVehicle,
            B::UsfSherman,
            B::UsfStuart,
            B::UsfM10,
            B::UsfTankCrew,
            B::UsfLightVehicle,
            B::UkHeavyCrew,
            B::UkLightVehicle,
            B::UsfWc51,
            B::UsfGreyhound,
            B::OkwSdkfz251,
            B::OkwKubelwagen,
            B::OkwPuma,
            B::WehPanzerwerfer,
            B::UkChurchill,
            B::UkCromwell,
            B::UkSherman,
            B::UkTankCrew,
            B::UkAec,
            B::UkCarrier,
        ]
    };

    /// The army whose crew speaks these lines, from the clip race prefix.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn faction(self) -> Faction {
        match &self.clip_prefixes().0[..2] {
            "sb" => Faction::Soviet,
            "xb" => Faction::Wehrmacht,
            "ab" => Faction::UsForces,
            "wb" => Faction::Okw,
            _ => Faction::British,
        }
    }

    fn index(self) -> usize {
        Self::ALL
            .iter()
            .position(|&b| b == self)
            .expect("every vehicle voice bank is in ALL")
    }

    /// `(select, move)` file-name prefixes of this crew's barks.
    pub(crate) fn clip_prefixes(self) -> (&'static str, &'static str) {
        use VehicleVoiceBank as B;
        match self {
            B::SovietKv1 => ("sb_htk_sel_kv1", "sb_htk_mov_kv1"),
            B::SovietIs2 => ("sb_htk_sel_is2", "sb_htk_mov_is2"),
            B::SovietIsu152 => ("sb_htk_sel_isu", "sb_htk_mov_isu"),
            B::SovietHeavyCrew => ("sb_htk_sel_gen", "sb_htk_mov_gen"),
            B::SovietSu76 => ("sb_mtk_sel_s76", "sb_mtk_mov_s76"),
            B::SovietSu85 => ("sb_mtk_sel_s85", "sb_mtk_mov_s85"),
            B::SovietKatyusha => ("sb_veh_sel_kat", "sb_veh_mov_kat"),
            B::SovietTruck => ("sb_veh_sel_gen", "sb_veh_mov_gen"),
            B::WehTiger => ("xb_htk_sel_tgr", "xb_htk_mov_tgr"),
            B::WehElefant => ("xb_htk_sel_ele", "xb_htk_mov_ele"),
            B::WehPanther => ("xb_htk_sel_pnt", "xb_htk_mov_pnt"),
            B::WehBrummbar => ("xb_mtk_sel_brm", "xb_mtk_mov_brm"),
            B::WehOstwind => ("xb_mtk_sel_ost", "xb_mtk_mov_ost"),
            B::WehStug => ("xb_mtk_sel_stu", "xb_mtk_mov_stu"),
            B::WehPanzerIv => ("xb_mtk_sel_pn4", "xb_mtk_mov_pn4"),
            B::WehArmoredCar => ("xb_arc_sel_gen", "xb_arc_mov_gen"),
            B::WehSdkfz250 => ("xb_hft_sel_250", "xb_hft_mov_250"),
            B::WehHalftrack => ("xb_hft_sel_gen", "xb_hft_mov_gen"),
            B::OkwKingTiger => ("wb_htk_sel_ktg", "wb_htk_mov_ktg"),
            B::OkwJagdtiger => ("wb_htk_sel_jtg", "wb_htk_mov_jtg"),
            B::OkwSturmtiger => ("wb_htk_sel_stg", "wb_htk_mov_stg"),
            B::OkwHeavyCrew => ("wb_htk_sel_gen", "wb_htk_mov_gen"),
            B::OkwPanther => ("wb_mtk_sel_pnt", "wb_mtk_mov_pnt"),
            B::OkwJagdpanzer => ("wb_mtk_sel_jpz", "wb_mtk_mov_jpz"),
            B::OkwLuchs => ("wb_mtk_sel_llt", "wb_mtk_mov_llt"),
            B::OkwPanzerIv => ("wb_mtk_sel_pn4", "wb_mtk_mov_pn4"),
            B::OkwLightVehicle => ("wb_lvh_sel_gen", "wb_lvh_mov_gen"),
            B::UsfSherman => ("ab_mtk_sel_she", "ab_mtk_mov_she"),
            B::UsfStuart => ("ab_mtk_sel_stu", "ab_mtk_mov_stu"),
            B::UsfM10 => ("ab_mtk_sel_m10", "ab_mtk_mov_m10"),
            B::UsfTankCrew => ("ab_mtk_sel_gen", "ab_mtk_mov_gen"),
            B::UsfLightVehicle => ("ab_lvh_sel_gen", "ab_lvh_mov_gen"),
            B::UkHeavyCrew => ("cb_htk_sel_gen", "cb_htk_mov_gen"),
            B::UkLightVehicle => ("cb_lvh_sel_gen", "cb_lvh_mov_gen"),
            B::UsfWc51 => ("ab_lvh_sel_dod", "ab_lvh_mov_dod"),
            B::UsfGreyhound => ("ab_lvh_sel_gry", "ab_lvh_mov_gry"),
            B::OkwSdkfz251 => ("wb_lvh_sel_251", "wb_lvh_mov_251"),
            B::OkwKubelwagen => ("wb_lvh_sel_kub", "wb_lvh_mov_kub"),
            B::OkwPuma => ("wb_lvh_sel_pum", "wb_lvh_mov_pum"),
            B::WehPanzerwerfer => ("xb_hft_sel_pzw", "xb_hft_mov_pzw"),
            B::UkChurchill => ("cb_htk_sel_chu", "cb_htk_mov_gen"),
            B::UkCromwell => ("cb_mtk_sel_cmw", "cb_mtk_mov_gen"),
            B::UkSherman => ("cb_mtk_sel_she", "cb_mtk_mov_gen"),
            B::UkTankCrew => ("cb_mtk_sel_gen", "cb_mtk_mov_gen"),
            B::UkAec => ("cb_lvh_sel_aec", "cb_lvh_mov_gen"),
            B::UkCarrier => ("cb_lvh_sel_buc", "cb_lvh_mov_gen"),
        }
    }
}

/// The retail crew bank for a vehicle squad: its `sbps` stem decides first, then its
/// display name, then (for the light-vehicle crews) its role. `None` keeps the
/// faction's role pool (the T-34/76 crew, the Panzer IV crew and so on).
pub(crate) fn speech_bank_for_squad(
    faction: Faction,
    role: SquadRole,
    retail_squad: &str,
    display_name: &str,
) -> Option<VehicleVoiceBank> {
    use crate::units::UnitArtKind as K;
    use VehicleVoiceBank as B;
    if !role.is_vehicle() {
        return None;
    }
    let stem = retail_squad.to_ascii_lowercase();
    let name = display_name.to_lowercase();
    let either = |toks: &[&str]| toks.iter().any(|t| stem.contains(t) || name.contains(t));
    let kind = crate::units::retail_vehicle_kind(&stem)
        .or_else(|| crate::units::retail_vehicle_kind(&name));
    let light = matches!(role, SquadRole::ScoutVehicle | SquadRole::Halftrack);
    match faction {
        Faction::Soviet => {
            if either(&["kv-8", "kv_8", "kv8", "kv-2", "kv_2", "kv2"]) {
                return Some(B::SovietHeavyCrew);
            }
            if either(&["su-76", "su_76", "su76"]) {
                return Some(B::SovietSu76);
            }
            if either(&["su-85", "su_85", "su85"]) {
                return Some(B::SovietSu85);
            }
            if either(&["katyusha", "bm-13", "bm13"]) {
                return Some(B::SovietKatyusha);
            }
            if either(&["zis_6", "zis-6", "supply truck"]) {
                return Some(B::SovietTruck);
            }
            match kind? {
                K::SovietKv1 => Some(B::SovietKv1),
                K::SovietKv2 => Some(B::SovietHeavyCrew),
                K::SovietHeavyTank => Some(B::SovietIs2),
                K::SovietIsu152 => Some(B::SovietIsu152),
                _ => None,
            }
        }
        Faction::Wehrmacht if either(&["panzerwerfer"]) => Some(B::WehPanzerwerfer),
        Faction::Wehrmacht => match kind {
            Some(K::GermanHeavyTank) => Some(B::WehTiger),
            Some(K::GermanElefant) => Some(B::WehElefant),
            Some(K::GermanPanther) => Some(B::WehPanther),
            Some(K::GermanBrummbar) => Some(B::WehBrummbar),
            Some(K::GermanOstwind) => Some(B::WehOstwind),
            Some(K::GermanStug) => Some(B::WehStug),
            Some(K::GermanTank) => Some(B::WehPanzerIv),
            Some(K::GermanScoutCar | K::OkwPuma) => Some(B::WehArmoredCar),
            Some(K::GermanSdkfz250) => Some(B::WehSdkfz250),
            Some(K::GermanHalftrack | K::GermanOpelBlitz) => Some(B::WehHalftrack),
            _ if role == SquadRole::ScoutVehicle => Some(B::WehArmoredCar),
            _ if role == SquadRole::Halftrack => Some(B::WehHalftrack),
            _ => None,
        },
        // The OKW 251 and its Wurfrahmen launcher share the 251 crew; the 251/17 flak
        // keeps the generic light-vehicle lines ("Troop transport ready" is not a flak).
        Faction::Okw if either(&["sdkfz_251_halftrack", "wurfrahmen"]) => Some(B::OkwSdkfz251),
        Faction::Okw => match kind {
            Some(K::OkwHeavyTank) => Some(B::OkwKingTiger),
            Some(K::OkwJagdtiger) => Some(B::OkwJagdtiger),
            Some(K::OkwSturmtiger) => Some(B::OkwSturmtiger),
            Some(K::GermanHeavyTank) => Some(B::OkwHeavyCrew),
            Some(K::GermanPanther) => Some(B::OkwPanther),
            Some(K::OkwJagdpanzer) => Some(B::OkwJagdpanzer),
            Some(K::OkwLuchs) => Some(B::OkwLuchs),
            Some(K::OkwTank | K::GermanTank) => Some(B::OkwPanzerIv),
            Some(K::OkwKubelwagen) => Some(B::OkwKubelwagen),
            Some(K::OkwPuma) => Some(B::OkwPuma),
            Some(
                K::OkwSwsHalftrack
                | K::OkwFlakHalftrack
                | K::OkwIrHalftrack
                | K::GermanScoutCar
                | K::GermanHalftrack
                | K::GermanOpelBlitz,
            ) => Some(B::OkwLightVehicle),
            _ if light => Some(B::OkwLightVehicle),
            _ => None,
        },
        Faction::UsForces => match kind {
            Some(K::UsfTank | K::UsfEasy8 | K::UsfSherman76 | K::UsfCalliope) => {
                Some(B::UsfSherman)
            }
            Some(K::UsfStuart) => Some(B::UsfStuart),
            Some(K::UsfM10) => Some(B::UsfM10),
            Some(K::UsfHeavyTank | K::UsfM36 | K::UsfPriest) => Some(B::UsfTankCrew),
            Some(K::UsfWc51) => Some(B::UsfWc51),
            Some(K::UsfGreyhound) => Some(B::UsfGreyhound),
            Some(K::UsfM20 | K::UsfM15a1 | K::UsfWc54Ambulance | K::UsfM3Halftrack | K::UsfM21) => {
                Some(B::UsfLightVehicle)
            }
            _ if light => Some(B::UsfLightVehicle),
            _ => None,
        },
        Faction::British => match kind {
            Some(K::BritishHeavyTank) => Some(B::UkChurchill),
            Some(K::BritishComet) => Some(B::UkHeavyCrew),
            Some(K::BritishTank) => Some(B::UkCromwell),
            Some(K::BritishFirefly) => Some(B::UkSherman),
            Some(K::UsfM10 | K::BritishSexton | K::BritishValentine | K::BritishCentaur) => {
                Some(B::UkTankCrew)
            }
            Some(K::BritishAec) => Some(B::UkAec),
            Some(K::BritishCarrier) => Some(B::UkCarrier),
            Some(K::UsfM3Halftrack) => Some(B::UkLightVehicle),
            _ if light => Some(B::UkLightVehicle),
            _ => None,
        },
    }
}

/// Select and move clips per vehicle crew, two each: 34 crews add at most 136 clips.
const VEHICLE_VOICE_CLIPS: usize = 2;

#[derive(Default)]
struct RawVehicleVoicePools {
    sel: Vec<Vec<Vec<u8>>>,
    ord: Vec<Vec<Vec<u8>>>,
    /// Archive paths behind each clip, kept for the live test.
    #[cfg(test)]
    sel_paths: Vec<Vec<String>>,
    #[cfg(test)]
    ord_paths: Vec<Vec<String>>,
}

impl RawVehicleVoicePools {
    fn file_name(path: &str) -> &str {
        path.rsplit('/').next().unwrap_or(path)
    }

    /// One pass over the speech paths picks a few candidates per bank; only those decode.
    fn load(vfs: &Vfs, all_smf: &[String]) -> Self {
        const CANDIDATES: usize = VEHICLE_VOICE_CLIPS + 2;
        let n = VehicleVoiceBank::ALL.len();
        let mut picks: Vec<[Vec<&str>; 2]> = vec![[Vec::new(), Vec::new()]; n];
        for path in all_smf.iter().filter(|p| p.contains("/speech/")) {
            let file = Self::file_name(path);
            for (i, bank) in VehicleVoiceBank::ALL.iter().enumerate() {
                let (sel, ord) = bank.clip_prefixes();
                for (slot, prefix) in [sel, ord].into_iter().enumerate() {
                    if file.starts_with(prefix) && picks[i][slot].len() < CANDIDATES {
                        picks[i][slot].push(path);
                    }
                }
            }
        }
        let mut out = Self::default();
        for [sel, ord] in picks {
            let (sel_clips, _sel_paths) = Self::decode(vfs, &sel);
            let (ord_clips, _ord_paths) = Self::decode(vfs, &ord);
            out.sel.push(sel_clips);
            out.ord.push(ord_clips);
            #[cfg(test)]
            {
                out.sel_paths.push(_sel_paths);
                out.ord_paths.push(_ord_paths);
            }
        }
        out
    }

    fn decode(vfs: &Vfs, paths: &[&str]) -> (Vec<Vec<u8>>, Vec<String>) {
        let mut clips = Vec::new();
        let mut used = Vec::new();
        for &p in paths {
            if clips.len() >= VEHICLE_VOICE_CLIPS {
                break;
            }
            if let Some(d) = vfs.read(p).ok().and_then(|raw| decode_smf(&raw)) {
                clips.push(d);
                used.push(p.to_string());
            }
        }
        (clips, used)
    }

    fn clip_count(&self) -> usize {
        self.sel.iter().chain(&self.ord).map(Vec::len).sum()
    }

    fn upload(
        &mut self,
        up: &mut impl FnMut(&mut Vec<Vec<u8>>) -> Vec<Handle<AudioSource>>,
    ) -> VehicleVoiceClips {
        VehicleVoiceClips {
            sel: self.sel.iter_mut().map(&mut *up).collect(),
            ord: self.ord.iter_mut().map(&mut *up).collect(),
        }
    }
}

struct VehicleVoiceClips {
    sel: Vec<Vec<Handle<AudioSource>>>,
    ord: Vec<Vec<Handle<AudioSource>>>,
}

impl VehicleVoiceClips {
    /// The crew's move barks for an order, its select barks otherwise; either stands in
    /// for the other when the archive lacks it.
    fn pool(&self, bank: VehicleVoiceBank, order: bool) -> &[Handle<AudioSource>] {
        let i = bank.index();
        let sel = self.sel.get(i).map_or(&[][..], Vec::as_slice);
        let ord = self.ord.get(i).map_or(&[][..], Vec::as_slice);
        match (order, sel.is_empty(), ord.is_empty()) {
            (true, _, false) | (false, true, false) => ord,
            _ => sel,
        }
    }
}

// ---------------------------------------------------------------------------
// M31: per-gun HMG banks, nearest-shooter matching, glass, under-fire alerts and the
// damaged-engine sputter.
// ---------------------------------------------------------------------------

/// A shot is credited to the nearest same-team squad within this many metres of its
/// origin. Shots start at the shooter's squad position, so the true shooter is almost
/// always at distance 0; the slack covers a squad that moved after it fired.
pub(crate) const SHOOTER_MATCH_M: f32 = 3.0;
/// A garrisoned squad's shots leave through a window on the house's walls (the sim's
/// `route_garrison_shots`), up to the building's radius from the squad, which sits at
/// the house centre. A shot within the radius plus this slack is the garrison's.
pub(crate) const GARRISON_SHOT_SLACK_M: f32 = 1.5;

/// The squad that fired `shot`: the nearest living same-team squad to its origin (a
/// garrison counts as standing anywhere in its house, since its shots leave through
/// the windows), preferring one that fought this very tick. The old lookup took the first squad in
/// id order within 2 m, so a Maxim (or a ZiS-3) standing next to an older friendly
/// squad, the conscripts or engineers built before it, had its shots credited to that
/// squad and played a rifle crack (or a tank cannon) instead of its own report.
///
/// A shot that names its squad (issue #98) is that squad's; the search is for the others.
pub(crate) fn shot_shooter<'a>(world: &'a SimWorld, shot: &ShotEvent) -> Option<&'a Squad> {
    if let Some(sq) = shot.shooter_id.and_then(|id| world.squads.get(&id)) {
        return Some(sq);
    }
    let mut best: Option<(&Squad, f32)> = None;
    for sq in world.squads.values() {
        if sq.team != shot.team || sq.models == 0 {
            continue;
        }
        let mut d = (sq.x - shot.from.0).hypot(sq.z - shot.from.1);
        if let Some(b) = sq
            .garrisoned_in
            .and_then(|bid| world.world_buildings.iter().find(|b| b.id == bid))
        {
            let to_house = (b.x - shot.from.0).hypot(b.z - shot.from.1);
            d = d.min((to_house - b.radius - GARRISON_SHOT_SLACK_M).max(0.0));
        }
        if d > SHOOTER_MATCH_M {
            continue;
        }
        let fought_now = sq.last_combat_tick == Some(world.tick);
        // A passenger rides inside its transport; the vehicle is the shooter.
        let riding = sq.boarded_in.is_some();
        let score = d + if fought_now { 0.0 } else { 1.0 } + if riding { 2.0 } else { 0.0 };
        if best.is_none_or(|(_, b)| score < b) {
            best = Some((sq, score));
        }
    }
    best.map(|(sq, _)| sq)
}

/// The team weapons' heavy machine guns, each with its own retail fire bank.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum HmgKind {
    /// Soviet M1910 Maxim (`maxim_1910_fire.bsc`).
    Maxim,
    /// Soviet DShK 38 (`dshk_38_50cal_fire.bsc`).
    Dshk,
    /// Ostheer MG42 (`german/mg42_hmg/mg42_fire.bsc`).
    Mg42,
    /// OKW MG34 (`vehicle_mg34_fire.bsc` / `wg_lmg_mg34_fire.bsc`: the MG42 shots loop).
    Mg34,
    /// USF M2HB .50 cal (`aef_m2hb_firing.bsc`).
    M2hb,
    /// USF M1919 .30 cal (`aef_m1919_lmg_30_cal_fire.bsc`).
    M1919,
    /// British Vickers (`uk_vickers_hmg_fire.bsc`).
    Vickers,
}

pub(crate) const HMG_KINDS: usize = 7;

impl HmgKind {
    pub(crate) const ALL: [HmgKind; HMG_KINDS] = [
        HmgKind::Maxim,
        HmgKind::Dshk,
        HmgKind::Mg42,
        HmgKind::Mg34,
        HmgKind::M2hb,
        HmgKind::M1919,
        HmgKind::Vickers,
    ];

    fn index(self) -> usize {
        self as usize
    }

    /// Retail `.smf` prefixes from the gun's fire `.bsc`: the sustained fire loop, then
    /// the mechanism loop retail layers under it (`foley::gun_foley`), if it has one.
    pub(crate) fn clip_prefixes(self) -> (&'static str, Option<&'static str>) {
        match self {
            HmgKind::Maxim => (
                "data/sound/wav/weapons/maxim_1910/maxim_1910_fire/maxim_1910_v1_104_lp_",
                Some(concat!(
                    "data/sound/wav/weapons/maxim_1910/maxim_1910_mech/",
                    "maxim_1910_mech_104ms_lp_"
                )),
            ),
            HmgKind::Dshk => (
                "data/sound/wav/weapons/dshk_38_50_cal/dshk38_50cal_shots/dshk_28_50_cal_shot_100ms_lp_",
                Some(concat!(
                    "data/sound/wav/weapons/maxim_1910/maxim_1910_mech/",
                    "maxim_1910_mech_100ms_lp_"
                )),
            ),
            HmgKind::Mg42 => (
                "data/sound/wav/weapons/mg42/mg_42_shots/mg_42_fast_fire_lp_",
                None,
            ),
            HmgKind::Mg34 => (
                "data/sound/wav/weapons/mg42/mg_42_shots/mg_42_shots_lp_",
                None,
            ),
            HmgKind::M2hb => (
                "data/sound/wav/weapons/aef/hmg_50cal_alt/mg_50cal_fire_v2_115ms_lp_",
                Some(concat!(
                    "data/sound/wav/weapons/maxim_1910/maxim_1910_mech/",
                    "maxim_1910_mech_115_lp_"
                )),
            ),
            HmgKind::M1919 => (
                "data/sound/wav/weapons/m1917/m1917_30cal_shot_110ms_lp_",
                None,
            ),
            HmgKind::Vickers => (
                "data/sound/wav/weapons/british/vickers_mg/uk_vickers_120ms_lp_",
                Some("data/sound/wav/weapons/british/vickers_mg/uk_vickers_mech_120ms_lp_"),
            ),
        }
    }
}

/// Which retail HMG a team weapon (or a base MG nest) fires, from its army and its
/// display or sbps name.
pub(crate) fn team_hmg_kind(faction: Faction, name: &str) -> HmgKind {
    let n = name.to_ascii_lowercase();
    let has = |needles: &[&str]| needles.iter().any(|k| n.contains(k));
    if has(&["dshk"]) {
        return HmgKind::Dshk;
    }
    if has(&["vickers"]) {
        return HmgKind::Vickers;
    }
    if has(&["m1919", ".30 cal", "30cal", "30 cal"]) {
        return HmgKind::M1919;
    }
    if has(&["m2hb", ".50", "50cal", "50 cal"]) {
        return HmgKind::M2hb;
    }
    if has(&["mg34", "mg 34"]) {
        return HmgKind::Mg34;
    }
    if has(&["mg42", "mg 42"]) {
        return HmgKind::Mg42;
    }
    if has(&["maxim"]) {
        return HmgKind::Maxim;
    }
    match faction {
        Faction::Soviet => HmgKind::Maxim,
        Faction::Wehrmacht => HmgKind::Mg42,
        Faction::Okw => HmgKind::Mg34,
        Faction::UsForces => HmgKind::M2hb,
        Faction::British => HmgKind::Vickers,
    }
}

/// RMS level of a decoded 16-bit PCM `RIFF/WAVE` clip in dBFS. `None` for Ogg
/// Vorbis (speech) or any clip this cannot read.
pub(crate) fn pcm16_rms_dbfs(wav: &[u8]) -> Option<f32> {
    pcm16_levels(wav).map(|(rms, _)| rms)
}

/// `(rms, peak)` of a 16-bit PCM WAV in dBFS.
pub(crate) fn pcm16_levels(wav: &[u8]) -> Option<(f32, f32)> {
    if wav.len() < 12 || &wav[0..4] != b"RIFF" || &wav[8..12] != b"WAVE" {
        return None;
    }
    let mut i = 12usize;
    let mut bits = 0u16;
    let mut data: Option<&[u8]> = None;
    while i + 8 <= wav.len() {
        let id = &wav[i..i + 4];
        let size = u32::from_le_bytes(wav[i + 4..i + 8].try_into().ok()?) as usize;
        let body = &wav[i + 8..(i + 8 + size).min(wav.len())];
        if id == b"fmt " && body.len() >= 16 {
            bits = u16::from_le_bytes([body[14], body[15]]);
        } else if id == b"data" {
            data = Some(body);
        }
        i += 8 + size + (size & 1);
    }
    let data = data?;
    if bits != 16 || data.len() < 2 {
        return None;
    }
    let (mut sum, mut peak, mut n) = (0.0f64, 0i32, 0usize);
    for pair in data.as_chunks::<2>().0 {
        let v = i16::from_le_bytes(*pair) as i32;
        sum += (v * v) as f64;
        peak = peak.max(v.abs());
        n += 1;
    }
    let rms = ((sum / n as f64).sqrt() / 32768.0).max(1e-9);
    let peak = (peak as f64 / 32768.0).max(1e-9);
    Some((20.0 * rms.log10() as f32, 20.0 * peak.log10() as f32))
}

/// Every HMG body is brought up to the loudness of the busiest retail loops (the
/// MG42, .50 cal and Vickers sit near -10 dBFS RMS). The Maxim body is 2.9 dB quieter
/// than that and the DShK 1.2 dB, which made a Maxim duel an MG42 at half the
/// loudness; this trim lifts it to match, and never cuts a louder gun.
pub(crate) const HMG_TARGET_RMS_DB: f32 = -10.0;
pub(crate) const HMG_MAX_TRIM: f32 = 1.45;

pub(crate) fn hmg_loudness_trim(rms_db: Option<f32>) -> f32 {
    match rms_db {
        Some(db) if db.is_finite() => 10f32
            .powf((HMG_TARGET_RMS_DB - db) / 20.0)
            .clamp(1.0, HMG_MAX_TRIM),
        _ => 1.0,
    }
}

/// The mechanism loop under an HMG body, relative to the body's gain (retail files it
/// under `foley::gun_foley`, a quieter bus than `weapon::mg_heavy`).
pub(crate) const HMG_MECH_GAIN: f32 = 0.42;

/// Retail glass break (`destruction/worldobjtemplates/glass/glassdestroy1.bsc` plays
/// these) and its close-range gain.
const GLASS_SHATTER_PREFIX: &str = "data/sound/wav/destruction/glass/glassshatter0";
pub(crate) const MIX_GLASS_GAIN: f32 = 0.72;
/// Retail `ui/in_game/event_cues/warning.bsc`: the alert chime under an under-fire call.
const UI_WARNING_CHIME: &str = "data/sound/wav/ui/in_game/warning_01.smf";
pub(crate) const MIX_ALERT_CHIME_GAIN: f32 = 0.30;
/// Under-fire speech at the top of the unit-speech band, so a flank is never missed.
pub(crate) const MIX_UNDER_FIRE_VOICE_GAIN: f32 = 0.92;
/// The warning chime that opens it: over the gunfire, under the line.
pub(crate) const MIX_UNDER_FIRE_CHIME_GAIN: f32 = 0.55;
/// Retail tank backfire pops and the T-34's gear grinds: the labored engine of a
/// vehicle with `engine_damaged` set.
const ENGINE_BACKFIRE_PREFIX: &str =
    "data/sound/wav/vehicles/vehicle_sweeteners/back_fires/tank_backfires_0";
const ENGINE_GRIND_PREFIX: &str = "data/sound/wav/vehicles/t-34/t_34_gear_grinds/geargrind";
pub(crate) const MIX_ENGINE_SPUTTER_GAIN: f32 = 0.72;
/// A damaged engine's drive loop runs this much louder, and it knocks: its volume
/// dips by up to [`ENGINE_DAMAGED_KNOCK`] on an uneven beat.
pub(crate) const ENGINE_DAMAGED_BOOST: f32 = 1.45;
pub(crate) const ENGINE_DAMAGED_KNOCK: f32 = 0.30;

/// Retail "under fire" unit speech (`events/underfire`, the `_ufw_` lines) per army:
/// the line-infantry squad's directory and file stem, then the medium-tank crew's
/// ([`under_fire_file`] also looks in the recording sessions below that directory). The
/// intel officers record no "unit under attack" line in any army (their event folders
/// are `hqattack`, `fbattack`, `friendlydestroyed`...), so the squad's own voice calls
/// it, as in retail.
pub(crate) fn under_fire_prefixes(faction: Faction) -> (&'static str, &'static str) {
    match faction {
        Faction::Soviet => (
            "data/sound/wav/speech/gameplay/soviet/order_confirmation/conscript_squad_2/sb_cn2_ufw_",
            "data/sound/wav/speech/gameplay/soviet/order_confirmation/tank_medium/sb_mtk_ufw_",
        ),
        Faction::Wehrmacht => (
            "data/sound/wav/speech/gameplay/german/event_confirmation/german_grenadiers/xb_gre_ufw_",
            "data/sound/wav/speech/gameplay/german/event_confirmation/german_medium_tank/xb_mtk_ufw_",
        ),
        Faction::UsForces => (
            "data/sound/wav/speech/xp1/gameplay/aef/event_confirmation/rifleman_1/ab_r1s_ufw_",
            "data/sound/wav/speech/xp1/gameplay/aef/event_confirmation/tank_medium/ab_mtk_ufw_",
        ),
        Faction::Okw => (
            "data/sound/wav/speech/xp1/gameplay/west_german/event_confirmation/volksgrenadier/wb_vlk_ufw_",
            "data/sound/wav/speech/xp1/gameplay/west_german/event_confirmation/tank_medium/wb_mtk_ufw_",
        ),
        Faction::British => (
            "data/sound/wav/speech/xp2/gameplay/tommy/cb_tom_ufw_",
            "data/sound/wav/speech/xp2/gameplay/medium_tank/cb_mtk_ufw_",
        ),
    }
}

/// Whether `path` is a clip of `prefix` (from [`under_fire_prefixes`]) with source code `tag`.
/// The US and OKW casts keep their lines in one folder per recording session, and the second
/// session has the machine-gun lines and no generic one: read alone, it made every American
/// and every Volksgrenadier under rifle fire shout "It's an HMG!" (PT-31).
fn under_fire_file(prefix: &str, tag: &str, path: &str) -> bool {
    let (Some((dir, stem)), Some((at, file))) = (prefix.rsplit_once('/'), path.rsplit_once('/')) else {
        return false;
    };
    (at == dir || at.strip_prefix(dir).is_some_and(|sub| sub.starts_with('/')))
        && !at.ends_with("/alt")
        && file.starts_with(stem)
        && file.contains(tag)
        && !banned_voice_line(file)
}

/// #90: battle chatter for any rifle fight, by retail's target code: infantry (`gein00`) or
/// anything (`gege00`). The first files of the folder are shouts about armour (`gear00`, one of
/// them about roasting the crew) and flamethrowers (`geft00`), and played over rifle fire.
fn general_chatter(path: &str) -> bool {
    let file = path.rsplit('/').next().unwrap_or(path);
    // data-driven-ok: the target code is in the name of the sound file and nowhere else
    ["_bat_gein00", "_bat_gege00"].iter().any(|t| file.contains(t))
}

/// `_ufw_` source codes for a generic "taking fire" call, best first: `gege` (from
/// anything), `gein` (infantry), `geat` (AT fire, tanks). `gemg` ("It's an HMG!") used to be
/// among them, so every rifle skirmish was called out as a machine gun (PT-31).
const UNDER_FIRE_TAGS: [&str; 3] = ["_ufw_gege", "_ufw_gein", "_ufw_geat"];
/// The call for a heavy machine gun firing on the squad, and for nothing else.
const UNDER_HMG_FIRE_TAG: &str = "_ufw_gemg";
/// #90: the call for a flamethrower playing on the squad, and for nothing else.
const UNDER_FLAME_TAG: &str = "_ufw_geft";
const UNDER_FIRE_CLIPS: usize = 4;

pub(crate) const FACTIONS: [Faction; 5] = [
    Faction::Soviet,
    Faction::Wehrmacht,
    Faction::UsForces,
    Faction::Okw,
    Faction::British,
];

fn faction_index(f: Faction) -> usize {
    FACTIONS
        .iter()
        .position(|&x| x == f)
        .expect("every faction is in FACTIONS")
}

#[derive(Default)]
struct RawM31Pools {
    hmg_body: [Vec<Vec<u8>>; HMG_KINDS],
    hmg_mech: [Vec<Vec<u8>>; HMG_KINDS],
    hmg_trim: [f32; HMG_KINDS],
    glass: Vec<Vec<u8>>,
    alert_chime: Vec<Vec<u8>>,
    under_fire_inf: [Vec<Vec<u8>>; 5],
    under_fire_tank: [Vec<Vec<u8>>; 5],
    /// Infantry under a heavy machine gun.
    under_fire_hmg: [Vec<Vec<u8>>; 5],
    /// Infantry under a flamethrower.
    under_fire_flame: [Vec<Vec<u8>>; 5],
    engine_backfire: Vec<Vec<u8>>,
    engine_grind: Vec<Vec<u8>>,
    /// How often squads repeat themselves.
    speech: SpeechTuning,
    /// Archive paths of what loaded, by pool name (for the live-archive tests).
    paths: Vec<(String, String)>,
}

impl RawM31Pools {
    fn load(vfs: &Vfs, all_smf: &[String]) -> Self {
        let mut out = Self {
            hmg_trim: [1.0; HMG_KINDS],
            speech: SpeechTuning::load(vfs),
            ..Self::default()
        };
        let mut paths = Vec::new();
        let mut take = |label: &str, pred: &dyn Fn(&str) -> bool, max_n: usize| -> Vec<Vec<u8>> {
            let mut v = Vec::new();
            for p in all_smf.iter().filter(|p| pred(p)) {
                if v.len() >= max_n {
                    break;
                }
                if let Some(d) = vfs.read(p).ok().and_then(|raw| decode_smf(&raw)) {
                    v.push(d);
                    paths.push((label.to_string(), p.clone()));
                }
            }
            v
        };
        for kind in HmgKind::ALL {
            let (body, mech) = kind.clip_prefixes();
            let i = kind.index();
            out.hmg_body[i] = take(&format!("hmg_body:{kind:?}"), &|p| p.starts_with(body), 2);
            if let Some(m) = mech {
                out.hmg_mech[i] = take(&format!("hmg_mech:{kind:?}"), &|p| p.starts_with(m), 2);
            }
            let levels: Vec<f32> = out.hmg_body[i]
                .iter()
                .filter_map(|c| pcm16_rms_dbfs(c))
                .collect();
            let mean =
                (!levels.is_empty()).then(|| levels.iter().sum::<f32>() / levels.len() as f32);
            out.hmg_trim[i] = hmg_loudness_trim(mean);
        }
        out.glass = take("glass", &|p| p.starts_with(GLASS_SHATTER_PREFIX), 4);
        out.alert_chime = take("alert_chime", &|p| p == UI_WARNING_CHIME, 1);
        for f in FACTIONS {
            let (inf, tank) = under_fire_prefixes(f);
            let i = faction_index(f);
            out.under_fire_hmg[i] = take(
                &format!("under_fire_hmg:{f:?}"),
                &|p| under_fire_file(inf, UNDER_HMG_FIRE_TAG, p),
                UNDER_FIRE_CLIPS,
            );
            out.under_fire_flame[i] = take(
                &format!("under_fire_flame:{f:?}"),
                &|p| under_fire_file(inf, UNDER_FLAME_TAG, p),
                UNDER_FIRE_CLIPS,
            );
            for (dst, prefix, kind) in [
                (&mut out.under_fire_inf[i], inf, "inf"),
                (&mut out.under_fire_tank[i], tank, "tank"),
            ] {
                for tag in UNDER_FIRE_TAGS {
                    if dst.len() >= UNDER_FIRE_CLIPS {
                        break;
                    }
                    let left = UNDER_FIRE_CLIPS - dst.len();
                    let label = format!("under_fire_{kind}:{f:?}");
                    dst.extend(take(
                        &label,
                        &|p| under_fire_file(prefix, tag, p),
                        left,
                    ));
                }
            }
        }
        out.engine_backfire = take(
            "engine_backfire",
            &|p| p.starts_with(ENGINE_BACKFIRE_PREFIX),
            5,
        );
        out.engine_grind = take("engine_grind", &|p| p.starts_with(ENGINE_GRIND_PREFIX), 2);
        out.paths = paths;
        out
    }

    fn clip_count(&self) -> usize {
        self.hmg_body.iter().map(Vec::len).sum::<usize>()
            + self.hmg_mech.iter().map(Vec::len).sum::<usize>()
            + self.glass.len()
            + self.alert_chime.len()
            + self.under_fire_inf.iter().map(Vec::len).sum::<usize>()
            + self.under_fire_tank.iter().map(Vec::len).sum::<usize>()
            + self.under_fire_hmg.iter().map(Vec::len).sum::<usize>()
            + self.under_fire_flame.iter().map(Vec::len).sum::<usize>()
            + self.engine_backfire.len()
            + self.engine_grind.len()
    }

    fn upload(
        &mut self,
        up: &mut impl FnMut(&mut Vec<Vec<u8>>) -> Vec<Handle<AudioSource>>,
    ) -> M31Bank {
        M31Bank {
            hmg_body: std::array::from_fn(|i| up(&mut self.hmg_body[i])),
            hmg_mech: std::array::from_fn(|i| up(&mut self.hmg_mech[i])),
            hmg_trim: self.hmg_trim,
            glass: up(&mut self.glass),
            alert_chime: up(&mut self.alert_chime),
            under_fire_inf: std::array::from_fn(|i| up(&mut self.under_fire_inf[i])),
            under_fire_tank: std::array::from_fn(|i| up(&mut self.under_fire_tank[i])),
            under_fire_hmg: std::array::from_fn(|i| up(&mut self.under_fire_hmg[i])),
            under_fire_flame: std::array::from_fn(|i| up(&mut self.under_fire_flame[i])),
            engine_backfire: up(&mut self.engine_backfire),
            engine_grind: up(&mut self.engine_grind),
            speech: self.speech,
        }
    }
}

#[derive(Default)]
struct M31Bank {
    hmg_body: [Vec<Handle<AudioSource>>; HMG_KINDS],
    hmg_mech: [Vec<Handle<AudioSource>>; HMG_KINDS],
    hmg_trim: [f32; HMG_KINDS],
    glass: Vec<Handle<AudioSource>>,
    alert_chime: Vec<Handle<AudioSource>>,
    under_fire_inf: [Vec<Handle<AudioSource>>; 5],
    under_fire_tank: [Vec<Handle<AudioSource>>; 5],
    under_fire_hmg: [Vec<Handle<AudioSource>>; 5],
    under_fire_flame: [Vec<Handle<AudioSource>>; 5],
    engine_backfire: Vec<Handle<AudioSource>>,
    engine_grind: Vec<Handle<AudioSource>>,
    speech: SpeechTuning,
}

/// One team weapon's fire: its retail body and mech loops and its loudness trim,
/// falling back to the army's legacy HMG pool when the archive lacks the gun.
struct HmgVoice<'a> {
    body: &'a [Handle<AudioSource>],
    mech: &'a [Handle<AudioSource>],
    trim: f32,
}

fn team_hmg_voice<'a>(bank: &'a AudioBank, faction: Faction, kind: HmgKind) -> HmgVoice<'a> {
    let i = kind.index();
    let own = &bank.m31.hmg_body[i];
    if own.is_empty() {
        return HmgVoice {
            body: hmg_pool(bank, faction),
            mech: &[],
            trim: 1.0,
        };
    }
    HmgVoice {
        body: own,
        mech: &bank.m31.hmg_mech[i],
        trim: bank.m31.hmg_trim[i].max(1.0),
    }
}

/// A squad counts as under attack only while its last hit is this recent.
const UNDER_FIRE_COMBAT_TICKS: u64 = 3 * poz2_sim::SIM_TICK_HZ as u64;

/// Local-player squads that took enemy fire since the last look. `vitals` keeps each squad's
/// last look; a squad seen for the first time is only recorded.
pub(crate) fn squads_newly_under_fire(
    vitals: &mut HashMap<u32, crate::minimap::SquadVitals>,
    world: &SimWorld,
    local_pid: u8,
) -> Vec<u32> {
    vitals.retain(|id, _| {
        world
            .squads
            .get(id)
            .is_some_and(|sq| sq.owner == local_pid && sq.models > 0)
    });
    let mut hit = Vec::new();
    for sq in world.squads.values() {
        if sq.owner != local_pid || sq.models == 0 {
            continue;
        }
        let cur = crate::minimap::SquadVitals::of(sq);
        if let Some(prev) = vitals.insert(sq.id, cur)
            && cur.under_fire_since(prev, sq, world.tick, UNDER_FIRE_COMBAT_TICKS)
        {
            hit.push(sq.id);
        }
    }
    hit
}

/// Seed the under-fire watch without speaking (muted, or the first look at a match).
fn note_under_fire_without_playing(director: &mut AudioDirector, sim: &SimResource) {
    let _ = squads_newly_under_fire(
        &mut director.under_fire_vitals,
        &sim.world,
        sim.local_player_id,
    );
    director.under_fire_calls.clear();
}

/// How near a squad a burst passes to be one fired at it.
const HMG_AT_SQUAD_M: f32 = 6.0;

/// Whether an enemy heavy machine gun team fires on `sq` this tick: the only thing that earns
/// the "It's an HMG!" call (PT-31). A squad's light machine gun or a tank's coaxial is not one.
pub(crate) fn hmg_firing_on(world: &SimWorld, sq: &Squad) -> bool {
    world.last_shots.iter().any(|shot| {
        shot.team != sq.team
            && !shot.is_cannon
            && (shot.to.0 - sq.x).hypot(shot.to.1 - sq.z) <= HMG_AT_SQUAD_M
            && shot_shooter(world, shot).is_some_and(|s| s.role == SquadRole::MachineGun)
    })
}

/// Whether a flamethrower plays on `sq`: the only thing that earns the "Flamethrower!" call (#90).
pub(crate) fn flamethrower_on(world: &SimWorld, sq: &Squad) -> bool {
    let flame = |shot: &ShotEvent| {
        if shot.weapon_stem.is_empty() {
            shot_shooter(world, shot).is_some_and(poz2_sim::squad_fires_flame)
        } else {
            crate::weapon_stem_is_flame(&shot.weapon_stem)
        }
    };
    world.m60.flame_rounds.iter().any(|r| r.target_id == sq.id)
        || world.last_shots.iter().any(|shot| {
            shot.team != sq.team
                && (shot.to.0 - sq.x).hypot(shot.to.1 - sq.z) <= HMG_AT_SQUAD_M
                && flame(shot)
        })
}

/// Whether `sq` burns: under a flamethrower, or in ground fire (white phosphorus is no fire).
/// The simulation names no cause for a lost man, so it is read off the ground he stood on (#90).
pub(crate) fn squad_burns(world: &SimWorld, sq: &Squad) -> bool {
    flamethrower_on(world, sq)
        || world.fire_zones.iter().any(|z| {
            (z.x - sq.x).hypot(z.z - sq.z) <= z.radius && !world.m50.wp_burns.iter().any(|b| b.0 == z.id)
        })
}

/// Speak "we're taking fire!" in the attacked squad's own army voice, over a crisp UI
/// warning chime, throttled per fight and per squad ([`voice_alerts::UnderFireCalls`]).
fn observe_under_fire(
    commands: &mut Commands,
    director: &mut AudioDirector,
    bank: &AudioBank,
    sim: &SimResource,
    ear: CameraEar,
    selected: Option<&HashSet<u32>>,
) {
    director.under_fire_calls.tuning = bank.m31.speech;
    let vitals = &director.under_fire_vitals;
    let struck = |s: &&Squad| vitals.get(&s.id).is_some_and(|before| voice_alerts::hard_hit(before.hp, s));
    let hard: Vec<u32> = sim.world.squads.values().filter(struck).map(|s| s.id).collect();
    let hit = squads_newly_under_fire(
        &mut director.under_fire_vitals,
        &sim.world,
        sim.local_player_id,
    );
    let now = director.clock;
    for id in hit {
        if let Some(sq) = sim.world.squads.get(&id) {
            director.under_fire_calls.hit(id, (sq.x, sq.z), hard.contains(&id), now);
        }
    }
    if director.m38.gate.urgent_speaking(now) {
        // "Grenade!" is on the air: the call waits, it is not lost.
        return;
    }
    // #45: nor does a squad ordered home while its call waited.
    let calling = |id: u32| sim.world.squads.get(&id).is_some_and(|s| s.models > 0 && !s.retreating);
    director.under_fire_calls.forget_dead(calling);
    let watched = |id| {
        if !voice_alerts::squad_unseen(&sim.world, ear, id) {
            Watched::OnScreen
        } else if selected.is_some_and(|ids| ids.contains(&id)) {
            Watched::Selected
        } else {
            Watched::No
        }
    };
    let admitted = director.under_fire_calls.next(watched, now);
    let Some(id) = admitted else {
        return;
    };
    let Some(sq) = sim.world.squads.get(&id) else {
        return;
    };
    let Some(faction) = owner_faction(&sim.world, sq.owner) else {
        return;
    };
    let i = faction_index(faction);
    let pool = if sq.role.is_vehicle() {
        or_pool(&bank.m31.under_fire_tank[i], &bank.m31.under_fire_inf[i])
    } else if flamethrower_on(&sim.world, sq) {
        or_pool(&bank.m31.under_fire_flame[i], &bank.m31.under_fire_inf[i])
    } else if hmg_firing_on(&sim.world, sq) {
        or_pool(&bank.m31.under_fire_hmg[i], &bank.m31.under_fire_inf[i])
    } else {
        or_pool(&bank.m31.under_fire_inf[i], &bank.m31.under_fire_tank[i])
    };
    let chime = director.pick(&bank.m31.alert_chime);
    let voice = director.pick(pool);
    // An install without this army's lines still rings, as loud as the line would be.
    let chime_gain = if voice.is_some() { MIX_UNDER_FIRE_CHIME_GAIN } else { MIX_UNDER_FIRE_VOICE_GAIN };
    play_attack_alert(commands, chime, chime_gain);
    play_attack_alert(commands, voice, MIX_UNDER_FIRE_VOICE_GAIN);
    // Replies and battle chatter keep quiet until the call is over.
    director.voice_cd = director.voice_cd.max(voice_alerts::UNDER_FIRE_VOICE_HOLD);
    director.chatter_cd = director.chatter_cd.max(2.5);
}

/// Gain for a glass break `dist` metres from the camera focus.
pub(crate) fn glass_break_gain(atten: f32) -> f32 {
    (atten * MIX_GLASS_GAIN).clamp(0.0, 1.0)
}

fn play_glass_break(
    commands: &mut Commands,
    director: &mut AudioDirector,
    bank: &AudioBank,
    ear: CameraEar,
    x: f32,
    z: f32,
) -> bool {
    if director.glass_cd > 0.0 {
        return false;
    }
    let at = ear.locate(SoundRange::Medium, x, z);
    let gain = glass_break_gain(at.gain);
    if gain <= INAUDIBLE_GAIN {
        return false;
    }
    let h = director.pick(&bank.m31.glass);
    if h.is_none() {
        return false;
    }
    play_at(commands, h, gain, at.pan);
    director.glass_cd = 0.06;
    true
}

/// The nearest living vehicle with a damaged engine: its distance to the camera focus,
/// whether it is moving, and its stereo pan.
fn nearest_engine_damaged(world: &SimWorld, ear: CameraEar) -> Option<(f32, bool, f32)> {
    let mut best: Option<(f32, bool, f32)> = None;
    for sq in world.squads.values() {
        if !sq.engine_damaged || !sq.role.is_vehicle() || sq.models == 0 || sq.total_hp() <= 0.0 {
            continue;
        }
        let dist = ear.distance(sq.x, sq.z);
        if best.is_none_or(|(d, _, _)| dist < d) {
            best = Some((dist, sq.cur_speed > 0.35, ear.pan(sq.x, sq.z)));
        }
    }
    best
}

/// Volume factor of a damaged engine's drive loop at `phase` seconds: boosted by
/// [`ENGINE_DAMAGED_BOOST`], with two uneven knocks a second that dip it by up to
/// [`ENGINE_DAMAGED_KNOCK`], so it sounds labored instead of smooth.
pub(crate) fn damaged_engine_factor(phase: f32) -> f32 {
    let knock = (phase * 7.3)
        .sin()
        .abs()
        .powf(6.0)
        .max((phase * 4.1 + 1.3).sin().abs().powf(10.0));
    ENGINE_DAMAGED_BOOST * (1.0 - ENGINE_DAMAGED_KNOCK * knock)
}

/// Backfire pops and gear grinds from the nearest damaged engine, every 0.6-1.6 s
/// while it drives and 1.4-2.6 s while it idles.
fn update_engine_sputter(
    commands: &mut Commands,
    director: &mut AudioDirector,
    bank: &AudioBank,
    sim: &SimResource,
    ear: CameraEar,
    dt: f32,
) {
    director.engine_sputter_cd = (director.engine_sputter_cd - dt).max(0.0);
    let Some((dist, moving, pan)) = nearest_engine_damaged(&sim.world, ear) else {
        return;
    };
    if director.engine_sputter_cd > 0.0 {
        return;
    }
    let gain =
        MIX_ENGINE_SPUTTER_GAIN * range_gain(SoundRange::Medium, dist) * ear.engine_zoom();
    if gain <= INAUDIBLE_GAIN {
        return;
    }
    let pop = director.pick(&bank.m31.engine_backfire);
    play_at(commands, pop, gain, pan);
    director.engine_sputter_count = director.engine_sputter_count.wrapping_add(1);
    if moving && director.engine_sputter_count.is_multiple_of(3) {
        let grind = director.pick(&bank.m31.engine_grind);
        play_at(commands, grind, gain * 0.7, pan);
    }
    let jitter = ((director.rng >> 40) % 1000) as f32 / 1000.0;
    director.engine_sputter_cd = if moving {
        0.6 + jitter
    } else {
        1.4 + 1.2 * jitter
    };
}

// ---------------------------------------------------------------------------------------
// Milestone 38: the retail voice-trigger matrix, dedicated per-unit voice banks, per-weapon
// reports picked by `ShotEvent::weapon_stem`, per-vehicle engine loops and mechanical
// foley. Every clip path below was read from the live `Sound*.sga` / speech archives.
// ---------------------------------------------------------------------------------------

/// A retail speaker: one voice cast (`sb_cn2` multiplayer conscripts, `xb_hpg` Panzergrenadiers),
/// named by its file-name race and speaker code. Never shared across armies.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Speaker {
    SbConscript,
    SbEngineer,
    SbGuards,
    SbShock,
    SbPenal,
    SbSniper,
    SbPartisan,
    SbWeaponCrew,
    SbArmoredCar,
    /// The T-34 crew (`sb_mtk_sel_t34`): the medium crew's only select lines.
    SbT34Crew,
    SbHeavyCrew,
    XbGrenadier,
    XbPioneer,
    XbPanzerGrenadier,
    XbOsttruppen,
    XbSniper,
    XbOfficer,
    /// Grenadiers and Panzergrenadiers with the Jaeger Light Infantry package.
    XbJaeger,
    XbMg42Team,
    XbMortarTeam,
    XbAtCrew,
    XbArmoredCar,
    XbHalftrack,
    XbMediumCrew,
    XbHeavyCrew,
    AbRiflemen,
    AbEngineer,
    AbCaptain,
    AbLieutenant,
    AbMajor,
    AbParatrooper,
    AbPathfinder,
    AbRanger,
    AbRearEchelon,
    AbDirectCrew,
    AbIndirectCrew,
    AbLightVehicle,
    AbTankCrew,
    WbVolks,
    WbPioneer,
    WbFallschirm,
    WbObersoldaten,
    WbFusilier,
    /// The OKW's Jaeger Light Infantry. Retail has them speak the Ostheer Jaegers' clips
    /// ([`Speaker::clip_code`]).
    WbJaeger,
    WbOfficer,
    WbWeaponCrew,
    WbLightVehicle,
    WbMediumCrew,
    WbHeavyCrew,
    CbTommy,
    CbSapper,
    CbCommando,
    CbSniper,
    CbMedic,
    CbOfficer,
    CbDirectCrew,
    CbIndirectCrew,
    CbLightVehicle,
    CbMediumCrew,
    CbHeavyCrew,
}

impl Speaker {
    pub(crate) const ALL: [Self; 60] = {
        use Speaker as S;
        [
            S::SbConscript,
            S::SbEngineer,
            S::SbGuards,
            S::SbShock,
            S::SbPenal,
            S::SbSniper,
            S::SbPartisan,
            S::SbWeaponCrew,
            S::SbArmoredCar,
            S::SbT34Crew,
            S::SbHeavyCrew,
            S::XbGrenadier,
            S::XbPioneer,
            S::XbPanzerGrenadier,
            S::XbOsttruppen,
            S::XbSniper,
            S::XbOfficer,
            S::XbJaeger,
            S::XbMg42Team,
            S::XbMortarTeam,
            S::XbAtCrew,
            S::XbArmoredCar,
            S::XbHalftrack,
            S::XbMediumCrew,
            S::XbHeavyCrew,
            S::AbRiflemen,
            S::AbEngineer,
            S::AbCaptain,
            S::AbLieutenant,
            S::AbMajor,
            S::AbParatrooper,
            S::AbPathfinder,
            S::AbRanger,
            S::AbRearEchelon,
            S::AbDirectCrew,
            S::AbIndirectCrew,
            S::AbLightVehicle,
            S::AbTankCrew,
            S::WbVolks,
            S::WbPioneer,
            S::WbFallschirm,
            S::WbObersoldaten,
            S::WbFusilier,
            S::WbJaeger,
            S::WbOfficer,
            S::WbWeaponCrew,
            S::WbLightVehicle,
            S::WbMediumCrew,
            S::WbHeavyCrew,
            S::CbTommy,
            S::CbSapper,
            S::CbCommando,
            S::CbSniper,
            S::CbMedic,
            S::CbOfficer,
            S::CbDirectCrew,
            S::CbIndirectCrew,
            S::CbLightVehicle,
            S::CbMediumCrew,
            S::CbHeavyCrew,
        ]
    };

    /// This cast's race and speaker code (`<race>_<speaker>`).
    pub(crate) fn code(self) -> &'static str {
        use Speaker as S;
        match self {
            S::SbConscript => "sb_cn2",
            S::SbEngineer => "sb_eng",
            S::SbGuards => "sb_grd",
            S::SbShock => "sb_shk",
            S::SbPenal => "sb_pen",
            S::SbSniper => "sb_sni",
            S::SbPartisan => "sb_par",
            S::SbWeaponCrew => "sb_wpc",
            S::SbArmoredCar => "sb_lvh",
            S::SbT34Crew => "sb_mtk",
            S::SbHeavyCrew => "sb_htk",
            S::XbGrenadier => "xb_gre",
            S::XbPioneer => "xb_pio",
            S::XbPanzerGrenadier => "xb_hpg",
            S::XbOsttruppen => "xb_otr",
            S::XbSniper => "xb_snx",
            S::XbOfficer => "xb_ofc",
            S::XbJaeger => "xb_jgr",
            S::XbMg42Team => "xb_m42",
            S::XbMortarTeam => "xb_mrt",
            S::XbAtCrew => "xb_ant",
            S::XbArmoredCar => "xb_arc",
            S::XbHalftrack => "xb_hft",
            S::XbMediumCrew => "xb_mtk",
            S::XbHeavyCrew => "xb_htk",
            S::AbRiflemen => "ab_r1s",
            S::AbEngineer => "ab_eng",
            S::AbCaptain => "ab_cpt",
            S::AbLieutenant => "ab_l1s",
            S::AbMajor => "ab_maj",
            S::AbParatrooper => "ab_par",
            S::AbPathfinder => "ab_pth",
            S::AbRanger => "ab_rng",
            S::AbRearEchelon => "ab_ret",
            S::AbDirectCrew => "ab_wdc",
            S::AbIndirectCrew => "ab_wic",
            S::AbLightVehicle => "ab_lvh",
            S::AbTankCrew => "ab_mtk",
            S::WbVolks => "wb_vlk",
            S::WbPioneer => "wb_pio",
            S::WbFallschirm => "wb_fal",
            S::WbObersoldaten => "wb_hgd",
            S::WbFusilier => "wb_pfu",
            S::WbJaeger => "wb_jgr",
            S::WbOfficer => "wb_ofc",
            S::WbWeaponCrew => "wb_wpc",
            S::WbLightVehicle => "wb_lvh",
            S::WbMediumCrew => "wb_mtk",
            S::WbHeavyCrew => "wb_htk",
            S::CbTommy => "cb_tom",
            S::CbSapper => "cb_eng",
            S::CbCommando => "cb_com",
            S::CbSniper => "cb_sni",
            S::CbMedic => "cb_med",
            S::CbOfficer => "cb_ofc",
            S::CbDirectCrew => "cb_wdc",
            S::CbIndirectCrew => "cb_wic",
            S::CbLightVehicle => "cb_lvh",
            S::CbMediumCrew => "cb_mtk",
            S::CbHeavyCrew => "cb_htk",
        }
    }

    /// The retail file-name prefix of every clip this cast speaks: its own code, but for the
    /// OKW's Jaegers, whose lines retail files with the Ostheer's.
    pub(crate) fn clip_code(self) -> &'static str {
        match self {
            Speaker::WbJaeger => Speaker::XbJaeger.code(),
            cast => cast.code(),
        }
    }

    /// The army that speaks these lines, from the code's race prefix.
    pub(crate) fn faction(self) -> Faction {
        race_faction(self.code()).expect("speaker code has a race prefix")
    }

    /// A vehicle crew (damage, bail-out and armour lines), not foot soldiers.
    pub(crate) fn is_crew(self) -> bool {
        let c = self.code();
        c.ends_with("_mtk")
            || c.ends_with("_htk")
            || c.ends_with("_lvh")
            || c.ends_with("_arc")
            || c.ends_with("_hft")
    }

    /// Builders: construction, repair and repair-done lines.
    fn is_engineer(self) -> bool {
        matches!(
            self,
            Speaker::SbEngineer
                | Speaker::XbPioneer
                | Speaker::AbEngineer
                | Speaker::AbRearEchelon
                | Speaker::WbPioneer
                | Speaker::CbSapper
        )
    }

    /// Same army, same kind of speaker: the fallback when this cast lacks a line.
    pub(crate) fn base(self) -> Self {
        m38_base_speaker(self.faction(), self.is_crew())
    }

    /// The select / move file tags. The Soviet medium crew records select lines only
    /// for its named tanks; the T-34's are its own.
    fn select_tags(self) -> &'static [&'static str] {
        if self == Speaker::SbT34Crew {
            &["sel_t34"]
        } else {
            &["sel_genge", "sel_gengen"]
        }
    }

    fn order_tags(self) -> &'static [&'static str] {
        if self == Speaker::SbT34Crew {
            &["mov_t34"]
        } else {
            &["mov_genge", "akn_gengen"]
        }
    }
}

/// Army of a retail race prefix (`sb`, `xb`, `ab`, `wb`, `cb`).
fn race_faction(code: &str) -> Option<Faction> {
    match code.get(..3)? {
        "sb_" => Some(Faction::Soviet),
        "xb_" => Some(Faction::Wehrmacht),
        "ab_" => Some(Faction::UsForces),
        "wb_" => Some(Faction::Okw),
        "cb_" => Some(Faction::British),
        _ => None,
    }
}

/// The army's line infantry or main tank crew.
pub(crate) fn m38_base_speaker(faction: Faction, crew: bool) -> Speaker {
    use Speaker as S;
    match (faction, crew) {
        (Faction::Soviet, false) => S::SbConscript,
        (Faction::Soviet, true) => S::SbHeavyCrew,
        (Faction::Wehrmacht, false) => S::XbGrenadier,
        (Faction::Wehrmacht, true) => S::XbMediumCrew,
        (Faction::UsForces, false) => S::AbRiflemen,
        (Faction::UsForces, true) => S::AbTankCrew,
        (Faction::Okw, false) => S::WbVolks,
        (Faction::Okw, true) => S::WbMediumCrew,
        (Faction::British, false) => S::CbTommy,
        (Faction::British, true) => S::CbMediumCrew,
    }
}

/// The army's engineers, who speak the build and repair lines.
fn m38_engineer_speaker(faction: Faction) -> Speaker {
    match faction {
        Faction::Soviet => Speaker::SbEngineer,
        Faction::Wehrmacht => Speaker::XbPioneer,
        Faction::UsForces => Speaker::AbEngineer,
        Faction::Okw => Speaker::WbPioneer,
        Faction::British => Speaker::CbSapper,
    }
}

/// How the Jaeger Light Infantry are named, in a blueprint and in English.
const JAEGER_TOKENS: &[&str] = &["jaeger_light", "jaeger light"];

/// The blueprint `squad`'s voice is picked by: its own, but for a squad fitted with the
/// Jaeger Light Infantry package, which keeps the blueprint it was trained as and speaks as
/// the Jaegers it now is.
pub(crate) fn voice_stem(squad: &Squad) -> &str {
    if squad.commander_upgrades.contains(&poz2_sim::CommanderSquadUpgrade::JaegerG43) {
        "jaeger_light_infantry"
    } else {
        &squad.retail_squad
    }
}

/// Which retail cast speaks for a squad. Always one of `faction`'s own.
pub(crate) fn speaker_for_squad(
    faction: Faction,
    role: SquadRole,
    retail_squad: &str,
    name: &str,
    is_mortar: bool,
) -> Speaker {
    use Speaker as S;
    use SquadRole as R;
    let stem = retail_squad.to_ascii_lowercase();
    let nm = name.to_lowercase();
    let has = |toks: &[&str]| toks.iter().any(|t| stem.contains(t) || nm.contains(t));
    if role.is_vehicle() {
        let light = matches!(role, R::ScoutVehicle | R::Halftrack)
            || has(&[
                "kubel",
                "m20_",
                "dodge",
                "wc51",
                "carrier",
                "aec_",
                "greyhound",
                "puma",
                "sdkfz_222",
                "sdkfz_221",
                "m3a1",
                "scout",
            ]);
        let heavy_common = has(&[
            "kv-1",
            "kv1",
            "kv_1",
            "kv-2",
            "kv_2",
            "kv2",
            "kv-8",
            "kv_8",
            "kv8",
            "is-2",
            "is2",
            "is_2",
            "isu",
            "tiger",
            "elefant",
            "ferdinand",
            "pershing",
            "m26_",
            "churchill",
            "crocodile",
            "avre",
            "comet",
        ]);
        return match faction {
            Faction::Soviet if heavy_common => S::SbHeavyCrew,
            Faction::Soviet if light => S::SbArmoredCar,
            Faction::Soviet => S::SbT34Crew,
            Faction::Wehrmacht if heavy_common || has(&["panther"]) => S::XbHeavyCrew,
            Faction::Wehrmacht
                if role == R::Halftrack
                    || role == R::RocketArtillery
                    || has(&["250", "251", "halftrack", "panzerwerfer"]) =>
            {
                S::XbHalftrack
            }
            Faction::Wehrmacht if light => S::XbArmoredCar,
            Faction::Wehrmacht => S::XbMediumCrew,
            Faction::UsForces if light => S::AbLightVehicle,
            Faction::UsForces => S::AbTankCrew,
            Faction::Okw if heavy_common => S::WbHeavyCrew,
            Faction::Okw if light => S::WbLightVehicle,
            Faction::Okw => S::WbMediumCrew,
            Faction::British if heavy_common => S::CbHeavyCrew,
            Faction::British if light => S::CbLightVehicle,
            Faction::British => S::CbMediumCrew,
        };
    }
    let mortar = is_mortar || role == R::Mortar || has(&["mortar"]);
    let direct_crew = matches!(role, R::MachineGun | R::AtGun);
    match faction {
        Faction::Soviet => {
            if has(&["guard"]) {
                S::SbGuards
            } else if has(&["shock"]) {
                S::SbShock
            } else if has(&["penal"]) {
                S::SbPenal
            } else if role == R::Sniper || has(&["sniper"]) {
                S::SbSniper
            } else if has(&["partisan"]) {
                S::SbPartisan
            } else if role == R::Pioneer || has(&["engineer"]) {
                S::SbEngineer
            } else if mortar || direct_crew {
                S::SbWeaponCrew
            } else {
                S::SbConscript
            }
        }
        Faction::Wehrmacht => {
            if has(&[
                "panzer_grenadier",
                "panzergrenadier",
                "panzer grenadier",
                "stormtrooper",
            ]) {
                S::XbPanzerGrenadier
            } else if has(&["ostruppen", "osttruppen"]) {
                S::XbOsttruppen
            } else if role == R::Sniper || has(&["sniper"]) {
                S::XbSniper
            } else if has(&["officer"]) {
                S::XbOfficer
            } else if has(JAEGER_TOKENS) {
                S::XbJaeger
            } else if role == R::Pioneer || has(&["pioneer"]) {
                S::XbPioneer
            } else if mortar {
                S::XbMortarTeam
            } else if role == R::MachineGun {
                S::XbMg42Team
            } else if role == R::AtGun {
                S::XbAtCrew
            } else {
                S::XbGrenadier
            }
        }
        Faction::UsForces => {
            if has(&["rear_echelon", "rear echelon"]) {
                S::AbRearEchelon
            } else if has(&["paratrooper", "airborne"]) {
                S::AbParatrooper
            } else if has(&["pathfinder"]) {
                S::AbPathfinder
            } else if has(&["ranger"]) {
                S::AbRanger
            } else if has(&["captain"]) {
                S::AbCaptain
            } else if has(&["lieutenant"]) {
                S::AbLieutenant
            } else if has(&["major"]) {
                S::AbMajor
            } else if role == R::Pioneer || has(&["engineer"]) {
                S::AbEngineer
            } else if mortar {
                S::AbIndirectCrew
            } else if direct_crew {
                S::AbDirectCrew
            } else {
                S::AbRiflemen
            }
        }
        Faction::Okw => {
            if has(&["fallschirm"]) {
                S::WbFallschirm
            } else if has(&["obersoldat"]) {
                S::WbObersoldaten
            } else if has(&["fusilier"]) {
                S::WbFusilier
            } else if has(&["officer"]) {
                S::WbOfficer
            } else if has(JAEGER_TOKENS) {
                S::WbJaeger
            } else if role == R::Pioneer || has(&["pioneer"]) {
                S::WbPioneer
            } else if mortar || direct_crew {
                S::WbWeaponCrew
            } else {
                S::WbVolks
            }
        }
        Faction::British => {
            if has(&["commando"]) {
                S::CbCommando
            } else if role == R::Sniper || has(&["sniper"]) {
                S::CbSniper
            } else if has(&["medic"]) {
                S::CbMedic
            } else if has(&["officer", "captain", "lieutenant", "forward_observation"]) {
                S::CbOfficer
            } else if role == R::Pioneer || has(&["sapper", "engineer"]) {
                S::CbSapper
            } else if mortar {
                S::CbIndirectCrew
            } else if direct_crew {
                S::CbDirectCrew
            } else {
                S::CbTommy
            }
        }
    }
}

/// One kind of retail speech line, by its file-name tag.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum VoiceLine {
    Select,
    Order,
    /// `pin_`: "We can not hold long here!" / "Comrade, we need to get out of here!"
    /// Each army has its own takes. Never another army's pin line (BUG-114).
    Pinned,
    /// `ret_`: falling back. Same-army speakers only.
    Retreat,
    /// `sla`: "What do you want?", after a squad is clicked again and again.
    Annoyed,
    /// `wrn_gnd`: "Grenade!"
    Grenade,
    /// Infantry `kil_gengen`: "Man down!" Never `kil_genflm` (#90), which sorts first and was
    /// the Wehrmacht pioneers' only casualty line, whatever had shot them.
    ManDown,
    /// #90: `kil_genflm`: "I'm burning!", for a squad in fire and no other.
    Burning,
    Vet,
    /// `upc_gengen`: "Upgrade complete." Never another kit's line: `upc_` alone also
    /// matched `upc_fltgen` (flamethrower) and `upc_mnsgen` (mine sweeper), the only
    /// upgrade lines the Soviet and Wehrmacht engineers record.
    Upgrade,
    /// `upc_<kit>gen`: the squad names the weapon or kit it just received.
    UpgradeKit(UpgradeKit),
    /// `bdc_gegege_nt`: "Building complete!" Retail `bdc_` is "build complete" for
    /// every object an engineer makes, the object in the next token (`gemi` and
    /// `geat` / `geam` mines, `gebw` wire, `gesb` sandbags, `ge17` 17-pounder, `gefu`
    /// fuel cache...). The bare `bdc_` tag kept the first in archive order, which for
    /// the Soviet engineers is `sb_eng_bdc_geatge` "Mines planted!" and for the
    /// Wehrmacht pioneers `xb_pio_bdc_geamge` "Anti-tank mines in place!". The `_lt_`
    /// takes are the in-combat reading ("Task complete! In contact!").
    BuildDone,
    Capture,
    KillInfantry,
    /// `tgd_genarm`: "Armour down!" Never another vehicle's line: the casts with no
    /// generic armour kill (the T-34 crew, the PaK crew, paratroopers, pathfinders,
    /// British snipers) kept `tgd_genhft` "Half-track destroyed!" or `tgd_genhtk`
    /// for every vehicle they killed.
    KillVehicle,
    /// `tgd_genhft`: a half-track destroyed.
    KillHalftrack,
    /// `ufw_gear`: "Enemy armour! Find cover!", a sighting.
    SpotArmor,
    /// `atk_gear`: "Engage that armour!", the attack order's reply; the sighting
    /// fallback for casts with no `ufw_gear` (the Soviet heavy crew). It sorted ahead
    /// of `ufw_gear` and so played for every sighting.
    EngageArmor,
    GarrisonIn,
    GarrisonOut,
    /// `pwp_genge0` / `pwp_gengen`: picking up a dropped weapon.
    PickupWeapon,
    /// `mcw_gengen`: manning a captured team weapon (the fallback for the three below).
    CrewWeapon,
    /// `mcw_genant`: manning a captured anti-tank gun.
    CrewAtGun,
    /// `mcw_genhmg`: manning a captured machine gun.
    CrewMg,
    /// `mcw_genmtr`: manning a captured mortar.
    CrewMortar,
    /// `rcv_gegege` / `rcv_gengen`: recrewing an abandoned vehicle.
    RecrewVehicle,
    Repairing,
    /// `abc_rpr`: "Sapper, repair's done!" (the British sappers alone record it).
    RepairDone,
    DamagedEngine,
    DamagedGun,
    DamagedOptics,
    DamagedCrew,
    /// `vhd_gegege`: "We're hit!", the fallback for the four above. Never any `vhd_`
    /// line: that kept the first in archive order, an engine line (`vhd_geend2`) for
    /// the Soviet crews, which record no crew or optics line of their own.
    Damaged,
    /// Vehicle-crew `kil`: bailing out of a burning tank.
    Abandon,
    /// M86: `atk_gege00`: the reply to an attack order ("Open fire!"). Attack orders used
    /// to be answered with the move acknowledgement.
    Attack,
    /// M86: `atk_gein00`: told to attack infantry.
    AttackInfantry,
    /// M86: `atm_genge0`: told to attack-move.
    AttackMove,
    /// M86: `cap_genge0` (British: `cap_gegege`): sent to take a point.
    CaptureOrder,
    /// M86: `wrn_artgen`: "Incoming artillery!"
    Artillery,
    /// M86: `wrn_astgen`: "Enemy aircraft!"
    AirStrike,
}

/// A weapon or kit a squad can name when its upgrade lands (`upc_<kit>gen`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum UpgradeKit {
    Flamethrower,
    MineSweeper,
    Ppsh,
    Dp28,
    Ptrs,
    G43,
    Panzerschreck,
    Mg42,
    Stg44,
    Fg42,
    Lmg,
    Thompson,
    HeavyMg,
}

impl UpgradeKit {
    #[cfg(test)]
    pub(crate) const ALL: [Self; 13] = [
        Self::Flamethrower,
        Self::MineSweeper,
        Self::Ppsh,
        Self::Dp28,
        Self::Ptrs,
        Self::G43,
        Self::Panzerschreck,
        Self::Mg42,
        Self::Stg44,
        Self::Fg42,
        Self::Lmg,
        Self::Thompson,
        Self::HeavyMg,
    ];

    /// The retail `upc_` tags that name this kit, per cast.
    fn tags(self) -> &'static [&'static str] {
        match self {
            Self::Flamethrower => &["upc_fltgen", "upc_hflgen"],
            Self::MineSweeper => &["upc_mnsgen", "upc_swpgen"],
            Self::Ppsh => &["upc_ppsgen"],
            Self::Dp28 => &["upc_d28gen"],
            Self::Ptrs => &["upc_atrgen"],
            Self::G43 => &["upc_g43gen"],
            Self::Panzerschreck => &["upc_pzkgen"],
            // Grenadier LMG 42 (`m4l`), or the pintle MG 42 on a tank (`m42`).
            Self::Mg42 => &["upc_m4lgen", "upc_m42gen"],
            Self::Stg44 => &["upc_m44gen"],
            Self::Fg42 => &["upc_fg4gen"],
            Self::Lmg => &["upc_lmggen"],
            Self::Thompson => &["upc_tmpgen"],
            Self::HeavyMg => &["upc_50cgen", "upc_bm2gen", "upc_dskgen"],
        }
    }

    /// The kit a retail upgrade blueprint gives, from its name. `None` for anything
    /// retail records no kit line for (the squad then says the generic line).
    pub(crate) fn from_upgrade(name: &str) -> Option<Self> {
        let n = name.to_ascii_lowercase();
        let has = |toks: &[&str]| toks.iter().any(|t| n.contains(t));
        // Most specific first: `guard_dp-28_lmg_package` is the DP-28, not a BAR.
        Some(if has(&["sweeper"]) {
            Self::MineSweeper
        } else if has(&["flame", "flamm"]) {
            Self::Flamethrower
        } else if has(&["ppsh"]) {
            Self::Ppsh
        } else if has(&["dp-28", "dp28", "dp_28"]) {
            Self::Dp28
        } else if has(&["ptrs"]) {
            Self::Ptrs
        } else if has(&["g43", "g_43"]) {
            Self::G43
        } else if has(&["schreck"]) {
            Self::Panzerschreck
        } else if has(&["mg42", "mg_42", "lmg42", "lmg_42"]) {
            Self::Mg42
        } else if has(&["stg", "mp44", "mp_44"]) {
            Self::Stg44
        } else if has(&["fg42", "fg_42"]) {
            Self::Fg42
        } else if has(&["thompson"]) {
            Self::Thompson
        } else if has(&["50cal", "m2hb", "dshk", "dsk"]) {
            Self::HeavyMg
        } else if has(&["bar_", "m1918", "m1919", "lmg"]) {
            Self::Lmg
        } else {
            return None;
        })
    }
}

impl VoiceLine {
    pub(crate) const ALL: [Self; 52] = {
        use UpgradeKit as K;
        use VoiceLine as L;
        [
            L::Select,
            L::Order,
            L::Pinned,
            L::Retreat,
            L::Annoyed,
            L::Grenade,
            L::ManDown,
            L::Burning,
            L::Vet,
            L::Upgrade,
            L::UpgradeKit(K::Flamethrower),
            L::UpgradeKit(K::MineSweeper),
            L::UpgradeKit(K::Ppsh),
            L::UpgradeKit(K::Dp28),
            L::UpgradeKit(K::Ptrs),
            L::UpgradeKit(K::G43),
            L::UpgradeKit(K::Panzerschreck),
            L::UpgradeKit(K::Mg42),
            L::UpgradeKit(K::Stg44),
            L::UpgradeKit(K::Fg42),
            L::UpgradeKit(K::Lmg),
            L::UpgradeKit(K::Thompson),
            L::UpgradeKit(K::HeavyMg),
            L::BuildDone,
            L::Capture,
            L::KillInfantry,
            L::KillVehicle,
            L::KillHalftrack,
            L::SpotArmor,
            L::EngageArmor,
            L::GarrisonIn,
            L::GarrisonOut,
            L::PickupWeapon,
            L::CrewWeapon,
            L::CrewAtGun,
            L::CrewMg,
            L::CrewMortar,
            L::RecrewVehicle,
            L::Repairing,
            L::RepairDone,
            L::DamagedEngine,
            L::DamagedGun,
            L::DamagedOptics,
            L::DamagedCrew,
            L::Damaged,
            L::Abandon,
            L::Attack,
            L::AttackInfantry,
            L::AttackMove,
            L::CaptureOrder,
            L::Artillery,
            L::AirStrike,
        ]
    };

    /// File tags after `<race>_<speaker>_`, best first. `None` when this cast never
    /// speaks the line (foot soldiers have no damage lines, crews no garrison lines).
    fn tags(self, speaker: Speaker) -> Option<&'static [&'static str]> {
        use VoiceLine as L;
        let crew = speaker.is_crew();
        let tags: &'static [&'static str] = match self {
            L::Select => speaker.select_tags(),
            L::Order => speaker.order_tags(),
            // Never `pin_hmggen` / `pin_genm42` / `pin_gensni`, which name a gun that may not
            // be there (PT-31).
            L::Pinned => &["pin_gengen"],
            L::Retreat => &["ret_"],
            L::Annoyed => &["sla_genge"],
            L::Vet => &["vet_gen"],
            L::Upgrade => &["upc_gengen"],
            L::UpgradeKit(kit) => kit.tags(),
            L::KillInfantry => &["tgd_geninf", "tgd_gengen"],
            L::KillVehicle => &["tgd_genarm"],
            L::KillHalftrack => &["tgd_genhft"],
            L::SpotArmor => &["ufw_gear"],
            L::EngageArmor => &["atk_gear"],
            L::Grenade if !crew => &["wrn_gnd"],
            L::ManDown if !crew => &["kil_gengen"],
            L::Burning if !crew => &["kil_genflm"],
            L::Capture if !crew => &["cpc_"],
            L::GarrisonIn if !crew => &["lod_geblge"],
            L::GarrisonOut if !crew => &["unl_geblge"],
            L::PickupWeapon if !crew => &["pwp_genge0", "pwp_gengen"],
            // `mcw_gen_nt` is the Soviet conscripts' one generic take.
            L::CrewWeapon if !crew => &["mcw_gengen", "mcw_gen_"],
            L::CrewAtGun if !crew => &["mcw_genant"],
            L::CrewMg if !crew => &["mcw_genhmg"],
            L::CrewMortar if !crew => &["mcw_genmtr"],
            // The generic recrew only: `rcv_gehtge` / `rcv_genhtk` name a heavy tank,
            // `rcv_genarm` (first in the sappers' folder) armour in general.
            L::RecrewVehicle if !crew => &["rcv_gegege", "rcv_gengen"],
            L::BuildDone if speaker.is_engineer() => &["bdc_gegege_nt"],
            L::Repairing if speaker.is_engineer() => &["abt_rpr"],
            L::RepairDone if speaker.is_engineer() => &["abc_rpr", "akn_cpl"],
            L::DamagedEngine if crew => &["vhd_geen"],
            // `vhd_geg1d1` is "Gunner wounded!", first in archive order for the
            // Wehrmacht crews; `d3` is the main gun destroyed, `ge` the generic take.
            L::DamagedGun if crew => &["vhd_geg1d3", "vhd_geg1ge"],
            // US, OKW and British crews record vision as `gevs`; the Soviet and
            // Wehrmacht crews as `gelo` ("Crew is blinded!").
            L::DamagedOptics if crew => &["vhd_gevs", "vhd_gelo"],
            // Likewise `gecs` and `gegm` ("Crew is momentarily out of action!").
            L::DamagedCrew if crew => &["vhd_gecs", "vhd_gegm"],
            L::Damaged if crew => &["vhd_gegege"],
            L::Abandon if crew => &["kil_gengen"],
            L::Attack => &["atk_gege00"],
            L::AttackInfantry => &["atk_gein00"],
            L::AttackMove => &["atm_genge0"],
            L::CaptureOrder if !crew => &["cap_genge0", "cap_gegege"],
            L::Artillery => &["wrn_artgen"],
            L::AirStrike => &["wrn_astgen"],
            _ => return None,
        };
        Some(tags)
    }

    /// Clips kept per speaker: a few select / move lines, one of each bark.
    fn cap(self) -> usize {
        match self {
            VoiceLine::Select | VoiceLine::Order | VoiceLine::BuildDone | VoiceLine::Pinned
            | VoiceLine::Retreat | VoiceLine::Attack | VoiceLine::AttackMove
            | VoiceLine::CaptureOrder => 2,
            _ => 1,
        }
    }

    /// The line to try next in the same cast when this one is missing.
    fn fallback(self) -> Option<Self> {
        use VoiceLine as L;
        match self {
            L::DamagedEngine | L::DamagedGun | L::DamagedOptics | L::DamagedCrew => {
                Some(L::Damaged)
            }
            L::KillHalftrack => Some(L::KillVehicle),
            L::KillVehicle => Some(L::KillInfantry),
            L::SpotArmor => Some(L::EngageArmor),
            L::AttackInfantry | L::AttackMove => Some(L::Attack),
            L::UpgradeKit(_) => Some(L::Upgrade),
            L::CrewAtGun | L::CrewMg | L::CrewMortar => Some(L::CrewWeapon),
            L::Burning => Some(L::ManDown),
            _ => None,
        }
    }

    /// The kind of event this line reports, as a retail file tag (`bdc`, `upc`, ...):
    /// what the regression test holds every clip of the pool to.
    #[cfg(test)]
    fn event_tag(self) -> Option<&'static str> {
        use VoiceLine as L;
        Some(match self {
            L::Upgrade | L::UpgradeKit(_) => "upc_",
            L::BuildDone => "bdc_",
            L::PickupWeapon => "pwp_",
            L::CrewWeapon | L::CrewAtGun | L::CrewMg | L::CrewMortar => "mcw_",
            L::RecrewVehicle => "rcv_",
            L::Repairing => "abt_rpr",
            L::Grenade => "wrn_gnd",
            L::Capture => "cpc_",
            L::GarrisonIn => "lod_",
            L::GarrisonOut => "unl_",
            L::Vet => "vet_",
            L::Annoyed => "sla_",
            L::KillInfantry | L::KillVehicle | L::KillHalftrack => "tgd_",
            L::SpotArmor => "ufw_gear",
            L::EngageArmor => "atk_gear",
            L::DamagedEngine | L::DamagedGun | L::DamagedOptics | L::DamagedCrew | L::Damaged => {
                "vhd_"
            }
            L::ManDown | L::Burning | L::Abandon => "kil_",
            L::Pinned => "pin_",
            L::Retreat => "ret_",
            L::Attack => "atk_gege00",
            L::AttackInfantry => "atk_gein00",
            L::AttackMove => "atm_",
            L::CaptureOrder => "cap_",
            L::Artillery => "wrn_art",
            L::AirStrike => "wrn_ast",
            _ => return None,
        })
    }
}

/// Announcer (intelligence officer) lines added by Milestone 38.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum IntelLine {
    /// `fnd_infgen`: "We have lost the squad."
    LostInfantry,
    /// `fnd_gengen`: "We just lost a unit!", the fallback for every loss below.
    LostUnit,
    /// `fnd_armgen`: "We have lost one of our armoured vehicles." (Soviet and
    /// Wehrmacht only; the fallback for the three vehicle classes.)
    LostVehicle,
    /// `fnd_ltkgen` / `fnd_lvhgen`: "Light vehicle destroyed!"
    LostLightVehicle,
    /// `fnd_mtkgen`: "We just lost a medium tank!"
    LostTank,
    /// `fnd_htkgen`: "We just lost a heavy tank."
    LostHeavyTank,
    /// `fnd_wpcgen`: "Gun crew just got wiped out.", the fallback for the three below.
    /// The old pool took any of `wpc` / `hmg` / `mtr` / `ant` and kept the first in
    /// archive order, `fnd_antgen` in every army: an AT gun lost for every machine gun
    /// and mortar.
    LostTeamWeapon,
    /// `fnd_hmggen`: "We have lost a machine gun crew!"
    LostMg,
    /// `fnd_mtrgen`: "A mortar team has been killed!"
    LostMortar,
    /// `fnd_antgen`: "One of our AT guns has been neutralised." (OKW: "Rocket battery
    /// destroyed!", its Raketenwerfer.)
    LostAtGun,
    /// `pop_gengen`: "We cannot afford to supply any more troops!"
    Popcap,
    /// `lsp_gengen`: a strategic point lost.
    PointLost,
    /// `lts_gengen`: a whole territory sector lost.
    SectorLost,
    /// `hqa_gengen`: the headquarters under attack.
    HqAttacked,
    /// `ets_<n>gen`: the enemy is down to `n` victory points.
    EnemyTickets(u16),
    /// `fts_<n>gen`: our own side is down to `n` victory points.
    OwnTickets(u16),
}

impl IntelLine {
    pub(crate) const ALL: [Self; 24] = [
        Self::LostInfantry,
        Self::LostUnit,
        Self::LostVehicle,
        Self::LostLightVehicle,
        Self::LostTank,
        Self::LostHeavyTank,
        Self::LostTeamWeapon,
        Self::LostMg,
        Self::LostMortar,
        Self::LostAtGun,
        Self::Popcap,
        Self::PointLost,
        Self::SectorLost,
        Self::HqAttacked,
        Self::EnemyTickets(300),
        Self::EnemyTickets(200),
        Self::EnemyTickets(100),
        Self::EnemyTickets(50),
        Self::EnemyTickets(25),
        Self::OwnTickets(300),
        Self::OwnTickets(200),
        Self::OwnTickets(100),
        Self::OwnTickets(50),
        Self::OwnTickets(25),
    ];

    fn tags(self) -> &'static [&'static str] {
        match self {
            Self::LostInfantry => &["fnd_infgen"],
            Self::LostUnit => &["fnd_gengen"],
            Self::LostVehicle => &["fnd_armgen"],
            Self::LostLightVehicle => &["fnd_ltkgen", "fnd_lvhgen"],
            Self::LostTank => &["fnd_mtkgen"],
            Self::LostHeavyTank => &["fnd_htkgen"],
            Self::LostTeamWeapon => &["fnd_wpcgen"],
            Self::LostMg => &["fnd_hmggen"],
            Self::LostMortar => &["fnd_mtrgen"],
            Self::LostAtGun => &["fnd_antgen"],
            Self::Popcap => &["pop_gengen"],
            Self::PointLost => &["lsp_gengen"],
            Self::SectorLost => &["lts_gengen"],
            Self::HqAttacked => &["hqa_gengen"],
            Self::EnemyTickets(300) => &["ets_300gen"],
            Self::EnemyTickets(200) => &["ets_200gen"],
            Self::EnemyTickets(100) => &["ets_100gen"],
            Self::EnemyTickets(50) => &["ets_050gen"],
            Self::EnemyTickets(25) => &["ets_025gen"],
            Self::OwnTickets(300) => &["fts_300gen"],
            Self::OwnTickets(200) => &["fts_200gen"],
            Self::OwnTickets(100) => &["fts_100gen"],
            Self::OwnTickets(50) => &["fts_050gen"],
            Self::OwnTickets(25) => &["fts_025gen"],
            Self::EnemyTickets(_) | Self::OwnTickets(_) => &[],
        }
    }

    /// The line to try next in the same army when this one is missing.
    fn fallback(self) -> Option<Self> {
        match self {
            Self::LostLightVehicle | Self::LostTank | Self::LostHeavyTank => {
                Some(Self::LostVehicle)
            }
            Self::LostMg | Self::LostMortar | Self::LostAtGun => Some(Self::LostTeamWeapon),
            Self::LostVehicle | Self::LostTeamWeapon => Some(Self::LostUnit),
            Self::LostUnit => Some(Self::LostInfantry),
            Self::SectorLost => Some(Self::PointLost),
            Self::LostInfantry
            | Self::Popcap
            | Self::PointLost
            | Self::HqAttacked
            | Self::EnemyTickets(_)
            | Self::OwnTickets(_) => None,
        }
    }

    /// The loss line for a wiped squad of `role` named `name`.
    pub(crate) fn for_loss(role: SquadRole, name: &str) -> Self {
        match role {
            SquadRole::MachineGun => Self::LostMg,
            SquadRole::Mortar => Self::LostMortar,
            SquadRole::AtGun => Self::LostAtGun,
            SquadRole::ScoutVehicle | SquadRole::Halftrack => Self::LostLightVehicle,
            r if r.is_vehicle() && heavy_tank_name(name) => Self::LostHeavyTank,
            r if r.is_vehicle() => Self::LostTank,
            _ => Self::LostInfantry,
        }
    }
}

/// A heavy tank by its display name (KV, IS, Tiger, Panther, Pershing, Churchill...).
fn heavy_tank_name(name: &str) -> bool {
    const HEAVY: &[&str] = &[
        "kv-",
        "kv1",
        "kv2",
        "kv8",
        "is-2",
        "is2",
        "isu",
        "tiger",
        "elefant",
        "ferdinand",
        "panther",
        "pershing",
        "m26",
        "churchill",
        "comet",
    ];
    let n = name.to_ascii_lowercase();
    HEAVY.iter().any(|t| n.contains(t))
}

/// Retail takes filed under the wrong event, found by transcribing the live archives:
/// never kept for any pool.
const MISFILED_SPEECH: [&str; 4] = [
    // "A gun carrier just got knocked out." / "...destroyed our self-propelled
    // artillery!", filed as the US heavy-tank loss.
    "ab_int_fnd_htkgen_nt_s_11062686",
    "ab_int_fnd_htkgen_nt_s_11062687",
    // "Inside. Have the men cover off on those windows.", filed as the US captain
    // leaving a building (with its `_a` copy).
    "ab_cpt_unl_geblge_nt_s_11059653",
    // "I think that was a hit!", filed as the Soviet heavy crew bailing out.
    "sb_htk_kil_gengen_lt_m_11011598",
];

/// #90: generic crew bail-outs (`kil_gengen`) whose words say the hull is on fire, by the text
/// retail's string file holds under each clip's id. The simulation names no cause for a
/// bail-out, so they are kept out; the live test reads the same text.
const BURNING_BAILOUTS: [&str; 15] = [
    "xb_mtk_kil_gengen_lt_s_11026798",
    "sb_lvh_kil_gengen_lt_s_11012373",
    "sb_htk_kil_gengen_lt_s_11011580",
    "sb_htk_kil_gengen_lt_s_11011584",
    "sb_mtk_kil_gengen_lt_s_11010195",
    "sb_mtk_kil_gengen_lt_s_11010199",
    "ab_lvh_kil_gengen_lt_s_11060061",
    "ab_lvh_kil_gengen_lt_s_11060064",
    "ab_lvh_kil_gengen_lt_s_11060065",
    "ab_lvh_kil_gengen_lt_s_11060066",
    "ab_mtk_kil_gengen_lt_s_11061759",
    "ab_mtk_kil_gengen_lt_s_11061762",
    "ab_mtk_kil_gengen_lt_s_11061763",
    "wb_htk_kil_gengen_lt_s_11062075",
    "wb_htk_kil_gengen_lt_s_11062077",
];

/// The intelligence officer of each army (`sb_int`, `xb_gan`, ...).
fn intel_code(faction: Faction) -> &'static str {
    match faction {
        Faction::Soviet => "sb_int",
        Faction::Wehrmacht => "xb_gan",
        Faction::UsForces => "ab_int",
        Faction::Okw => "wb_int",
        Faction::British => "cb_int",
    }
}

/// Generic soldiers' battle chatter with the `cas` ("Medic!") lines: every retail voice
/// that records one. The British record none; for US and OKW infantry, who record no
/// `kil_gen` "man down" line of their own, these are the only casualty calls.
const CASUALTY_CODES: [(&str, Faction); 17] = [
    ("sb_gs1", Faction::Soviet),
    ("sb_gs2", Faction::Soviet),
    ("sb_gs3", Faction::Soviet),
    ("sb_gs4", Faction::Soviet),
    ("xb_xs1", Faction::Wehrmacht),
    ("xb_xs2", Faction::Wehrmacht),
    ("xb_xs3", Faction::Wehrmacht),
    ("xb_xs4", Faction::Wehrmacht),
    ("ab_as1", Faction::UsForces),
    ("ab_as2", Faction::UsForces),
    ("ab_as3", Faction::UsForces),
    ("ab_as4", Faction::UsForces),
    ("wb_ws1", Faction::Okw),
    ("wb_ws2", Faction::Okw),
    ("wb_ws3", Faction::Okw),
    ("wb_ws4", Faction::Okw),
    ("wb_ws5", Faction::Okw),
];

/// Retail speech roots the gameplay casts live under (not the campaign).
fn gameplay_speech_path(p: &str) -> bool {
    p.starts_with("data/sound/wav/speech/gameplay/")
        || p.starts_with("data/sound/wav/speech/xp1/gameplay/")
        || p.starts_with("data/sound/wav/speech/xp2/gameplay")
}

/// Select / move lines naming a weapon or a winter variant are not generic barks.
fn m38_banned_bark(rest: &str) -> bool {
    const BAD: &[&str] = &["_nw_", "_gengep", "_genc0", "_gencs", "_gencw", "_cplgen"];
    BAD.iter().any(|t| rest.contains(t))
}

/// Per-weapon report banks (M38). Each is one retail fire bank; several stems share one.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum WeaponSound {
    Ac20Scout,
    Ac20Luchs,
    Ac20Polsten,
    Gun37Us,
    Gun37Ostwind,
    Gun45,
    Gun76T34,
    Gun76Kv1,
    Gun76Su76,
    Gun85T34,
    Gun85Su85,
    Gun75Pz4,
    Gun75Okw,
    Gun75Stug,
    Gun75Panther,
    Gun75Sherman,
    Gun76Sherman,
    Gun76M10,
    Gun75Cromwell,
    Gun57Pack,
    Gun75Scott,
    Gun75LeIg,
    /// The Firefly and 17-pounder (`british_75mm_fire_`, the legacy British cannon).
    Gun17Firefly,
    Gun88Tiger,
    /// The King Tiger's KwK 43 (the legacy OKW cannon).
    Gun88KingTiger,
    Gun88Elefant,
    Gun128Jagdtiger,
    Gun122Is2,
    Gun152Isu,
    /// The M36 Jackson (`sherman_75mm_fire_`, the legacy US cannon).
    Gun90M36,
    Gun105Sherman,
    How152Ml20,
    How203B4,
    How105German,
    How105Priest,
    How25Pdr,
    Mortar150Brummbar,
    Mortar380Sturmtiger,
    MortarAvre,
    Bar,
    Bren,
    Dp28,
    Lmg42,
    Mg34,
    M1919,
    Dshk,
    M2hb,
    /// Issue #86: the M17 Quad .50 of the M5 half-track (`vehicle_quad_50cal_fire.bsc`).
    Quad50,
    Vickers,
    /// M62: the Vickers K (`uk_vickers_k_lmg_fire.bsc`, `vehicle_vickers_lmg_fire.bsc`):
    /// the infantry LMG and the tank pintle, not the Vickers HMG's water-cooled loop.
    VickersK,
    /// M62: `vehicle_30cal_fire.bsc` (`m1917_30_cal_fire_lp`): every US and British tank's
    /// coaxial and hull .30 cal.
    Vehicle30Cal,
    Maxim,
    Fg42,
    Stg44,
    Mp40,
    Thompson,
    Sten,
    GreaseGun,
    Ppsh,
    Carbine,
    Svt,
    G43,
    Kar98,
    Mosin,
    Garand,
    Enfield,
    EnfieldSniper,
    SniperMosin,
    Ptrs,
    Boys,
    Bazooka,
    Panzerschreck,
    Piat,
    Panzerfaust,
    /// Flame halftracks, tank destroyers and tanks (`flame_roar`).
    FlameVehicle,
    /// The Crocodile and the Wasp.
    FlameCroc,
    /// Any flamethrower carried on the back.
    FlamePack,
    AtGrenade,
    FragGrenade,
    BundleGrenade,
    Satchel,
    Mine,
    /// M62: the mortar tubes' own fire banks (`data/sound/weapons/mortars/...`).
    /// Soviet HM-38 120 mm (`m1938_120mm_mortar_fire.bsc`).
    Mortar120,
    /// Soviet PM-41 82 mm, also the USF M1 81 mm (`pm41_82mm_mortar_fire.bsc`).
    Mortar82,
    /// Ostheer and OKW GrW 34 (`granatwerfer_34_mortar_fire.bsc`).
    MortarGrw34,
    /// British 3-inch, team and pit (`uk_3_inch_mortar_fire.bsc`).
    Mortar3Inch,
}

/// How a weapon sounds and sits in the mix: its family decides the gain, the clock and
/// whether it is a sustained burst.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum WeaponFamily {
    Autocannon,
    LightGun,
    MediumGun,
    HeavyGun,
    DemolitionGun,
    Lmg,
    Hmg,
    VehicleMg,
    Smg,
    Rifle,
    Sniper,
    AtRifle,
    Launcher,
    Flame,
    Explosive,
    /// M62: a mortar tube's launch thump.
    Mortar,
}

impl WeaponFamily {
    /// Close-range gain inside the M30 bands: cannons 0.75-0.92 (the autocannon just
    /// under them), small arms 0.48-0.65, never over the announcer.
    pub(crate) fn gain(self) -> f32 {
        match self {
            Self::Autocannon => MIX_AUTOCANNON_GAIN,
            Self::LightGun => MIX_LIGHT_GUN_GAIN,
            Self::MediumGun => MIX_TANK_CANNON_GAIN,
            Self::HeavyGun => MIX_HEAVY_GUN_GAIN,
            Self::DemolitionGun => MIX_DEMOLITION_GUN_GAIN,
            Self::Lmg => MIX_LMG_GAIN,
            Self::Hmg => MIX_TEAM_HMG_GAIN,
            Self::VehicleMg => MIX_COAX_GAIN,
            Self::Smg => RIFLE_GAIN + MIX_SMG_LIFT,
            Self::Rifle => RIFLE_GAIN,
            Self::Sniper => SNIPER_CRACK_GAIN,
            Self::AtRifle => MIX_PTRS_GAIN,
            Self::Launcher => MIX_LAUNCHER_GAIN,
            Self::Flame => MIX_FLAME_GAIN,
            Self::Explosive => MIX_EXPLOSION_GAIN,
            Self::Mortar => MIX_MORTAR_LAUNCH_GAIN,
        }
    }

    /// A sustained fire loop gated per gun, not a single report.
    pub(crate) fn is_burst(self) -> bool {
        matches!(
            self,
            Self::Lmg | Self::Hmg | Self::VehicleMg | Self::Smg | Self::Flame
        )
    }

    pub(crate) fn is_cannon(self) -> bool {
        matches!(
            self,
            Self::Autocannon
                | Self::LightGun
                | Self::MediumGun
                | Self::HeavyGun
                | Self::DemolitionGun
        )
    }

    /// How far the report carries (M47): the sniper crack reaches ~125 m; guns, AT
    /// rifles, launchers, thrown AT charges and (BUG-231) the team HMGs are Medium;
    /// small arms, squad and vehicle MGs and flamers are Near.
    pub(crate) fn range(self) -> SoundRange {
        if self == Self::Sniper {
            SoundRange::SniperCrack
        } else if self.is_cannon()
            || matches!(
                self,
                Self::AtRifle | Self::Launcher | Self::Explosive | Self::Mortar | Self::Hmg
            )
        {
            SoundRange::Medium
        } else {
            SoundRange::Near
        }
    }
}

/// M62: a mortar's launch thump, level with the grenade-path mortar launch.
pub(crate) const MIX_MORTAR_LAUNCH_GAIN: f32 = 0.58;
/// M62: seconds one mortar tube holds before it can thump again (the pit fires every 3.4 s).
const MORTAR_TUBE_GATE: f32 = 1.2;
/// 20 mm autocannon bursts: just under the cannon band.
pub(crate) const MIX_AUTOCANNON_GAIN: f32 = 0.70;
/// 37-57 mm guns.
pub(crate) const MIX_LIGHT_GUN_GAIN: f32 = 0.78;
/// 85-152 mm tank and assault guns.
pub(crate) const MIX_HEAVY_GUN_GAIN: f32 = 0.90;
/// Brummbär, Sturmtiger and AVRE demolition guns: the top of the cannon band.
pub(crate) const MIX_DEMOLITION_GUN_GAIN: f32 = 0.92;
/// Squad light machine guns (BAR, Bren, DP-28, LMG 42).
pub(crate) const MIX_LMG_GAIN: f32 = 0.60;
/// Bazooka, Panzerschreck, PIAT and Panzerfaust launches.
pub(crate) const MIX_LAUNCHER_GAIN: f32 = 0.72;
/// Flamethrower jets.
pub(crate) const MIX_FLAME_GAIN: f32 = 0.60;
/// An AT grenade or rocket striking armour.
pub(crate) const MIX_AT_IMPACT_GAIN: f32 = 0.80;
/// A mine or satchel charge going off.
pub(crate) const MIX_MINE_GAIN: f32 = 0.92;
/// Turret traverse whine, track creak and construction foley near the camera.
pub(crate) const MIX_FOLEY_GAIN: f32 = 0.34;

/// One weapon's report: the bank it plays and how.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct WeaponRoute {
    pub(crate) sound: WeaponSound,
    pub(crate) family: WeaponFamily,
}

/// The retail report for a weapon blueprint stem. `retail_squad` splits the T-34 and
/// the KV-1, which share `t34_kv1_m1940_f-34_76mm_mp`; `faction` picks the OKW body
/// for the shared Panzer IV gun. `None` for pistols and unknown stems (the legacy pools
/// play instead).
pub(crate) fn weapon_route_for_stem(
    stem: &str,
    faction: Faction,
    retail_squad: &str,
) -> Option<WeaponRoute> {
    use WeaponFamily as F;
    use WeaponSound as W;
    let s = stem.to_ascii_lowercase();
    if s.is_empty() {
        return None;
    }
    let has = |toks: &[&str]| toks.iter().any(|t| s.contains(t));
    let r = |sound, family| Some(WeaponRoute { sound, family });
    let squad = retail_squad.to_ascii_lowercase();
    // M62: a calibre is digits then `mm` (`75mm`). A bare `mm` also matched `brummbar`,
    // which made the Brummbar's pintle MG42 fire the 150 mm demolition gun.
    let calibre = s
        .as_bytes()
        .windows(3)
        .any(|w| w[0].is_ascii_digit() && &w[1..] == b"mm");
    // Vehicle machine guns first: their stems also name the tank (`tiger`, `panther`).
    let vehicle_mg = (has(&[
        "coax",
        "_hull",
        "hull_",
        "pintle",
        "turret_mounted",
        "_mounted",
    ]) && !has(&["flamethrower", "howitzer"])
        && !calibre)
        || has(&[
            "vickers_k_mount",
            "dshk_38_pintle",
            "sexton_mounted_machinegun",
        ]);
    if vehicle_mg {
        let sound = if has(&["dshk"]) {
            W::Dshk
        } else if has(&["m2hb", "50cal", "50_cal"]) {
            W::M2hb
        } else if has(&["m1919", "30cal", "30_cal"]) {
            // Retail `vehicle_30cal_fire.bsc` (Stuart, Sherman, Greyhound).
            W::Vehicle30Cal
        } else if has(&["vickers_k"]) {
            // `pintle_vickers_k_lmg.rgo` fires `vehicle_vickers_lmg_fire.bsc`.
            W::VickersK
        } else if has(&["vickers"]) {
            W::Vickers
        } else if has(&["mg42"]) {
            W::Lmg42
        } else if has(&["mg34"]) {
            W::Mg34
        } else {
            match faction {
                Faction::Soviet => W::Dp28,
                Faction::Wehrmacht | Faction::Okw => W::Mg34,
                // M62: every US and British tank's coaxial and hull MG is
                // `vehicle_30cal_fire.bsc` in its art (Cromwell, Churchill, Comet,
                // Firefly, Valentine, AEC); the British ones played the Vickers HMG.
                Faction::UsForces | Faction::British => W::Vehicle30Cal,
            }
        };
        return r(sound, F::VehicleMg);
    }
    // The Sturmtiger's 380 mm rocket mortar is a demolition gun, not a salvo.
    if has(&["sturmtiger", "380mm"]) {
        return r(W::Mortar380Sturmtiger, F::DemolitionGun);
    }
    // M62: mortar tubes fire their own retail banks. `hm_38_120mm_mortar_mp` matched the
    // `20mm` autocannon below and fired the Luchs's 20 mm burst. Tank smoke launchers
    // (`sherman_m3_2inch_mortar_smoke`) and the AVRE spigot stay with their tanks.
    if has(&["mortar"]) && !has(&["2inch", "spigot", "_cover", "sherman", "valentine"]) {
        let sound = if has(&["120mm", "hm_38"]) {
            W::Mortar120
        } else if has(&["grw34"]) && has(&["halftrack"]) {
            // The Sd.Kfz. 250/7's art (`sdkfz_250.rgo`) fires `m1938_120mm_mortar_fire`.
            W::Mortar120
        } else if has(&["grw34", "granatwerfer"]) {
            W::MortarGrw34
        } else if has(&["3_inch", "3inch"]) {
            W::Mortar3Inch
        } else if has(&["pm41", "82mm", "81mm", "60mm"]) {
            W::Mortar82
        } else {
            match faction {
                Faction::Soviet | Faction::UsForces => W::Mortar82,
                Faction::Wehrmacht | Faction::Okw => W::MortarGrw34,
                Faction::British => W::Mortar3Inch,
            }
        };
        return r(sound, F::Mortar);
    }
    // Rocket salvos keep the M21 launch whoosh; Molotovs and incendiaries their glass.
    if has(&["rocket", "molotov", "fire_grenade", "no77"]) {
        return None;
    }
    // Flame.
    if has(&["flamethrower", "flammenwerfer", "roks", "ato-41"]) {
        let sound = if has(&["churchill", "croc", "ronson", "universal_carrier"]) {
            W::FlameCroc
        } else if has(&["ato-41", "kv8", "kv-8", "halftrack", "hetzer"]) {
            // `kv1_heavy_tank.rgo`, `halftrack.rgo` and `hetzer.rgo` fire `halftrack_flamethrower_fire.bsc`.
            W::FlameVehicle
        } else {
            W::FlamePack
        };
        return r(sound, F::Flame);
    }
    // Hand-held anti-tank.
    if has(&["bazooka"]) {
        return r(W::Bazooka, F::Launcher);
    }
    if has(&["panzerschreck"]) {
        return r(W::Panzerschreck, F::Launcher);
    }
    if has(&["piat"]) {
        return r(W::Piat, F::Launcher);
    }
    if has(&["panzerfaust"]) {
        return r(W::Panzerfaust, F::Launcher);
    }
    // British sniper squads fire `boys_at_rifle_sniper_mp`. The crack players hear
    // is the scoped Lee-Enfield, not the Boys anti-tank report. A plain Boys
    // (`boys_at_rifle_mp`, the tank-hunter section) stays an AT rifle.
    if has(&["boys_at"]) && has(&["sniper"]) {
        return r(W::EnfieldSniper, F::Sniper);
    }
    if has(&["boys_at"]) {
        return r(W::Boys, F::AtRifle);
    }
    if has(&["ptrs", "panzerbusche"]) {
        return r(W::Ptrs, F::AtRifle);
    }
    // 20 mm autocannons (and the Centaur's twin Polsten loop).
    if has(&["polsten"]) {
        return r(W::Ac20Polsten, F::Autocannon);
    }
    if has(&["sdkfz_222", "222_kwk"]) {
        return r(W::Ac20Scout, F::Autocannon);
    }
    if (has(&["20mm"]) && !has(&["120mm"])) || has(&["vya-23"]) {
        return r(W::Ac20Luchs, F::Autocannon);
    }
    // Explosives thrown or placed (before `mk2`/`grenade` match the frag).
    if has(&["satchel"]) {
        return r(W::Satchel, F::Explosive);
    }
    if has(&[
        "anti_tank_grenade",
        "antitank_rifle_grenade",
        "rpg_43",
        "rpg_40",
        "panzerwurf",
    ]) {
        return r(W::AtGrenade, F::Explosive);
    }
    if has(&["bundled", "bundle"]) {
        return r(W::BundleGrenade, F::Explosive);
    }
    if has(&["_mine", "mine_", "teller", "tm-35", "riegel"]) || s.ends_with("mine") {
        return r(W::Mine, F::Explosive);
    }
    if has(&[
        "grenade",
        "stielgranate",
        "eihandgranate",
        "rg_42",
        "rgd_33",
        "mk2_",
        "shrapnel",
    ]) || s == "mk2"
        || s.starts_with("mk2")
    {
        return r(W::FragGrenade, F::Explosive);
    }
    // Demolition guns.
    if has(&["brummbar"]) {
        return r(W::Mortar150Brummbar, F::DemolitionGun);
    }
    if has(&["spigot"]) {
        return r(W::MortarAvre, F::DemolitionGun);
    }
    // Heavy guns and howitzers.
    if has(&["128mm", "pak_44"]) {
        return r(W::Gun128Jagdtiger, F::HeavyGun);
    }
    if has(&["kwk43", "king_tiger"]) {
        return r(W::Gun88KingTiger, F::HeavyGun);
    }
    if has(&["elefant"]) {
        return r(W::Gun88Elefant, F::HeavyGun);
    }
    if has(&["88mm"]) {
        return r(W::Gun88Tiger, F::HeavyGun);
    }
    if has(&["isu152", "ml-20s"]) {
        return r(W::Gun152Isu, F::HeavyGun);
    }
    if has(&["122mm", "d25t"]) {
        return r(W::Gun122Is2, F::HeavyGun);
    }
    if has(&["203mm", "b-4", "b4_203"]) {
        return r(W::How203B4, F::HeavyGun);
    }
    if has(&["152mm", "m-30"]) {
        return r(W::How152Ml20, F::HeavyGun);
    }
    if has(&["priest", "m2a1_105mm"]) {
        return r(W::How105Priest, F::HeavyGun);
    }
    if has(&["howitzer_105mm", "offmap_105mm"]) {
        return r(W::How105German, F::HeavyGun);
    }
    if has(&["25lb", "25_pounder"]) {
        return r(W::How25Pdr, F::HeavyGun);
    }
    if has(&["90mm"]) && has(&["m26", "pershing"]) {
        return r(W::Gun105Sherman, F::HeavyGun);
    }
    if has(&["90mm"]) {
        return r(W::Gun90M36, F::HeavyGun);
    }
    if has(&["105mm"]) {
        return r(W::Gun105Sherman, F::HeavyGun);
    }
    if has(&["85mm"]) {
        let sound = if has(&["su85", "d5t"]) {
            W::Gun85Su85
        } else {
            W::Gun85T34
        };
        return r(sound, F::HeavyGun);
    }
    // Medium guns.
    if has(&["f-34", "t34_76mm"]) {
        let kv = ["kv-1", "kv1", "kv_1"].iter().any(|t| squad.contains(t));
        return r(if kv { W::Gun76Kv1 } else { W::Gun76T34 }, F::MediumGun);
    }
    if has(&["su76", "zis-3", "zis3"]) {
        return r(W::Gun76Su76, F::MediumGun);
    }
    if has(&["3inch", "m10_"]) {
        return r(W::Gun76M10, F::MediumGun);
    }
    if has(&["easy8", "sherman_m1_76mm", "comet", "77mm"]) {
        return r(W::Gun76Sherman, F::MediumGun);
    }
    if has(&["firefly", "17p", "17_pounder"]) {
        return r(W::Gun17Firefly, F::MediumGun);
    }
    // M62: `churchill.rgo` fires `uk_churchill_75mm_fire.bsc`, the Sherman 75 mm body
    // and crack, not `british_churchill_fire` (the Comet's and AEC ability's layer).
    if has(&["churchill"]) {
        return r(W::Gun75Sherman, F::MediumGun);
    }
    if has(&["sherman"]) {
        return r(W::Gun75Sherman, F::MediumGun);
    }
    if has(&["cromwell", "valentine"]) {
        return r(W::Gun75Cromwell, F::MediumGun);
    }
    if has(&["le_ig_18"]) {
        return r(W::Gun75LeIg, F::MediumGun);
    }
    if has(&["m8a1_hmc"]) {
        return r(W::Gun75Scott, F::MediumGun);
    }
    if has(&["pack_howitzer", "aec_75mm"]) {
        return r(W::Gun57Pack, F::LightGun);
    }
    if has(&["panther", "kwk42"]) {
        return r(W::Gun75Panther, F::MediumGun);
    }
    // M62: `jagdpanzer_iv_sdkfz_162.rgo` fires `wg_jagdpanzer_iv_7_5_cm_pak42_fire.bsc`,
    // the Ostheer Panzer IV body, not the OKW medium cannon.
    if has(&["jagdpanzer"]) {
        return r(W::Gun75Pz4, F::MediumGun);
    }
    if has(&["stug"]) {
        return r(W::Gun75Stug, F::MediumGun);
    }
    if has(&["75mm", "kwk40", "pak_42", "pak_39", "pak40"]) {
        let sound = if faction == Faction::Okw {
            W::Gun75Okw
        } else {
            W::Gun75Pz4
        };
        return r(sound, F::MediumGun);
    }
    // Light guns.
    if has(&["45mm"]) {
        return r(W::Gun45, F::LightGun);
    }
    // M62: `m8_greyhound.rgo` fires `aef_m8_37mm_fire.bsc`, the Ostwind 37 mm clips,
    // not the Stuart's.
    if has(&["ostwind", "flak_43_37mm", "stuka_37mm"]) || (has(&["m8_greyhound"]) && has(&["37mm"])) {
        return r(W::Gun37Ostwind, F::LightGun);
    }
    if has(&["37mm", "50mm", "5cm", "kwk39", "57mm"]) {
        return r(W::Gun37Us, F::LightGun);
    }
    // A machine-gun crew's own rifle (`mg34_kar_98k_rifle_mp`) is a rifle.
    if has(&["kar_98", "kar98"]) {
        return r(W::Kar98, F::Rifle);
    }
    // Infantry machine guns.
    if has(&["bar_30_06", "m1918"]) {
        return r(W::Bar, F::Lmg);
    }
    if has(&["bren"]) {
        return r(W::Bren, F::Lmg);
    }
    if has(&["dp-28", "dp_28"]) {
        return r(W::Dp28, F::Lmg);
    }
    if has(&["mg42lmg", "lmg_setup_mg42", "partisan_mg42"]) {
        return r(W::Lmg42, F::Lmg);
    }
    if has(&["mg34_lmg"]) {
        return r(W::Mg34, F::Lmg);
    }
    if has(&["m1919a6", "30cal_lmg"]) {
        return r(W::M1919, F::Lmg);
    }
    if has(&["vickers_k"]) {
        return r(W::VickersK, F::Lmg);
    }
    if has(&["dshk"]) {
        return r(W::Dshk, F::Hmg);
    }
    if has(&["quad_50_cal"]) {
        return r(W::Quad50, F::Hmg);
    }
    if has(&["m2hb", "50cal"]) {
        return r(W::M2hb, F::Hmg);
    }
    if has(&["m1919", "m1917", "30cal"]) {
        return r(W::M1919, F::Hmg);
    }
    if has(&["vickers"]) {
        return r(W::Vickers, F::Hmg);
    }
    if has(&["maxim"]) {
        return r(W::Maxim, F::Hmg);
    }
    if has(&["mg34"]) {
        return r(W::Mg34, F::Hmg);
    }
    if has(&["mg42"]) {
        return r(W::Lmg42, F::Hmg);
    }
    // Assault rifles and SMGs.
    if has(&["fg_42", "fg42", "gewehr_42"]) {
        return r(W::Fg42, F::Smg);
    }
    if has(&["mp44", "stg44", "vampir"]) {
        return r(W::Stg44, F::Smg);
    }
    if has(&["mp40"]) {
        return r(W::Mp40, F::Smg);
    }
    if has(&["thompson"]) {
        return r(W::Thompson, F::Smg);
    }
    if has(&["sten"]) {
        return r(W::Sten, F::Smg);
    }
    if has(&["grease_gun"]) {
        return r(W::GreaseGun, F::Smg);
    }
    if has(&["ppsh"]) {
        return r(W::Ppsh, F::Smg);
    }
    // Rifles.
    if has(&["g43"]) {
        let family = if has(&["sniper"]) {
            F::Sniper
        } else {
            F::Rifle
        };
        return r(W::G43, family);
    }
    if has(&["svt"]) {
        return r(W::Svt, F::Rifle);
    }
    if has(&["carbine"]) {
        return r(W::Carbine, F::Rifle);
    }
    if has(&["scoped_lee_enfield", "sniper_lee_enfield"]) {
        return r(W::EnfieldSniper, F::Sniper);
    }
    if has(&["enfield"]) {
        return r(W::Enfield, F::Rifle);
    }
    if has(&["springfield", "garand_scope"]) {
        return r(W::SniperMosin, F::Sniper);
    }
    if has(&["garand"]) {
        return r(W::Garand, F::Rifle);
    }
    if has(&["mosin", "m9130"]) {
        if has(&["sniper"]) {
            return r(W::SniperMosin, F::Sniper);
        }
        return r(W::Mosin, F::Rifle);
    }
    None
}

/// Retail clip prefixes (under `data/sound/wav/`) of each new weapon bank, and how many
/// to keep. Banks already loaded by earlier milestones are not loaded twice.
const WEAPON_PREFIXES: [(WeaponSound, &str, usize); 61] = {
    use WeaponSound as W;
    [
        (
            W::Ac20Scout,
            "weapons/cannon/german/sfx_scout222_20mm_fire_f1_",
            2,
        ),
        (
            W::Ac20Luchs,
            "weapons/cannon/west_german/sfx_wg_20mm_luchs_sdkfz_123_fire_body_v5_",
            2,
        ),
        (
            W::Ac20Polsten,
            "weapons/cannon/british/polsen_20mm_125ms_fire_lp_",
            2,
        ),
        (
            W::Gun37Us,
            "weapons/cannon/aef/sfx_aef_37mm_stuart_fire_body_v3_",
            2,
        ),
        (
            W::Gun37Ostwind,
            "weapons/cannon/german/sfx_ostwind_37mm_fire_v4_",
            2,
        ),
        (W::Gun45, "weapons/cannon/soviet/sfx_m1942_45mm_fire_f1_", 2),
        (
            W::Gun76T34,
            "weapons/cannon/soviet/sfx_t34_76mm_fire_n2_",
            2,
        ),
        (W::Gun76Kv1, "weapons/cannon/soviet/sfx_kv1_76mm_fire_", 2),
        (W::Gun76Su76, "weapons/cannon/soviet/sfx_su76_76mm_fire_", 2),
        (
            W::Gun85T34,
            "weapons/cannon/soviet/sfx_t34_85mm_fire_f1_",
            2,
        ),
        (
            W::Gun85Su85,
            "weapons/cannon/soviet/sfx_su85_85mm_fire_f1_",
            2,
        ),
        (
            W::Gun75Pz4,
            "weapons/cannon/german/sfx_panzeriv_75mm_fire_f1_",
            2,
        ),
        (
            W::Gun75Okw,
            "weapons/cannon/west_german/sfx_wg_cannon_medium_fire_body_v3_",
            2,
        ),
        (
            W::Gun75Stug,
            "weapons/cannon/german/sfx_stugiii_75mm_fire_n1_",
            2,
        ),
        (
            W::Gun75Panther,
            "weapons/cannon/german/sfx_panther_75mm_fire_f1_",
            2,
        ),
        (
            W::Gun75Sherman,
            "weapons/cannon/aef/sfx_aef_75mm_sherman_fire_body_v2_",
            2,
        ),
        (
            W::Gun76Sherman,
            "weapons/cannon/aef/sfx_aef_76mm_sherman_fire_body_v1_",
            2,
        ),
        (
            W::Gun76M10,
            "weapons/cannon/aef/sfx_aef_90mm_m36_fire_body_v4_",
            2,
        ),
        (
            W::Gun75Cromwell,
            "weapons/cannon/british/british_cromwell_fire_",
            2,
        ),
        (
            W::Gun57Pack,
            "weapons/cannon/aef/sfx_aef_57mm_pack_howitzer_fire_body_v1_",
            2,
        ),
        (
            W::Gun75Scott,
            "weapons/cannon/aef/sfx_aef_57mm_m8_hmc_fire_body_v2_",
            2,
        ),
        (
            W::Gun75LeIg,
            "weapons/cannon/west_german/sfx_wg_75mm_le_ig_18_fire_",
            2,
        ),
        (
            W::Gun88Tiger,
            "weapons/cannon/german/sfx_tiger_88mm_fire_f1_",
            2,
        ),
        (
            W::Gun88Elefant,
            // M62: `elefant_88mm_fire.bsc` plays `_f1_`; `_v3_` is the Brummbar's layer.
            "weapons/cannon/german/sfx_elefant_88mm_fire_f1_",
            2,
        ),
        (
            W::Gun128Jagdtiger,
            "weapons/cannon/west_german/sfx_wg_128mm_jagdtiger_fire_body_",
            2,
        ),
        (
            W::Gun122Is2,
            "weapons/cannon/soviet/sfx_is2_152mm_fire_n1_",
            2,
        ),
        (
            W::Gun152Isu,
            "weapons/cannon/soviet/sfx_isu152_152mm_fire_f1_",
            2,
        ),
        (
            W::Gun105Sherman,
            "weapons/cannon/aef/sfx_aef_105mm_sherman_fire_body_v1_",
            2,
        ),
        (
            W::How152Ml20,
            "weapons/cannon/soviet/sfx_ml20_152mm_fire_n1_",
            2,
        ),
        (
            W::How203B4,
            "weapons/artilary/203mm_b4/203mm_b4_arty_fire_",
            2,
        ),
        (
            W::How105German,
            "weapons/cannon/german/sfx_howitzer_105mm_fire_f1_",
            2,
        ),
        (
            W::How105Priest,
            "weapons/cannon/aef/sfx_aef_105mm_priest_howitzer_fire_part1_v8_",
            2,
        ),
        (W::How25Pdr, "weapons/cannon/british/25lber_fire_", 2),
        (
            W::Mortar150Brummbar,
            "weapons/cannon/german/sfx_brummbar_150mm_fire_n2_",
            2,
        ),
        (
            W::Mortar380Sturmtiger,
            "weapons/cannon/west_german/sturmtiger_fire_",
            2,
        ),
        (
            W::MortarAvre,
            "weapons/cannon/british/avre_mortar_fire_body",
            2,
        ),
        (
            W::Bar,
            "weapons/aef/m1918a2_browning/m1918a2_browning_shot_f_160ms_lp_",
            2,
        ),
        (W::Bren, "weapons/british/bren_mg/uk_bren_120ms_lp_", 2),
        (W::M1919, "weapons/m1917/m1917_30cal_shot_110ms_lp_", 2),
        (W::Vehicle30Cal, "weapons/m1917/m1917_30_cal_fire_lp_", 2),
        (
            W::VickersK,
            "weapons/british/vickers_mg/uk_vickers_k_lmg_57ms_",
            2,
        ),
        (
            W::Mortar120,
            "weapons/mortars/m1938_120mm_mortar/m1938_120mm_mortar_",
            3,
        ),
        (W::Mortar82, "weapons/mortars/pm41_82mm_mortar/pm41_82mm_mortar_", 3),
        (
            W::MortarGrw34,
            "weapons/mortars/granatwerfer_34/granatwerfer_34_mortar_v2_",
            3,
        ),
        (W::Mortar3Inch, "weapons/mortars/uk_3inch_mortar/3inch_mortar_fire_", 3),
        (
            W::Dshk,
            "weapons/dshk_38_50_cal/dshk38_50cal_shots/dshk_28_50_cal_shot_100ms_lp_",
            2,
        ),
        (
            W::Quad50,
            "weapons/dshk_38_50_cal/dshk38_50cal_shots/dshk_38_50_cal_dual_shot__50ms_lp_",
            2,
        ),
        (W::Fg42, "weapons/west_german/fg_42/fg_42_fire_66ms_lp_", 2),
        (
            W::Thompson,
            "weapons/aef/m1_thompson_smg/m1_thompson_fire_80ms_lp_",
            2,
        ),
        (
            W::Sten,
            "weapons/british/sten_gun/sten_gun_fire_109ms_lp_",
            2,
        ),
        (
            W::GreaseGun,
            "weapons/aef/m3_grease_gun/m3_grease_gun_fire_133ms_lp_",
            2,
        ),
        (W::Carbine, "weapons/aef/m1_carbine/m1_carbine_shots_0", 3),
        (W::Svt, "weapons/tokarev_svt_40/svt_fire/svt_40_fire_0", 3),
        (W::G43, "weapons/g43_sniper_rifle/g43_sniper_fire_", 5),
        (
            W::EnfieldSniper,
            "weapons/british/enfield_sniper_rifle/lee_enfield_sniper_rifle_fire_",
            3,
        ),
        (
            W::Boys,
            "weapons/british/boys_at_rifle/boys_at_rifle_shot_0",
            2,
        ),
        (W::Bazooka, "weapons/bazooka/bazookafire/bazooka_fire_0", 2),
        (W::Panzerschreck, "weapons/panzerschreck/panzerschreck_0", 2),
        (W::Piat, "weapons/british/piat_at_gun/piat_fire_0", 2),
        (W::Panzerfaust, "weapons/panzerfaust/panzerfaust_0", 2),
        (
            W::AtGrenade,
            "explosions/rpg_vehicle_impacts/v1/rpg_vehicle_impact_",
            3,
        ),
    ]
};

/// Explosion banks (one prefix each) not covered by the weapon table.
const EXPLOSIVE_PREFIXES: [(WeaponSound, &str, usize); 4] = [
    (
        WeaponSound::FragGrenade,
        "explosions/grenade/grenade_explos_body_0",
        3,
    ),
    (
        WeaponSound::BundleGrenade,
        "explosions/grenade/bundled_grenade_0",
        2,
    ),
    (WeaponSound::Satchel, "explosions/bigbang0", 2),
    // BUG-248a: `mine_ap.bsc` plays `medium_explosion_mines_03` to `_18`; `_01` and `_02`,
    // which this bank used to keep, belong to no retail mine.
    (
        WeaponSound::Mine,
        "explosions/mines/medium_explosion_mines_1",
        3,
    ),
];

/// Engine weight class (M38): sets the loop's loudness and how far it carries.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum EngineClass {
    LightWheeled,
    HalftrackArmoredCar,
    LightTank,
    MediumTank,
    HeavyTank,
}

impl EngineClass {
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) const ALL: [Self; 5] = [
        Self::LightWheeled,
        Self::HalftrackArmoredCar,
        Self::LightTank,
        Self::MediumTank,
        Self::HeavyTank,
    ];

    /// Loop gain at the camera: a quiet idle, a throttle when moving. Both stay at or
    /// under [`MIX_ENGINE_LOOP_GAIN`], below every weapon and all speech.
    pub(crate) fn gain(self, moving: bool) -> f32 {
        let (idle, drive) = match self {
            Self::LightWheeled => (0.14, 0.30),
            Self::HalftrackArmoredCar => (0.16, 0.33),
            Self::LightTank => (0.17, 0.35),
            Self::MediumTank => (0.19, 0.38),
            Self::HeavyTank => (0.21, MIX_ENGINE_LOOP_GAIN),
        };
        if moving { drive } else { idle }
    }

    /// Distance scale on the shared rolloff: heavier engines carry further.
    fn rolloff_scale(self) -> f32 {
        match self {
            Self::LightWheeled => 1.9,
            Self::HalftrackArmoredCar => 1.7,
            Self::LightTank => 1.6,
            Self::MediumTank => ENGINE_ROLLOFF_SCALE,
            Self::HeavyTank => 1.3,
        }
    }
}

/// One retail engine: an idle loop and a moving (second-gear) loop.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum EngineSound {
    SmallGas,
    DodgeWc51,
    GasV6V8,
    Puma,
    Greyhound,
    BrenCarrier,
    Aec,
    SovietV6,
    Stuart,
    Luchs,
    T70TwinGas,
    T34Diesel,
    Sherman,
    Cromwell,
    GermanV12,
    OkwV12,
    HeavyDiesel,
    HeavyGas,
    KingTiger,
    Churchill,
    UsDiesel,
}

/// `(engine, idle loop, moving loop)` under `data/sound/wav/vehicles/`.
const ENGINE_PREFIXES: [(EngineSound, &str, &str); 21] = {
    use EngineSound as E;
    [
        (
            E::SmallGas,
            "aef_small_gas_engine/small_engine_idle",
            "aef_small_gas_engine/small_engine_med",
        ),
        (
            E::DodgeWc51,
            "aef_wc_51_dodge/wc_51_dodge_idle_v1",
            "aef_wc_51_dodge/wc_51_dodge_med_v1",
        ),
        (
            E::GasV6V8,
            "gas_engine_v6_v8_3/gas_v6_v8_3_idle_gear",
            "gas_engine_v6_v8_3/gas_v6_v8_3_2nd_gear",
        ),
        (
            E::Puma,
            "west_german_diesel_8cyl/puma_234_idle_v1",
            "west_german_diesel_8cyl/puma_234_med_v1",
        ),
        (
            E::Greyhound,
            "aef_m8_greyhound/m8_idle_lp_01",
            "aef_m8_greyhound/m8_med_lp_01",
        ),
        (
            E::BrenCarrier,
            "british_bren_carrier/bren_carrier_idle",
            "british_bren_carrier/bren_carrier_med",
        ),
        (
            E::Aec,
            "british_aec_mkiii_armoured_car/aec_mkiii_idle",
            "british_aec_mkiii_armoured_car/aec_mkiii_2nd",
        ),
        (
            E::SovietV6,
            "soviet_v6_8_engine/sov_v6_8_idle_lp",
            "soviet_v6_8_engine/sov_v6_8_second_gear_lp",
        ),
        (
            E::Stuart,
            "aef_stuart_tank/stuart_idle_lp",
            "aef_stuart_tank/stuart_med_lp",
        ),
        (
            E::Luchs,
            "west_german_panzer2_luchs/luchs_idle_lp",
            "west_german_panzer2_luchs/luchs_med_lp",
        ),
        (
            E::T70TwinGas,
            "tank_v8_dual_gas_engine/soviet_tank_dual_gas_idle_lp",
            "tank_v8_dual_gas_engine/soviet_tank_dual_gas_second_gear_lp",
        ),
        (
            E::T34Diesel,
            "soviet_medium_diesel_tank_2/sov_tank_diesel_idle_lp",
            "soviet_medium_diesel_tank_2/sov_tank_diesel_second_lp",
        ),
        (
            E::Sherman,
            "aef_sherman_tank/sherman_idle",
            "aef_sherman_tank/sherman_med",
        ),
        (
            E::Cromwell,
            "british_cromwell/cromwell_idle_1",
            "british_cromwell/cromwell_med_1",
        ),
        (
            E::GermanV12,
            "tank_v12_gas_engine/tank_v12_gas_idle_lp",
            "tank_v12_gas_engine/tank_v12_gas_second_gear_lp",
        ),
        (
            E::OkwV12,
            "tank_v12_gas_engine_2/tank_v_12_gas_2_idle",
            "tank_v12_gas_engine_2/tank_v_12_gas_2_2nd",
        ),
        (
            E::HeavyDiesel,
            "heavy_diesel_tank/heavy_tank_diesel_idle_lp",
            "heavy_diesel_tank/heavy_tank_diesel_2nd_lp",
        ),
        (
            E::HeavyGas,
            "heavy_gas_tank/heavy_tank_gas_idle_lp",
            "heavy_gas_tank/heavy_tank_gas_2nd_lp",
        ),
        (
            E::KingTiger,
            "wg_king_tiger/king_tiger_idle_1",
            "wg_king_tiger/king_tiger_med_1",
        ),
        (
            E::Churchill,
            "british_churchill/churchill_idle_lp",
            "british_churchill/churchill_med_lp",
        ),
        (
            E::UsDiesel,
            "aef_diesel_engine/aef_diesel_idle",
            "aef_diesel_engine/aef_diesel_med",
        ),
    ]
};

/// The retail engine and weight class of a vehicle squad. `None` for infantry and the
/// Goliath and glider.
pub(crate) fn vehicle_engine(
    faction: Faction,
    role: SquadRole,
    retail_squad: &str,
    name: &str,
) -> Option<(EngineSound, EngineClass)> {
    use crate::units::UnitArtKind as K;
    use EngineClass as C;
    use EngineSound as E;
    use SquadRole as R;
    if !role.is_vehicle() {
        return None;
    }
    let stem = retail_squad.to_ascii_lowercase();
    let nm = name.to_lowercase();
    if ["su-76", "su_76", "su76"]
        .iter()
        .any(|t| stem.contains(t) || nm.contains(t))
    {
        return Some((E::T70TwinGas, C::LightTank));
    }
    let kind =
        crate::units::retail_vehicle_kind(&stem).or_else(|| crate::units::retail_vehicle_kind(&nm));
    let pair = match kind {
        Some(K::SovietKv1 | K::SovietKv2 | K::SovietHeavyTank | K::SovietIsu152) => {
            (E::HeavyDiesel, C::HeavyTank)
        }
        Some(K::SovietTank85) => (E::T34Diesel, C::MediumTank),
        Some(K::SovietT70) => (E::T70TwinGas, C::LightTank),
        Some(K::SovietKatyusha) => (E::SovietV6, C::LightWheeled),
        Some(K::SovietScoutCar) => (E::SovietV6, C::HalftrackArmoredCar),
        Some(K::UsfSherman76) => (E::Sherman, C::MediumTank),
        Some(K::OkwSturmtiger | K::OkwJagdtiger | K::GermanHeavyTank | K::GermanElefant) => {
            (E::HeavyGas, C::HeavyTank)
        }
        Some(K::OkwHeavyTank) => (E::KingTiger, C::HeavyTank),
        Some(K::GermanPanther) if faction == Faction::Okw => (E::OkwV12, C::MediumTank),
        Some(
            K::GermanPanther | K::GermanBrummbar | K::GermanOstwind | K::GermanStug | K::GermanTank,
        ) => (E::GermanV12, C::MediumTank),
        Some(K::OkwJagdpanzer | K::OkwHetzer | K::OkwTank) => (E::OkwV12, C::MediumTank),
        Some(K::OkwLuchs) => (E::Luchs, C::LightTank),
        Some(K::OkwPuma | K::GermanScoutCar) => (E::Puma, C::HalftrackArmoredCar),
        Some(K::OkwKubelwagen) => (E::SmallGas, C::LightWheeled),
        Some(K::OkwSwsHalftrack | K::OkwFlakHalftrack | K::OkwIrHalftrack | K::GermanHalftrack | K::GermanSdkfz250) => {
            (E::GasV6V8, C::HalftrackArmoredCar)
        }
        Some(K::GermanOpelBlitz) => (E::GasV6V8, C::LightWheeled),
        Some(K::OkwGoliath | K::BritishHorsaGlider) => return None,
        Some(K::UsfCalliope | K::UsfTank | K::UsfEasy8 | K::UsfPriest | K::UsfM36) => {
            (E::Sherman, C::MediumTank)
        }
        Some(K::UsfM10) => (E::UsDiesel, C::MediumTank),
        Some(K::UsfHeavyTank) => (E::UsDiesel, C::HeavyTank),
        Some(K::UsfStuart | K::UsfM8a1) => (E::Stuart, C::LightTank),
        Some(K::UsfGreyhound | K::UsfM20) => (E::Greyhound, C::HalftrackArmoredCar),
        Some(K::UsfWc51 | K::UsfWc54Ambulance) => (E::DodgeWc51, C::LightWheeled),
        Some(K::UsfM15a1 | K::UsfM3Halftrack | K::UsfM21) => (E::GasV6V8, C::HalftrackArmoredCar),
        Some(K::BritishFirefly | K::BritishSexton) => (E::Sherman, C::MediumTank),
        Some(K::BritishHeavyTank) => (E::Churchill, C::HeavyTank),
        Some(K::BritishComet | K::BritishTank | K::BritishCentaur) => (E::Cromwell, C::MediumTank),
        Some(K::BritishValentine) => (E::Cromwell, C::LightTank),
        Some(K::BritishAec) => (E::Aec, C::HalftrackArmoredCar),
        Some(K::BritishCarrier) => (E::BrenCarrier, C::HalftrackArmoredCar),
        _ => match (faction, role) {
            (Faction::Soviet, R::ScoutVehicle | R::Halftrack) => {
                (E::SovietV6, C::HalftrackArmoredCar)
            }
            (Faction::UsForces, R::ScoutVehicle) => (E::Greyhound, C::HalftrackArmoredCar),
            (Faction::British, R::ScoutVehicle) => (E::Aec, C::HalftrackArmoredCar),
            (Faction::British, R::Halftrack) => (E::BrenCarrier, C::HalftrackArmoredCar),
            (Faction::Wehrmacht | Faction::Okw, R::ScoutVehicle) => {
                (E::Puma, C::HalftrackArmoredCar)
            }
            (_, R::Halftrack) => (E::GasV6V8, C::HalftrackArmoredCar),
            (Faction::Soviet, R::RocketArtillery) => (E::SovietV6, C::LightWheeled),
            (Faction::Wehrmacht | Faction::Okw, R::RocketArtillery) => {
                (E::GasV6V8, C::HalftrackArmoredCar)
            }
            (Faction::Soviet, _) => (E::T34Diesel, C::MediumTank),
            (Faction::Wehrmacht, _) => (E::GermanV12, C::MediumTank),
            (Faction::Okw, _) => (E::OkwV12, C::MediumTank),
            (Faction::UsForces, _) => (E::Sherman, C::MediumTank),
            (Faction::British, _) => (E::Cromwell, C::MediumTank),
        },
    };
    Some(pair)
}

/// Engine loop gain for a vehicle at `dist` meters: the M47 Medium curve, heavier
/// engines carrying a little further (a heavy tank to ~110 m, a jeep to ~75 m).
pub(crate) fn m38_engine_gain(class: EngineClass, moving: bool, dist: f32) -> f32 {
    class.gain(moving)
        * range_gain(
            SoundRange::Medium,
            dist * class.rolloff_scale() / ENGINE_ROLLOFF_SCALE,
        )
}

/// Mechanical foley and UI chimes (M38).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Fx {
    TurretLarge,
    TurretSmall,
    TrackCreak,
    Hammer,
    Sandbag,
    WeldLoop,
    WeldZap,
    RepairMetal,
    UiDenied,
    UiUpgrade,
    UiPickup,
}

const FX_PREFIXES: [(Fx, &str, usize); 11] = [
    (Fx::TurretLarge, "vehicles/tank_turrets/large_turret_", 3),
    (
        Fx::TurretSmall,
        "vehicles/tank_turrets/small_turret_metal_",
        2,
    ),
    (
        Fx::TrackCreak,
        "vehicles/vehicle_sweeteners/heavy_tank_creaks/tank_creaks_0",
        3,
    ),
    (
        Fx::Hammer,
        "structure_building_sounds/building_wood_hammer/building_hammer_wood_0",
        2,
    ),
    (Fx::Sandbag, "foley/construction/sandbag", 2),
    (Fx::WeldLoop, "foley/construction/welding_loop_03", 1),
    (Fx::WeldZap, "foley/construction/welding_sparks_zap_0", 2),
    (Fx::RepairMetal, "foley/_legacy/repairmetal/repairmetal0", 2),
    (Fx::UiDenied, "ui/in_game/button_greyed_out_04", 1),
    (Fx::UiUpgrade, "ui/in_game/unit_upgrade_01", 1),
    (Fx::UiPickup, "ui/in_game/weapon_pickup_0", 2),
];

/// One M38 clip pool.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum M38Key {
    Voice(Speaker, VoiceLine),
    Intel(Faction, IntelLine),
    Casualty(Faction),
    Weapon(WeaponSound),
    /// An engine's idle (`false`) or moving (`true`) loop.
    Engine(EngineSound, bool),
    Fx(Fx),
    /// An M38b soundscape pool (air, artillery, destruction, foley, ambience).
    Scape(Scape),
}

/// Most clips one M38 pool keeps.
fn m38_cap(key: M38Key) -> usize {
    match key {
        M38Key::Voice(_, line) => line.cap(),
        M38Key::Intel(..) => 1,
        M38Key::Casualty(_) => 4,
        M38Key::Engine(..) => 1,
        M38Key::Weapon(w) => WEAPON_PREFIXES
            .iter()
            .chain(EXPLOSIVE_PREFIXES.iter())
            .find(|(s, _, _)| *s == w)
            .map_or(0, |(_, _, n)| *n),
        M38Key::Fx(fx) => FX_PREFIXES
            .iter()
            .find(|(f, _, _)| *f == fx)
            .map_or(0, |(_, _, n)| *n),
        M38Key::Scape(s) => s.cap(),
    }
}

/// The casts that speak the clips of each retail file-name prefix.
fn speakers_by_clip_code() -> HashMap<&'static str, Vec<Speaker>> {
    let mut casts: HashMap<_, Vec<_>> = HashMap::new();
    for speaker in Speaker::ALL {
        casts.entry(speaker.clip_code()).or_default().push(speaker);
    }
    casts
}

/// The M38 pools a retail archive path belongs to (usually none, at most a few).
fn m38_keys_for_path(p: &str, speakers: &HashMap<&'static str, Vec<Speaker>>, out: &mut Vec<M38Key>) {
    out.clear();
    if gameplay_speech_path(p) {
        let name = p.rsplit('/').next().unwrap_or("");
        let (Some(code), Some(rest)) = (name.get(..6), name.get(7..)) else {
            return;
        };
        // data-driven-ok: names of sound files, not of blueprints
        if MISFILED_SPEECH.iter().chain(&BURNING_BAILOUTS).any(|m| name.starts_with(m)) {
            return;
        }
        if name.as_bytes().get(6) != Some(&b'_') {
            return;
        }
        if let Some(casts) = speakers.get(code) {
            for (&speaker, line) in casts.iter().flat_map(|s| VoiceLine::ALL.into_iter().map(move |l| (s, l))) {
                let Some(tags) = line.tags(speaker) else {
                    continue;
                };
                let bark = matches!(
                    line,
                    VoiceLine::Select
                        | VoiceLine::Order
                        | VoiceLine::Annoyed
                        | VoiceLine::Attack
                        | VoiceLine::AttackInfantry
                        | VoiceLine::AttackMove
                        | VoiceLine::CaptureOrder
                );
                if bark && m38_banned_bark(rest) {
                    continue;
                }
                if tags.iter().any(|t| rest.starts_with(t)) {
                    out.push(M38Key::Voice(speaker, line));
                }
            }
            return;
        }
        if let Some(faction) = race_faction(code).filter(|f| intel_code(*f) == code) {
            for line in IntelLine::ALL {
                if line.tags().iter().any(|t| rest.starts_with(t)) {
                    out.push(M38Key::Intel(faction, line));
                }
            }
            return;
        }
        if let Some((_, faction)) = CASUALTY_CODES.iter().find(|(c, _)| *c == code)
            && rest.starts_with("cas_") {
                out.push(M38Key::Casualty(*faction));
            }
        return;
    }
    let Some(rel) = p.strip_prefix("data/sound/wav/") else {
        return;
    };
    if rel.contains("ringout") || rel.contains("ring_out") {
        return;
    }
    for (sound, prefix, _) in WEAPON_PREFIXES.iter().chain(EXPLOSIVE_PREFIXES.iter()) {
        if rel.starts_with(prefix) {
            if *sound == WeaponSound::G43 && !is_g43_sniper_crack(p) {
                continue;
            }
            if *sound == WeaponSound::EnfieldSniper && !is_enfield_sniper_crack(p) {
                continue;
            }
            // `uk_vickers_k_lmg_57ms_mech_1` is the action's clatter layer, not a shot.
            if *sound == WeaponSound::VickersK && rel.contains("_mech") {
                continue;
            }
            out.push(M38Key::Weapon(*sound));
        }
    }
    if let Some(r) = rel.strip_prefix("vehicles/") {
        for (engine, idle, moving) in ENGINE_PREFIXES {
            if r.starts_with(idle) {
                out.push(M38Key::Engine(engine, false));
            }
            if r.starts_with(moving) {
                out.push(M38Key::Engine(engine, true));
            }
        }
    }
    for (fx, prefix, _) in FX_PREFIXES {
        if rel.starts_with(prefix) {
            out.push(M38Key::Fx(fx));
        }
    }
    for (scape, prefix, _) in SCAPE_PREFIXES {
        if rel.starts_with(prefix) {
            out.push(M38Key::Scape(scape));
        }
    }
}

/// Decoded M38 clips by pool.
#[derive(Default)]
struct RawM38Pools {
    clips: HashMap<M38Key, Vec<Vec<u8>>>,
    /// Archive path behind each clip, kept for the live test.
    #[cfg(test)]
    paths: HashMap<M38Key, Vec<String>>,
}

impl RawM38Pools {
    /// One pass over the archive listing, then one read per chosen clip.
    fn load(vfs: &Vfs, all_smf: &[String]) -> Self {
        let speakers = speakers_by_clip_code();
        let mut chosen: HashMap<M38Key, Vec<&str>> = HashMap::new();
        let mut keys = Vec::new();
        for p in all_smf {
            m38_keys_for_path(p, &speakers, &mut keys);
            for &key in &keys {
                let list = chosen.entry(key).or_default();
                if list.len() < m38_cap(key) {
                    list.push(p.as_str());
                }
            }
        }
        let mut pools = Self::default();
        for (key, paths) in chosen {
            for p in paths {
                let Some(decoded) = vfs.read(p).ok().and_then(|raw| decode_smf(&raw)) else {
                    continue;
                };
                pools.clips.entry(key).or_default().push(decoded);
                #[cfg(test)]
                pools.paths.entry(key).or_default().push(p.to_string());
            }
        }
        pools
    }

    fn clip_count(&self) -> usize {
        self.clips.values().map(Vec::len).sum()
    }

    fn upload(
        &mut self,
        up: &mut dyn FnMut(&mut Vec<Vec<u8>>) -> Vec<Handle<AudioSource>>,
    ) -> M38Bank {
        M38Bank {
            clips: self.clips.iter_mut().map(|(k, v)| (*k, up(v))).collect(),
        }
    }
}

/// Uploaded M38 clips.
#[derive(Default)]
pub(crate) struct M38Bank {
    clips: HashMap<M38Key, Vec<Handle<AudioSource>>>,
}

impl M38Bank {
    pub(crate) fn pool(&self, key: M38Key) -> &[Handle<AudioSource>] {
        self.clips.get(&key).map_or(&[][..], Vec::as_slice)
    }

    /// Whether the per-vehicle engine loops loaded (the legacy drive loop yields to them).
    fn has_engines(&self) -> bool {
        self.clips.keys().any(|k| matches!(k, M38Key::Engine(..)))
    }
}

/// A speaker's line, or the nearest stand-in from the same army: the cast's fallback
/// line, then its army's base cast. Never another army's voice.
pub(crate) fn m38_voice_keys(speaker: Speaker, line: VoiceLine) -> Vec<M38Key> {
    let mut keys = Vec::with_capacity(6);
    let mut casts = vec![speaker];
    if speaker.base() != speaker {
        casts.push(speaker.base());
    }
    // Pinned and retreat lines fall back only inside the army: the cast, its
    // base squad, then that army's engineers. Never another nation's voice.
    if matches!(line, VoiceLine::Pinned | VoiceLine::Retreat) {
        let eng = m38_engineer_speaker(speaker.faction());
        if !casts.contains(&eng) {
            casts.push(eng);
        }
    }
    for cast in casts {
        let mut l = Some(line);
        while let Some(cur) = l {
            keys.push(M38Key::Voice(cast, cur));
            l = cur.fallback();
        }
    }
    keys
}

fn m38_voice_pool(bank: &AudioBank, speaker: Speaker, line: VoiceLine) -> &[Handle<AudioSource>] {
    for key in m38_voice_keys(speaker, line) {
        let pool = bank.m38.pool(key);
        if !pool.is_empty() {
            return pool;
        }
    }
    &[]
}

/// An army's announcer line, or the nearest more general loss line it records.
fn m38_intel_pool(bank: &AudioBank, faction: Faction, line: IntelLine) -> &[Handle<AudioSource>] {
    let mut l = Some(line);
    while let Some(cur) = l {
        let pool = bank.m38.pool(M38Key::Intel(faction, cur));
        if !pool.is_empty() {
            return pool;
        }
        l = cur.fallback();
    }
    &[]
}

/// The pool a weapon report plays from: its own retail bank, or the bank an earlier
/// milestone already loaded for the same clips.
fn m38_weapon_pool(bank: &AudioBank, sound: WeaponSound) -> &[Handle<AudioSource>] {
    use WeaponSound as W;
    let legacy: Option<&[Handle<AudioSource>]> = match sound {
        W::Gun17Firefly => Some(&bank.cannon_british),
        W::Gun88KingTiger => Some(&bank.cannon_okw),
        W::Gun90M36 => Some(&bank.cannon_us),
        W::Dp28 => Some(&bank.hmg_dt),
        W::Lmg42 => Some(&bank.hmg_mg42),
        W::Mg34 => Some(&bank.hmg_mg34),
        W::M2hb => Some(&bank.hmg_50cal),
        W::Vickers => Some(&bank.vickers),
        W::Maxim => Some(&bank.hmg_maxim),
        W::Stg44 => Some(&bank.mp44),
        // Burst weapons: the retail fire loop, the single shot only when it is missing.
        W::Mp40 => Some(or_pool(&bank.mp40_burst, &bank.smg)),
        W::Ppsh => Some(or_pool(&bank.ppsh_burst, &bank.ppsh)),
        W::Kar98 => Some(&bank.kar98),
        W::Mosin => Some(&bank.rifle),
        W::Garand => Some(&bank.garand),
        W::Enfield => Some(&bank.enfield),
        W::SniperMosin => Some(&bank.sniper_crack),
        W::Ptrs => Some(&bank.ptrs),
        // A mortar tube's own bank, else the shared 120 mm launch.
        W::Mortar120 | W::Mortar82 | W::MortarGrw34 | W::Mortar3Inch => Some(or_pool(
            bank.m38.pool(M38Key::Weapon(sound)),
            &bank.mortar_launch,
        )),
        _ => None,
    };
    legacy.unwrap_or_else(|| bank.m38.pool(M38Key::Weapon(sound)))
}

/// What one sim voice trigger does: which line, how urgent, which chime.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum TriggerKind {
    GrenadeIncoming,
    SquadWiped,
    VehicleCritical,
    Popcap,
    ResourceDenied,
    VetGained,
    EnemySpotted,
    EnemyKilled,
    ModelLost,
    CaptureComplete,
    RepairStarted,
    RepairComplete,
    GarrisonEnter,
    GarrisonExit,
    WeaponCaptured,
    UpgradeComplete,
    BuildingComplete,
    /// M86: shells or rockets on their way onto an own squad.
    ArtilleryIncoming,
    /// M86: an enemy strike plane called onto own squads.
    AirStrikeIncoming,
}

impl TriggerKind {
    /// High-priority alerts cut through the normal chatter gate.
    pub(crate) fn urgent(self) -> bool {
        matches!(
            self,
            Self::GrenadeIncoming
                | Self::SquadWiped
                | Self::VehicleCritical
                | Self::Popcap
                | Self::ResourceDenied
                | Self::ArtilleryIncoming
                | Self::AirStrikeIncoming
        )
    }

    /// Seconds before the same trigger may speak again.
    pub(crate) fn cooldown(self) -> f32 {
        match self {
            Self::GrenadeIncoming => 2.5,
            Self::SquadWiped => 4.0,
            Self::VehicleCritical => 3.0,
            Self::Popcap => 8.0,
            Self::ResourceDenied => 1.0,
            Self::VetGained => 6.0,
            Self::EnemySpotted => 14.0,
            Self::EnemyKilled => 9.0,
            Self::ModelLost => 8.0,
            Self::CaptureComplete => 6.0,
            Self::RepairStarted => 12.0,
            Self::RepairComplete => 6.0,
            Self::GarrisonEnter | Self::GarrisonExit => 6.0,
            Self::WeaponCaptured => 8.0,
            Self::UpgradeComplete => 5.0,
            Self::BuildingComplete => 5.0,
            // A barrage is many shells over ten seconds or more: one shout for it.
            Self::ArtilleryIncoming => 18.0,
            Self::AirStrikeIncoming => 10.0,
        }
    }

    /// Higher speaks first when several fire in one tick.
    pub(crate) fn priority(self) -> u8 {
        match self {
            Self::GrenadeIncoming => 9,
            Self::AirStrikeIncoming | Self::ArtilleryIncoming => 8,
            Self::VehicleCritical => 8,
            Self::SquadWiped => 7,
            Self::Popcap => 6,
            Self::ResourceDenied => 5,
            Self::VetGained => 4,
            Self::EnemySpotted | Self::EnemyKilled | Self::ModelLost => 3,
            Self::CaptureComplete
            | Self::WeaponCaptured
            | Self::UpgradeComplete
            | Self::BuildingComplete => 2,
            Self::RepairStarted
            | Self::RepairComplete
            | Self::GarrisonEnter
            | Self::GarrisonExit => 1,
        }
    }
}

/// A sound a trigger plays.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TriggerVoice {
    Voice(Speaker, VoiceLine),
    Intel(Faction, IntelLine),
    Casualty(Faction),
}

/// A sim voice trigger resolved for the local player.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct TriggerRoute {
    pub(crate) kind: TriggerKind,
    pub(crate) voice: Option<TriggerVoice>,
    /// Played when `voice` has no clip.
    pub(crate) alt: Option<TriggerVoice>,
    pub(crate) chime: Option<Fx>,
}

/// The owning player's army. `None` when the owner is not a player: speech stays
/// silent instead of borrowing the Soviet cast (BUG-114).
fn owner_faction(world: &SimWorld, owner: u8) -> Option<Faction> {
    world.players.get(owner as usize).map(|p| p.faction)
}

pub(crate) fn squad_speaker(world: &SimWorld, squad: &Squad) -> Option<Speaker> {
    Some(speaker_for_squad(
        owner_faction(world, squad.owner)?,
        squad.role,
        voice_stem(squad),
        &squad.display_name,
        false,
    ))
}

/// The local engineer repairing `vehicle`, if one is at it.
fn repairing_engineer(world: &SimWorld, vehicle: u32, local: u8) -> Option<&Squad> {
    world.squads.values().find(|s| {
        s.owner == local
            && s.models > 0
            && matches!(s.order, poz2_sim::OrderKind::RepairVehicle(id) if id == vehicle)
    })
}

/// The nearest living local squad to `(x, z)` within `radius` meters.
fn nearest_local_squad(world: &SimWorld, local: u8, x: f32, z: f32, radius: f32) -> Option<&Squad> {
    world
        .squads
        .values()
        .filter(|s| s.owner == local && s.models > 0)
        .map(|s| (s, (s.x - x).hypot(s.z - z)))
        .filter(|(_, d)| *d <= radius)
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(s, _)| s)
}

/// One tick's sim voice triggers as the local player hears them: each event through
/// [`m38_trigger_route`], except kill callouts that no squad wipe confirms.
#[cfg(test)]
pub(crate) fn m38_trigger_routes(
    world: &SimWorld,
    events: &[poz2_sim::VoiceTriggerEvent],
    local: u8,
) -> Vec<TriggerRoute> {
    placed_trigger_routes(world, events, local).into_iter().map(|(route, _)| route).collect()
}

/// [`m38_trigger_route`] of every event worth a word, and where on the map it happened.
pub(crate) fn placed_trigger_routes(
    world: &SimWorld,
    events: &[poz2_sim::VoiceTriggerEvent],
    local: u8,
) -> Vec<(TriggerRoute, Option<(f32, f32)>)> {
    events
        .iter()
        .enumerate()
        .filter(|(i, ev)| first_grenade_warning_for_squad(events, *i, ev))
        .map(|(_, ev)| ev)
        .filter(|ev| kill_confirmed_by_wipe(events, ev))
        .filter_map(|ev| Some((m38_trigger_route(world, ev, local)?, voice_alerts::event_place(ev))))
        .collect()
}

/// M58 R8 (BUG-154): a grenade assault lands one grenade per man, and the sim raises a
/// `GrenadeIncoming` for each. The squad under it shouts "Grenade!" once for the volley:
/// only the first warning of the tick for each target squad is kept.
fn first_grenade_warning_for_squad(
    events: &[poz2_sim::VoiceTriggerEvent],
    i: usize,
    ev: &poz2_sim::VoiceTriggerEvent,
) -> bool {
    use poz2_sim::VoiceTriggerEvent as E;
    let E::GrenadeIncoming { target_squad, .. } = ev else {
        return true;
    };
    !events[..i]
        .iter()
        .any(|e| matches!(e, E::GrenadeIncoming { target_squad: t, .. } if t == target_squad))
}

/// BUG-084: every retail kill callout (`tgd_`, "target destroyed") reports a whole
/// enemy squad or vehicle destroyed: `tgd_geninf` is "We killed an enemy squad!",
/// "Infantry squad destroyed, sir!", "They're all dead!", "I got the last one!". The
/// sim raises `EnemyKilled` for every model a squad's `infantry_kills` gains, so one
/// rifleman shot out of a full squad spoke the squad-kill line. A kill speaks only
/// when the same tick wipes the enemy squad it names: the sim copies the victim's
/// role and position from the fallen squad nearest the killer, and a wipe of that
/// squad carries the same role and position. A kill with no fallen victim (the sim
/// then gives the killer's own position) or a lone casualty never speaks.
fn kill_confirmed_by_wipe(
    events: &[poz2_sim::VoiceTriggerEvent],
    ev: &poz2_sim::VoiceTriggerEvent,
) -> bool {
    use poz2_sim::VoiceTriggerEvent as E;
    let E::EnemyKilled {
        killer_team,
        victim_role,
        x,
        z,
        ..
    } = ev
    else {
        return true;
    };
    events.iter().any(|w| {
        matches!(w, E::SquadWiped { team, role, x: wx, z: wz, .. }
            if team != killer_team
                && role == victim_role
                && (wx - x).abs() <= 0.01
                && (wz - z).abs() <= 0.01)
    })
}

/// M86: how close (m) to an own squad a shell must be aimed for the squad to shout.
pub(crate) const ARTILLERY_WARNING_RADIUS_M: f32 = 12.0;
/// M86: how far (m) beyond a strike's own corridor an own squad still shouts.
const AIR_STRIKE_WARNING_MARGIN_M: f32 = 8.0;
/// Shorter flights than this are a gun's direct fire: no time to shout.
const ARTILLERY_MIN_FLIGHT_SECS: f32 = 1.0;
/// How long after launch a shell or a plane still counts as just launched: two sim ticks,
/// so a barrage already falling when the sound is switched back on raises no late shout.
const INCOMING_FRESH_SECS: f32 = 0.26;

/// M86: the artillery and air-strike warnings of this tick, from the nearest own squad in
/// the way. The sim's `GrenadeIncoming` covers hand-thrown grenades only, so barrages and
/// strike planes landed on a squad that never said a word, though every army records
/// `wrn_artgen` and `wrn_astgen` for foot and crews alike.
pub(crate) fn incoming_fire_routes(world: &SimWorld, local: u8) -> Vec<TriggerRoute> {
    let Some(team) = world.players.get(local as usize).map(|p| p.team) else {
        return Vec::new();
    };
    let warn = |kind, line, x, z, radius| {
        let squad = nearest_local_squad(world, local, x, z, radius)?;
        let voice = TriggerVoice::Voice(squad_speaker(world, squad)?, line);
        Some(TriggerRoute { kind, voice: Some(voice), alt: None, chime: None })
    };
    let shell = world
        .grenades
        .iter()
        .filter(|g| {
            g.owner_team != team
                && g.fuse_total >= ARTILLERY_MIN_FLIGHT_SECS
                && g.fuse_total - g.fuse_remaining <= INCOMING_FRESH_SECS
                && crate::munitions::is_heavy_barrage_round(world, g)
        })
        .find_map(|g| {
            warn(
                TriggerKind::ArtilleryIncoming,
                VoiceLine::Artillery,
                g.target_x,
                g.target_z,
                ARTILLERY_WARNING_RADIUS_M,
            )
        });
    let strikes = world
        .active_directional_strikes()
        .iter()
        .filter(|s| s.team != team && s.elapsed_secs <= INCOMING_FRESH_SECS)
        .map(|s| (s.x, s.z, s.corridor_len_m * 0.5));
    let loiters = world
        .m57
        .loiters
        .iter()
        .filter(|l| l.team != team && l.elapsed_secs <= INCOMING_FRESH_SECS)
        .map(|l| (l.x, l.z, poz2_sim::commanders::loiter_strikes::ability_loiter_radius(&l.ability).unwrap_or(0.0)));
    let plane = strikes.chain(loiters).find_map(|(x, z, reach)| {
        warn(
            TriggerKind::AirStrikeIncoming,
            VoiceLine::AirStrike,
            x,
            z,
            reach + AIR_STRIKE_WARNING_MARGIN_M,
        )
    });
    plane.into_iter().chain(shell).collect()
}

/// M86: what an order asks of the squad that answers it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum OrderVoice {
    Move,
    Attack,
    AttackInfantry,
    AttackArmor,
    AttackMove,
    Capture,
    Retreat,
}

impl OrderVoice {
    #[cfg(test)]
    pub(crate) const ALL: [Self; 7] = [
        Self::Move,
        Self::Attack,
        Self::AttackInfantry,
        Self::AttackArmor,
        Self::AttackMove,
        Self::Capture,
        Self::Retreat,
    ];

    /// The recorded replies, best first. Empty: the plain acknowledgement.
    fn lines(self) -> &'static [VoiceLine] {
        use VoiceLine as L;
        match self {
            Self::Move => &[],
            Self::Attack => &[L::Attack],
            Self::AttackInfantry => &[L::AttackInfantry, L::Attack],
            Self::AttackArmor => &[L::EngageArmor, L::Attack],
            Self::AttackMove => &[L::AttackMove, L::Attack],
            Self::Capture => &[L::CaptureOrder],
            Self::Retreat => &[L::Retreat],
        }
    }
}

/// M86: the last order the local player gave and the squad that answers it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct OrderNote {
    pub(crate) squad: u32,
    pub(crate) voice: OrderVoice,
}

/// The order given since the sound last looked. [`GameSfx::UnitOrder`] says which squad was
/// ordered but not what to do, and orders from the command card and the minimap send no
/// event at all; the commands themselves pass one place, which leaves this note.
static LAST_ORDER: std::sync::Mutex<Option<OrderNote>> = std::sync::Mutex::new(None);

/// What `cmds` ask, and of whom: the first squad order among them.
pub(crate) fn order_note(world: &SimWorld, local: u8, cmds: &[poz2_sim::SimCommand]) -> Option<OrderNote> {
    use OrderVoice as O;
    use poz2_sim::SimCommand as C;
    let one = |cmd: &C| {
        let cmd = match cmd {
            C::Queued(inner) => &**inner,
            c => c,
        };
        let (squad, voice) = match cmd {
            C::Move { squad_id, .. }
            | C::ReverseMove { squad_id, .. }
            | C::Garrison { squad_id, .. } => (*squad_id, O::Move),
            C::Capture { squad_id, .. } => (*squad_id, O::Capture),
            C::Retreat { squad_id } => (*squad_id, O::Retreat),
            C::AttackMove { squad_id, .. } => (*squad_id, O::AttackMove),
            C::AttackBuilding { squad_id, .. } | C::AttackGround { squad_id, .. } => {
                (*squad_id, O::Attack)
            }
            C::AttackSquad { squad_id, target_id } => {
                let voice = match world.squads.get(target_id).map(|t| t.role) {
                    Some(role) if role.is_vehicle() => O::AttackArmor,
                    Some(SquadRole::MachineGun | SquadRole::AtGun | SquadRole::Mortar) | None => {
                        O::Attack
                    }
                    Some(_) => O::AttackInfantry,
                };
                (*squad_id, voice)
            }
            _ => return None,
        };
        let own = world.squads.get(&squad).is_some_and(|s| s.owner == local && s.models > 0);
        own.then_some(OrderNote { squad, voice })
    };
    cmds.iter().find_map(one)
}

/// Leave the note for the sound to answer. Called where the local player's commands go out.
pub(crate) fn note_orders(world: &SimWorld, local: u8, cmds: &[poz2_sim::SimCommand]) {
    if let Some(note) = order_note(world, local, cmds)
        && let Ok(mut last) = LAST_ORDER.lock()
    {
        *last = Some(note);
    }
}

fn take_order_note() -> Option<OrderNote> {
    LAST_ORDER.lock().ok()?.take()
}

/// The reply of `squad` to an order: its own cast's line for the order, then its army's
/// base cast's, then the plain acknowledgement. Never another army's voice.
fn order_reply_pool<'a>(bank: &'a AudioBank, world: &SimWorld, note: OrderNote) -> &'a [Handle<AudioSource>] {
    let Some(squad) = world.squads.get(&note.squad) else {
        return &[];
    };
    let Some(faction) = owner_faction(world, squad.owner) else {
        return &[];
    };
    let mortar = squad.weapon.is_mortar;
    let cast = speaker_for_squad(faction, squad.role, voice_stem(squad), &squad.display_name, mortar);
    for speaker in [cast, cast.base()] {
        for &line in note.voice.lines() {
            let own = bank.m38.pool(M38Key::Voice(speaker, line));
            if !own.is_empty() {
                return own;
            }
        }
    }
    if note.voice == OrderVoice::Retreat {
        return shout_pool(bank, faction, Shout::Retreat);
    }
    m38_unit_voice_pool(bank, faction, squad.role, voice_stem(squad), &squad.display_name, mortar, true)
}

/// How the local player hears one sim voice trigger. `None` when it is not theirs to
/// hear (another player's squad, an enemy, an infantry sighting). Kill callouts are
/// spoken only through [`placed_trigger_routes`], which holds them to a squad wipe.
pub(crate) fn m38_trigger_route(
    world: &SimWorld,
    ev: &poz2_sim::VoiceTriggerEvent,
    local: u8,
) -> Option<TriggerRoute> {
    use TriggerKind as T;
    use TriggerVoice as V;
    use VoiceLine as L;
    use poz2_sim::VoiceTriggerEvent as E;
    let own = |id: u32| world.squads.get(&id).filter(|s| s.owner == local);
    let route = |kind, voice: Option<TriggerVoice>| {
        Some(TriggerRoute {
            kind,
            voice,
            alt: None,
            chime: None,
        })
    };
    let local_team = world.players.get(local as usize).map(|p| p.team);
    match ev {
        E::GrenadeIncoming { target_squad, .. } => {
            let s = own(*target_squad)?;
            route(
                T::GrenadeIncoming,
                Some(V::Voice(squad_speaker(world, s)?, L::Grenade)),
            )
        }
        E::ModelLost {
            squad_id, owner, ..
        } => {
            if *owner != local {
                return None;
            }
            let s = own(*squad_id)?;
            if s.role.is_vehicle() {
                return None;
            }
            let line = if squad_burns(world, s) { L::Burning } else { L::ManDown };
            Some(TriggerRoute {
                kind: T::ModelLost,
                voice: Some(V::Voice(squad_speaker(world, s)?, line)),
                alt: owner_faction(world, *owner).map(V::Casualty),
                chime: None,
            })
        }
        E::SquadWiped {
            owner,
            role,
            display_name,
            ..
        } => {
            if *owner != local {
                return None;
            }
            let line = IntelLine::for_loss(*role, display_name);
            let faction = owner_faction(world, *owner)?;
            route(T::SquadWiped, Some(V::Intel(faction, line)))
        }
        E::VetGained {
            squad_id, owner, ..
        } => {
            if *owner != local {
                return None;
            }
            let s = own(*squad_id)?;
            route(
                T::VetGained,
                Some(V::Voice(squad_speaker(world, s)?, L::Vet)),
            )
        }
        E::CaptureComplete { team, x, z, .. } => {
            if Some(*team) != local_team {
                return None;
            }
            let s = nearest_local_squad(world, local, *x, *z, 35.0)?;
            route(
                T::CaptureComplete,
                Some(V::Voice(squad_speaker(world, s)?, L::Capture)),
            )
        }
        E::BuildingComplete { owner, x, z, .. } => {
            if *owner != local {
                return None;
            }
            // `BuildingComplete` is a base structure (HQ, tier building, base bunker),
            // never a mine, wire or sandbag field defence: the line is the generic
            // "building complete", from the nearest builder that records one.
            let faction = owner_faction(world, *owner)?;
            let speaker = world
                .squads
                .values()
                .filter(|s| s.owner == local && s.models > 0 && s.role == SquadRole::Pioneer)
                .filter_map(|s| {
                    let sp = squad_speaker(world, s)?;
                    Some((sp, (s.x - x).hypot(s.z - z)))
                })
                .filter(|(sp, d)| *d < 45.0 && sp.is_engineer())
                .min_by(|a, b| a.1.total_cmp(&b.1))
                .map_or(m38_engineer_speaker(faction), |(sp, _)| sp);
            route(T::BuildingComplete, Some(V::Voice(speaker, L::BuildDone)))
        }
        E::UpgradeComplete {
            squad_id,
            owner,
            upgrade_name,
            ..
        } => {
            if *owner != local {
                return None;
            }
            let s = own(*squad_id)?;
            let line = UpgradeKit::from_upgrade(upgrade_name).map_or(L::Upgrade, L::UpgradeKit);
            Some(TriggerRoute {
                kind: T::UpgradeComplete,
                voice: Some(V::Voice(squad_speaker(world, s)?, line)),
                alt: None,
                chime: Some(Fx::UiUpgrade),
            })
        }
        E::VehicleCritical {
            squad_id,
            owner,
            critical,
            ..
        } => {
            if *owner != local {
                return None;
            }
            let s = own(*squad_id)?;
            use poz2_sim::VehicleCritical as VC;
            let line = match critical {
                VC::EngineDamaged | VC::EngineDestroyed => L::DamagedEngine,
                VC::MainGunDestroyed => L::DamagedGun,
                VC::OpticsDamaged => L::DamagedOptics,
                VC::CrewShocked => L::DamagedCrew,
                VC::Abandoned => L::Abandon,
            };
            route(
                T::VehicleCritical,
                Some(V::Voice(squad_speaker(world, s)?, line)),
            )
        }
        E::RepairStarted {
            squad_id, owner, ..
        } => {
            if *owner != local {
                return None;
            }
            let faction = owner_faction(world, *owner)?;
            let speaker = repairing_engineer(world, *squad_id, local)
                .and_then(|s| squad_speaker(world, s))
                .unwrap_or_else(|| m38_engineer_speaker(faction));
            route(T::RepairStarted, Some(V::Voice(speaker, L::Repairing)))
        }
        E::RepairComplete {
            squad_id, owner, ..
        } => {
            if *owner != local {
                return None;
            }
            let faction = owner_faction(world, *owner)?;
            let engineer = repairing_engineer(world, *squad_id, local)
                .and_then(|s| squad_speaker(world, s))
                .unwrap_or_else(|| m38_engineer_speaker(faction));
            // Only the British sappers record "repair's done"; elsewhere the crew
            // reports its tank ready.
            let crew = own(*squad_id)
                .and_then(|s| squad_speaker(world, s))
                .map(|sp| V::Voice(sp, L::Select));
            Some(TriggerRoute {
                kind: T::RepairComplete,
                voice: Some(V::Voice(engineer, L::RepairDone)),
                alt: crew,
                chime: None,
            })
        }
        E::EnemySpotted {
            spotter_id,
            target_role,
            target_is_heavy,
            ..
        } => {
            let s = own(*spotter_id)?;
            if !(*target_is_heavy || target_role.is_vehicle()) {
                return None;
            }
            route(
                T::EnemySpotted,
                Some(V::Voice(squad_speaker(world, s)?, L::SpotArmor)),
            )
        }
        E::EnemyKilled {
            killer_id,
            victim_role,
            victim_is_vehicle,
            ..
        } => {
            let s = own(*killer_id)?;
            let line = if *victim_role == SquadRole::Halftrack {
                L::KillHalftrack
            } else if *victim_is_vehicle {
                L::KillVehicle
            } else {
                L::KillInfantry
            };
            route(
                T::EnemyKilled,
                Some(V::Voice(squad_speaker(world, s)?, line)),
            )
        }
        E::GarrisonEnter {
            squad_id, owner, ..
        }
        | E::GarrisonExit {
            squad_id, owner, ..
        } => {
            if *owner != local {
                return None;
            }
            let s = own(*squad_id)?;
            let (kind, line) = if matches!(ev, E::GarrisonEnter { .. }) {
                (T::GarrisonEnter, L::GarrisonIn)
            } else {
                (T::GarrisonExit, L::GarrisonOut)
            };
            route(kind, Some(V::Voice(squad_speaker(world, s)?, line)))
        }
        E::WeaponCaptured {
            squad_id, owner, ..
        } => {
            if *owner != local {
                return None;
            }
            let s = own(*squad_id)?;
            // Three retail lines for the sim's one event: a recrewed vehicle (`rcv`,
            // spoken by the infantry who climbed in, not its new crew), a manned team
            // weapon (`mcw`, by weapon), or a dropped weapon picked up (`pwp`).
            let voice = if s.role.is_vehicle() {
                V::Voice(
                    m38_base_speaker(owner_faction(world, *owner)?, false),
                    L::RecrewVehicle,
                )
            } else {
                let line = match s.role {
                    SquadRole::AtGun => L::CrewAtGun,
                    SquadRole::MachineGun => L::CrewMg,
                    SquadRole::Mortar => L::CrewMortar,
                    r if r.is_team_weapon() => L::CrewWeapon,
                    _ => L::PickupWeapon,
                };
                V::Voice(squad_speaker(world, s)?, line)
            };
            Some(TriggerRoute {
                kind: T::WeaponCaptured,
                voice: Some(voice),
                alt: None,
                chime: Some(Fx::UiPickup),
            })
        }
        E::ResourceDenied { owner, kind } => {
            if *owner != local {
                return None;
            }
            if *kind == poz2_sim::ResourceDeniedKind::Popcap {
                let faction = owner_faction(world, *owner)?;
                Some(TriggerRoute {
                    kind: T::Popcap,
                    voice: Some(V::Intel(faction, IntelLine::Popcap)),
                    alt: None,
                    chime: Some(Fx::UiDenied),
                })
            } else {
                Some(TriggerRoute {
                    kind: T::ResourceDenied,
                    voice: None,
                    alt: None,
                    chime: Some(Fx::UiDenied),
                })
            }
        }
    }
}

/// Voice-trigger throttles (M38).
#[derive(Default)]
pub(crate) struct M38VoiceGate {
    /// Audio clock time each trigger may speak again.
    next: HashMap<TriggerKind, f32>,
    /// No two urgent shouts closer than this.
    urgent_next: f32,
    /// The shared gap between tactical barks, so a firefight never turns into spam.
    tactical_next: f32,
}

/// Gap between two urgent alerts.
pub(crate) const M38_URGENT_GAP: f32 = 0.9;
/// Gap between two tactical barks from any squad.
pub(crate) const M38_TACTICAL_GAP: f32 = 2.8;

impl M38VoiceGate {
    /// Whether `kind` spoke so lately that another of its kind is spam.
    pub(crate) fn cooling(&self, kind: TriggerKind, clock: f32) -> bool {
        self.next.get(&kind).is_some_and(|&t| clock < t)
    }

    /// Whether an urgent shout is still being spoken at `clock`.
    pub(crate) fn urgent_speaking(&self, clock: f32) -> bool {
        clock < self.urgent_next
    }

    /// Whether `kind` may speak now. Urgent alerts ignore the unit-speech clock
    /// (`voice_cd`) and the tactical gap; tactical barks wait for both.
    pub(crate) fn allows(&self, kind: TriggerKind, clock: f32, voice_cd: f32) -> bool {
        if self.cooling(kind, clock) {
            return false;
        }
        if kind.urgent() {
            clock >= self.urgent_next
        } else {
            voice_cd <= 0.0 && clock >= self.tactical_next && clock >= self.urgent_next
        }
    }

    /// Record that `kind` spoke at `clock`; returns the unit-speech hold to apply.
    pub(crate) fn spoke(&mut self, kind: TriggerKind, clock: f32) -> f32 {
        self.next.insert(kind, clock + kind.cooldown());
        if kind.urgent() {
            self.urgent_next = clock + M38_URGENT_GAP;
            self.tactical_next = self.tactical_next.max(clock + 1.5);
            1.2
        } else {
            self.tactical_next = clock + M38_TACTICAL_GAP;
            1.3
        }
    }
}

/// Loudness of the confirmation a technology order gets: over the click under it, below the
/// voices.
const RESEARCH_STARTED_GAIN: f32 = 0.60;

/// The clips of retail's `upgrade_commence` cue.
fn is_research_started_clip(path: &str) -> bool {
    ["ui/in_game/upgrade_commence.smf", "ui/in_game/upgrade_commence_03.smf"].iter().any(|clip| path.ends_with(clip))
}

/// Clicks on one squad inside this many seconds count as one burst.
pub(crate) const ANNOYED_CLICK_WINDOW: f32 = 1.2;
/// The click that earns the annoyed line. Well past a double click, a control-group tap and
/// the few clicks it takes to pick a squad out of a crowd.
pub(crate) const ANNOYED_CLICKS: u32 = 8;

/// Repeated-click tracker for the annoyed (`sla`) line.
#[derive(Default)]
pub(crate) struct ClickSpam {
    key: String,
    count: u32,
    last: f32,
    next_allowed: f32,
}

impl ClickSpam {
    /// Note a select click on `key` at `clock`; true when it should play the annoyed line.
    pub(crate) fn click(&mut self, key: &str, clock: f32) -> bool {
        if self.key == key && clock - self.last <= ANNOYED_CLICK_WINDOW {
            self.count += 1;
        } else {
            self.key.clear();
            self.key.push_str(key);
            self.count = 1;
        }
        self.last = clock;
        if self.count >= ANNOYED_CLICKS && clock >= self.next_allowed {
            self.count = 0;
            self.next_allowed = clock + 4.0;
            return true;
        }
        false
    }
}

/// What a vanished grenade becomes when it bursts (M38 explosion banks).
fn explosive_for_grenade(g: &poz2_sim::ActiveGrenade) -> Option<WeaponSound> {
    match g.payload {
        GrenadePayload::SatchelCharge => Some(WeaponSound::Satchel),
        GrenadePayload::BundleGrenade => Some(WeaponSound::BundleGrenade),
        GrenadePayload::RifleGrenade => Some(WeaponSound::FragGrenade),
        GrenadePayload::Blast if !g.source_mortar && !g.source_role.is_vehicle() => {
            let travel = (g.target_x - g.start_x).hypot(g.target_z - g.start_z);
            (travel < 26.0 && g.fuse_total < 3.0).then_some(WeaponSound::FragGrenade)
        }
        _ => None,
    }
}

/// Close-range gain of an explosive's burst.
pub(crate) fn explosive_gain(sound: WeaponSound) -> f32 {
    match sound {
        WeaponSound::Satchel | WeaponSound::Mine => MIX_MINE_GAIN,
        WeaponSound::AtGrenade => MIX_AT_IMPACT_GAIN,
        WeaponSound::BundleGrenade => MIX_EXPLOSION_GAIN + 0.02,
        _ => MIX_EXPLOSION_GAIN,
    }
}

/// M38 director state.
#[derive(Default)]
pub(crate) struct M38State {
    pub(crate) gate: M38VoiceGate,
    pub(crate) clicks: ClickSpam,
    pub(crate) pin_calls: PinCalls,
    chime_cd: f32,
    /// Grenades in the air: what each becomes and where it lands.
    grenades: HashMap<u32, (Option<WeaponSound>, f32, f32)>,
    /// Grenades gone this frame or recently, by kind, landing spot and clock time.
    landed: Vec<(WeaponSound, f32, f32, f32)>,
    turret_yaw: HashMap<u32, f32>,
    turret_cd: f32,
    creak_cd: f32,
    build_cd: f32,
    weld_cd: f32,
    weld_beat: u32,
    /// The vehicle whose engine is heard and whether it was moving (hysteresis).
    engine_squad: Option<(u32, bool)>,
    /// A loop spawned this frame (it joins the query next frame).
    engine_pending: Option<(EngineSound, bool)>,
}

impl M38State {
    fn tick(&mut self, dt: f32) {
        for cd in [
            &mut self.chime_cd,
            &mut self.turret_cd,
            &mut self.creak_cd,
            &mut self.build_cd,
            &mut self.weld_cd,
        ] {
            *cd = (*cd - dt).max(0.0);
        }
    }
}

/// One per-vehicle engine loop (M38): an idle or a moving loop for one engine.
#[derive(Component)]
pub struct M38EngineLoop {
    sound: EngineSound,
    moving: bool,
    level: f32,
    /// Smoothed stereo pan of the vehicle it voices (M47).
    pan: f32,
}

/// Speed (m/s) above which an idling vehicle counts as moving, and below which a moving
/// one drops back to idle.
const ENGINE_MOVE_ON: f32 = 0.6;
const ENGINE_MOVE_OFF: f32 = 0.25;

/// `(squad, engine, moving, gain, pan)` of the engine to voice.
type LoudestEngine = (u32, EngineSound, bool, f32, f32);

/// The loudest engine near the camera.
fn loudest_engine(
    sim: &SimResource,
    ear: CameraEar,
    prev: Option<(u32, bool)>,
    phase: f32,
) -> Option<LoudestEngine> {
    let mut best: Option<LoudestEngine> = None;
    for s in sim.world.squads.values() {
        if !s.role.is_vehicle()
            || s.models == 0
            || s.total_hp() <= 0.0
            || s.engine_destroyed
            || s.abandoned_vehicle
        {
            continue;
        }
        let Some(faction) = owner_faction(&sim.world, s.owner) else {
            continue;
        };
        let Some((engine, class)) =
            vehicle_engine(faction, s.role, &s.retail_squad, &s.display_name)
        else {
            continue;
        };
        let was_moving = prev.is_some_and(|(id, m)| id == s.id && m);
        let moving = s.cur_speed
            > if was_moving {
                ENGINE_MOVE_OFF
            } else {
                ENGINE_MOVE_ON
            };
        let dist = ear.distance(s.x, s.z);
        let mut gain = m38_engine_gain(class, moving, dist) * ear.engine_zoom();
        if s.engine_damaged {
            gain = (gain * damaged_engine_factor(phase)).min(MIX_ENGINE_LOOP_GAIN * 1.2);
        }
        if best.is_none_or(|(_, _, _, g, _)| gain > g) {
            best = Some((s.id, engine, moving, gain, ear.pan(s.x, s.z)));
        }
    }
    best.filter(|b| b.3 > INAUDIBLE_GAIN * 0.5)
}

// The sinks of the music, the tank loop and the ambience bed are changed in one system: each
// query says that it leaves the others' alone.
type TankLoopQuery<'w, 's, 'a> =
    Query<'w, 's, &'a mut AudioSink, (With<TankEngineLoop>, Without<AmbientMusicTrack>, Without<CombatMusicTrack>)>;
type AmbienceBedQuery<'w, 's, 'a, 'b> = Query<
    'w,
    's,
    (Entity, &'a mut AmbienceBedLoop, Option<&'b mut AudioSink>),
    (Without<AmbientMusicTrack>, Without<CombatMusicTrack>, Without<TankEngineLoop>),
>;

/// Engine-loop query (M47: spatial sinks, with the emitter's transform to pan them).
type EngineLoopQuery<'w, 's, 'a, 'b, 'c> = Query<
    'w,
    's,
    (
        Entity,
        &'a mut M38EngineLoop,
        Option<&'b mut SpatialAudioSink>,
        &'c mut Transform,
    ),
>;

/// Crossfade the per-vehicle engine loops toward the loudest engine near the camera.
#[allow(clippy::too_many_arguments)]
fn update_m38_engines(
    commands: &mut Commands,
    director: &mut AudioDirector,
    bank: &AudioBank,
    sim: &SimResource,
    ear: CameraEar,
    dt: f32,
    master: f32,
    loops: &mut EngineLoopQuery<'_, '_, '_, '_, '_>,
) {
    let target = loudest_engine(sim, ear, director.m38.engine_squad, director.engine_phase);
    director.m38.engine_squad = target.map(|(id, _, moving, _, _)| (id, moving));
    let want = target
        .filter(|(_, e, m, _, _)| !bank.m38.pool(M38Key::Engine(*e, *m)).is_empty())
        .map(|(_, e, m, g, p)| (e, m, g, p));
    let mut have_wanted = false;
    for (entity, mut lp, sink, mut tf) in loops.iter_mut() {
        let goal = match want {
            Some((e, m, g, p)) if e == lp.sound && m == lp.moving => {
                have_wanted = true;
                // Glide the pan as the vehicle or the camera moves, no jumps.
                lp.pan = approach(lp.pan, p, dt).clamp(-1.0, 1.0);
                g
            }
            _ => 0.0,
        };
        lp.level = approach(lp.level, goal, dt);
        let pos = spatial_emitter_pos(lp.pan);
        if tf.translation.distance_squared(pos) > 1e-6 {
            tf.translation = pos;
        }
        if let Some(mut sink) = sink {
            sink.set_volume(Volume::Linear(looping_volume(lp.level, master) * spatial_compensation(lp.pan)));
        }
        if goal == 0.0 && lp.level == 0.0 {
            commands.entity(entity).despawn();
        }
    }
    if let Some((e, m, _, p)) = want
        && !have_wanted && director.m38.engine_pending != Some((e, m)) {
            let handle = director.pick(bank.m38.pool(M38Key::Engine(e, m)));
            if let Some(h) = handle {
                let pos = spatial_emitter_pos(p);
                commands.spawn((
                    AudioPlayer::new(h),
                    PlaybackSettings::LOOP
                        .with_volume(Volume::Linear(0.0))
                        .with_spatial(true)
                        .with_spatial_scale(SpatialScale::new(1.0)),
                    Transform::from_translation(pos),
                    GlobalTransform::from_translation(pos),
                    M38EngineLoop {
                        sound: e,
                        moving: m,
                        level: 0.0,
                        pan: pos.x / SPATIAL_EMITTER_REACH,
                    },
                ));
                director.m38.engine_pending = Some((e, m));
                return;
            }
        }
    director.m38.engine_pending = None;
}

fn silence_m38_engines(loops: &mut EngineLoopQuery<'_, '_, '_, '_, '_>) {
    for (_, mut lp, sink, _) in loops.iter_mut() {
        lp.level = 0.0;
        if let Some(mut sink) = sink {
            sink.set_volume(Volume::Linear(0.0));
        }
    }
}

/// Turret traverse, track creak, construction hammering and welding near the camera,
/// once per sim tick.
fn observe_m38_foley(
    commands: &mut Commands,
    director: &mut AudioDirector,
    bank: &AudioBank,
    sim: &SimResource,
    ear: CameraEar,
) {
    let tick_secs = 1.0 / poz2_sim::SIM_TICK_HZ as f32;
    let mut turret: Option<(f32, bool, Bearing)> = None;
    let mut creak: Option<(f32, Bearing)> = None;
    let mut build: Option<(f32, bool, Bearing)> = None;
    let mut weld: Option<(f32, Bearing)> = None;
    let mut yaws = HashMap::new();
    for s in sim.world.squads.values() {
        if s.models == 0 {
            continue;
        }
        let Spot { gain: atten, pan } = ear.locate(SoundRange::Near, s.x, s.z);
        if s.role.is_vehicle() {
            yaws.insert(s.id, s.turret_yaw);
            if let Some(prev) = director.m38.turret_yaw.get(&s.id) {
                let mut d = s.turret_yaw - prev;
                while d > std::f32::consts::PI {
                    d -= std::f32::consts::TAU;
                }
                while d < -std::f32::consts::PI {
                    d += std::f32::consts::TAU;
                }
                if d.abs() / tick_secs > 0.35 && atten >= 0.12 {
                    let heavy = !matches!(s.role, SquadRole::ScoutVehicle | SquadRole::Halftrack);
                    if turret.is_none_or(|(a, _, _)| atten > a) {
                        turret = Some((atten, heavy, pan));
                    }
                }
            }
            let tracked = matches!(
                s.role,
                SquadRole::LightTank | SquadRole::TankDestroyer | SquadRole::AssaultGun
            );
            if tracked
                && s.cur_speed > 0.8
                && atten >= 0.15
                && creak.is_none_or(|(a, _)| atten > a)
            {
                creak = Some((atten, pan));
            }
            continue;
        }
        if s.cur_speed > 0.3 || atten < 0.10 {
            continue;
        }
        match s.order {
            poz2_sim::OrderKind::ConstructBuilding(_) => {
                if build.is_none_or(|(a, _, _)| atten > a) {
                    build = Some((atten, false, pan));
                }
            }
            poz2_sim::OrderKind::ConstructDefense(_) => {
                if build.is_none_or(|(a, _, _)| atten > a) {
                    build = Some((atten, true, pan));
                }
            }
            poz2_sim::OrderKind::RepairVehicle(_) | poz2_sim::OrderKind::RepairBaseModule(_)
                if weld.is_none_or(|(a, _)| atten > a) => {
                    weld = Some((atten, pan));
                }
            _ => {}
        }
    }
    director.m38.turret_yaw = yaws;
    let m38 = |d: &mut AudioDirector, fx: Fx| d.pick(bank.m38.pool(M38Key::Fx(fx)));
    if let Some((atten, heavy, pan)) = turret
        && director.m38.turret_cd <= 0.0
    {
        let fx = if heavy {
            Fx::TurretLarge
        } else {
            Fx::TurretSmall
        };
        let h = m38(director, fx);
        play_at(commands, h, atten * MIX_FOLEY_GAIN, pan);
        director.m38.turret_cd = 1.6;
    }
    if let Some((atten, pan)) = creak
        && director.m38.creak_cd <= 0.0
    {
        let h = m38(director, Fx::TrackCreak);
        play_at(commands, h, atten * MIX_FOLEY_GAIN * 0.85, pan);
        director.m38.creak_cd = 3.0 + (director.clock * 1.7).sin().abs() * 2.0;
    }
    if let Some((atten, defense, pan)) = build
        && director.m38.build_cd <= 0.0
    {
        let fx = if defense && director.m38.weld_beat.is_multiple_of(2) {
            Fx::Sandbag
        } else {
            Fx::Hammer
        };
        let h = m38(director, fx);
        play_at(commands, h, atten * MIX_FOLEY_GAIN, pan);
        director.m38.weld_beat = director.m38.weld_beat.wrapping_add(1);
        director.m38.build_cd = 0.9 + (director.clock * 2.3).sin().abs() * 0.5;
    }
    if let Some((atten, pan)) = weld
        && director.m38.weld_cd <= 0.0
    {
        let beat = director.m38.weld_beat;
        let h = m38(director, Fx::WeldLoop);
        play_timed(commands, h, atten * MIX_FOLEY_GAIN * 0.9, 1.3, pan);
        let accent = if beat.is_multiple_of(2) {
            Fx::WeldZap
        } else {
            Fx::RepairMetal
        };
        let a = m38(director, accent);
        play_at(commands, a, atten * MIX_FOLEY_GAIN * 0.8, pan);
        director.m38.weld_beat = beat.wrapping_add(1);
        director.m38.weld_cd = 1.6;
    }
}

/// Pick the clip for one trigger voice.
fn trigger_voice_pool(bank: &AudioBank, voice: TriggerVoice) -> &[Handle<AudioSource>] {
    match voice {
        TriggerVoice::Voice(s, l) => m38_voice_pool(bank, s, l),
        TriggerVoice::Intel(f, l) => m38_intel_pool(bank, f, l),
        TriggerVoice::Casualty(f) => bank.m38.pool(M38Key::Casualty(f)),
    }
}

/// Speak this tick's sim voice triggers for the local player: at most one urgent alert
/// and one tactical bark, each behind its own cooldowns. An alert that only lost its turn
/// waits in the [`AlertQueue`] while it is still news.
fn observe_voice_triggers(
    commands: &mut Commands,
    director: &mut AudioDirector,
    bank: &AudioBank,
    sim: &SimResource,
    ear: CameraEar,
) {
    let (world, local, clock) = (&sim.world, sim.local_player_id, director.clock);
    let mut routes = placed_trigger_routes(world, &world.last_voice_events, local);
    routes.extend(incoming_fire_routes(world, local).into_iter().map(|r| (r, None)));
    routes.extend(director.hulls.look(world, local).into_iter().map(|(r, at)| (r, Some(at))));
    for (r, _) in &routes {
        if let Some(fx) = r.chime
            && director.m38.chime_cd <= 0.0
        {
            let h = director.pick(bank.m38.pool(M38Key::Fx(fx)));
            play_voice(commands, h, MIX_ALERT_CHIME_GAIN);
            director.m38.chime_cd = 0.35;
        }
    }
    for (r, at) in routes {
        director.alerts.push(r, at.is_some_and(|(x, z)| ear.off_screen(x, z)), clock);
    }
    let mut urgent_spoke = false;
    let mut tactical_spoke = false;
    for waiting in director.alerts.take(clock) {
        let r = waiting.route;
        let urgent = r.kind.urgent();
        if director.m38.gate.cooling(r.kind, clock) {
            // Said a moment ago: this one is not news.
            continue;
        }
        if (urgent && urgent_spoke)
            || (!urgent && (tactical_spoke || urgent_spoke))
            || !director.m38.gate.allows(r.kind, clock, director.voice_cd)
        {
            director.alerts.put_back(waiting);
            continue;
        }
        let Some(voice) = r.voice else {
            continue;
        };
        if let TriggerVoice::Intel(f, l) = voice {
            // Announcer lines queue with the rest of the announcer, at the front.
            if m38_intel_pool(bank, f, l).is_empty() && !bank.speechless {
                continue;
            }
            enqueue_announcer_front(director, AnnouncerCue::Intel(f, l));
        } else {
            let mut pool = trigger_voice_pool(bank, voice);
            if pool.is_empty() {
                pool = r.alt.map_or(&[][..], |a| trigger_voice_pool(bank, a));
            }
            let mut gain = if urgent {
                MIX_UNIT_SHOUT_GAIN
            } else {
                MIX_UNIT_ORDER_GAIN
            };
            if pool.is_empty() && urgent && bank.speechless {
                (pool, gain) = (&bank.m31.alert_chime, MIX_ALERT_CHIME_GAIN);
            }
            if pool.is_empty() {
                continue;
            }
            let h = director.pick(pool);
            play_voice(commands, h, gain);
        }
        let hold = director.m38.gate.spoke(r.kind, clock);
        director.voice_cd = director.voice_cd.max(hold);
        if urgent {
            urgent_spoke = true;
        } else {
            tactical_spoke = true;
        }
    }
}

/// An urgent announcer line goes ahead of the queue (behind a victory or defeat).
fn enqueue_announcer_front(director: &mut AudioDirector, cue: AnnouncerCue) {
    if director.announcer_queue.contains(&cue) {
        return;
    }
    let at = director
        .announcer_queue
        .iter()
        .take_while(|c| matches!(c, AnnouncerCue::Victory | AnnouncerCue::Defeat))
        .count();
    director.announcer_queue.insert(at, cue);
    director.announcer_queue.truncate(5);
}

/// Select / order barks: a vehicle keeps its crew bank (M25) and the legacy pools; foot
/// soldiers speak with their own retail cast (M38), then the legacy pools.
#[allow(clippy::too_many_arguments)]
fn m38_unit_voice_pool<'a>(
    bank: &'a AudioBank,
    faction: Faction,
    role: SquadRole,
    retail_squad: &str,
    name: &str,
    is_mortar: bool,
    order: bool,
) -> &'a [Handle<AudioSource>] {
    if !role.is_vehicle() {
        let speaker = speaker_for_squad(faction, role, retail_squad, name, is_mortar);
        let line = if order {
            VoiceLine::Order
        } else {
            VoiceLine::Select
        };
        let own = bank.m38.pool(M38Key::Voice(speaker, line));
        if !own.is_empty() {
            return own;
        }
    }
    let legacy = squad_voice_pool(bank, faction, role, retail_squad, name, is_mortar, order);
    if !legacy.is_empty() {
        return legacy;
    }
    let speaker = speaker_for_squad(faction, role, retail_squad, name, is_mortar);
    m38_voice_pool(
        bank,
        speaker,
        if order {
            VoiceLine::Order
        } else {
            VoiceLine::Select
        },
    )
}

/// How a cannon round ends, for the ear.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ShellLanding {
    /// Off a plate it could not pierce: a ringing whine.
    Deflected,
    /// Through the armour: a heavy crunch of metal.
    Pierced,
    /// Into anything else: a high-explosive burst.
    Burst,
}

/// Landings one tick plays, the loudest first.
pub(crate) const MAX_SHELL_LANDINGS: usize = 8;
/// How near a shot's end a wreck lies that its round may have made (m).
const KILLED_HULL_WITHIN_M: f32 = 3.5;

/// What `shot` does where it lands; `None` for a miss, small arms, flame or a rocket salvo.
pub(crate) fn shell_landing(world: &SimWorld, shot: &ShotEvent) -> Option<ShellLanding> {
    if !shot.is_cannon
        || !shot.hit
        || crate::shot_from_rocket_artillery(world, shot)
        || crate::vehicle_flame_nozzle(world, shot).is_some()
    {
        return None;
    }
    // A round that kills has already turned its target into a wreck. Men fighting beside an
    // old one are what was shot at, not the wreck.
    let near = |x: f32, z: f32, within: f32| (x - shot.to.0).hypot(z - shot.to.1) < within;
    let killed = || {
        world.wrecks.iter().any(|w| near(w.x, w.z, KILLED_HULL_WITHIN_M))
            && !world.squads.values().any(|s| s.team != shot.team && s.models > 0 && near(s.x, s.z, KILLED_HULL_WITHIN_M))
    };
    Some(match (crate::shot_hits_vehicle(world, shot), shot.penetrated) {
        (true, false) => ShellLanding::Deflected,
        (true, true) => ShellLanding::Pierced,
        (false, true) if killed() => ShellLanding::Pierced,
        _ => ShellLanding::Burst,
    })
}

/// The clips of a landing. A bank with a pool missing borrows the nearest sound, so no
/// landing falls silent.
fn shell_landing_pool(bank: &AudioBank, landing: ShellLanding) -> &[Handle<AudioSource>] {
    let (ring, crunch, burst) = (&bank.shell_ricochet, &bank.armor_pierced, &bank.shell_impact);
    let [first, second, third] = match landing {
        ShellLanding::Deflected => [ring, crunch, burst],
        ShellLanding::Pierced => [crunch, burst, ring],
        ShellLanding::Burst => [burst, crunch, ring],
    };
    or_pool(first, or_pool(second, third))
}

/// Loudness of a landing at the camera: a 20 mm round pings, a 122 mm one slams.
pub(crate) fn shell_landing_gain(bore_mm: f32) -> f32 {
    MIX_SHELL_IMPACT_GAIN * (bore_mm / 76.0).powf(0.45).clamp(0.5, 1.25)
}

/// Whether `shot` is a bomb a mortar pit has only just lobbed (#54). The sim notes it as it
/// leaves the tube; its explosion or its cloud is heard when it comes down.
fn lands_later(world: &SimWorld, shot: &ShotEvent) -> bool {
    emplacement_weapon(world, shot)
        .is_some_and(|e| matches!(e.weapon, EmplacementWeapon::Route(r) if r.family == WeaponFamily::Mortar))
}

/// Every cannon round that lands this tick is heard where it lands. This used to hang off
/// the report of the gun: a gun held by its gate, over the tick's budget, out of earshot, or
/// an autocannon, swallowed the ricochet or the hit with it.
fn play_shell_landings(commands: &mut Commands, director: &mut AudioDirector, bank: &AudioBank, world: &SimWorld, ear: CameraEar) {
    let mut landings: Vec<(f32, Bearing, ShellLanding)> = Vec::new();
    for shot in &world.last_shots {
        let Some(landing) = shell_landing(world, shot).filter(|_| !lands_later(world, shot)) else {
            continue;
        };
        let shooter = emplacement_weapon(world, shot).map(|e| e.key).or_else(|| shot_shooter(world, shot).map(|s| s.id));
        if ordnance::is_barrage_order(world, &director.seen_grenade_ids, shot, shooter) {
            continue;
        }
        let Spot { gain, pan } = ear.locate(SoundRange::Medium, shot.to.0, shot.to.1);
        if gain > INAUDIBLE_GAIN {
            let bore = crate::battle_fx::shot_bore_mm(world, shot);
            landings.push((gain * shell_landing_gain(bore), pan, landing));
        }
    }
    landings.sort_by(|a, b| b.0.total_cmp(&a.0));
    for (gain, pan, landing) in landings.into_iter().take(MAX_SHELL_LANDINGS) {
        let clip = director.pick(shell_landing_pool(bank, landing));
        play_at(commands, clip, gain, pan);
    }
}

/// Play one shot through its own retail weapon bank (M38). `None` when the bank is empty
/// (the legacy routing plays instead); otherwise whether a report actually started (a
/// live per-gun or shared gate swallows the rest).
fn play_m38_shot(
    commands: &mut Commands,
    director: &mut AudioDirector,
    bank: &AudioBank,
    shot: &ShotEvent,
    route: WeaponRoute,
    key: u32,
    at: Spot,
) -> Option<bool> {
    let pool = m38_weapon_pool(bank, route.sound);
    if pool.is_empty() {
        return None;
    }
    let Spot { gain: atten, pan } = at;
    let gain = route.family.gain();
    let played = match route.family {
        f if f.is_burst() => {
            // BUG-231: a team HMG plays its own retail body, mech layer and loudness trim,
            // as the legacy team-weapon path did; the M38 route had dropped all three.
            let (body, mech, trim) = match hmg_kind_for_sound(route.sound)
                .filter(|_| f == WeaponFamily::Hmg)
                .map(|k| k.index())
                .filter(|&i| !bank.m31.hmg_body[i].is_empty())
            {
                Some(i) => (
                    &bank.m31.hmg_body[i][..],
                    &bank.m31.hmg_mech[i][..],
                    bank.m31.hmg_trim[i].max(1.0),
                ),
                None => (pool, &[][..], 1.0),
            };
            start_hmg_burst(
                commands,
                director,
                body,
                mech,
                &bank.mg_impact,
                key,
                atten,
                pan,
                HMG_BURST_GATE,
                gain * trim,
                f == WeaponFamily::Hmg,
            )
        }
        WeaponFamily::Autocannon | WeaponFamily::AtRifle => {
            // Per-gun gate: a 20 mm burst or an AT-rifle volley is several distinct
            // reports, never a smear, and one gun never silences another.
            let gate_key = key ^ 0x2000_0000;
            if director.at_gun_left.get(&gate_key).copied().unwrap_or(0.0) > 0.0 {
                return Some(false);
            }
            let h = director.pick(pool);
            play_at(commands, h, atten * gain, pan);
            let gate = match route.sound {
                WeaponSound::Ac20Polsten => 1.1,
                _ if route.family == WeaponFamily::AtRifle => 0.4,
                _ => 0.24,
            };
            director.at_gun_left.insert(gate_key, gate);
            true
        }
        f if f.is_cannon() => {
            // M66 (BUG-242): each gun holds its own gate. One clock shared by every
            // cannon on the field dropped a Cromwell's report whenever any other tank
            // had fired in the last 0.18 s, leaving only its shell's burst.
            let gate_key = key ^ 0x4000_0000;
            if director.at_gun_left.get(&gate_key).copied().unwrap_or(0.0) > 0.0 {
                return Some(false);
            }
            let h = director.pick(pool);
            play_at(commands, h, atten * gain, pan);
            // The retail `.bsc`'s second playlist: the Cromwell's 105 mm body, the
            // Valentine's 90 mm body, the Firefly's 37 mm layer, the 25-pounder's 105 mm.
            let layer = cannon_layer_pool(bank, route.sound, shot.weapon_stem.as_str());
            if !layer.is_empty() {
                let l = director.pick(layer);
                play_at(commands, l, atten * gain * MIX_CANNON_LAYER_GAIN, pan);
            }
            director.at_gun_left.insert(gate_key, CANNON_GUN_GATE);
            director.cannon_cd = CANNON_GUN_GATE;
            true
        }
        WeaponFamily::Launcher => {
            if director.rocket_cd > 0.0 {
                return Some(false);
            }
            let h = director.pick(pool);
            play_at(commands, h, atten * gain, pan);
            director.rocket_cd = 0.12;
            true
        }
        WeaponFamily::Explosive => {
            // A thrown AT grenade's flight is silent: it bangs on the armour it hits.
            if !(shot.hit && route.sound == WeaponSound::AtGrenade) {
                return Some(false);
            }
            let h = director.pick(pool);
            play_at(commands, h, atten * explosive_gain(route.sound), pan);
            true
        }
        WeaponFamily::Mortar => {
            // One thump per tube: a mortar pit and a mortar team each gate alone.
            let gate_key = key ^ 0x3000_0000;
            if director.at_gun_left.get(&gate_key).copied().unwrap_or(0.0) > 0.0 {
                return Some(false);
            }
            let h = director.pick(pool);
            play_at(commands, h, atten * gain, pan);
            director.at_gun_left.insert(gate_key, MORTAR_TUBE_GATE);
            true
        }
        WeaponFamily::Sniper => {
            if director.sniper_cd > 0.0 {
                return Some(false);
            }
            let h = director.pick(pool);
            play_at(commands, h, atten * gain, pan);
            director.sniper_cd = 0.45;
            true
        }
        _ => {
            if director.rifle_cd > 0.0 {
                return Some(false);
            }
            let h = director.pick(pool);
            play_at(commands, h, atten * gain, pan);
            director.rifle_cd = RIFLE_CD;
            true
        }
    };
    Some(played)
}

/// Track grenades in the air so the burst can be told apart: a satchel, a bundle, a
/// frag (M38). Records the ones that vanished this frame.
fn track_m38_grenades(director: &mut AudioDirector, sim: &SimResource) {
    let clock = director.clock;
    let live: HashSet<u32> = sim.world.grenades.iter().map(|g| g.id).collect();
    let mut gone = Vec::new();
    director.m38.grenades.retain(|id, v| {
        if live.contains(id) {
            true
        } else {
            gone.push(*v);
            false
        }
    });
    for (kind, x, z) in gone {
        if let Some(kind) = kind {
            director.m38.landed.push((kind, x, z, clock));
        }
    }
    director.m38.landed.retain(|l| clock - l.3 < 1.0);
    for g in &sim.world.grenades {
        director.m38.grenades.entry(g.id).or_insert((
            explosive_for_grenade(g),
            g.target_x,
            g.target_z,
        ));
    }
}

/// The explosive behind a fresh blast at `(x, z)`: a mine this tick, or a grenade that
/// just landed there.
fn m38_explosive_at(
    director: &mut AudioDirector,
    mine: bool,
    x: f32,
    z: f32,
) -> Option<WeaponSound> {
    if mine {
        return Some(WeaponSound::Mine);
    }
    let i = director
        .m38
        .landed
        .iter()
        .position(|l| (l.1 - x).hypot(l.2 - z) < 4.0)?;
    Some(director.m38.landed.swap_remove(i).0)
}

// ---------------------------------------------------------------------------
// M38b: the rest of the battlefield. Air support, heavy artillery and rockets, smoke and
// flares, destruction, crushing, ice and garrison foley, and one quiet per-biome ambience
// bed. Every bank is a retail `Sound.sga` prefix the game's own `.bsc` files point at:
// `abilities/stuka_dive.bsc` -> `stuka_bombing_run` (the Jericho-trumpet dive),
// `stuka_7_39mm_cal_fire.bsc` -> `mg_42_fast_fire_lp`, `p47_thunderbolt_50cal_fire.bsc`,
// `il2m_sturmovik_50cal_fire.bsc`, `uk_hawker_typhoon_20mm_fire.bsc`,
// `*_shot_down.bsc` -> `pe_henschel_crash`, `plane_crash_explosion.bsc`,
// `walking_stuka_shot.bsc` / `walking_stuka_tracer.bsc`, `nebelwerfer_shot.bsc` /
// `nebelwerfer_tracer.bsc`, `uk_projector_no_8_mk1_rockets_shot.bsc` (Land Mattress),
// `artillery_offmap_fire.bsc`, `artillery_railway_offmap_fire.bsc`,
// `m23_smoke_grenade.bsc`, `flare_mine.bsc`, `demolition_charge.bsc`,
// `collapse/brick_wall_huge.bsc`, `vehicle_destroy_01.bsc`, `tank_death_brewup.bsc`,
// `tank_brew_death_metal.bsc`, `ice_cracks.bsc`, `ice_cracks_large.bsc`.
// ---------------------------------------------------------------------------

/// One M38b soundscape pool.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Scape {
    // Air support.
    StukaDive,
    StukaFlyby,
    P47Flyby,
    TyphoonFlyby,
    TransportFlyby,
    StrafeMg42,
    Strafe50cal,
    StrafeDshk,
    Strafe20mm,
    BombWhistle,
    BombImpact,
    FlakGun,
    FlakBurst,
    PlaneDown,
    PlaneCrash,
    ParachuteOpen,
    CrateLand,
    // Heavy artillery, screaming rockets, smoke and flares.
    WalkingStukaLaunch,
    WalkingStukaScream,
    NebelLaunch,
    RocketScream,
    MattressLaunch,
    RocketTrail,
    OffmapBoom,
    RailwayBoom,
    SeismicRumble,
    SmokePop,
    SmokeHiss,
    FlareLaunch,
    FlareBurn,
    DemoCrack,
    DemoDebris,
    // Destruction and battlefield foley.
    CollapseBrick,
    CollapseWood,
    CollapseDust,
    WallBreach,
    BaseCollapse,
    VehicleDeath,
    VehicleBrewup,
    AmmoRack,
    WreckCrush,
    CrushWood,
    CrushTree,
    CrushBrick,
    CrushBrush,
    WireSnap,
    IceCrack,
    IceBreak,
    DoorThud,
    GearRustle,
    VaultLand,
    // Ambience beds.
    AmbTemperate,
    AmbWinter,
    AmbUrban,
    AmbUrbanWinter,
}

/// Every soundscape pool: its retail prefix under `data/sound/wav/` and the most clips
/// it keeps. Long clips (the dive, the transport flyby, the beds) keep one.
pub(crate) const SCAPE_PREFIXES: [(Scape, &str, usize); 55] = {
    use Scape as S;
    [
        (S::StukaDive, "abilities/stuka_bombing/stuka_bombing_run", 1),
        (
            S::StukaFlyby,
            "vehicles/stukka_aircraft/stukka_passbys/stuka_passbys_0",
            3,
        ),
        (
            S::P47Flyby,
            "vehicles/p47_thunderbolt_aircraft/p47_passbys_0",
            3,
        ),
        (
            S::TyphoonFlyby,
            "vehicles/british_hawker_typhoon/hawker_typhoon_passbys_0",
            3,
        ),
        (
            S::TransportFlyby,
            "vehicles/zzz_legacy/aircraft/supply_plane/cargo_plane_flyby_0",
            1,
        ),
        (
            S::StrafeMg42,
            "weapons/mg42/mg_42_shots/mg_42_fast_fire_lp_",
            2,
        ),
        (
            S::Strafe50cal,
            "weapons/aef/hmg_50cal_alt/mg_50cal_fire_v2_75ms_lp_",
            2,
        ),
        (
            S::StrafeDshk,
            "weapons/dshk_38_50_cal/dshk38_50cal_shots/dshk_28_50_cal_shot_100ms_lp_",
            2,
        ),
        (
            S::Strafe20mm,
            "weapons/cannon/british/polsen_20mm_75ms_fire_lp_",
            2,
        ),
        (
            S::BombWhistle,
            "weapons/artillery/shells_incoming/500lb_bomb_whistle_",
            1,
        ),
        (
            S::BombImpact,
            "weapons/artillery/artilleryimpactstereo/artilleryimpact",
            2,
        ),
        (S::FlakGun, "weapons/cannon/british/40mm_bofors_fire_0", 3),
        (
            S::FlakBurst,
            "weapons/distanceboom/classc/distantcannon",
            3,
        ),
        (
            S::PlaneDown,
            "vehicles/zzz_legacy/aircraft/henschel/pe_henschel_crash_0",
            3,
        ),
        (
            S::PlaneCrash,
            "explosions/plane_crash_explosions/plane_crash_explosion_0",
            3,
        ),
        (
            S::ParachuteOpen,
            "foley/materials/cloth/parachute_open_",
            2,
        ),
        (S::CrateLand, "foley/construction/crate_drop_0", 2),
        (
            S::WalkingStukaLaunch,
            "weapons/west_german/walking_stuka/walking_stuka_fire_0",
            3,
        ),
        (
            S::WalkingStukaScream,
            "weapons/west_german/walking_stuka/walking_stuka_fire_trail_0",
            2,
        ),
        (S::NebelLaunch, "weapons/nebelwerfer/v2/ax_hvy_baz_hero_0", 2),
        (
            S::RocketScream,
            "weapons/nebelwerfer/nebelwerfer_tracer/nebelwerferwet1",
            2,
        ),
        (S::MattressLaunch, "weapons/katyusha/v1/katyusha_", 3),
        (S::RocketTrail, "weapons/projectile_trails/rocket_trail_0", 1),
        (
            S::OffmapBoom,
            "weapons/distanceboom/artillery/distant_gun_1",
            3,
        ),
        (
            S::RailwayBoom,
            "weapons/artillery/artilleryfirestereo/artilleryfire",
            1,
        ),
        (
            S::SeismicRumble,
            "impacts/distantimpacts/distantimpact",
            2,
        ),
        (S::SmokePop, "explosions/grenade/smoke_defense_0", 3),
        (S::SmokeHiss, "explosions/grenade/smoke_defense_smoke", 1),
        (S::FlareLaunch, "explosions/mines/flare_mine_fire", 1),
        (S::FlareBurn, "weapons/projectile_trails/flare_loop_", 1),
        (
            S::DemoCrack,
            "impacts/shell_impact_layer/impact_shell_xlarge_0",
            3,
        ),
        (
            S::DemoDebris,
            "destruction/legacy_destruction/various_destruction/various_large/satcheldestroybuilding1a",
            1,
        ),
        (
            S::CollapseBrick,
            "destruction/building_destruction/collapses/brick/huge/rock_collapse_large_",
            3,
        ),
        (
            S::CollapseWood,
            "destruction/building_destruction/collapses/wood/huge/x_x_dest_bldg_collapse_wd",
            2,
        ),
        (S::CollapseDust, "destruction/dust_debris/dust", 2),
        (
            S::WallBreach,
            "destruction/building_destruction/panel_destroys/brick/large/panel_destroy_plaster_lrg",
            2,
        ),
        (
            S::BaseCollapse,
            "explosions/soviet_building_dest_large_0",
            2,
        ),
        (
            S::VehicleDeath,
            "explosions/vehicle_destroys/vehicle_destroy_0",
            3,
        ),
        (
            S::VehicleBrewup,
            "destruction/vehicles/tank_death_brewup/tank_brewup_metal_hits_and_pops",
            1,
        ),
        (S::AmmoRack, "explosions/munitions_cases/munitions_case_0", 2),
        (
            S::WreckCrush,
            "destruction/vehicles/tank_ramming_collisions/tank_ram_impacts_0",
            2,
        ),
        (
            S::CrushWood,
            "destruction/coh2_wood_destruction/wd_sml_des_atk",
            3,
        ),
        (
            S::CrushTree,
            "destruction/legacy_destruction/foliage_destruction/foliage_medium/tree",
            2,
        ),
        (
            S::CrushBrick,
            "destruction/building_destruction/panel_destroys/brick/small/panel_destroy_plaster_sml",
            2,
        ),
        (S::CrushBrush, "destruction/crushinggrass/grassbreaks", 2),
        (S::WireSnap, "destruction/barbed_wire/hit_", 2),
        (S::IceCrack, "destruction/ice_cracks/ice_cracks_0", 3),
        (
            S::IceBreak,
            "destruction/ice_cracks_large/ice_cracks_large_0",
            3,
        ),
        (
            S::DoorThud,
            "collisions/wood/small/global_hit_wood_small_0",
            3,
        ),
        (
            S::GearRustle,
            "foley/soldiers/body/new_gear_movement/sfx_foley_gear_movement_medium",
            3,
        ),
        (
            S::VaultLand,
            "foley/_legacy/riflemendiveprone/soldierdivetoground",
            2,
        ),
        (
            S::AmbTemperate,
            "streamed/ambiences_streamed/backgrounds/field/summer/amb_field_summer_bed_",
            1,
        ),
        (
            S::AmbWinter,
            "streamed/ambiences_streamed/backgrounds/field/winter/amb_field_winter_bed_",
            1,
        ),
        (
            S::AmbUrban,
            "streamed/ambiences_streamed/backgrounds/urban/summer/amb_urban_summer_bed_wind_",
            1,
        ),
        (
            S::AmbUrbanWinter,
            "streamed/ambiences_streamed/backgrounds/urban/winter/amb_urban_winter_bed_wind_",
            1,
        ),
    ]
};

impl Scape {
    /// Most clips this pool keeps.
    pub(crate) fn cap(self) -> usize {
        SCAPE_PREFIXES
            .iter()
            .find(|(s, _, _)| *s == self)
            .map_or(0, |(_, _, n)| *n)
    }
}

// M38b mix. Air and artillery sit in the weapon band but under all unit speech;
// destruction and foley sit between the loudest engine loop and the quietest weapon; the
// ambience bed sits under the quietest idling engine. Nothing reaches 1.0.
/// A plane passing over: a prop roar that carries but never covers speech.
pub(crate) const MIX_AIR_FLYBY_GAIN: f32 = 0.66;
/// The Stuka's dive siren (Jericho trumpet), the loudest air cue.
pub(crate) const MIX_STUKA_SIREN_GAIN: f32 = 0.78;
/// Strafing cannon / MG bursts from a plane.
pub(crate) const MIX_AIR_STRAFE_GAIN: f32 = 0.62;
pub(crate) const MIX_BOMB_WHISTLE_GAIN: f32 = 0.76;
/// The heavy stereo impact layered under a bomb's blast.
pub(crate) const MIX_BOMB_IMPACT_GAIN: f32 = 0.80;
/// Flak: the AA gun's report and the sky bursts around the plane.
pub(crate) const MIX_FLAK_GAIN: f32 = 0.56;
pub(crate) const MIX_PLANE_CRASH_GAIN: f32 = 0.80;
/// Walking Stuka, Nebelwerfer and Land Mattress launches.
pub(crate) const MIX_ROCKET_LAUNCH_GAIN: f32 = 0.78;
/// The Walking Stuka is the sound one runs from: its launches and its howl carry over
/// everything else on the field.
pub(crate) const MIX_WALKING_STUKA_LAUNCH_GAIN: f32 = 1.0;
pub(crate) const MIX_WALKING_STUKA_SCREAM_GAIN: f32 = 0.98;
/// The screaming rocket tracer over a salvo.
pub(crate) const MIX_ROCKET_SCREAM_GAIN: f32 = 0.70;
/// Squad howitzers (ML-20, B-4, leFH 18, Priest, 25-pounder) leaving the barrel.
pub(crate) const MIX_HOWITZER_LAUNCH_GAIN: f32 = 0.80;
/// The far-off guns of an off-map barrage.
pub(crate) const MIX_OFFMAP_BOOM_GAIN: f32 = 0.58;
/// The deep seismic tail under a heavy blast.
pub(crate) const MIX_SEISMIC_GAIN: f32 = 0.55;
pub(crate) const MIX_SMOKE_POP_GAIN: f32 = 0.55;
pub(crate) const MIX_FLARE_POP_GAIN: f32 = 0.56;
/// The extra-large impact crack under a demolition or satchel blast.
pub(crate) const MIX_DEMO_CRACK_GAIN: f32 = 0.80;
/// Collapses, vehicle deaths and base buildings falling in.
pub(crate) const MIX_DESTRUCTION_GAIN: f32 = 0.47;
/// Ice giving way under a vehicle or a shell.
pub(crate) const MIX_ICE_BREAK_GAIN: f32 = 0.46;
/// Doors, vaults, crushing, ice cracks, hisses and other battlefield foley.
pub(crate) const MIX_SCAPE_FOLEY_GAIN: f32 = 0.43;

/// The map's broad sound world.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Biome {
    Temperate,
    Winter,
    Urban,
    UrbanWinter,
}

impl Biome {
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) const ALL: [Self; 4] = [Self::Temperate, Self::Winter, Self::Urban, Self::UrbanWinter];

    /// The retail bed that plays for this biome.
    pub(crate) fn bed(self) -> Scape {
        match self {
            Self::Temperate => Scape::AmbTemperate,
            Self::Winter => Scape::AmbWinter,
            Self::Urban => Scape::AmbUrban,
            Self::UrbanWinter => Scape::AmbUrbanWinter,
        }
    }

    /// Bed gain in calm: 0.08-0.12, always under the quietest idling engine.
    pub(crate) fn bed_gain(self) -> f32 {
        match self {
            Self::Temperate => 0.10,
            Self::Winter => 0.12,
            Self::Urban => 0.09,
            Self::UrbanWinter => 0.11,
        }
    }
}

/// Scenario names that are towns, cities and industrial ground.
const URBAN_MAP_NEEDLES: [&str; 19] = [
    "city",
    "stalingrad",
    "resistance",
    "market",
    "caen",
    "dusseldorf",
    "essen",
    "rustungswerke",
    "plunder",
    "deutz",
    "station",
    "refinery",
    "factory",
    "industrial",
    "town",
    "bialystok",
    "rails_and_metal",
    // M85: the Workshop map JD plays is `aod_railsandmetal`.
    "railsandmetal",
    "sturzdorf",
];

/// A map with this many garrisonable houses plays as a town whatever its name.
pub(crate) const URBAN_HOUSE_COUNT: usize = 55;

/// The biome of a map: winter from the climate, urban from the name or the house count.
pub(crate) fn map_biome(map_name: &str, winter: bool, houses: usize) -> Biome {
    let name = map_name.to_ascii_lowercase();
    let urban = houses >= URBAN_HOUSE_COUNT || URBAN_MAP_NEEDLES.iter().any(|n| name.contains(n));
    match (winter, urban) {
        (true, true) => Biome::UrbanWinter,
        (true, false) => Biome::Winter,
        (false, true) => Biome::Urban,
        (false, false) => Biome::Temperate,
    }
}

/// The bed's gain: its calm level, ducked a little while the fighting is loud.
pub(crate) fn ambience_bed_gain(biome: Biome, combat: f32) -> f32 {
    biome.bed_gain() * (1.0 - 0.35 * combat.clamp(0.0, 1.0))
}

/// Which plane a commander run or air strike sounds like.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum PlaneKind {
    /// Ju 87 Stuka (Wehrmacht and OKW attack runs).
    Stuka,
    /// P-47 Thunderbolt (US Forces).
    P47,
    /// Hawker Typhoon (British).
    Typhoon,
    /// IL-2 Sturmovik (Soviet).
    Il2,
    /// Recon, supply and paradrop transports (C-47, Ju 52).
    Transport,
}

/// What an attack plane does over its aimed line.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum AirRun {
    /// A Stuka dive with its siren.
    Dive,
    /// Cannon and MG bursts.
    Strafe,
    /// Level bombing: bomb whistles at each drop.
    Bomb,
    /// A plain pass (smoke runs, recon, supply).
    Pass,
}

const TRANSPORT_NEEDLES: [&str; 9] = [
    "recon", "supply", "para", "drop", "cargo", "glider", "transport", "c-47", "ju 52",
];

/// The plane behind a run called `name` by an army.
pub(crate) fn plane_kind(faction: Faction, name: &str) -> PlaneKind {
    let n = name.to_ascii_lowercase();
    if TRANSPORT_NEEDLES.iter().any(|k| n.contains(k)) {
        return PlaneKind::Transport;
    }
    if n.contains("il-2") || n.contains("il2") || n.contains("sturmovik") {
        return PlaneKind::Il2;
    }
    if n.contains("stuka") || n.contains("ju 87") || n.contains("ju-87") {
        return PlaneKind::Stuka;
    }
    if n.contains("p-47") || n.contains("p47") || n.contains("thunderbolt") {
        return PlaneKind::P47;
    }
    if n.contains("typhoon") {
        return PlaneKind::Typhoon;
    }
    match faction {
        Faction::Wehrmacht | Faction::Okw => PlaneKind::Stuka,
        Faction::UsForces => PlaneKind::P47,
        Faction::British => PlaneKind::Typhoon,
        Faction::Soviet => PlaneKind::Il2,
    }
}

/// What a run called `name` does once it reaches its line.
pub(crate) fn air_run(kind: PlaneKind, name: &str) -> AirRun {
    let n = name.to_ascii_lowercase();
    if kind == PlaneKind::Transport || n.contains("smoke") || n.contains("recon") {
        return AirRun::Pass;
    }
    let dive = || {
        if kind == PlaneKind::Stuka {
            AirRun::Dive
        } else {
            AirRun::Bomb
        }
    };
    if n.contains("bomb") || n.contains("dive") {
        return dive();
    }
    if ["strafe", "strafing", "rocket", "attack", "sturmovik", "il-2", "close air"]
        .iter()
        .any(|k| n.contains(k))
    {
        return AirRun::Strafe;
    }
    if n.contains("stuka") {
        return dive();
    }
    AirRun::Pass
}

/// The flyby bank of a plane (`None`: the IL-2, which keeps the legacy `il2_flyby` pool).
pub(crate) fn flyby_scape(kind: PlaneKind) -> Option<Scape> {
    match kind {
        PlaneKind::Stuka => Some(Scape::StukaFlyby),
        PlaneKind::P47 => Some(Scape::P47Flyby),
        PlaneKind::Typhoon => Some(Scape::TyphoonFlyby),
        PlaneKind::Transport => Some(Scape::TransportFlyby),
        PlaneKind::Il2 => None,
    }
}

/// The plane's own guns, as its retail `*_fire.bsc` routes them.
pub(crate) fn strafe_scape(kind: PlaneKind) -> Option<Scape> {
    match kind {
        PlaneKind::Stuka => Some(Scape::StrafeMg42),
        PlaneKind::P47 => Some(Scape::Strafe50cal),
        PlaneKind::Typhoon => Some(Scape::Strafe20mm),
        PlaneKind::Il2 => Some(Scape::StrafeDshk),
        PlaneKind::Transport => None,
    }
}

/// How loud the launch and the scream of a rocket launcher are.
pub(crate) fn rocket_launch_gain(launch: Scape) -> f32 {
    if launch == Scape::WalkingStukaLaunch { MIX_WALKING_STUKA_LAUNCH_GAIN } else { MIX_ROCKET_LAUNCH_GAIN }
}

pub(crate) fn rocket_scream_gain(scream: Scape) -> f32 {
    if scream == Scape::WalkingStukaScream { MIX_WALKING_STUKA_SCREAM_GAIN } else { MIX_ROCKET_SCREAM_GAIN }
}

/// The named launch of a rocket launcher, or `None` to keep the M21 Katyusha/Calliope bank.
pub(crate) fn rocket_launch_scape(name: &str, retail_squad: &str) -> Option<Scape> {
    let n = format!("{} {}", name, retail_squad).to_ascii_lowercase();
    if ["walking", "stuka zu", "stuka_zu", "wurfrahmen", "sdkfz_251_wurf"]
        .iter()
        .any(|k| n.contains(k))
    {
        Some(Scape::WalkingStukaLaunch)
    } else if n.contains("nebelwerfer") {
        Some(Scape::NebelLaunch)
    } else if n.contains("mattress") || n.contains("projector") {
        Some(Scape::MattressLaunch)
    } else {
        None
    }
}

/// The screaming tracer over a rocket salvo fired by `name`.
pub(crate) fn rocket_scream_scape(name: &str) -> Scape {
    let n = name.to_ascii_lowercase();
    if ["walking", "stuka zu", "wurfrahmen"]
        .iter()
        .any(|k| n.contains(k))
    {
        Scape::WalkingStukaScream
    } else if ["nebelwerfer", "mattress", "projector"]
        .iter()
        .any(|k| n.contains(k))
    {
        Scape::RocketScream
    } else {
        Scape::RocketTrail
    }
}

/// The M38 howitzer bank of a squad howitzer called `name`.
pub(crate) fn howitzer_sound(name: &str) -> Option<WeaponSound> {
    let n = name.to_ascii_lowercase();
    let has = |ks: &[&str]| ks.iter().any(|k| n.contains(k));
    if has(&["b-4", "b4 ", "203"]) {
        Some(WeaponSound::How203B4)
    } else if has(&["ml-20", "ml20", "ml_20", "152"]) {
        Some(WeaponSound::How152Ml20)
    } else if has(&["priest", "m7b1", "m7 "]) {
        Some(WeaponSound::How105Priest)
    } else if has(&["25-p", "25 p", "25pdr", "25-pdr", "25lb", "25_pounder", "sexton"]) {
        Some(WeaponSound::How25Pdr)
    } else if has(&[
        "lefh",
        "le.fh",
        "le_fh",
        "105mm howitzer",
        "howitzer 105",
        "howitzer_105mm",
    ]) {
        Some(WeaponSound::How105German)
    } else {
        None
    }
}

/// The crunch of a map prop by its entity blueprint.
pub(crate) fn prop_crush_scape(ebp: &str) -> Scape {
    let n = ebp.to_ascii_lowercase();
    let has = |ks: &[&str]| ks.iter().any(|k| n.contains(k));
    if crate::falling_trees::is_tree(ebp) || has(&["stump", "oak_felled"]) {
        Scape::CrushTree
    } else if has(&["bush", "hedge", "shrub", "grass", "crop", "wheat", "corn", "foliage"]) {
        Scape::CrushBrush
    } else if has(&["wall", "brick", "stone", "rubble", "ruin", "concrete", "gravestone"]) {
        Scape::CrushBrick
    } else {
        Scape::CrushWood
    }
}

/// Whether a squad is an anti-aircraft gun.
pub(crate) fn is_anti_air(name: &str, retail_squad: &str) -> bool {
    let n = format!("{} {}", name, retail_squad).to_ascii_lowercase();
    if ["251_17", "251/17", "anti-air", "anti_air"].iter().any(|k| n.contains(k)) {
        return true;
    }
    // Whole words only, so "squad" is never a quad mount.
    n.split(|c: char| !c.is_ascii_alphanumeric()).any(|w| {
        w == "aa"
            || ["flak", "ostwind", "quad", "m15", "m16", "bofors", "centaur"]
                .iter()
                .any(|k| w.starts_with(k))
    })
}

/// How far an AA gun reaches a plane (m).
pub(crate) const AA_REACH_M: f32 = 60.0;
/// A plane that vanished with at least this many seconds of its path left was shot down.
pub(crate) const PLANE_DOWN_LEFT_SECS: f32 = 1.0;

/// Throttle classes of the soundscape: one cue per class per gap, so a salvo, a blast
/// through a fence line or a smoke barrage never stacks into spam.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum ScapeGate {
    Flyby,
    Dive,
    Strafe,
    Bomb,
    Flak,
    Crash,
    Chute,
    Crate,
    Smoke,
    Flare,
    Collapse,
    Breach,
    Base,
    Vehicle,
    Wreck,
    Prop,
    Defense,
    IceCrack,
    IceBreak,
    Door,
    Vault,
    Scream,
    Offmap,
    Howitzer,
    Seismic,
    BombImpact,
}

impl ScapeGate {
    /// Seconds before this class may sound again.
    pub(crate) fn gap(self) -> f32 {
        match self {
            Self::Flyby => 1.2,
            Self::Dive => 4.0,
            Self::Strafe => 1.0,
            Self::Bomb => 0.5,
            Self::Flak => 0.35,
            Self::Crash => 2.0,
            Self::Chute | Self::Crate => 0.6,
            Self::Smoke => 0.45,
            Self::Flare => 0.8,
            Self::Collapse => 0.9,
            Self::Breach => 0.5,
            Self::Base => 1.2,
            Self::Vehicle => 0.4,
            Self::Wreck => 0.5,
            Self::Prop => 0.18,
            Self::Defense => 0.3,
            Self::IceCrack => 0.5,
            Self::IceBreak => 0.7,
            Self::Door => 0.35,
            Self::Vault => 0.3,
            Self::Scream => 0.6,
            // One report per gun of a battery, not one per barrage (M85).
            Self::Offmap => 0.22,
            Self::Howitzer => 0.3,
            Self::Seismic => 0.8,
            Self::BombImpact => 0.4,
        }
    }
}

/// One plane being followed.
#[derive(Clone, Copy, Debug)]
struct PlaneTrack {
    kind: PlaneKind,
    run: AirRun,
    on_run: bool,
    drops_done: u8,
    x: f32,
    z: f32,
    flown: f32,
    path_len: f32,
    speed: f32,
    flak_next: f32,
}

/// What the soundscape saw in the world last tick.
#[derive(Default)]
struct ScapeTrack {
    last_tick: u64,
    planes: HashMap<u32, PlaneTrack>,
    /// Paradrops in the air: released yet, and where they land.
    paradrops: HashMap<u32, (bool, f32, f32)>,
    /// Transports with paratroopers.
    troop_planes: HashSet<u32>,
    smoke: HashSet<u32>,
    flares: HashSet<u32>,
    /// Map houses: destroyed, breached faces.
    houses: HashMap<u32, (bool, u8)>,
    rubble: HashSet<u32>,
    /// Live vehicles: where, and whether a heavy hull.
    vehicles: HashMap<u32, (f32, f32, bool)>,
    props: HashSet<u32>,
    defenses: HashMap<u32, bool>,
    ice: Vec<poz2_sim::IceCellState>,
    vaulting: HashSet<u32>,
}

/// M38b soundscape state in the director.
#[derive(Default)]
pub(crate) struct ScapeState {
    seeded: bool,
    track: ScapeTrack,
    /// Audio clock time each gate opens again.
    next: HashMap<ScapeGate, f32>,
    /// Bomb drops awaiting their blast: where and until when.
    bomb_marks: Vec<(f32, f32, f32)>,
    /// The cached biome of the current map.
    biome: Option<(String, Biome)>,
    /// A bed spawned this frame (it joins the query next frame).
    bed_pending: Option<Biome>,
}

impl ScapeState {
    /// Whether `gate` may sound at `clock`; when it may, it closes for its gap.
    pub(crate) fn gate(&mut self, gate: ScapeGate, clock: f32) -> bool {
        if self.next.get(&gate).is_some_and(|&t| clock < t) {
            return false;
        }
        self.next.insert(gate, clock + gate.gap());
        true
    }

    fn emit(&mut self, out: &mut Vec<ScapeCue>, gate: ScapeGate, clock: f32, cue: ScapeCue) {
        if self.seeded && self.gate(gate, clock) {
            out.push(cue);
        }
    }

    /// The biome of `world`'s map, worked out once per map.
    fn biome_for(&mut self, world: &SimWorld) -> Biome {
        if let Some((name, b)) = &self.biome
            && *name == world.map_name
        {
            return *b;
        }
        let b = map_biome(
            &world.map_name,
            world.map().is_winter_climate(),
            world.world_buildings.len(),
        );
        self.biome = Some((world.map_name.clone(), b));
        b
    }

    /// Remember a bomb drop so the blast under it gets the heavy stereo impact.
    fn mark_bomb(&mut self, x: f32, z: f32, clock: f32) {
        self.bomb_marks.retain(|m| m.2 > clock);
        if self.bomb_marks.len() < 16 {
            self.bomb_marks.push((x, z, clock + 6.0));
        }
    }

    /// Take the bomb mark nearest `(x, z)` if one is close and fresh.
    fn take_bomb_mark(&mut self, x: f32, z: f32, clock: f32) -> bool {
        self.bomb_marks.retain(|m| m.2 > clock);
        if let Some(i) = self
            .bomb_marks
            .iter()
            .position(|m| (m.0 - x).hypot(m.1 - z) < 25.0)
        {
            self.bomb_marks.swap_remove(i);
            true
        } else {
            false
        }
    }
}

/// One soundscape event of a sim tick.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum ScapeCue {
    Flyby { kind: PlaneKind, x: f32, z: f32 },
    Dive { x: f32, z: f32 },
    Strafe { kind: PlaneKind, x: f32, z: f32 },
    BombDrop { x: f32, z: f32 },
    /// Flak bursting around a plane at `(x, z)`, fired by the gun at `gun`.
    Flak { x: f32, z: f32, gun: (f32, f32) },
    PlaneDown { x: f32, z: f32 },
    ParachuteOpen { x: f32, z: f32 },
    CrateLand { x: f32, z: f32 },
    Smoke { x: f32, z: f32 },
    Flare { x: f32, z: f32 },
    Collapse { x: f32, z: f32, brick: bool },
    Breach { x: f32, z: f32 },
    BaseCollapse { x: f32, z: f32 },
    VehicleDeath { x: f32, z: f32, heavy: bool },
    WreckCrush { x: f32, z: f32 },
    Crush { x: f32, z: f32, sound: Scape },
    WireSnap { x: f32, z: f32 },
    IceCrack { x: f32, z: f32 },
    IceBreak { x: f32, z: f32 },
    Door { x: f32, z: f32 },
    Vault { x: f32, z: f32 },
}

/// The nearest enemy anti-air gun of `team` within reach of `(x, z)`.
fn nearest_enemy_aa(world: &SimWorld, team: TeamId, x: f32, z: f32) -> Option<(f32, f32)> {
    let mut best: Option<(f32, (f32, f32))> = None;
    let mut consider = |gx: f32, gz: f32| {
        let d = (gx - x).hypot(gz - z);
        if d <= AA_REACH_M && best.is_none_or(|(bd, _)| d < bd) {
            best = Some((d, (gx, gz)));
        }
    };
    for s in world.squads.values() {
        if s.team != team && s.models > 0 && is_anti_air(&s.display_name, &s.retail_squad) {
            consider(s.x, s.z);
        }
    }
    for f in &world.field_defenses {
        if f.team != team
            && !f.destroyed
            && f.kind == poz2_sim::FieldDefenseKind::Bofors
            && f.build_progress >= 1.0
        {
            consider(f.x, f.z);
        }
    }
    best.map(|b| b.1)
}

/// Heavy hulls whose death adds the ammo-rack cook-off.
fn heavy_hull(role: SquadRole) -> bool {
    matches!(
        role,
        SquadRole::LightTank
            | SquadRole::TankDestroyer
            | SquadRole::AssaultGun
            | SquadRole::RocketArtillery
    )
}

/// Diff the world against the last tick and return the soundscape cues it earns. The
/// first call (and the first after a match restart) only learns the world.
pub(crate) fn observe_soundscape(
    st: &mut ScapeState,
    world: &SimWorld,
    clock: f32,
) -> Vec<ScapeCue> {
    if world.tick < st.track.last_tick {
        st.track = ScapeTrack::default();
        st.seeded = false;
    }
    st.track.last_tick = world.tick;
    let mut cues = Vec::new();

    // ---- Air support ----
    let mut live = HashSet::new();
    for a in &world.active_aircraft {
        live.insert(a.id);
        let on_run = a.flown_m >= poz2_sim::SMOKE_PLANE_LEAD_IN_M;
        let prev = st.track.planes.get(&a.id).copied();
        let mut t = prev.unwrap_or_else(|| {
            // Aircraft silhouette only. A missing owner is not a speech line.
        let kind = plane_kind(
            owner_faction(world, a.owner).unwrap_or(Faction::Soviet),
            &a.name,
        );
            PlaneTrack {
                kind,
                run: air_run(kind, &a.name),
                on_run,
                drops_done: a.drops_done,
                x: a.x,
                z: a.z,
                flown: a.flown_m,
                path_len: a.path_len(),
                speed: a.speed_mps,
                flak_next: clock + 0.8,
            }
        });
        if prev.is_none() {
            let cue = ScapeCue::Flyby {
                kind: t.kind,
                x: a.x,
                z: a.z,
            };
            st.emit(&mut cues, ScapeGate::Flyby, clock, cue);
        } else {
            if !t.on_run && on_run {
                match t.run {
                    AirRun::Dive => {
                        st.emit(&mut cues, ScapeGate::Dive, clock, ScapeCue::Dive { x: a.x, z: a.z })
                    }
                    AirRun::Strafe => {
                        let cue = ScapeCue::Strafe {
                            kind: t.kind,
                            x: a.x,
                            z: a.z,
                        };
                        st.emit(&mut cues, ScapeGate::Strafe, clock, cue);
                    }
                    AirRun::Bomb | AirRun::Pass => {}
                }
            }
            if a.drops_done > t.drops_done && matches!(t.run, AirRun::Bomb | AirRun::Dive) {
                st.mark_bomb(a.x, a.z, clock);
                st.emit(&mut cues, ScapeGate::Bomb, clock, ScapeCue::BombDrop { x: a.x, z: a.z });
            }
        }
        if clock >= t.flak_next
            && let Some(gun) = nearest_enemy_aa(world, a.team, a.x, a.z)
        {
            t.flak_next = clock + 1.1;
            st.emit(&mut cues, ScapeGate::Flak, clock, ScapeCue::Flak { x: a.x, z: a.z, gun });
        }
        t.on_run = on_run;
        t.drops_done = a.drops_done;
        t.x = a.x;
        t.z = a.z;
        t.flown = a.flown_m;
        t.path_len = a.path_len();
        t.speed = a.speed_mps;
        st.track.planes.insert(a.id, t);
    }
    let gone: Vec<u32> = st
        .track
        .planes
        .keys()
        .filter(|id| !live.contains(*id))
        .copied()
        .collect();
    for id in gone {
        let Some(t) = st.track.planes.remove(&id) else {
            continue;
        };
        // The sim retires a plane once it has flown its whole path; one that vanished
        // with a second or more of flying left was brought down.
        if t.path_len - t.flown > t.speed.max(1.0) * PLANE_DOWN_LEFT_SECS {
            st.emit(&mut cues, ScapeGate::Crash, clock, ScapeCue::PlaneDown { x: t.x, z: t.z });
        }
    }

    // Paradropped weapons: the transport passes, the chute opens, the crate lands.
    let mut drops = HashMap::new();
    for p in &world.paradrop_weapons {
        let released = p.released();
        match st.track.paradrops.get(&p.id) {
            None => {
                let cue = ScapeCue::Flyby {
                    kind: PlaneKind::Transport,
                    x: p.x,
                    z: p.z,
                };
                st.emit(&mut cues, ScapeGate::Flyby, clock, cue);
            }
            Some(&(was_released, _, _)) if !was_released && released => {
                let cue = ScapeCue::ParachuteOpen { x: p.x, z: p.z };
                st.emit(&mut cues, ScapeGate::Chute, clock, cue);
            }
            _ => {}
        }
        drops.insert(p.id, (released, p.x, p.z));
    }
    let landed: Vec<(f32, f32)> = st
        .track
        .paradrops
        .iter()
        .filter(|(id, d)| d.0 && !drops.contains_key(*id))
        .map(|(_, d)| (d.1, d.2))
        .collect();
    for (x, z) in landed {
        st.emit(&mut cues, ScapeGate::Crate, clock, ScapeCue::CrateLand { x, z });
    }
    st.track.paradrops = drops;

    // Paratroopers: the transport passes.
    let troop_planes: HashSet<u32> = world.troop_planes().iter().map(|t| t.id).collect();
    let flown = std::mem::replace(&mut st.track.troop_planes, troop_planes);
    for t in world.troop_planes().iter().filter(|t| !flown.contains(&t.id)) {
        let cue = ScapeCue::Flyby { kind: PlaneKind::Transport, x: t.x, z: t.z };
        st.emit(&mut cues, ScapeGate::Flyby, clock, cue);
    }

    // ---- Smoke and flares ----
    let mut smoke = HashSet::new();
    for c in &world.smoke_clouds {
        smoke.insert(c.id);
        if !st.track.smoke.contains(&c.id) {
            st.emit(&mut cues, ScapeGate::Smoke, clock, ScapeCue::Smoke { x: c.x, z: c.z });
        }
    }
    st.track.smoke = smoke;
    let mut burning = HashSet::new();
    for f in &world.tripwire_flares {
        if f.burning_secs.is_none() {
            continue;
        }
        burning.insert(f.id);
        if !st.track.flares.contains(&f.id) {
            st.emit(&mut cues, ScapeGate::Flare, clock, ScapeCue::Flare { x: f.x, z: f.z });
        }
    }
    st.track.flares = burning;

    // ---- Destruction ----
    for b in &world.world_buildings {
        let now = (b.destroyed || b.hp <= 0.0, b.breached_faces);
        if let Some(&(was_down, was_breached)) = st.track.houses.get(&b.id) {
            if now.0 && !was_down {
                let cue = ScapeCue::Collapse {
                    x: b.x,
                    z: b.z,
                    brick: b.radius >= 7.0,
                };
                st.emit(&mut cues, ScapeGate::Collapse, clock, cue);
            } else if !now.0 && now.1.count_ones() > was_breached.count_ones() {
                st.emit(&mut cues, ScapeGate::Breach, clock, ScapeCue::Breach { x: b.x, z: b.z });
            }
        }
        st.track.houses.insert(b.id, now);
    }
    for r in &world.building_rubbles {
        if st.track.rubble.insert(r.id) && !r.is_world_building {
            let cue = ScapeCue::BaseCollapse { x: r.x, z: r.z };
            st.emit(&mut cues, ScapeGate::Base, clock, cue);
        }
    }
    let mut vehicles = HashMap::new();
    for s in world.squads.values() {
        if s.role.is_vehicle() && s.models > 0 && s.total_hp() > 0.0 {
            vehicles.insert(s.id, (s.x, s.z, heavy_hull(s.role)));
        }
    }
    let dead: Vec<(f32, f32, bool)> = st
        .track
        .vehicles
        .iter()
        .filter(|(id, _)| !vehicles.contains_key(*id))
        .map(|(_, v)| *v)
        .collect();
    for (x, z, heavy) in dead {
        let cue = ScapeCue::VehicleDeath { x, z, heavy };
        st.emit(&mut cues, ScapeGate::Vehicle, clock, cue);
    }
    st.track.vehicles = vehicles;
    for w in &world.last_crushed_wrecks {
        st.emit(&mut cues, ScapeGate::Wreck, clock, ScapeCue::WreckCrush { x: w.x, z: w.z });
    }
    if world.destroyed_props.len() != st.track.props.len() {
        let fresh: Vec<u32> = world
            .destroyed_props
            .iter()
            .filter(|id| !st.track.props.contains(*id))
            .copied()
            .collect();
        if !fresh.is_empty() && st.seeded {
            let houses: HashSet<u32> = world.world_buildings.iter().map(|b| b.entity_id).collect();
            for id in fresh.iter().filter(|id| !houses.contains(*id)) {
                if let Some(e) = world.map().placed_entities.iter().find(|e| e.id == *id) {
                    let cue = ScapeCue::Crush {
                        x: e.pos[0],
                        z: e.pos[2],
                        sound: prop_crush_scape(&e.ebp_name),
                    };
                    st.emit(&mut cues, ScapeGate::Prop, clock, cue);
                }
            }
        }
        st.track.props = world.destroyed_props.iter().copied().collect();
    }
    for f in &world.field_defenses {
        let was = st.track.defenses.insert(f.id, f.destroyed);
        if was == Some(false) && f.destroyed {
            use poz2_sim::FieldDefenseKind as K;
            let cue = match f.kind {
                K::BarbedWire => Some(ScapeCue::WireSnap { x: f.x, z: f.z }),
                K::Sandbags | K::SlitTrench => Some(ScapeCue::Crush {
                    x: f.x,
                    z: f.z,
                    sound: Scape::CrushBrick,
                }),
                K::TankTrap => Some(ScapeCue::WreckCrush { x: f.x, z: f.z }),
                _ => None,
            };
            if let Some(cue) = cue {
                st.emit(&mut cues, ScapeGate::Defense, clock, cue);
            }
        }
    }

    // ---- Winter ice ----
    if let Some(ice) = &world.ice {
        use poz2_sim::IceCellState as I;
        if st.track.ice.len() == ice.cells.len() {
            let mut cracked: Option<usize> = None;
            let mut opened: Option<usize> = None;
            for (i, (now, was)) in ice.cells.iter().zip(&st.track.ice).enumerate() {
                if now == was {
                    continue;
                }
                match now {
                    I::OpenWater => opened = opened.or(Some(i)),
                    I::CrackedIce if *was == I::SolidIce => cracked = cracked.or(Some(i)),
                    _ => {}
                }
            }
            let at = |i: usize| ice.cell_center(i % ice.width.max(1), i / ice.width.max(1));
            if let Some(i) = opened {
                let (x, z) = at(i);
                st.emit(&mut cues, ScapeGate::IceBreak, clock, ScapeCue::IceBreak { x, z });
            } else if let Some(i) = cracked {
                let (x, z) = at(i);
                st.emit(&mut cues, ScapeGate::IceCrack, clock, ScapeCue::IceCrack { x, z });
            }
            st.track.ice.copy_from_slice(&ice.cells);
        } else {
            st.track.ice = ice.cells.clone();
        }
    } else {
        st.track.ice.clear();
    }

    // ---- Garrison doors and vaults ----
    for e in &world.last_voice_events {
        if let poz2_sim::VoiceTriggerEvent::GarrisonEnter { x, z, .. }
        | poz2_sim::VoiceTriggerEvent::GarrisonExit { x, z, .. } = e
        {
            st.emit(&mut cues, ScapeGate::Door, clock, ScapeCue::Door { x: *x, z: *z });
        }
    }
    let mut vaulting = HashSet::new();
    for s in world.squads.values() {
        if s.vault_timer > 0.0 && s.models > 0 {
            vaulting.insert(s.id);
            if !st.track.vaulting.contains(&s.id) {
                st.emit(&mut cues, ScapeGate::Vault, clock, ScapeCue::Vault { x: s.x, z: s.z });
            }
        }
    }
    st.track.vaulting = vaulting;

    st.seeded = true;
    cues
}

/// Something in the sky (M47): the Far range, a plane at altitude carrying a little
/// further than the ground (`AIR_DISTANCE_SCALE`), with its pan.
const AIR_DISTANCE_SCALE: f32 = 0.8;

fn air_spot(ear: CameraEar, x: f32, z: f32) -> Spot {
    Spot {
        gain: range_gain(SoundRange::Far, ear.distance(x, z) * AIR_DISTANCE_SCALE),
        pan: ear.bearing(x, z),
    }
}

/// Play one soundscape cue near the camera.
fn play_scape_cue(
    commands: &mut Commands,
    director: &mut AudioDirector,
    bank: &AudioBank,
    ear: CameraEar,
    cue: ScapeCue,
) {
    let pick = |d: &mut AudioDirector, s: Scape| d.pick(bank.m38.pool(M38Key::Scape(s)));
    let near = |x: f32, z: f32| ear.locate(SoundRange::Near, x, z);
    let medium = |x: f32, z: f32| ear.locate(SoundRange::Medium, x, z);
    let far = |x: f32, z: f32| ear.locate(SoundRange::Far, x, z);
    match cue {
        ScapeCue::Flyby { kind, x, z } => {
            let h = match flyby_scape(kind) {
                Some(s) => pick(director, s),
                None => director.pick(&bank.il2_flyby),
            };
            // A plane is overhead for a while: never quieter than a distant drone.
            let at = air_spot(ear, x, z);
            play_at(commands, h, at.gain.max(0.18) * MIX_AIR_FLYBY_GAIN, at.pan);
        }
        ScapeCue::Dive { x, z } => {
            let at = air_spot(ear, x, z);
            let h = pick(director, Scape::StukaDive);
            play_at(commands, h, at.gain.max(0.22) * MIX_STUKA_SIREN_GAIN, at.pan);
            bump_combat(director, 0.25);
        }
        ScapeCue::Strafe { kind, x, z } => {
            let Some(s) = strafe_scape(kind) else {
                return;
            };
            let at = air_spot(ear, x, z);
            let h = pick(director, s);
            play_timed(commands, h, at.gain * MIX_AIR_STRAFE_GAIN, 1.6, at.pan);
            bump_combat(director, 0.2);
        }
        ScapeCue::BombDrop { x, z } => {
            let at = air_spot(ear, x, z);
            let h = pick(director, Scape::BombWhistle);
            play_at(commands, h, at.gain * MIX_BOMB_WHISTLE_GAIN, at.pan);
        }
        ScapeCue::Flak { x, z, gun } => {
            let burst = pick(director, Scape::FlakBurst);
            let sky = air_spot(ear, x, z);
            play_at(commands, burst, sky.gain * MIX_FLAK_GAIN, sky.pan);
            let report = pick(director, Scape::FlakGun);
            let gun = medium(gun.0, gun.1);
            play_at(commands, report, gun.gain * MIX_FLAK_GAIN, gun.pan);
        }
        ScapeCue::PlaneDown { x, z } => {
            let sky = air_spot(ear, x, z);
            let whine = pick(director, Scape::PlaneDown);
            play_at(commands, whine, sky.gain * MIX_PLANE_CRASH_GAIN * 0.8, sky.pan);
            let boom = pick(director, Scape::PlaneCrash);
            let at = far(x, z);
            play_at(commands, boom, at.gain * MIX_PLANE_CRASH_GAIN, at.pan);
            bump_combat(director, 0.3);
        }
        ScapeCue::ParachuteOpen { x, z } => {
            let h = pick(director, Scape::ParachuteOpen);
            let at = near(x, z);
            play_at(commands, h, at.gain * MIX_SCAPE_FOLEY_GAIN, at.pan);
        }
        ScapeCue::CrateLand { x, z } => {
            let h = pick(director, Scape::CrateLand);
            let at = near(x, z);
            play_at(commands, h, at.gain * MIX_SCAPE_FOLEY_GAIN, at.pan);
        }
        ScapeCue::Smoke { x, z } => {
            let Spot { gain: atten, pan } = medium(x, z);
            let pop = pick(director, Scape::SmokePop);
            play_at(commands, pop, atten * MIX_SMOKE_POP_GAIN, pan);
            let hiss = pick(director, Scape::SmokeHiss);
            play_timed(commands, hiss, atten * MIX_SCAPE_FOLEY_GAIN, 3.2, pan);
        }
        ScapeCue::Flare { x, z } => {
            let Spot { gain: atten, pan } = medium(x, z);
            let pop = pick(director, Scape::FlareLaunch);
            play_at(commands, pop, atten * MIX_FLARE_POP_GAIN, pan);
            let burn = pick(director, Scape::FlareBurn);
            play_timed(commands, burn, atten * MIX_SCAPE_FOLEY_GAIN, 4.5, pan);
        }
        ScapeCue::Collapse { x, z, brick } => {
            let Spot { gain: atten, pan } = far(x, z);
            let body = pick(
                director,
                if brick {
                    Scape::CollapseBrick
                } else {
                    Scape::CollapseWood
                },
            );
            play_at(commands, body, atten * MIX_DESTRUCTION_GAIN, pan);
            let dust = pick(director, Scape::CollapseDust);
            play_at(commands, dust, atten * MIX_SCAPE_FOLEY_GAIN, pan);
        }
        ScapeCue::Breach { x, z } => {
            let h = pick(director, Scape::WallBreach);
            let at = medium(x, z);
            play_at(commands, h, at.gain * MIX_SCAPE_FOLEY_GAIN, at.pan);
        }
        ScapeCue::BaseCollapse { x, z } => {
            let Spot { gain: atten, pan } = far(x, z);
            let body = pick(director, Scape::BaseCollapse);
            play_at(commands, body, atten * MIX_DESTRUCTION_GAIN, pan);
            let dust = pick(director, Scape::CollapseDust);
            play_at(commands, dust, atten * MIX_SCAPE_FOLEY_GAIN, pan);
        }
        ScapeCue::VehicleDeath { x, z, heavy } => {
            let Spot { gain: atten, pan } = far(x, z);
            let boom = pick(director, Scape::VehicleDeath);
            play_at(commands, boom, atten * MIX_DESTRUCTION_GAIN, pan);
            let pops = pick(director, Scape::VehicleBrewup);
            play_at(commands, pops, atten * MIX_SCAPE_FOLEY_GAIN, pan);
            if heavy {
                let rack = pick(director, Scape::AmmoRack);
                play_at(commands, rack, atten * MIX_SCAPE_FOLEY_GAIN, pan);
            }
        }
        ScapeCue::WreckCrush { x, z } => {
            let h = pick(director, Scape::WreckCrush);
            let at = medium(x, z);
            play_at(commands, h, at.gain * MIX_SCAPE_FOLEY_GAIN, at.pan);
        }
        ScapeCue::Crush { x, z, sound } => {
            let h = pick(director, sound);
            let at = medium(x, z);
            play_at(commands, h, at.gain * MIX_SCAPE_FOLEY_GAIN, at.pan);
        }
        ScapeCue::WireSnap { x, z } => {
            let h = pick(director, Scape::WireSnap);
            let at = near(x, z);
            play_at(commands, h, at.gain * MIX_SCAPE_FOLEY_GAIN, at.pan);
        }
        ScapeCue::IceCrack { x, z } => {
            let h = pick(director, Scape::IceCrack);
            let at = near(x, z);
            play_at(commands, h, at.gain * MIX_SCAPE_FOLEY_GAIN, at.pan);
        }
        ScapeCue::IceBreak { x, z } => {
            let h = pick(director, Scape::IceBreak);
            let at = medium(x, z);
            play_at(commands, h, at.gain * MIX_ICE_BREAK_GAIN, at.pan);
        }
        ScapeCue::Door { x, z } => {
            let Spot { gain: atten, pan } = near(x, z);
            let thud = pick(director, Scape::DoorThud);
            play_at(commands, thud, atten * MIX_SCAPE_FOLEY_GAIN, pan);
            let gear = pick(director, Scape::GearRustle);
            play_at(commands, gear, atten * MIX_SCAPE_FOLEY_GAIN * 0.8, pan);
        }
        ScapeCue::Vault { x, z } => {
            let Spot { gain: atten, pan } = near(x, z);
            let land = pick(director, Scape::VaultLand);
            play_at(commands, land, atten * MIX_SCAPE_FOLEY_GAIN, pan);
            let gear = pick(director, Scape::GearRustle);
            play_at(commands, gear, atten * MIX_SCAPE_FOLEY_GAIN * 0.8, pan);
        }
    }
}

/// The signal smoke of a call-in at `at`: the canister's pop, its hiss, and for a strike the
/// flare that burns under the smoke until the call is over.
fn play_signal_smoke(
    commands: &mut Commands,
    director: &mut AudioDirector,
    bank: &AudioBank,
    ear: CameraEar,
    at: (f32, f32),
    flare: bool,
    secs: f32,
) {
    let Spot { gain: atten, pan } = ear.locate(SoundRange::Medium, at.0, at.1);
    let pool = |s: Scape| bank.m38.pool(M38Key::Scape(s));
    let pop = director.pick(pool(Scape::SmokePop));
    play_at(commands, pop, atten * MIX_SMOKE_POP_GAIN, pan);
    let hiss = director.pick(pool(Scape::SmokeHiss));
    play_timed(commands, hiss, atten * MIX_SCAPE_FOLEY_GAIN, secs.clamp(3.2, 60.0), pan);
    if flare {
        let light = director.pick(pool(Scape::FlareLaunch));
        play_at(commands, light, atten * MIX_FLARE_POP_GAIN, pan);
        let burn = director.pick(pool(Scape::FlareBurn));
        play_timed(commands, burn, atten * MIX_SCAPE_FOLEY_GAIN, secs.clamp(3.2, 60.0), pan);
    }
}

/// The launch side of a fresh projectile (M38b): rocket screams, off-map gun reports,
/// squad howitzers and off-map air strikes. Returns true when it voiced the launch, so the
/// legacy mortar-tube thump stays out.
fn play_scape_launch(
    commands: &mut Commands,
    director: &mut AudioDirector,
    bank: &AudioBank,
    ear: CameraEar,
    g: &poz2_sim::ActiveGrenade,
    munition: Option<crate::munitions::Munition>,
) -> bool {
    let clock = director.clock;
    let pool = |s: Scape| bank.m38.pool(M38Key::Scape(s));
    if is_rocket_salvo(g) {
        // M85 plays each rocket's own launch; the salvo screams on its way in.
        let scream = rocket_scream_scape(&g.source_name);
        if !pool(scream).is_empty() && director.scape.gate(ScapeGate::Scream, clock) {
            // Heard from whichever end of the flight is nearer the camera, and from there.
            let launch = ear.locate(SoundRange::Far, g.start_x, g.start_z);
            let impact = ear.locate(SoundRange::Far, g.target_x, g.target_z);
            let at = if launch.gain >= impact.gain {
                launch
            } else {
                impact
            };
            let h = director.pick(pool(scream));
            play_timed(
                commands,
                h,
                at.gain * rocket_scream_gain(scream),
                g.fuse_total.clamp(0.8, 3.5),
                at.pan,
            );
        }
        return false;
    }
    // What a plane drops or fires is heard as the plane (`ordnance::voice_aircraft`).
    if munition.is_some_and(crate::munitions::Munition::is_aircraft_ordnance) {
        return true;
    }
    match audio_shell_kind(g) {
        Some(crate::rounds_in_flight::ShellTrailKind::Offmap) => {
            let railway = munition == Some(crate::munitions::Munition::Railway);
            ordnance::offmap_report(commands, director, bank, ear, railway, (g.target_x, g.target_z));
            true
        }
        Some(crate::rounds_in_flight::ShellTrailKind::Howitzer) => {
            let Some(sound) = howitzer_sound(&g.source_name)
                .filter(|s| !bank.m38.pool(M38Key::Weapon(*s)).is_empty())
            else {
                return false;
            };
            if director.scape.gate(ScapeGate::Howitzer, clock) {
                let at = ear.locate(SoundRange::Far, g.start_x, g.start_z);
                let h = director.pick(bank.m38.pool(M38Key::Weapon(sound)));
                play_at(commands, h, at.gain * MIX_HOWITZER_LAUNCH_GAIN, at.pan);
                // BUG-248b: the retail `.bsc`'s second playlist (the 25-pounder's 105 mm
                // layer), and its distant report once the gun is far off.
                let layer = cannon_layer_pool(bank, sound, "");
                if !layer.is_empty() {
                    let l = director.pick(layer);
                    play_at(
                        commands,
                        l,
                        at.gain * MIX_HOWITZER_LAUNCH_GAIN * MIX_CANNON_LAYER_GAIN,
                        at.pan,
                    );
                }
                if sound == WeaponSound::How25Pdr {
                    let far = at_gun_distant_gain(ear.distance(g.start_x, g.start_z));
                    if far > INAUDIBLE_GAIN && !bank.m66.howitzer_25pdr_distant.is_empty() {
                        let d = director.pick(&bank.m66.howitzer_25pdr_distant);
                        play_at(commands, d, far, at.pan);
                    }
                }
            }
            true
        }
        _ => false,
    }
}

/// Layers M38b adds under a fresh blast: a bomb's heavy stereo impact, a heavy shell's
/// seismic tail, the demolition crack under a satchel.
fn play_scape_blast_layers(
    commands: &mut Commands,
    director: &mut AudioDirector,
    bank: &AudioBank,
    ear: CameraEar,
    ex: &poz2_sim::ExplosionEvent,
    satchel: bool,
) {
    let clock = director.clock;
    let pool = |s: Scape| bank.m38.pool(M38Key::Scape(s));
    // Bombs and the seismic tail are heavy-artillery sounds; a satchel's crack is Medium.
    let heavy = ear.locate(SoundRange::Far, ex.x, ex.z);
    if director.scape.take_bomb_mark(ex.x, ex.z, clock)
        && director.scape.gate(ScapeGate::BombImpact, clock)
    {
        let h = director.pick(pool(Scape::BombImpact));
        play_at(commands, h, heavy.gain * MIX_BOMB_IMPACT_GAIN, heavy.pan);
    } else if ex.radius >= 5.5 && director.scape.gate(ScapeGate::Seismic, clock) {
        let h = director.pick(pool(Scape::SeismicRumble));
        play_at(
            commands,
            h,
            heavy.gain.max(0.1) * MIX_SEISMIC_GAIN,
            heavy.pan,
        );
    }
    if satchel {
        let at = ear.locate(SoundRange::Medium, ex.x, ex.z);
        let h = director.pick(pool(Scape::DemoCrack));
        play_at(commands, h, at.gain * MIX_DEMO_CRACK_GAIN, at.pan);
    }
}

/// The looping per-biome ambience bed (M38b).
#[derive(Component)]
pub struct AmbienceBedLoop {
    biome: Biome,
    level: f32,
}

/// Approach `target` with a time constant of `tau` seconds (a slow, gentle fade).
fn approach_slow(current: f32, target: f32, dt: f32, tau: f32) -> f32 {
    let blend = 1.0 - (-dt / tau.max(0.01)).exp();
    let next = current + (target - current) * blend;
    if target == 0.0 && next < 0.003 {
        0.0
    } else {
        next
    }
}

/// Fade the map's ambience bed in (and any other biome's out), ducked under combat.
fn update_ambience_bed(
    commands: &mut Commands,
    director: &mut AudioDirector,
    bank: &AudioBank,
    sim: &SimResource,
    dt: f32,
    master: f32,
    loops: &mut AmbienceBedQuery,
) {
    let biome = director.scape.biome_for(&sim.world);
    let pool = bank.m38.pool(M38Key::Scape(biome.bed()));
    let want = (!pool.is_empty()).then(|| ambience_bed_gain(biome, director.combat_intensity));
    let mut have = false;
    for (entity, mut lp, sink) in loops.iter_mut() {
        let goal = match want {
            Some(g) if lp.biome == biome => {
                have = true;
                g
            }
            _ => 0.0,
        };
        lp.level = approach_slow(lp.level, goal, dt, 2.5);
        if let Some(mut sink) = sink {
            sink.set_volume(Volume::Linear(looping_volume(lp.level, master)));
        }
        if goal == 0.0 && lp.level == 0.0 {
            commands.entity(entity).despawn();
        }
    }
    if want.is_some() && !have && director.scape.bed_pending != Some(biome)
        && let Some(h) = director.pick(pool) {
            commands.spawn((
                AudioPlayer::new(h),
                PlaybackSettings::LOOP.with_volume(Volume::Linear(0.0)),
                AmbienceBedLoop { biome, level: 0.0 },
            ));
            director.scape.bed_pending = Some(biome);
            return;
        }
    director.scape.bed_pending = None;
}

fn silence_ambience_bed(loops: &mut AmbienceBedQuery) {
    for (_, mut lp, sink) in loops.iter_mut() {
        lp.level = 0.0;
        if let Some(mut sink) = sink {
            sink.set_volume(Volume::Linear(0.0));
        }
    }
}

/// M85: launches, incoming rounds, bursts and strike planes.
pub(crate) mod flame_roar;
pub(crate) mod ordnance;

// ---------------------------------------------------------------------------
// M66 (BUG-231, BUG-242, BUG-248): the layers retail stacks under a few reports that we
// played thin, the two retail mine blasts, and tube artillery the sim files under
// `SquadRole::RocketArtillery` (Sexton, Priest) or `SquadRole::Mortar` (leFH 18, ML-20,
// B-4, the British base 25-pounders).
// ---------------------------------------------------------------------------

/// BUG-242: `uk_cromwell_75mm_fire.bsc` plays the thin `british_cromwell_fire` crack
/// (-17 dBFS RMS) over this 105 mm Sherman body playlist (-13 to -14 dBFS). The bank
/// kept only the crack, so a Cromwell's shot was quieter than the shell it fired.
pub(crate) const CROMWELL_BODY_CLIPS: [&str; 5] = [
    "data/sound/wav/weapons/cannon/aef/sfx_aef_105mm_sherman_fire_body_v1_06.smf",
    "data/sound/wav/weapons/cannon/aef/sfx_aef_105mm_sherman_fire_body_v1_07.smf",
    "data/sound/wav/weapons/cannon/aef/sfx_aef_105mm_sherman_fire_body_v1_08.smf",
    "data/sound/wav/weapons/cannon/aef/sfx_aef_105mm_sherman_fire_body_v1_09.smf",
    "data/sound/wav/weapons/cannon/aef/sfx_aef_105mm_sherman_fire_body_v1_10.smf",
];

/// BUG-248b: `uk_sexton_25lb_fire.bsc` and `uk_25lb_87mm_howitzer_fire.bsc` lay the
/// leFH 18's 105 mm report under the `25lber_fire` clips.
pub(crate) const HOWITZER_25PDR_BODY_CLIPS: [&str; 2] = [
    "data/sound/wav/weapons/cannon/german/sfx_howitzer_105mm_fire_f1_02.smf",
    "data/sound/wav/weapons/cannon/german/sfx_howitzer_105mm_fire_f1_03.smf",
];

/// `uk_25lb_87mm_howitzer_distant_fire.bsc`: the 25-pounder heard from far off.
pub(crate) const HOWITZER_25PDR_DISTANT_CLIPS: [&str; 2] = [
    "data/sound/wav/weapons/cannon/british/25lber_distant_fire_01.smf",
    "data/sound/wav/weapons/cannon/british/25lber_distant_fire_02.smf",
];

/// BUG-248a: `explosions/mine/mine_at.bsc`, the blast of every anti-tank mine (Teller,
/// TM-35, M6, the British and US engineers' mines, Riegel 43). Part one is the extra-large
/// shell impact with a 75 mm report under it; part two is a metal-torn blast.
pub(crate) const MINE_AT_IMPACT_CLIPS: [&str; 6] = [
    "data/sound/wav/impacts/shell_impact_layer/impact_shell_xlarge_01.smf",
    "data/sound/wav/impacts/shell_impact_layer/impact_shell_xlarge_02.smf",
    "data/sound/wav/impacts/shell_impact_layer/impact_shell_xlarge_03.smf",
    "data/sound/wav/impacts/shell_impact_layer/impact_shell_xlarge_04.smf",
    "data/sound/wav/impacts/shell_impact_layer/impact_shell_xlarge_05.smf",
    "data/sound/wav/impacts/shell_impact_layer/impact_shell_xlarge_06.smf",
];
pub(crate) const MINE_AT_BODY_CLIPS: [&str; 4] = [
    "data/sound/wav/weapons/cannon/german/sfx_panther_75mm_fire_f1_01.smf",
    "data/sound/wav/weapons/cannon/german/sfx_panther_75mm_fire_f1_02.smf",
    "data/sound/wav/weapons/cannon/german/sfx_panther_75mm_fire_f1_03.smf",
    "data/sound/wav/weapons/cannon/german/sfx_panther_75mm_fire_f1_04.smf",
];
pub(crate) const MINE_AT_METAL_CLIPS: [&str; 8] = [
    "data/sound/wav/explosions/grenade/explosion_medium_metal_1.smf",
    "data/sound/wav/explosions/grenade/explosion_medium_metal_2.smf",
    "data/sound/wav/explosions/grenade/explosion_medium_metal_3.smf",
    "data/sound/wav/explosions/grenade/explosion_medium_metal_4.smf",
    "data/sound/wav/explosions/grenade/explosion_medium_metal_5.smf",
    "data/sound/wav/explosions/grenade/explosion_medium_metal_6.smf",
    "data/sound/wav/explosions/grenade/explosion_medium_metal_7.smf",
    "data/sound/wav/explosions/grenade/explosion_medium_metal_8.smf",
];

/// BUG-248a: `explosions/mine/mine_ap.bsc`, the blast of the anti-personnel mines
/// (S-mine fields, PMD-6, the M83 cluster and Rear Echelon mines): a muffled crump and
/// a medium mine blast, then a medium explosion tail. `medium_explosion_mines_01` and
/// `_02`, which the old bank played for every mine, are in neither retail mine `.bsc`.
pub(crate) const MINE_AP_MUFFLED_CLIPS: [&str; 3] = [
    "data/sound/wav/explosions/grenade/explosion_small_muffled_01.smf",
    "data/sound/wav/explosions/grenade/explosion_small_muffled_02.smf",
    "data/sound/wav/explosions/grenade/explosion_small_muffled_03.smf",
];
pub(crate) const MINE_AP_BODY_CLIPS: [&str; 6] = [
    "data/sound/wav/explosions/mines/medium_explosion_mines_03.smf",
    "data/sound/wav/explosions/mines/medium_explosion_mines_07.smf",
    "data/sound/wav/explosions/mines/medium_explosion_mines_09.smf",
    "data/sound/wav/explosions/mines/medium_explosion_mines_10.smf",
    "data/sound/wav/explosions/mines/medium_explosion_mines_14.smf",
    "data/sound/wav/explosions/mines/medium_explosion_mines_16.smf",
];
pub(crate) const MINE_AP_TAIL_CLIPS: [&str; 4] = [
    "data/sound/wav/explosions/medium_explosions/medium_explosion_07.smf",
    "data/sound/wav/explosions/medium_explosions/medium_explosion_08.smf",
    "data/sound/wav/explosions/medium_explosions/medium_explosion_09.smf",
    "data/sound/wav/explosions/medium_explosions/medium_explosion_10.smf",
];

/// Close-range gains of the mine layers. The AT mine's shell impact leads at the mine
/// gain; its gun report and torn-metal parts sit under it. The AP mine is smaller.
pub(crate) const MIX_MINE_AT_BODY_GAIN: f32 = 0.82;
pub(crate) const MIX_MINE_AT_METAL_GAIN: f32 = 0.74;
pub(crate) const MIX_MINE_AP_GAIN: f32 = 0.86;
pub(crate) const MIX_MINE_AP_LAYER_GAIN: f32 = 0.70;
/// A retail cannon's second playlist (body or crack) relative to the first.
pub(crate) const MIX_CANNON_LAYER_GAIN: f32 = 0.92;
/// Seconds one tank gun holds before its next report (M66: per gun, so a Cromwell is
/// not silenced by another tank that fired a moment before).
pub(crate) const CANNON_GUN_GATE: f32 = 0.18;

#[derive(Default)]
struct RawM66Pools {
    cromwell_body: Vec<Vec<u8>>,
    howitzer_25pdr_body: Vec<Vec<u8>>,
    howitzer_25pdr_distant: Vec<Vec<u8>>,
    mine_at_impact: Vec<Vec<u8>>,
    mine_at_body: Vec<Vec<u8>>,
    mine_at_metal: Vec<Vec<u8>>,
    mine_ap_muffled: Vec<Vec<u8>>,
    mine_ap_body: Vec<Vec<u8>>,
    mine_ap_tail: Vec<Vec<u8>>,
}

impl RawM66Pools {
    fn load(vfs: &Vfs) -> Self {
        Self {
            cromwell_body: read_listed_clips(vfs, &CROMWELL_BODY_CLIPS, 3),
            howitzer_25pdr_body: read_listed_clips(vfs, &HOWITZER_25PDR_BODY_CLIPS, 2),
            howitzer_25pdr_distant: read_listed_clips(vfs, &HOWITZER_25PDR_DISTANT_CLIPS, 2),
            mine_at_impact: read_listed_clips(vfs, &MINE_AT_IMPACT_CLIPS, 3),
            mine_at_body: read_listed_clips(vfs, &MINE_AT_BODY_CLIPS, 2),
            mine_at_metal: read_listed_clips(vfs, &MINE_AT_METAL_CLIPS, 3),
            mine_ap_muffled: read_listed_clips(vfs, &MINE_AP_MUFFLED_CLIPS, 2),
            mine_ap_body: read_listed_clips(vfs, &MINE_AP_BODY_CLIPS, 4),
            mine_ap_tail: read_listed_clips(vfs, &MINE_AP_TAIL_CLIPS, 2),
        }
    }

    fn pools_mut(&mut self) -> [&mut Vec<Vec<u8>>; 9] {
        [
            &mut self.cromwell_body,
            &mut self.howitzer_25pdr_body,
            &mut self.howitzer_25pdr_distant,
            &mut self.mine_at_impact,
            &mut self.mine_at_body,
            &mut self.mine_at_metal,
            &mut self.mine_ap_muffled,
            &mut self.mine_ap_body,
            &mut self.mine_ap_tail,
        ]
    }

    fn clip_count(&self) -> usize {
        [
            &self.cromwell_body,
            &self.howitzer_25pdr_body,
            &self.howitzer_25pdr_distant,
            &self.mine_at_impact,
            &self.mine_at_body,
            &self.mine_at_metal,
            &self.mine_ap_muffled,
            &self.mine_ap_body,
            &self.mine_ap_tail,
        ]
        .iter()
        .map(|v| v.len())
        .sum()
    }

    fn upload(
        &mut self,
        up: &mut impl FnMut(&mut Vec<Vec<u8>>) -> Vec<Handle<AudioSource>>,
    ) -> M66Bank {
        let [a, b, c, d, e, f, g, h, i] = self.pools_mut();
        M66Bank {
            cromwell_body: up(a),
            howitzer_25pdr_body: up(b),
            howitzer_25pdr_distant: up(c),
            mine_at_impact: up(d),
            mine_at_body: up(e),
            mine_at_metal: up(f),
            mine_ap_muffled: up(g),
            mine_ap_body: up(h),
            mine_ap_tail: up(i),
        }
    }
}

#[derive(Default)]
struct M66Bank {
    cromwell_body: Vec<Handle<AudioSource>>,
    howitzer_25pdr_body: Vec<Handle<AudioSource>>,
    howitzer_25pdr_distant: Vec<Handle<AudioSource>>,
    mine_at_impact: Vec<Handle<AudioSource>>,
    mine_at_body: Vec<Handle<AudioSource>>,
    mine_at_metal: Vec<Handle<AudioSource>>,
    mine_ap_muffled: Vec<Handle<AudioSource>>,
    mine_ap_body: Vec<Handle<AudioSource>>,
    mine_ap_tail: Vec<Handle<AudioSource>>,
}

/// The second playlist a retail tank-gun `.bsc` plays under the clips a bank keeps.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CannonLayer {
    /// `uk_cromwell_75mm_fire.bsc`: the 105 mm Sherman body ([`CROMWELL_BODY_CLIPS`]).
    CromwellBody,
    /// `uk_sexton_25lb_fire.bsc`: the 105 mm howitzer ([`HOWITZER_25PDR_BODY_CLIPS`]).
    Howitzer25PdrBody,
    /// Another bank already loaded: `uk_valentine_75mm_fire.bsc` lays the M36's 90 mm
    /// body under the Cromwell crack, `uk_sherman_firefly_17lb_fire.bsc` the Ostwind's
    /// 37 mm under the -20 dBFS `british_75mm_fire` crack.
    Weapon(WeaponSound),
}

/// The retail second layer of `sound`, fired from the weapon blueprint `stem`.
pub(crate) fn cannon_layer(sound: WeaponSound, stem: &str) -> Option<CannonLayer> {
    use WeaponSound as W;
    match sound {
        W::Gun75Cromwell if stem.to_ascii_lowercase().contains("valentine") => {
            Some(CannonLayer::Weapon(W::Gun76M10))
        }
        W::Gun75Cromwell => Some(CannonLayer::CromwellBody),
        W::Gun17Firefly => Some(CannonLayer::Weapon(W::Gun37Ostwind)),
        W::How25Pdr => Some(CannonLayer::Howitzer25PdrBody),
        _ => None,
    }
}

fn cannon_layer_pool<'a>(
    bank: &'a AudioBank,
    sound: WeaponSound,
    stem: &str,
) -> &'a [Handle<AudioSource>] {
    match cannon_layer(sound, stem) {
        Some(CannonLayer::CromwellBody) => &bank.m66.cromwell_body,
        Some(CannonLayer::Howitzer25PdrBody) => &bank.m66.howitzer_25pdr_body,
        Some(CannonLayer::Weapon(w)) => m38_weapon_pool(bank, w),
        None => &[],
    }
}

/// A squad howitzer's retail report.
pub(crate) fn is_howitzer_sound(sound: WeaponSound) -> bool {
    use WeaponSound as W;
    matches!(
        sound,
        W::How25Pdr | W::How105German | W::How105Priest | W::How152Ml20 | W::How203B4
    )
}

/// The real rocket launchers: Katyusha (BM-13), Panzerwerfer, Nebelwerfer, the Walking
/// Stuka (Stuka zu Fuss, Wurfrahmen), the Calliope and the Land Mattress. Only these
/// fire a rocket whoosh; everything else in `SquadRole::RocketArtillery` is a gun.
pub(crate) fn is_rocket_launcher_name(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    [
        "katyusha",
        "bm-13",
        "bm_13",
        "panzerwerfer",
        "nebelwerfer",
        "walking",
        "stuka zu",
        "stuka_zu",
        "wurfrahmen",
        "calliope",
        "mattress",
        "projector",
        "rocket",
    ]
    .iter()
    .any(|k| n.contains(k))
}

/// BUG-248b: the tube howitzer behind a lobbed shell, or `None` for rockets, mortars,
/// field guns and off-map fire. The sim gives the Sexton and the Priest
/// `SquadRole::RocketArtillery` (so `is_rocket_artillery_grenade` called their shells
/// rockets: a rocket scream, no report, no whistle) and the leFH 18, ML-20, B-4 and the
/// British base 25-pounders `SquadRole::Mortar` (a mortar thump and the mortar whine).
pub(crate) fn tube_artillery_sound(g: &poz2_sim::ActiveGrenade) -> Option<WeaponSound> {
    if !matches!(g.source_role, SquadRole::RocketArtillery | SquadRole::Mortar)
        || is_rocket_launcher_name(&g.source_name)
        || !matches!(
            g.payload,
            GrenadePayload::Blast | GrenadePayload::Shell { .. } | GrenadePayload::IncendiaryShell
        )
    {
        return None;
    }
    howitzer_sound(&g.source_name)
}

/// A rocket salvo, never a tube gun's shell (see [`tube_artillery_sound`]).
pub(crate) fn is_rocket_salvo(g: &poz2_sim::ActiveGrenade) -> bool {
    crate::is_rocket_artillery_grenade(g) && tube_artillery_sound(g).is_none()
}

/// The shell kind audio hears: a tube howitzer is a howitzer whatever role the sim gave
/// its crew.
pub(crate) fn audio_shell_kind(g: &poz2_sim::ActiveGrenade) -> Option<crate::rounds_in_flight::ShellTrailKind> {
    if tube_artillery_sound(g).is_some() {
        return Some(crate::rounds_in_flight::ShellTrailKind::Howitzer);
    }
    crate::rounds_in_flight::shell_trail_kind(g)
}

/// BUG-248b: the report of a shot fired by a `SquadRole::RocketArtillery` squad that is
/// a gun (Sexton, Priest): its weapon's own route, else its howitzer by name. `None` for
/// the real rocket launchers.
pub(crate) fn tube_artillery_shot_route(
    shot_route: Option<WeaponRoute>,
    name: &str,
    retail_squad: &str,
) -> Option<WeaponRoute> {
    if is_rocket_launcher_name(name) || is_rocket_launcher_name(retail_squad) {
        return None;
    }
    shot_route.or_else(|| {
        howitzer_sound(name)
            .or_else(|| howitzer_sound(retail_squad))
            .map(|sound| WeaponRoute {
                sound,
                family: WeaponFamily::HeavyGun,
            })
    })
}

/// Which retail mine blast a detonation plays.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MineBlast {
    /// `mine_at.bsc`: Teller, TM-35, M6, the engineers' and sappers' mines, Riegel 43,
    /// Schu-mine 42 (its retail weapon is the TM-35's), and any mine the ticker does not
    /// name.
    AntiTank,
    /// `mine_ap.bsc`: S-mine fields, PMD-6, M83 cluster and Rear Echelon mines.
    AntiPersonnel,
}

/// The blast of a mine from its ticker (`"TELLER MINE DETONATED!"`, `"MINE
/// DETONATED!"`). `None` for any other ticker.
pub(crate) fn mine_blast_for_ticker(text: &str) -> Option<MineBlast> {
    let t = text.to_ascii_uppercase();
    if !t.contains("DETONATED") {
        return None;
    }
    let ap = [
        "S-MINE",
        "S MINE",
        "PERSONNEL",
        "PMD-6 ",
        "PMD-6M",
        "LIGHT ANTI-VEHICLE",
        "CLUSTER",
        "REAR ECHELON",
    ];
    Some(if ap.iter().any(|k| t.contains(k)) {
        MineBlast::AntiPersonnel
    } else {
        MineBlast::AntiTank
    })
}

/// Mines that went off since `last_ticker`: their blast and where.
fn fresh_mine_blasts(world: &SimWorld, last_ticker: u32) -> Vec<(MineBlast, f32, f32)> {
    world
        .tickers
        .iter()
        .filter(|t| t.id > last_ticker)
        .filter_map(|t| mine_blast_for_ticker(&t.text).map(|b| (b, t.x, t.z)))
        .collect()
}

/// `(pool, gain)` of each layer of `blast`, in retail part order.
fn mine_blast_layers(bank: &AudioBank, blast: MineBlast) -> [(&[Handle<AudioSource>], f32); 3] {
    let m = &bank.m66;
    match blast {
        MineBlast::AntiTank => [
            (
                or_pool(&m.mine_at_impact, bank.m38.pool(M38Key::Scape(Scape::DemoCrack))),
                MIX_MINE_GAIN,
            ),
            (&m.mine_at_body, MIX_MINE_AT_BODY_GAIN),
            (&m.mine_at_metal, MIX_MINE_AT_METAL_GAIN),
        ],
        MineBlast::AntiPersonnel => [
            (
                or_pool(&m.mine_ap_body, bank.m38.pool(M38Key::Weapon(WeaponSound::Mine))),
                MIX_MINE_AP_GAIN,
            ),
            (&m.mine_ap_muffled, MIX_MINE_AP_LAYER_GAIN),
            (&m.mine_ap_tail, MIX_MINE_AP_LAYER_GAIN),
        ],
    }
}

/// How far a mine blast carries: the anti-tank charge is a heavy blast, the AP mine a
/// grenade-sized one.
pub(crate) fn mine_blast_range(blast: MineBlast) -> SoundRange {
    match blast {
        MineBlast::AntiTank => SoundRange::Far,
        MineBlast::AntiPersonnel => SoundRange::Medium,
    }
}

/// Play `blast` at `(x, z)`. Returns whether anything sounded.
fn play_mine_blast(
    commands: &mut Commands,
    director: &mut AudioDirector,
    bank: &AudioBank,
    ear: CameraEar,
    blast: MineBlast,
    x: f32,
    z: f32,
) -> bool {
    let Spot { gain: atten, pan } = ear.locate(mine_blast_range(blast), x, z);
    if atten <= INAUDIBLE_GAIN {
        return false;
    }
    let mut played = false;
    for (pool, gain) in mine_blast_layers(bank, blast) {
        if pool.is_empty() {
            continue;
        }
        let h = director.pick(pool);
        play_at(commands, h, atten * gain, pan);
        played = true;
    }
    played
}

/// BUG-231: the team-weapon HMG bank behind an M38 machine-gun sound.
pub(crate) fn hmg_kind_for_sound(sound: WeaponSound) -> Option<HmgKind> {
    use WeaponSound as W;
    Some(match sound {
        W::Lmg42 => HmgKind::Mg42,
        W::Mg34 => HmgKind::Mg34,
        W::M2hb => HmgKind::M2hb,
        W::M1919 => HmgKind::M1919,
        W::Vickers => HmgKind::Vickers,
        W::Maxim => HmgKind::Maxim,
        W::Dshk => HmgKind::Dshk,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_clip_of_several_pools_is_held_once() {
        let mut shared = SharedClips::default();
        let shot = shared.bytes_of(vec![1; 100]);
        let other = shared.bytes_of(vec![2; 40]);
        let again = shared.bytes_of(vec![1; 100]);
        assert!(Arc::ptr_eq(&shot, &again));
        assert!(!Arc::ptr_eq(&shot, &other));
        assert_eq!((shared.clips.len(), shared.held()), (2, 140));
    }

    #[test]
    fn t70_and_scout_announcers_are_not_the_t34() {
        let soviet = |role, stem: &str, name: &str| {
            unit_ready_code(Faction::Soviet, role, stem, name, false)
        };
        assert_eq!(soviet(SquadRole::LightTank, "t-70m_mp", "T-70M"), "t70");
        assert_eq!(
            soviet(
                SquadRole::LightTank,
                "t_34_76_squad_mp",
                "T-34/76 Medium Tank"
            ),
            "t34"
        );
        assert_eq!(
            soviet(
                SquadRole::ScoutVehicle,
                "m3a1_scout_car_squad_mp",
                "M3A1 Scout Car"
            ),
            "arc"
        );
        assert_eq!(
            soviet(
                SquadRole::Halftrack,
                "m5_halftrack_squad_mp",
                "M5 Half-Track"
            ),
            "hft"
        );
        // No stem: the display name still finds the line.
        assert_eq!(soviet(SquadRole::LightTank, "", "T-70M"), "t70");
    }

    /// Issues #86 and #98: each gun of a vehicle fires its own bursts, and the Quad .50 has
    /// the report of its four barrels.
    #[test]
    fn playtest_fix_vehicle_guns_sound_for_themselves() {
        let keys: std::collections::BTreeSet<u32> =
            [None, Some(2), Some(3), Some(4)].map(|hp| burst_gate_key(Some(7), hp, 0.0, 0.0)).into();
        assert_eq!(keys.len(), 4, "coax, hull and pintle never silence each other");
        assert_ne!(burst_gate_key(Some(7), Some(2), 0.0, 0.0), burst_gate_key(Some(8), Some(2), 0.0, 0.0));
        assert_eq!(burst_gate_key(Some(7), Some(2), 0.0, 0.0), burst_gate_key(Some(7), Some(2), 9.0, 9.0), "it moves");
        let quad = weapon_route_for_stem(poz2_sim::combat::situational_modifiers::QUAD_FIFTY, Faction::Soviet, "").expect("a route");
        assert_eq!(quad.sound, WeaponSound::Quad50);
    }

    /// M26: the SU-85 announces itself, never as a T-34, and every army routes
    /// vehicles by `sbps` stem with the generic line as the only fallback.
    #[test]
    fn su85_announcer_routes_by_sbps_stem_never_to_the_t34() {
        use SquadRole as R;
        assert_eq!(
            unit_ready_code(
                Faction::Soviet,
                R::TankDestroyer,
                "su-85_mp",
                "SU-85",
                false
            ),
            "s85"
        );
        assert_eq!(
            unit_ready_code(
                Faction::Soviet,
                R::TankDestroyer,
                "",
                "SU-85 Tank Destroyer",
                false
            ),
            "s85"
        );
        assert_eq!(
            unit_ready_code(Faction::Soviet, R::AssaultGun, "su-76m_mp", "SU-76M", false),
            "s76"
        );
        assert_eq!(
            unit_ready_code(
                Faction::Soviet,
                R::AssaultGun,
                "isu-152_mp",
                "ISU-152",
                false
            ),
            "isu"
        );
        assert_eq!(
            unit_ready_code(
                Faction::Soviet,
                R::RocketArtillery,
                "katyusha_bm-13n_squad_mp",
                "",
                false
            ),
            "kat"
        );
        // Soviet vehicles without a dedicated line take the generic one, not the T-34.
        for stem in [
            "kv-8_mp",
            "kv-2_mp",
            "soviet_76mm_sherman_mp",
            "zis_6_supply_truck_mp",
        ] {
            let code = unit_ready_code(Faction::Soviet, R::LightTank, stem, "", false);
            assert_eq!(code, "gen", "{stem}");
        }
        let cases = [
            (Faction::Wehrmacht, "panther_squad_mp", "pnt"),
            (Faction::Wehrmacht, "panzer_iv_squad_mp", "pn4"),
            (Faction::Wehrmacht, "elefant_tank_destroyer_squad_mp", "ele"),
            (Faction::Wehrmacht, "scoutcar_sdkfz222_mp", "222"),
            (Faction::Wehrmacht, "stug_iii_squad_mp", "stu"),
            (Faction::Wehrmacht, "ostwind_squad_mp", "ost"),
            (Faction::UsForces, "m36_tank_destroyer_squad_mp", "m36"),
            (Faction::UsForces, "m4a3_sherman_squad_mp", "she"),
            (
                Faction::UsForces,
                "m4a3_76mm_sherman_bulldozer_squad_mp",
                "bdz",
            ),
            (Faction::UsForces, "m5a1_stuart_squad_mp", "stu"),
            (Faction::UsForces, "m8_greyhound_squad_mp", "gry"),
            (Faction::UsForces, "m26_pershing_mp", "gen"),
            (Faction::Okw, "king_tiger_squad_mp", "ktg"),
            (Faction::Okw, "jagdtiger_td_squad_mp", "jtg"),
            (Faction::Okw, "sturmtiger_squad_mp", "stg"),
            (Faction::Okw, "west_german_tiger_squad_mp", "tgr"),
            (Faction::Okw, "panzer_ii_luchs_squad_mp", "llt"),
            (Faction::Okw, "armored_car_sdkfz_234_squad_mp", "pum"),
            (Faction::British, "comet_tank_squad_mp", "cmt"),
            (Faction::British, "cromwell_mk4_75mm_squad_mp", "cmw"),
            (Faction::British, "sherman_firefly_squad_mp", "sfi"),
            (Faction::British, "churchill_crocodile_mp", "ccr"),
            (Faction::British, "churchill_default_squad_mp", "cmk"),
        ];
        for (faction, stem, want) in cases {
            assert_eq!(
                unit_ready_code(faction, R::LightTank, stem, "", false),
                want,
                "{faction:?} {stem}"
            );
        }
        // Every code a table can name is one the loader asks the archive for.
        for faction in Faction::all() {
            let codes = unit_ready_codes(faction);
            assert!(codes.contains(&"gen"));
            assert!(!codes.contains(&"t34") || faction == Faction::Soviet);
        }
    }

    /// Live archives: every army's generic line and the SU-85 line decode, and the
    /// SU-85 clip is the `s85` file, not a T-34 one.
    #[test]
    fn unit_ready_lines_load_from_live_archives_for_all_five_armies() {
        let Some(vfs) = retail_vfs() else {
            eprintln!("skipping: CoH2 install not found");
            return;
        };
        let all_smf: Vec<String> = vfs
            .iter()
            .filter(|e| e.vfs_path.ends_with(".smf"))
            .map(|e| e.vfs_path.clone())
            .collect();
        let pools = RawUnitReadyPools::load(&vfs, &all_smf);
        let has =
            |f: Faction, code: &str| pools.clips.iter().any(|(pf, c, _)| *pf == f && *c == code);
        for faction in Faction::all() {
            assert!(
                has(faction, "gen"),
                "{faction:?} has no generic unit-ready line"
            );
        }
        assert!(has(Faction::Soviet, "s85"));
        let s85: Vec<&String> = pools
            .paths
            .iter()
            .filter(|(f, c, _)| *f == Faction::Soviet && *c == "s85")
            .map(|(_, _, p)| p)
            .collect();
        assert!(!s85.is_empty());
        for p in s85 {
            assert!(p.contains("sb_int_unc_s85gen") && !p.contains("t34"), "{p}");
        }
        for (f, code, clips) in &pools.clips {
            for clip in clips {
                assert!(
                    clip.len() > 2_000 && (clip.starts_with(b"RIFF") || clip.starts_with(b"OggS")),
                    "{f:?} {code}"
                );
            }
        }
        // Report table codes the archive lacks; they fall back to `gen` at play time.
        let mut missing = Vec::new();
        for faction in Faction::all() {
            for code in unit_ready_codes(faction) {
                if !has(faction, code) {
                    missing.push(format!("{faction:?}:{code}"));
                }
            }
        }
        assert!(
            missing.is_empty(),
            "unit-ready codes without a clip: {missing:?}"
        );
        assert!(pools.clip_count() <= 140, "{}", pools.clip_count());
    }

    #[test]
    fn t70_and_scout_voices_are_not_medium_tank_crews() {
        assert_eq!(
            soviet_voice_kind(SquadRole::LightTank, "T-70M", false),
            SovietVoiceKind::T70
        );
        assert_eq!(
            soviet_voice_kind(SquadRole::LightTank, "T-34/76", false),
            SovietVoiceKind::Tank
        );
        assert_eq!(
            soviet_voice_kind(SquadRole::ScoutVehicle, "M3A1 Scout Car", false),
            SovietVoiceKind::Scout
        );
        assert_eq!(
            soviet_voice_kind(SquadRole::Halftrack, "SdKfz 251", false),
            SovietVoiceKind::Scout
        );
        assert_eq!(
            soviet_voice_kind(SquadRole::ScoutVehicle, "Universal Carrier", false),
            SovietVoiceKind::Scout
        );
        assert_ne!(
            soviet_voice_kind(SquadRole::ScoutVehicle, "M3A1 Scout Car", false),
            SovietVoiceKind::Tank
        );
    }

    #[test]
    fn sniper_crack_and_scout_mg_are_louder_than_rifles_and_hmg() {
        let sniper = arm_choice(Faction::Soviet, Some(SquadRole::Sniper), "Sniper", false);
        assert_eq!(sniper.pool, WeaponPool::SniperCrack);
        assert_eq!(sniper.clock, ArmClock::Sniper);
        assert_eq!(sniper.volume, SNIPER_CRACK_GAIN);
        assert!(sniper.volume >= HMG_BURST_GAIN);

        let scout = arm_choice(
            Faction::UsForces,
            Some(SquadRole::ScoutVehicle),
            "M3A1 Scout Car",
            false,
        );
        assert_eq!(scout.pool, WeaponPool::ScoutHmg);
        assert_eq!(scout.clock, ArmClock::Hmg);
        assert_eq!(scout.volume, SCOUT_MG_GAIN);
        assert!(scout.volume >= HMG_BURST_GAIN);
        assert_ne!(scout.pool, WeaponPool::Rifle);

        let halftrack = arm_choice(
            Faction::Wehrmacht,
            Some(SquadRole::Halftrack),
            "SdKfz 251",
            false,
        );
        assert_eq!(halftrack.pool, WeaponPool::ScoutHmg);
        assert_eq!(halftrack.volume, SCOUT_MG_GAIN);

        let rifle = arm_choice(
            Faction::Soviet,
            Some(SquadRole::LineInfantry),
            "Conscript",
            false,
        );
        assert_eq!(rifle.pool, WeaponPool::Rifle);
        assert_eq!(rifle.clock, ArmClock::Rifle);
        assert!(sniper.volume > rifle.volume);
        assert!(scout.volume > rifle.volume);

        let guards = arm_choice(
            Faction::Soviet,
            Some(SquadRole::LineInfantry),
            "Guards Rifle Infantry",
            true,
        );
        assert_eq!(guards.pool, WeaponPool::Ptrs);
    }

    /// BUG-113: a sniper crack is louder than a rifle or an HMG and still audible
    /// past 100 m, where a rifle (Near, silent at 68 m) and a tank gun (Medium,
    /// silent at 95 m) are gone. It stays under speech and never clips.
    #[test]
    fn bug113_sniper_crack_is_louder_and_carries_farther_than_rifles() {
        assert!(SNIPER_CRACK_GAIN > RIFLE_GAIN);
        assert!(SNIPER_CRACK_GAIN > HMG_BURST_GAIN);
        assert!(SNIPER_CRACK_GAIN < 1.0);
        assert!(SNIPER_CRACK_GAIN < MIX_UNIT_SELECT_GAIN);
        assert!(SNIPER_CRACK_GAIN < MIX_ANNOUNCER_GAIN);
        assert_eq!(WeaponFamily::Sniper.gain(), SNIPER_CRACK_GAIN);
        assert_eq!(WeaponFamily::Sniper.range(), SoundRange::SniperCrack);
        assert_eq!(
            shot_range(false, Some(SquadRole::Sniper), None),
            SoundRange::SniperCrack
        );
        assert_eq!(
            shot_range(false, None, Some(WeaponFamily::Sniper)),
            SoundRange::SniperCrack
        );
        assert_eq!(
            shot_range(false, Some(SquadRole::LineInfantry), None),
            SoundRange::Near
        );
        let ear = CameraEar::at(Vec3::ZERO);
        assert_eq!(ear.gain(SoundRange::Near, 80.0, 0.0), 0.0);
        assert_eq!(ear.gain(SoundRange::Medium, 100.0, 0.0), 0.0);
        let at_80 = ear.gain(SoundRange::SniperCrack, 80.0, 0.0);
        let at_110 = ear.gain(SoundRange::SniperCrack, 110.0, 0.0);
        assert!(at_80 > 0.15, "sniper at 80 m: {at_80}");
        assert!(at_110 > 0.0, "sniper at 110 m: {at_110}");
        assert!(at_80 > at_110);
        assert_eq!(ear.gain(SoundRange::SniperCrack, 125.0, 0.0), 0.0);
        assert_eq!(ear.gain(SoundRange::SniperCrack, 130.0, 0.0), 0.0);
        let wide = CameraEar {
            zoom: MAX_CAMERA_DISTANCE,
            ..ear
        };
        assert_eq!(
            wide.gain(SoundRange::SniperCrack, 20.0, 0.0),
            ear.gain(SoundRange::SniperCrack, 20.0, 0.0),
            "the crack does not dip with the tactical zoom"
        );
        let british = weapon_route_for_stem(
            "boys_at_rifle_sniper_mp",
            Faction::British,
            "sniper_british_squad_mp",
        )
        .unwrap();
        assert_eq!(british.sound, WeaponSound::EnfieldSniper);
        assert_eq!(british.family, WeaponFamily::Sniper);
        assert_eq!(
            weapon_route_for_stem("boys_at_rifle_mp", Faction::British, "")
                .unwrap()
                .family,
            WeaponFamily::AtRifle
        );
        assert_eq!(
            weapon_route_for_stem("g43_sniper_sniper_mp", Faction::Wehrmacht, "")
                .unwrap()
                .family,
            WeaponFamily::Sniper
        );
        assert_eq!(
            weapon_route_for_stem("m9130_sniper_rifle_mp", Faction::Soviet, "")
                .unwrap()
                .family,
            WeaponFamily::Sniper
        );
    }

    /// BUG-114: a British player's own squad speaks British. An enemy Soviet squad,
    /// and a squad whose owner is not a player, do not get a Soviet pin line.
    #[test]
    fn bug114_british_pin_voice_never_falls_back_to_soviet() {
        let mut w = m31_world();
        w.players[0].faction = Faction::British;
        if w.players.len() > 1 {
            w.players[1].faction = Faction::Soviet;
        }
        let own = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
        let enemy = w.spawn_squad(1, SquadRole::Sniper).unwrap();
        w.squads.get_mut(&own).unwrap().retail_squad = "tommy_squad_mp".into();
        w.squads.get_mut(&enemy).unwrap().retail_squad = "sniper_team_mp".into();
        let (faction, speaker) = suppression_speaker(&w, 0, &w.squads[&own]).unwrap();
        assert_eq!(faction, Faction::British);
        assert_eq!(speaker, Speaker::CbTommy);
        assert!(speaker.code().starts_with("cb_"));
        assert!(suppression_speaker(&w, 0, &w.squads[&enemy]).is_none());
        w.squads.get_mut(&own).unwrap().owner = 9;
        assert!(suppression_speaker(&w, 9, &w.squads[&own]).is_none());
        for faction in FACTIONS {
            for role in [
                SquadRole::LineInfantry,
                SquadRole::Sniper,
                SquadRole::Pioneer,
                SquadRole::LightTank,
            ] {
                let speaker = speaker_for_squad(faction, role, "", "", false);
                assert_eq!(speaker.faction(), faction);
                for line in VoiceLine::ALL {
                    for key in m38_voice_keys(speaker, line) {
                        let M38Key::Voice(cast, _) = key else {
                            panic!("{key:?}");
                        };
                        assert_eq!(cast.faction(), faction, "{speaker:?} {line:?}");
                        if faction == Faction::British {
                            assert!(
                                cast.code().starts_with("cb_"),
                                "{speaker:?} {line:?} -> {cast:?}"
                            );
                        }
                    }
                }
            }
        }
    }

    /// Live archives: sniper banks are the real rifle cracks, and every speech and
    /// announcer pool stays inside its army. British pools hold no `sb_` clip.
    #[test]
    fn bug113_bug114_live_sniper_cracks_and_no_cross_faction_speech() {
        let Some(vfs) = retail_vfs() else {
            eprintln!("skipping: CoH2 install not found");
            return;
        };
        let all_smf: Vec<String> = vfs
            .iter()
            .filter(|e| e.vfs_path.ends_with(".smf"))
            .map(|e| e.vfs_path.clone())
            .collect();
        let (mut mosin, mut g43, mut enfield) = (0, 0, 0);
        for p in &all_smf {
            if is_mosin_sniper_crack(p) {
                mosin += 1;
                assert!(!p.contains("/m9130/fire/"), "{p}");
            }
            if is_g43_sniper_crack(p) {
                g43 += 1;
            }
            if is_enfield_sniper_crack(p) {
                enfield += 1;
            }
            let name = p.rsplit('/').next().unwrap_or(p);
            if name.contains("reload") {
                assert!(!is_mosin_sniper_crack(p), "{p}");
                assert!(!is_g43_sniper_crack(p), "{p}");
                assert!(!is_enfield_sniper_crack(p), "{p}");
            }
        }
        assert!(mosin >= 5, "mosin sniper cracks: {mosin}");
        assert!(g43 >= 5, "g43 sniper cracks: {g43}");
        assert!(enfield >= 3, "lee-enfield sniper cracks: {enfield}");

        let m38 = RawM38Pools::load(&vfs, &all_smf);
        let mut speech = 0usize;
        let mut british_speech = 0usize;
        let mut british_pin = 0usize;
        for (key, paths) in &m38.paths {
            match *key {
                M38Key::Voice(speaker, line) => {
                    for p in paths {
                        let name = p.rsplit('/').next().unwrap();
                        assert!(
                            name.starts_with(&format!("{}_", speaker.clip_code())),
                            "{key:?}: {p}"
                        );
                        assert_eq!(race_faction(name), race_faction(speaker.clip_code()), "{p}");
                        if speaker.faction() == Faction::British {
                            assert!(!name.starts_with("sb_"), "{p}");
                            assert!(!p.contains("/soviet/"), "{p}");
                            british_speech += 1;
                            if line == VoiceLine::Pinned || line == VoiceLine::Retreat {
                                british_pin += 1;
                            }
                        }
                        speech += 1;
                    }
                }
                M38Key::Intel(faction, _) | M38Key::Casualty(faction) => {
                    for p in paths {
                        let name = p.rsplit('/').next().unwrap();
                        assert_eq!(race_faction(name), Some(faction), "{key:?}: {p}");
                        if faction == Faction::British {
                            assert!(!name.starts_with("sb_"), "{p}");
                            british_speech += 1;
                        }
                        speech += 1;
                    }
                }
                M38Key::Weapon(WeaponSound::G43) => {
                    assert!(!paths.is_empty());
                    for p in paths {
                        assert!(is_g43_sniper_crack(p), "{p}");
                    }
                }
                M38Key::Weapon(WeaponSound::EnfieldSniper) => {
                    assert!(!paths.is_empty());
                    for p in paths {
                        assert!(is_enfield_sniper_crack(p), "{p}");
                    }
                }
                _ => {}
            }
        }
        assert!(british_pin > 0, "British pin/retreat lines did not load");
        assert!(speech > 700, "speech clips checked: {speech}");

        for faction in FACTIONS {
            let mut n = 0;
            for p in &all_smf {
                if !pin_voice_file(faction, p) {
                    continue;
                }
                let name = p.rsplit('/').next().unwrap();
                assert_eq!(race_faction(name), Some(faction), "{faction:?} pin {p}");
                if faction == Faction::British {
                    assert!(!name.starts_with("sb_"), "{p}");
                }
                n += 1;
            }
            assert!(n > 0, "{faction:?} pin pool is empty");
        }

        let m31 = RawM31Pools::load(&vfs, &all_smf);
        let mut under_fire = 0;
        for (label, path) in &m31.paths {
            if !label.starts_with("under_fire_") {
                continue;
            }
            let name = path.rsplit('/').next().unwrap();
            let race = race_faction(name).unwrap_or_else(|| panic!("{label}: {path}"));
            let expect = if label.contains("British") {
                Faction::British
            } else if label.contains("Soviet") {
                Faction::Soviet
            } else if label.contains("Wehrmacht") {
                Faction::Wehrmacht
            } else if label.contains("UsForces") {
                Faction::UsForces
            } else if label.contains("Okw") {
                Faction::Okw
            } else {
                panic!("unlabelled under-fire pool {label}");
            };
            assert_eq!(race, expect, "{label}: {path}");
            if expect == Faction::British {
                assert!(!name.starts_with("sb_"), "{path}");
            }
            under_fire += 1;
        }
        assert!(under_fire > 0, "no under-fire lines");

        let ready = RawUnitReadyPools::load(&vfs, &all_smf);
        let mut ready_n = 0;
        for (faction, _, path) in &ready.paths {
            let name = path.rsplit('/').next().unwrap();
            assert_eq!(race_faction(name), Some(*faction), "{path}");
            assert!(name.starts_with(unit_ready_stem(*faction)), "{path}");
            if *faction == Faction::British {
                assert!(!name.starts_with("sb_"), "{path}");
            }
            ready_n += 1;
        }
        assert!(ready_n > 0, "no unit-ready lines");

        let crews = RawVehicleVoicePools::load(&vfs, &all_smf);
        let mut crew_n = 0;
        for (bank, paths) in VehicleVoiceBank::ALL.iter().zip(
            crews
                .sel_paths
                .iter()
                .zip(crews.ord_paths.iter())
                .map(|(s, o)| s.iter().chain(o.iter())),
        ) {
            for path in paths {
                let name = path.rsplit('/').next().unwrap();
                assert_eq!(race_faction(name), Some(bank.faction()), "{bank:?}: {path}");
                if bank.faction() == Faction::British {
                    assert!(!name.starts_with("sb_"), "{path}");
                }
                crew_n += 1;
            }
        }
        assert!(crew_n > 0, "no vehicle crew lines");
        eprintln!(
            "BUG-114 speech audit: {speech} m38, {british_speech} british, {british_pin} british pin/retreat, {under_fire} under fire, {ready_n} unit ready, {crew_n} crews"
        );
    }

    fn retail_vfs() -> Option<Vfs> {
        let dir = poz2_vfs::discover_coh2_install(None).ok()?;
        Vfs::mount(&dir, "english").ok()
    }

    /// One retail AT gun per army, by the names the sim gives them.
    const ARMY_AT_GUNS: [(Faction, &str, AtGunKind); 6] = [
        (
            Faction::Soviet,
            "ZiS-3 76mm Divisional Gun",
            AtGunKind::Zis3,
        ),
        (
            Faction::Soviet,
            "M-42 45mm Anti-Tank Gun",
            AtGunKind::Soviet45mm,
        ),
        (Faction::Wehrmacht, "PaK 40 75mm AT Gun", AtGunKind::Pak40),
        (Faction::Okw, "Raketenwerfer 43", AtGunKind::Raketenwerfer),
        (
            Faction::UsForces,
            "M1 57mm Anti-tank Gun",
            AtGunKind::Usf57mm,
        ),
        (
            Faction::British,
            "6-Pounder Anti-Tank Gun",
            AtGunKind::SixPounder,
        ),
    ];

    #[test]
    fn every_army_at_gun_routes_to_its_own_retail_report() {
        for (faction, name, want) in ARMY_AT_GUNS {
            assert_eq!(at_gun_kind(faction, name), want, "{faction:?} {name}");
        }
        // Unknown names fall back to the army's standard gun.
        assert_eq!(at_gun_kind(Faction::Soviet, "AT gun"), AtGunKind::Zis3);
        assert_eq!(at_gun_kind(Faction::Wehrmacht, ""), AtGunKind::Pak40);
        assert_eq!(at_gun_kind(Faction::Okw, ""), AtGunKind::Raketenwerfer);
        assert_eq!(at_gun_kind(Faction::UsForces, ""), AtGunKind::Usf57mm);
        assert_eq!(at_gun_kind(Faction::British, ""), AtGunKind::SixPounder);
        // An OKW PaK 40 is still a PaK 40.
        assert_eq!(at_gun_kind(Faction::Okw, "PaK 40"), AtGunKind::Pak40);
        // The 6-pounder shares the 57 mm clips, as retail `uk_6lb_at_gun_fire.bsc` does.
        assert_eq!(
            AtGunKind::SixPounder.clip_prefixes(),
            AtGunKind::Usf57mm.clip_prefixes()
        );
    }

    /// M26: distance rolloff is `1 / (1 + (d / ref)^1.45)` with no step anywhere: the
    /// old curve dropped from 0.06 to silence at 165 m and every gate cut at 0.02.
    #[test]
    fn distance_rolloff_is_smooth_with_no_cutoff_step() {
        assert!((rolloff_gain(0.0) - 1.0).abs() < 1e-6);
        assert!((rolloff_gain(ROLLOFF_REF_M) - 0.5).abs() < 1e-4);
        let at_100 = 1.0 / (1.0 + (100.0f32 / ROLLOFF_REF_M).powf(1.45));
        assert!((rolloff_gain(100.0) - at_100).abs() < 1e-5);
        // Past the old 165 m wall the fight is still heard.
        assert!(rolloff_gain(170.0) > 0.08);
        assert_eq!(rolloff_gain(AUDIBLE_EDGE_M), 0.0);
        assert_eq!(rolloff_gain(f32::NAN), 0.0);
        let mut last = rolloff_gain(0.0);
        let mut d = 0.25;
        while d <= AUDIBLE_EDGE_M + 1.0 {
            let g = rolloff_gain(d);
            assert!(g <= last + 1e-6, "{d} m rises");
            assert!(last - g < 0.01, "{d} m steps by {}", last - g);
            last = g;
            d += 0.25;
        }
        // Engines follow the same smooth curve, shorter.
        assert!((tank_engine_target(0.0) - MIX_ENGINE_LOOP_GAIN).abs() < 1e-6);
        assert!(
            tank_engine_target(60.0) > 0.0 && tank_engine_target(60.0) < tank_engine_target(30.0)
        );
        assert_eq!(tank_engine_target(AUDIBLE_EDGE_M), 0.0);
        // The HMG burst body eases out too instead of holding a 0.2 floor.
        assert!(hmg_burst_gain(0.0, 1.0) < 1e-6);
        assert!(hmg_burst_gain(INAUDIBLE_GAIN * 1.5, 1.0) < 0.15);
        assert!(hmg_burst_gain(1.0, 1.0) > 0.99);
        // Demolition charges carry further than AT guns, which carry further than rifles.
        let far = rolloff_gain(150.0);
        assert!(demo_blast_gain(far) > at_gun_report_gain(far));
        assert!(at_gun_report_gain(far) > far * RIFLE_GAIN);
    }

    /// M30: the retail mix. Every layer sits in its band, nothing can clip on its own,
    /// and the hierarchy holds: announcer, speech and incoming artillery over every
    /// small arm, small arms over the music and the engines.
    #[test]
    fn retail_mix_gain_hierarchy_is_balanced() {
        let band = |name: &str, g: f32, lo: f32, hi: f32| {
            assert!((lo..=hi).contains(&g), "{name} {g} outside {lo}..={hi}");
        };
        band("explosion", MIX_EXPLOSION_GAIN, 0.85, 1.0);
        band("heavy explosion", MIX_EXPLOSION_HEAVY_GAIN, 0.85, 1.0);
        band("demo charge", demo_blast_gain(1.0), 0.85, 1.0);
        band("artillery whistle", MIX_ARTILLERY_WHISTLE_GAIN, 0.75, 0.85);
        // PT-30: the whines sit under the gunfire, a smoke shell's under a bomb's.
        band("mortar whistle", MIX_MORTAR_WHISTLE_GAIN, 0.40, 0.55);
        band("smoke whistle", MIX_SMOKE_WHISTLE_GAIN, 0.20, 0.35);
        band("field-gun whistle", MIX_FIELD_GUN_WHISTLE_GAIN, 0.75, 0.85);
        band("tank cannon", MIX_TANK_CANNON_GAIN, 0.75, 0.92);
        band("AT gun", at_gun_report_gain(1.0), 0.75, 0.92);
        for (name, g) in [
            ("select", MIX_UNIT_SELECT_GAIN),
            ("order", MIX_UNIT_ORDER_GAIN),
            ("shout", MIX_UNIT_SHOUT_GAIN),
            ("announcer", MIX_ANNOUNCER_GAIN),
            ("suppression", MIX_SUPPRESSION_VOICE_GAIN),
        ] {
            band(name, g, 0.80, 0.92);
        }
        band("ambient music", MIX_MUSIC_AMBIENT_GAIN, 0.22, 0.32);
        band("combat music", MIX_MUSIC_COMBAT_GAIN, 0.22, 0.32);
        band("engine", tank_engine_target(0.0), 0.25, 0.42);
        // Every small arm every army fields, through the real routing table.
        let roles = [
            None,
            Some(SquadRole::LineInfantry),
            Some(SquadRole::Pioneer),
            Some(SquadRole::MachineGun),
            Some(SquadRole::Sniper),
            Some(SquadRole::LightTank),
            Some(SquadRole::ScoutVehicle),
            Some(SquadRole::Halftrack),
        ];
        let mut loudest_small_arm = 0.0f32;
        for faction in [
            Faction::Soviet,
            Faction::Wehrmacht,
            Faction::UsForces,
            Faction::Okw,
            Faction::British,
        ] {
            for role in roles {
                for (name, ptrs) in [
                    ("Conscript", false),
                    ("Shock Troops", false),
                    ("Guards", true),
                ] {
                    let arm = arm_choice(faction, role, name, ptrs);
                    if role == Some(SquadRole::Sniper) {
                        // BUG-113: the crack sits above the small-arms bed and under speech.
                        band(
                            &format!("sniper {faction:?} {name}"),
                            arm.volume,
                            0.72,
                            0.81,
                        );
                        assert!(arm.volume > RIFLE_GAIN && arm.volume < MIX_UNIT_SELECT_GAIN);
                    } else {
                        band(
                            &format!("{faction:?} {role:?} {name}"),
                            arm.volume,
                            0.48,
                            0.65,
                        );
                        loudest_small_arm = loudest_small_arm.max(arm.volume);
                    }
                }
            }
        }
        // A sustained MG at the camera tops out at its own gain, inside the band.
        band("hmg burst", hmg_burst_gain(1.0, HMG_BURST_GAIN), 0.48, 0.65);
        let speech_floor = [
            MIX_UNIT_SELECT_GAIN,
            MIX_UNIT_ORDER_GAIN,
            MIX_ANNOUNCER_GAIN,
            MIX_ARTILLERY_WHISTLE_GAIN,
        ]
        .into_iter()
        .fold(f32::MAX, f32::min);
        assert!(
            speech_floor > loudest_small_arm + 0.1,
            "{speech_floor} vs {loudest_small_arm}"
        );
        assert!(MIX_ANNOUNCER_GAIN > loudest_small_arm);
        assert!(MIX_ARTILLERY_WHISTLE_GAIN > loudest_small_arm);
        let bed = MIX_MUSIC_AMBIENT_GAIN
            .max(MIX_MUSIC_COMBAT_GAIN)
            .max(MIX_ENGINE_LOOP_GAIN);
        assert!(
            RIFLE_GAIN > bed,
            "small arms {RIFLE_GAIN} over the bed {bed}"
        );
        assert!(MIX_EXPLOSION_HEAVY_GAIN >= MIX_EXPLOSION_GAIN);
        assert!(MIX_ARTILLERY_WHISTLE_GAIN >= MIX_MORTAR_WHISTLE_GAIN);
        // Loops follow the master volume smoothly, and distance only ever lowers a layer.
        assert!(
            (looping_volume(MIX_ENGINE_LOOP_GAIN, 0.5) - MIX_ENGINE_LOOP_GAIN * 0.5).abs() < 1e-6
        );
        assert!(tank_engine_target(40.0) < tank_engine_target(10.0));
        let far = rolloff_gain(120.0);
        assert!(far * MIX_EXPLOSION_GAIN < MIX_EXPLOSION_GAIN && far > 0.0);
    }

    #[test]
    fn at_gun_reports_stay_loud_across_the_screen() {
        // Up close the report is the full AT-gun gain, a cannon-class crack.
        assert!((at_gun_report_gain(1.0) - AT_GUN_GAIN).abs() < 1e-6);
        // M47: an AT gun is a Medium sound. At the end of its roll-off (78 m) it still
        // cracks well over a rifle at the same spot.
        let ear = CameraEar::at(Vec3::ZERO);
        let far = ear.gain(SoundRange::Medium, 78.0, 0.0);
        assert!(far > 0.0);
        assert!(
            at_gun_report_gain(far) >= 0.3,
            "{}",
            at_gun_report_gain(far)
        );
        assert!(at_gun_report_gain(far) > far * 0.36 * 3.0);
        // Out of earshot (past the Medium edge, 95 m): silent.
        for d in [96.0, 400.0] {
            assert_eq!(
                at_gun_report_gain(ear.gain(SoundRange::Medium, d, 0.0)),
                0.0
            );
        }
        // Closer is never quieter.
        let mut last = 0.0;
        for d in [160.0, 120.0, 80.0, 40.0, 10.0, 0.0] {
            let g = at_gun_report_gain(ear.gain(SoundRange::Medium, d, 0.0));
            assert!(g >= last, "{d} m: {g} < {last}");
            last = g;
        }
    }

    /// Every army's AT gun, the rocket launch and the Molotov glass decode as playable
    /// audio from the live `Sound*.sga` archives.
    #[test]
    fn at_gun_rocket_and_molotov_clips_load_from_live_archives() {
        let Some(vfs) = retail_vfs() else {
            eprintln!("skipping: CoH2 install not found");
            return;
        };
        let all_smf: Vec<String> = vfs
            .iter()
            .filter(|e| e.vfs_path.ends_with(".smf"))
            .map(|e| e.vfs_path.clone())
            .collect();
        let pools = RawM21Pools::load(&vfs, &all_smf);
        let playable = |clip: &Vec<u8>| clip.starts_with(b"RIFF") || clip.starts_with(b"OggS");
        for (faction, name, _) in ARMY_AT_GUNS {
            let kind = at_gun_kind(faction, name);
            let body = &pools.at_body[kind.bucket()];
            assert!(
                body.len() >= 3,
                "{faction:?} {name}: {} body clips",
                body.len()
            );
            assert!(
                body.iter().all(|c| c.len() > 2_000 && playable(c)),
                "{name}"
            );
            if kind.clip_prefixes().1.is_some() {
                let crack = &pools.at_crack[kind.bucket()];
                assert!(
                    !crack.is_empty() && crack.iter().all(playable),
                    "{name} crack"
                );
            }
        }
        assert!(pools.rocket_launch.len() >= 3, "katyusha_fire clips");
        assert!(pools.rocket_launch.iter().all(playable));
        assert!(!pools.rocket_launch_us.is_empty(), "p47_rocket clips");
        assert!(pools.molotov_glass.len() >= 3, "molotov glass");
        assert!(!pools.molotov_burst.is_empty(), "molotov noglass");
        assert!(pools.clip_count() >= 20);
    }

    /// JD's report: the KV-1 spoke with the T-34/76 crew. Every heavy or special
    /// vehicle now picks its own retail crew from its stem or display name.
    #[test]
    fn looping_sinks_follow_master_volume() {
        assert_eq!(looping_volume(0.24, 1.0), 0.24);
        assert!((looping_volume(0.24, 0.5) - 0.12).abs() < 1e-6);
        assert_eq!(looping_volume(0.9, 0.0), 0.0);
        assert_eq!(looping_volume(0.5, f32::NAN), 0.5);
        assert_eq!(looping_volume(-1.0, 1.0), 0.0);
        assert_eq!(looping_volume(0.8, 3.0), 0.8);
    }

    #[test]
    fn kv1_and_special_vehicles_pick_their_own_crew_bank() {
        use VehicleVoiceBank as B;
        let lt = SquadRole::LightTank;
        let kv1 = speech_bank_for_squad(Faction::Soviet, lt, "kv-1_commander_mp", "");
        assert_eq!(kv1, Some(B::SovietKv1));
        assert_eq!(
            speech_bank_for_squad(Faction::Soviet, lt, "", "KV-1 Heavy Tank"),
            Some(B::SovietKv1)
        );
        let (sel, ord) = B::SovietKv1.clip_prefixes();
        assert!(!sel.contains("t34") && !ord.contains("t34"));
        // The stock T-34/76 keeps the faction's T-34 crew.
        assert_eq!(
            speech_bank_for_squad(Faction::Soviet, lt, "t_34_76_squad_mp", ""),
            None
        );
        assert_eq!(
            speech_bank_for_squad(Faction::Soviet, lt, "", "T-34/76 Medium Tank"),
            None
        );
        let cases: &[(Faction, &str, &str, B)] = &[
            (
                Faction::Soviet,
                "kv-8_mp",
                "KV-8 Flamethrower Tank",
                B::SovietHeavyCrew,
            ),
            (
                Faction::Soviet,
                "kv-2_mp",
                "KV-2 Heavy Assault Tank",
                B::SovietHeavyCrew,
            ),
            (Faction::Soviet, "is-2_mp", "IS-2 Heavy Tank", B::SovietIs2),
            (
                Faction::Soviet,
                "isu-152_mp",
                "ISU-152 Heavy Assault Gun",
                B::SovietIsu152,
            ),
            (
                Faction::Soviet,
                "su-76m_mp",
                "SU-76M Light Assault Gun",
                B::SovietSu76,
            ),
            (
                Faction::Soviet,
                "su-85_mp",
                "SU-85 Tank Destroyer",
                B::SovietSu85,
            ),
            (
                Faction::Soviet,
                "katyusha_bm-13n_squad_mp",
                "BM-13 \"Katyusha\"",
                B::SovietKatyusha,
            ),
            (
                Faction::Soviet,
                "zis_6_supply_truck_mp",
                "ZIS-6 Supply Truck",
                B::SovietTruck,
            ),
            (
                Faction::Wehrmacht,
                "tiger_ace_squad_mp",
                "Tiger Ace",
                B::WehTiger,
            ),
            (
                Faction::Wehrmacht,
                "elefant_tank_destroyer_squad_mp",
                "Elefant",
                B::WehElefant,
            ),
            (
                Faction::Wehrmacht,
                "panther_squad_mp",
                "Panther",
                B::WehPanther,
            ),
            (
                Faction::Wehrmacht,
                "brummbar_squad_mp",
                "Brummbar",
                B::WehBrummbar,
            ),
            (
                Faction::Wehrmacht,
                "ostwind_squad_mp",
                "Ostwind",
                B::WehOstwind,
            ),
            (
                Faction::Wehrmacht,
                "stug_iii_e_commander_squad_mp",
                "StuG III E",
                B::WehStug,
            ),
            (
                Faction::Wehrmacht,
                "mechanized_250_halftrack_mp",
                "SdKfz 250",
                B::WehSdkfz250,
            ),
            (
                Faction::Okw,
                "king_tiger_squad_mp",
                "King Tiger",
                B::OkwKingTiger,
            ),
            (
                Faction::Okw,
                "jagdtiger_td_squad_mp",
                "Jagdtiger",
                B::OkwJagdtiger,
            ),
            (
                Faction::Okw,
                "sturmtiger_squad_mp",
                "Sturmtiger",
                B::OkwSturmtiger,
            ),
            (
                Faction::Okw,
                "west_german_tiger_squad_mp",
                "Tiger Tank",
                B::OkwHeavyCrew,
            ),
            (
                Faction::Okw,
                "panther_commander_squad_mp",
                "Command Panther",
                B::OkwPanther,
            ),
            (
                Faction::Okw,
                "jagdpanzer_tank_destroyer_squad_mp",
                "Jagdpanzer IV",
                B::OkwJagdpanzer,
            ),
            (
                Faction::Okw,
                "panzer_ii_luchs_squad_mp",
                "Luchs",
                B::OkwLuchs,
            ),
            (
                Faction::Okw,
                "sws_halftrack_squad_mp",
                "sWS Half-track",
                B::OkwLightVehicle,
            ),
            (
                Faction::UsForces,
                "m26_pershing_mp",
                "M26 Pershing",
                B::UsfTankCrew,
            ),
            (
                Faction::UsForces,
                "m10_tank_destroyer_squad_mp",
                "M10 Wolverine",
                B::UsfM10,
            ),
            (
                Faction::UsForces,
                "t34_calliope_squad_mp",
                "Sherman Calliope",
                B::UsfSherman,
            ),
            (
                Faction::UsForces,
                "m4a3e8_sherman_easy_8_squad_mp",
                "Easy Eight",
                B::UsfSherman,
            ),
            (
                Faction::UsForces,
                "m5a1_stuart_squad_mp",
                "M5A1 Stuart",
                B::UsfStuart,
            ),
            (
                Faction::UsForces,
                "m8_greyhound_squad_mp",
                "M8 Greyhound",
                B::UsfGreyhound,
            ),
            (
                Faction::UsForces,
                "m21_mortar_halftrack_squad_mp",
                "M21 Mortar",
                B::UsfLightVehicle,
            ),
            (
                Faction::British,
                "churchill_crocodile_mp",
                "Churchill Crocodile",
                B::UkChurchill,
            ),
            (
                Faction::British,
                "churchill_avre_squad_mp",
                "Churchill AVRE",
                B::UkChurchill,
            ),
            (
                Faction::British,
                "aec_armoured_car_squad_mp",
                "AEC Armoured Car",
                B::UkAec,
            ),
            (
                Faction::British,
                "universal_carrier_squad_mp",
                "Universal Carrier",
                B::UkCarrier,
            ),
        ];
        for &(faction, stem, name, want) in cases {
            let role = poz2_sim::doctrine::role_for_sbps(&format!(
                "attrib/sbps/races/{}/vehicles/x/{stem}.rgd",
                faction.code()
            ));
            let role = if role.is_vehicle() { role } else { lt };
            assert_eq!(
                speech_bank_for_squad(faction, role, stem, ""),
                Some(want),
                "{stem}"
            );
            assert_eq!(
                speech_bank_for_squad(faction, role, "", name),
                Some(want),
                "{name}"
            );
        }
        // Soldiers never pick up a vehicle crew, whatever their name says.
        assert_eq!(
            speech_bank_for_squad(Faction::Soviet, SquadRole::LineInfantry, "", "KV-1 crew"),
            None
        );
        // Every bank is listed once, in the order its pools are stored.
        for (i, b) in VehicleVoiceBank::ALL.iter().enumerate() {
            assert_eq!(b.index(), i);
        }
    }

    /// The KV-1 crew's barks decode as real, playable clips from the live archives,
    /// from `tank_heavy/sb_htk_*_kv1ge0`, never from the T-34/76 crew; every other
    /// crew bank finds its own clips too.
    #[test]
    fn kv1_crew_bank_loads_real_htk_clips_from_live_archives() {
        let Some(vfs) = retail_vfs() else {
            eprintln!("skipping: CoH2 install not found");
            return;
        };
        let all_smf: Vec<String> = vfs
            .iter()
            .filter(|e| e.vfs_path.ends_with(".smf"))
            .map(|e| e.vfs_path.clone())
            .collect();
        let pools = RawVehicleVoicePools::load(&vfs, &all_smf);
        let playable = |clip: &Vec<u8>| {
            clip.len() > 2_000 && (clip.starts_with(b"RIFF") || clip.starts_with(b"OggS"))
        };
        let kv1 = VehicleVoiceBank::SovietKv1.index();
        for (clips, paths) in [
            (&pools.sel[kv1], &pools.sel_paths[kv1]),
            (&pools.ord[kv1], &pools.ord_paths[kv1]),
        ] {
            assert_eq!(clips.len(), VEHICLE_VOICE_CLIPS, "{paths:?}");
            assert!(clips.iter().all(playable), "{paths:?}");
            for p in paths {
                assert!(p.ends_with(".smf") && p.contains("/tank_heavy/"), "{p}");
                assert!(p.contains("sb_htk_") && p.contains("kv1"), "{p}");
                assert!(!p.contains("t34"), "{p}");
            }
        }
        // The selected unit's pool resolves the same way the event handler will.
        let bank = speech_bank_for_squad(
            Faction::Soviet,
            SquadRole::LightTank,
            "kv-1_commander_mp",
            "KV-1 Heavy Tank",
        )
        .expect("kv-1 bank");
        assert_eq!(bank.index(), kv1);
        for b in VehicleVoiceBank::ALL {
            let i = b.index();
            let (sel, ord) = b.clip_prefixes();
            assert!(!pools.sel[i].is_empty(), "{b:?}: no {sel} clips");
            assert!(!pools.ord[i].is_empty(), "{b:?}: no {ord} clips");
            assert!(
                pools.sel[i].iter().chain(&pools.ord[i]).all(playable),
                "{b:?}"
            );
            for p in pools.sel_paths[i].iter().chain(&pools.ord_paths[i]) {
                let file = RawVehicleVoicePools::file_name(p);
                assert!(file.starts_with(sel) || file.starts_with(ord), "{b:?}: {p}");
            }
        }
        assert!(pools.clip_count() <= VehicleVoiceBank::ALL.len() * 2 * VEHICLE_VOICE_CLIPS);
    }
    /// M27: retail incoming-artillery clips resolve and decode from the live `Sound.sga`.
    #[test]
    fn incoming_artillery_whistle_clips_load_from_live_sound_sga() {
        let Some(vfs) = poz2_vfs::discover_coh2_install(None)
            .ok()
            .and_then(|dir| Vfs::mount(&dir, "english").ok())
        else {
            eprintln!("skipping: CoH2 install not found");
            return;
        };
        let clips: Vec<String> = vfs
            .iter()
            .map(|e| e.vfs_path.clone())
            .filter(|p| is_artillery_incoming_clip(p))
            .collect();
        for want in [
            "data/sound/wav/weapons/artillery/shells_incoming/artillery_incoming_mn.smf",
            "data/sound/wav/weapons/artillery/shells_incoming/artillery_incoming_st.smf",
        ] {
            assert!(clips.iter().any(|c| c == want), "{want} in {clips:?}");
            let raw = vfs.read(want).expect(want);
            let wav = decode_smf(&raw).unwrap_or_else(|| panic!("{want}: decode"));
            assert!(wav.len() > 44 && &wav[0..4] == b"RIFF", "{want}: RIFF");
        }
        // The mortar whine the light rounds use is there too.
        let mortar =
            "data/sound/wav/weapons/artillery/mortar_incoming/mortar_shell_incoming_lp.smf";
        assert!(decode_smf(&vfs.read(mortar).expect(mortar)).is_some());
    }

    #[test]
    fn incoming_whistle_starts_1_1_s_before_impact_for_shells_only() {
        use poz2_sim::{ActiveGrenade, GrenadePayload};
        let mut g = ActiveGrenade {
            id: 7,
            owner_team: 1,
            start_x: 0.0,
            start_z: 0.0,
            target_x: 60.0,
            target_z: 0.0,
            fuse_remaining: 2.0,
            fuse_total: 2.1,
            payload: GrenadePayload::Blast,
            source_player: 1,
            source_name: "mortar".into(),
            source_role: SquadRole::Mortar,
            source_mortar: true,
            source_squad: Some(3),
        };
        assert_eq!(incoming_whistle_kind(&g), Some(IncomingWhistle::Mortar));
        let sim = crate::m21_render_clarity_tests::sim_with(crate::m20_replay_tests::flat_world(7), crate::FogPov::ObserverAll);
        let cue = ordnance::incoming_cue(&sim, &g).expect("a mortar bomb whines in");
        assert!((cue.at - (2.1 - INCOMING_WHISTLE_LEAD_SECS)).abs() < 1.0e-4, "{cue:?}");
        assert!((cue.lands - 2.1).abs() < 1.0e-4);
        g.fuse_remaining = 1.05;
        // A thrown frag grenade never whistles.
        let frag = ActiveGrenade {
            source_mortar: false,
            source_role: SquadRole::LineInfantry,
            payload: GrenadePayload::Blast,
            ..g.clone()
        };
        assert_eq!(incoming_whistle_kind(&frag), None);
    }

    // ---- M31 -----------------------------------------------------------------------

    fn m31_world() -> poz2_sim::SimWorld {
        let mut w = poz2_sim::SimWorld::from_map(crate::fog::tests::flat_map(), 7);
        for p in &mut w.players {
            p.resources.manpower = 9000.0;
            p.resources.munitions = 2000.0;
            p.resources.fuel = 2000.0;
            p.popcap_max = 500;
        }
        w
    }

    fn put(w: &mut poz2_sim::SimWorld, id: u32, x: f32, z: f32) {
        let sq = w.squads.get_mut(&id).unwrap();
        sq.x = x;
        sq.z = z;
        sq.target_pos = None;
        sq.waypoints.clear();
    }

    /// The pre-M31 lookup: the first same-team squad in id order within 2 m.
    fn legacy_shooter(w: &poz2_sim::SimWorld, shot: &ShotEvent) -> Option<u32> {
        w.squads
            .values()
            .find(|s| {
                s.team == shot.team
                    && (s.x - shot.from.0).powi(2) + (s.z - shot.from.1).powi(2) < 4.0
            })
            .map(|s| s.id)
    }

    /// Step the sim until `pred` matches a shot and return every matching shot.
    fn shots_until(
        w: &mut poz2_sim::SimWorld,
        ticks: u32,
        pred: impl Fn(&ShotEvent) -> bool,
    ) -> Vec<(ShotEvent, Option<u32>, Option<u32>)> {
        let mut out = Vec::new();
        for _ in 0..ticks {
            w.step();
            for shot in w.last_shots.clone() {
                if pred(&shot) {
                    let now = shot_shooter(w, &shot).map(|s| s.id);
                    out.push((shot, now, legacy_shooter(w, &shot)));
                }
            }
        }
        out
    }

    /// ROOT CAUSE of "my maxim gun doesnt sound like it is shooting": a Maxim standing
    /// within 2 m of an older friendly squad (built first, so a lower id) had every shot
    /// credited to that squad, which played a rifle crack instead of the Maxim burst.
    /// The nearest-shooter match credits the Maxim, in the open and garrisoned, and its
    /// shots route to the Maxim's own retail fire bank.
    #[test]
    fn maxim_shots_are_credited_to_the_maxim_even_beside_older_squads_and_garrisoned() {
        let mut w = m31_world();
        let cons = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
        let maxim = w.spawn_squad(0, SquadRole::MachineGun).unwrap();
        let foe = w.spawn_squad(1, SquadRole::LineInfantry).unwrap();
        assert!(cons < maxim, "the conscripts were built first");
        put(&mut w, maxim, 0.0, 0.0);
        put(&mut w, cons, 1.3, 0.4);
        put(&mut w, foe, 0.0, 26.0);
        w.squads.get_mut(&cons).unwrap().hold_fire = true;
        let name = w.squads[&maxim].display_name.clone();
        assert!(name.contains("Maxim"), "{name}");
        let mx = w.squads[&maxim].clone();
        let shots = shots_until(&mut w, 60, |s| {
            s.team == 0 && !s.is_cannon && (s.from.0 - mx.x).hypot(s.from.1 - mx.z) < 0.8
        });
        assert!(!shots.is_empty(), "the Maxim fired");
        for (shot, now, _) in &shots {
            assert_eq!(*now, Some(maxim), "shot from {:?}", shot.from);
        }
        assert!(
            shots.iter().any(|(_, _, old)| *old == Some(cons)),
            "the old 2 m first-match lookup gave the Maxim's shots to the conscripts"
        );
        // The shot routes to the Maxim's sustained fire bank.
        let sq = &w.squads[&maxim];
        let arm = arm_choice(Faction::Soviet, Some(sq.role), &sq.display_name, false);
        assert_eq!(arm.pool, WeaponPool::TeamHmg);
        assert_eq!(arm.clock, ArmClock::Hmg);
        assert_eq!(
            team_hmg_kind(Faction::Soviet, &sq.display_name),
            HmgKind::Maxim
        );

        // Garrisoned: the squad sits at the house centre and its shots may leave
        // through a window on the walls, metres from the squad.
        let mut w = m31_world();
        let cons = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
        let maxim = w.spawn_squad(0, SquadRole::MachineGun).unwrap();
        let foe = w.spawn_squad(1, SquadRole::LineInfantry).unwrap();
        w.world_buildings.push(poz2_sim::WorldBuilding {
            id: 9,
            entity_id: 90,
            x: 4.0,
            z: 2.0,
            radius: 6.0,
            hp: 800.0,
            max_hp: 800.0,
            occupants: Vec::new(),
            destroyed: false,
            num_slots: 6,
            num_squad_slots: 1,
            percent_unload_on_death: 0.0,
            ..Default::default()
        });
        put(&mut w, maxim, 4.0, 3.0);
        w.apply_commands(
            0,
            &[poz2_sim::SimCommand::Garrison {
                squad_id: maxim,
                building_id: 9,
            }],
        );
        for _ in 0..40 {
            if w.squads[&maxim].garrisoned_in.is_some() {
                break;
            }
            w.step();
        }
        assert_eq!(
            w.squads[&maxim].garrisoned_in,
            Some(9),
            "the Maxim garrisoned"
        );
        // Conscripts hug the wall outside, by the window side facing the enemy.
        put(&mut w, cons, 4.0, 8.5);
        w.squads.get_mut(&cons).unwrap().hold_fire = true;
        put(&mut w, foe, 4.0, 34.0);
        let shots = shots_until(&mut w, 80, |s| {
            s.team == 0 && !s.is_cannon && (s.from.0 - 4.0).hypot(s.from.1 - 2.0) < 7.5
        });
        assert!(!shots.is_empty(), "the garrisoned Maxim fired");
        for (shot, now, _) in &shots {
            assert_eq!(*now, Some(maxim), "garrisoned shot from {:?}", shot.from);
        }
        // A shot that left through a wall window is still the Maxim's.
        let window = ShotEvent {
            from: (4.0, 7.6),
            ..shots[0].0
        };
        assert_eq!(shot_shooter(&w, &window).map(|s| s.id), Some(maxim));
        assert_ne!(
            legacy_shooter(&w, &window),
            Some(maxim),
            "the old lookup lost it"
        );
    }

    /// The ZiS-3's report was lost the same way: credited to nearby infantry, a ZiS-3
    /// shell played the generic tank cannon. It is now its own gun, and its report
    /// plays both retail layers (76 mm body plus the PaK 40 crack, per
    /// `m1942_76mm_fire.bsc`).
    #[test]
    fn zis3_shots_are_credited_to_the_gun_and_play_both_retail_layers() {
        let mut w = m31_world();
        let cons = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
        let zis = w.spawn_squad(0, SquadRole::AtGun).unwrap();
        let tank = w.spawn_squad(1, SquadRole::LightTank).unwrap();
        put(&mut w, zis, 0.0, 0.0);
        put(&mut w, cons, 1.2, -0.6);
        put(&mut w, tank, 0.0, 35.0);
        w.squads.get_mut(&cons).unwrap().hold_fire = true;
        w.squads.get_mut(&tank).unwrap().hold_fire = true;
        let shots = shots_until(&mut w, 240, |s| s.team == 0 && s.is_cannon);
        assert!(!shots.is_empty(), "the ZiS-3 fired");
        for (shot, now, _) in &shots {
            assert_eq!(*now, Some(zis), "cannon shot from {:?}", shot.from);
        }
        let name = w.squads[&zis].display_name.clone();
        assert_eq!(
            at_gun_kind(Faction::Soviet, &name),
            AtGunKind::Zis3,
            "{name}"
        );
        let (body, crack) = AtGunKind::Zis3.clip_prefixes();
        assert!(body.contains("sfx_m1942_76mm_fire_f1_"));
        assert!(crack.is_some_and(|c| c.contains("sfx_pak40_75mm_fire_f1_")));

        // Every shot plays: body and crack, gated only per gun.
        let mut bank = empty_bank();
        bank.m21.at_body[AtGunKind::Zis3.bucket()] = vec![Handle::default(); 2];
        bank.m21.at_crack[AtGunKind::Zis3.bucket()] = vec![Handle::default(); 2];
        let mut director = AudioDirector::default();
        let spawned = run_commands(|c| {
            assert!(play_at_gun_report(
                c,
                &mut director,
                &bank,
                Faction::Soviet,
                AtGunKind::Zis3,
                zis,
                Spot { gain: 1.0, pan: 0.0.into() },
                0.0,
            ));
        });
        assert_eq!(spawned.len(), 2, "body plus crack");
        assert!(spawned.iter().all(|&v| v > 0.8), "{spawned:?}");
        // Another ZiS-3 in the same instant still speaks; the same gun waits 0.6 s.
        let again = run_commands(|c| {
            assert!(!play_at_gun_report(
                c,
                &mut director,
                &bank,
                Faction::Soviet,
                AtGunKind::Zis3,
                zis,
                Spot { gain: 1.0, pan: 0.0.into() },
                0.0,
            ));
            assert!(play_at_gun_report(
                c,
                &mut director,
                &bank,
                Faction::Soviet,
                AtGunKind::Zis3,
                zis + 1,
                Spot { gain: 1.0, pan: 0.0.into() },
                0.0,
            ));
        });
        assert_eq!(again.len(), 2);
    }

    // -----------------------------------------------------------------------------
    // BUG-172: "zis gun shell and sound still wrong"
    // -----------------------------------------------------------------------------

    /// Every AT gun's retail art `.rgo`, the fire `.bsc` it attaches, and its distance
    /// layer, as read from the live 4.0.24336.0 archives. The 6-pounder's blueprint uses
    /// the M1 57 mm art.
    const RETAIL_AT_GUN_SOURCES: [(AtGunKind, &str, &str, Option<&str>); 8] = [
        (
            AtGunKind::Zis3,
            "data/art/armies/soviet/weapons/artillery_76mm_zis3/artillery_76mm_zis3.rgo",
            "weapons/cannon/soviet/m1942_76mm_fire",
            Some("weapons/cannon/soviet/_distance_cannon_medium"),
        ),
        (
            AtGunKind::Soviet45mm,
            "data/art/armies/soviet/weapons/antitank_45mm_m1942/antitank_45mm_m1942.rgo",
            "weapons/cannon/soviet/m1942_45mm_fire",
            Some("weapons/cannon/soviet/_distant_cannon_small"),
        ),
        (
            AtGunKind::Pak40,
            "data/art/armies/german/weapons/antitank_75mm_pak40/antitank_75mm_pak40.rgo",
            "weapons/cannon/german/pak40_75mm_fire",
            Some("weapons/cannon/german/_distance_cannon_medium"),
        ),
        (
            AtGunKind::Pak43,
            "data/art/armies/german/weapons/antitank_88mm_pak43/antitank_88mm_pak43.rgo",
            "weapons/cannon/german/pak43_88mm_fire",
            Some("weapons/cannon/german/_distance_cannon_large"),
        ),
        (
            AtGunKind::Usf57mm,
            "data/art/armies/aef/weapons/m1_57mm_antitank_gun/m1_57mm_antitank_gun.rgo",
            "weapons/cannon/aef/aef_m1_57mm_at_gun_fire",
            Some("weapons/cannon/distant_cannons/_distant_cannon_small"),
        ),
        (
            AtGunKind::SixPounder,
            "data/art/armies/aef/weapons/m1_57mm_antitank_gun/m1_57mm_antitank_gun.rgo",
            "weapons/cannon/aef/aef_m1_57mm_at_gun_fire",
            Some("weapons/cannon/distant_cannons/_distant_cannon_small"),
        ),
        (
            AtGunKind::SeventeenPounder,
            "data/art/armies/british/weapons/17_pounder/17_pounder.rgo",
            "weapons/cannon/british/uk_17lb_at_gun_fire",
            Some("weapons/cannon/distant_cannons/_distance_cannon_artillery"),
        ),
        (
            AtGunKind::Raketenwerfer,
            "data/art/armies/west_german/weapons/raketenwerfer/raketenwerfer.rgo",
            "weapons/cannon/west_german/wg_raketenwerfer43_8_pt_8cm",
            None,
        ),
    ];

    /// Printable runs of a Relic binary (`.rgo`, `.bsc`), lower-cased, `/` separated.
    pub(super) fn retail_strings(raw: &[u8]) -> Vec<String> {
        let mut out = Vec::new();
        let mut cur = Vec::new();
        for &b in raw.iter().chain(std::iter::once(&0u8)) {
            if (0x20..0x7f).contains(&b) {
                cur.push(b.to_ascii_lowercase());
            } else {
                if cur.len() >= 4 {
                    out.push(String::from_utf8_lossy(&cur).replace('\\', "/"));
                }
                cur.clear();
            }
        }
        out
    }

    /// The clips a retail `.bsc` plays, as full `Sound.sga` paths.
    fn bsc_clips(raw: &[u8]) -> std::collections::BTreeSet<String> {
        retail_strings(raw)
            .into_iter()
            .filter_map(|s| {
                s.find("weapons/")
                    .map(|i| format!("data/sound/wav/{}.smf", &s[i..]))
            })
            .collect()
    }

    fn retail_bsc(vfs: &Vfs, rel: &str) -> Vec<u8> {
        vfs.read(&format!("data/sound/{rel}.bsc"))
            .unwrap_or_else(|e| panic!("{rel}.bsc: {e:?}"))
    }

    fn zis3_barrage_shell(id: u32, squad: u32) -> poz2_sim::ActiveGrenade {
        poz2_sim::ActiveGrenade {
            id,
            owner_team: 0,
            start_x: 0.0,
            start_z: -60.0,
            target_x: 0.0,
            target_z: -20.0,
            fuse_total: 6.5,
            fuse_remaining: 6.5,
            payload: GrenadePayload::Shell {
                radius_dm: 60,
                damage: 80,
            },
            source_player: 0,
            source_name: "Light Artillery Barrage".to_string(),
            source_role: SquadRole::AtGun,
            // What the sim sets for every AT-gun barrage shell.
            source_mortar: true,
            source_squad: Some(squad),
        }
    }

    /// Root cause, audio side: the sim tags a ZiS-3 HE barrage shell `source_mortar`, so
    /// the field-gun path skipped it. It launched with the 120 mm mortar thump
    /// (`m1938_120mm_mortar`) and flew in on the looping mortar whine, never the gun.
    /// It is now the gun's own 76 mm report as it leaves the barrel, with retail's
    /// artillery shriek over the target and no mortar whine.
    #[test]
    fn bug172_zis3_he_barrage_shell_is_the_guns_report_not_a_mortar() {
        let mut w = m31_world();
        let zis = w.spawn_squad(0, SquadRole::AtGun).unwrap();
        w.squads.get_mut(&zis).unwrap().display_name = "ZiS-3 76mm Divisional Gun".into();
        // A `Barrage` order: every shell exists from the start and flies the end of
        // its fuse.
        let g = zis3_barrage_shell(901, zis);
        w.grenades.push(g.clone());
        assert!(is_at_gun_barrage_shell(&g));
        assert_eq!(incoming_whistle_kind(&g), None, "no mortar whine");
        let (launch_at, flight) = field_gun_launch_timing(&w, &g).expect("a gun report");
        assert!((1.0..=4.0).contains(&flight), "{flight}");
        assert!((launch_at + flight - 6.5).abs() < 1e-4, "it lands when its fuse runs out: {launch_at} + {flight}");
        assert_eq!(
            at_gun_kind(Faction::Soviet, barrage_gun_name(&w, &g)),
            AtGunKind::Zis3
        );
        // Without its squad the shell still routes by its army's gun.
        let mut orphan = g.clone();
        orphan.source_squad = Some(9_999);
        assert_eq!(
            at_gun_kind(Faction::Soviet, barrage_gun_name(&w, &orphan)),
            AtGunKind::Zis3
        );

        // Mortar rounds, rockets, thrown grenades and off-map shells are not AT-gun
        // barrage shells, and a mortar still whines.
        let mut mortar = g.clone();
        mortar.source_role = SquadRole::Mortar;
        mortar.payload = GrenadePayload::Blast;
        assert!(!is_at_gun_barrage_shell(&mortar));
        assert_eq!(incoming_whistle_kind(&mortar), Some(IncomingWhistle::Mortar));
        let mut thrown = g.clone();
        thrown.payload = GrenadePayload::Blast;
        assert!(!is_at_gun_barrage_shell(&thrown));
        let mut offmap = g.clone();
        offmap.source_squad = None;
        assert!(!is_at_gun_barrage_shell(&offmap));

        // The report plays the 76 mm layers, and the incoming sound is retail's
        // artillery shriek, ahead of the mortar loop.
        let mut bank = empty_bank();
        let b = AtGunKind::Zis3.bucket();
        bank.m21.at_body[b] = vec![Handle::default(); 2];
        bank.m21.at_crack[b] = vec![Handle::default(); 2];
        bank.m21.at_distant[b] = vec![Handle::default(); 2];
        bank.mortar_incoming = vec![Handle::default()];
        let incoming = Handle::<AudioSource>::default();
        bank.m21.field_gun_incoming = vec![incoming.clone()];
        assert_eq!(field_gun_incoming_pool(&bank), &[incoming][..]);
        let mut director = AudioDirector::default();
        let report = run_commands(|c| {
            assert!(play_at_gun_report(
                c,
                &mut director,
                &bank,
                Faction::Soviet,
                kind_for(&w, &g),
                zis ^ 0x5A00_0000,
                Spot { gain: 1.0, pan: 0.0.into() },
                10.0,
            ));
        });
        assert_eq!(report.len(), 2, "body and crack, no distant boom on screen");
        assert!(report.iter().all(|&v| v > 0.8), "{report:?}");
    }

    fn kind_for(w: &poz2_sim::SimWorld, g: &poz2_sim::ActiveGrenade) -> AtGunKind {
        at_gun_kind(Faction::Soviet, barrage_gun_name(w, g))
    }

    /// End to end on the sim: a ZiS-3 given a `Barrage` order fires shells the audio
    /// treats as the gun's reports, one per shell, never mortar rounds.
    #[test]
    fn bug172_a_zis3_barrage_order_fires_76mm_reports_not_mortar_rounds() {
        let mut w = m31_world();
        let zis = w.spawn_squad(0, SquadRole::AtGun).unwrap();
        put(&mut w, zis, 0.0, -60.0);
        w.squads.get_mut(&zis).unwrap().retail_squad = "m1942_zis-3_76mm_at_gun_squad_mp".into();
        w.apply_commands(
            0,
            &[poz2_sim::SimCommand::Barrage {
                squad_id: zis,
                x: 0.0,
                z: -20.0,
            }],
        );
        let mut seen: std::collections::BTreeMap<u32, (f32, f32)> = Default::default();
        for _ in 0..(30 * poz2_sim::SIM_TICK_HZ) {
            w.step();
            for g in &w.grenades {
                if g.source_squad != Some(zis) || seen.contains_key(&g.id) {
                    continue;
                }
                assert!(is_at_gun_barrage_shell(g), "{g:?}");
                assert_eq!(incoming_whistle_kind(g), None, "no mortar whine: {g:?}");
                let timing = field_gun_launch_timing(&w, g).expect("the gun's report");
                assert!(timing.0 >= 0.0 && timing.0 <= g.fuse_total && timing.1 > 0.0);
                assert_eq!(kind_for(&w, g), AtGunKind::Zis3);
                seen.insert(g.id, timing);
            }
        }
        assert!(!seen.is_empty(), "the ZiS-3 fired its barrage");
    }

    /// The report carries: on screen the body and crack play and the distant boom is
    /// silent (nothing stacks, so nothing clips); past the report's 95 m reach the
    /// retail distant boom still sounds, fading out by the 190 m Far edge.
    #[test]
    fn bug172_at_gun_distant_boom_carries_across_the_battlefield_without_stacking() {
        assert_eq!(at_gun_distant_gain(0.0), 0.0);
        assert_eq!(at_gun_distant_gain(AT_GUN_DISTANT_FADE_M.0), 0.0);
        assert_eq!(at_gun_distant_gain(f32::NAN), 0.0);
        assert_eq!(at_gun_distant_gain(190.0), 0.0);
        assert!(at_gun_distant_gain(100.0) > 0.2, "{}", at_gun_distant_gain(100.0));
        assert!(at_gun_distant_gain(150.0) > 0.05);
        let ear = CameraEar::at(Vec3::ZERO);
        assert_eq!(ear.gain(SoundRange::Medium, 100.0, 0.0), 0.0, "report out of reach");
        // Smooth: no step bigger than 2 % per 0.25 m.
        let mut last = 0.0;
        let mut d = 0.0;
        while d <= 200.0 {
            let g = at_gun_distant_gain(d);
            assert!((g - last).abs() < 0.02, "step at {d} m");
            assert!(g <= MIX_AT_GUN_DISTANT_GAIN);
            last = g;
            d += 0.25;
        }

        let mut bank = empty_bank();
        for kind in AtGunKind::ALL {
            let b = kind.bucket();
            bank.m21.at_body[b] = vec![Handle::default(); 2];
            bank.m21.at_crack[b] = vec![Handle::default(); 2];
            if !kind.retail_clips().distant.is_empty() {
                bank.m21.at_distant[b] = vec![Handle::default(); 2];
            }
        }
        let mut director = AudioDirector::default();
        let mut gate = 0u32;
        let mut play = |kind: AtGunKind, dist: f32| {
            gate += 1;
            let at = ear.locate(SoundRange::Medium, dist, 0.0);
            let mut sounded = false;
            let vols = run_commands(|c| {
                sounded = play_at_gun_report(
                    c,
                    &mut director,
                    &bank,
                    Faction::Soviet,
                    kind,
                    gate,
                    at,
                    dist,
                );
            });
            (sounded, vols)
        };
        // Point blank: body and crack only, the same mix as before.
        let (on, close) = play(AtGunKind::Zis3, 0.0);
        assert!(on);
        assert_eq!(close, vec![AT_GUN_GAIN, AT_GUN_GAIN * AT_GUN_CRACK_GAIN]);
        // 60 m: all three layers.
        let (_, mid) = play(AtGunKind::Zis3, 60.0);
        assert_eq!(mid.len(), 3, "{mid:?}");
        // 120 m: only the distant boom, still clearly audible.
        for kind in AtGunKind::ALL {
            let (sounded, far) = play(kind, 120.0);
            // The Raketenwerfer's and Bofors's art attach no retail distance layer.
            if kind.retail_clips().distant.is_empty() {
                assert!(!sounded && far.is_empty(), "{kind:?}: no retail distance layer");
            } else {
                assert!(sounded, "{kind:?}");
                assert_eq!(far.len(), 1, "{kind:?}: {far:?}");
                assert!(far[0] > 0.12, "{kind:?} at 120 m: {far:?}");
            }
        }
        let (sounded, gone) = play(AtGunKind::Zis3, 195.0);
        assert!(!sounded && gone.is_empty());
    }

    /// The PaK 43 matched "pak" and played the PaK 40's 37 mm crack; the 17-pounder
    /// and the PaK 43 emplacements fell to the army's tank cannon, or to the sapper
    /// standing next to them. Each now fires its own retail report.
    #[test]
    fn bug172_pak43_and_17_pounder_fire_their_own_retail_reports() {
        for (faction, name, want) in [
            (Faction::Wehrmacht, "PaK 43 88mm AT Gun", AtGunKind::Pak43),
            (Faction::Wehrmacht, "pak43_88mm_at_gun_squad_mp", AtGunKind::Pak43),
            (Faction::Wehrmacht, "PaK 40 75mm AT Gun", AtGunKind::Pak40),
            (Faction::British, "17-Pounder Emplacement", AtGunKind::SeventeenPounder),
            (Faction::British, "6-Pounder Anti-Tank Gun", AtGunKind::SixPounder),
            (Faction::Okw, "Raketenwerfer 43 88mm", AtGunKind::Raketenwerfer),
            (Faction::Soviet, "zis_3_76mm_at_gun_squad_mp", AtGunKind::Zis3),
            (Faction::Soviet, "m1942_zis-3_76mm_at_gun_squad_mp", AtGunKind::Zis3),
            (Faction::Soviet, "ZiS-3 76mm Divisional Field Gun", AtGunKind::Zis3),
        ] {
            assert_eq!(at_gun_kind(faction, name), want, "{name}");
        }
        let (body, crack) = AtGunKind::Pak43.clip_prefixes();
        assert!(body.contains("sfx_pak40_75mm_fire_f1_"));
        assert!(crack.is_some_and(|c| c.contains("sfx_howitzer_105mm_fire_f1_")));
        assert_ne!(AtGunKind::Pak43.bucket(), AtGunKind::Pak40.bucket());
        assert_ne!(AtGunKind::SeventeenPounder.bucket(), AtGunKind::SixPounder.bucket());
        // Every bucket is in range and each layer sits under its prefix.
        for kind in AtGunKind::ALL {
            assert!(kind.bucket() < AT_BUCKETS);
            let clips = kind.retail_clips();
            let (body, crack) = kind.clip_prefixes();
            assert!(clips.body.iter().all(|p| p.starts_with(body)), "{kind:?}");
            assert!(
                clips.crack.iter().all(|p| crack.is_some_and(|c| p.starts_with(c))),
                "{kind:?}"
            );
            assert!(!clips.body.is_empty() && !clips.crack.is_empty());
        }

        // A built 17-pounder fires at a tank; a sapper stands beside it.
        let mut w = m31_world();
        let sapper = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
        let tank = w.spawn_squad(1, SquadRole::LightTank).unwrap();
        put(&mut w, sapper, 1.0, 0.5);
        // Emplacements engage only what their team sees: well inside the sapper's sight.
        put(&mut w, tank, 0.0, 20.0);
        w.squads.get_mut(&sapper).unwrap().hold_fire = true;
        w.squads.get_mut(&tank).unwrap().hold_fire = true;
        for (i, kind) in [FieldDefenseKind::SeventeenPounder, FieldDefenseKind::Pak43]
            .into_iter()
            .enumerate()
        {
            w.field_defenses.push(poz2_sim::FieldDefense {
                id: 7_000 + i as u32,
                owner: 0,
                team: 0,
                faction: Faction::British,
                kind,
                x: i as f32 * 30.0,
                z: 0.0,
                yaw: 0.0,
                hp: 1_000.0,
                max_hp: 1_000.0,
                build_progress: 1.0,
                build_time_secs: 1.0,
                fire_cd: 0.0,
                destroyed: false,
                bunker_upgrade: Default::default(),
                point_index: None,
                squares_built: 0,
                squares_target: 0,
                square_mines: Vec::new(),
            });
        }
        let mut routed = std::collections::BTreeSet::new();
        for _ in 0..(12 * poz2_sim::SIM_TICK_HZ) {
            w.step();
            for shot in w.last_shots.clone() {
                if shot.team != 0 || !shot.is_cannon {
                    continue;
                }
                let (d, kind) = emplacement_at_gun(&w, &shot)
                    .unwrap_or_else(|| panic!("emplacement shot from {:?}", shot.from));
                assert_eq!(
                    kind,
                    match d.kind {
                        FieldDefenseKind::Pak43 => AtGunKind::Pak43,
                        _ => AtGunKind::SeventeenPounder,
                    }
                );
                routed.insert(format!("{kind:?}"));
            }
        }
        assert!(routed.contains("SeventeenPounder"), "{routed:?}");
        // A squad's own shot is never taken for an emplacement's.
        let rifle = ShotEvent {
            from: (1.0, 0.5),
            to: (0.0, 20.0),
            team: 0,
            is_cannon: false,
            hit: false,
            penetrated: false,
            is_sniper: false,
            sniper_kill: false,
            weapon_stem: Default::default(),
            ..Default::default()
        };
        assert!(emplacement_at_gun(&w, &rifle).is_none());
        let enemy = ShotEvent {
            team: 1,
            is_cannon: true,
            from: (0.0, 0.0),
            ..rifle
        };
        assert!(emplacement_at_gun(&w, &enemy).is_none(), "the other team's gun");
    }

    /// Live archives: each AT gun's clip lists are exactly what its retail art fires
    /// (`.rgo` -> fire `.bsc` and `_distance_cannon_*` `.bsc`), every clip decodes to
    /// loud 16-bit PCM, the ZiS-3 is the 76 mm gun and never a rifle, MG or mortar
    /// clip, and its HE shell's incoming sound is `artillery_incoming_mn`.
    #[test]
    fn bug172_live_at_gun_reports_match_the_retail_bsc_and_decode() {
        let Some(vfs) = retail_vfs() else {
            eprintln!("skipping: CoH2 install not found");
            return;
        };
        for (kind, rgo, fire, distant) in RETAIL_AT_GUN_SOURCES {
            let art = retail_strings(&vfs.read(rgo).unwrap_or_else(|e| panic!("{rgo}: {e:?}")));
            assert!(art.iter().any(|s| s.contains(fire)), "{kind:?}: {rgo} fires {fire}");
            let clips = kind.retail_clips();
            let fired = bsc_clips(&retail_bsc(&vfs, fire));
            let ours: std::collections::BTreeSet<String> = clips
                .body
                .iter()
                .chain(clips.crack)
                .map(|s| s.to_string())
                .collect();
            // The 17-pounder's third playlist is a tracer whoosh, not the report.
            let report: std::collections::BTreeSet<String> = fired
                .into_iter()
                .filter(|p| !p.contains("/projectile_trails/"))
                .collect();
            assert_eq!(ours, report, "{kind:?}: {fire}.bsc playlists");
            match distant {
                Some(dist) => {
                    assert!(art.iter().any(|s| s.contains(dist)), "{kind:?}: {rgo} {dist}");
                    let want = bsc_clips(&retail_bsc(&vfs, dist));
                    let got: std::collections::BTreeSet<String> =
                        clips.distant.iter().map(|s| s.to_string()).collect();
                    assert_eq!(got, want, "{kind:?}: {dist}.bsc");
                }
                None => {
                    assert!(clips.distant.is_empty(), "{kind:?}");
                    assert!(!art.iter().any(|s| s.contains("_distan")), "{kind:?}");
                }
            }
            for (layer, paths, min_rms) in [
                ("body", clips.body, -20.0),
                ("crack", clips.crack, -22.0),
                ("distant", clips.distant, -32.0),
            ] {
                for p in paths {
                    let wav = vfs
                        .read(p)
                        .ok()
                        .and_then(|raw| decode_smf(&raw))
                        .unwrap_or_else(|| panic!("{kind:?} {layer}: {p} does not decode"));
                    let (rms, peak) =
                        pcm16_levels(&wav).unwrap_or_else(|| panic!("{p}: not 16-bit PCM"));
                    eprintln!("BUG-172 {kind:?} {layer:<7} {rms:6.1} dBFS rms {peak:5.1} peak  {p}");
                    assert!(wav.len() > 20_000, "{p}: {} bytes", wav.len());
                    assert!(rms > min_rms && peak > -6.0, "{p}: {rms} / {peak}");
                }
            }
        }

        // The ZiS-3, by name: its body is the 76 mm M1942 and nothing small-arms.
        let zis = AtGunKind::Zis3.retail_clips();
        assert!(zis.body.iter().all(|p| p.contains("/cannon/soviet/sfx_m1942_76mm_fire_f1_")));
        assert!(zis.crack.iter().all(|p| p.contains("/cannon/german/sfx_pak40_75mm_fire_f1_")));
        assert!(zis.distant.iter().all(|p| p.contains("/distanceboom/classa/")));
        for p in zis.body.iter().chain(zis.crack).chain(zis.distant) {
            for wrong in ["mosin", "rifle", "mg", "maxim", "dshk", "mortar", "ppsh", "pistol"] {
                assert!(!p.contains(wrong), "{p} looks like a {wrong} clip");
            }
        }

        // The loader fills every bucket, the distant booms and the field-gun shriek.
        let all_smf: Vec<String> = vfs
            .iter()
            .filter(|e| e.vfs_path.ends_with(".smf"))
            .map(|e| e.vfs_path.clone())
            .collect();
        let pools = RawM21Pools::load(&vfs, &all_smf);
        for kind in AtGunKind::ALL {
            let b = kind.bucket();
            assert!(pools.at_body[b].len() >= 2, "{kind:?} body");
            assert!(!pools.at_crack[b].is_empty(), "{kind:?} crack");
            assert_eq!(
                pools.at_distant[b].is_empty(),
                kind.retail_clips().distant.is_empty(),
                "{kind:?} distant"
            );
        }
        assert_eq!(pools.field_gun_incoming.len(), 1, "artillery_incoming_mn");
        let (rms, _) = pcm16_levels(&pools.field_gun_incoming[0]).expect("PCM");
        assert!(rms > -20.0, "incoming shriek {rms}");

        // Retail: the ZiS-3 HE round is `shell_medium` in its `artillery` state, which
        // plays `artillery_shell_mono` = `artillery_incoming_mn`, not the mortar loop.
        let shell = retail_strings(
            &vfs.read("data/art/armies/common/projectiles/shell_medium/shell_medium.rgo")
                .expect("shell_medium.rgo"),
        );
        assert!(shell.iter().any(|s| s.contains("sfx_a_incoming_arty")));
        assert!(shell.iter().any(|s| s.contains("weapons/artillery/artillery_shell_mono")));
        let mono = bsc_clips(&retail_bsc(&vfs, "weapons/artillery/artillery_shell_mono"));
        assert!(mono.contains(FIELD_GUN_INCOMING_CLIP), "{mono:?}");
        let sml = bsc_clips(&retail_bsc(&vfs, "weapons/artillery/shell_incoming_sml"));
        assert!(sml.iter().all(|p| p.contains("mortar_incoming")), "{sml:?}");
    }

    fn empty_bank() -> AudioBank {
        let mut pre = PreloadedAudioBank::default();
        let mut assets = Assets::<AudioSource>::default();
        AudioBank::upload(&mut pre, &mut assets)
    }

    /// Run `f` against real Bevy `Commands` and return the volume of every
    /// `AudioPlayer` it spawned.
    fn run_commands(f: impl FnOnce(&mut Commands)) -> Vec<f32> {
        let mut world = World::new();
        let mut queue = bevy::ecs::world::CommandQueue::default();
        {
            let mut commands = Commands::new(&mut queue, &world);
            f(&mut commands);
        }
        queue.apply(&mut world);
        // A positional sound (M47) reports its mix gain: its volume also carries the
        // equal-power pan compensation, which the stereo tests check on their own.
        let mut q = world.query::<(&AudioPlayer, &PlaybackSettings, Option<&SpatialEmitter>)>();
        q.iter(&world)
            .map(|(_, s, e)| e.map_or(s.volume.to_linear(), |e| e.gain))
            .collect()
    }

    /// A Maxim burst plays its sustained fire loop and the mech loop retail layers
    /// under it, loudness-matched to the MG42, then holds the gun for the gate so the
    /// 2 s loop is not stacked; a burst after the gate plays again.
    #[test]
    fn maxim_burst_plays_body_and_mech_and_respects_the_gate() {
        let mut bank = empty_bank();
        let i = HmgKind::Maxim.index();
        bank.m31.hmg_body[i] = vec![Handle::default(); 2];
        bank.m31.hmg_mech[i] = vec![Handle::default(); 2];
        bank.m31.hmg_trim[i] = hmg_loudness_trim(Some(-12.9));
        bank.mg_impact = vec![Handle::default()];
        let mut director = AudioDirector::default();
        let voice = team_hmg_voice(&bank, Faction::Soviet, HmgKind::Maxim);
        assert_eq!(voice.body.len(), 2);
        assert_eq!(voice.mech.len(), 2);
        assert!(
            voice.trim > 1.3,
            "the quieter Maxim loop is lifted: {}",
            voice.trim
        );
        let first = run_commands(|c| {
            assert!(start_hmg_burst(
                c,
                &mut director,
                voice.body,
                voice.mech,
                &bank.mg_impact,
                7,
                1.0,
                0.0.into(),
                HMG_BURST_GATE,
                HMG_BURST_GAIN * voice.trim,
                true,
            ));
        });
        assert_eq!(first.len(), 3, "body, mech and impact: {first:?}");
        let body = first.iter().copied().fold(0.0f32, f32::max);
        assert!(body > 0.85, "loud and present up close: {body}");
        assert!(
            first
                .iter()
                .any(|&v| (v - body * HMG_MECH_GAIN).abs() < 0.02)
        );
        // Inside the gate the same gun is not restacked.
        let gated = run_commands(|c| {
            assert!(!start_hmg_burst(
                c,
                &mut director,
                voice.body,
                voice.mech,
                &bank.mg_impact,
                7,
                1.0,
                0.0.into(),
                HMG_BURST_GATE,
                HMG_BURST_GAIN,
                true,
            ));
        });
        assert!(gated.is_empty());
        // The gate runs out (update_game_audio ages it by dt) and the next burst plays.
        director.hmg_burst_left.clear();
        let next = run_commands(|c| {
            assert!(start_hmg_burst(
                c,
                &mut director,
                voice.body,
                voice.mech,
                &bank.mg_impact,
                7,
                1.0,
                0.0.into(),
                HMG_BURST_GATE,
                HMG_BURST_GAIN,
                true,
            ));
        });
        assert!(next.len() >= 2);
        // An army without the gun's own clips falls back to its legacy pool.
        let empty = empty_bank();
        let fallback = team_hmg_voice(&empty, Faction::Soviet, HmgKind::Dshk);
        assert!(fallback.mech.is_empty() && fallback.trim == 1.0);
    }

    #[test]
    fn every_army_team_weapon_picks_its_own_retail_hmg() {
        assert_eq!(
            team_hmg_kind(Faction::Soviet, "M1910 Maxim Heavy Machine Gun"),
            HmgKind::Maxim
        );
        assert_eq!(
            team_hmg_kind(Faction::Soviet, "DShK 38 Heavy Machine Gun"),
            HmgKind::Dshk
        );
        assert_eq!(
            team_hmg_kind(Faction::Soviet, "dshk_38_hmg_squad_mp"),
            HmgKind::Dshk
        );
        assert_eq!(
            team_hmg_kind(Faction::Wehrmacht, "MG42 Heavy Machine Gun"),
            HmgKind::Mg42
        );
        assert_eq!(
            team_hmg_kind(Faction::Okw, "MG34 Heavy Machine Gun Team"),
            HmgKind::Mg34
        );
        assert_eq!(
            team_hmg_kind(Faction::UsForces, "M2HB .50 cal Machine Gun Team"),
            HmgKind::M2hb
        );
        assert_eq!(
            team_hmg_kind(Faction::UsForces, "M1919 .30 cal HMG"),
            HmgKind::M1919
        );
        assert_eq!(
            team_hmg_kind(Faction::British, "Vickers Heavy Machine Gun Team"),
            HmgKind::Vickers
        );
        // Base MG nests carry no name: the army's standard gun.
        assert_eq!(team_hmg_kind(Faction::Soviet, ""), HmgKind::Maxim);
        assert_eq!(team_hmg_kind(Faction::Okw, ""), HmgKind::Mg34);
        // Loudness trim lifts quiet loops, never cuts loud ones, and is capped.
        assert_eq!(hmg_loudness_trim(Some(-6.3)), 1.0);
        assert!((hmg_loudness_trim(Some(-12.9)) - 1.396).abs() < 0.01);
        assert_eq!(hmg_loudness_trim(Some(-30.0)), HMG_MAX_TRIM);
        assert_eq!(hmg_loudness_trim(None), 1.0);
    }

    /// The nearest squad wins; a passenger never steals its transport's shot; a squad
    /// that fought this tick wins a tie; nobody within 3 m means no shooter.
    #[test]
    fn shot_shooter_prefers_the_nearest_squad_that_fought_this_tick() {
        let mut w = m31_world();
        let a = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
        let b = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
        let enemy = w.spawn_squad(1, SquadRole::LineInfantry).unwrap();
        put(&mut w, a, 10.0, 10.0);
        put(&mut w, b, 10.5, 10.0);
        put(&mut w, enemy, 10.2, 10.0);
        let shot = |x: f32| ShotEvent {
            from: (x, 10.0),
            to: (0.0, 0.0),
            team: 0,
            is_cannon: false,
            hit: false,
            penetrated: false,
            is_sniper: false,
            sniper_kill: false,
            weapon_stem: poz2_sim::combat::weapon_stem::WeaponStem::EMPTY,
            ..Default::default()
        };
        assert_eq!(shot_shooter(&w, &shot(10.45)).map(|s| s.id), Some(b));
        assert_eq!(shot_shooter(&w, &shot(10.05)).map(|s| s.id), Some(a));
        // `b` fought this tick, `a` did not: a shot between them is b's.
        let tick = w.tick;
        w.squads.get_mut(&b).unwrap().last_combat_tick = Some(tick);
        assert_eq!(shot_shooter(&w, &shot(10.2)).map(|s| s.id), Some(b));
        // A boarded passenger at the same spot loses to its vehicle.
        w.squads.get_mut(&b).unwrap().boarded_in = Some(a);
        assert_eq!(shot_shooter(&w, &shot(10.45)).map(|s| s.id), Some(a));
        assert!(shot_shooter(&w, &shot(40.0)).is_none(), "nobody near");
        // Never the other team.
        assert_ne!(shot_shooter(&w, &shot(10.2)).map(|s| s.id), Some(enemy));
    }

    /// A local squad losing health in combat, or only suppressed, is under fire.
    #[test]
    fn under_fire_alerts_detect_hits_healed_wounds_and_suppression() {
        let mut w = m31_world();
        let a = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
        let b = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
        let foe = w.spawn_squad(1, SquadRole::LineInfantry).unwrap();
        let local = w.squads[&a].owner;
        let mut vitals = HashMap::new();
        assert!(
            squads_newly_under_fire(&mut vitals, &w, local).is_empty(),
            "first look seeds"
        );
        assert!(!vitals.contains_key(&foe));
        let hurt = |w: &mut poz2_sim::SimWorld, id: u32| {
            let tick = w.tick;
            let sq = w.squads.get_mut(&id).unwrap();
            sq.current_model_hp = (sq.current_model_hp - 15.0).max(1.0);
            if let Some(hp) = sq.model_hps.first_mut() {
                *hp = (*hp - 15.0).max(1.0);
            }
            sq.last_combat_tick = Some(tick);
        };
        hurt(&mut w, a);
        hurt(&mut w, foe);
        assert_eq!(squads_newly_under_fire(&mut vitals, &w, local), vec![a]);
        assert!(
            squads_newly_under_fire(&mut vitals, &w, local).is_empty(),
            "no new hit"
        );
        // A medic heals the wound at once: still a hit.
        w.squads.get_mut(&a).unwrap().last_damaged_tick = Some(w.tick);
        assert_eq!(squads_newly_under_fire(&mut vitals, &w, local), vec![a]);
        // Suppression alone counts.
        let tick = w.tick;
        {
            let sq = w.squads.get_mut(&b).unwrap();
            sq.suppression += 0.3;
            sq.last_damaged_tick = Some(tick);
        }
        assert_eq!(squads_newly_under_fire(&mut vitals, &w, local), vec![b]);
        // #45: nobody calls out for a squad that already runs home.
        w.squads.get_mut(&a).unwrap().retreating = true;
        hurt(&mut w, a);
        assert!(squads_newly_under_fire(&mut vitals, &w, local).is_empty());
    }

    /// The whole way from a hit to the speakers: every squad under fire is heard, the one
    /// off the screen first, over a held-down reply, and a squad that dies is not needed.
    #[test]
    fn a_hit_squad_is_heard_before_it_is_lost() {
        let mut world = sounding_world();
        let mut bank = empty_bank();
        for clips in &mut bank.m31.under_fire_inf {
            *clips = vec![Handle::default()];
        }
        world.insert_resource(bank);
        let (near, far) = {
            let mut sim = world.resource_mut::<SimResource>();
            let local = sim.local_player_id;
            let near = sim.world.spawn_squad(local, SquadRole::LineInfantry).unwrap();
            let far = sim.world.spawn_squad(local, SquadRole::LineInfantry).unwrap();
            put(&mut sim.world, near, 0.0, 0.0);
            put(&mut sim.world, far, 90.0, 0.0);
            sim.world.tick += 1;
            (near, far)
        };
        world.spawn(RtsCamera {
            focus: Vec3::ZERO,
            distance: 40.0,
            yaw: 0.0,
            pitch: 0.9,
            bounds_half_x: 128.0,
            bounds_half_z: 128.0,
            base_elevation: 0.0,
        });
        world.resource_mut::<Time>().advance_by(std::time::Duration::from_millis(125));
        hear(&mut world, &[]);
        // A call is the chime and the voice.
        let calls = |world: &mut World| world.query::<&AttackAlertVoice>().iter(world).count() / 2;
        assert_eq!(calls(&mut world), 0, "calm");
        for id in [near, far] {
            let mut sim = world.resource_mut::<SimResource>();
            let tick = sim.world.tick + 1;
            sim.world.tick = tick;
            sim.world.squads.get_mut(&id).unwrap().last_damaged_tick = Some(tick);
        }
        hear(&mut world, &[]);
        assert_eq!(calls(&mut world), 1);
        assert!(world.resource::<AudioDirector>().under_fire_calls.called(far), "off the screen first");
        // Not another shot: the squad in view is still reported, in its turn.
        for _ in 0..30 {
            world.resource_mut::<SimResource>().world.tick += 1;
            world.resource_mut::<Time>().advance_by(std::time::Duration::from_millis(125));
            hear(&mut world, &[]);
        }
        assert_eq!(calls(&mut world), 2);
        assert!(world.resource::<AudioDirector>().under_fire_calls.called(near));
        // An order's reply gives way to the call.
        use bevy::ecs::system::RunSystemOnce;
        let reply = world.spawn((PlaybackSettings::DESPAWN, FlatSound(0.8), AudioBus::Voice)).id();
        world.run_system_once(level_flat_sounds).unwrap();
        let level = world.get::<PlaybackSettings>(reply).unwrap().volume.to_linear();
        assert!((level - 0.8 * UNDER_ALERT_DUCK).abs() < 1e-4, "{level}");
    }

    /// #125: the call that opens a fight does not swallow the man it cost, and a minute of fire
    /// on a squad in view is no more calls than that one.
    #[test]
    fn a_lost_man_is_heard_after_the_call_and_the_fight_goes_quiet() {
        let mut world = sounding_world();
        let mut bank = empty_bank();
        for (i, army) in FACTIONS.into_iter().enumerate() {
            bank.m31.under_fire_inf[i] = vec![Handle::default()];
            bank.m38.clips.insert(M38Key::Casualty(army), vec![Handle::default()]);
        }
        world.insert_resource(bank);
        let (squad, team, local) = {
            let mut sim = world.resource_mut::<SimResource>();
            let local = sim.local_player_id;
            let id = sim.world.spawn_squad(local, SquadRole::LineInfantry).unwrap();
            put(&mut sim.world, id, 0.0, 0.0);
            sim.world.tick += 1;
            (id, sim.world.squads[&id].team, local)
        };
        world.spawn(RtsCamera {
            focus: Vec3::ZERO,
            distance: 40.0,
            yaw: 0.0,
            pitch: 0.9,
            bounds_half_x: 128.0,
            bounds_half_z: 128.0,
            base_elevation: 0.0,
        });
        hear(&mut world, &[]);
        for tick in 0..60 * u64::from(poz2_sim::SIM_TICK_HZ) {
            world.resource_mut::<Time>().advance_by(std::time::Duration::from_millis(125));
            let mut sim = world.resource_mut::<SimResource>();
            sim.world.tick += 1;
            let now = sim.world.tick;
            sim.world.squads.get_mut(&squad).unwrap().last_damaged_tick = Some(now);
            let lost = poz2_sim::VoiceTriggerEvent::ModelLost { squad_id: squad, team, owner: local, x: 0.0, z: 0.0 };
            sim.world.last_voice_events = if tick == 0 { vec![lost] } else { Vec::new() };
            hear(&mut world, &[]);
        }
        let calls = world.query::<&AttackAlertVoice>().iter(&world).count();
        assert_eq!(calls, 2, "one call: its chime and its voice");
        let director = world.resource::<AudioDirector>();
        assert!(director.m38.gate.next.contains_key(&TriggerKind::ModelLost), "the lost man was heard");
    }

    /// Glass breaks are spatial: full gain at the camera, fading with distance, and
    /// silent past earshot; the `GlassBreak` event plays one retail clip.
    #[test]
    fn glass_break_is_spatial_and_plays_a_clip() {
        assert!((glass_break_gain(1.0) - MIX_GLASS_GAIN).abs() < 1e-6);
        let near = glass_break_gain(rolloff_gain(10.0));
        let far = glass_break_gain(rolloff_gain(120.0));
        assert!(near > far && far > 0.0, "{near} {far}");
        assert_eq!(glass_break_gain(rolloff_gain(AUDIBLE_EDGE_M + 1.0)), 0.0);
        let _event = GameSfx::GlassBreak { x: 1.0, z: 2.0 };
        let mut bank = empty_bank();
        bank.m31.glass = vec![Handle::default(); 4];
        let mut director = AudioDirector::default();
        let played = run_commands(|c| {
            assert!(play_glass_break(
                c,
                &mut director,
                &bank,
                CameraEar::at(Vec3::ZERO),
                3.0,
                4.0
            ));
            // Panes of the same blast in the same instant do not stack into a roar.
            assert!(!play_glass_break(
                c,
                &mut director,
                &bank,
                CameraEar::at(Vec3::ZERO),
                3.0,
                4.0
            ));
        });
        assert_eq!(played.len(), 1);
        assert!(played[0] > 0.6);
        director.glass_cd = 0.0;
        let silent = run_commands(|c| {
            assert!(!play_glass_break(
                c,
                &mut director,
                &bank,
                CameraEar::at(Vec3::ZERO),
                500.0,
                0.0
            ));
        });
        assert!(silent.is_empty());
    }

    /// An engine-damaged tank's drive loop is louder and knocks; a healthy one is not.
    #[test]
    fn damaged_engine_loop_is_louder_and_knocks() {
        let samples: Vec<f32> = (0..400)
            .map(|k| damaged_engine_factor(k as f32 * 0.01))
            .collect();
        let (lo, hi) = samples
            .iter()
            .fold((f32::MAX, 0.0f32), |(lo, hi), &v| (lo.min(v), hi.max(v)));
        assert!(lo >= ENGINE_DAMAGED_BOOST * (1.0 - ENGINE_DAMAGED_KNOCK) - 1e-4);
        assert!(lo > 1.0, "always louder than a healthy engine: {lo}");
        assert!(hi - lo > 0.2, "audible knocking: {lo}..{hi}");
        assert!(looping_volume(MIX_ENGINE_LOOP_GAIN * hi, 1.0) <= 1.0);
        let mut w = m31_world();
        let tank = w.spawn_squad(0, SquadRole::LightTank).unwrap();
        put(&mut w, tank, 20.0, 0.0);
        assert!(nearest_engine_damaged(&w, CameraEar::at(Vec3::ZERO)).is_none());
        w.squads.get_mut(&tank).unwrap().engine_damaged = true;
        let (d, _, pan) = nearest_engine_damaged(&w, CameraEar::at(Vec3::ZERO)).unwrap();
        assert!(pan > 0.5, "a tank 20 m right of the camera is in the right ear: {pan}");
        assert!((d - 20.0).abs() < 1e-3);
    }

    fn level_table(label: &str, clips: &[Vec<u8>]) -> Vec<(f32, f32)> {
        clips
            .iter()
            .filter_map(|c| {
                let l = pcm16_levels(c);
                if let Some((rms, peak)) = l {
                    eprintln!(
                        "  {label:<28} rms {rms:6.1} dBFS  peak {peak:5.1} dBFS  {} B",
                        c.len()
                    );
                }
                l
            })
            .collect()
    }

    /// Live `Sound.sga`: every HMG team weapon's retail fire loop (Maxim, DShK, MG42,
    /// MG34, M2HB, M1919, Vickers) decodes to loud 16-bit PCM, the mech layers load,
    /// the Maxim and DShK get their loudness lift, and the glass, alert chime, five
    /// armies' under-fire speech and damaged-engine clips all load.
    #[test]
    fn m31_hmg_glass_under_fire_and_engine_clips_load_from_live_archives() {
        let Some(vfs) = retail_vfs() else {
            eprintln!("skipping: CoH2 install not found");
            return;
        };
        let all_smf: Vec<String> = vfs
            .iter()
            .filter(|e| e.vfs_path.ends_with(".smf"))
            .map(|e| e.vfs_path.clone())
            .collect();
        let pools = RawM31Pools::load(&vfs, &all_smf);
        for (label, path) in &pools.paths {
            eprintln!("{label:<26} {path}");
        }
        for kind in HmgKind::ALL {
            let i = kind.index();
            let body = &pools.hmg_body[i];
            assert_eq!(body.len(), 2, "{kind:?}: both retail fire loops");
            let levels = level_table(&format!("{kind:?} body"), body);
            assert_eq!(levels.len(), 2, "{kind:?}: 16-bit PCM");
            for (rms, peak) in levels {
                // The M1919 loop is the quietest (-18.6 dBFS); its trim lifts it.
                assert!(
                    rms > -20.0 && peak > -4.0,
                    "{kind:?}: loud fire loop {rms} / {peak}"
                );
            }
            if kind.clip_prefixes().1.is_some() {
                assert_eq!(pools.hmg_mech[i].len(), 2, "{kind:?} mech");
                for (rms, _) in level_table(&format!("{kind:?} mech"), &pools.hmg_mech[i]) {
                    assert!(rms > -30.0, "{kind:?} mech is audible: {rms}");
                }
            }
            eprintln!("  {kind:?} trim x{:.2}", pools.hmg_trim[i]);
        }
        let trim = |k: HmgKind| pools.hmg_trim[k.index()];
        assert!(
            trim(HmgKind::Maxim) > 1.3,
            "Maxim lifted: {}",
            trim(HmgKind::Maxim)
        );
        assert!(trim(HmgKind::Dshk) > 1.05);
        assert_eq!(trim(HmgKind::Mg42), 1.0);
        assert!(pools.paths.iter().any(|(l, p)| l == "hmg_body:Maxim"
            && p.ends_with("maxim_1910_fire/maxim_1910_v1_104_lp_1.smf")));
        assert_eq!(pools.glass.len(), 4, "glassshatter01-04");
        for (rms, _) in level_table("glass", &pools.glass) {
            assert!(rms > -30.0, "glass {rms}");
        }
        assert_eq!(pools.alert_chime.len(), 1, "warning_01");
        let playable =
            |c: &Vec<u8>| c.len() > 2_000 && (c.starts_with(b"OggS") || c.starts_with(b"RIFF"));
        for f in FACTIONS {
            let i = faction_index(f);
            assert!(
                pools.under_fire_inf[i].len() >= 2,
                "{f:?} infantry under-fire lines"
            );
            assert!(pools.under_fire_hmg[i].len() >= 2, "{f:?} HMG lines");
            assert!(pools.under_fire_flame[i].len() >= 2, "{f:?} flamethrower lines");
            assert!(
                pools.under_fire_tank[i].len() >= 2,
                "{f:?} tank-crew under-fire lines"
            );
            assert!(
                pools.under_fire_inf[i]
                    .iter()
                    .chain(&pools.under_fire_tank[i])
                    .all(playable)
            );
        }
        for (label, path) in pools
            .paths
            .iter()
            .filter(|(l, _)| l.starts_with("under_fire"))
        {
            assert!(path.contains("_ufw_"), "{label}: {path}");
            // PT-31: "It's an HMG!" is said of a heavy machine gun and nothing else.
            assert_eq!(path.contains("_ufw_gemg"), label.starts_with("under_fire_hmg"), "{label}: {path}");
            // #90: "Flamethrower!" likewise.
            assert_eq!(path.contains("_ufw_geft"), label.starts_with("under_fire_flame"), "{label}: {path}");
        }
        assert!(pools.engine_backfire.len() >= 3 && pools.engine_grind.len() == 2);
    }

    /// Live `Sound.sga` gun audit (JD: "the sounds all guns make, especially the zis AT
    /// gun"): every AT gun's body and crack layer, every army's rifles and SMGs, the
    /// tank cannons and the legacy MG pools decode to loud 16-bit PCM, none silent or
    /// mechanical-only.
    #[test]
    fn every_gun_loads_loud_retail_close_fire_clips_from_live_archives() {
        let Some(vfs) = retail_vfs() else {
            eprintln!("skipping: CoH2 install not found");
            return;
        };
        let pre = PreloadedAudioBank::load(&vfs);
        let p = &pre.pools;
        let mut checked = 0;
        let mut check = |label: &str, clips: &[Vec<u8>], min_rms: f32| {
            assert!(!clips.is_empty(), "{label}: no clips");
            let levels = level_table(label, clips);
            assert_eq!(levels.len(), clips.len(), "{label}: 16-bit PCM");
            for (rms, peak) in levels {
                assert!(
                    rms > min_rms && peak > -3.0,
                    "{label}: {rms} dBFS rms, {peak} peak"
                );
            }
            checked += clips.len();
        };
        for kind in AtGunKind::ALL {
            let b = kind.bucket();
            check(&format!("{kind:?} body"), &p.m21.at_body[b], -20.0);
            check(&format!("{kind:?} crack"), &p.m21.at_crack[b], -22.0);
        }
        for (label, clips) in [
            ("Mosin rifle", &p.rifle),
            ("sniper crack", &p.sniper_crack),
            ("MP40", &p.smg),
            ("Kar98k", &p.kar98),
            ("PPSh", &p.ppsh),
            ("Garand", &p.garand),
            ("Lee-Enfield", &p.enfield),
            ("StG44", &p.mp44),
        ] {
            check(label, clips, -26.0);
        }
        for (label, clips) in [
            ("Soviet cannon", &p.cannon_soviet),
            ("German cannon", &p.cannon_german),
            ("US cannon", &p.cannon_us),
            ("British cannon", &p.cannon_british),
            ("OKW cannon", &p.cannon_okw),
        ] {
            check(label, clips, -22.0);
        }
        for (label, clips) in [
            ("legacy Maxim", &p.hmg_maxim),
            ("legacy MG42", &p.hmg_mg42),
            ("legacy M2HB", &p.hmg_50cal),
            ("legacy Vickers", &p.vickers),
            ("legacy MG34", &p.hmg_mg34),
            ("Soviet DT coax", &p.hmg_dt),
        ] {
            check(label, clips, -16.0);
        }
        assert!(checked > 60, "{checked} clips audited");
    }

    // -----------------------------------------------------------------------------------
    // Milestone 38
    // -----------------------------------------------------------------------------------

    const ARMIES: [Faction; 5] = [
        Faction::Soviet,
        Faction::Wehrmacht,
        Faction::UsForces,
        Faction::Okw,
        Faction::British,
    ];

    fn route(stem: &str, faction: Faction, squad: &str) -> Option<(WeaponSound, WeaponFamily)> {
        weapon_route_for_stem(stem, faction, squad).map(|r| (r.sound, r.family))
    }

    /// `ShotEvent::weapon_stem` picks each gun's own retail bank: the 20 mm autocannons,
    /// the T-70's 45 mm, the 75/76 mm mediums, the 88/122/152 mm heavies, the demolition
    /// guns, the flamethrowers, the launchers, every squad LMG and the vehicle MGs.
    #[test]
    fn m38_weapon_stems_route_to_their_own_retail_banks() {
        use Faction as Fa;
        use WeaponFamily as F;
        use WeaponSound as W;
        let cases: &[(&str, Faction, &str, W, F)] = &[
            (
                "sdkfz_222_kwk38_20mm__mp",
                Fa::Wehrmacht,
                "",
                W::Ac20Scout,
                F::Autocannon,
            ),
            (
                "luchs_kwk38_20mm_mp",
                Fa::Okw,
                "",
                W::Ac20Luchs,
                F::Autocannon,
            ),
            (
                "centaur_aa_mk2_twin_polsten_20mm_mp",
                Fa::British,
                "",
                W::Ac20Polsten,
                F::Autocannon,
            ),
            (
                "t70_m1938_45mm_mp",
                Fa::Soviet,
                "t-70m_mp",
                W::Gun45,
                F::LightGun,
            ),
            ("kv-8_45mm_mp", Fa::Soviet, "kv-8_mp", W::Gun45, F::LightGun),
            (
                "m5a1_stuart_m6_37mm_mp",
                Fa::UsForces,
                "",
                W::Gun37Us,
                F::LightGun,
            ),
            (
                "ostwind_flak_43_37mm_mp",
                Fa::Wehrmacht,
                "",
                W::Gun37Ostwind,
                F::LightGun,
            ),
            (
                "t34_kv1_m1940_f-34_76mm__mp",
                Fa::Soviet,
                "t_34_76_squad_mp",
                W::Gun76T34,
                F::MediumGun,
            ),
            (
                "t34_kv1_m1940_f-34_76mm__mp",
                Fa::Soviet,
                "kv-1_mp",
                W::Gun76Kv1,
                F::MediumGun,
            ),
            (
                "su76_76mm_zis-3sh_gun_mp",
                Fa::Soviet,
                "",
                W::Gun76Su76,
                F::MediumGun,
            ),
            (
                "panzer_iv_kwk40_75mm_mp",
                Fa::Wehrmacht,
                "",
                W::Gun75Pz4,
                F::MediumGun,
            ),
            (
                "panzer_iv_kwk40_75mm_mp",
                Fa::Okw,
                "",
                W::Gun75Okw,
                F::MediumGun,
            ),
            (
                "stug_kwk40_75mm_mp",
                Fa::Wehrmacht,
                "",
                W::Gun75Stug,
                F::MediumGun,
            ),
            (
                "panther_kwk42_75mm_mp",
                Fa::Wehrmacht,
                "",
                W::Gun75Panther,
                F::MediumGun,
            ),
            (
                "sherman_m3_75mm_mp",
                Fa::UsForces,
                "",
                W::Gun75Sherman,
                F::MediumGun,
            ),
            (
                "sherman_m1_76mm_easy8_mp",
                Fa::UsForces,
                "",
                W::Gun76Sherman,
                F::MediumGun,
            ),
            (
                "m10_m5_3inch_gun_mp",
                Fa::UsForces,
                "",
                W::Gun76M10,
                F::MediumGun,
            ),
            (
                "cromwell_75mm_mp",
                Fa::British,
                "",
                W::Gun75Cromwell,
                F::MediumGun,
            ),
            (
                "churchill_mk7_75mm_mp",
                Fa::British,
                "",
                // M62: retail `uk_churchill_75mm_fire.bsc` is the Sherman 75 mm body.
                W::Gun75Sherman,
                F::MediumGun,
            ),
            (
                "sherman_firefly_76mm_mp",
                Fa::British,
                "",
                W::Gun17Firefly,
                F::MediumGun,
            ),
            (
                "t34_85_zis-s-53_85mm_t34_mp",
                Fa::Soviet,
                "",
                W::Gun85T34,
                F::HeavyGun,
            ),
            (
                "su85_d5t_85mm__mp",
                Fa::Soviet,
                "",
                W::Gun85Su85,
                F::HeavyGun,
            ),
            (
                "tiger_kwk36_88mm_mp",
                Fa::Wehrmacht,
                "",
                W::Gun88Tiger,
                F::HeavyGun,
            ),
            (
                "tiger_kwk43_88mm_mp",
                Fa::Okw,
                "",
                W::Gun88KingTiger,
                F::HeavyGun,
            ),
            (
                "elefant_88mm_gun_mp",
                Fa::Wehrmacht,
                "",
                W::Gun88Elefant,
                F::HeavyGun,
            ),
            (
                "is2_d25t_122mm_mp",
                Fa::Soviet,
                "",
                W::Gun122Is2,
                F::HeavyGun,
            ),
            (
                "isu152_ml-20s_152mm_howitzer_gun_mp",
                Fa::Soviet,
                "",
                W::Gun152Isu,
                F::HeavyGun,
            ),
            (
                "jagdtiger_pak_44_128mm_gun_mp",
                Fa::Okw,
                "",
                W::Gun128Jagdtiger,
                F::HeavyGun,
            ),
            (
                "m36_m4_90mm_gun_mp",
                Fa::UsForces,
                "",
                W::Gun90M36,
                F::HeavyGun,
            ),
            (
                "m26_m3_90mm_gun_mp",
                Fa::UsForces,
                "",
                W::Gun105Sherman,
                F::HeavyGun,
            ),
            (
                "brummbar_150mm_mp",
                Fa::Wehrmacht,
                "",
                W::Mortar150Brummbar,
                F::DemolitionGun,
            ),
            (
                "sturmtiger_380mm_rocket_launcher_mp",
                Fa::Okw,
                "",
                W::Mortar380Sturmtiger,
                F::DemolitionGun,
            ),
            (
                "churchill_avre_spigot_mortar_mp",
                Fa::British,
                "",
                W::MortarAvre,
                F::DemolitionGun,
            ),
            (
                "flamethrower_roks3_mp",
                Fa::Soviet,
                "",
                W::FlamePack,
                F::Flame,
            ),
            (
                "kv8_ato-41_flamethrower_mp",
                Fa::Soviet,
                "",
                W::FlameVehicle,
                F::Flame,
            ),
            (
                "pioneer_flamethrower_mp",
                Fa::Wehrmacht,
                "",
                W::FlamePack,
                F::Flame,
            ),
            (
                "halftrack_flammenwerfer_mp",
                Fa::Wehrmacht,
                "",
                W::FlameVehicle,
                F::Flame,
            ),
            (
                "churchill_flamethrower_mp",
                Fa::British,
                "",
                W::FlameCroc,
                F::Flame,
            ),
            ("m9_bazooka_mp", Fa::UsForces, "", W::Bazooka, F::Launcher),
            (
                "panzerschreck_atw_mp",
                Fa::Wehrmacht,
                "",
                W::Panzerschreck,
                F::Launcher,
            ),
            ("piat_launcher_mp", Fa::British, "", W::Piat, F::Launcher),
            (
                "volksgrenadier_panzerfaust_atw_mp",
                Fa::Okw,
                "",
                W::Panzerfaust,
                F::Launcher,
            ),
            (
                "riflemen_bar_30_06_light_machine_gun_mp",
                Fa::UsForces,
                "",
                W::Bar,
                F::Lmg,
            ),
            (
                "tommy_bren_light_machine_gun_mp",
                Fa::British,
                "",
                W::Bren,
                F::Lmg,
            ),
            (
                "guard_troop_dp-28_light_machine_gun_mp",
                Fa::Soviet,
                "",
                W::Dp28,
                F::Lmg,
            ),
            ("grenadier_mg42lmg_mp", Fa::Wehrmacht, "", W::Lmg42, F::Lmg),
            (
                "paratrooper_m1919a6_lmg_moving_mp",
                Fa::UsForces,
                "",
                W::M1919,
                F::Lmg,
            ),
            (
                "obersoldaten_mg34_lmg_generic_mp",
                Fa::Okw,
                "",
                W::Mg34,
                F::Lmg,
            ),
            (
                "guard_troop_ptrs_41_mp",
                Fa::Soviet,
                "",
                W::Ptrs,
                F::AtRifle,
            ),
            ("boys_at_rifle_mp", Fa::British, "", W::Boys, F::AtRifle),
            ("fallschirmjager_gewehr_42_mp", Fa::Okw, "", W::Fg42, F::Smg),
            ("grenadier_mp44_smg_mp", Fa::Wehrmacht, "", W::Stg44, F::Smg),
            (
                "paratrooper_m1_thompson_mp",
                Fa::UsForces,
                "",
                W::Thompson,
                F::Smg,
            ),
            ("tommy_9mm_sten_gun_mp", Fa::British, "", W::Sten, F::Smg),
            ("jaeger_g43_rifle_mp", Fa::Wehrmacht, "", W::G43, F::Rifle),
            ("g43_sniper_sniper_mp", Fa::Wehrmacht, "", W::G43, F::Sniper),
            ("conscript_svt_rifle_mp", Fa::Soviet, "", W::Svt, F::Rifle),
            ("mg34_kar_98k_rifle_mp", Fa::Okw, "", W::Kar98, F::Rifle),
            ("maxim_m1910_hmg_mp", Fa::Soviet, "", W::Maxim, F::Hmg),
            ("m1919a4_30cal_mp", Fa::UsForces, "", W::M1919, F::Hmg),
            (
                "t34_76_85_coaxial_vehicle_turret_mp",
                Fa::Soviet,
                "",
                W::Dp28,
                F::VehicleMg,
            ),
            (
                "generic_mg34_coaxial_mp",
                Fa::Wehrmacht,
                "",
                W::Mg34,
                F::VehicleMg,
            ),
            (
                "mg42_turret_mounted_panther_mp",
                Fa::Wehrmacht,
                "",
                W::Lmg42,
                F::VehicleMg,
            ),
            (
                "m5a1_stuart_m1919a4_30_cal_coaxial_mp",
                Fa::UsForces,
                "",
                // M62: `m5a1_stuart.rgo` fires `vehicle_30cal_fire.bsc`.
                W::Vehicle30Cal,
                F::VehicleMg,
            ),
            (
                "sherman_m10_m36_m2hb_50cal_mounted_tank_mp",
                Fa::UsForces,
                "",
                W::M2hb,
                F::VehicleMg,
            ),
            (
                "dshk_38_pintle_mounted_tank_mp",
                Fa::Soviet,
                "",
                W::Dshk,
                F::VehicleMg,
            ),
            (
                "cromwell_coaxial_vehicle_turret_mp",
                Fa::British,
                "",
                // M62: `cromwell.rgo` fires `vehicle_30cal_fire.bsc`, not the Vickers HMG.
                W::Vehicle30Cal,
                F::VehicleMg,
            ),
            (
                "kubelwagen_mg34_pintle_mp",
                Fa::Okw,
                "",
                W::Mg34,
                F::VehicleMg,
            ),
            (
                "penal_troop_satchel_charge_mp",
                Fa::Soviet,
                "",
                W::Satchel,
                F::Explosive,
            ),
            (
                "anti_tank_grenade_mp",
                Fa::UsForces,
                "",
                W::AtGrenade,
                F::Explosive,
            ),
            (
                "rpg_43_anti_tank_grenade_mp",
                Fa::Soviet,
                "",
                W::AtGrenade,
                F::Explosive,
            ),
            ("teller_mine_mp", Fa::Wehrmacht, "", W::Mine, F::Explosive),
            (
                "eihandgranate_grenade_mp",
                Fa::Okw,
                "",
                W::FragGrenade,
                F::Explosive,
            ),
            ("mk2_mp", Fa::UsForces, "", W::FragGrenade, F::Explosive),
            (
                "panzer_grenadier_bundled_stielgranate_mp",
                Fa::Wehrmacht,
                "",
                W::BundleGrenade,
                F::Explosive,
            ),
        ];
        for (stem, faction, squad, sound, family) in cases {
            assert_eq!(
                route(stem, *faction, squad),
                Some((*sound, *family)),
                "{stem} ({faction:?})"
            );
        }
        // Pistols, rocket salvos, Molotovs and offline shots keep the legacy routing.
        for stem in [
            "",
            "luger_p08_9mm_pistol_mp",
            "katyusha_bm_13_16_rocket_mp",
            "molotov_cocktail_weapon_mp",
            "firefly_60lb_ap_rocket_left_mp",
        ] {
            assert_eq!(route(stem, Faction::Soviet, ""), None, "{stem}");
        }
        // The calibres the milestone names never share one bank.
        let distinct = [
            route("sdkfz_222_kwk38_20mm__mp", Fa::Wehrmacht, ""),
            route("t70_m1938_45mm_mp", Fa::Soviet, ""),
            route("t34_76mm_mp", Fa::Soviet, ""),
            route("panzer_iv_kwk40_75mm_mp", Fa::Wehrmacht, ""),
            route("tiger_kwk36_88mm_mp", Fa::Wehrmacht, ""),
            route("is2_d25t_122mm_mp", Fa::Soviet, ""),
            route("isu152_ml-20s_152mm_howitzer_gun_mp", Fa::Soviet, ""),
            route("flamethrower_roks3_mp", Fa::Soviet, ""),
            route("m9_bazooka_mp", Fa::UsForces, ""),
            route("panzerschreck_atw_mp", Fa::Wehrmacht, ""),
            route("piat_launcher_mp", Fa::British, ""),
            route("riflemen_bar_30_06_light_machine_gun_mp", Fa::UsForces, ""),
            route("tommy_bren_light_machine_gun_mp", Fa::British, ""),
            route("guard_troop_dp-28_light_machine_gun_mp", Fa::Soviet, ""),
            route("grenadier_mg42lmg_mp", Fa::Wehrmacht, ""),
            route("guard_troop_ptrs_41_mp", Fa::Soviet, ""),
            route("generic_mg34_coaxial_mp", Fa::Wehrmacht, ""),
            route(
                "sherman_m10_m36_m2hb_50cal_mounted_tank_mp",
                Fa::UsForces,
                "",
            ),
        ];
        let sounds: HashSet<WeaponSound> = distinct.iter().map(|r| r.unwrap().0).collect();
        assert_eq!(sounds.len(), distinct.len(), "{distinct:?}");
    }

    /// The M38 layers keep the M30 hierarchy: engines and foley under every weapon and
    /// all speech, small arms in their band, cannons rising with calibre, nothing clips.
    #[test]
    fn m38_mix_keeps_engines_under_weapons_and_speech() {
        use WeaponFamily as F;
        let small = [
            F::Lmg,
            F::VehicleMg,
            F::Smg,
            F::Rifle,
            F::AtRifle,
            F::Flame,
        ];
        for f in small {
            assert!((0.48..=0.65).contains(&f.gain()), "{f:?} {}", f.gain());
        }
        // BUG-231: a crew-served HMG sits over every small arm and the autocannon, under
        // the sniper crack, the cannons and all speech.
        assert!(small.iter().all(|f| F::Hmg.gain() > f.gain() + 0.1));
        assert!(F::Hmg.gain() > F::Autocannon.gain());
        assert!(F::Hmg.gain() < F::LightGun.gain() && F::Hmg.gain() < MIX_UNIT_SELECT_GAIN);
        // BUG-113: the sniper crack is its own band, louder than a rifle and still
        // under speech, and it never reaches the clip ceiling.
        assert!(F::Sniper.gain() > F::Rifle.gain() && F::Sniper.gain() > F::Hmg.gain());
        assert!(F::Sniper.gain() < MIX_UNIT_SELECT_GAIN && F::Sniper.gain() < 1.0);
        assert_eq!(F::Sniper.range(), SoundRange::SniperCrack);
        let cannons = [F::LightGun, F::MediumGun, F::HeavyGun, F::DemolitionGun];
        for f in cannons {
            assert!((0.75..=0.92).contains(&f.gain()), "{f:?} {}", f.gain());
        }
        for pair in cannons.windows(2) {
            assert!(pair[0].gain() < pair[1].gain(), "{pair:?}");
        }
        assert!(F::Autocannon.gain() > 0.65 && F::Autocannon.gain() < F::LightGun.gain());
        assert!(F::Launcher.gain() > 0.65 && F::Launcher.gain() < F::LightGun.gain());
        let quietest_weapon = small.iter().map(|f| f.gain()).fold(1.0f32, f32::min);
        let quietest_speech = MIX_UNIT_SELECT_GAIN.min(MIX_SUPPRESSION_VOICE_GAIN);
        for class in EngineClass::ALL {
            let (idle, drive) = (class.gain(false), class.gain(true));
            assert!(idle > 0.0 && idle < drive, "{class:?}");
            assert!(drive <= MIX_ENGINE_LOOP_GAIN, "{class:?} {drive}");
            assert!(
                drive < quietest_weapon && drive < quietest_speech,
                "{class:?}"
            );
            assert!(m38_engine_gain(class, true, 0.0) <= MIX_ENGINE_LOOP_GAIN);
            assert!(m38_engine_gain(class, true, 60.0) < m38_engine_gain(class, true, 10.0));
            assert_eq!(m38_engine_gain(class, true, AUDIBLE_EDGE_M), 0.0);
        }
        let classes: Vec<f32> = EngineClass::ALL.iter().map(|c| c.gain(true)).collect();
        assert!(classes.windows(2).all(|w| w[0] < w[1]), "{classes:?}");
        assert!(MIX_FOLEY_GAIN < quietest_weapon && MIX_FOLEY_GAIN < MIX_ENGINE_LOOP_GAIN);
        for g in [MIX_MINE_GAIN, MIX_AT_IMPACT_GAIN, MIX_DEMOLITION_GUN_GAIN] {
            assert!(g <= MIX_EXPLOSION_HEAVY_GAIN);
            assert!(g < 1.0);
        }
    }

    /// Every squad speaks with its own army's cast, and every fallback stays inside
    /// that army.
    #[test]
    fn m38_speakers_never_leak_across_armies() {
        use Speaker as S;
        use SquadRole as R;
        let cases: &[(Faction, R, &str, S)] = &[
            (
                Faction::Soviet,
                R::LineInfantry,
                "conscript_squad_mp",
                S::SbConscript,
            ),
            (
                Faction::Soviet,
                R::EliteInfantry,
                "guards_troops_mp",
                S::SbGuards,
            ),
            (
                Faction::Soviet,
                R::EliteInfantry,
                "shock_troops_mp",
                S::SbShock,
            ),
            (
                Faction::Soviet,
                R::LineInfantry,
                "penal_battalion_mp",
                S::SbPenal,
            ),
            (
                Faction::Soviet,
                R::Pioneer,
                "combat_engineer_squad_mp",
                S::SbEngineer,
            ),
            (Faction::Soviet, R::Sniper, "sniper_team_mp", S::SbSniper),
            (
                Faction::Soviet,
                R::LineInfantry,
                "partisan_squad_mp",
                S::SbPartisan,
            ),
            (
                Faction::Soviet,
                R::MachineGun,
                "m1910_maxim_heavy_machine_gun_squad_mp",
                S::SbWeaponCrew,
            ),
            (
                Faction::Soviet,
                R::LightTank,
                "t_34_76_squad_mp",
                S::SbT34Crew,
            ),
            (Faction::Soviet, R::LightTank, "kv-1_mp", S::SbHeavyCrew),
            (
                Faction::Soviet,
                R::ScoutVehicle,
                "m3a1_scout_car_squad_mp",
                S::SbArmoredCar,
            ),
            (
                Faction::Wehrmacht,
                R::LineInfantry,
                "grenadier_squad_mp",
                S::XbGrenadier,
            ),
            (
                Faction::Wehrmacht,
                R::EliteInfantry,
                "panzer_grenadier_squad_mp",
                S::XbPanzerGrenadier,
            ),
            (
                Faction::Wehrmacht,
                R::LineInfantry,
                "ostruppen_squad_mp",
                S::XbOsttruppen,
            ),
            (
                Faction::Wehrmacht,
                R::Pioneer,
                "pioneer_squad_mp",
                S::XbPioneer,
            ),
            (
                Faction::Wehrmacht,
                R::MachineGun,
                "mg42_heavy_machine_gun_squad_mp",
                S::XbMg42Team,
            ),
            (
                Faction::Wehrmacht,
                R::Mortar,
                "mortar_team_81mm_mp",
                S::XbMortarTeam,
            ),
            (
                Faction::Wehrmacht,
                R::AtGun,
                "pak40_75mm_at_gun_squad_mp",
                S::XbAtCrew,
            ),
            (
                Faction::Wehrmacht,
                R::LightTank,
                "tiger_squad_mp",
                S::XbHeavyCrew,
            ),
            (
                Faction::Wehrmacht,
                R::LightTank,
                "panzer_iv_squad_mp",
                S::XbMediumCrew,
            ),
            (
                Faction::Wehrmacht,
                R::Halftrack,
                "sdkfz_251_halftrack_squad_mp",
                S::XbHalftrack,
            ),
            (
                Faction::Wehrmacht,
                R::ScoutVehicle,
                "armored_car_sdkfz_222_squad_mp",
                S::XbArmoredCar,
            ),
            (
                Faction::UsForces,
                R::LineInfantry,
                "riflemen_squad_mp",
                S::AbRiflemen,
            ),
            (
                Faction::UsForces,
                R::Pioneer,
                "rear_echelon_squad_mp",
                S::AbRearEchelon,
            ),
            (
                Faction::UsForces,
                R::EliteInfantry,
                "paratrooper_squad_mp",
                S::AbParatrooper,
            ),
            (
                Faction::UsForces,
                R::EliteInfantry,
                "pathfinder_squad_mp",
                S::AbPathfinder,
            ),
            (
                Faction::UsForces,
                R::EliteInfantry,
                "ranger_squad_commander_mp",
                S::AbRanger,
            ),
            (
                Faction::UsForces,
                R::LineInfantry,
                "captain_squad_mp",
                S::AbCaptain,
            ),
            (
                Faction::UsForces,
                R::LineInfantry,
                "lieutenant_squad_mp",
                S::AbLieutenant,
            ),
            (
                Faction::UsForces,
                R::LightTank,
                "m4a3_sherman_squad_mp",
                S::AbTankCrew,
            ),
            (
                Faction::UsForces,
                R::ScoutVehicle,
                "m20_utility_car_squad_mp",
                S::AbLightVehicle,
            ),
            (
                Faction::Okw,
                R::LineInfantry,
                "volksgrenadier_squad_mp",
                S::WbVolks,
            ),
            (
                Faction::Okw,
                R::EliteInfantry,
                "obersoldaten_squad_mp",
                S::WbObersoldaten,
            ),
            (
                Faction::Okw,
                R::EliteInfantry,
                "fallschirmjager_squad_mp",
                S::WbFallschirm,
            ),
            (
                Faction::Okw,
                R::LineInfantry,
                "panzerfusilier_squad_mp",
                S::WbFusilier,
            ),
            (
                Faction::Okw,
                R::Pioneer,
                "assault_pioneer_squad_mp",
                S::WbPioneer,
            ),
            (
                Faction::Okw,
                R::LightTank,
                "king_tiger_squad_mp",
                S::WbHeavyCrew,
            ),
            (
                Faction::Okw,
                R::LightTank,
                "panther_ausf_g_squad_mp",
                S::WbMediumCrew,
            ),
            (
                Faction::Okw,
                R::ScoutVehicle,
                "kubelwagen_squad_mp",
                S::WbLightVehicle,
            ),
            (
                Faction::British,
                R::LineInfantry,
                "tommy_squad_mp",
                S::CbTommy,
            ),
            (Faction::British, R::Pioneer, "sapper_squad_mp", S::CbSapper),
            (
                Faction::British,
                R::EliteInfantry,
                "commando_squad_mp",
                S::CbCommando,
            ),
            (
                Faction::British,
                R::Sniper,
                "sniper_british_squad_mp",
                S::CbSniper,
            ),
            (
                Faction::British,
                R::MachineGun,
                "british_machine_gun_squad_mp",
                S::CbDirectCrew,
            ),
            (
                Faction::British,
                R::Mortar,
                "brit_3_inch_mortar_team_mp",
                S::CbIndirectCrew,
            ),
            (
                Faction::British,
                R::LightTank,
                "churchill_default_squad_mp",
                S::CbHeavyCrew,
            ),
            (
                Faction::British,
                R::LightTank,
                "cromwell_mk4_75mm_squad_mp",
                S::CbMediumCrew,
            ),
            (
                Faction::British,
                R::ScoutVehicle,
                "universal_carrier_squad_mp",
                S::CbLightVehicle,
            ),
        ];
        for (faction, role, stem, want) in cases {
            assert_eq!(
                speaker_for_squad(*faction, *role, stem, "", false),
                *want,
                "{faction:?} {stem}"
            );
        }
        let roles = [
            R::Pioneer,
            R::LineInfantry,
            R::EliteInfantry,
            R::Sniper,
            R::ScoutVehicle,
            R::MachineGun,
            R::AtGun,
            R::Mortar,
            R::Halftrack,
            R::AssaultGun,
            R::LightTank,
            R::TankDestroyer,
            R::RocketArtillery,
        ];
        // Even another army's unit name never borrows a foreign cast.
        let names = [
            "",
            "Guards",
            "Panzergrenadier",
            "Rangers",
            "Fallschirmjäger",
            "Commandos",
            "Tiger",
            "Sherman",
        ];
        for faction in ARMIES {
            for role in roles {
                for name in names {
                    let speaker = speaker_for_squad(faction, role, "", name, false);
                    assert_eq!(speaker.faction(), faction, "{faction:?} {role:?} {name}");
                    assert_eq!(speaker.is_crew(), role.is_vehicle(), "{faction:?} {role:?}");
                    for line in VoiceLine::ALL {
                        for key in m38_voice_keys(speaker, line) {
                            let M38Key::Voice(cast, _) = key else {
                                panic!("{key:?}");
                            };
                            assert_eq!(cast.faction(), faction, "{speaker:?} {line:?}");
                        }
                    }
                }
            }
            assert_eq!(m38_base_speaker(faction, false).faction(), faction);
            assert_eq!(m38_base_speaker(faction, true).faction(), faction);
            assert_eq!(m38_engineer_speaker(faction).faction(), faction);
            assert_eq!(race_faction(intel_code(faction)), Some(faction));
        }
        for s in Speaker::ALL {
            assert_eq!(race_faction(s.code()), Some(s.faction()), "{s:?}");
            assert_eq!(s.base().faction(), s.faction(), "{s:?}");
            assert_eq!(s.base().is_crew(), s.is_crew(), "{s:?}");
        }
        let codes: HashSet<&str> = Speaker::ALL.iter().map(|s| s.code()).collect();
        assert_eq!(codes.len(), Speaker::ALL.len(), "one cast per code");
    }

    /// Urgent alerts cut through the unit-speech clock; tactical barks wait for it, for
    /// the shared tactical gap and for their own cooldown; the eighth quick click on one
    /// squad earns the annoyed line.
    #[test]
    fn m38_voice_trigger_gate_respects_priority_and_cooldowns() {
        use TriggerKind as T;
        let mut g = M38VoiceGate::default();
        // A tactical bark waits for the select / order clock; an urgent alert does not.
        assert!(!g.allows(T::EnemyKilled, 10.0, 0.5));
        assert!(g.allows(T::GrenadeIncoming, 10.0, 0.5));
        let hold = g.spoke(T::GrenadeIncoming, 10.0);
        assert!(hold > 0.0);
        // No second urgent shout inside the gap, no repeat of the same alert inside its
        // cooldown, and the tactical barks give way for a moment.
        assert!(!g.allows(T::VehicleCritical, 10.0 + M38_URGENT_GAP * 0.5, 0.0));
        assert!(g.allows(T::VehicleCritical, 10.0 + M38_URGENT_GAP + 0.01, 0.0));
        assert!(!g.allows(T::GrenadeIncoming, 11.5, 0.0));
        assert!(g.allows(
            T::GrenadeIncoming,
            10.0 + T::GrenadeIncoming.cooldown(),
            0.0
        ));
        assert!(!g.allows(T::VetGained, 11.0, 0.0));
        assert!(g.allows(T::VetGained, 11.6, 0.0));
        g.spoke(T::VetGained, 11.6);
        // The shared tactical gap holds every other bark, its own cooldown holds it.
        assert!(!g.allows(T::EnemyKilled, 11.6 + M38_TACTICAL_GAP - 0.1, 0.0));
        assert!(g.allows(T::EnemyKilled, 11.6 + M38_TACTICAL_GAP + 0.01, 0.0));
        assert!(!g.allows(T::VetGained, 11.6 + M38_TACTICAL_GAP + 0.01, 0.0));
        assert!(g.allows(T::VetGained, 11.6 + T::VetGained.cooldown(), 0.0));
        // Urgency and priority.
        for k in [
            T::GrenadeIncoming,
            T::SquadWiped,
            T::VehicleCritical,
            T::Popcap,
            T::ResourceDenied,
        ] {
            assert!(k.urgent(), "{k:?}");
        }
        let tactical = [
            T::VetGained,
            T::EnemySpotted,
            T::EnemyKilled,
            T::ModelLost,
            T::CaptureComplete,
            T::RepairStarted,
            T::RepairComplete,
            T::GarrisonEnter,
            T::GarrisonExit,
            T::WeaponCaptured,
            T::UpgradeComplete,
            T::BuildingComplete,
        ];
        for k in tactical {
            assert!(!k.urgent(), "{k:?}");
            assert!(k.priority() < T::ResourceDenied.priority(), "{k:?}");
            assert!(k.cooldown() >= M38_TACTICAL_GAP, "{k:?} spams");
        }

        // Clicks a quarter of a second apart, from `at`: which of them annoy the squad.
        const SQUAD: &str = "conscript_squad_mp|Conscripts";
        let run = |clicks: &mut ClickSpam, at: f32, n: u32| -> Vec<u32> {
            (1..=n).filter(|i| clicks.click(SQUAD, at + *i as f32 * 0.25)).collect()
        };
        let mut clicks = ClickSpam::default();
        assert!((7..=8).contains(&ANNOYED_CLICKS));
        assert_eq!(run(&mut clicks, 0.0, 8), [8], "seven quick clicks are answered as ever");
        // Slow clicks, or another squad, start over.
        let mut slow = ClickSpam::default();
        for i in 0..12 {
            assert!(!slow.click("a", i as f32 * (ANNOYED_CLICK_WINDOW + 0.1)));
        }
        let mut mixed = ClickSpam::default();
        for (i, k) in ["a", "a", "a", "a", "b", "a", "a", "a", "a"].iter().enumerate() {
            assert!(!mixed.click(k, i as f32 * 0.2), "{i}");
        }
        // Once annoyed, the squad keeps quiet a while before the next one.
        assert_eq!(run(&mut clicks, 2.0, 8), [0u32; 0], "inside the quiet spell");
        assert_eq!(run(&mut clicks, 10.0, 8), [8]);
    }

    /// Every `VoiceTriggerEvent` variant routes, for every army, to that army's right
    /// line; another player's events stay silent.
    #[test]
    fn m38_every_voice_trigger_routes_to_its_line_for_all_armies() {
        use TriggerKind as T;
        use TriggerVoice as V;
        use VoiceLine as L;
        use poz2_sim::VoiceTriggerEvent as E;
        for army in ARMIES {
            let mut w = m31_world();
            w.players[0].faction = army;
            let inf = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
            let tank = w.spawn_squad(0, SquadRole::LightTank).unwrap();
            let eng = w.spawn_squad(0, SquadRole::Pioneer).unwrap();
            let enemy = w.spawn_squad(1, SquadRole::LineInfantry).unwrap();
            let team_weapons: Vec<(SquadRole, u32)> =
                [SquadRole::MachineGun, SquadRole::AtGun, SquadRole::Mortar]
                    .into_iter()
                    .map(|role| (role, w.spawn_squad(0, role).unwrap()))
                    .collect();
            put(&mut w, inf, 10.0, 10.0);
            put(&mut w, tank, 20.0, 10.0);
            put(&mut w, eng, 30.0, 10.0);
            put(&mut w, enemy, 80.0, 80.0);
            for (i, (_, id)) in team_weapons.iter().enumerate() {
                put(&mut w, *id, 60.0 + 5.0 * i as f32, 40.0);
            }
            let team = w.players[0].team;
            let inf_cast = squad_speaker(&w, &w.squads[&inf]).unwrap();
            let crew = squad_speaker(&w, &w.squads[&tank]).unwrap();
            let sapper = squad_speaker(&w, &w.squads[&eng]).unwrap();
            assert_eq!(inf_cast.faction(), army);
            assert!(crew.is_crew() && crew.faction() == army, "{crew:?}");
            let r = |ev: E| m38_trigger_route(&w, &ev, 0);
            let voice = |ev: E| r(ev).and_then(|x| x.voice);
            assert_eq!(
                voice(E::GrenadeIncoming {
                    team,
                    target_squad: inf,
                    x: 10.0,
                    z: 10.0,
                    is_satchel: false
                }),
                Some(V::Voice(inf_cast, L::Grenade))
            );
            let lost = r(E::ModelLost {
                squad_id: inf,
                team,
                owner: 0,
                x: 10.0,
                z: 10.0,
            })
            .unwrap();
            assert_eq!(lost.voice, Some(V::Voice(inf_cast, L::ManDown)));
            assert_eq!(lost.alt, Some(V::Casualty(army)));
            assert_eq!(
                voice(E::SquadWiped {
                    team,
                    owner: 0,
                    display_name: "x".into(),
                    role: SquadRole::LightTank,
                    x: 0.0,
                    z: 0.0
                }),
                Some(V::Intel(army, IntelLine::LostTank))
            );
            assert_eq!(
                voice(E::SquadWiped {
                    team,
                    owner: 0,
                    display_name: "x".into(),
                    role: SquadRole::MachineGun,
                    x: 0.0,
                    z: 0.0
                }),
                Some(V::Intel(army, IntelLine::LostMg))
            );
            assert_eq!(
                voice(E::SquadWiped {
                    team,
                    owner: 0,
                    display_name: "x".into(),
                    role: SquadRole::LineInfantry,
                    x: 0.0,
                    z: 0.0
                }),
                Some(V::Intel(army, IntelLine::LostInfantry))
            );
            // Each loss names its own kind: never an AT gun for a mortar, nor a
            // heavy tank for a scout car.
            for (role, name, line) in [
                (SquadRole::Mortar, "x", IntelLine::LostMortar),
                (SquadRole::AtGun, "x", IntelLine::LostAtGun),
                (
                    SquadRole::ScoutVehicle,
                    "M20 Utility Car",
                    IntelLine::LostLightVehicle,
                ),
                (
                    SquadRole::Halftrack,
                    "SdKfz 251",
                    IntelLine::LostLightVehicle,
                ),
                (SquadRole::LightTank, "Tiger", IntelLine::LostHeavyTank),
                (
                    SquadRole::TankDestroyer,
                    "IS-2 Heavy Tank",
                    IntelLine::LostHeavyTank,
                ),
                (
                    SquadRole::LightTank,
                    "T-34/76 Medium Tank",
                    IntelLine::LostTank,
                ),
                (SquadRole::Sniper, "Sniper", IntelLine::LostInfantry),
            ] {
                assert_eq!(
                    voice(E::SquadWiped {
                        team,
                        owner: 0,
                        display_name: name.into(),
                        role,
                        x: 0.0,
                        z: 0.0
                    }),
                    Some(V::Intel(army, line)),
                    "{army:?} {role:?} {name}"
                );
            }
            assert_eq!(
                voice(E::VetGained {
                    squad_id: inf,
                    team,
                    owner: 0,
                    level: 1,
                    x: 0.0,
                    z: 0.0
                }),
                Some(V::Voice(inf_cast, L::Vet))
            );
            assert_eq!(
                voice(E::CaptureComplete {
                    team,
                    point_id: 0,
                    x: 12.0,
                    z: 10.0
                }),
                Some(V::Voice(inf_cast, L::Capture))
            );
            assert_eq!(
                voice(E::CaptureComplete {
                    team,
                    point_id: 0,
                    x: 300.0,
                    z: 300.0
                }),
                None
            );
            assert_eq!(
                voice(E::BuildingComplete {
                    owner: 0,
                    team,
                    kind: BuildingKind::BaseBunker,
                    x: 31.0,
                    z: 10.0
                }),
                Some(V::Voice(sapper, L::BuildDone))
            );
            let upg = r(E::UpgradeComplete {
                squad_id: inf,
                owner: 0,
                team,
                upgrade_name: "lmg".into(),
                x: 0.0,
                z: 0.0,
            })
            .unwrap();
            assert_eq!(
                upg.voice,
                Some(V::Voice(inf_cast, L::UpgradeKit(UpgradeKit::Lmg)))
            );
            assert_eq!(upg.chime, Some(Fx::UiUpgrade));
            // An upgrade retail names no kit line for takes the generic line, and a
            // mine sweeper never borrows the flamethrower's.
            for (name, line) in [
                ("command_hq_upgrade", L::Upgrade),
                (
                    "sappers_minesweeper_upgrade_mp",
                    L::UpgradeKit(UpgradeKit::MineSweeper),
                ),
                (
                    "re_minesweeper_upgrade_mp",
                    L::UpgradeKit(UpgradeKit::MineSweeper),
                ),
                (
                    "flamethrower_roks3_mp",
                    L::UpgradeKit(UpgradeKit::Flamethrower),
                ),
                (
                    "guard_dp-28_lmg_package_mp",
                    L::UpgradeKit(UpgradeKit::Dp28),
                ),
                ("conscript_ptrs_package", L::UpgradeKit(UpgradeKit::Ptrs)),
                ("ppsh41_assault_package_mp", L::UpgradeKit(UpgradeKit::Ppsh)),
                ("bar_upgrade_mp", L::UpgradeKit(UpgradeKit::Lmg)),
            ] {
                let u = r(E::UpgradeComplete {
                    squad_id: eng,
                    owner: 0,
                    team,
                    upgrade_name: name.into(),
                    x: 0.0,
                    z: 0.0,
                })
                .unwrap();
                assert_eq!(u.voice, Some(V::Voice(sapper, line)), "{army:?} {name}");
            }
            for (crit, line) in [
                (poz2_sim::VehicleCritical::EngineDamaged, L::DamagedEngine),
                (poz2_sim::VehicleCritical::EngineDestroyed, L::DamagedEngine),
                (poz2_sim::VehicleCritical::MainGunDestroyed, L::DamagedGun),
                (poz2_sim::VehicleCritical::OpticsDamaged, L::DamagedOptics),
                (poz2_sim::VehicleCritical::CrewShocked, L::DamagedCrew),
                (poz2_sim::VehicleCritical::Abandoned, L::Abandon),
            ] {
                assert_eq!(
                    voice(E::VehicleCritical {
                        squad_id: tank,
                        owner: 0,
                        team,
                        critical: crit,
                        x: 0.0,
                        z: 0.0
                    }),
                    Some(V::Voice(crew, line)),
                    "{army:?} {crit:?}"
                );
            }
            assert_eq!(
                voice(E::RepairStarted {
                    squad_id: tank,
                    owner: 0,
                    team,
                    x: 0.0,
                    z: 0.0
                }),
                Some(V::Voice(m38_engineer_speaker(army), L::Repairing))
            );
            let done = r(E::RepairComplete {
                squad_id: tank,
                owner: 0,
                team,
                x: 0.0,
                z: 0.0,
            })
            .unwrap();
            assert_eq!(
                done.voice,
                Some(V::Voice(m38_engineer_speaker(army), L::RepairDone))
            );
            assert_eq!(done.alt, Some(V::Voice(crew, L::Select)));
            assert_eq!(
                voice(E::EnemySpotted {
                    spotter_id: inf,
                    spotter_team: team,
                    target_role: SquadRole::LightTank,
                    target_is_heavy: true,
                    x: 0.0,
                    z: 0.0
                }),
                Some(V::Voice(inf_cast, L::SpotArmor))
            );
            assert_eq!(
                r(E::EnemySpotted {
                    spotter_id: inf,
                    spotter_team: team,
                    target_role: SquadRole::LineInfantry,
                    target_is_heavy: false,
                    x: 0.0,
                    z: 0.0
                }),
                None
            );
            assert_eq!(
                voice(E::EnemyKilled {
                    killer_id: tank,
                    killer_team: team,
                    victim_role: SquadRole::LightTank,
                    victim_is_vehicle: true,
                    x: 0.0,
                    z: 0.0
                }),
                Some(V::Voice(crew, L::KillVehicle))
            );
            assert_eq!(
                voice(E::EnemyKilled {
                    killer_id: tank,
                    killer_team: team,
                    victim_role: SquadRole::Halftrack,
                    victim_is_vehicle: true,
                    x: 0.0,
                    z: 0.0
                }),
                Some(V::Voice(crew, L::KillHalftrack))
            );
            assert_eq!(
                voice(E::EnemyKilled {
                    killer_id: inf,
                    killer_team: team,
                    victim_role: SquadRole::LineInfantry,
                    victim_is_vehicle: false,
                    x: 0.0,
                    z: 0.0
                }),
                Some(V::Voice(inf_cast, L::KillInfantry))
            );
            assert_eq!(
                voice(E::GarrisonEnter {
                    squad_id: inf,
                    owner: 0,
                    x: 0.0,
                    z: 0.0
                }),
                Some(V::Voice(inf_cast, L::GarrisonIn))
            );
            assert_eq!(
                voice(E::GarrisonExit {
                    squad_id: inf,
                    owner: 0,
                    x: 0.0,
                    z: 0.0
                }),
                Some(V::Voice(inf_cast, L::GarrisonOut))
            );
            let cap = r(E::WeaponCaptured {
                squad_id: inf,
                owner: 0,
                x: 0.0,
                z: 0.0,
            })
            .unwrap();
            assert_eq!(cap.voice, Some(V::Voice(inf_cast, L::PickupWeapon)));
            assert_eq!(cap.chime, Some(Fx::UiPickup));
            // A recrewed vehicle is called by the infantry who took it, not its crew.
            let took = r(E::WeaponCaptured {
                squad_id: tank,
                owner: 0,
                x: 0.0,
                z: 0.0,
            })
            .unwrap();
            assert_eq!(
                took.voice,
                Some(V::Voice(m38_base_speaker(army, false), L::RecrewVehicle))
            );
            for (&(role, tw), line) in
                team_weapons
                    .iter()
                    .zip([L::CrewMg, L::CrewAtGun, L::CrewMortar])
            {
                let route = r(E::WeaponCaptured {
                    squad_id: tw,
                    owner: 0,
                    x: 0.0,
                    z: 0.0,
                })
                .unwrap();
                assert_eq!(
                    route.voice,
                    Some(V::Voice(squad_speaker(&w, &w.squads[&tw]).unwrap(), line)),
                    "{army:?} {role:?}"
                );
            }
            let pop = r(E::ResourceDenied {
                owner: 0,
                kind: poz2_sim::ResourceDeniedKind::Popcap,
            })
            .unwrap();
            assert_eq!(
                (pop.kind, pop.voice),
                (T::Popcap, Some(V::Intel(army, IntelLine::Popcap)))
            );
            for kind in [
                poz2_sim::ResourceDeniedKind::Manpower,
                poz2_sim::ResourceDeniedKind::Munitions,
                poz2_sim::ResourceDeniedKind::Fuel,
            ] {
                let d = r(E::ResourceDenied { owner: 0, kind }).unwrap();
                assert_eq!(
                    (d.kind, d.voice, d.chime),
                    (T::ResourceDenied, None, Some(Fx::UiDenied))
                );
            }
            // Another player's squads, and enemy kills, are not ours to hear.
            assert_eq!(
                r(E::VetGained {
                    squad_id: enemy,
                    team: 1,
                    owner: 1,
                    level: 1,
                    x: 0.0,
                    z: 0.0
                }),
                None
            );
            assert_eq!(
                r(E::GrenadeIncoming {
                    team: 1,
                    target_squad: enemy,
                    x: 0.0,
                    z: 0.0,
                    is_satchel: false
                }),
                None
            );
            assert_eq!(
                r(E::EnemyKilled {
                    killer_id: enemy,
                    killer_team: 1,
                    victim_role: SquadRole::LineInfantry,
                    victim_is_vehicle: false,
                    x: 0.0,
                    z: 0.0
                }),
                None
            );
            assert_eq!(
                r(E::ResourceDenied {
                    owner: 1,
                    kind: poz2_sim::ResourceDeniedKind::Popcap
                }),
                None
            );
        }
    }

    /// Every army's armour gets a weight-class engine (light wheeled, half-track or
    /// armoured car, light, medium and heavy tank), and infantry none.
    #[test]
    fn m38_vehicles_pick_their_own_engine_class() {
        use EngineClass as C;
        use EngineSound as E;
        use SquadRole as R;
        let cases: &[(Faction, R, &str, E, C)] = &[
            (
                Faction::UsForces,
                R::ScoutVehicle,
                "dodge_wc51_squad_mp",
                E::DodgeWc51,
                C::LightWheeled,
            ),
            (
                Faction::Okw,
                R::ScoutVehicle,
                "kubelwagen_squad_mp",
                E::SmallGas,
                C::LightWheeled,
            ),
            (
                Faction::Wehrmacht,
                R::Halftrack,
                "sdkfz_251_halftrack_squad_mp",
                E::GasV6V8,
                C::HalftrackArmoredCar,
            ),
            (
                Faction::Okw,
                R::ScoutVehicle,
                "armored_car_sdkfz_234_squad_mp",
                E::Puma,
                C::HalftrackArmoredCar,
            ),
            (
                Faction::UsForces,
                R::ScoutVehicle,
                "m8_greyhound_squad_mp",
                E::Greyhound,
                C::HalftrackArmoredCar,
            ),
            (
                Faction::British,
                R::Halftrack,
                "universal_carrier_squad_mp",
                E::BrenCarrier,
                C::HalftrackArmoredCar,
            ),
            (
                Faction::British,
                R::ScoutVehicle,
                "aec_armoured_car_squad_mp",
                E::Aec,
                C::HalftrackArmoredCar,
            ),
            (
                Faction::Soviet,
                R::ScoutVehicle,
                "m3a1_scout_car_squad_mp",
                E::SovietV6,
                C::HalftrackArmoredCar,
            ),
            (
                Faction::Soviet,
                R::LightTank,
                "t-70m_mp",
                E::T70TwinGas,
                C::LightTank,
            ),
            (
                Faction::UsForces,
                R::LightTank,
                "m5a1_stuart_squad_mp",
                E::Stuart,
                C::LightTank,
            ),
            (
                Faction::Okw,
                R::LightTank,
                "panzer_ii_luchs_squad_mp",
                E::Luchs,
                C::LightTank,
            ),
            (
                Faction::Soviet,
                R::LightTank,
                "t_34_76_squad_mp",
                E::T34Diesel,
                C::MediumTank,
            ),
            (
                Faction::Wehrmacht,
                R::LightTank,
                "panzer_iv_squad_mp",
                E::GermanV12,
                C::MediumTank,
            ),
            (
                Faction::Okw,
                R::LightTank,
                "panther_ausf_g_squad_mp",
                E::OkwV12,
                C::MediumTank,
            ),
            (
                Faction::UsForces,
                R::LightTank,
                "m4a3_sherman_squad_mp",
                E::Sherman,
                C::MediumTank,
            ),
            (
                Faction::British,
                R::LightTank,
                "cromwell_mk4_75mm_squad_mp",
                E::Cromwell,
                C::MediumTank,
            ),
            (
                Faction::Soviet,
                R::LightTank,
                "kv-1_mp",
                E::HeavyDiesel,
                C::HeavyTank,
            ),
            (
                Faction::Wehrmacht,
                R::LightTank,
                "tiger_squad_mp",
                E::HeavyGas,
                C::HeavyTank,
            ),
            (
                Faction::Okw,
                R::LightTank,
                "king_tiger_squad_mp",
                E::KingTiger,
                C::HeavyTank,
            ),
            (
                Faction::British,
                R::LightTank,
                "churchill_default_squad_mp",
                E::Churchill,
                C::HeavyTank,
            ),
            (
                Faction::UsForces,
                R::LightTank,
                "m26_pershing_squad_mp",
                E::UsDiesel,
                C::HeavyTank,
            ),
        ];
        for (faction, role, stem, engine, class) in cases {
            assert_eq!(
                vehicle_engine(*faction, *role, stem, ""),
                Some((*engine, *class)),
                "{faction:?} {stem}"
            );
        }
        let classes: HashSet<EngineClass> = cases.iter().map(|c| c.4).collect();
        assert_eq!(classes.len(), EngineClass::ALL.len());
        for faction in ARMIES {
            assert_eq!(vehicle_engine(faction, R::LineInfantry, "", ""), None);
            for role in [
                R::ScoutVehicle,
                R::Halftrack,
                R::LightTank,
                R::TankDestroyer,
                R::AssaultGun,
            ] {
                assert!(
                    vehicle_engine(faction, role, "", "").is_some(),
                    "{faction:?} {role:?}"
                );
            }
        }
    }

    /// The voice lines a retail clip name lands in (no archive needed).
    fn voice_lines_for(name: &str) -> Vec<(Speaker, VoiceLine)> {
        let speakers = speakers_by_clip_code();
        let mut keys = Vec::new();
        m38_keys_for_path(
            &format!("data/sound/wav/speech/gameplay/test/{name}.smf"),
            &speakers,
            &mut keys,
        );
        keys.into_iter()
            .filter_map(|k| match k {
                M38Key::Voice(s, l) => Some((s, l)),
                _ => None,
            })
            .collect()
    }

    /// JD's playtest: a Soviet engineer said "Mines planted!" when a building finished.
    /// Retail `bdc_` ("build complete") names its object in the next token, and the
    /// bare-prefix match kept whichever came first in archive order. Every object
    /// clip (mines, wire, sandbags, emplacements, caches) stays out of the building
    /// line, as do the other object-specific lines (upgrade kits, recrews of a named
    /// vehicle, a single damage kind standing in for "we're hit").
    #[test]
    fn object_specific_speech_never_lands_in_a_generic_line() {
        use Speaker as S;
        use VoiceLine as L;
        // The clips that played (archive names), each with its transcript.
        for (name, said) in [
            ("sb_eng_bdc_geatge_lt_s_11042559", "Mines planted!"),
            (
                "xb_pio_bdc_geamge_lt_s_11043588",
                "Anti-tank mines in place!",
            ),
            (
                "cb_eng_bdc_ge17ge_lt_s_11086139",
                "17-pounder ready for use.",
            ),
            (
                "xb_pio_bdc_gemige_nt_s_11043590",
                "Anti-personnel mines planted!",
            ),
            ("wb_pio_bdc_gemige_nt_s_11069778", "AP mines down."),
            (
                "ab_eng_bdc_gemige_nt_s_11070142",
                "Work's finished. (mines)",
            ),
            ("ab_ret_bdc_gebwge_nt_s_11069567", "Wire up."),
            ("sb_eng_bdc_gefuge_nt_s_11042557", "Fuel depot done!"),
            ("xb_pio_bdc_gebkge_nt_s_11029024", "Bunker complete!"),
            (
                "sb_eng_bdc_ges4ge_nt_m_11023759",
                "Heavy vehicle production can now begin.",
            ),
            // The in-combat take of the right line: "Task complete! In contact!"
            (
                "ab_eng_bdc_gegege_lt_s_11057993",
                "Task complete! In contact!",
            ),
        ] {
            assert!(
                !voice_lines_for(name)
                    .iter()
                    .any(|(_, l)| *l == L::BuildDone),
                "{name} ({said}) is not a building-complete line"
            );
        }
        for (name, cast) in [
            ("sb_eng_bdc_gegege_nt_s_11023992", S::SbEngineer),
            ("xb_pio_bdc_gegege_nt_s_11028936", S::XbPioneer),
            ("ab_eng_bdc_gegege_nt_s_11058070", S::AbEngineer),
            ("ab_ret_bdc_gegege_nt_s_11069565", S::AbRearEchelon),
            ("wb_pio_bdc_gegege_nt_s_11058367", S::WbPioneer),
            ("cb_eng_bdc_gegege_nt_s_11086123", S::CbSapper),
        ] {
            assert_eq!(voice_lines_for(name), [(cast, L::BuildDone)], "{name}");
        }
        // Upgrade kits: the flamethrower line is only ever the flamethrower's.
        assert_eq!(
            voice_lines_for("sb_eng_upc_fltgen_nt_s_1"),
            [(S::SbEngineer, L::UpgradeKit(UpgradeKit::Flamethrower))]
        );
        assert_eq!(
            voice_lines_for("xb_pio_upc_mnsgen_nt_s_1"),
            [(S::XbPioneer, L::UpgradeKit(UpgradeKit::MineSweeper))]
        );
        assert_eq!(
            voice_lines_for("xb_gre_upc_gengen_nt_s_1"),
            [(S::XbGrenadier, L::Upgrade)]
        );
        // Weapon captures: three events, three lines.
        assert_eq!(
            voice_lines_for("cb_eng_rcv_genarm_nt_s_1"),
            [],
            "a named-armour recrew is not the generic recrew"
        );
        assert_eq!(
            voice_lines_for("cb_eng_rcv_gengen_nt_s_1"),
            [(S::CbSapper, L::RecrewVehicle)]
        );
        assert_eq!(
            voice_lines_for("ab_r1s_pwp_genge0_nt_s_1"),
            [(S::AbRiflemen, L::PickupWeapon)]
        );
        assert_eq!(
            voice_lines_for("ab_r1s_mcw_genant_nt_s_1"),
            [(S::AbRiflemen, L::CrewAtGun)]
        );
        // Damage: one kind of damage never stands in for "we're hit".
        assert_eq!(
            voice_lines_for("sb_htk_vhd_geend2_lt_s_1"),
            [(S::SbHeavyCrew, L::DamagedEngine)]
        );
        assert_eq!(
            voice_lines_for("cb_mtk_vhd_gegege_lt_s_1"),
            [(S::CbMediumCrew, L::Damaged)]
        );
        assert_eq!(
            voice_lines_for("xb_mtk_vhd_geg1d1_lt_s_11043268"),
            [],
            "\"Gunner wounded!\" is not the main gun destroyed"
        );
        assert_eq!(
            voice_lines_for("xb_mtk_vhd_geg1d3_lt_s_11043273"),
            [(S::XbMediumCrew, L::DamagedGun)]
        );
        assert_eq!(
            voice_lines_for("sb_mtk_vhd_gelod3_lt_s_11043226"),
            [(S::SbT34Crew, L::DamagedOptics)]
        );
        assert_eq!(
            voice_lines_for("xb_htk_vhd_gegmd2_lt_s_11043254"),
            [(S::XbHeavyCrew, L::DamagedCrew)]
        );
        // Sightings: "Enemy armour!", not the attack order's reply.
        assert_eq!(
            voice_lines_for("ab_rng_atk_gear00_lt_s_11083055"),
            [(S::AbRanger, L::EngageArmor)]
        );
        assert_eq!(
            voice_lines_for("ab_cpt_ufw_gear00_lt_s_11059715"),
            [(S::AbCaptain, L::SpotArmor)]
        );
        // Vehicle kills: a half-track's line is the half-track's alone.
        assert_eq!(
            voice_lines_for("ab_par_tgd_genhft_lt_s_11063491"),
            [(S::AbParatrooper, L::KillHalftrack)]
        );
        assert_eq!(voice_lines_for("xb_ant_tgd_genhtk_lt_s_1"), []);
        for kit in UpgradeKit::ALL {
            assert!(VoiceLine::ALL.contains(&L::UpgradeKit(kit)), "{kit:?}");
        }
        // The pool's tag list must hold every clip to its own event.
        for s in Speaker::ALL {
            for line in VoiceLine::ALL {
                let (Some(tags), Some(event)) = (line.tags(s), line.event_tag()) else {
                    continue;
                };
                for t in tags {
                    assert!(t.starts_with(event), "{s:?} {line:?}: {t} is not {event}");
                }
            }
        }
    }

    /// Path tokens of mines, demolitions, explosives, traps and field defences, which no
    /// building, upgrade, capture or combat line may carry.
    fn mine_or_defence_clip(name: &str) -> bool {
        const BAD: &[&str] = &[
            "mine", "_gemi", "_geat", "_geam", "_mns", "_swp", "demo", "explos", "booby", "trap",
            "satchel", "_gebw", "_gesb", "_gett", "_gets", "_getr",
        ];
        BAD.iter().any(|t| name.contains(t))
    }

    /// Live archives, every speech pool of every cast of all five armies: each clip is
    /// its own cast's file, carries one of its line's tags and its event's retail tag,
    /// and only the mine-sweeper kit may name mines. Every army's engineers say a
    /// real "building complete" line, and the in-combat takes stay out of it.
    #[test]
    fn m38_speech_pools_hold_only_their_own_event_from_live_archives() {
        let Some(vfs) = retail_vfs() else {
            eprintln!("skipping: CoH2 install not found");
            return;
        };
        let all_smf: Vec<String> = vfs
            .iter()
            .filter(|e| e.vfs_path.ends_with(".smf"))
            .map(|e| e.vfs_path.clone())
            .collect();
        let pools = RawM38Pools::load(&vfs, &all_smf);
        let mut checked = 0;
        for (key, paths) in &pools.paths {
            let M38Key::Voice(s, line) = *key else {
                continue;
            };
            let tags = line
                .tags(s)
                .unwrap_or_else(|| panic!("{key:?} has no tags"));
            for p in paths {
                let name = p.rsplit('/').next().unwrap();
                let rest = name
                    .strip_prefix(&format!("{}_", s.clip_code()))
                    .unwrap_or_else(|| panic!("{key:?}: {p}"));
                assert!(tags.iter().any(|t| rest.starts_with(t)), "{key:?}: {p}");
                if let Some(event) = line.event_tag() {
                    assert!(rest.starts_with(event), "{key:?}: {p}");
                }
                if line != VoiceLine::UpgradeKit(UpgradeKit::MineSweeper) {
                    assert!(!mine_or_defence_clip(rest), "{key:?}: {p}");
                }
                checked += 1;
            }
        }
        for (key, paths) in &pools.paths {
            let M38Key::Intel(f, line) = *key else {
                continue;
            };
            for p in paths {
                let name = p.rsplit('/').next().unwrap();
                let rest = name
                    .strip_prefix(&format!("{}_", intel_code(f)))
                    .unwrap_or_else(|| panic!("{key:?}: {p}"));
                assert!(
                    line.tags().iter().any(|t| rest.starts_with(t)),
                    "{key:?}: {p}"
                );
                checked += 1;
            }
        }
        for paths in pools.paths.values() {
            for p in paths {
                assert!(
                    !MISFILED_SPEECH.iter().any(|m| p.contains(m)),
                    "misfiled take kept: {p}"
                );
            }
        }
        let mut builders = 0;
        for army in ARMIES {
            let cast: Vec<Speaker> = Speaker::ALL
                .into_iter()
                .filter(|s| s.faction() == army && s.is_engineer())
                .collect();
            assert!(cast.contains(&m38_engineer_speaker(army)), "{army:?}");
            for s in cast {
                let built = &pools.paths[&M38Key::Voice(s, VoiceLine::BuildDone)];
                assert_eq!(built.len(), 2, "{s:?}: {built:?}");
                for p in built {
                    assert!(p.contains("_bdc_gegege_nt_"), "{s:?}: {p}");
                }
                builders += 1;
            }
            // The routed line: a finished base building.
            let keys = m38_voice_keys(m38_engineer_speaker(army), VoiceLine::BuildDone);
            assert!(
                keys.iter()
                    .any(|k| pools.paths.get(k).is_some_and(|p| !p.is_empty())),
                "{army:?}"
            );
        }
        assert_eq!(builders, 6, "six building casts");
        eprintln!("M38 speech audit: {checked} clips in their own event pools");
        assert!(checked > 700, "{checked}");
    }

    /// Live archives: every new M38 bank loads real `.smf` clips. Every cast's select and
    /// move lines are its own army's files, every trigger line resolves for all five
    /// armies, every weapon stem the tests name plays a non-empty bank, and every engine
    /// and foley bank is there.
    #[test]
    fn m38_retail_banks_load_for_all_five_armies() {
        let Some(vfs) = retail_vfs() else {
            eprintln!("skipping: CoH2 install not found");
            return;
        };
        let mut pre = PreloadedAudioBank::load(&vfs);
        let pools = &pre.pools.m38;
        let total = pools.clip_count();
        for (key, clips) in &pools.clips {
            for c in clips {
                assert!(
                    c.len() > 64 && (c.starts_with(b"RIFF") || c.starts_with(b"OggS")),
                    "{key:?}: not a decoded clip"
                );
            }
        }
        // No cross-army leak: every voice clip is its own cast's file.
        for (key, paths) in &pools.paths {
            match key {
                M38Key::Voice(s, _) => {
                    for p in paths {
                        let name = p.rsplit('/').next().unwrap();
                        assert!(name.starts_with(&format!("{}_", s.clip_code())), "{key:?}: {p}");
                        assert!(gameplay_speech_path(p), "{p}");
                    }
                }
                M38Key::Intel(f, _) => {
                    for p in paths {
                        let name = p.rsplit('/').next().unwrap();
                        assert!(name.starts_with(intel_code(*f)), "{key:?}: {p}");
                    }
                }
                M38Key::Casualty(f) => {
                    for p in paths {
                        let name = p.rsplit('/').next().unwrap();
                        assert_eq!(race_faction(name), Some(*f), "{p}");
                        assert!(name.contains("_cas_"), "{p}");
                    }
                }
                _ => {}
            }
        }
        let has = |key: M38Key| pools.clips.get(&key).is_some_and(|c| !c.is_empty());
        let resolves = |s: Speaker, l: VoiceLine| m38_voice_keys(s, l).into_iter().any(has);
        let mut voices = 0;
        for s in Speaker::ALL {
            assert!(has(M38Key::Voice(s, VoiceLine::Select)), "{s:?} select");
            assert!(has(M38Key::Voice(s, VoiceLine::Order)), "{s:?} move");
            assert!(resolves(s, VoiceLine::Annoyed), "{s:?} annoyed");
            voices += VoiceLine::ALL
                .iter()
                .filter(|l| has(M38Key::Voice(s, **l)))
                .count();
        }
        // Retail records some lines for only part of an army's cast (no veterancy line for
        // Soviet conscripts or Soviet crews, for one): every line of the trigger matrix
        // must be carried by at least one cast of the right kind in every army, and each
        // cast's own gaps are listed (those triggers stay silent for that cast).
        let infantry_lines = [
            VoiceLine::Grenade,
            VoiceLine::ManDown,
            VoiceLine::Vet,
            VoiceLine::Upgrade,
            VoiceLine::Capture,
            VoiceLine::KillInfantry,
            VoiceLine::KillVehicle,
            VoiceLine::SpotArmor,
            VoiceLine::GarrisonIn,
            VoiceLine::GarrisonOut,
            VoiceLine::PickupWeapon,
            VoiceLine::CrewWeapon,
            VoiceLine::CrewAtGun,
            VoiceLine::CrewMg,
            VoiceLine::CrewMortar,
            VoiceLine::RecrewVehicle,
        ];
        // "Repairs done" (`abc_rpr`, else "task complete" `akn_cpl`): the Soviet and
        // Wehrmacht engineers record neither, so the repaired crew answers instead (the
        // route's `alt`, checked below).
        let engineer_lines = [VoiceLine::BuildDone, VoiceLine::Repairing];
        for army in [Faction::UsForces, Faction::Okw, Faction::British] {
            assert!(
                resolves(m38_engineer_speaker(army), VoiceLine::RepairDone),
                "{army:?}"
            );
        }
        let crew_lines = [
            VoiceLine::DamagedEngine,
            VoiceLine::DamagedGun,
            VoiceLine::DamagedOptics,
            VoiceLine::DamagedCrew,
            VoiceLine::Abandon,
            VoiceLine::KillInfantry,
            VoiceLine::KillVehicle,
            VoiceLine::SpotArmor,
            VoiceLine::Vet,
        ];
        let mut gaps = Vec::new();
        let mut army_gaps: Vec<String> = Vec::new();
        for army in ARMIES {
            let cast: Vec<Speaker> = Speaker::ALL
                .into_iter()
                .filter(|s| s.faction() == army)
                .collect();
            let groups: [(&str, Vec<Speaker>, &[VoiceLine]); 3] = [
                (
                    "infantry",
                    cast.iter().copied().filter(|s| !s.is_crew()).collect(),
                    &infantry_lines,
                ),
                (
                    "engineers",
                    cast.iter().copied().filter(|s| s.is_engineer()).collect(),
                    &engineer_lines,
                ),
                (
                    "crews",
                    cast.iter().copied().filter(|s| s.is_crew()).collect(),
                    &crew_lines,
                ),
            ];
            for (kind, speakers, lines) in groups {
                assert!(!speakers.is_empty(), "{army:?} has no {kind}");
                for line in lines {
                    // Retail's British record no "man down" line at all.
                    if *line == VoiceLine::ManDown && army == Faction::British {
                        assert!(!speakers.iter().any(|s| resolves(*s, *line)));
                        continue;
                    }
                    if !speakers.iter().any(|s| resolves(*s, *line)) {
                        army_gaps.push(format!("{army:?} {kind} {line:?}"));
                    }
                    for s in &speakers {
                        if !resolves(*s, *line) {
                            gaps.push(format!("{s:?}/{line:?}"));
                        }
                    }
                }
            }
            // Every loss resolves through the army's own fallback chain, and the
            // announcer of every army records these lines itself.
            for line in IntelLine::ALL {
                let mut l = Some(line);
                let mut found = false;
                while let Some(cur) = l {
                    found |= has(M38Key::Intel(army, cur));
                    l = cur.fallback();
                }
                assert!(found, "{army:?} intel {line:?}");
            }
            for line in [
                IntelLine::LostInfantry,
                IntelLine::LostAtGun,
                IntelLine::Popcap,
            ] {
                assert!(has(M38Key::Intel(army, line)), "{army:?} intel {line:?}");
            }
            // Retail's British record no "medic" line either: their losses stay silent.
            assert_eq!(
                has(M38Key::Casualty(army)),
                army != Faction::British,
                "{army:?} medic"
            );
        }
        eprintln!("M38 cast gaps (silent by retail data): {}", gaps.join(", "));
        // The only lines no cast of an army records: Soviet crews never speak of
        // veterancy, and US and OKW infantry call their losses through the generic
        // soldiers' "Medic!" chatter (the ModelLost route's `alt`).
        assert_eq!(
            army_gaps,
            [
                "Soviet crews Vet",
                "UsForces infantry ManDown",
                "Okw infantry ManDown"
            ]
        );
        for army in [Faction::UsForces, Faction::Okw] {
            assert!(
                pools.clips[&M38Key::Casualty(army)].len() >= 4,
                "{army:?} medic calls"
            );
        }
        for (sound, prefix, _) in WEAPON_PREFIXES.iter().chain(EXPLOSIVE_PREFIXES.iter()) {
            assert!(has(M38Key::Weapon(*sound)), "{sound:?} ({prefix})");
        }
        for (engine, idle, moving) in ENGINE_PREFIXES {
            assert!(has(M38Key::Engine(engine, false)), "{engine:?} idle {idle}");
            assert!(
                has(M38Key::Engine(engine, true)),
                "{engine:?} moving {moving}"
            );
        }
        for (fx, prefix, _) in FX_PREFIXES {
            assert!(has(M38Key::Fx(fx)), "{fx:?} ({prefix})");
        }
        eprintln!(
            "M38: {total} new clips ({voices} cast lines from {} casts), of {} in the bank",
            Speaker::ALL.len(),
            pre.clip_count
        );
        // Through the uploaded bank: every stem the routing test names plays real clips.
        let mut assets = Assets::<AudioSource>::default();
        let bank = AudioBank::upload(&mut pre, &mut assets);
        assert!(bank.m38.has_engines());
        let stems = [
            ("sdkfz_222_kwk38_20mm__mp", Faction::Wehrmacht),
            ("luchs_kwk38_20mm_mp", Faction::Okw),
            ("t70_m1938_45mm_mp", Faction::Soviet),
            ("t34_76mm_mp", Faction::Soviet),
            ("panzer_iv_kwk40_75mm_mp", Faction::Okw),
            ("sherman_m3_75mm_mp", Faction::UsForces),
            ("tiger_kwk36_88mm_mp", Faction::Wehrmacht),
            ("tiger_kwk43_88mm_mp", Faction::Okw),
            ("is2_d25t_122mm_mp", Faction::Soviet),
            ("isu152_ml-20s_152mm_howitzer_gun_mp", Faction::Soviet),
            ("brummbar_150mm_mp", Faction::Wehrmacht),
            ("churchill_avre_spigot_mortar_mp", Faction::British),
            ("flamethrower_roks3_mp", Faction::Soviet),
            ("churchill_flamethrower_mp", Faction::British),
            ("m9_bazooka_mp", Faction::UsForces),
            ("panzerschreck_atw_mp", Faction::Wehrmacht),
            ("piat_launcher_mp", Faction::British),
            ("riflemen_bar_30_06_light_machine_gun_mp", Faction::UsForces),
            ("tommy_bren_light_machine_gun_mp", Faction::British),
            ("guard_troop_dp-28_light_machine_gun_mp", Faction::Soviet),
            ("grenadier_mg42lmg_mp", Faction::Wehrmacht),
            ("fallschirmjager_gewehr_42_mp", Faction::Okw),
            ("jaeger_g43_rifle_mp", Faction::Wehrmacht),
            ("grenadier_mp44_smg_mp", Faction::Wehrmacht),
            ("paratrooper_m1_thompson_mp", Faction::UsForces),
            ("tommy_9mm_sten_gun_mp", Faction::British),
            ("m1919a4_30cal_mp", Faction::UsForces),
            ("guard_troop_ptrs_41_mp", Faction::Soviet),
            ("t34_76_85_coaxial_vehicle_turret_mp", Faction::Soviet),
            ("generic_mg34_coaxial_mp", Faction::Wehrmacht),
            (
                "sherman_m10_m36_m2hb_50cal_mounted_tank_mp",
                Faction::UsForces,
            ),
            ("dshk_38_pintle_mounted_tank_mp", Faction::Soviet),
            ("cromwell_coaxial_vehicle_turret_mp", Faction::British),
            ("anti_tank_grenade_mp", Faction::UsForces),
        ];
        for (stem, faction) in stems {
            let r = weapon_route_for_stem(stem, faction, "").unwrap();
            // Flames roar from a bank of their own.
            let clips = bank.flames.clips(r.sound).map_or_else(|| m38_weapon_pool(&bank, r.sound), |c| &c.bed[..]);
            assert!(!clips.is_empty(), "{stem}: {:?}", r.sound);
        }
        for army in ARMIES {
            for line in IntelLine::ALL {
                assert!(
                    !m38_intel_pool(&bank, army, line).is_empty(),
                    "{army:?} {line:?}"
                );
            }
        }
        assert!(total > 600, "{total} M38 clips");
    }

    /// A tactical bark waits for a select line; a grenade warning plays over it at the
    /// shout gain, and the same alert does not repeat inside its cooldown.
    #[test]
    fn m38_observed_triggers_play_through_the_gate() {
        let mut w = m31_world();
        let inf = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
        put(&mut w, inf, 10.0, 10.0);
        let world = w;
        let mut director = AudioDirector::default();
        let mut assets = Assets::<AudioSource>::default();
        let mut bank = empty_bank();
        let speaker = squad_speaker(&world, &world.squads[&inf]).unwrap();
        let clip = assets.add(AudioSource {
            bytes: Arc::from(vec![0u8; 8]),
        });
        for line in [VoiceLine::Grenade, VoiceLine::Vet] {
            bank.m38
                .clips
                .insert(M38Key::Voice(speaker, line), vec![clip.clone()]);
        }
        let team = world.players[0].team;
        let grenade = poz2_sim::VoiceTriggerEvent::GrenadeIncoming {
            team,
            target_squad: inf,
            x: 10.0,
            z: 10.0,
            is_satchel: false,
        };
        let vet = poz2_sim::VoiceTriggerEvent::VetGained {
            squad_id: inf,
            team,
            owner: 0,
            level: 1,
            x: 10.0,
            z: 10.0,
        };
        let speak = |director: &mut AudioDirector, events: &[poz2_sim::VoiceTriggerEvent]| {
            let routes: Vec<TriggerRoute> = events
                .iter()
                .filter_map(|e| m38_trigger_route(&world, e, 0))
                .collect();
            run_commands(|commands| {
                let mut sorted = routes.clone();
                sorted.sort_by_key(|r| std::cmp::Reverse(r.kind.priority()));
                let mut urgent_spoke = false;
                let mut tactical_spoke = false;
                for r in sorted {
                    let urgent = r.kind.urgent();
                    if (urgent && urgent_spoke) || (!urgent && (tactical_spoke || urgent_spoke)) {
                        continue;
                    }
                    if !director
                        .m38
                        .gate
                        .allows(r.kind, director.clock, director.voice_cd)
                    {
                        continue;
                    }
                    let pool = trigger_voice_pool(&bank, r.voice.unwrap());
                    let h = director.pick(pool);
                    play_one_shot(
                        commands,
                        h,
                        if urgent {
                            MIX_UNIT_SHOUT_GAIN
                        } else {
                            MIX_UNIT_ORDER_GAIN
                        },
                    );
                    let hold = director.m38.gate.spoke(r.kind, director.clock);
                    director.voice_cd = director.voice_cd.max(hold);
                    if urgent {
                        urgent_spoke = true;
                    } else {
                        tactical_spoke = true;
                    }
                }
            })
        };
        // A select line just played: the vet bark waits, the grenade warning does not,
        // and only one line speaks this tick.
        director.voice_cd = 1.0;
        director.clock = 5.0;
        let played = speak(&mut director, &[vet.clone(), grenade.clone()]);
        assert_eq!(played, vec![MIX_UNIT_SHOUT_GAIN]);
        // The same grenade a moment later is held by its cooldown.
        director.clock = 6.0;
        director.voice_cd = 0.0;
        assert!(speak(&mut director, std::slice::from_ref(&grenade)).is_empty());
        // Once the urgent hold clears, the vet bark speaks.
        director.clock = 7.0;
        assert_eq!(speak(&mut director, &[vet]), vec![MIX_UNIT_ORDER_GAIN]);
    }

    // ---- M38b soundscape -----------------------------------------------------------

    /// Every M38b bank (air, artillery, destruction, foley, ambience) loads real decoded
    /// clips from the live `Sound.sga` / `SoundHigh.sga`, each from its own retail prefix.
    #[test]
    fn m38b_soundscape_banks_load_from_live_archives() {
        let Some(vfs) = retail_vfs() else {
            eprintln!("skipping: CoH2 install not found");
            return;
        };
        let pre = PreloadedAudioBank::load(&vfs);
        let pools = &pre.pools.m38;
        let mut scape_total = 0usize;
        let mut seen = HashSet::new();
        for (scape, prefix, cap) in SCAPE_PREFIXES {
            assert!(seen.insert(scape), "{scape:?} listed twice");
            assert!(cap >= 1, "{scape:?}");
            let key = M38Key::Scape(scape);
            let clips = pools.clips.get(&key).map_or(&[][..], Vec::as_slice);
            assert!(!clips.is_empty(), "{scape:?}: no clip under {prefix}");
            assert!(clips.len() <= cap, "{scape:?}: {} > {cap}", clips.len());
            for c in clips {
                assert!(
                    c.len() > 64 && (c.starts_with(b"RIFF") || c.starts_with(b"OggS")),
                    "{scape:?}: not a decoded clip"
                );
            }
            for p in &pools.paths[&key] {
                assert!(
                    p.starts_with(&format!("data/sound/wav/{prefix}")) && p.ends_with(".smf"),
                    "{scape:?}: {p}"
                );
                assert!(!p.contains("ringout"), "{scape:?}: {p}");
            }
            scape_total += clips.len();
        }
        // The Stuka dive is the retail Jericho-trumpet run, never a plain passby.
        let dive = &pools.paths[&M38Key::Scape(Scape::StukaDive)];
        assert_eq!(dive, &["data/sound/wav/abilities/stuka_bombing/stuka_bombing_run.smf"]);
        // Walking Stuka launches are the `fire_0N` bodies, not the start or trail layers.
        for p in &pools.paths[&M38Key::Scape(Scape::WalkingStukaLaunch)] {
            assert!(!p.contains("fire_start") && !p.contains("fire_trail"), "{p}");
        }
        // Winter and temperate beds are different retail files.
        assert_ne!(
            pools.paths[&M38Key::Scape(Scape::AmbWinter)],
            pools.paths[&M38Key::Scape(Scape::AmbTemperate)]
        );
        eprintln!(
            "M38b: {scape_total} soundscape clips in {} banks; {} clips loaded in all",
            SCAPE_PREFIXES.len(),
            pre.clip_count
        );
        assert!(scape_total >= SCAPE_PREFIXES.len());
    }

    /// ambience < engines < destruction/foley < weapons/air/artillery < speech.
    #[test]
    fn m38b_mix_hierarchy_keeps_ambience_under_engines_and_air_under_speech() {
        use WeaponFamily as F;
        let quietest_idle = EngineClass::ALL
            .iter()
            .map(|c| c.gain(false))
            .fold(1.0f32, f32::min);
        let loudest_engine = EngineClass::ALL
            .iter()
            .map(|c| c.gain(true))
            .fold(MIX_ENGINE_LOOP_GAIN, f32::max);
        for biome in Biome::ALL {
            let calm = ambience_bed_gain(biome, 0.0);
            assert!((0.08..=0.14).contains(&calm), "{biome:?} {calm}");
            assert!(calm < quietest_idle, "{biome:?} bed over an idling engine");
            let loud = ambience_bed_gain(biome, 1.0);
            assert!(loud > 0.0 && loud < calm, "{biome:?} ducks under combat");
            assert_eq!(ambience_bed_gain(biome, 7.0), loud, "combat is clamped");
        }
        let foley = [MIX_SCAPE_FOLEY_GAIN, MIX_ICE_BREAK_GAIN, MIX_DESTRUCTION_GAIN];
        let weapons = [
            F::Lmg,
            F::Hmg,
            F::VehicleMg,
            F::Smg,
            F::Rifle,
            F::Sniper,
            F::AtRifle,
            F::Flame,
            F::Autocannon,
            F::Launcher,
            F::LightGun,
        ];
        let quietest_weapon = weapons.iter().map(|f| f.gain()).fold(1.0f32, f32::min);
        for g in foley {
            assert!(g > loudest_engine, "foley {g} under the engines");
            assert!(g < quietest_weapon, "foley {g} over the weapons");
        }
        let air_and_artillery = [
            MIX_AIR_FLYBY_GAIN,
            MIX_STUKA_SIREN_GAIN,
            MIX_AIR_STRAFE_GAIN,
            MIX_BOMB_WHISTLE_GAIN,
            MIX_BOMB_IMPACT_GAIN,
            MIX_FLAK_GAIN,
            MIX_PLANE_CRASH_GAIN,
            MIX_ROCKET_LAUNCH_GAIN,
            MIX_ROCKET_SCREAM_GAIN,
            MIX_HOWITZER_LAUNCH_GAIN,
            MIX_OFFMAP_BOOM_GAIN,
            MIX_SEISMIC_GAIN,
            MIX_SMOKE_POP_GAIN,
            MIX_FLARE_POP_GAIN,
            MIX_DEMO_CRACK_GAIN,
        ];
        let quietest_speech = [
            MIX_UNIT_SELECT_GAIN,
            MIX_UNIT_ORDER_GAIN,
            MIX_UNIT_SHOUT_GAIN,
            MIX_ANNOUNCER_GAIN,
            MIX_SUPPRESSION_VOICE_GAIN,
        ]
        .into_iter()
        .fold(1.0f32, f32::min);
        for g in air_and_artillery {
            assert!(g >= quietest_weapon, "{g} under the small arms");
            assert!(g > MIX_DESTRUCTION_GAIN, "{g} under the foley");
            assert!(g < quietest_speech, "{g} over speech");
            assert!(g < 1.0);
        }
        assert!(MIX_STUKA_SIREN_GAIN > MIX_AIR_FLYBY_GAIN);
        // One sound is meant to stand over all of it.
        assert!(rocket_launch_gain(Scape::WalkingStukaLaunch) > quietest_speech);
        assert!(rocket_scream_gain(Scape::WalkingStukaScream) > quietest_speech);
        assert_eq!(rocket_launch_gain(Scape::NebelLaunch), MIX_ROCKET_LAUNCH_GAIN);
        assert_eq!(rocket_scream_gain(Scape::RocketTrail), MIX_ROCKET_SCREAM_GAIN);
        assert!(MIX_DESTRUCTION_GAIN > MIX_SCAPE_FOLEY_GAIN);
    }

    #[test]
    fn m38b_planes_rockets_howitzers_and_props_route_to_their_banks() {
        use PlaneKind as P;
        assert_eq!(plane_kind(Faction::Soviet, "Stuka Dive Bombing"), P::Stuka);
        assert_eq!(plane_kind(Faction::Wehrmacht, "Close Air Support"), P::Stuka);
        assert_eq!(plane_kind(Faction::UsForces, "P-47 Rocket Strafe"), P::P47);
        assert_eq!(plane_kind(Faction::British, "Air Support"), P::Typhoon);
        assert_eq!(plane_kind(Faction::Soviet, "IL-2 Sturmovik Attack"), P::Il2);
        assert_eq!(plane_kind(Faction::Okw, "Recon Overflight"), P::Transport);
        assert_eq!(plane_kind(Faction::UsForces, "Paradrop"), P::Transport);
        assert_eq!(air_run(P::Stuka, "Stuka Dive Bombing"), AirRun::Dive);
        assert_eq!(air_run(P::P47, "P-47 Rocket Strafe"), AirRun::Strafe);
        assert_eq!(air_run(P::Il2, "IL-2 Bombing Run"), AirRun::Bomb);
        assert_eq!(air_run(P::Stuka, "Smoke Bombing Run"), AirRun::Pass);
        assert_eq!(air_run(P::Transport, "Supply Drop"), AirRun::Pass);
        assert_eq!(flyby_scape(P::Stuka), Some(Scape::StukaFlyby));
        assert_eq!(flyby_scape(P::Il2), None, "IL-2 keeps the legacy flyby pool");
        assert_eq!(strafe_scape(P::Stuka), Some(Scape::StrafeMg42));
        assert_eq!(strafe_scape(P::P47), Some(Scape::Strafe50cal));
        assert_eq!(strafe_scape(P::Typhoon), Some(Scape::Strafe20mm));
        assert_eq!(strafe_scape(P::Il2), Some(Scape::StrafeDshk));
        assert_eq!(strafe_scape(P::Transport), None);

        assert_eq!(
            rocket_launch_scape("Walking Stuka Rocket Launcher", ""),
            Some(Scape::WalkingStukaLaunch)
        );
        assert_eq!(
            rocket_launch_scape("", "sdkfz_251_wurfrahmen_40_mp"),
            Some(Scape::WalkingStukaLaunch)
        );
        assert_eq!(
            rocket_launch_scape("Nebelwerfer 42", ""),
            Some(Scape::NebelLaunch)
        );
        assert_eq!(
            rocket_launch_scape("Land Mattress Rocket Launcher", ""),
            Some(Scape::MattressLaunch)
        );
        assert_eq!(rocket_launch_scape("BM-13 Katyusha", ""), None);
        assert_eq!(rocket_launch_scape("Panzerwerfer 42", ""), None);
        assert_eq!(rocket_launch_scape("Sherman Calliope", ""), None);
        assert_eq!(
            rocket_scream_scape("Walking Stuka Rocket Launcher"),
            Scape::WalkingStukaScream
        );
        assert_eq!(rocket_scream_scape("Land Mattress"), Scape::RocketScream);
        assert_eq!(rocket_scream_scape("Nebelwerfer 42"), Scape::RocketScream);
        assert_eq!(rocket_scream_scape("BM-13 Katyusha"), Scape::RocketTrail);

        assert_eq!(
            howitzer_sound("ML-20 152mm Howitzer"),
            Some(WeaponSound::How152Ml20)
        );
        assert_eq!(
            howitzer_sound("B-4 203mm Howitzer"),
            Some(WeaponSound::How203B4)
        );
        assert_eq!(
            howitzer_sound("leFH 18 105mm Howitzer"),
            Some(WeaponSound::How105German)
        );
        assert_eq!(howitzer_sound("M7B1 Priest"), Some(WeaponSound::How105Priest));
        assert_eq!(
            howitzer_sound("25-Pounder Howitzer"),
            Some(WeaponSound::How25Pdr)
        );
        assert_eq!(howitzer_sound("ZiS-3 76mm Divisional Gun"), None);

        assert_eq!(prop_crush_scape("environment/trees/pine_01"), Scape::CrushTree);
        assert_eq!(prop_crush_scape("fence_wood_02"), Scape::CrushWood);
        assert_eq!(prop_crush_scape("brick_wall_low"), Scape::CrushBrick);
        assert_eq!(prop_crush_scape("hedge_bush_small"), Scape::CrushBrush);
        assert!(is_anti_air("Ostwind Flakpanzer", ""));
        assert!(is_anti_air("M15A1 AA Half-track", "m15a1_quad_aa_halftrack_mp"));
        assert!(!is_anti_air("Panzer IV", "panzer_iv_squad_mp"));
    }

    #[test]
    fn m38b_biome_picks_winter_urban_or_temperate() {
        assert_eq!(
            map_biome("data/scenarios/mp/2p_semois_winter/2p_semois_winter", true, 10),
            Biome::Winter
        );
        assert_eq!(
            map_biome("data/scenarios/mp/4p_another_city/4p_another_city", false, 4),
            Biome::Urban
        );
        assert_eq!(
            map_biome("data/scenarios/mp/8p_coh2_city_17_winter/x", true, 0),
            Biome::UrbanWinter
        );
        assert_eq!(
            map_biome("data/scenarios/mp/2p_bocage/bocage", false, 12),
            Biome::Temperate
        );
        assert_eq!(map_biome("anything", false, URBAN_HOUSE_COUNT), Biome::Urban);
        // M85: the Workshop map's own name.
        assert_eq!(map_biome("aod_railsandmetal", false, 6), Biome::Urban);
        assert_eq!(map_biome("anything", true, URBAN_HOUSE_COUNT), Biome::UrbanWinter);
        assert_eq!(Biome::Winter.bed(), Scape::AmbWinter);
        assert_eq!(Biome::Temperate.bed(), Scape::AmbTemperate);
        assert_eq!(Biome::Urban.bed(), Scape::AmbUrban);
        assert_eq!(Biome::UrbanWinter.bed(), Scape::AmbUrbanWinter);
        // The flat test map is a summer field, worked out once and cached.
        let w = m31_world();
        let mut st = ScapeState::default();
        assert_eq!(st.biome_for(&w), Biome::Temperate);
        assert_eq!(st.biome.as_ref().map(|b| b.0.as_str()), Some("test"));
        assert_eq!(st.biome_for(&w), Biome::Temperate);
    }

    /// Planes: a flyby when one appears, the Stuka's dive as it reaches its line, a bomb
    /// whistle per drop, a strafe from the P-47, flak near an enemy AA gun, and a crash
    /// only for a plane that vanished short of its exit. Nothing repeats.
    #[test]
    fn m38b_aircraft_spawn_dive_strafe_flak_and_shot_down_fire_once() {
        let mut w = m31_world();
        let mut st = ScapeState::default();
        let mut clock = 10.0;
        assert!(observe_soundscape(&mut st, &w, clock).is_empty(), "seeding");
        let stuka = w.launch_smoke_run(0, (0.0, 0.0), (60.0, 0.0), "Stuka Dive Bombing".into());
        let p47 = w.launch_smoke_run(0, (0.0, 40.0), (60.0, 40.0), "P-47 Rocket Strafe".into());
        clock += 0.1;
        let cues = observe_soundscape(&mut st, &w, clock);
        // Two planes in one tick: one flyby (the gate), never two stacked.
        assert_eq!(
            cues.iter()
                .filter(|c| matches!(c, ScapeCue::Flyby { .. }))
                .count(),
            1,
            "{cues:?}"
        );
        assert!(
            cues.iter()
                .any(|c| matches!(c, ScapeCue::Flyby { kind: PlaneKind::Stuka, .. }))
        );
        clock += 0.1;
        assert!(observe_soundscape(&mut st, &w, clock).is_empty(), "no repeat");
        // Both reach their aimed line.
        for a in &mut w.active_aircraft {
            a.flown_m = poz2_sim::SMOKE_PLANE_LEAD_IN_M + 1.0;
        }
        clock += 0.1;
        let cues = observe_soundscape(&mut st, &w, clock);
        assert!(cues.iter().any(|c| matches!(c, ScapeCue::Dive { .. })), "{cues:?}");
        assert!(
            cues.iter()
                .any(|c| matches!(c, ScapeCue::Strafe { kind: PlaneKind::P47, .. })),
            "{cues:?}"
        );
        clock += 0.1;
        assert!(observe_soundscape(&mut st, &w, clock).is_empty(), "the dive plays once");
        // A bomb leaves the Stuka.
        w.active_aircraft
            .iter_mut()
            .find(|a| a.id == stuka)
            .unwrap()
            .drops_done = 1;
        clock += 0.1;
        let cues = observe_soundscape(&mut st, &w, clock);
        assert!(
            matches!(cues.as_slice(), [ScapeCue::BombDrop { .. }]),
            "{cues:?}"
        );
        assert_eq!(st.bomb_marks.len(), 1, "the blast under it is marked");
        // An enemy AA gun opens up on a plane within reach.
        let enemy = w
            .players
            .iter()
            .position(|p| p.team != w.players[0].team)
            .unwrap() as u8;
        let flak = w.spawn_squad(enemy, SquadRole::Halftrack).unwrap();
        let (px, pz) = {
            let a = w.active_aircraft.iter().find(|a| a.id == p47).unwrap();
            (a.x, a.z)
        };
        put(&mut w, flak, px + 20.0, pz);
        w.squads.get_mut(&flak).unwrap().display_name = "M15A1 Quad AA Half-track".into();
        clock += 1.0;
        let cues = observe_soundscape(&mut st, &w, clock);
        assert_eq!(
            cues.iter().filter(|c| matches!(c, ScapeCue::Flak { .. })).count(),
            1,
            "{cues:?}"
        );
        clock += 0.1;
        assert!(observe_soundscape(&mut st, &w, clock).is_empty(), "flak is paced");
        // The P-47 is shot down mid-run; the Stuka finishes its path and leaves.
        let finished_len = w.active_aircraft.iter().find(|a| a.id == stuka).unwrap().path_len();
        w.active_aircraft.retain(|a| a.id != p47);
        w.active_aircraft
            .iter_mut()
            .find(|a| a.id == stuka)
            .unwrap()
            .flown_m = finished_len - 2.0;
        clock += 2.5;
        observe_soundscape(&mut st, &w, clock);
        w.active_aircraft.clear();
        clock += 0.1;
        let cues = observe_soundscape(&mut st, &w, clock);
        assert!(cues.is_empty(), "a plane that flew out is not a crash: {cues:?}");
        // Re-run the P-47 removal check on its own.
        let mut st2 = ScapeState::default();
        let mut w2 = m31_world();
        observe_soundscape(&mut st2, &w2, 0.0);
        w2.launch_smoke_run(0, (0.0, 0.0), (60.0, 0.0), "P-47 Rocket Strafe".into());
        observe_soundscape(&mut st2, &w2, 0.1);
        w2.active_aircraft.clear();
        let cues = observe_soundscape(&mut st2, &w2, 0.2);
        assert!(
            matches!(cues.as_slice(), [ScapeCue::PlaneDown { .. }]),
            "{cues:?}"
        );
    }

    /// Smoke, flares, collapses, breaches, vehicle deaths, ice, doors and vaults each
    /// cue once, through their gates, and a match restart re-learns the world silently.
    #[test]
    fn m38b_smoke_collapse_vehicle_ice_and_doors_cue_once_with_cooldowns() {
        let mut w = m31_world();
        w.world_buildings.push(poz2_sim::WorldBuilding {
            id: 900,
            entity_id: 9000,
            x: 30.0,
            z: 30.0,
            radius: 9.0,
            hp: 800.0,
            max_hp: 800.0,
            ..Default::default()
        });
        let tank = w.spawn_squad(0, SquadRole::LightTank).unwrap();
        put(&mut w, tank, 20.0, 20.0);
        let rifles = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
        put(&mut w, rifles, 12.0, 12.0);
        let mut st = ScapeState::default();
        let mut clock = 50.0;
        w.tick = 100;
        assert!(observe_soundscape(&mut st, &w, clock).is_empty(), "seeding");

        // A smoke barrage: three clouds in one tick give one pop.
        for i in 0..3 {
            w.smoke_clouds.push(poz2_sim::SmokeCloud {
                id: 70 + i,
                x: 5.0 * i as f32,
                z: 0.0,
                radius: 6.0,
                remaining_secs: 20.0,
            });
        }
        w.tick += 1;
        clock += 0.125;
        let cues = observe_soundscape(&mut st, &w, clock);
        assert_eq!(cues, vec![ScapeCue::Smoke { x: 0.0, z: 0.0 }]);
        w.tick += 1;
        clock += 0.125;
        assert!(observe_soundscape(&mut st, &w, clock).is_empty());
        // Another cloud inside the gap is held; one after it pops.
        w.smoke_clouds.push(poz2_sim::SmokeCloud {
            id: 80,
            x: 1.0,
            z: 1.0,
            radius: 6.0,
            remaining_secs: 20.0,
        });
        w.tick += 1;
        clock += 0.05;
        assert!(observe_soundscape(&mut st, &w, clock).is_empty(), "smoke gate");
        w.smoke_clouds.push(poz2_sim::SmokeCloud {
            id: 81,
            x: 2.0,
            z: 2.0,
            radius: 6.0,
            remaining_secs: 20.0,
        });
        w.tick += 1;
        clock += 1.0;
        assert_eq!(
            observe_soundscape(&mut st, &w, clock),
            vec![ScapeCue::Smoke { x: 2.0, z: 2.0 }]
        );

        // A tripwire flare: set (silent), then tripped (pop and burn), once.
        w.tripwire_flares.push(poz2_sim::TripwireFlare {
            id: 5,
            owner: 0,
            team: w.players[0].team,
            x: 8.0,
            z: 8.0,
            burning_secs: None,
            arming_secs: 0.0,
        });
        w.tick += 1;
        clock += 0.125;
        assert!(observe_soundscape(&mut st, &w, clock).is_empty());
        w.tripwire_flares[0].burning_secs = Some(10.0);
        w.tick += 1;
        clock += 0.125;
        assert_eq!(
            observe_soundscape(&mut st, &w, clock),
            vec![ScapeCue::Flare { x: 8.0, z: 8.0 }]
        );
        w.tick += 1;
        clock += 0.125;
        assert!(observe_soundscape(&mut st, &w, clock).is_empty());

        // A wall is breached, then the house comes down.
        w.world_buildings[0].breached_faces = 0b10;
        w.tick += 1;
        clock += 0.125;
        assert_eq!(
            observe_soundscape(&mut st, &w, clock),
            vec![ScapeCue::Breach { x: 30.0, z: 30.0 }]
        );
        w.world_buildings[0].destroyed = true;
        w.world_buildings[0].hp = 0.0;
        w.world_buildings[0].breached_faces = 0x1f;
        w.destroyed_props.insert(9000);
        w.tick += 1;
        clock += 0.125;
        assert_eq!(
            observe_soundscape(&mut st, &w, clock),
            vec![ScapeCue::Collapse {
                x: 30.0,
                z: 30.0,
                brick: true
            }],
            "the house's own prop id is not a second crush"
        );
        w.tick += 1;
        clock += 0.125;
        assert!(observe_soundscape(&mut st, &w, clock).is_empty());

        // The tank dies.
        w.squads.remove(&tank);
        w.tick += 1;
        clock += 0.125;
        assert_eq!(
            observe_soundscape(&mut st, &w, clock),
            vec![ScapeCue::VehicleDeath {
                x: 20.0,
                z: 20.0,
                heavy: true
            }]
        );

        // Winter ice cracks, then gives way.
        let n = 4usize;
        w.ice = Some(poz2_sim::IceGrid {
            width: n,
            height: n,
            playable_width: 8.0,
            playable_height: 8.0,
            cells: vec![poz2_sim::IceCellState::SolidIce; n * n],
            hp: vec![poz2_sim::ICE_CELL_HP; n * n],
            refreeze_secs: vec![0.0; n * n],
        });
        w.tick += 1;
        clock += 0.125;
        assert!(observe_soundscape(&mut st, &w, clock).is_empty(), "ice learned");
        w.ice.as_mut().unwrap().cells[5] = poz2_sim::IceCellState::CrackedIce;
        w.tick += 1;
        clock += 0.125;
        let (cx, cz) = w.ice.as_ref().unwrap().cell_center(1, 1);
        assert_eq!(
            observe_soundscape(&mut st, &w, clock),
            vec![ScapeCue::IceCrack { x: cx, z: cz }]
        );
        w.ice.as_mut().unwrap().cells[5] = poz2_sim::IceCellState::OpenWater;
        w.tick += 1;
        clock += 0.125;
        assert_eq!(
            observe_soundscape(&mut st, &w, clock),
            vec![ScapeCue::IceBreak { x: cx, z: cz }]
        );

        // Squads entering a house and vaulting a wall.
        w.last_voice_events
            .push(poz2_sim::VoiceTriggerEvent::GarrisonEnter {
                squad_id: rifles,
                owner: 0,
                x: 12.0,
                z: 12.0,
            });
        w.squads.get_mut(&rifles).unwrap().vault_timer = 0.8;
        w.tick += 1;
        clock += 0.125;
        assert_eq!(
            observe_soundscape(&mut st, &w, clock),
            vec![
                ScapeCue::Door { x: 12.0, z: 12.0 },
                ScapeCue::Vault { x: 12.0, z: 12.0 }
            ]
        );
        // Still vaulting next tick, and the same door event inside its gap: silence.
        w.tick += 1;
        clock += 0.125;
        assert!(observe_soundscape(&mut st, &w, clock).is_empty());

        // A restart (the tick runs backwards) re-learns everything without a sound.
        w.tick = 1;
        w.smoke_clouds.push(poz2_sim::SmokeCloud {
            id: 99,
            x: 0.0,
            z: 0.0,
            radius: 6.0,
            remaining_secs: 20.0,
        });
        clock += 5.0;
        assert!(observe_soundscape(&mut st, &w, clock).is_empty(), "restart");
    }

    /// Cues play their retail layers at the M38b gains, attenuated by distance.
    #[test]
    fn m38b_cues_play_their_layers_at_the_soundscape_gains() {
        let mut bank = empty_bank();
        for (s, _, _) in SCAPE_PREFIXES {
            bank.m38
                .clips
                .insert(M38Key::Scape(s), vec![Handle::default()]);
        }
        let mut director = AudioDirector::default();
        let here = CameraEar::at(Vec3::ZERO);
        let mut play = |cue: ScapeCue| {
            run_commands(|commands| play_scape_cue(commands, &mut director, &bank, here, cue))
        };
        assert_eq!(
            play(ScapeCue::Collapse {
                x: 0.0,
                z: 0.0,
                brick: true
            }),
            vec![MIX_DESTRUCTION_GAIN, MIX_SCAPE_FOLEY_GAIN]
        );
        assert_eq!(
            play(ScapeCue::Dive { x: 0.0, z: 0.0 }),
            vec![MIX_STUKA_SIREN_GAIN]
        );
        assert_eq!(
            play(ScapeCue::VehicleDeath {
                x: 0.0,
                z: 0.0,
                heavy: true
            })
            .len(),
            3,
            "boom, brew-up pops and the ammo rack"
        );
        // Far away, the same collapse is quieter but still smooth.
        let far = play(ScapeCue::Collapse {
            x: 120.0,
            z: 0.0,
            brick: false,
        });
        assert_eq!(far.len(), 2);
        assert!(far[0] < MIX_DESTRUCTION_GAIN && far[0] > 0.0, "{far:?}");
        // Past the audible edge nothing spawns.
        assert!(play(ScapeCue::Door { x: 900.0, z: 0.0 }).is_empty());
        // A plane overhead never drops below a distant drone.
        let flyby = play(ScapeCue::Flyby {
            kind: PlaneKind::Stuka,
            x: 500.0,
            z: 0.0,
        });
        assert_eq!(flyby.len(), 1);
        assert!(flyby[0] >= 0.18 * MIX_AIR_FLYBY_GAIN - 1e-6);
    }

    // -----------------------------------------------------------------------------
    // M47: camera-relative distance classes and stereo placement.
    // -----------------------------------------------------------------------------

    /// Every range curve is 1 at the camera, never rises, never steps, and is silent
    /// past its edge; small arms are loud up close, quiet at 45 m and gone at 80 m.
    #[test]
    fn m47_small_arms_roll_off_steeply_and_go_silent_off_screen() {
        let ear = CameraEar::at(Vec3::ZERO);
        let near = |d: f32| ear.gain(SoundRange::Near, d, 0.0);
        assert_eq!(near(0.0), 1.0);
        assert!((near(22.0) - 0.80).abs() < 1e-4, "{}", near(22.0));
        assert!((near(55.0) - 0.15).abs() < 1e-4, "{}", near(55.0));
        assert!(near(45.0) < 0.35 && near(45.0) > 0.12, "{}", near(45.0));
        assert_eq!(near(68.0), 0.0);
        assert_eq!(near(80.0), 0.0);
        let medium = |d: f32| ear.gain(SoundRange::Medium, d, 0.0);
        assert_eq!(medium(0.0), 1.0);
        assert!((medium(28.0) - 0.80).abs() < 1e-4);
        assert!((medium(78.0) - 0.12).abs() < 1e-4);
        assert!(medium(85.0) > 0.0);
        assert_eq!(medium(95.0), 0.0);
        let far = |d: f32| ear.gain(SoundRange::Far, d, 0.0);
        assert_eq!(far(0.0), 1.0);
        assert!((far(40.0) - 0.80).abs() < 1e-4, "full punch in view");
        let at_135 = far(135.0);
        assert!((0.15..=0.25).contains(&at_135), "distant rumble {at_135}");
        assert_eq!(far(190.0), 0.0);
        for range in SoundRange::ALL {
            let edge = range.curve().edge_m;
            let mut last = range_gain(range, 0.0);
            let mut d = 0.25;
            while d <= edge + 5.0 {
                let g = range_gain(range, d);
                assert!(g <= last + 1e-6, "{range:?} rises at {d} m");
                assert!(last - g < 0.02, "{range:?} steps by {} at {d} m", last - g);
                last = g;
                d += 0.25;
            }
            assert_eq!(range_gain(range, edge), 0.0);
            assert_eq!(range_gain(range, f32::NAN), 0.0);
            assert_eq!(range_gain(range, AUDIBLE_EDGE_M), 0.0);
        }
        // M47 replaces the M26 curve that left a rifle at 45 m above half gain.
        assert!(rolloff_gain(45.0) > 0.45 && near(45.0) < rolloff_gain(45.0) * 0.6);
    }

    /// Heavy artillery and aircraft stay softly audible well past small arms and
    /// cannons, and every class falls monotonically with distance.
    #[test]
    fn m47_artillery_and_planes_carry_further_than_small_arms() {
        let ear = CameraEar::at(Vec3::ZERO);
        for d in [70.0, 90.0, 120.0, 150.0] {
            let n = ear.gain(SoundRange::Near, d, 0.0);
            let m = ear.gain(SoundRange::Medium, d, 0.0);
            let f = ear.gain(SoundRange::Far, d, 0.0);
            assert!(f > 0.0, "artillery heard at {d} m");
            assert!(f > m && m >= n, "{d} m: far {f} medium {m} near {n}");
        }
        let mut last = f32::MAX;
        for d in [0.0, 30.0, 60.0, 100.0, 140.0, 170.0, 200.0, 240.0] {
            let sky = air_spot(ear, d, 0.0).gain;
            assert!(sky <= last, "plane louder at {d} m");
            last = sky;
        }
        assert!(air_spot(ear, 160.0, 0.0).gain > ear.gain(SoundRange::Far, 160.0, 0.0));
        assert!(air_spot(ear, 160.0, 0.0).gain > 0.1);
        // A rifle, a tank gun and a howitzer at 100 m: only the howitzer is heard.
        assert_eq!(shot_range(false, Some(SquadRole::LineInfantry), None), SoundRange::Near);
        assert_eq!(shot_range(true, Some(SquadRole::LightTank), None), SoundRange::Medium);
        assert_eq!(shot_range(true, Some(SquadRole::AtGun), None), SoundRange::Medium);
        assert_eq!(shot_range(true, Some(SquadRole::RocketArtillery), None), SoundRange::Far);
        assert_eq!(shot_range(true, Some(SquadRole::ScoutVehicle), None), SoundRange::Near);
        // A retail family wins: a halftrack's MG (marked `is_cannon`) is a small arm. A
        // crew-served HMG (BUG-231) carries the Medium range of a gun, a squad LMG Near.
        assert_eq!(shot_range(true, None, Some(WeaponFamily::VehicleMg)), SoundRange::Near);
        assert_eq!(shot_range(true, None, Some(WeaponFamily::Hmg)), SoundRange::Medium);
        assert_eq!(shot_range(false, None, Some(WeaponFamily::Lmg)), SoundRange::Near);
        assert_eq!(shot_range(false, None, Some(WeaponFamily::AtRifle)), SoundRange::Medium);
        assert_eq!(shot_range(false, None, Some(WeaponFamily::HeavyGun)), SoundRange::Medium);
        assert_eq!(shot_range(false, None, Some(WeaponFamily::Rifle)), SoundRange::Near);
    }

    /// Small arms and engines dip gently at the tactical zoom-out and lift a touch
    /// zoomed in; cannons and artillery keep their weight at every zoom.
    #[test]
    fn m47_zoom_scales_small_arms_and_engines_gently() {
        assert_eq!(zoom_presence(DEFAULT_CAMERA_DISTANCE), 1.0);
        assert!((zoom_presence(MIN_CAMERA_DISTANCE) - 1.06).abs() < 1e-5);
        assert!((zoom_presence(MAX_CAMERA_DISTANCE) - 0.80).abs() < 1e-5);
        assert_eq!(zoom_presence(f32::NAN), 1.0);
        let mut last = f32::MAX;
        let mut z = MIN_CAMERA_DISTANCE;
        while z <= MAX_CAMERA_DISTANCE {
            let f = zoom_presence(z);
            assert!(f <= last + 1e-6 && (0.79..=1.07).contains(&f), "{z}: {f}");
            last = f;
            z += 1.0;
        }
        let close = CameraEar {
            zoom: MIN_CAMERA_DISTANCE,
            ..CameraEar::at(Vec3::ZERO)
        };
        let wide = CameraEar {
            zoom: MAX_CAMERA_DISTANCE,
            ..CameraEar::at(Vec3::ZERO)
        };
        let rifle = |e: CameraEar| e.gain(SoundRange::Near, 10.0, 0.0);
        assert!(rifle(close) > rifle(CameraEar::at(Vec3::ZERO)));
        assert!(rifle(wide) < rifle(CameraEar::at(Vec3::ZERO)) * 0.85);
        let gun = |e: CameraEar| e.gain(SoundRange::Medium, 10.0, 0.0);
        assert_eq!(gun(wide), gun(close));
        assert!(wide.engine_zoom() < close.engine_zoom());
    }

    /// The pan follows the real camera: a point the Bevy camera sees on the left of
    /// the screen pans left, on the right pans right, at any yaw.
    #[test]
    fn m47_pan_follows_the_camera_left_and_right_at_every_yaw() {
        let focus = Vec3::new(12.0, 0.0, -30.0);
        for yaw in [0.0f32, 0.7, std::f32::consts::FRAC_PI_2, std::f32::consts::PI, -2.1] {
            let cam = RtsCamera {
                focus,
                distance: DEFAULT_CAMERA_DISTANCE,
                yaw,
                pitch: crate::camera::DEFAULT_CAMERA_PITCH,
                bounds_half_x: 500.0,
                bounds_half_z: 500.0,
                base_elevation: 0.0,
            };
            let view = cam.compute_transform().to_matrix().inverse();
            let ear = CameraEar::from_camera(&cam);
            assert_eq!(ear.pan(focus.x, focus.z), 0.0, "centred at yaw {yaw}");
            for (dx, dz) in [
                (20.0, 0.0),
                (-20.0, 0.0),
                (0.0, 20.0),
                (0.0, -20.0),
                (14.0, 14.0),
                (-30.0, 9.0),
                (5.0, -40.0),
                (-60.0, -60.0),
            ] {
                let (x, z) = (focus.x + dx, focus.z + dz);
                let screen_x = view.transform_point3(Vec3::new(x, focus.y, z)).x;
                let local = ear.local(x, z);
                assert!(
                    (local.x - screen_x).abs() < 1e-3,
                    "yaw {yaw}: ground right {} vs camera x {screen_x}",
                    local.x
                );
                let pan = ear.pan(x, z);
                if screen_x.abs() > 0.5 {
                    assert_eq!(
                        pan.signum(),
                        screen_x.signum(),
                        "yaw {yaw} ({dx}, {dz}): pan {pan} screen {screen_x}"
                    );
                }
                assert!((-1.0..=1.0).contains(&pan));
            }
            // The right vector of the real camera transform pans hard right.
            let right = cam.compute_transform().right();
            let hard = focus + right * 60.0;
            assert!(ear.pan(hard.x, hard.z) > 0.99, "yaw {yaw}");
            let left = focus - right * 60.0;
            assert!(ear.pan(left.x, left.z) < -0.99, "yaw {yaw}");
        }
        // Linear across the screen, then the bearing: far ahead and a little right
        // stays near the centre.
        let ear = CameraEar::at(Vec3::ZERO);
        assert!((ear.pan(-15.0, 0.0) + 15.0 / (DEFAULT_CAMERA_DISTANCE * 0.7)).abs() < 1e-5);
        assert!(ear.pan(10.0, -150.0) > 0.0 && ear.pan(10.0, -150.0) < 0.1);
        assert_eq!(ear.pan(f32::NAN, 0.0), 0.0);
    }

    /// rodio's spatial sink puts a left sound in the left ear and a right one in the
    /// right ear, about 13 dB apart at a hard pan, and the compensation keeps every
    /// pan at its mix level (equal power) without any extra distance loss.
    #[test]
    fn m47_stereo_placement_puts_each_sound_in_its_own_ear() {
        let (left_ear, right_ear) = spatial_ears();
        assert_eq!(left_ear, Vec3::new(-1.0, 0.0, 0.0));
        assert_eq!(right_ear, Vec3::new(1.0, 0.0, 0.0));
        let (l, r) = pan_channel_gains(0.0);
        assert!((l - r).abs() < 1e-6 && (l - 0.75).abs() < 1e-6, "centre {l} {r}");
        let (l, r) = pan_channel_gains(-1.0);
        assert!(l > 4.0 * r, "hard left: {l} {r}");
        let (l, r) = pan_channel_gains(1.0);
        assert!(r > 4.0 * l, "hard right: {l} {r}");
        let mut last_ratio = 0.0f32;
        for k in -20..=20 {
            let pan = k as f32 / 20.0;
            let (l, r) = pan_channel_gains(pan);
            let ratio = r / l;
            assert!(ratio > last_ratio, "pan {pan}: ratio {ratio} after {last_ratio}");
            last_ratio = ratio;
            if pan < 0.0 {
                assert!(l > r, "pan {pan} must favour the left ear: {l} {r}");
            } else if pan > 0.0 {
                assert!(r > l, "pan {pan} must favour the right ear: {l} {r}");
            }
            // Equal power after compensation: centred sounds keep their pre-M47 level.
            let c = spatial_compensation(pan);
            let power = ((l * c).powi(2) + (r * c).powi(2)) * 0.5;
            assert!((power - 1.0).abs() < 1e-4, "pan {pan}: power {power}");
            // rodio never adds a distance loss on the near ear: it stays within 1 m.
            let pos = spatial_emitter_pos(pan);
            let near = if pan < 0.0 { left_ear } else { right_ear };
            assert!(pos.distance(near) <= 1.0 + 1e-5, "pan {pan}");
        }
        assert!((spatial_compensation(0.0) * 0.75 - 1.0).abs() < 1e-5);
        assert_eq!(spatial_emitter_pos(f32::NAN), Vec3::ZERO);
        assert_eq!(spatial_emitter_pos(7.0), spatial_emitter_pos(1.0));
    }

    /// A menu over the match cuts everything heard from the battlefield, loops included, and
    /// leaves the music and the interface's clicks alone.
    #[test]
    fn a_menu_silences_the_battlefield_and_nothing_else() {
        use bevy::ecs::system::RunSystemOnce;
        let mut world = World::new();
        world.insert_resource(AudioDirector::default());
        world.insert_resource(crate::gui::m31_lane_c_hud_tests::sim_resource(crate::attack_stance::tests::world()));
        let mut queue = bevy::ecs::world::CommandQueue::default();
        {
            let mut commands = Commands::new(&mut queue, &world);
            play_at(&mut commands, Some(Handle::default()), 0.5, -0.8);
            play_timed(&mut commands, Some(Handle::default()), 0.4, 60.0, 0.6);
            play_one_shot(&mut commands, Some(Handle::default()), MIX_UNIT_SELECT_GAIN);
            commands.spawn((
                AudioPlayer::<AudioSource>(Handle::default()),
                PlaybackSettings::LOOP,
                BackgroundMusicTrack,
                AmbientMusicTrack,
            ));
            commands.spawn((
                AudioPlayer::<AudioSource>(Handle::default()),
                PlaybackSettings::LOOP,
                AmbienceBedLoop { biome: Biome::Winter, level: 1.0 },
            ));
        }
        queue.apply(&mut world);
        world.resource_mut::<AudioDirector>().combat_intensity = 1.0;
        world
            .run_system_once(
                |mut commands: Commands,
                 mut director: ResMut<AudioDirector>,
                 sim: Res<SimResource>,
                 sounds: Query<Entity, BattlefieldSound>| {
                    leave_battlefield_sound(&mut commands, &mut director, &sim, &sounds);
                },
            )
            .unwrap();
        let mut left = world.query::<(&AudioPlayer, Has<BackgroundMusicTrack>)>();
        let mut left: Vec<bool> = left.iter(&world).map(|(_, music)| music).collect();
        left.sort();
        assert_eq!(left, [false, true], "the click and the music");
        assert_eq!(world.resource::<AudioDirector>().combat_intensity, 0.0, "and the music calms down");
    }

    /// The real system over a world without a sound card: the switch, and what a second
    /// match in one sitting starts from.
    fn sounding_world() -> World {
        let mut world = World::new();
        world.insert_resource(Time::<()>::default());
        world.insert_resource(ButtonInput::<KeyCode>::default());
        world.insert_resource(crate::gui::m31_lane_c_hud_tests::sim_resource(crate::attack_stance::tests::world()));
        world.insert_resource(empty_bank());
        world.insert_resource(AudioDirector::default());
        world.insert_resource(GlobalVolume::default());
        world.init_resource::<Messages<GameSfx>>();
        world
    }

    fn hear(world: &mut World, held: &[KeyCode]) {
        use bevy::ecs::system::RunSystemOnce;
        let mut keys = ButtonInput::default();
        for &key in held {
            keys.press(key);
        }
        world.insert_resource(keys);
        world.run_system_once(update_game_audio).unwrap();
    }

    #[test]
    fn m_alone_leaves_the_sound_on_and_ctrl_m_switches_it_in_a_match_and_in_the_menu() {
        use KeyCode::{ControlLeft, KeyM};
        let mut world = sounding_world();
        let muted = |world: &World| world.resource::<AudioDirector>().muted;
        hear(&mut world, &[KeyM]);
        assert!(!muted(&world), "a brushed M");
        hear(&mut world, &[ControlLeft, KeyM]);
        assert!(muted(&world));
        let mut lobby = crate::lobby::LobbyState::new(Vec::new(), "maps/test.sgb", true);
        lobby.open = true;
        world.insert_resource(lobby);
        hear(&mut world, &[KeyM]);
        assert!(muted(&world));
        hear(&mut world, &[ControlLeft, KeyM]);
        assert!(!muted(&world), "a player who left a match muted hears the menu again");
    }

    /// The lobby's chime tells of the launch and the start sting that the count is over: with an
    /// install too they are two sounds, and the second is the louder.
    #[test]
    fn the_battle_commences_with_another_sound_than_the_launch() {
        let mut world = sounding_world();
        let mut assets = Assets::<AudioSource>::default();
        let clip = |assets: &mut Assets<AudioSource>, byte: u8| assets.add(AudioSource { bytes: vec![byte].into() });
        let (retail_hit, drum) = (clip(&mut assets, 1), clip(&mut assets, 2));
        let mut bank = world.resource_mut::<AudioBank>();
        bank.ui_lobby.insert(LobbyChime::MatchStart, retail_hit.clone());
        bank.opening_drum = drum.clone();
        let mut played = |event: GameSfx| {
            world.resource_mut::<Messages<GameSfx>>().write(event);
            hear(&mut world, &[]);
            let sounds: Vec<(Entity, Handle<AudioSource>, f32)> = world
                .query::<(Entity, &AudioPlayer, &FlatSound)>()
                .iter(&world)
                .map(|(e, player, sound)| (e, player.0.clone(), sound.0))
                .collect();
            sounds.iter().for_each(|(e, ..)| assert!(world.despawn(*e)));
            world.resource_mut::<Messages<GameSfx>>().clear();
            sounds.into_iter().map(|(_, clip, level)| (clip, level)).collect::<Vec<_>>()
        };
        let launch = played(GameSfx::Lobby(LobbyChime::MatchStart));
        let start = played(GameSfx::BattleCommences);
        assert_eq!((launch.len(), start.len()), (1, 1), "{launch:?} {start:?}");
        assert_eq!((&launch[0].0, &start[0].0), (&retail_hit, &drum));
        assert!(start[0].1 > launch[0].1 && start[0].1 > 0.9, "well heard: {start:?}");
    }

    /// Every second of the count has the sound of its own that a click never has.
    #[test]
    fn the_countdown_does_not_sound_like_a_click() {
        let mut world = sounding_world();
        let mut assets = Assets::<AudioSource>::default();
        let mut clip = || assets.add(AudioSource { bytes: Vec::new().into() });
        let (click, pips) = (clip(), std::array::from_fn(|_| clip()));
        let mut bank = world.resource_mut::<AudioBank>();
        bank.ui_click = vec![click.clone()];
        bank.countdown_ticks = pips.clone();
        let mut heard = Vec::new();
        for left in [5, 4, 3, 2, 1] {
            world.resource_mut::<Messages<GameSfx>>().write(GameSfx::CountdownTick(left));
            hear(&mut world, &[]);
            let sounds: Vec<_> = world.query::<(Entity, &AudioPlayer)>().iter(&world).map(|(e, sound)| (e, sound.0.clone())).collect();
            world.resource_mut::<Messages<GameSfx>>().clear();
            for (entity, sound) in sounds {
                world.despawn(entity);
                heard.push(sound);
            }
        }
        assert_eq!(heard, [0, 0, 1, 2, 3].map(|i| pips[i].clone()));
        assert!(!heard.contains(&click));
    }

    #[test]
    fn a_match_without_music_leaves_the_menus_theirs() {
        let mut director = AudioDirector::default();
        let quiet = crate::GameOptions { in_match_music: false, ..Default::default() };
        let playing = crate::GameOptions::default();
        assert!(playing.in_match_music);
        for (options, in_match, in_menu) in [(None, false, false), (Some(&playing), false, false), (Some(&quiet), true, false)] {
            assert_eq!(music_is_off(&director, false, options), in_match);
            assert_eq!(music_is_off(&director, true, options), in_menu);
        }
        director.muted = true;
        assert!(music_is_off(&director, true, Some(&playing)));
    }

    /// Ordering a technology sounds retail's own confirmation, and an install without that
    /// clip still answers with the event cue.
    #[test]
    fn a_technology_order_is_confirmed_with_a_sound_of_its_own() {
        let mut assets = Assets::<AudioSource>::default();
        let mut clip = || assets.add(AudioSource { bytes: Vec::new().into() });
        let (research, event) = (clip(), clip());
        let heard = |bank: AudioBank| {
            let mut world = sounding_world();
            world.insert_resource(bank);
            world.write_message(GameSfx::ResearchStarted);
            hear(&mut world, &[]);
            let mut sounds = world.query::<(&AudioPlayer, &PlaybackSettings)>();
            sounds.iter(&world).map(|(a, p)| (a.0.clone(), p.volume.to_linear())).collect::<Vec<_>>()
        };
        let mut bank = empty_bank();
        bank.ui_event = vec![event.clone()];
        assert_eq!(heard(bank), [(event.clone(), RESEARCH_STARTED_GAIN)]);
        let mut bank = empty_bank();
        bank.ui_event = vec![event];
        bank.ui_research = vec![research.clone()];
        assert_eq!(heard(bank), [(research, RESEARCH_STARTED_GAIN)]);
        let clips = ["upgrade_commence.smf", "upgrade_commence_03.smf", "unit_upgrade_01.smf", "upgrade_complete.smf"];
        let ours = clips.map(|c| is_research_started_clip(&format!("data/sound/wav/ui/in_game/{c}")));
        assert_eq!(ours, [true, true, false, false]);
        let Some(vfs) = retail_vfs() else {
            eprintln!("skipping: CoH2 install not found");
            return;
        };
        let found: Vec<_> = vfs.iter().map(|e| &e.vfs_path).filter(|p| is_research_started_clip(p)).collect();
        assert_eq!(found.len(), 2, "{found:?}");
        assert!(found.iter().all(|p| vfs.read(p).ok().and_then(|raw| decode_smf(&raw)).is_some()), "{found:?}");
    }

    /// An StG 44 fades away over distance instead of dropping out: it is a small arm up
    /// close, still there where a rifle has gone, and no metre of the way is a step.
    #[test]
    fn an_stg_44_fades_evenly_into_the_distance() {
        let ear = CameraEar::at(Vec3::ZERO);
        let stg = |d: f32| ear.gain(SoundRange::AssaultRifle, d, 0.0);
        let rifle = |d: f32| ear.gain(SoundRange::Near, d, 0.0);
        for d in 0..=22 {
            assert_eq!(stg(d as f32), rifle(d as f32), "{d} m");
        }
        assert!(rifle(70.0) == 0.0 && stg(70.0) > 0.14, "{}", stg(70.0));
        assert_eq!(stg(107.0), 0.0);
        let steepest = |curve: &dyn Fn(f32) -> f32| (0..100).map(|d| curve(d as f32) - curve(d as f32 + 1.0)).fold(0.0, f32::max);
        assert!(steepest(&stg) < steepest(&rifle) * 0.85, "{} against {}", steepest(&stg), steepest(&rifle));
    }

    /// The Jaeger Light Infantry answer as Jaegers in both German armies: the OKW's recon
    /// squad, and Grenadiers and Panzergrenadiers once they carry the package.
    #[test]
    fn jaeger_light_infantry_never_answer_as_grenadiers() {
        let mut w = crate::attack_stance::tests::world();
        w.players[0].faction = Faction::Wehrmacht;
        let id = *w.squads.iter().find(|(_, s)| s.owner == 0).unwrap().0;
        for (stem, role, before) in [
            ("grenadier_squad_mp", SquadRole::LineInfantry, Speaker::XbGrenadier),
            ("panzer_grenadier_squad_mp", SquadRole::EliteInfantry, Speaker::XbPanzerGrenadier),
        ] {
            let sq = w.squads.get_mut(&id).unwrap();
            (sq.retail_squad, sq.display_name, sq.role) = (stem.into(), String::new(), role);
            sq.commander_upgrades.clear();
            assert_eq!(squad_speaker(&w, &w.squads[&id]), Some(before));
            w.squads.get_mut(&id).unwrap().commander_upgrades.push(poz2_sim::CommanderSquadUpgrade::JaegerG43);
            let sq = &w.squads[&id];
            assert_eq!(squad_speaker(&w, sq), Some(Speaker::XbJaeger), "{stem}");
            assert_eq!(suppression_speaker(&w, 0, sq), Some((Faction::Wehrmacht, Speaker::XbJaeger)));
        }
        for role in [SquadRole::Sniper, SquadRole::EliteInfantry, SquadRole::LineInfantry] {
            let cast = speaker_for_squad(Faction::Okw, role, "jaeger_light_infantry_recon_squad_mp", "", false);
            assert_eq!(cast, Speaker::WbJaeger);
        }
        assert_eq!(
            voice_lines_for("xb_jgr_sel_genge0_nt_s_1"),
            [(Speaker::XbJaeger, VoiceLine::Select), (Speaker::WbJaeger, VoiceLine::Select)]
        );
        for jaeger in [Speaker::XbJaeger, Speaker::WbJaeger] {
            for line in [VoiceLine::Select, VoiceLine::Order, VoiceLine::Annoyed] {
                let keys = m38_voice_keys(jaeger, line);
                assert_eq!(keys[0], M38Key::Voice(jaeger, line));
                assert!(line != VoiceLine::Annoyed || !keys.contains(&M38Key::Voice(jaeger.base(), VoiceLine::Select)));
            }
        }
    }

    /// However many places ask for the click of one press, it sounds once; the next press does
    /// again.
    #[test]
    fn a_press_clicks_once() {
        let mut world = sounding_world();
        let mut bank = empty_bank();
        bank.ui_click = vec![Handle::default()];
        world.insert_resource(bank);
        let mut press = |after: f32| {
            let before = world.query::<&AudioPlayer>().iter(&world).count();
            world.resource_mut::<Time>().advance_by(std::time::Duration::from_secs_f32(after));
            world.write_message(GameSfx::UiClick);
            world.write_message(GameSfx::UiClick);
            hear(&mut world, &[]);
            world.resource_mut::<Messages<GameSfx>>().clear();
            world.query::<&AudioPlayer>().iter(&world).count() - before
        };
        assert_eq!([press(0.0), press(0.016), press(0.2)], [1, 0, 1]);
    }

    #[test]
    fn the_next_match_is_heard_from_its_first_ticker_to_its_result() {
        let mut world = sounding_world();
        world.resource_mut::<SimResource>().world.tick = 9_000;
        {
            let mut director = world.resource_mut::<AudioDirector>();
            director.last_ticker_id = 640;
            director.outcome_announced = true;
            director.last_sim_tick = 9_000;
            director.known_own_squads.insert(77_777);
            director.music_enabled = false;
        }
        hear(&mut world, &[]);
        let director = world.resource::<AudioDirector>();
        assert!(director.outcome_announced && director.last_ticker_id == 640, "the same match goes on");
        world.resource_mut::<SimResource>().world.tick = 1;
        hear(&mut world, &[]);
        let director = world.resource::<AudioDirector>();
        assert_eq!(director.last_sim_tick, 1);
        assert!(!director.outcome_announced, "its victory line can play");
        assert!(director.last_ticker_id < 640, "its tickers count from the start again");
        assert!(!director.known_own_squads.contains(&77_777));
        assert!(!director.music_enabled && !director.muted, "the player's switches stay as they were");
    }

    /// Every kind of sound follows its own slider, before its first sample.
    #[test]
    fn each_volume_slider_scales_its_own_sounds_and_no_others() {
        use crate::GameOptions;
        use bevy::ecs::system::RunSystemOnce;
        let spawned = |options: GameOptions| {
            let mut world = World::new();
            world.insert_resource(options);
            let mut bank = empty_bank();
            bank.music_ambient = vec![Handle::default()];
            let mut queue = bevy::ecs::world::CommandQueue::default();
            {
                let mut commands = Commands::new(&mut queue, &world);
                play_one_shot(&mut commands, Some(Handle::default()), 0.5);
                play_voice(&mut commands, Some(Handle::default()), 0.8);
                bank.spawn_music(&mut commands);
            }
            queue.apply(&mut world);
            world.run_system_once(level_flat_sounds).unwrap();
            let mut q = world.query::<(&AudioBus, &PlaybackSettings)>();
            let level = |bus| q.iter(&world).find(|(b, _)| **b == bus).unwrap().1.volume.to_linear();
            [AudioBus::Music, AudioBus::Voice, AudioBus::Sfx].map(level)
        };
        let near = |got: [f32; 3], want: [f32; 3]| {
            assert!(got.iter().zip(want).all(|(a, b)| (a - b).abs() < 1e-6), "{got:?}, not {want:?}");
        };
        near(spawned(GameOptions::default()), [MIX_MUSIC_AMBIENT_GAIN, 0.8, 0.5]);
        near(spawned(GameOptions { music_volume: 0.5, ..default() }), [MIX_MUSIC_AMBIENT_GAIN * 0.5, 0.8, 0.5]);
        near(spawned(GameOptions { voice_volume: 0.0, ..default() }), [MIX_MUSIC_AMBIENT_GAIN, 0.0, 0.5]);
        near(spawned(GameOptions { sfx_volume: 0.2, ..default() }), [MIX_MUSIC_AMBIENT_GAIN, 0.8, 0.1]);
        // A value no slider gives is pulled back into range.
        let odd = GameOptions { music_volume: 4.0, voice_volume: f32::NAN, sfx_volume: -2.0, ..default() };
        near(spawned(odd), [MIX_MUSIC_AMBIENT_GAIN, 0.8, 0.0]);
    }

    #[test]
    fn a_music_stem_is_paused_only_while_it_should_be() {
        use std::cell::{Cell, RefCell};
        #[derive(Default)]
        struct Stem {
            paused: Cell<bool>,
            calls: RefCell<Vec<&'static str>>,
        }
        impl AudioSinkPlayback for Stem {
            fn volume(&self) -> Volume {
                Volume::Linear(1.0)
            }
            fn set_volume(&mut self, _: Volume) {}
            fn is_muted(&self) -> bool {
                false
            }
            fn mute(&mut self) {}
            fn unmute(&mut self) {}
            fn position(&self) -> std::time::Duration {
                std::time::Duration::ZERO
            }
            fn try_seek(&self, _: std::time::Duration) -> Result<(), bevy::audio::SeekError> {
                Ok(())
            }
            fn speed(&self) -> f32 {
                1.0
            }
            fn set_speed(&self, _: f32) {}
            fn play(&self) {
                self.paused.set(false);
                self.calls.borrow_mut().push("play");
            }
            fn pause(&self) {
                self.paused.set(true);
                self.calls.borrow_mut().push("pause");
            }
            fn is_paused(&self) -> bool {
                self.paused.get()
            }
            fn stop(&self) {}
            fn empty(&self) -> bool {
                false
            }
        }
        let stem = Stem::default();
        for paused in [false, true, true, false, false] {
            set_music_transport(paused, &stem);
            assert_eq!(stem.is_paused(), paused);
        }
        assert_eq!(*stem.calls.borrow(), ["pause", "play"], "only a change reaches the sink");
    }

    /// Positional battlefield sounds spawn spatial at their pan around the listener;
    /// UI, speech and music stay centred and non-spatial. After Bevy's transform pass
    /// the emitter and the ears sit exactly where the panning math expects them.
    #[test]
    fn m47_positional_sounds_spawn_spatial_and_ui_stays_centred() {
        use bevy::ecs::system::RunSystemOnce;
        bevy::tasks::ComputeTaskPool::get_or_init(bevy::tasks::TaskPool::default);
        let mut world = World::new();
        let mut queue = bevy::ecs::world::CommandQueue::default();
        {
            let mut commands = Commands::new(&mut queue, &world);
            ensure_listener(&mut commands, false);
            play_at(&mut commands, Some(Handle::default()), 0.5, -0.8);
            play_at(&mut commands, Some(Handle::default()), 0.005, 0.3);
            play_timed(&mut commands, Some(Handle::default()), 0.4, 2.0, 0.6);
            play_timed_once(&mut commands, Some(Handle::default()), 0.3, 1.0, 0.0);
            play_one_shot(&mut commands, Some(Handle::default()), MIX_UNIT_SELECT_GAIN);
        }
        queue.apply(&mut world);
        world
            .run_system_once(bevy::transform::systems::sync_simple_transforms)
            .unwrap();
        // One listener, at the origin with the two ears the panning assumes.
        let mut listeners = world.query::<(&SpatialListener, &GlobalTransform, &GameAudioListener)>();
        let all: Vec<_> = listeners.iter(&world).collect();
        assert_eq!(all.len(), 1);
        let (listener, tf, _) = all[0];
        let ears = (
            tf.transform_point(listener.left_ear_offset),
            tf.transform_point(listener.right_ear_offset),
        );
        assert_eq!(ears, spatial_ears());
        let mut q = world.query::<(
            &PlaybackSettings,
            Option<&SpatialEmitter>,
            Option<&GlobalTransform>,
            Option<&TimedSfx>,
        )>();
        let mut spatial = Vec::new();
        let mut centred = Vec::new();
        for (settings, emitter, gt, timed) in q.iter(&world) {
            if settings.spatial {
                let e = emitter.expect("a spatial sound carries its emitter");
                let gt = gt.expect("and a transform");
                assert_eq!(settings.spatial_scale.map(|s| s.0), Some(Vec3::ONE));
                assert_eq!(gt.translation(), spatial_emitter_pos(e.pan));
                let expect = e.gain * spatial_compensation(e.pan);
                assert!((settings.volume.to_linear() - expect).abs() < 1e-5);
                let (l, r) = rodio_channel_gains(gt.translation(), ears.0, ears.1);
                spatial.push((e.pan, l, r, timed.is_some()));
            } else {
                assert!(emitter.is_none() && gt.is_none());
                centred.push(settings.volume.to_linear());
            }
        }
        // The 0.005 shot is below the audible floor and never spawns.
        assert_eq!(spatial.len(), 3, "{spatial:?}");
        assert_eq!(centred, vec![MIX_UNIT_SELECT_GAIN], "speech stays centred");
        let left = spatial.iter().find(|s| s.0 < 0.0).unwrap();
        assert!(left.1 > left.2 * 2.0 && !left.3, "left shot in the left ear: {left:?}");
        let right = spatial.iter().find(|s| s.0 > 0.0).unwrap();
        assert!(right.2 > right.1 && right.3, "right loop in the right ear: {right:?}");
        let mid = spatial.iter().find(|s| s.0 == 0.0).unwrap();
        assert!((mid.1 - mid.2).abs() < 1e-6 && mid.3, "whistle centred: {mid:?}");
        // A listener that is already there is not duplicated.
        let mut queue = bevy::ecs::world::CommandQueue::default();
        {
            let mut commands = Commands::new(&mut queue, &world);
            ensure_listener(&mut commands, true);
        }
        queue.apply(&mut world);
        assert_eq!(listeners.iter(&world).count(), 1);
    }

    /// In-view fights keep the M30/M31/M38 hierarchy: at the camera every class is at
    /// full gain, so each layer plays at exactly its mix constant, and a shot in the
    /// left of the screen is as loud overall as one in the middle.
    #[test]
    fn m47_in_view_fights_keep_the_mix_hierarchy() {
        let ear = CameraEar::at(Vec3::ZERO);
        for range in SoundRange::ALL {
            assert_eq!(ear.gain(range, 0.0, 0.0), 1.0, "{range:?}");
            assert!(ear.gain(range, 8.0, 0.0) > 0.97, "{range:?} on screen");
        }
        let mut bank = empty_bank();
        for (s, _, _) in SCAPE_PREFIXES {
            bank.m38
                .clips
                .insert(M38Key::Scape(s), vec![Handle::default()]);
        }
        let mut director = AudioDirector::default();
        let centre = run_commands(|c| {
            play_scape_cue(c, &mut director, &bank, ear, ScapeCue::Breach { x: 0.0, z: 0.0 })
        });
        assert_eq!(centre, vec![MIX_SCAPE_FOLEY_GAIN]);
        // Explosions and artillery still sit on top of the small arms at any spot on
        // screen: the Near class falls fastest.
        for d in [10.0, 25.0, 40.0] {
            let rifle = RIFLE_GAIN * ear.gain(SoundRange::Near, d, 0.0);
            let blast = MIX_EXPLOSION_GAIN * ear.gain(SoundRange::Medium, d, 0.0);
            let heavy = MIX_EXPLOSION_HEAVY_GAIN * ear.gain(SoundRange::Far, d, 0.0);
            assert!(heavy >= blast && blast > rifle, "{d} m: {heavy} {blast} {rifle}");
        }
    }

    /// BUG-084 world: a local rifle squad, a local tank and an enemy infantry squad,
    /// with the local player on `army`.
    fn bug084_world(army: Faction) -> (poz2_sim::SimWorld, u32, u32, u32) {
        let mut w = m31_world();
        w.players[0].faction = army;
        let inf = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
        let tank = w.spawn_squad(0, SquadRole::LightTank).unwrap();
        let enemy = w.spawn_squad(1, SquadRole::LineInfantry).unwrap();
        put(&mut w, inf, 10.0, 10.0);
        put(&mut w, tank, 14.0, 10.0);
        put(&mut w, enemy, 40.0, 40.0);
        (w, inf, tank, enemy)
    }

    fn bug084_kill(
        world: &poz2_sim::SimWorld,
        killer: u32,
        role: SquadRole,
        x: f32,
        z: f32,
    ) -> poz2_sim::VoiceTriggerEvent {
        poz2_sim::VoiceTriggerEvent::EnemyKilled {
            killer_id: killer,
            killer_team: world.squads[&killer].team,
            victim_role: role,
            victim_is_vehicle: role.is_vehicle(),
            x,
            z,
        }
    }

    fn bug084_wipe(
        world: &poz2_sim::SimWorld,
        owner: u8,
        role: SquadRole,
        x: f32,
        z: f32,
    ) -> poz2_sim::VoiceTriggerEvent {
        poz2_sim::VoiceTriggerEvent::SquadWiped {
            team: world.players[owner as usize].team,
            owner,
            display_name: "Victims".to_string(),
            role,
            x,
            z,
        }
    }

    fn bug084_kill_routes(
        world: &poz2_sim::SimWorld,
        events: &[poz2_sim::VoiceTriggerEvent],
    ) -> Vec<TriggerRoute> {
        m38_trigger_routes(world, events, 0)
            .into_iter()
            .filter(|r| r.kind == TriggerKind::EnemyKilled)
            .collect()
    }

    /// BUG-084 (JD: "'we killed an enemy squad' should only trigger if they cause a
    /// squad wipe"): one, two or five models shot out of an enemy squad, in one tick or
    /// over many, never speak a kill line, in any army.
    #[test]
    fn bug084_single_model_casualties_never_speak_the_squad_kill_line() {
        use poz2_sim::VoiceTriggerEvent as E;
        for army in ARMIES {
            let (w, inf, _, enemy) = bug084_world(army);
            let lost = E::ModelLost {
                squad_id: enemy,
                team: w.squads[&enemy].team,
                owner: 1,
                x: 40.0,
                z: 40.0,
            };
            let kill = bug084_kill(&w, inf, SquadRole::LineInfantry, 40.0, 40.0);
            for models in [1usize, 2, 5] {
                let mut tick = vec![lost.clone(); models];
                tick.extend(std::iter::repeat_n(kill.clone(), models));
                assert!(
                    bug084_kill_routes(&w, &tick).is_empty(),
                    "{army:?}: {models} casualties spoke a squad kill"
                );
            }
            // Over many ticks: each casualty is its own tick, the squad never wiped.
            for _ in 0..5 {
                assert!(
                    bug084_kill_routes(&w, &[lost.clone(), kill.clone()]).is_empty(),
                    "{army:?}"
                );
            }
            // A kill with no fallen victim (the sim gives the killer's own spot).
            let blind = bug084_kill(&w, inf, SquadRole::LineInfantry, 10.0, 10.0);
            assert!(bug084_kill_routes(&w, &[blind]).is_empty(), "{army:?}");
        }
    }

    /// BUG-084: only the wipe of the enemy squad the friendly killer names speaks the
    /// line, once, in the killer's own voice; for vehicles the same.
    #[test]
    fn bug084_only_a_full_wipe_by_the_killer_speaks_the_squad_kill_line() {
        use TriggerVoice as V;
        use VoiceLine as L;
        for army in ARMIES {
            let (w, inf, tank, _) = bug084_world(army);
            let inf_cast = squad_speaker(&w, &w.squads[&inf]).unwrap();
            let crew = squad_speaker(&w, &w.squads[&tank]).unwrap();
            let wipe = bug084_wipe(&w, 1, SquadRole::LineInfantry, 40.0, 40.0);
            let kill = bug084_kill(&w, inf, SquadRole::LineInfantry, 40.0, 40.0);
            // Event order within the tick does not matter.
            for tick in [
                vec![wipe.clone(), kill.clone()],
                vec![kill.clone(), wipe.clone()],
            ] {
                let routes = bug084_kill_routes(&w, &tick);
                assert_eq!(routes.len(), 1, "{army:?}");
                assert_eq!(
                    routes[0].voice,
                    Some(V::Voice(inf_cast, L::KillInfantry)),
                    "{army:?}"
                );
            }
            // A wipe somewhere else (another squad's work) does not confirm a kill
            // that only hurt the squad at (40, 40).
            let elsewhere = bug084_wipe(&w, 1, SquadRole::LineInfantry, 90.0, 90.0);
            assert!(
                bug084_kill_routes(&w, &[elsewhere.clone(), kill.clone()]).is_empty(),
                "{army:?}"
            );
            // Nor does a wipe of our own squad on the spot, nor an enemy wipe of
            // another kind there.
            let own_wipe = bug084_wipe(&w, 0, SquadRole::LineInfantry, 40.0, 40.0);
            let mg_wipe = bug084_wipe(&w, 1, SquadRole::MachineGun, 40.0, 40.0);
            assert!(
                bug084_kill_routes(&w, &[own_wipe, mg_wipe, kill.clone()]).is_empty(),
                "{army:?}"
            );
            // An enemy's kill of our squad is never ours to celebrate.
            let our_inf_wipe = bug084_wipe(&w, 0, SquadRole::LineInfantry, 10.0, 10.0);
            let enemy_id = *w.squads.iter().find(|(_, s)| s.owner == 1).unwrap().0;
            let theirs = bug084_kill(&w, enemy_id, SquadRole::LineInfantry, 10.0, 10.0);
            assert!(
                bug084_kill_routes(&w, &[our_inf_wipe, theirs]).is_empty(),
                "{army:?}"
            );
            // Vehicles: destroyed (its squad wiped) speaks, otherwise silent.
            for (role, line) in [
                (SquadRole::LightTank, L::KillVehicle),
                (SquadRole::Halftrack, L::KillHalftrack),
            ] {
                let vkill = bug084_kill(&w, tank, role, 50.0, 20.0);
                assert!(
                    bug084_kill_routes(&w, std::slice::from_ref(&vkill)).is_empty(),
                    "{army:?}"
                );
                let vwipe = bug084_wipe(&w, 1, role, 50.0, 20.0);
                let routes = bug084_kill_routes(&w, &[vwipe, vkill]);
                assert_eq!(routes.len(), 1, "{army:?} {role:?}");
                assert_eq!(routes[0].voice, Some(V::Voice(crew, line)), "{army:?}");
            }
        }
    }

    /// BUG-084: the gate holds only the kill callout; every other trigger of the tick
    /// routes as before.
    #[test]
    fn bug084_wipe_gate_leaves_other_triggers_alone() {
        use poz2_sim::VoiceTriggerEvent as E;
        let (w, inf, _, _) = bug084_world(Faction::Wehrmacht);
        let team = w.squads[&inf].team;
        let events = vec![
            E::GrenadeIncoming {
                team,
                target_squad: inf,
                x: 10.0,
                z: 10.0,
                is_satchel: false,
            },
            E::VetGained {
                squad_id: inf,
                team,
                owner: 0,
                level: 1,
                x: 10.0,
                z: 10.0,
            },
            bug084_kill(&w, inf, SquadRole::LineInfantry, 40.0, 40.0),
        ];
        let all: Vec<TriggerRoute> = events
            .iter()
            .filter_map(|e| m38_trigger_route(&w, e, 0))
            .filter(|r| r.kind != TriggerKind::EnemyKilled)
            .collect();
        assert_eq!(m38_trigger_routes(&w, &events, 0), all);
        assert_eq!(all.len(), 2);
    }

    /// BUG-084 (JD: "pioneer smg fires too slow"): the MP40 and PPSh speak their retail
    /// burst loops, not a single round per 1.35 s burst gate.
    #[test]
    fn bug084_smg_bursts_play_the_retail_fire_loops() {
        let mut bank = empty_bank();
        let mut assets = Assets::<AudioSource>::default();
        let mut clip = || {
            assets.add(AudioSource {
                bytes: Arc::from(vec![0u8; 8]),
            })
        };
        let (single, lp) = (clip(), clip());
        bank.smg = vec![single.clone()];
        bank.ppsh = vec![single.clone()];
        // No loop loaded: the single shot still sounds.
        assert_eq!(
            m38_weapon_pool(&bank, WeaponSound::Mp40),
            &[single.clone()][..]
        );
        bank.mp40_burst = vec![lp.clone()];
        bank.ppsh_burst = vec![lp.clone()];
        assert_eq!(m38_weapon_pool(&bank, WeaponSound::Mp40), &[lp.clone()][..]);
        assert_eq!(m38_weapon_pool(&bank, WeaponSound::Ppsh), &[lp][..]);
        // The per-shot rifle path keeps its single shots.
        assert_eq!(bank.smg, vec![single]);
        assert!(
            weapon_route_for_stem(
                "eg_pioneer_mp40_smg_mp",
                Faction::Wehrmacht,
                "pioneer_squad_mp"
            )
            .is_some_and(|r| r.sound == WeaponSound::Mp40 && r.family.is_burst())
        );
    }

    /// BUG-084: the burst pools hold exactly the clips the retail `*_fire.bsc` cues
    /// play, and nothing else.
    #[test]
    fn bug084_retail_smg_burst_pools_match_the_fire_cues() {
        let Some(vfs) = retail_vfs() else {
            eprintln!("skipping: CoH2 install not found");
            return;
        };
        let refs = |bsc: &str, within: &str| -> std::collections::BTreeSet<String> {
            let raw = vfs.read(bsc).expect(bsc);
            let mut out = std::collections::BTreeSet::new();
            let mut i = 0;
            while let Some(at) = raw[i..].windows(8).position(|w| w == b"weapons\\") {
                let start = i + at;
                let end = raw[start..]
                    .iter()
                    .position(|b| !(b.is_ascii_alphanumeric() || *b == b'_' || *b == b'\\'))
                    .map_or(raw.len(), |n| start + n);
                let r = String::from_utf8_lossy(&raw[start..end]).replace('\\', "/");
                if r.contains(within) {
                    out.insert(format!("data/sound/wav/{r}.smf"));
                }
                i = end;
            }
            out
        };
        let smf: Vec<String> = vfs
            .iter()
            .filter(|e| e.vfs_path.ends_with(".smf"))
            .map(|e| e.vfs_path.clone())
            .collect();
        for (bsc, within, pred, n) in [
            (
                "data/sound/weapons/german/mp40_smg/mp40_fire.bsc",
                "/mp40_shots/",
                is_mp40_burst_loop as fn(&str) -> bool,
                2,
            ),
            (
                "data/sound/weapons/ppsh_41/ppsh_41_fire.bsc",
                "/ppsh_41_fire/",
                is_ppsh_burst_loop,
                4,
            ),
        ] {
            let cue = refs(bsc, within);
            let pool: std::collections::BTreeSet<String> =
                smf.iter().filter(|p| pred(p)).cloned().collect();
            assert_eq!(pool, cue, "{bsc}");
            assert_eq!(pool.len(), n, "{bsc}");
        }
    }

    // -----------------------------------------------------------------------------
    // BUG-134: "US soldiers using russian voice lines". Every speech path, every army.
    // -----------------------------------------------------------------------------

    /// The live bank uploaded into a scratch asset store, plus the archive path(s) of
    /// every decoded speech clip keyed by its bytes, so a handle names its file.
    struct LiveSpeechBank {
        bank: AudioBank,
        assets: Assets<AudioSource>,
        by_bytes: HashMap<u64, Vec<String>>,
    }

    fn bytes_key(b: &[u8]) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        b.hash(&mut h);
        h.finish()
    }

    fn live_speech_bank() -> Option<LiveSpeechBank> {
        let vfs = retail_vfs()?;
        let mut pre = PreloadedAudioBank::load(&vfs);
        let mut assets = Assets::<AudioSource>::default();
        let bank = AudioBank::upload(&mut pre, &mut assets);
        let mut by_bytes: HashMap<u64, Vec<String>> = HashMap::new();
        for e in vfs.iter() {
            let p = &e.vfs_path;
            if !p.ends_with(".smf") || !p.contains("/speech/") {
                continue;
            }
            let Some(d) = vfs.read(p).ok().and_then(|raw| decode_smf(&raw)) else {
                continue;
            };
            by_bytes.entry(bytes_key(&d)).or_default().push(p.clone());
        }
        Some(LiveSpeechBank {
            bank,
            assets,
            by_bytes,
        })
    }

    /// Whether clip `name` is one of `faction`'s own: by its race prefix, or as a line of the
    /// OKW's Jaegers, the one cast retail files under the other German army.
    fn files_with(name: &str, faction: Faction) -> bool {
        race_faction(name) == Some(faction)
            || (faction == Faction::Okw && name.starts_with(Speaker::WbJaeger.clip_code()))
    }

    impl LiveSpeechBank {
        /// Archive paths behind a pool's handles. A clip that is not speech maps to none.
        fn paths(&self, pool: &[Handle<AudioSource>]) -> Vec<String> {
            let mut out = Vec::new();
            for h in pool {
                let src = self.assets.get(h).expect("uploaded clip");
                if let Some(ps) = self.by_bytes.get(&bytes_key(&src.bytes)) {
                    out.extend(ps.iter().cloned());
                }
            }
            out
        }

        /// Asserts every speech clip in `pool` is `faction`'s own: its file name carries
        /// that army's race prefix, and no Soviet file or folder reaches another army.
        /// Returns how many clips it checked.
        fn assert_army(&self, faction: Faction, pool: &[Handle<AudioSource>], what: &str) -> usize {
            let paths = self.paths(pool);
            for p in &paths {
                let name = p.rsplit('/').next().unwrap();
                assert!(files_with(name, faction), "BUG-134 {faction:?} {what}: {p}");
                if faction != Faction::Soviet {
                    assert!(!name.starts_with("sb_"), "BUG-134 {faction:?} {what}: {p}");
                    assert!(!p.contains("/soviet/"), "BUG-134 {faction:?} {what}: {p}");
                }
            }
            paths.len()
        }
    }

    /// Every USF squad the retail game fields, by its `sbps`, with the roles the sim
    /// gives it, plus the squads the task names (Stuart, Sherman, M8 Scott, Jackson,
    /// Ambulance, M2HB, M1 57 mm, mortar, Lieutenant, Captain, Major ...).
    fn usf_squads() -> Vec<(SquadRole, &'static str, &'static str, bool)> {
        use SquadRole as R;
        let mut v = vec![
            (R::LineInfantry, "riflemen_squad_mp", "Riflemen", false),
            (R::Pioneer, "rear_echelon_squad_mp", "Rear Echelon Troops", false),
            (R::EliteInfantry, "paratrooper_squad_mp", "Paratroopers", false),
            (R::EliteInfantry, "pathfinder_squad_mp", "Pathfinders", false),
            (R::EliteInfantry, "lieutenant_squad_mp", "Lieutenant", false),
            (R::EliteInfantry, "captain_squad_mp", "Captain", false),
            (R::EliteInfantry, "major_squad_mp", "Major", false),
            (R::Pioneer, "engineer_squad_mp", "Assault Engineers", false),
            (R::MachineGun, "m2hb_50cal_hmg_squad_mp", "M2HB .50 cal Heavy Machine Gun", false),
            (R::AtGun, "m1_57mm_at_gun_squad_mp", "M1 57mm Anti-Tank Gun", false),
            (R::Mortar, "m1_81mm_mortar_squad_mp", "M1 81mm Mortar Team", true),
            (R::LightTank, "m5a1_stuart_squad_mp", "M5A1 Stuart Light Tank", false),
            (R::LightTank, "m4a3_sherman_squad_mp", "M4A3 Sherman Medium Tank", false),
            (R::AssaultGun, "m8a1_howitzer_motor_carriage_squad_mp", "M8 Scott", false),
            (R::TankDestroyer, "m36_jackson_squad_mp", "M36 Jackson", false),
            (R::Halftrack, "m3a1_ambulance_squad_mp", "WC54 Ambulance", false),
            (R::ScoutVehicle, "m20_utility_car_squad_mp", "M20 Utility Car", false),
            (R::Halftrack, "m15a1_aagun_halftrack_squad_mp", "M15A1 AA Halftrack", false),
            (R::LineInfantry, "vehicle_crew_squad_mp", "Vehicle Crew", false),
        ];
        for row in crate::gui::squad_asset_audit::RETAIL_SQUAD_ASSETS
            .iter()
            .filter(|r| r.faction == Faction::UsForces)
        {
            for role in crate::gui::squad_asset_audit::ALL_SQUAD_ROLES {
                v.push((role, row.sbps, row.screen_name, role == R::Mortar));
            }
        }
        v
    }

    /// Every select, order, cast line, shout, pin, under-fire, chatter, announcer,
    /// unit-ready, intel and casualty pool a `faction` player can hear, checked against
    /// the live archive: only that army's clips. Returns clips checked.
    fn bug134_assert_army_speech(live: &LiveSpeechBank, faction: Faction) -> usize {
        let b = &live.bank;
        let mut n = 0;
        let mut squads: Vec<(SquadRole, &str, &str, bool)> = Vec::new();
        for row in crate::gui::squad_asset_audit::RETAIL_SQUAD_ASSETS
            .iter()
            .filter(|r| r.faction == faction)
        {
            for role in crate::gui::squad_asset_audit::ALL_SQUAD_ROLES {
                squads.push((role, row.sbps, row.screen_name, role == SquadRole::Mortar));
            }
        }
        // A squad of another army fielded under this player (captured, or a stem the
        // table lacks) still speaks this player's army.
        for row in crate::gui::squad_asset_audit::RETAIL_SQUAD_ASSETS
            .iter()
            .filter(|r| r.faction != faction)
            .step_by(7)
        {
            squads.push((SquadRole::LineInfantry, row.sbps, row.screen_name, false));
            squads.push((SquadRole::LightTank, row.sbps, row.screen_name, false));
        }
        if faction == Faction::UsForces {
            squads.extend(usf_squads());
        }
        squads.push((SquadRole::LineInfantry, "", "", false));
        for (role, sbps, name, mortar) in squads {
            let what = format!("{role:?} {sbps} {name}");
            for order in [false, true] {
                n += live.assert_army(
                    faction,
                    m38_unit_voice_pool(b, faction, role, sbps, name, mortar, order),
                    &format!("{what} bark order={order}"),
                );
                n += live.assert_army(
                    faction,
                    squad_voice_pool(b, faction, role, sbps, name, mortar, order),
                    &format!("{what} legacy bark order={order}"),
                );
            }
            let speaker = speaker_for_squad(faction, role, sbps, name, mortar);
            assert_eq!(speaker.faction(), faction, "{what}: {speaker:?}");
            for line in VoiceLine::ALL {
                n += live.assert_army(
                    faction,
                    m38_voice_pool(b, speaker, line),
                    &format!("{what} {speaker:?} {line:?}"),
                );
            }
            for route in squad_voice_routes(faction, role, sbps, name, mortar)
                .into_iter()
                .flatten()
            {
                assert_eq!(route.faction(), faction, "{what}: {route:?}");
            }
            let code = unit_ready_code(faction, role, sbps, name, mortar);
            n += live.assert_army(
                faction,
                announcer_pool(b, faction, AnnouncerCue::UnitReady(faction, code)),
                &format!("{what} unit ready {code}"),
            );
        }
        for shout in Shout::ALL {
            n += live.assert_army(faction, shout_pool(b, faction, shout), &format!("{shout:?}"));
        }
        n += live.assert_army(faction, pin_voice_pool(b, faction), "legacy pin");
        n += live.assert_army(faction, combat_chatter_pool(b, faction), "near-shot chatter");
        let i = faction_index(faction);
        n += live.assert_army(faction, &b.m31.under_fire_inf[i], "under fire (infantry)");
        n += live.assert_army(faction, &b.m31.under_fire_tank[i], "under fire (tank)");
        n += live.assert_army(
            faction,
            trigger_voice_pool(b, TriggerVoice::Casualty(faction)),
            "casualty",
        );
        for line in IntelLine::ALL {
            n += live.assert_army(faction, m38_intel_pool(b, faction, line), &format!("{line:?}"));
            n += live.assert_army(
                faction,
                announcer_pool(b, faction, AnnouncerCue::Intel(faction, line)),
                &format!("announcer {line:?}"),
            );
        }
        // Points, tickets and the base: each says its own thing, and every army recorded it.
        let mut state_of_play = HashSet::new();
        for line in &IntelLine::ALL[11..] {
            let pool = m38_intel_pool(b, faction, *line);
            assert!(!pool.is_empty(), "{faction:?}: no {line:?}");
            assert!(state_of_play.insert(pool[0].id()), "{faction:?}: {line:?} is another cue's line");
        }
        for code in unit_ready_codes(faction) {
            n += live.assert_army(
                faction,
                announcer_pool(b, faction, AnnouncerCue::UnitReady(faction, code)),
                &format!("unit ready {code}"),
            );
        }
        use AnnouncerCue as A;
        for cue in [
            A::Conscript,
            A::Engineer,
            A::Maxim,
            A::Mortar,
            A::AtGun,
            A::T34,
            A::T70,
            A::Scout,
            A::Halftrack,
            A::Guards,
            A::Shocks,
            A::Kv1,
            A::Is2,
            A::PointLost,
            A::SectorLost,
            A::Enemy300,
            A::Enemy200,
            A::Enemy100,
            A::Enemy50,
            A::Enemy25,
            A::Friendly300,
            A::Friendly200,
            A::Friendly100,
            A::Friendly50,
            A::Friendly25,
            A::Victory,
            A::Defeat,
            A::HqUnderAttack,
            A::AbilityReady,
        ] {
            n += live.assert_army(faction, announcer_pool(b, faction, cue), &format!("{cue:?}"));
        }
        for vb in VehicleVoiceBank::ALL.iter().filter(|vb| vb.faction() == faction) {
            for order in [false, true] {
                n += live.assert_army(
                    faction,
                    b.vehicle_voice.pool(*vb, order),
                    &format!("{vb:?} order={order}"),
                );
            }
        }
        if faction != Faction::Soviet {
            // The Soviet-only extras stay Soviet: never reachable for another army.
            assert!(faction_speech(b, faction).is_some(), "{faction:?}");
        }
        n
    }

    /// BUG-134 live: every USF squad (Riflemen, Rear Echelon, Paratroopers, Pathfinders,
    /// Lieutenant, Captain, Major, Stuart, Sherman, M8 Scott, Jackson, Ambulance, vehicle
    /// crew, M2HB, M1 57 mm, mortar) and every army's every speech pool resolve only to
    /// that army's clips. Zero `sb_` lines for a US player.
    #[test]
    fn bug134_live_every_army_speaks_only_its_own_clips() {
        let Some(live) = live_speech_bank() else {
            eprintln!("skipping: CoH2 install not found");
            return;
        };
        let mut total = 0;
        for faction in FACTIONS {
            let n = bug134_assert_army_speech(&live, faction);
            assert!(n > 0, "{faction:?}: no speech clip resolved");
            eprintln!("BUG-134 {faction:?}: {n} speech clips checked");
            total += n;
        }
        // USF hears its own cast on every core line.
        let b = &live.bank;
        for (role, sbps, name, mortar) in usf_squads().into_iter().take(19) {
            for order in [false, true] {
                let pool = m38_unit_voice_pool(b, Faction::UsForces, role, sbps, name, mortar, order);
                assert!(!pool.is_empty(), "USF {sbps} order={order}: silent");
                let paths = live.paths(pool);
                assert!(!paths.is_empty(), "USF {sbps}: no speech path");
                assert!(
                    paths.iter().all(|p| p.rsplit('/').next().unwrap().starts_with("ab_")),
                    "USF {sbps}: {paths:?}"
                );
            }
        }
        for shout in Shout::ALL {
            assert!(
                !shout_pool(b, Faction::UsForces, shout).is_empty(),
                "USF {shout:?}: silent"
            );
        }
        eprintln!("BUG-134 total: {total} speech clips checked");
    }

    /// Every sim voice trigger a squad can raise, by squad, owner and team.
    fn bug134_events(
        w: &poz2_sim::SimWorld,
        id: u32,
    ) -> Vec<poz2_sim::VoiceTriggerEvent> {
        use poz2_sim::VoiceTriggerEvent as E;
        let sq = &w.squads[&id];
        let (owner, team, role, x, z) = (sq.owner, sq.team, sq.role, sq.x, sq.z);
        vec![
            E::GrenadeIncoming { team, target_squad: id, x, z, is_satchel: false },
            E::ModelLost { squad_id: id, team, owner, x, z },
            E::SquadWiped { team, owner, display_name: sq.display_name.clone(), role, x, z },
            E::VetGained { squad_id: id, team, owner, level: 1, x, z },
            E::UpgradeComplete { squad_id: id, owner, team, upgrade_name: "BAR".into(), x, z },
            E::VehicleCritical {
                squad_id: id,
                owner,
                team,
                critical: poz2_sim::VehicleCritical::EngineDamaged,
                x,
                z,
            },
            E::RepairStarted { squad_id: id, owner, team, x, z },
            E::RepairComplete { squad_id: id, owner, team, x, z },
            E::EnemySpotted {
                spotter_id: id,
                spotter_team: team,
                target_role: SquadRole::LightTank,
                target_is_heavy: true,
                x,
                z,
            },
            E::EnemyKilled {
                killer_id: id,
                killer_team: team,
                victim_role: SquadRole::LineInfantry,
                victim_is_vehicle: false,
                x,
                z,
            },
            E::GarrisonEnter { squad_id: id, owner, x, z },
            E::GarrisonExit { squad_id: id, owner, x, z },
            E::WeaponCaptured { squad_id: id, owner, x, z },
            E::ResourceDenied { owner, kind: poz2_sim::ResourceDeniedKind::Popcap },
        ]
    }

    /// M62 live: all 17 voice triggers for every army's core squads. Each routed line is
    /// spoken in the squad's own army (file race prefix), no trigger one army voices is
    /// silent for another, and every army hears its own cast for each trigger it raises.
    #[test]
    fn m62_live_every_trigger_speaks_in_its_own_army_for_all_five() {
        use poz2_sim::VoiceTriggerEvent as E;
        let Some(live) = live_speech_bank() else {
            eprintln!("skipping: CoH2 install not found");
            return;
        };
        let roles = [
            SquadRole::LineInfantry,
            SquadRole::Pioneer,
            SquadRole::MachineGun,
            SquadRole::Mortar,
            SquadRole::AtGun,
            SquadRole::Sniper,
            SquadRole::LightTank,
            SquadRole::ScoutVehicle,
        ];
        let mut voiced: HashMap<Faction, std::collections::BTreeSet<String>> = HashMap::new();
        let mut checked = 0;
        for faction in FACTIONS {
            let mut w = m31_world();
            w.players[0].faction = faction;
            for role in roles {
                let Some(id) = w.spawn_squad(0, role) else {
                    continue;
                };
                let (team, x, z) = {
                    let sq = &w.squads[&id];
                    (sq.team, sq.x, sq.z)
                };
                let mut events = bug134_events(&w, id);
                // Each army's own kit: retail Soviet speaks a generic `upc_gengen` line
                // only for the Penal Battalion, so a Soviet "BAR" is silent as in retail.
                let kit = match faction {
                    Faction::Soviet => "conscript_ppsh_upgrade_mp",
                    Faction::Wehrmacht => "grenadier_mg42_lmg_mp",
                    Faction::UsForces => "riflemen_bar_upgrade_mp",
                    Faction::Okw => "volksgrenadier_stg44_mp",
                    Faction::British => "tommy_bren_lmg_mp",
                };
                events.push(E::UpgradeComplete {
                    squad_id: id,
                    owner: 0,
                    team,
                    upgrade_name: kit.into(),
                    x,
                    z,
                });
                events.push(E::CaptureComplete { team, point_id: 0, x, z });
                events.push(E::BuildingComplete {
                    owner: 0,
                    team,
                    kind: BuildingKind::BaseBunker,
                    x,
                    z,
                });
                for kind in [
                    poz2_sim::ResourceDeniedKind::Manpower,
                    poz2_sim::ResourceDeniedKind::Munitions,
                    poz2_sim::ResourceDeniedKind::Fuel,
                ] {
                    events.push(E::ResourceDenied { owner: 0, kind });
                }
                for ev in &events {
                    let Some(route) = m38_trigger_route(&w, ev, 0) else {
                        continue;
                    };
                    for v in [route.voice, route.alt].into_iter().flatten() {
                        assert_eq!(trigger_voice_army(v), faction, "{faction:?} {role:?} {ev:?}: {v:?}");
                        let pool = trigger_voice_pool(&live.bank, v);
                        for p in live.paths(pool) {
                            let name = p.rsplit('/').next().unwrap();
                            assert!(files_with(name, faction), "{faction:?} {role:?} {:?}: {p}", route.kind);
                            checked += 1;
                        }
                        if !pool.is_empty() {
                            voiced.entry(faction).or_default().insert(format!("{:?}", route.kind));
                        }
                    }
                }
            }
        }
        let all: std::collections::BTreeSet<String> = voiced.values().flatten().cloned().collect();
        for faction in FACTIONS {
            let got = voiced.get(&faction).cloned().unwrap_or_default();
            // Retail British infantry record no "man down" (`kil`) line and no `cas`
            // chatter (only their tank crews do), so a lost Tommy is silent in retail.
            let missing: Vec<&String> = all
                .difference(&got)
                .filter(|k| !(faction == Faction::British && k.as_str() == "ModelLost"))
                .collect();
            eprintln!("M62 voice {faction:?}: {} triggers voiced, missing {missing:?}", got.len());
            assert!(missing.is_empty(), "{faction:?} is silent on {missing:?}");
        }
        assert!(all.len() >= 15, "{all:?}");
        assert!(checked > 200, "{checked}");
    }

    /// The army a trigger voice speaks with.
    fn trigger_voice_army(v: TriggerVoice) -> Faction {
        match v {
            TriggerVoice::Voice(s, _) => s.faction(),
            TriggerVoice::Intel(f, _) | TriggerVoice::Casualty(f) => f,
        }
    }

    /// BUG-134: a USF player beside a Soviet AI ally, against a Soviet enemy. Only the
    /// player's own US squads ever speak, always in an `ab_` cast: no enemy or allied
    /// Soviet squad raises a select, pin, under-fire, trigger, chatter or "unit ready"
    /// line in the American player's ears.
    #[test]
    fn bug134_usf_player_never_hears_soviet_squads() {
        let mut w = m31_world();
        w.players[0].faction = Faction::UsForces;
        w.players[1].faction = Faction::Soviet;
        let mut ally = w.players[0].clone();
        ally.id = 2;
        ally.faction = Faction::Soviet;
        w.players.push(ally);
        let local = 0u8;
        let mut own = Vec::new();
        for (role, sbps, name) in [
            (SquadRole::LineInfantry, "riflemen_squad_mp", "Riflemen"),
            (SquadRole::Pioneer, "rear_echelon_squad_mp", "Rear Echelon Troops"),
            (SquadRole::MachineGun, "m2hb_50cal_hmg_squad_mp", "M2HB"),
            (SquadRole::LightTank, "m4a3_sherman_squad_mp", "M4A3 Sherman"),
        ] {
            let id = w.spawn_squad(0, role).unwrap();
            let sq = w.squads.get_mut(&id).unwrap();
            sq.retail_squad = sbps.into();
            sq.display_name = name.into();
            own.push(id);
        }
        let mut soviet = Vec::new();
        for (pid, role) in [
            (1u8, SquadRole::LineInfantry),
            (1, SquadRole::LightTank),
            (2, SquadRole::LineInfantry),
            (2, SquadRole::MachineGun),
        ] {
            let id = w.spawn_squad(pid, role).unwrap();
            w.squads.get_mut(&id).unwrap().retail_squad = "conscript_squad_mp".into();
            soviet.push(id);
        }
        for (i, id) in own.iter().chain(soviet.iter()).enumerate() {
            put(&mut w, *id, 20.0 + i as f32 * 40.0, 20.0);
        }
        assert_eq!(w.squads[&soviet[2]].team, w.squads[&own[0]].team, "ally shares the team");

        // Sim voice triggers: Soviet squads (enemy or ally) are never heard.
        let mut own_routes = 0;
        for id in &soviet {
            for ev in bug134_events(&w, *id) {
                let r = m38_trigger_route(&w, &ev, local);
                assert!(
                    r.is_none_or(|r| r.voice.is_none() && r.alt.is_none()),
                    "Soviet squad {id} spoke on {ev:?}: {r:?}"
                );
                assert!(m38_trigger_routes(&w, std::slice::from_ref(&ev), local).iter().all(
                    |r| r.voice.is_none() && r.alt.is_none()
                ));
            }
            assert!(suppression_speaker(&w, local, &w.squads[id]).is_none());
        }
        for id in &own {
            for ev in bug134_events(&w, *id) {
                let Some(r) = m38_trigger_route(&w, &ev, local) else {
                    continue;
                };
                for v in r.voice.into_iter().chain(r.alt) {
                    assert_eq!(trigger_voice_army(v), Faction::UsForces, "{ev:?}: {v:?}");
                    if let TriggerVoice::Voice(s, _) = v {
                        assert!(s.code().starts_with("ab_"), "{ev:?}: {s:?}");
                    }
                    own_routes += 1;
                }
            }
            let (faction, speaker) = suppression_speaker(&w, local, &w.squads[id]).unwrap();
            assert_eq!(faction, Faction::UsForces);
            assert!(speaker.code().starts_with("ab_"), "{speaker:?}");
        }
        assert!(own_routes >= 20, "USF trigger voices: {own_routes}");

        // Under fire: only the local player's squads are watched.
        let mut vitals = HashMap::new();
        squads_newly_under_fire(&mut vitals, &w, local);
        for id in own.iter().chain(soviet.iter()) {
            let sq = w.squads.get_mut(id).unwrap();
            sq.suppression = 0.9;
            sq.last_combat_tick = Some(w.tick);
            if let Some(hp) = sq.model_hps.first_mut() {
                *hp *= 0.5;
            }
        }
        for id in squads_newly_under_fire(&mut vitals, &w, local) {
            assert!(own.contains(&id), "under fire for a Soviet squad {id}");
        }

        // "Unit ready": the ally's and the enemy's fresh Soviet squads stay unannounced;
        // the player's own new US squad is announced by the US announcer.
        let mut known = HashSet::new();
        let mut seeded = false;
        assert!(fresh_unit_ready_cues(&w, local, Faction::UsForces, &mut known, &mut seeded).is_empty());
        let fresh_ally = w.spawn_squad(2, SquadRole::LineInfantry).unwrap();
        let fresh_enemy = w.spawn_squad(1, SquadRole::LineInfantry).unwrap();
        assert!(
            fresh_unit_ready_cues(&w, local, Faction::UsForces, &mut known, &mut seeded).is_empty(),
            "ally {fresh_ally} / enemy {fresh_enemy} announced to the USF player"
        );
        let fresh_own = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
        w.squads.get_mut(&fresh_own).unwrap().retail_squad = "riflemen_squad_mp".into();
        let cues = fresh_unit_ready_cues(&w, local, Faction::UsForces, &mut known, &mut seeded);
        assert_eq!(cues.len(), 1, "{cues:?}");
        assert!(matches!(cues[0], AnnouncerCue::UnitReady(Faction::UsForces, _)), "{cues:?}");

        // Battle chatter: a fight between the Soviet ally and the Soviet enemy is not
        // the American player's; their own squads' fights are.
        let enemy_at = (w.squads[&soviet[0]].x, w.squads[&soviet[0]].z);
        let own_at = (w.squads[&own[0]].x, w.squads[&own[0]].z);
        assert!(!chatter_is_local_fight(&w, local, Some(2), enemy_at));
        assert!(!chatter_is_local_fight(&w, local, Some(1), enemy_at));
        assert!(!chatter_is_local_fight(&w, local, None, enemy_at));
        assert!(chatter_is_local_fight(&w, local, Some(0), enemy_at));
        assert!(chatter_is_local_fight(&w, local, Some(1), own_at));

        // Every bark, cast line and shout a USF squad can reach is an American cast.
        for id in &own {
            let sq = &w.squads[id];
            for faction in [Faction::UsForces] {
                for route in squad_voice_routes(faction, sq.role, &sq.retail_squad, &sq.display_name, false)
                    .into_iter()
                    .flatten()
                {
                    assert_eq!(route.faction(), Faction::UsForces, "{route:?}");
                }
            }
        }
    }

    /// BUG-134: the announcer serves the local player's team, not team 0. A player on
    /// team 1 hears their own HQ, their own victory and the enemy's tickets as the enemy's.
    #[test]
    fn bug134_announcer_follows_the_local_team() {
        assert_eq!(vp_cue(true, 300), AnnouncerCue::Enemy300);
        assert_eq!(vp_cue(true, 50), AnnouncerCue::Enemy50);
        assert_eq!(vp_cue(false, 200), AnnouncerCue::Friendly200);
        assert_eq!(vp_cue(false, 100), AnnouncerCue::Friendly100);
        let mut w = m31_world();
        w.players[1].faction = Faction::UsForces;
        assert_eq!(local_team(&w, 1), w.players[1].team);
        assert_eq!(local_team(&w, 0), w.players[0].team);
        assert_eq!(local_team(&w, 9), 0);
        if let Some(hq) = local_hq(&w, 1) {
            assert!(hq.owner == 1 || hq.team == w.players[1].team, "{:?}", hq.kind);
        }
        if let Some(hq) = local_hq(&w, 0) {
            assert!(hq.owner == 0 || hq.team == w.players[0].team);
        }
    }

    /// Far from the camera only the player's own side stirs the music, on either team: its
    /// shots, its rockets, its fires and what goes off beside its men.
    #[test]
    fn a_far_fight_stirs_the_music_of_the_side_that_is_in_it() {
        const FAR: f32 = 4_000.0;
        type Stage = fn(&mut poz2_sim::SimWorld, u8);
        let stages: [(&str, Stage); 4] = [
            ("a shot", |w, team| w.last_shots = vec![m62_shot((FAR, 0.0), team, true)]),
            ("a rocket", |w, team| {
                let rocket = m66_shell("Katyusha Rocket Truck", SquadRole::RocketArtillery, false, None);
                let (start_x, target_x) = (FAR, FAR + 80.0);
                w.grenades = vec![poz2_sim::ActiveGrenade { owner_team: team, source_player: team, start_x, target_x, ..rocket }];
            }),
            ("a fire", |w, team| {
                w.fire_zones = vec![poz2_sim::FireZone {
                    id: 9,
                    x: FAR,
                    z: 0.0,
                    radius: 4.0,
                    owner_team: team,
                    ttl_ticks: 40,
                    max_ttl_ticks: 40,
                    dps: 5.0,
                    source_player: team,
                    source_name: String::new(),
                    source_role: SquadRole::LineInfantry,
                    source_mortar: false,
                    source_squad: None,
                }];
            }),
            ("a blast", |w, team| {
                for squad in w.squads.values_mut() {
                    (squad.x, squad.z) = if squad.team == team { (FAR, 0.0) } else { (-FAR, 0.0) };
                }
                w.explosions = vec![poz2_sim::ExplosionEvent { x: FAR, z: 0.0, radius: 6.0, remaining_secs: 0.65 }];
            }),
        ];
        for (local, team) in [(0u8, 0u8), (0, 1), (1, 0), (1, 1)] {
            for (what, stage) in &stages {
                let mut world = sounding_world();
                let mut sim = world.resource_mut::<SimResource>();
                sim.local_player_id = local;
                for owner in [0, 1] {
                    sim.world.spawn_squad(owner, SquadRole::LineInfantry).expect("a squad");
                }
                assert_eq!(sim.world.players.iter().map(|p| p.team).collect::<Vec<_>>(), [0, 1]);
                hear(&mut world, &[]);
                assert_eq!(world.resource::<AudioDirector>().combat_intensity, 0.0, "a quiet start");
                let mut sim = world.resource_mut::<SimResource>();
                sim.world.tick += 1;
                stage(&mut sim.world, team);
                hear(&mut world, &[]);
                let stirred = world.resource::<AudioDirector>().combat_intensity > 0.0;
                assert_eq!(stirred, team == local, "{what} of team {team}, heard by a player of team {local}");
            }
        }
    }

    // -----------------------------------------------------------------------------------
    // M62 Wave 1A: five-army live retail audio audit
    // -----------------------------------------------------------------------------------

    /// One shot from an emplacement's centre, as `fire_field_defenses` sends it.
    fn m62_shot(from: (f32, f32), team: u8, is_cannon: bool) -> ShotEvent {
        ShotEvent {
            from,
            to: (from.0, from.1 + 20.0),
            team,
            is_cannon,
            hit: true,
            penetrated: true,
            is_sniper: false,
            sniper_kill: false,
            weapon_stem: Default::default(),
            ..Default::default()
        }
    }

    fn m62_defense(id: u32, faction: Faction, kind: FieldDefenseKind, x: f32) -> poz2_sim::FieldDefense {
        poz2_sim::FieldDefense {
            id,
            owner: 0,
            team: 0,
            faction,
            kind,
            x,
            z: 0.0,
            yaw: 0.0,
            hp: 1_000.0,
            max_hp: 1_000.0,
            build_progress: 1.0,
            build_time_secs: 1.0,
            fire_cd: 0.0,
            destroyed: false,
            bunker_upgrade: poz2_sim::BunkerUpgrade::Mg,
            point_index: None,
            squares_built: 0,
            squares_target: 0,
            square_mines: Vec::new(),
        }
    }

    /// M62-A: the Bofors emplacement's shot carried no stem and matched no emplacement,
    /// so it fired the British tank cannon (or the rifle of the sapper beside it). The
    /// sim's own Bofors shots now route to its retail 40 mm report, and the mortar pit
    /// and MG bunker to their own weapons, never the squad next to them.
    #[test]
    fn m62_bofors_mortar_pit_and_mg_bunker_fire_their_own_weapons() {
        let mut w = m31_world();
        let sapper = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
        let enemy = w.spawn_squad(1, SquadRole::LineInfantry).unwrap();
        put(&mut w, sapper, 1.0, 0.5);
        put(&mut w, enemy, 0.0, 25.0);
        w.squads.get_mut(&sapper).unwrap().hold_fire = true;
        w.squads.get_mut(&enemy).unwrap().hold_fire = true;
        w.field_defenses.push(m62_defense(7_100, Faction::British, FieldDefenseKind::Bofors, 0.0));
        let mut seen = std::collections::BTreeSet::new();
        for _ in 0..(6 * poz2_sim::SIM_TICK_HZ) {
            w.step();
            for shot in w.last_shots.clone() {
                if shot.team != 0 || shot.from != (0.0, 0.0) {
                    continue;
                }
                let e = emplacement_weapon(&w, &shot).expect("the Bofors's shot");
                assert_eq!(e.weapon, EmplacementWeapon::Gun(AtGunKind::Bofors));
                assert_eq!(e.weapon.role(), SquadRole::AtGun);
                seen.insert("bofors");
            }
        }
        assert!(seen.contains("bofors"), "the Bofors never fired");

        // Each army's mortar pit is its own tube; an MG bunker is its army's HMG.
        for (i, (faction, want)) in [
            (Faction::Soviet, WeaponSound::Mortar120),
            (Faction::British, WeaponSound::Mortar3Inch),
            (Faction::Wehrmacht, WeaponSound::MortarGrw34),
            (Faction::UsForces, WeaponSound::Mortar82),
            (Faction::Okw, WeaponSound::MortarGrw34),
        ]
        .into_iter()
        .enumerate()
        {
            let x = 100.0 + i as f32 * 20.0;
            let id = 7_200 + i as u32;
            w.field_defenses.push(m62_defense(id, faction, FieldDefenseKind::MortarPit, x));
            let e = emplacement_weapon(&w, &m62_shot((x, 0.0), 0, true)).expect("pit");
            assert_eq!(
                e.weapon,
                EmplacementWeapon::Route(WeaponRoute {
                    sound: want,
                    family: WeaponFamily::Mortar
                }),
                "{faction:?}"
            );
            assert_eq!(e.weapon.role(), SquadRole::Mortar);
            assert_eq!(mortar_pit_sound(faction), want);
        }
        w.field_defenses.push(m62_defense(7_300, Faction::Wehrmacht, FieldDefenseKind::Bunker, 300.0));
        let mg = emplacement_weapon(&w, &m62_shot((300.0, 0.0), 0, false)).expect("bunker");
        assert_eq!(mg.weapon, EmplacementWeapon::Hmg);
        assert_eq!(mg.weapon.role(), SquadRole::MachineGun);
        assert_eq!(team_hmg_kind(Faction::Wehrmacht, ""), HmgKind::Mg42);
        // The other team's shot, a squad's stemmed shot and a cannon from a bunker are
        // never taken for an emplacement's.
        assert!(emplacement_weapon(&w, &m62_shot((0.0, 0.0), 1, true)).is_none());
        let mut stemmed = m62_shot((0.0, 0.0), 0, true);
        stemmed.weapon_stem = "lee_enfield_rifle_grenade_mp".into();
        assert!(emplacement_weapon(&w, &stemmed).is_none());
        assert!(emplacement_weapon(&w, &m62_shot((300.0, 0.0), 0, true)).is_none());
    }

    /// M62-B: the OKW HQ's flak emplacement (`flak_emplacement_base`) fired the MG34
    /// loop through the base-bunker path, and a base bunker with a squad beside it fired
    /// that squad's rifle. The OKW base flak is now the retail 20 mm, the others their
    /// army's HMG, matched by the bunker's own centre.
    #[test]
    fn m62_base_bunkers_fire_their_own_weapon_not_the_nearest_squad() {
        let mut w = m31_world();
        let template = w.buildings[0].clone();
        for (i, faction) in [Faction::Okw, Faction::Wehrmacht].into_iter().enumerate() {
            w.players[0].faction = faction;
            let mut b = template.clone();
            b.id = 9_900 + i as u32;
            b.kind = BuildingKind::BaseBunker;
            b.owner = 0;
            b.team = 0;
            b.x = 400.0;
            b.z = 400.0;
            w.buildings.retain(|o| o.kind != BuildingKind::BaseBunker);
            w.buildings.push(b);
            let rifle = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
            put(&mut w, rifle, 401.0, 400.5);
            let shot = m62_shot((400.0, 400.0), 0, false);
            let e = emplacement_weapon(&w, &shot).expect("base defense");
            let want = if faction == Faction::Okw {
                EmplacementWeapon::Route(FLAK_EMPLACEMENT_ROUTE)
            } else {
                EmplacementWeapon::Hmg
            };
            assert_eq!(e.weapon, want, "{faction:?}");
            assert_eq!(e.owner, 0);
        }
    }

    /// M64 (BUG-217, BUG-218): the Jaeger G43s fire the retail G43 bank as rifles, and the
    /// Heavy Engineers' Vickers K the 57 ms Vickers K LMG bank, never the Vickers HMG loop.
    #[test]
    fn m64_jaeger_g43s_and_heavy_engineer_vickers_k_route_to_their_retail_banks() {
        use WeaponFamily as F;
        use WeaponSound as W;
        let route = |stem: &str, f: Faction| weapon_route_for_stem(stem, f, "").map(|r| (r.sound, r.family));
        assert_eq!(route("jaeger_g43_rifle_mp", Faction::Wehrmacht), Some((W::G43, F::Rifle)));
        assert_eq!(route("jaeger_panzergren_g43_rifle_mp", Faction::Wehrmacht), Some((W::G43, F::Rifle)));
        assert_eq!(route("infantry_vickers_k_machine_gun_mp", Faction::British), Some((W::VickersK, F::Lmg)));
        assert_eq!(route("infantry_vickers_k_machine_gun_mp", Faction::British).map(|r| r.0 == W::Vickers), Some(false));
    }

    /// M62-C: substring collisions and wrong banks in the stem router, each checked
    /// against the vehicle's or weapon's retail art (see the live test below).
    #[test]
    fn m62_weapon_stems_no_longer_collide() {
        use Faction as Fa;
        use WeaponFamily as F;
        use WeaponSound as W;
        let route = |stem: &str, f: Faction| weapon_route_for_stem(stem, f, "").map(|r| (r.sound, r.family));
        for (stem, faction, want) in [
            // `brummbar` holds `mm`: its MG42 fired the 150 mm demolition gun.
            ("mg42_turret_mounted_brummbar_mp", Fa::Wehrmacht, (W::Lmg42, F::VehicleMg)),
            // `120mm` holds `20mm`: the HM-38 fired the Luchs's 20 mm burst.
            ("hm_38_120mm_mortar_mp", Fa::Soviet, (W::Mortar120, F::Mortar)),
            ("hm_38_120mm_mortar_barrage_mp", Fa::Soviet, (W::Mortar120, F::Mortar)),
            ("pm41_82mm_mortar_mp", Fa::Soviet, (W::Mortar82, F::Mortar)),
            ("m1_81mm_mortar_mp", Fa::UsForces, (W::Mortar82, F::Mortar)),
            ("grw34_81mm_mortar_mp", Fa::Wehrmacht, (W::MortarGrw34, F::Mortar)),
            ("grw34_81mm_mortar_wg_mp", Fa::Okw, (W::MortarGrw34, F::Mortar)),
            ("grw34_81mm_mortar_halftrack_mp", Fa::Wehrmacht, (W::Mortar120, F::Mortar)),
            ("brit_3_inch_mortar_1_auto_10lb_he_mp", Fa::British, (W::Mortar3Inch, F::Mortar)),
            // The M8 Greyhound's 37 mm is the Ostwind's clips, not the Stuart's.
            ("m8_greyhound_m6_37mm_mp", Fa::UsForces, (W::Gun37Ostwind, F::LightGun)),
            ("m5a1_stuart_m6_37mm_mp", Fa::UsForces, (W::Gun37Us, F::LightGun)),
            // The Jagdpanzer IV is the Ostheer Panzer IV body, not the OKW medium gun.
            ("jagdpanzer_iv_pak_42_75mm_mp", Fa::Okw, (W::Gun75Pz4, F::MediumGun)),
            ("panzer_iv_kwk40_75mm_mp", Fa::Okw, (W::Gun75Okw, F::MediumGun)),
            // The Churchill (and Crocodile) is the Sherman 75 mm report.
            ("churchill_mk7_75mm_mp", Fa::British, (W::Gun75Sherman, F::MediumGun)),
            ("churchill_mk7_75mm_croc_mp", Fa::British, (W::Gun75Sherman, F::MediumGun)),
            // The Vickers K (infantry and tank pintle) is not the Vickers HMG.
            ("infantry_vickers_k_machine_gun_mp", Fa::British, (W::VickersK, F::Lmg)),
            ("sapper_vickers_k_machine_gun_mp", Fa::British, (W::VickersK, F::Lmg)),
            ("tank_vickers_k_pintle_mount_mp", Fa::British, (W::VickersK, F::VehicleMg)),
            ("vickers_hmg_mp", Fa::British, (W::Vickers, F::Hmg)),
            // British and US tank coaxials are the .30 cal `vehicle_30cal_fire`.
            ("cromwell_coaxial_vehicle_turret_mp", Fa::British, (W::Vehicle30Cal, F::VehicleMg)),
            ("comet_vehicle_hull_gun_mp", Fa::British, (W::Vehicle30Cal, F::VehicleMg)),
            ("sherman_m4a3_coaxial_vehicle_turret_mp", Fa::UsForces, (W::Vehicle30Cal, F::VehicleMg)),
            // Unchanged neighbours.
            ("luchs_kwk38_20mm_mp", Fa::Okw, (W::Ac20Luchs, F::Autocannon)),
            ("brummbar_150mm_mp", Fa::Wehrmacht, (W::Mortar150Brummbar, F::DemolitionGun)),
            ("elefant_88mm_gun_mp", Fa::Wehrmacht, (W::Gun88Elefant, F::HeavyGun)),
            ("sherman_m3_2inch_mortar_smoke_mp", Fa::UsForces, (W::Gun75Sherman, F::MediumGun)),
        ] {
            assert_eq!(route(stem, faction), Some(want), "{stem}");
        }
        assert!(WeaponFamily::Mortar.range() == SoundRange::Medium);
        assert!(!WeaponFamily::Mortar.is_burst() && !WeaponFamily::Mortar.is_cannon());
    }

    /// M62-D: a vehicle's ability round with no bank (or a crit stem shared by four
    /// vehicles) and a stemless shot (Target Weak Point, attack-ground) sound through the
    /// shooter's main gun; a crew sidearm and a coaxial keep their own.
    #[test]
    fn m62_ability_rounds_and_stemless_shots_use_the_shooters_main_gun() {
        let mut w = m31_world();
        let stug = w.spawn_squad(0, SquadRole::LightTank).unwrap();
        {
            let s = w.squads.get_mut(&stug).unwrap();
            s.weapon.weapon_stem = "stug_75mm_mp".into();
            s.weapon.is_cannon = true;
            s.retail_squad = "stug_iii_squad_mp".into();
        }
        let s = &w.squads[&stug];
        let route = |stem: &str, cannon: bool, sidearm: bool| {
            let mut shot = m62_shot((s.x, s.z), 0, cannon);
            shot.weapon_stem = stem.into();
            shot_weapon_route(&shot, Some(s), Faction::Wehrmacht, sidearm).map(|r| r.sound)
        };
        let stug_gun = Some(WeaponSound::Gun75Stug);
        assert_eq!(
            route("stug_elefant_pak40_pak43_brummbar_critical_shot_mp", true, false),
            stug_gun,
            "the shared crit shot played the Brummbar's 150 mm"
        );
        assert_eq!(route("panzer_iv_smoke_shot_mp", true, false), stug_gun);
        assert_eq!(route("", true, false), stug_gun, "Target Weak Point");
        assert_eq!(route("", false, false), None, "a stemless coaxial is no cannon");
        assert_eq!(route("mg42_turret_mounted_stugiv_mp", false, false), Some(WeaponSound::Lmg42));
        assert_eq!(route("", true, true), None, "a crew sidearm keeps its own");
        // A towed gun or infantry keeps its own stem.
        assert_eq!(
            weapon_route_for_stem("stug_elefant_pak40_pak43_brummbar_critical_shot_mp", Faction::Wehrmacht, "")
                .map(|r| r.sound),
            Some(WeaponSound::Mortar150Brummbar)
        );
    }

    /// M62-E: every army's mortar shell launched with the Soviet 120 mm thump.
    #[test]
    fn m62_mortar_shells_launch_with_their_own_tube() {
        let mut w = m31_world();
        let mortar = w.spawn_squad(0, SquadRole::Mortar).unwrap();
        for (faction, stem, name, want) in [
            (Faction::Wehrmacht, "grw34_81mm_mortar_mp", "", Some(WeaponSound::MortarGrw34)),
            (Faction::Soviet, "pm41_82mm_mortar_mp", "", Some(WeaponSound::Mortar82)),
            (Faction::Soviet, "hm_38_120mm_mortar_mp", "", Some(WeaponSound::Mortar120)),
            (Faction::UsForces, "m1_81mm_mortar_team_mp", "", Some(WeaponSound::Mortar82)),
            (Faction::British, "brit_3_inch_mortar_1_auto_10lb_he_mp", "", Some(WeaponSound::Mortar3Inch)),
            // An offline profile: by name, then army.
            (Faction::Soviet, "", "HM-38 120mm Mortar", Some(WeaponSound::Mortar120)),
            (Faction::Okw, "", "Mortar", Some(WeaponSound::MortarGrw34)),
        ] {
            let s = w.squads.get_mut(&mortar).unwrap();
            s.weapon.weapon_stem = stem.into();
            s.weapon.is_mortar = true;
            s.display_name = name.into();
            let mut g = zis3_barrage_shell(950, mortar);
            g.source_role = SquadRole::Mortar;
            g.payload = GrenadePayload::Blast;
            assert_eq!(mortar_launch_sound(&w, &g, faction), want, "{faction:?} {stem} {name}");
        }
        // A ZiS-3 barrage shell (`source_mortar` too) is never a mortar tube.
        let zis = w.spawn_squad(0, SquadRole::AtGun).unwrap();
        w.squads.get_mut(&zis).unwrap().weapon.weapon_stem = "zis3_76mm_m1942__at_gun_mp".into();
        assert_eq!(mortar_launch_sound(&w, &zis3_barrage_shell(951, zis), Faction::Soviet), None);
    }

    /// The retail art behind each M62 bank, the `.bsc` it fires and our bank.
    const M62_RETAIL_SOURCES: [(WeaponSound, &str, &str); 12] = [
        (
            WeaponSound::Gun37Ostwind,
            "data/art/armies/aef/vehicles/m8_greyhound/m8_greyhound.rgo",
            "weapons/cannon/aef/aef_m8_37mm_fire",
        ),
        (
            WeaponSound::Gun75Pz4,
            "data/art/armies/west_german/vehicles/jagdpanzer_iv_sdkfz_162/jagdpanzer_iv_sdkfz_162.rgo",
            "weapons/cannon/west_german/wg_jagdpanzer_iv_7_5_cm_pak42_fire",
        ),
        (
            WeaponSound::Gun75Sherman,
            "data/art/armies/british/vehicles/churchill/churchill.rgo",
            "weapons/cannon/british/uk_churchill_75mm_fire",
        ),
        (
            WeaponSound::Gun88Elefant,
            "data/art/armies/german/vehicles/elefant/elefant.rgo",
            "weapons/cannon/german/elefant_88mm_fire",
        ),
        (
            WeaponSound::Vehicle30Cal,
            "data/art/armies/british/vehicles/cromwell/cromwell.rgo",
            "weapons/vehicle_weapons/common/vehicle_30cal_fire",
        ),
        (
            WeaponSound::VickersK,
            "data/art/armies/british/weapons/lmg_vickers/lmg_vickers.rgo",
            "weapons/british/uk_vickers_k_lmg/uk_vickers_k_lmg_fire",
        ),
        (
            WeaponSound::VickersK,
            "data/art/armies/common/vehicles/crew/pintle_vickers_k_lmg/pintle_vickers_k_lmg.rgo",
            "weapons/vehicle_weapons/common/vehicle_vickers_lmg_fire",
        ),
        (
            WeaponSound::Mortar120,
            "data/art/armies/soviet/weapons/mortar_120mm_m1938/mortar_120mm_m1938.rgo",
            "weapons/mortars/m1938_120mm_mortar/m1938_120mm_mortar_fire",
        ),
        (
            WeaponSound::Mortar82,
            "data/art/armies/soviet/weapons/mortar_82mm_pm41/mortar_82mm_pm41.rgo",
            "weapons/mortars/pm41_82mm_mortar/pm41_82mm_mortar_fire",
        ),
        (
            WeaponSound::MortarGrw34,
            "data/art/armies/german/weapons/granatwerfer_34/granatwerfer_34.rgo",
            "weapons/mortars/granatwerfer_34/granatwerfer_34_mortar_fire",
        ),
        (
            WeaponSound::Mortar3Inch,
            "data/art/armies/british/weapons/3in_mortar/3in_mortar.rgo",
            "weapons/mortars/uk_3_inch_mortar_emplacement/uk_3_inch_mortar_fire",
        ),
        (
            WeaponSound::Ac20Luchs,
            "data/art/armies/west_german/structures/flak_gun_emplacement/flak_gun_emplacement.rgo",
            "weapons/cannon/west_german/wg_flak_emplacement_20mm_fire",
        ),
    ];

    /// Live archives: each bank M62 routes to is what the weapon's retail art fires.
    /// The art names the `.bsc`, every clip our loader picks is one that `.bsc` plays,
    /// and each decodes to loud 16-bit PCM. The Bofors's two layers are exactly the
    /// two playlists of `uk_bofor_aa_gun_fire.bsc`, with no distance layer.
    #[test]
    fn m62_live_banks_match_the_retail_bsc_and_decode() {
        let Some(vfs) = retail_vfs() else {
            eprintln!("skipping: CoH2 install not found");
            return;
        };
        let all_smf: Vec<String> = vfs
            .iter()
            .filter(|e| e.vfs_path.ends_with(".smf"))
            .map(|e| e.vfs_path.clone())
            .collect();
        let m38 = RawM38Pools::load(&vfs, &all_smf);
        let decode = |p: &str| -> (f32, f32) {
            let wav = vfs
                .read(p)
                .ok()
                .and_then(|raw| decode_smf(&raw))
                .unwrap_or_else(|| panic!("{p} does not decode"));
            assert!(wav.len() > 8_000, "{p}: {} bytes", wav.len());
            pcm16_levels(&wav).unwrap_or_else(|| panic!("{p}: not 16-bit PCM"))
        };
        for (sound, rgo, fire) in M62_RETAIL_SOURCES {
            let art = retail_strings(&vfs.read(rgo).unwrap_or_else(|e| panic!("{rgo}: {e:?}")));
            assert!(art.iter().any(|s| s.contains(fire)), "{sound:?}: {rgo} fires {fire}");
            let played = bsc_clips(&retail_bsc(&vfs, fire));
            let ours = m38
                .paths
                .get(&M38Key::Weapon(sound))
                .unwrap_or_else(|| panic!("{sound:?}: no clips loaded"));
            assert!(!ours.is_empty(), "{sound:?}");
            for p in ours {
                assert!(played.contains(p), "{sound:?}: {p} is not in {fire}.bsc {played:?}");
                let (rms, peak) = decode(p);
                eprintln!("M62 {sound:?} {rms:6.1} dBFS rms {peak:5.1} peak  {p}");
                assert!(rms > -30.0 && peak > -12.0, "{p}: {rms} / {peak}");
            }
        }

        // The Bofors: art -> `uk_bofor_aa_gun_fire.bsc`, body + crack exactly.
        let rgo = "data/art/armies/british/weapons/bofors/bofors.rgo";
        let fire = "weapons/cannon/british/uk_bofor_aa_gun_fire";
        let art = retail_strings(&vfs.read(rgo).expect("bofors.rgo"));
        assert!(art.iter().any(|s| s.contains(fire)), "bofors.rgo fires {fire}");
        assert!(!art.iter().any(|s| s.contains("_distan")), "no distance layer");
        let clips = AtGunKind::Bofors.retail_clips();
        let ours: std::collections::BTreeSet<String> =
            clips.body.iter().chain(clips.crack).map(|s| s.to_string()).collect();
        assert_eq!(ours, bsc_clips(&retail_bsc(&vfs, fire)), "uk_bofor_aa_gun_fire.bsc");
        assert!(clips.distant.is_empty());
        assert!(clips.crack.iter().all(|p| p.contains("40mm_bofors_fire_")));
        for p in clips.body.iter().chain(clips.crack) {
            let (rms, peak) = decode(p);
            eprintln!("M62 Bofors {rms:6.1} dBFS rms {peak:5.1} peak  {p}");
            assert!(rms > -30.0 && peak > -12.0, "{p}: {rms} / {peak}");
            for wrong in ["mosin", "rifle", "enfield", "sherman", "british_75mm", "cromwell"] {
                assert!(!p.contains(wrong), "{p} looks like a {wrong} clip");
            }
        }
        let pools = RawM21Pools::load(&vfs, &all_smf);
        let b = AtGunKind::Bofors.bucket();
        assert!(pools.at_body[b].len() >= 2 && pools.at_crack[b].len() >= 2);
        assert!(pools.at_distant[b].is_empty());
    }

    /// Live sweep over every retail weapon blueprint: no machine gun routes to a
    /// cannon, no mortar to an autocannon, and only demolition weapons to a
    /// demolition gun.
    #[test]
    fn m62_live_every_retail_weapon_stem_routes_to_its_own_class() {
        let Some(vfs) = retail_vfs() else {
            eprintln!("skipping: CoH2 install not found");
            return;
        };
        let mut n = 0;
        for e in vfs.iter() {
            let p = e.vfs_path.as_str();
            let Some(rel) = p.strip_prefix("attrib/weapon/").filter(|r| r.ends_with("_mp.rgd")) else {
                continue;
            };
            let faction = match rel.split('/').next().unwrap_or("") {
                "aef" => Faction::UsForces,
                "british" => Faction::British,
                "soviet" => Faction::Soviet,
                "west_german" => Faction::Okw,
                _ => Faction::Wehrmacht,
            };
            let stem = rel.rsplit('/').next().unwrap().trim_end_matches(".rgd");
            let Some(r) = weapon_route_for_stem(stem, faction, "") else {
                continue;
            };
            n += 1;
            let mg = ["mg42", "mg34", "vickers", "_30cal", "50cal", "dshk", "maxim", "coax", "hull"]
                .iter()
                .any(|t| stem.contains(t))
                && !stem.contains("mm");
            if mg {
                assert!(!r.family.is_cannon(), "{stem}: {r:?}");
            }
            if stem.contains("mortar") && !stem.contains("2inch") {
                assert!(
                    !matches!(r.sound, WeaponSound::Ac20Luchs | WeaponSound::Ac20Scout | WeaponSound::Ac20Polsten),
                    "{stem}: {r:?}"
                );
            }
            if r.family == WeaponFamily::DemolitionGun {
                assert!(
                    ["brummbar", "sturmtiger", "380mm", "spigot"].iter().any(|t| stem.contains(t))
                        && !stem.contains("mg42"),
                    "{stem}: {r:?}"
                );
            }
        }
        assert!(n > 400, "{n} routed stems");
    }

    // ---------------------------------------------------------------------------
    // M66: BUG-231 (MG42 too quiet), BUG-242 (Cromwell report), BUG-248a (mine blasts),
    // BUG-248b (Sexton played rockets).
    // ---------------------------------------------------------------------------

    fn m66_shell(name: &str, role: SquadRole, mortar: bool, squad: Option<u32>) -> poz2_sim::ActiveGrenade {
        poz2_sim::ActiveGrenade {
            id: 9,
            owner_team: 0,
            start_x: 0.0,
            start_z: -80.0,
            target_x: 0.0,
            target_z: -10.0,
            fuse_total: 6.0,
            fuse_remaining: 0.9,
            payload: GrenadePayload::Shell {
                radius_dm: 60,
                damage: 120,
            },
            source_player: 0,
            source_name: name.to_string(),
            source_role: role,
            source_mortar: mortar,
            source_squad: squad,
        }
    }

    fn m66_shot(stem: &str, from: (f32, f32)) -> ShotEvent {
        ShotEvent {
            from,
            to: (0.0, 30.0),
            team: 0,
            is_cannon: true,
            hit: false,
            penetrated: false,
            is_sniper: false,
            sniper_kill: false,
            weapon_stem: poz2_sim::combat::weapon_stem::WeaponStem::new(stem),
            ..Default::default()
        }
    }

    /// A tank at (0, 30) an enemy fires at from (0, 0), and its bank with one clip a pool.
    fn armor_range() -> (poz2_sim::SimWorld, AudioBank, [Handle<AudioSource>; 3]) {
        let mut w = m31_world();
        w.squads.clear();
        let tank = w.spawn_squad(1, SquadRole::LightTank).unwrap();
        let s = w.squads.get_mut(&tank).unwrap();
        (s.x, s.z) = (0.0, 30.0);
        let clips = [1u128, 2, 3].map(|n| crate::handle_from_u128(0xA2_0000 + n));
        let mut bank = empty_bank();
        let [ring, crunch, burst] = clips.clone();
        (bank.shell_ricochet, bank.armor_pierced, bank.shell_impact) = (vec![ring], vec![crunch], vec![burst]);
        (w, bank, clips)
    }

    /// The clips and gains the landings of this tick play, heard from over the target.
    fn landings_heard(w: &poz2_sim::SimWorld, bank: &AudioBank, focus: Vec3) -> Vec<(Handle<AudioSource>, f32)> {
        let mut world = World::new();
        let mut queue = bevy::ecs::world::CommandQueue::default();
        let mut director = AudioDirector::default();
        play_shell_landings(&mut Commands::new(&mut queue, &world), &mut director, bank, w, CameraEar::at(focus));
        queue.apply(&mut world);
        let mut q = world.query::<(&AudioPlayer, &SpatialEmitter)>();
        q.iter(&world).map(|(a, e)| (a.0.clone(), e.gain)).collect()
    }

    /// #54: a mortar pit's round is a flash and a thump as it leaves, and heard landing only when
    /// it lands. It played a shell's impact at its target as it was fired, smoke rounds too.
    #[test]
    fn a_pit_bomb_is_not_heard_landing_as_it_leaves() {
        let (mut w, bank, [.., burst]) = armor_range();
        w.squads.clear();
        w.last_shots = vec![m62_shot((0.0, 0.0), 0, true)];
        let over = Vec3::new(0.0, 0.0, 20.0);
        assert_eq!(landings_heard(&w, &bank, over)[0].0, burst, "a gun's round lands at once");
        w.field_defenses.push(m62_defense(7_300, Faction::British, FieldDefenseKind::MortarPit, 0.0));
        assert!(landings_heard(&w, &bank, over).is_empty());
    }

    #[test]
    fn a_deflection_rings_a_penetration_crunches_and_dirt_bursts() {
        let (mut w, bank, [ring, crunch, burst]) = armor_range();
        let over = Vec3::new(0.0, 0.0, 30.0);
        let hit = ShotEvent { hit: true, ..m66_shot("m4a3_75mm_mp", (0.0, 0.0)) };
        let mut heard = |shot: ShotEvent| {
            w.last_shots = vec![shot];
            let all = landings_heard(&w, &bank, over);
            assert!(all.len() <= 1);
            all.first().map(|(clip, _)| clip.clone())
        };
        assert_eq!(heard(hit), Some(ring.clone()));
        assert_eq!(heard(ShotEvent { penetrated: true, ..hit }), Some(crunch.clone()));
        assert_eq!(heard(ShotEvent { to: (30.0, 60.0), penetrated: true, ..hit }), Some(burst));
        assert_eq!(heard(ShotEvent { hit: false, ..hit }), None, "a miss");
        assert_eq!(heard(ShotEvent { is_cannon: false, ..hit }), None, "small arms");
        // An autocannon rings too, only softer than a tank gun.
        assert_eq!(heard(ShotEvent { weapon_stem: "sdkfz_222_20mm_mp".into(), ..hit }), Some(ring));
        assert!(shell_landing_gain(20.0) < 0.75 * shell_landing_gain(76.0));
        assert!(shell_landing_gain(122.0) > shell_landing_gain(76.0) && shell_landing_gain(152.0) < 1.0);

        // The round that kills has left only a wreck where its target stood.
        w.squads.clear();
        w.wrecks.push(poz2_sim::TankWreck {
            id: 1,
            faction: Faction::Wehrmacht,
            role: SquadRole::LightTank,
            display_name: String::new(),
            x: 0.5,
            z: 30.0,
            yaw: 0.0,
            retail_squad: String::new(),
        });
        w.last_shots = vec![ShotEvent { penetrated: true, ..hit }];
        assert_eq!(landings_heard(&w, &bank, over)[0].0, crunch);
        // Men shot at beside that wreck are not armour.
        let men = w.spawn_squad(1, SquadRole::LineInfantry).unwrap();
        let s = w.squads.get_mut(&men).unwrap();
        (s.x, s.z) = (0.0, 30.0);
        assert_eq!(shell_landing(&w, &w.last_shots[0]), Some(ShellLanding::Burst));
    }

    /// Eight guns land in one tick, at a target on screen: each is heard, though the tick's
    /// budget has room for three or four reports and the guns stand out of earshot.
    #[test]
    fn shells_that_land_together_are_all_heard_where_they_land() {
        let (mut w, bank, [ring, crunch, _]) = armor_range();
        let over = Vec3::new(0.0, 0.0, 30.0);
        w.last_shots = (0..6)
            .map(|i| ShotEvent {
                hit: true,
                penetrated: i % 2 == 0,
                ..m66_shot("m4a3_75mm_mp", (i as f32 * 5.0, -120.0))
            })
            .collect();
        let heard = landings_heard(&w, &bank, over);
        let of = |clip: &Handle<AudioSource>| heard.iter().filter(|(c, _)| c == clip).count();
        assert_eq!((of(&ring), of(&crunch)), (3, 3));
        assert!(heard.iter().all(|(_, gain)| *gain > 0.4), "{heard:?}");
        assert!(landings_heard(&w, &bank, Vec3::new(0.0, 0.0, 400.0)).is_empty(), "out of earshot");
        let one = w.last_shots[0];
        w.last_shots = vec![one; 30];
        assert_eq!(landings_heard(&w, &bank, over).len(), MAX_SHELL_LANDINGS);

        // The gun's report no longer carries the landing: it would sound twice.
        let mut bank = bank;
        bank.m38.clips.insert(M38Key::Weapon(WeaponSound::Gun75Sherman), vec![Handle::default()]);
        let gun = WeaponRoute { sound: WeaponSound::Gun75Sherman, family: WeaponFamily::MediumGun };
        let at = Spot { gain: 1.0, pan: 0.0.into() };
        let report = run_commands(|c| {
            play_m38_shot(c, &mut AudioDirector::default(), &bank, &one, gun, 1, at);
        });
        assert_eq!(report.len(), 1);
    }

    #[test]
    fn a_landing_whose_clips_are_missing_borrows_the_nearest_sound() {
        let (_, full, _) = armor_range();
        for landing in [ShellLanding::Deflected, ShellLanding::Pierced, ShellLanding::Burst] {
            for keep in 0..3 {
                let mut bank = empty_bank();
                let pools = [&mut bank.shell_ricochet, &mut bank.armor_pierced, &mut bank.shell_impact];
                *pools.into_iter().nth(keep).unwrap() = full.shell_ricochet.clone();
                assert!(!shell_landing_pool(&bank, landing).is_empty(), "{landing:?} with only pool {keep}");
            }
        }
    }

    /// The retail archives hold a whole set of each, and the armour clips are not the
    /// high-explosive ones.
    #[test]
    fn the_retail_armour_clips_load() {
        let Some(vfs) = retail_vfs() else {
            eprintln!("skipping: CoH2 install not found");
            return;
        };
        let clips = |dir: &str| {
            let found = vfs.iter().filter(|e| e.vfs_path.starts_with(dir) && e.vfs_path.ends_with(".smf"));
            found.filter(|e| vfs.read(&e.vfs_path).ok().and_then(|raw| decode_smf(&raw)).is_some()).count()
        };
        assert_eq!(clips("data/sound/wav/impacts/shell_deflect_armor/"), 7);
        assert_eq!(clips("data/sound/wav/impacts/shell_impact_armor/"), 7);
    }

    /// BUG-231: the MG42 team (and every crew-served HMG) sits over the small arms,
    /// carries the Medium range without the tactical-zoom dip, and plays its own retail
    /// body with its loudness trim through the M38 route.
    #[test]
    fn bug231_team_hmg_is_louder_and_carries_further_than_small_arms() {
        for (stem, faction) in [
            ("hmg_team_mg42_mp", Faction::Wehrmacht),
            ("hmg_team_mg42_wg_mp", Faction::Okw),
            ("bunker_mg42_mp", Faction::Wehrmacht),
            ("halftrack_mg42_vehicle_mp", Faction::Wehrmacht),
        ] {
            let r = weapon_route_for_stem(stem, faction, "").expect(stem);
            assert_eq!(r, WeaponRoute { sound: WeaponSound::Lmg42, family: WeaponFamily::Hmg }, "{stem}");
            assert_eq!(hmg_kind_for_sound(r.sound), Some(HmgKind::Mg42));
        }
        assert_eq!(WeaponFamily::Hmg.gain(), MIX_TEAM_HMG_GAIN);
        assert_eq!(WeaponFamily::Hmg.range(), SoundRange::Medium);
        assert!(MIX_TEAM_HMG_GAIN > HMG_BURST_GAIN + 0.1 && MIX_TEAM_HMG_GAIN < SNIPER_CRACK_GAIN);
        for (sound, kind) in [
            (WeaponSound::Mg34, HmgKind::Mg34),
            (WeaponSound::Maxim, HmgKind::Maxim),
            (WeaponSound::Dshk, HmgKind::Dshk),
            (WeaponSound::M2hb, HmgKind::M2hb),
            (WeaponSound::M1919, HmgKind::M1919),
            (WeaponSound::Vickers, HmgKind::Vickers),
        ] {
            assert_eq!(hmg_kind_for_sound(sound), Some(kind));
        }
        assert_eq!(hmg_kind_for_sound(WeaponSound::Kar98), None);
        // An MG42 35 m from the focus at the tactical zoom: Near (dipped by the zoom)
        // at 0.64 before, Medium at the team gain now: at least 3 dB louder, and well
        // over a rifle at the same spot.
        let ear = CameraEar {
            focus: Vec3::ZERO,
            yaw: 0.0,
            zoom: MAX_CAMERA_DISTANCE,
        };
        let before = hmg_burst_gain(ear.gain(SoundRange::Near, 35.0, 0.0), HMG_BURST_GAIN);
        let after = hmg_burst_gain(ear.gain(WeaponFamily::Hmg.range(), 35.0, 0.0), MIX_TEAM_HMG_GAIN);
        let rifle = ear.gain(SoundRange::Near, 35.0, 0.0) * RIFLE_GAIN;
        let db = 20.0 * (after / before).log10();
        eprintln!("BUG-231 MG42 at 35 m, tactical zoom: {before:.3} -> {after:.3} ({db:+.1} dB), rifle {rifle:.3}");
        assert!(db >= 3.0, "{db} dB");
        assert!(after > 3.0 * rifle);
        // Still heard at 80 m, where a rifle is silent.
        assert!(ear.gain(WeaponFamily::Hmg.range(), 80.0, 0.0) > 0.0);
        assert_eq!(ear.gain(SoundRange::Near, 80.0, 0.0), 0.0);
        // The M38 route plays the team bank with its trim and mech layer.
        let mut bank = empty_bank();
        let i = HmgKind::Mg42.index();
        bank.m31.hmg_body[i] = vec![Handle::default(); 2];
        bank.m31.hmg_trim[i] = hmg_loudness_trim(Some(-6.3));
        bank.hmg_mg42 = vec![Handle::default(); 2];
        let route = WeaponRoute { sound: WeaponSound::Lmg42, family: WeaponFamily::Hmg };
        let mut director = AudioDirector::default();
        let shot = m66_shot("hmg_team_mg42_mp", (0.0, 0.0));
        let vols = run_commands(|c| {
            let played = play_m38_shot(c, &mut director, &bank, &shot, route, 3, Spot { gain: 1.0, pan: 0.0.into() });
            assert_eq!(played, Some(true));
        });
        let body = vols.iter().copied().fold(0.0f32, f32::max);
        assert!((body - MIX_TEAM_HMG_GAIN).abs() < 0.01, "{vols:?}");
        // A Maxim keeps its lift and its mech loop on the same route.
        let m = HmgKind::Maxim.index();
        bank.m31.hmg_body[m] = vec![Handle::default(); 2];
        bank.m31.hmg_mech[m] = vec![Handle::default(); 2];
        bank.m31.hmg_trim[m] = hmg_loudness_trim(Some(-12.9));
        bank.hmg_maxim = vec![Handle::default(); 2];
        let maxim = WeaponRoute { sound: WeaponSound::Maxim, family: WeaponFamily::Hmg };
        let vols = run_commands(|c| {
            play_m38_shot(c, &mut director, &bank, &shot, maxim, 4, Spot { gain: 1.0, pan: 0.0.into() });
        });
        assert!(vols.len() >= 2, "body and mech: {vols:?}");
        assert!(vols.iter().copied().fold(0.0f32, f32::max) > MIX_TEAM_HMG_GAIN);
    }

    /// BUG-242: the Cromwell plays its crack and the 105 mm body `uk_cromwell_75mm_fire.bsc`
    /// lays under it, and another tank firing a moment before no longer swallows it.
    #[test]
    fn bug242_cromwell_fires_crack_and_body_and_keeps_its_own_gate() {
        use WeaponSound as W;
        let route = weapon_route_for_stem("cromwell_75mm_mp", Faction::British, "cromwell_mk4_75mm_squad_mp")
            .expect("cromwell");
        assert_eq!(route, WeaponRoute { sound: W::Gun75Cromwell, family: WeaponFamily::MediumGun });
        assert_eq!(route.family.range(), SoundRange::Medium);
        assert_eq!(cannon_layer(W::Gun75Cromwell, "cromwell_75mm_mp"), Some(CannonLayer::CromwellBody));
        assert_eq!(
            cannon_layer(W::Gun75Cromwell, "valentine_75mm_mp"),
            Some(CannonLayer::Weapon(W::Gun76M10))
        );
        assert_eq!(cannon_layer(W::Gun17Firefly, ""), Some(CannonLayer::Weapon(W::Gun37Ostwind)));
        assert_eq!(cannon_layer(W::How25Pdr, ""), Some(CannonLayer::Howitzer25PdrBody));
        // The Churchill, Comet and Stuart banks already hold their loud bodies.
        for full in [W::Gun75Sherman, W::Gun76Sherman, W::Gun37Us, W::Gun75Panther] {
            assert_eq!(cannon_layer(full, ""), None, "{full:?}");
        }
        let mut bank = empty_bank();
        bank.m38.clips.insert(M38Key::Weapon(W::Gun75Cromwell), vec![Handle::default(); 2]);
        bank.m38.clips.insert(M38Key::Weapon(W::Gun75Panther), vec![Handle::default(); 2]);
        bank.m66.cromwell_body = vec![Handle::default(); 3];
        let mut director = AudioDirector::default();
        let at = Spot { gain: 1.0, pan: 0.0.into() };
        let panther = WeaponRoute { sound: W::Gun75Panther, family: WeaponFamily::MediumGun };
        // A Panther fires; the Cromwell answers in the same frame.
        let first = run_commands(|c| {
            assert_eq!(
                play_m38_shot(c, &mut director, &bank, &m66_shot("panther_75mm_mp", (5.0, 0.0)), panther, 11, at),
                Some(true)
            );
        });
        assert_eq!(first.len(), 1);
        let cromwell = run_commands(|c| {
            assert_eq!(
                play_m38_shot(c, &mut director, &bank, &m66_shot("cromwell_75mm_mp", (0.0, 0.0)), route, 12, at),
                Some(true),
                "the Cromwell's report is not swallowed by the Panther's"
            );
        });
        assert_eq!(cromwell.len(), 2, "crack and 105 mm body: {cromwell:?}");
        let crack = MIX_TANK_CANNON_GAIN;
        assert!(cromwell.iter().any(|v| (v - crack).abs() < 0.01), "{cromwell:?}");
        assert!(cromwell.iter().any(|v| (v - crack * MIX_CANNON_LAYER_GAIN).abs() < 0.01));
        // The same Cromwell inside its own gate does not restack.
        let again = run_commands(|c| {
            assert_eq!(
                play_m38_shot(c, &mut director, &bank, &m66_shot("cromwell_75mm_mp", (0.0, 0.0)), route, 12, at),
                Some(false)
            );
        });
        assert!(again.is_empty());
    }

    /// BUG-248a: every mine ticker picks its retail blast; the anti-tank blast plays its
    /// three retail parts and carries further than the anti-personnel one.
    #[test]
    fn bug248a_mines_play_the_retail_at_or_ap_blast() {
        use MineBlast as M;
        for (text, want) in [
            ("MINE DETONATED!", Some(M::AntiTank)),
            ("TELLER MINE DETONATED!", Some(M::AntiTank)),
            ("TM-35 MINE DETONATED!", Some(M::AntiTank)),
            ("M6 ANTI-TANK MINE DETONATED!", Some(M::AntiTank)),
            ("MODIFIED M6 MINE DETONATED!", Some(M::AntiTank)),
            ("RIEGEL 43 ANTI-TANK MINE DETONATED!", Some(M::AntiTank)),
            ("SCHU-MINE 42 DETONATED!", Some(M::AntiTank)),
            ("S-MINE FIELD DETONATED!", Some(M::AntiPersonnel)),
            ("PMD-6 ANTI-PERSONNEL MINE DETONATED!", Some(M::AntiPersonnel)),
            ("PMD-6M LIGHT ANTI-VEHICLE MINES DETONATED!", Some(M::AntiPersonnel)),
            ("M83 CLUSTER MINES DETONATED!", Some(M::AntiPersonnel)),
            ("ENGINE DAMAGED!", None),
            ("25-POUNDER BARRAGE!", None),
        ] {
            assert_eq!(mine_blast_for_ticker(text), want, "{text}");
        }
        assert_eq!(mine_blast_range(M::AntiTank), SoundRange::Far);
        assert_eq!(mine_blast_range(M::AntiPersonnel), SoundRange::Medium);
        let mut bank = empty_bank();
        bank.m66.mine_at_impact = vec![Handle::default(); 3];
        bank.m66.mine_at_body = vec![Handle::default(); 2];
        bank.m66.mine_at_metal = vec![Handle::default(); 3];
        bank.m66.mine_ap_body = vec![Handle::default(); 4];
        bank.m66.mine_ap_muffled = vec![Handle::default(); 2];
        bank.m66.mine_ap_tail = vec![Handle::default(); 2];
        let mut director = AudioDirector::default();
        let ear = CameraEar::at(Vec3::ZERO);
        let at = run_commands(|c| {
            assert!(play_mine_blast(c, &mut director, &bank, ear, M::AntiTank, 3.0, 0.0));
        });
        assert_eq!(at.len(), 3, "impact, 75 mm report and torn metal: {at:?}");
        assert!(at.iter().copied().fold(0.0f32, f32::max) > 0.85, "{at:?}");
        let ap = run_commands(|c| {
            assert!(play_mine_blast(c, &mut director, &bank, ear, M::AntiPersonnel, 3.0, 0.0));
        });
        assert_eq!(ap.len(), 3, "{ap:?}");
        let sum = |v: &[f32]| v.iter().sum::<f32>();
        assert!(sum(&at) > sum(&ap), "{at:?} vs {ap:?}");
        // An AT mine 120 m off is still a distant thump; an AP mine there is silent.
        let far_at = run_commands(|c| {
            play_mine_blast(c, &mut director, &bank, ear, M::AntiTank, 120.0, 0.0);
        });
        let far_ap = run_commands(|c| {
            play_mine_blast(c, &mut director, &bank, ear, M::AntiPersonnel, 120.0, 0.0);
        });
        assert!(!far_at.is_empty() && far_ap.is_empty());
        // The empty archive falls back to the M38 banks, never silence.
        let mut fallback = empty_bank();
        fallback.m38.clips.insert(M38Key::Scape(Scape::DemoCrack), vec![Handle::default(); 2]);
        let vols = run_commands(|c| {
            assert!(play_mine_blast(c, &mut director, &fallback, ear, M::AntiTank, 0.0, 0.0));
        });
        assert_eq!(vols.len(), 1);
    }

    /// BUG-248b: the Sexton and the Priest (rocket-artillery crews in the sim), the
    /// leFH 18, ML-20, B-4 and the British base 25-pounders (mortar crews) fire their
    /// howitzer report and shriek in as artillery. Only the real launchers are rockets.
    #[test]
    fn bug248b_tube_artillery_is_a_howitzer_and_only_launchers_are_rockets() {
        use SquadRole as R;
        use WeaponSound as W;
        let tubes = [
            ("Sexton SPG", R::RocketArtillery, false, Some(4), W::How25Pdr),
            ("sexton_spg_squad_mp", R::RocketArtillery, false, Some(4), W::How25Pdr),
            ("M7B1 Priest", R::RocketArtillery, false, Some(4), W::How105Priest),
            ("leFH 18 Artillery", R::Mortar, true, Some(4), W::How105German),
            ("ML-20 152mm Gun-Howitzer", R::Mortar, true, Some(4), W::How152Ml20),
            ("B-4 203mm Howitzer", R::Mortar, true, Some(4), W::How203B4),
            ("25-Pounder Howitzer", R::Mortar, true, None, W::How25Pdr),
        ];
        for (name, role, mortar, squad, want) in tubes {
            let g = m66_shell(name, role, mortar, squad);
            assert_eq!(tube_artillery_sound(&g), Some(want), "{name}");
            assert!(!is_rocket_salvo(&g), "{name} is no rocket");
            assert_eq!(audio_shell_kind(&g), Some(crate::rounds_in_flight::ShellTrailKind::Howitzer), "{name}");
            assert_eq!(incoming_whistle_kind(&g), Some(IncomingWhistle::Artillery), "{name}");
            assert!(is_howitzer_sound(want));
        }
        // The audio verdict stands on the howitzer's name, whatever the shared
        // `is_rocket_artillery_grenade` says about the rocket-artillery role.
        for name in [
            "BM-13 Katyusha",
            "Panzerwerfer",
            "Stuka zu Fuss",
            "M4 Sherman Calliope",
            "Land Mattress",
            "Nebelwerfer 42",
        ] {
            let g = m66_shell(name, R::RocketArtillery, false, Some(4));
            assert!(is_rocket_salvo(&g), "{name}");
            assert_eq!(tube_artillery_sound(&g), None, "{name}");
            assert_eq!(incoming_whistle_kind(&g), None, "{name}: rockets do not whistle");
            assert_eq!(tube_artillery_shot_route(None, name, ""), None, "{name}");
        }
        // A mortar stays a mortar: its own thump and whine.
        let mortar = m66_shell("Mortar Team", R::Mortar, true, Some(4));
        assert_eq!(tube_artillery_sound(&mortar), None);
        assert_eq!(incoming_whistle_kind(&mortar), Some(IncomingWhistle::Mortar));
        // Direct shots from a Sexton: its 25-pounder, not the Katyusha whoosh.
        let sexton = weapon_route_for_stem("sexton_spg_25_pounder_mp", Faction::British, "sexton_spg_squad_mp");
        assert_eq!(
            tube_artillery_shot_route(sexton, "Sexton SPG", "sexton_spg_squad_mp"),
            Some(WeaponRoute { sound: W::How25Pdr, family: WeaponFamily::HeavyGun })
        );
        assert_eq!(
            tube_artillery_shot_route(None, "Sexton SPG", "sexton_spg_squad_mp").map(|r| r.sound),
            Some(W::How25Pdr)
        );
        assert_eq!(
            tube_artillery_shot_route(None, "M7B1 Priest", "m7b1_priest_squad_mp").map(|r| r.sound),
            Some(W::How105Priest)
        );
        for stem in [
            "sexton_spg_25_pounder_mp",
            "sexton_spg_25_pounder_creeping_mp",
            "qf_25lb_howitzer_he_shell_mp",
            "m7b1_priest_m2a1_105mm_mp",
            "howitzer_105mm_gun_mp",
            "203mm_b-4_mp",
        ] {
            let r = weapon_route_for_stem(stem, Faction::British, "").expect(stem);
            assert!(is_howitzer_sound(r.sound), "{stem}: {r:?}");
        }
        assert_eq!(rocket_launch_scape("Sexton SPG", "sexton_spg_squad_mp"), None);
    }

    /// Every path of a retail `.bsc` playlist (weapons, explosions and impacts).
    fn m66_bsc_paths(raw: &[u8]) -> std::collections::BTreeSet<String> {
        retail_strings(raw)
            .into_iter()
            .filter_map(|s| {
                ["weapons/", "explosions/", "impacts/"]
                    .iter()
                    .find_map(|k| s.find(k))
                    .map(|i| format!("data/sound/wav/{}.smf", &s[i..]))
            })
            .collect()
    }

    fn m66_levels(vfs: &Vfs, p: &str) -> (f32, f32) {
        let wav = vfs
            .read(p)
            .ok()
            .and_then(|raw| decode_smf(&raw))
            .unwrap_or_else(|| panic!("{p} does not decode"));
        assert!(wav.len() > 8_000, "{p}: {} bytes", wav.len());
        pcm16_levels(&wav).unwrap_or_else(|| panic!("{p}: not 16-bit PCM"))
    }

    /// Mean RMS (dBFS) of `paths`, and the level of two layers played together.
    fn m66_mean_rms(vfs: &Vfs, paths: &[&str]) -> f32 {
        let n = paths.len().max(1) as f32;
        paths.iter().map(|p| m66_levels(vfs, p).0).sum::<f32>() / n
    }

    fn m66_sum_db(a: f32, b: f32) -> f32 {
        10.0 * (10f32.powf(a / 10.0) + 10f32.powf(b / 10.0)).log10()
    }

    /// Live archives (BUG-231): the MG42 team fires `mg42_fire.bsc`'s fast-fire loop,
    /// the loudest HMG loop retail ships, and after every gun's trim it stays the
    /// loudest MG on the field.
    #[test]
    fn bug231_live_mg42_fires_the_retail_loop_and_is_the_loudest_hmg() {
        let Some(vfs) = retail_vfs() else {
            eprintln!("skipping: CoH2 install not found");
            return;
        };
        let all_smf: Vec<String> = vfs
            .iter()
            .filter(|e| e.vfs_path.ends_with(".smf"))
            .map(|e| e.vfs_path.clone())
            .collect();
        let played = bsc_clips(&retail_bsc(&vfs, "weapons/german/mg42_hmg/mg42_fire"));
        let (prefix, mech) = HmgKind::Mg42.clip_prefixes();
        assert!(mech.is_none());
        let ours: Vec<&String> = all_smf.iter().filter(|p| p.starts_with(prefix)).collect();
        assert!(ours.len() >= 2);
        for p in &ours {
            assert!(played.contains(*p), "{p} is not in mg42_fire.bsc {played:?}");
        }
        let m31 = RawM31Pools::load(&vfs, &all_smf);
        let mut effective = Vec::new();
        for kind in HmgKind::ALL {
            let (body, _) = kind.clip_prefixes();
            let paths: Vec<&str> =
                all_smf.iter().filter(|p| p.starts_with(body)).take(2).map(String::as_str).collect();
            let rms = m66_mean_rms(&vfs, &paths);
            let trim = m31.hmg_trim[kind.index()].max(1.0);
            let eff = rms + 20.0 * trim.log10();
            eprintln!(
                "BUG-231 {kind:?}: {rms:6.1} dBFS rms, trim {trim:.2}, {eff:6.1} dBFS played at {MIX_TEAM_HMG_GAIN}"
            );
            effective.push((kind, eff));
        }
        let mg42 = effective.iter().find(|(k, _)| *k == HmgKind::Mg42).unwrap().1;
        assert!(mg42 > -8.0, "{mg42}");
        for (kind, eff) in &effective {
            assert!(mg42 >= *eff - 0.05, "{kind:?} {eff} over the MG42 {mg42}");
        }
        assert_eq!(m31.hmg_trim[HmgKind::Mg42.index()], 1.0, "the MG42 is never cut");
    }

    /// Live archives (BUG-242): the Cromwell's layers are exactly
    /// `uk_cromwell_75mm_fire.bsc`'s, the body lifts it level with the other tank guns,
    /// and the Valentine and Firefly layers come from their own `.bsc` files.
    #[test]
    fn bug242_live_cromwell_report_is_uk_cromwell_75mm_fire_bsc() {
        let Some(vfs) = retail_vfs() else {
            eprintln!("skipping: CoH2 install not found");
            return;
        };
        let all_smf: Vec<String> = vfs
            .iter()
            .filter(|e| e.vfs_path.ends_with(".smf"))
            .map(|e| e.vfs_path.clone())
            .collect();
        let cromwell = bsc_clips(&retail_bsc(&vfs, "weapons/cannon/british/uk_cromwell_75mm_fire"));
        for p in CROMWELL_BODY_CLIPS {
            assert!(cromwell.contains(p), "{p} not in uk_cromwell_75mm_fire.bsc");
        }
        let m38 = RawM38Pools::load(&vfs, &all_smf);
        let crack = m38.paths.get(&M38Key::Weapon(WeaponSound::Gun75Cromwell)).expect("cromwell crack");
        for p in crack {
            assert!(cromwell.contains(p), "{p}");
            assert!(p.contains("british_cromwell_fire_"), "{p}");
        }
        let m66 = RawM66Pools::load(&vfs);
        assert_eq!(m66.cromwell_body.len(), 3);
        let crack_paths: Vec<&str> = crack.iter().map(String::as_str).collect();
        let crack_db = m66_mean_rms(&vfs, &crack_paths);
        let body_db = m66_mean_rms(&vfs, &CROMWELL_BODY_CLIPS);
        let layered = m66_sum_db(crack_db, body_db + 20.0 * MIX_CANNON_LAYER_GAIN.log10());
        let sherman = m66_mean_rms(
            &vfs,
            &m38.paths[&M38Key::Weapon(WeaponSound::Gun75Sherman)]
                .iter()
                .map(String::as_str)
                .collect::<Vec<_>>(),
        );
        eprintln!(
            "BUG-242 Cromwell crack {crack_db:6.1} dBFS, body {body_db:6.1}, layered {layered:6.1}; Sherman 75 body {sherman:6.1}"
        );
        assert!(layered > crack_db + 3.0, "{layered} vs {crack_db}");
        assert!(layered >= sherman, "{layered} vs {sherman}");
        // Valentine: crack + the M36's 90 mm body; Firefly: crack + the Ostwind's 37 mm.
        for (bsc, layer) in [
            ("weapons/cannon/british/uk_valentine_75mm_fire", WeaponSound::Gun76M10),
            ("weapons/cannon/british/uk_sherman_firefly_17lb_fire", WeaponSound::Gun37Ostwind),
        ] {
            let played = bsc_clips(&retail_bsc(&vfs, bsc));
            let ours = &m38.paths[&M38Key::Weapon(layer)];
            assert!(!ours.is_empty());
            for p in ours {
                assert!(played.contains(p), "{bsc}: {p}");
            }
        }
    }

    /// Live archives (BUG-248a): every mine clip we play is one `mine_at.bsc` or
    /// `mine_ap.bsc` plays, the clips the old bank played for every mine are in neither,
    /// and each decodes to a loud blast.
    #[test]
    fn bug248a_live_mine_blasts_are_the_retail_mine_bsc() {
        let Some(vfs) = retail_vfs() else {
            eprintln!("skipping: CoH2 install not found");
            return;
        };
        let at = m66_bsc_paths(&retail_bsc(&vfs, "explosions/mine/mine_at"));
        let ap = m66_bsc_paths(&retail_bsc(&vfs, "explosions/mine/mine_ap"));
        for (bsc, set, lists) in [
            (
                "mine_at",
                &at,
                vec![&MINE_AT_IMPACT_CLIPS[..], &MINE_AT_BODY_CLIPS[..], &MINE_AT_METAL_CLIPS[..]],
            ),
            (
                "mine_ap",
                &ap,
                vec![&MINE_AP_BODY_CLIPS[..], &MINE_AP_MUFFLED_CLIPS[..], &MINE_AP_TAIL_CLIPS[..]],
            ),
        ] {
            for list in lists {
                for p in list {
                    assert!(set.contains(*p), "{p} is not in {bsc}.bsc");
                    let (rms, peak) = m66_levels(&vfs, p);
                    eprintln!("BUG-248a {bsc} {rms:6.1} dBFS rms {peak:5.1} peak  {p}");
                    assert!(rms > -25.0 && peak > -3.0, "{p}: {rms} / {peak}");
                }
            }
        }
        for old in [
            "data/sound/wav/explosions/mines/medium_explosion_mines_01.smf",
            "data/sound/wav/explosions/mines/medium_explosion_mines_02.smf",
        ] {
            assert!(!at.contains(old) && !ap.contains(old), "{old}");
        }
        let all_smf: Vec<String> = vfs
            .iter()
            .filter(|e| e.vfs_path.ends_with(".smf"))
            .map(|e| e.vfs_path.clone())
            .collect();
        let m38 = RawM38Pools::load(&vfs, &all_smf);
        let mine = m38.paths.get(&M38Key::Weapon(WeaponSound::Mine)).expect("mine bank");
        for p in mine {
            assert!(ap.contains(p), "{p} is not a retail mine clip");
        }
        let m66 = RawM66Pools::load(&vfs);
        for (name, pool) in [
            ("at impact", &m66.mine_at_impact),
            ("at body", &m66.mine_at_body),
            ("at metal", &m66.mine_at_metal),
            ("ap body", &m66.mine_ap_body),
            ("ap muffled", &m66.mine_ap_muffled),
            ("ap tail", &m66.mine_ap_tail),
        ] {
            assert!(!pool.is_empty(), "{name}");
        }
        let at_db = m66_mean_rms(&vfs, &MINE_AT_IMPACT_CLIPS);
        let old_db = m66_mean_rms(
            &vfs,
            &[
                "data/sound/wav/explosions/mines/medium_explosion_mines_01.smf",
                "data/sound/wav/explosions/mines/medium_explosion_mines_02.smf",
            ],
        );
        eprintln!("BUG-248a AT mine impact {at_db:6.1} dBFS vs old mines_01/02 {old_db:6.1}");
        assert!(at_db > old_db, "{at_db} vs {old_db}");
    }

    /// Live archives (BUG-248b): the Sexton and the base 25-pounders fire
    /// `uk_sexton_25lb_fire.bsc` / `uk_25lb_87mm_howitzer_fire.bsc` (25-pounder plus the
    /// leFH's 105 mm), heard far off through the distant `.bsc`, and shriek in with
    /// `artillery_incoming_mn`. No clip is a rocket.
    #[test]
    fn bug248b_live_sexton_fires_the_25_pounder_not_rockets() {
        let Some(vfs) = retail_vfs() else {
            eprintln!("skipping: CoH2 install not found");
            return;
        };
        let all_smf: Vec<String> = vfs
            .iter()
            .filter(|e| e.vfs_path.ends_with(".smf"))
            .map(|e| e.vfs_path.clone())
            .collect();
        let sexton = bsc_clips(&retail_bsc(&vfs, "weapons/cannon/british/uk_sexton_25lb_fire"));
        let base = bsc_clips(&retail_bsc(&vfs, "weapons/cannon/british/uk_25lb_87mm_howitzer_fire"));
        let distant = bsc_clips(&retail_bsc(&vfs, "weapons/cannon/british/uk_25lb_87mm_howitzer_distant_fire"));
        let m38 = RawM38Pools::load(&vfs, &all_smf);
        let gun = m38.paths.get(&M38Key::Weapon(WeaponSound::How25Pdr)).expect("25-pounder");
        let layers: Vec<String> = HOWITZER_25PDR_BODY_CLIPS.iter().map(|s| s.to_string()).collect();
        for p in gun.iter().chain(&layers) {
            assert!(sexton.contains(p) && base.contains(p), "{p}");
            for wrong in ["rocket", "katyusha", "nebelwerfer", "walking_stuka", "p47"] {
                assert!(!p.contains(wrong), "{p} is a rocket clip");
            }
            let (rms, peak) = m66_levels(&vfs, p);
            eprintln!("BUG-248b 25-pounder {rms:6.1} dBFS rms {peak:5.1} peak  {p}");
            assert!(rms > -20.0, "{p}: {rms}");
        }
        for p in HOWITZER_25PDR_DISTANT_CLIPS {
            assert!(distant.contains(p), "{p}");
            let (rms, _) = m66_levels(&vfs, p);
            eprintln!("BUG-248b 25-pounder distant {rms:6.1} dBFS rms  {p}");
        }
        let m66 = RawM66Pools::load(&vfs);
        assert_eq!(m66.howitzer_25pdr_body.len(), 2);
        assert_eq!(m66.howitzer_25pdr_distant.len(), 2);
        // The incoming shriek every tube shell now earns is retail `artillery_incoming_mn`
        // (`artillery_shell_pak_howitzer.bsc`).
        let shell = m66_bsc_paths(&retail_bsc(&vfs, "weapons/artillery/artillery_shell_pak_howitzer"));
        assert!(shell.contains(FIELD_GUN_INCOMING_CLIP));
        assert!(is_artillery_incoming_clip(FIELD_GUN_INCOMING_CLIP));
        assert!(all_smf.iter().any(|p| p == FIELD_GUN_INCOMING_CLIP));
    }

    // ---- M86 Lane 3: every battle event speaks, in its own army's voice, once -------------

    fn m86_world(army: Faction) -> (poz2_sim::SimWorld, u32, u32, u32) {
        let mut w = m31_world();
        w.squads.clear();
        w.players[0].faction = army;
        let inf = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
        let foe = w.spawn_squad(1, SquadRole::LineInfantry).unwrap();
        let tank = w.spawn_squad(1, SquadRole::LightTank).unwrap();
        put(&mut w, inf, 0.0, 0.0);
        put(&mut w, foe, 40.0, 0.0);
        put(&mut w, tank, 60.0, 0.0);
        (w, inf, foe, tank)
    }

    #[test]
    fn m86_an_order_is_answered_for_what_it_asks() {
        use OrderVoice as O;
        use poz2_sim::SimCommand as C;
        let (mut w, inf, foe, tank) = m86_world(Faction::British);
        let gun = w.spawn_squad(1, SquadRole::MachineGun).unwrap();
        let note = |w: &poz2_sim::SimWorld, cmd: C| order_note(w, 0, &[cmd]).map(|n| (n.squad, n.voice));
        let go = |squad_id| C::Move { squad_id, x: 5.0, z: 5.0, facing: None };
        assert_eq!(note(&w, go(inf)), Some((inf, O::Move)));
        assert_eq!(note(&w, C::Queued(Box::new(go(inf)))), Some((inf, O::Move)));
        assert_eq!(note(&w, C::Capture { squad_id: inf, point_id: 1 }), Some((inf, O::Capture)));
        assert_eq!(note(&w, C::Retreat { squad_id: inf }), Some((inf, O::Retreat)));
        for (target_id, voice) in [(foe, O::AttackInfantry), (tank, O::AttackArmor), (gun, O::Attack)] {
            assert_eq!(note(&w, C::AttackSquad { squad_id: inf, target_id }), Some((inf, voice)));
        }
        // Another player's squads never answer you, and neither do the dead.
        assert_eq!(note(&w, go(foe)), None);
        // The first own squad among several orders answers for all of them.
        let mixed = [go(foe), C::Retreat { squad_id: inf }, go(inf)];
        assert_eq!(order_note(&w, 0, &mixed), Some(OrderNote { squad: inf, voice: O::Retreat }));
        w.squads.get_mut(&inf).unwrap().models = 0;
        assert_eq!(note(&w, go(inf)), None);
    }

    fn m86_shell(owner_team: u8, x: f32, z: f32) -> poz2_sim::ActiveGrenade {
        poz2_sim::ActiveGrenade {
            id: 7,
            owner_team,
            start_x: 90.0,
            start_z: 0.0,
            target_x: x,
            target_z: z,
            fuse_remaining: 2.9,
            fuse_total: 3.0,
            payload: GrenadePayload::Blast,
            source_player: owner_team,
            source_name: "leFH 18 Howitzer".into(),
            source_role: SquadRole::Mortar,
            source_mortar: true,
            source_squad: None,
        }
    }

    /// #90: "Enemy artillery!" is kept for howitzers and rocket salvos.
    #[test]
    fn only_heavy_guns_and_rockets_are_called_artillery() {
        let (mut w, ..) = m86_world(Faction::British);
        let mut called = |name: &str, role: SquadRole, mortar: bool| {
            let payload = if mortar { GrenadePayload::Blast } else { GrenadePayload::Shell { radius_dm: 40, damage: 60 } };
            w.grenades = vec![poz2_sim::ActiveGrenade {
                source_name: name.into(),
                source_role: role,
                source_mortar: mortar,
                payload,
                ..m86_shell(1, 6.0, 0.0)
            }];
            !incoming_fire_routes(&w, 0).is_empty()
        };
        for name in ["leFH 18 Howitzer", "ML-20 152mm Howitzer"] {
            assert!(called(name, SquadRole::Mortar, true), "{name}");
        }
        // Rocket salvos carry no mortar flag, and used to fall without a word.
        for name in ["Panzerwerfer 42", "Katyusha"] {
            assert!(called(name, SquadRole::RocketArtillery, false), "{name}");
        }
        for name in ["GrW 34 Mortar Team", "M2 60mm Mortar", "PM-41 82mm Mortar", "Mortar Pit", "le.IG 18"] {
            assert!(!called(name, SquadRole::Mortar, true), "{name}");
        }
        // The heavy bombs of a call-in for which the sim flies no plane to be called out instead.
        w.grenades = vec![poz2_sim::ActiveGrenade {
            source_name: "Stuka Bombing Strike".into(),
            source_role: SquadRole::LineInfantry,
            payload: GrenadePayload::Shell { radius_dm: 150, damage: 400 },
            start_x: 26.0,
            ..m86_shell(1, 6.0, 0.0)
        }];
        assert!(!incoming_fire_routes(&w, 0).is_empty(), "500 lb bombs");
    }

    /// #90: "I'm burning!" follows fire and "Flamethrower!" a flamethrower; a man shot with a
    /// rifle is only down.
    #[test]
    fn a_man_burns_only_in_fire() {
        for army in ARMIES {
            let (mut w, inf, foe, _) = m86_world(army);
            let cast = squad_speaker(&w, &w.squads[&inf]).unwrap();
            let line = |w: &poz2_sim::SimWorld| {
                let ev = poz2_sim::VoiceTriggerEvent::ModelLost { squad_id: inf, team: 0, owner: 0, x: 0.0, z: 0.0 };
                m38_trigger_route(w, &ev, 0).and_then(|r| r.voice)
            };
            let is = |l| Some(TriggerVoice::Voice(cast, l));
            assert_eq!(line(&w), is(VoiceLine::ManDown), "{army:?}");
            let shot = |stem: &str| ShotEvent {
                shooter_id: Some(foe),
                team: 1,
                to: (0.0, 0.0),
                weapon_stem: stem.into(),
                ..Default::default()
            };
            w.last_shots = vec![shot("kar98k_rifle_mp")];
            assert_eq!(line(&w), is(VoiceLine::ManDown), "{army:?}");
            w.last_shots = vec![shot("flamethrower_roks3_mp")];
            assert_eq!(line(&w), is(VoiceLine::Burning), "{army:?}");
            assert!(flamethrower_on(&w, &w.squads[&inf]));
            // Burning ground is fire, but nobody's flamethrower; white phosphorus is neither.
            w.last_shots.clear();
            w.fire_zones = vec![poz2_sim::FireZone {
                id: 9,
                x: 1.0,
                z: 0.0,
                radius: 4.0,
                owner_team: 1,
                ttl_ticks: 40,
                max_ttl_ticks: 40,
                dps: 5.0,
                source_player: 1,
                source_name: String::new(),
                source_role: SquadRole::LineInfantry,
                source_mortar: false,
                source_squad: None,
            }];
            assert_eq!(line(&w), is(VoiceLine::Burning), "{army:?}");
            assert!(!flamethrower_on(&w, &w.squads[&inf]));
            w.m50.wp_burns = vec![(9, 1.0, 0.0, 1)];
            assert_eq!(line(&w), is(VoiceLine::ManDown), "{army:?}");
        }
        assert_eq!(VoiceLine::Burning.fallback(), Some(VoiceLine::ManDown));
        assert!(general_chatter("a/sb_gs1_bat_gein00_lt_s_1.smf") && !general_chatter("a/sb_gs1_bat_geft00_lt_s_1.smf"));
    }

    /// #90: read by the text retail files under each clip, no line of the pools that play under
    /// any fire speaks of burning, in any army.
    #[test]
    fn live_no_general_speech_pool_speaks_of_fire() {
        let Some(vfs) = retail_vfs() else {
            eprintln!("skipped: no retail install");
            return;
        };
        let Ok(text) = poz2_rgd::UcsTable::load_from_coh2_dir(&vfs.root_dir, "english") else {
            eprintln!("skipped: no string file");
            return;
        };
        let all: Vec<String> =
            vfs.iter().filter(|e| e.vfs_path.ends_with(".smf")).map(|e| e.vfs_path.clone()).collect();
        let speaks_of_fire = |path: &str| {
            let file = path.rsplit('/').next().unwrap_or(path);
            let id = file.split(['_', '.']).find(|p| p.len() == 8 && p.bytes().all(|b| b.is_ascii_digit()));
            let line = id.and_then(|i| i.parse().ok()).and_then(|i| text.get(i)).unwrap_or_default().to_ascii_lowercase();
            ["burning", "on fire", "cooking", "roast", "flame"].iter().any(|w| line.contains(w))
        };
        let m38 = RawM38Pools::load(&vfs, &all);
        let mut seen = 0;
        for (key, paths) in &m38.paths {
            let general = matches!(key, M38Key::Casualty(_))
                || matches!(key, M38Key::Voice(_, VoiceLine::ManDown | VoiceLine::Abandon | VoiceLine::Pinned));
            for p in paths.iter().filter(|_| general) {
                seen += 1;
                assert!(!speaks_of_fire(p), "{key:?}: {p}");
            }
            if matches!(key, M38Key::Voice(_, VoiceLine::Burning)) {
                assert!(paths.iter().all(|p| speaks_of_fire(p)), "{key:?}: {paths:?}");
            }
        }
        for (label, p) in &RawM31Pools::load(&vfs, &all).paths {
            if label.starts_with("under_fire_inf") || label.starts_with("under_fire_tank") {
                seen += 1;
                assert!(!speaks_of_fire(p), "{label}: {p}");
            }
        }
        assert!(seen > 40, "{seen} clips read");
    }

    #[test]
    fn m86_artillery_is_called_out_by_the_squad_it_falls_on() {
        for army in ARMIES {
            let (mut w, inf, ..) = m86_world(army);
            let cast = squad_speaker(&w, &w.squads[&inf]).unwrap();
            let kinds = |w: &poz2_sim::SimWorld| -> Vec<TriggerKind> {
                incoming_fire_routes(w, 0).iter().map(|r| r.kind).collect()
            };
            assert!(kinds(&w).is_empty());
            w.grenades = vec![m86_shell(1, 6.0, 0.0)];
            let routes = incoming_fire_routes(&w, 0);
            assert_eq!(routes.len(), 1, "{army:?}");
            assert_eq!(routes[0].kind, TriggerKind::ArtilleryIncoming);
            assert_eq!(routes[0].voice, Some(TriggerVoice::Voice(cast, VoiceLine::Artillery)));
            // A whole salvo is one shout.
            w.grenades = (0..6).map(|i| m86_shell(1, i as f32, 2.0)).collect();
            assert_eq!(kinds(&w), [TriggerKind::ArtilleryIncoming]);
            // Silent: your own shells, far ones, shells long in the air, direct fire, grenades.
            let quiet = [
                m86_shell(0, 6.0, 0.0),
                m86_shell(1, ARTILLERY_WARNING_RADIUS_M + 3.0, 0.0),
                poz2_sim::ActiveGrenade { fuse_remaining: 1.5, ..m86_shell(1, 6.0, 0.0) },
                poz2_sim::ActiveGrenade { fuse_remaining: 0.5, fuse_total: 0.6, ..m86_shell(1, 6.0, 0.0) },
                poz2_sim::ActiveGrenade {
                    source_mortar: false,
                    payload: GrenadePayload::BundleGrenade,
                    ..m86_shell(1, 6.0, 0.0)
                },
                poz2_sim::ActiveGrenade { source_name: "GrW 34 Mortar Team".into(), ..m86_shell(1, 6.0, 0.0) },
            ];
            for g in quiet {
                w.grenades = vec![g.clone()];
                assert!(kinds(&w).is_empty(), "{army:?} {g:?}");
            }
        }
    }

    /// Played through the gate at the sim's 8 Hz with every trigger asking all the time,
    /// speech stays a steady trickle and no trigger beats its own cooldown.
    #[test]
    fn m86_a_minute_of_constant_events_never_turns_into_spam() {
        use TriggerKind as T;
        let kinds = [
            T::GrenadeIncoming,
            T::ArtilleryIncoming,
            T::AirStrikeIncoming,
            T::SquadWiped,
            T::VehicleCritical,
            T::EnemySpotted,
            T::ModelLost,
            T::CaptureComplete,
            T::RepairComplete,
            T::BuildingComplete,
        ];
        let mut gate = M38VoiceGate::default();
        let mut hold = 0.0f32;
        let mut spoken: Vec<(f32, TriggerKind)> = Vec::new();
        for tick in 0..480 {
            let clock = tick as f32 * 0.125;
            hold = (hold - 0.125).max(0.0);
            let mut asking: Vec<T> = kinds.to_vec();
            asking.sort_by_key(|k| std::cmp::Reverse(k.priority()));
            if let Some(&k) = asking.iter().find(|k| gate.allows(**k, clock, hold)) {
                hold = gate.spoke(k, clock);
                spoken.push((clock, k));
            }
        }
        for k in kinds {
            let at: Vec<f32> = spoken.iter().filter(|s| s.1 == k).map(|s| s.0).collect();
            assert!(at.windows(2).all(|w| w[1] - w[0] >= k.cooldown() - 1.0e-3), "{k:?} {at:?}");
        }
        // A warning may cut into chatter, never into another warning; chatter waits its turn.
        for w in spoken.windows(2) {
            let gap = w[1].0 - w[0].0;
            let least = match (w[0].1.urgent(), w[1].1.urgent()) {
                (true, true) => M38_URGENT_GAP,
                (false, true) => 0.0,
                (_, false) => 1.2,
            };
            assert!(gap >= least - 1.0e-3 && gap > 0.0, "{w:?}");
        }
        assert!(spoken.len() <= 60, "{} lines in a minute", spoken.len());
        let count = |k| spoken.iter().filter(|s| s.1 == k).count();
        assert!((3..=4).contains(&count(T::ArtilleryIncoming)), "one shout per barrage");
        assert!((5..=6).contains(&count(T::AirStrikeIncoming)));
    }

    #[test]
    fn m86_a_squad_says_once_that_it_is_held_down() {
        let mut calls = PinCalls::default();
        assert!(calls.allows(3, false, 10.0));
        calls.spoke(3, false, 10.0);
        // Wavering in and out of suppression stays quiet; going from suppressed to pinned
        // is news, once.
        assert!(!calls.allows(3, false, 12.0));
        assert!(calls.allows(3, true, 12.0));
        calls.spoke(3, true, 12.0);
        assert!(!calls.allows(3, true, 14.0) && !calls.allows(3, false, 14.0));
        // Another squad has its own say.
        assert!(calls.allows(4, false, 14.0));
        assert!(calls.allows(3, false, 12.0 + PIN_CALL_SQUAD_GAP));
        // #90: one call speaks for the squads beside it, but not "suppressed" for "pinned".
        calls.spoke_near((0.0, 0.0), false, 20.0);
        assert!(calls.spoken_for((20.0, 0.0), false, 21.0) && !calls.spoken_for((20.0, 0.0), true, 21.0));
        calls.spoke_near((0.0, 0.0), true, 21.0);
        assert!(calls.spoken_for((20.0, 0.0), true, 22.0) && !calls.spoken_for((60.0, 0.0), true, 22.0));
        assert!(!calls.spoken_for((20.0, 0.0), true, 21.0 + voice_alerts::AREA_CALL_SECS));
    }

    /// Every category of battle speech resolves to clips of the retail install that are
    /// that army's own and report that event, for all five armies.
    #[test]
    fn m86_every_battle_event_speaks_in_all_five_armies() {
        let Some(live) = live_speech_bank() else {
            eprintln!("skipped: no retail install");
            return;
        };
        let b = &live.bank;
        use VoiceLine as L;
        for army in FACTIONS {
            let must = |pool: &[Handle<AudioSource>], tags: &[&str], what: &str| {
                assert!(live.assert_army(army, pool, what) > 0, "{army:?}: {what} is silent");
                if !tags.is_empty() {
                    for h in pool {
                        let names = live.paths(std::slice::from_ref(h));
                        assert!(
                            names.iter().any(|p| tags.iter().any(|t| p.rsplit('/').next().unwrap().contains(t))),
                            "{army:?}: {what} plays {names:?}"
                        );
                    }
                }
            };
            let (mut w, inf, ..) = m86_world(army);
            let armor = w.spawn_squad(0, SquadRole::LightTank).unwrap();
            for (id, who) in [(inf, "infantry"), (armor, "armour")] {
                let sq = &w.squads[&id];
                let cast = squad_speaker(&w, sq).unwrap();
                let bark = |order| m38_unit_voice_pool(b, army, sq.role, &sq.retail_squad, &sq.display_name, false, order);
                must(bark(false), &[], &format!("{who} selected"));
                for voice in OrderVoice::ALL {
                    let tags: &[&str] = match voice {
                        OrderVoice::Move => &[],
                        OrderVoice::Attack => &["_atk_"],
                        OrderVoice::AttackInfantry => &["_atk_"],
                        OrderVoice::AttackArmor => &["_atk_"],
                        OrderVoice::AttackMove => &["_atm_", "_atk_"],
                        // Crews capture nothing on foot and answer with a plain "moving".
                        OrderVoice::Capture if id == armor => &[],
                        OrderVoice::Capture => &["_cap_"],
                        OrderVoice::Retreat => &["_ret_"],
                    };
                    must(order_reply_pool(b, &w, OrderNote { squad: id, voice }), tags, &format!("{who} {voice:?}"));
                }
                for (line, tag) in [(L::Artillery, "_wrn_art"), (L::AirStrike, "_wrn_ast")] {
                    must(m38_voice_pool(b, cast, line), &[tag], &format!("{who} {line:?}"));
                }
            }
            let foot = squad_speaker(&w, &w.squads[&inf]).unwrap();
            let crew = squad_speaker(&w, &w.squads[&armor]).unwrap();
            let sapper = m38_engineer_speaker(army);
            let i = faction_index(army);
            must(pin_voice_pool(b, army), &["_pin_"], "suppressed or pinned");
            must(&b.m31.under_fire_inf[i], &[], "infantry under fire");
            must(&b.m31.under_fire_tank[i], &[], "armour under fire");
            must(m38_voice_pool(b, foot, L::Grenade), &["_wrn_gnd"], "grenade");
            must(m38_voice_pool(b, foot, L::Capture), &["_cpc_"], "point captured");
            must(m38_voice_pool(b, foot, L::SpotArmor), &["_ufw_gear", "_atk_gear"], "armour spotted");
            must(m38_voice_pool(b, sapper, L::BuildDone), &["_bdc_"], "building done");
            // Soviet and Wehrmacht engineers record no "repaired": the repaired crew answers.
            let repaired = m38_voice_pool(b, sapper, L::RepairDone);
            let repaired = if repaired.is_empty() { m38_voice_pool(b, crew, L::Select) } else { repaired };
            must(repaired, &[], "repair done");
            for line in [L::DamagedEngine, L::DamagedGun, L::DamagedOptics, L::DamagedCrew] {
                must(m38_voice_pool(b, crew, line), &["_vhd_"], &format!("{line:?}"));
            }
            for loss in [IntelLine::LostInfantry, IntelLine::LostLightVehicle, IntelLine::LostTank] {
                must(m38_intel_pool(b, army, loss), &["_fnd_"], &format!("{loss:?}"));
            }
            for code in unit_ready_codes(army) {
                must(announcer_pool(b, army, AnnouncerCue::UnitReady(army, code)), &[], &format!("ready {code}"));
            }
        }
    }

}

/// Milestone 58 Wave 2, render follow-up R8 (BUG-154): one "Grenade!" per volley.
#[cfg(test)]
mod m58_followup_audio_tests {
    use super::first_grenade_warning_for_squad;
    use poz2_sim::VoiceTriggerEvent as E;

    fn incoming(target_squad: poz2_sim::SquadId) -> E {
        E::GrenadeIncoming { team: 0, target_squad, x: 0.0, z: 0.0, is_satchel: false }
    }

    #[test]
    fn m58_r8_a_grenade_assault_warns_each_squad_once() {
        let events = vec![incoming(4), incoming(4), incoming(5), incoming(4)];
        let kept: Vec<usize> = events
            .iter()
            .enumerate()
            .filter(|(i, ev)| first_grenade_warning_for_squad(&events, *i, ev))
            .map(|(i, _)| i)
            .collect();
        assert_eq!(kept, vec![0, 2]);
    }
}

#[cfg(test)]
mod match_found_chime_tests {
    use super::*;

    #[test]
    fn the_made_up_chime_is_audible_and_never_clips() {
        use bevy::audio::Decodable;
        let wav = match_found_bells();
        let samples: Vec<f32> = AudioSource { bytes: wav.clone().into() }.decoder().collect();
        assert_eq!(samples.len() * 2 + 44, wav.len(), "the header matches the data");
        let peak = samples.iter().fold(0.0f32, |a, s| a.max(s.abs())) * 32_768.0;
        assert!((8_000.0..32_000.0).contains(&peak), "{peak}");
        assert!(samples.last().unwrap().abs() * 32_768.0 < 50.0, "it ends in silence");
    }

    /// The count climbs over its last three seconds, however long it is.
    #[test]
    fn the_count_climbs_to_the_start() {
        let pitch = |left| COUNTDOWN_PITCHES[countdown_step(left)];
        assert_eq!(pitch(5), pitch(4));
        assert!(pitch(4) < pitch(3) && pitch(3) < pitch(2) && pitch(2) < pitch(1));
        assert_eq!((pitch(0), pitch(255)), (pitch(1), pitch(4)), "whatever a server sends");
        // The tone is there, not only in the table: it crosses zero as often as its pitch says.
        use bevy::audio::Decodable;
        for hz in COUNTDOWN_PITCHES {
            let samples: Vec<f32> = AudioSource { bytes: countdown_tick_wav(hz).into() }.decoder().collect();
            let held = &samples[4410..6615];
            let crossings = held.windows(2).filter(|s| s[0] < 0.0 && s[1] >= 0.0).count() as f32;
            assert!((crossings / 0.05 - hz).abs() < 45.0, "{hz} Hz: {crossings} in 50 ms");
        }
    }

    /// The count and the start of a match are heard, and the start stands out.
    #[test]
    fn the_made_up_opening_is_audible_and_never_clips() {
        use bevy::audio::Decodable;
        let heard = |wav: Vec<u8>| {
            let samples: Vec<f32> = AudioSource { bytes: wav.into() }.decoder().collect();
            let peak = samples.iter().fold(0.0f32, |a, s| a.max(s.abs()));
            assert!((0.25..0.99).contains(&peak), "{peak}");
            assert!(samples.last().unwrap().abs() < 0.002, "it ends in silence");
            samples.iter().map(|s| s * s).sum::<f32>()
        };
        let start = heard(opening_drum_wav());
        for hz in COUNTDOWN_PITCHES {
            let tick = heard(countdown_tick_wav(hz));
            assert!(start > 3.0 * tick, "the start {start} against a tick {tick}");
        }
    }
}
