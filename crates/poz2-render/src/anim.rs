use std::collections::HashMap;

use bevy::prelude::*;
use bevy::mesh::skinning::SkinnedMesh;
use poz2_art::{RgaArchive, RgaChannel, RgaClip};
use poz2_sim::{CoverLevel, OrderKind, SquadId, SuppressionState, VAULT_COVER_SECS};
use poz2_vfs::Vfs;

use crate::battlefield_jump::BattleTime;
use crate::SimResource;
use crate::units::{HeldJoint, UnitArtKind, UnitRenderLibrary};

/// The clip ids by the name the M55 brief uses (`AnimClipId::Vault`).
#[cfg(test)]
pub type AnimClipId = SoldierClipId;

/// Named skeletal animation states shared by all 5 CoH2 factions' infantry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SoldierClipId {
    StandIdle,
    CrouchIdle,
    Run,
    CombatJog,
    CrouchRun,
    /// M85: retail's walk (`ready/stand/slow/forward`), its walk with the weapon up
    /// (`aim/stand/slow/forward`) and its sprint (`ready/stand/v_fast/forward`): a crew
    /// wheeling its gun walks, a routed squad sprints ([`Legs`]).
    Walk,
    CombatWalk,
    Sprint,
    StandAim,
    CrouchAim,
    StandFireOverlay,
    CrouchFireOverlay,
    Build,
    /// Retail hop over a wall (`basemotion.rga` `vault/vault_01`). Without an install it
    /// falls back to the crouch run with a procedural hurdle arc ([`vault_hurdle_pose`]).
    Vault,
    DeathForward1,
    DeathForward2,
    DeathBack1,
    /// M85: retail's falls to a man's right and left (`death/death_right_side01`,
    /// `death_left_side01`), for a blow from that side's opposite (`fallen_soldiers::fall_for`).
    DeathRight1,
    DeathLeft1,
    DeathSnipe,
    /// Retail rifle prone rest pose (`aim/prone/stop/hub_pose/aim_01`): body flat on the ground.
    ProneIdle,
    /// Retail pinned cower (`ready/prone/stop/pinned/pinned_01`), played while pinned and still.
    PronePinned,
    /// Retail armed belly crawl (`ready/prone/very_slow/prone_crawl_armed`).
    ProneCrawl,
    /// Retail prone aim (`aim/prone/stop/aim/m_centre`).
    ProneAim,
    /// Retail prone rifle shot (`aim/prone/stop/fire/m_centre`), layered like the other fire overlays.
    ProneFireOverlay,
    /// M85: retail's ways down to the ground and up again, from a run and from standing
    /// (`rifle.rga` `ready/transitions/crouch/*_to_prone`, `ready/transitions/prone/prone_to_*`).
    RunToProne,
    StopToProne,
    ProneToRun,
    ProneToStop,
    /// Retail death from the prone pose (`death/death_prone_01`).
    DeathProne,
    /// Retail standing frag throw (`grenade.rga` `pineapple_grenade_fire`): frag, bundle,
    /// incendiary, smoke and AT grenades and satchels.
    GrenadeThrow,
    /// Retail prone throw (`grenade.rga` `grenade_prone`).
    GrenadeThrowProne,
    /// Retail Molotov wind-up and throw (`grenade.rga` `molotov_throw_01`).
    MolotovThrow,
    /// Retail rifle-grenade launch (`rifle.rga` `aim/stand/stop/rifle_grenade/rifle_grenade_fire`).
    RifleGrenadeFire,
    /// M79: retail Panzerfaust kneel-and-fire (`panzerfaust_100.rga` `kneel/fire`).
    PanzerfaustFire,
    /// Retail standing rifle reload (`rifle.rga` `aim/stand/stop/reload/reload_m1`).
    Reload,
    /// Retail kneeling reload, played in cover or under suppression
    /// (`rifle.rga` `aim/kneel/stop/reload/reload_m1`).
    ReloadKneel,
    /// Retail prone reload (`rifle.rga` `aim/prone/stop/reload/reload_m1`).
    ReloadProne,
    /// Retail flamethrower aim (`flamethrowers.rga` `aim/stand/stop/aim/m_centre`).
    FlameIdle,
    /// Retail flamethrower burst (`flamethrowers.rga` `aim/stand/stop/fire/m_centre`).
    FlameFire,
    /// Retail engineer build (`sandbag.rga` `sandbag/build_01`): stoop, lift and set,
    /// for buildings, sandbags, wire and every other construction.
    BuildKneel,
    /// Retail blow-torch weld on a vehicle (`blow_torch.rga` `repairvehicles_animation_master`).
    RepairWeld,
    /// AT-gun gunner kneeling at the sight (`antitank_guns.rga`
    /// `unhitch/ready/idle/tense/hub_a/01_gunner`); every team weapon's gunner falls back to it.
    CrewOperate,
    /// AT-gun gunner firing reaction (`antitank_guns.rga`
    /// `unhitch/ready/aim/level/center_0_degrees/fire`, gunner bones).
    CrewFire,
    /// AT-gun loader crouched at the breech (`antitank_guns.rga`
    /// `unhitch/ready/idle/tense/hub_a/01_loader`).
    CrewLoaderOperate,
    /// AT-gun loader reloading after a shot (`antitank_guns.rga`
    /// `unhitch/ready/aim/level/center_0_degrees/reload`, loader bones).
    CrewLoaderFire,
    /// MG gunner lying behind the gun (`hmg_platforms.rga` `idle_prone`, gunner bones).
    MgCrewOperate,
    /// MG gunner firing (`hmg_platforms.rga` `fire`, gunner bones).
    MgCrewFire,
    /// Gunner kneeling at a tall tripod MG (MG42 and MG34 Lafette, Vickers). BUG-296: the
    /// `.abp` of all three names the `heavy_machine_guns` animator, whose set-up pose is
    /// `setup/kneel/stop/aim_mg42_tri/m_centre` (pelvis 0.50 m, hands 1.0 m up at the
    /// receiver). The DShK anti-air clip played here before stood the man bolt upright.
    MgTripodOperate,
    /// Gunner firing a tall tripod MG (`setup/kneel/stop/fire_mg42_tri/m_centre`).
    MgTripodFire,
    /// Mortar gunner kneeling at the tube (`mortar.rga`
    /// `armed/ready/tense_idles/hub_a/idle01_gunner`).
    MortarCrewOperate,
    /// Mortar gunner firing (`mortar.rga` `aim/fire/fire01_gunner`).
    MortarCrewFire,
    /// Mortar loader kneeling by the tube (`mortar.rga`
    /// `armed/ready/tense_idles/hub_a/idle01_loader`).
    MortarLoaderOperate,
    /// Mortar loader dropping a round (`mortar.rga` `aim/fire/fire01_loader`).
    MortarLoaderFire,
    /// Gunner of a tall tripod MG taking it down (`sync/tear_down_mg42_tri`): he gets up from
    /// his knee and stoops over it, both hands on the gun ([`crate::tripod_packing`]).
    MgTripodTearDown,
    /// Mortar gunner and loader on their knees, taking the tube off its plate
    /// (`mortar.rga` `sync/teardown_granatwerfer34_*`). The first folds the legs of a machine
    /// gun just so, from the same side.
    MortarTearDown,
    MortarLoaderTearDown,
    /// How a man holds a folded gun across his chest on the march
    /// (`heavy_machine_guns.rga` `mobile/stand/fast/poses/weapon_pose_01`): one pose of his back
    /// and arms, laid over his walk or run.
    CarryGun,
    /// The two men at the trails of an anti-tank gun on the move, left and right
    /// (`antitank_guns.rga` `unhitch/positioning/motion/forward2`), and of a light gun
    /// (`le_ig_18_inf_support_gun.rga` `crew/run_tense`).
    HaulLeft,
    HaulRight,
    HaulLightLeft,
    HaulLightRight,
    /// M85: a paratrooper on his lines, alive and shot, his three landings and the one he does
    /// not get up from. The clips move his canopy with him (`air_drops::CLIPS`).
    ParaHang,
    ParaHangDead,
    ParaLand1,
    ParaLand2,
    ParaLand3,
    DeathLanding,
    /// M85: a canopy over a crate or a gun, and blowing over once that is down.
    CanopyHangs,
    CanopyFalls,
}

impl SoldierClipId {
    /// The clip to try next when this one is missing from the bank: prone clips fall back to
    /// their crouch twins, so a soldier without retail prone art still crouches on the ground.
    pub fn fallback(self) -> Option<SoldierClipId> {
        match self {
            SoldierClipId::PronePinned => Some(SoldierClipId::ProneIdle),
            SoldierClipId::ProneIdle => Some(SoldierClipId::CrouchIdle),
            SoldierClipId::ProneCrawl => Some(SoldierClipId::CrouchRun),
            SoldierClipId::ProneAim => Some(SoldierClipId::CrouchAim),
            SoldierClipId::ProneFireOverlay => Some(SoldierClipId::CrouchFireOverlay),
            SoldierClipId::DeathProne => Some(SoldierClipId::DeathForward1),
            // A prone throw or reload never stands the soldier back up.
            SoldierClipId::GrenadeThrowProne | SoldierClipId::ReloadProne => {
                Some(SoldierClipId::ProneAim)
            }
            SoldierClipId::MolotovThrow | SoldierClipId::RifleGrenadeFire => {
                Some(SoldierClipId::GrenadeThrow)
            }
            SoldierClipId::PanzerfaustFire => Some(SoldierClipId::CrouchAim),
            SoldierClipId::ReloadKneel => Some(SoldierClipId::Reload),
            SoldierClipId::CombatWalk => Some(SoldierClipId::CombatJog),
            SoldierClipId::Walk | SoldierClipId::Sprint => Some(SoldierClipId::Run),
            SoldierClipId::FlameFire => Some(SoldierClipId::FlameIdle),
            SoldierClipId::FlameIdle => Some(SoldierClipId::StandAim),
            SoldierClipId::BuildKneel | SoldierClipId::RepairWeld => Some(SoldierClipId::Build),
            SoldierClipId::CrewFire => Some(SoldierClipId::CrewOperate),
            SoldierClipId::CrewOperate => Some(SoldierClipId::CrouchAim),
            SoldierClipId::CrewLoaderFire => Some(SoldierClipId::CrewLoaderOperate),
            SoldierClipId::CrewLoaderOperate => Some(SoldierClipId::CrewOperate),
            SoldierClipId::MgCrewFire => Some(SoldierClipId::MgCrewOperate),
            SoldierClipId::MgCrewOperate => Some(SoldierClipId::ProneAim),
            SoldierClipId::MgTripodFire => Some(SoldierClipId::MgTripodOperate),
            // A tripod gunner never drops to the ground for want of his clip.
            SoldierClipId::MgTripodOperate => Some(SoldierClipId::CrouchAim),
            SoldierClipId::MortarCrewFire => Some(SoldierClipId::MortarCrewOperate),
            SoldierClipId::MortarCrewOperate => Some(SoldierClipId::CrewOperate),
            SoldierClipId::MortarLoaderFire => Some(SoldierClipId::MortarLoaderOperate),
            SoldierClipId::MortarLoaderOperate => Some(SoldierClipId::CrewLoaderOperate),
            SoldierClipId::MgTripodTearDown => Some(SoldierClipId::MgTripodOperate),
            SoldierClipId::MortarTearDown => Some(SoldierClipId::MortarCrewOperate),
            SoldierClipId::MortarLoaderTearDown => Some(SoldierClipId::MortarLoaderOperate),
            SoldierClipId::HaulLeft
            | SoldierClipId::HaulRight
            | SoldierClipId::HaulLightLeft
            | SoldierClipId::HaulLightRight => Some(SoldierClipId::Walk),
            // No retail vault: the crouch run, lifted over the wall by `vault_hurdle_pose`.
            SoldierClipId::Vault => Some(SoldierClipId::CrouchRun),
            _ => None,
        }
    }

    /// A one-shot or looping action clip from milestone 32 (grenades, reloads, flamers,
    /// engineer work and team-weapon crews): it carries its own hands, so no rifle
    /// overlay or fire recoil is laid over it.
    pub fn is_action(self) -> bool {
        matches!(
            self,
            SoldierClipId::GrenadeThrow
                | SoldierClipId::GrenadeThrowProne
                | SoldierClipId::MolotovThrow
                | SoldierClipId::RifleGrenadeFire
                | SoldierClipId::PanzerfaustFire
                | SoldierClipId::Reload
                | SoldierClipId::ReloadKneel
                | SoldierClipId::ReloadProne
                | SoldierClipId::FlameIdle
                | SoldierClipId::FlameFire
                | SoldierClipId::BuildKneel
                | SoldierClipId::RepairWeld
                | SoldierClipId::Build
        ) || self.is_crew()
            || self.is_haul()
            || self.is_jump()
    }

    /// He pushes a gun along by its trail.
    pub fn is_haul(self) -> bool {
        matches!(
            self,
            SoldierClipId::HaulLeft
                | SoldierClipId::HaulRight
                | SoldierClipId::HaulLightLeft
                | SoldierClipId::HaulLightRight
        )
    }

    /// M85: he is on the lines of his canopy, or landing with it.
    pub fn is_jump(self) -> bool {
        matches!(
            self,
            SoldierClipId::ParaHang
                | SoldierClipId::ParaHangDead
                | SoldierClipId::ParaLand1
                | SoldierClipId::ParaLand2
                | SoldierClipId::ParaLand3
                | SoldierClipId::DeathLanding
        )
    }

    /// A team-weapon crew clip (MG, AT gun or mortar gunner or loader).
    pub fn is_crew(self) -> bool {
        matches!(
            self,
            SoldierClipId::CrewOperate
                | SoldierClipId::CrewFire
                | SoldierClipId::CrewLoaderOperate
                | SoldierClipId::CrewLoaderFire
                | SoldierClipId::MgCrewOperate
                | SoldierClipId::MgCrewFire
                | SoldierClipId::MgTripodOperate
                | SoldierClipId::MgTripodFire
                | SoldierClipId::MortarCrewOperate
                | SoldierClipId::MortarCrewFire
                | SoldierClipId::MortarLoaderOperate
                | SoldierClipId::MortarLoaderFire
                | SoldierClipId::MgTripodTearDown
                | SoldierClipId::MortarTearDown
                | SoldierClipId::MortarLoaderTearDown
        )
    }

    /// M85: he crouches or kneels in it, or lies.
    pub fn is_low(self) -> bool {
        self.is_prone()
            || self.is_crew()
            || matches!(
                self,
                SoldierClipId::CrouchIdle
                    | SoldierClipId::CrouchAim
                    | SoldierClipId::CrouchFireOverlay
                    | SoldierClipId::ReloadKneel
                    | SoldierClipId::BuildKneel
                    | SoldierClipId::RepairWeld
                    | SoldierClipId::PanzerfaustFire
            )
    }

    /// One of the prone clips whose own pelvis height lays the body on the ground.
    pub fn is_prone(self) -> bool {
        matches!(
            self,
            SoldierClipId::ProneIdle
                | SoldierClipId::PronePinned
                | SoldierClipId::ProneCrawl
                | SoldierClipId::ProneAim
                | SoldierClipId::ProneFireOverlay
                | SoldierClipId::DeathProne
                | SoldierClipId::GrenadeThrowProne
                | SoldierClipId::ReloadProne
                | SoldierClipId::MgCrewOperate
                | SoldierClipId::MgCrewFire
        )
    }
}

/// Where a milestone-32 combat clip lives in the live retail archives. `crew` names the
/// team-weapon rig prefix (`gunner_` / `loader_`) whose `<prefix>metarig_*` bones drive the
/// soldier's `metarig_*` skeleton, and `parent_bone` the weapon `.rgm` bone the crew pelvis
/// hangs from (its rest rotation is folded into the pelvis channel at load).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RetailActionClip {
    pub id: SoldierClipId,
    pub rga: &'static str,
    pub clip: &'static str,
    pub crew: Option<&'static str>,
    pub parent_bone: Option<(&'static str, &'static str)>,
}

const GRENADE_RGA: &str = "data/art/armies/common/weapons/grenade/grenade.rga";
const RIFLE_RGA: &str = "data/art/armies/common/weapons/rifle/rifle.rga";
const FLAME_RGA: &str = "data/art/armies/common/weapons/flamethrowers/flamethrowers.rga";
const SANDBAG_RGA: &str = "data/art/armies/common/props/sandbag/sandbag.rga";
const BLOW_TORCH_RGA: &str = "data/art/armies/common/props/blow_torch/blow_torch.rga";
const AT_GUN_RGA: &str = "data/art/armies/common/vehicles/antitank_guns/antitank_guns.rga";
const HMG_RGA: &str = "data/art/armies/common/weapons/hmg_platforms/hmg_platforms.rga";
/// BUG-296: the rig `mg42_heavy_tripod.abp`, `mg34_heavy_tripod.abp` and `vickers_hmg.abp`
/// name as their animator (the Maxim's and DShK's `.abp` name `hmg_platforms` instead).
pub(crate) const TRIPOD_HMG_RGA: &str = "data/art/armies/common/weapons/heavy_machine_guns/heavy_machine_guns.rga";
/// The tripod gunner's pelvis hangs from `hmg_root_bone`, a Z-up bone at the gun's origin.
pub(crate) const TRIPOD_HMG_ROOT: (&str, &str) =
    ("data/art/armies/common/weapons/heavy_machine_guns/heavy_machine_guns.rgm", "hmg_root_bone");
/// `hmg_root_bone`'s rest rotation (Z up to Y up), used only when that model cannot be read.
const TRIPOD_HMG_ROOT_REST: [f32; 4] = [-std::f32::consts::FRAC_1_SQRT_2, 0.0, 0.0, std::f32::consts::FRAC_1_SQRT_2];
const MORTAR_RGA: &str = "data/art/armies/common/weapons/mortar/mortar.rga";
const PANZERFAUST_RGA: &str = "data/art/armies/german/weapons/panzerfaust_100/panzerfaust_100.rga";
/// The mortar crew's pelvis hangs from `mortar_orient` in the retail mortar model.
const MORTAR_ORIENT: (&str, &str) = ("data/art/armies/common/weapons/mortar/mortar.rgm", "mortar_orient");
/// `mortar_orient`'s rest rotation in `mortar.rgm`, used only when that model cannot be read.
const MORTAR_ORIENT_REST: [f32; 4] = [0.5, -0.5, -0.5, -0.5];

const LE_IG18_RGA: &str =
    "data/art/armies/west_german/weapons/le_ig_18_inf_support_gun/le_ig_18_inf_support_gun.rga";

/// Rest rotation of a crew rig's parent bone when its model cannot be read.
fn crew_parent_rest(bone: &str) -> [f32; 4] {
    if bone == TRIPOD_HMG_ROOT.1 { TRIPOD_HMG_ROOT_REST } else { MORTAR_ORIENT_REST }
}

const fn action(id: SoldierClipId, rga: &'static str, clip: &'static str) -> RetailActionClip {
    RetailActionClip { id, rga, clip, crew: None, parent_bone: None }
}

const fn crew(
    id: SoldierClipId,
    rga: &'static str,
    clip: &'static str,
    prefix: &'static str,
    parent_bone: Option<(&'static str, &'static str)>,
) -> RetailActionClip {
    RetailActionClip { id, rga, clip, crew: Some(prefix), parent_bone }
}

/// Every milestone-32 combat clip, by its exact retail `.rga` path and clip name (read from
/// the live Steam `Art*.sga` archives, never guessed).
pub const RETAIL_ACTION_CLIPS: [RetailActionClip; 31] = [
    action(SoldierClipId::GrenadeThrow, GRENADE_RGA, "pineapple_grenade_fire"),
    action(SoldierClipId::GrenadeThrowProne, GRENADE_RGA, "grenade_prone"),
    action(SoldierClipId::MolotovThrow, GRENADE_RGA, "molotov_throw_01"),
    action(SoldierClipId::RifleGrenadeFire, RIFLE_RGA, "aim/stand/stop/rifle_grenade/rifle_grenade_fire"),
    action(SoldierClipId::PanzerfaustFire, PANZERFAUST_RGA, "kneel/fire"),
    action(SoldierClipId::Reload, RIFLE_RGA, "aim/stand/stop/reload/reload_m1"),
    action(SoldierClipId::ReloadKneel, RIFLE_RGA, "aim/kneel/stop/reload/reload_m1"),
    action(SoldierClipId::ReloadProne, RIFLE_RGA, "aim/prone/stop/reload/reload_m1"),
    action(SoldierClipId::FlameIdle, FLAME_RGA, "aim/stand/stop/aim/m_centre"),
    action(SoldierClipId::FlameFire, FLAME_RGA, "aim/stand/stop/fire/m_centre"),
    action(SoldierClipId::BuildKneel, SANDBAG_RGA, "sandbag/build_01"),
    action(SoldierClipId::RepairWeld, BLOW_TORCH_RGA, "repairvehicles_animation_master"),
    crew(SoldierClipId::CrewOperate, AT_GUN_RGA, "unhitch/ready/idle/tense/hub_a/01_gunner", "gunner_", None),
    crew(SoldierClipId::CrewFire, AT_GUN_RGA, "unhitch/ready/aim/level/center_0_degrees/fire", "gunner_", None),
    crew(SoldierClipId::CrewLoaderOperate, AT_GUN_RGA, "unhitch/ready/idle/tense/hub_a/01_loader", "loader_", None),
    crew(SoldierClipId::CrewLoaderFire, AT_GUN_RGA, "unhitch/ready/aim/level/center_0_degrees/reload", "loader_", None),
    crew(SoldierClipId::MgCrewOperate, HMG_RGA, "idle_prone", "gunner_", None),
    crew(SoldierClipId::MgCrewFire, HMG_RGA, "fire", "gunner_", None),
    crew(SoldierClipId::MgTripodOperate, TRIPOD_HMG_RGA, "setup/kneel/stop/aim_mg42_tri/m_centre", "gunner_", Some(TRIPOD_HMG_ROOT)),
    crew(SoldierClipId::MgTripodFire, TRIPOD_HMG_RGA, "setup/kneel/stop/fire_mg42_tri/m_centre", "gunner_", Some(TRIPOD_HMG_ROOT)),
    crew(SoldierClipId::MortarCrewOperate, MORTAR_RGA, "armed/ready/tense_idles/hub_a/idle01_gunner", "gunner_", Some(MORTAR_ORIENT)),
    crew(SoldierClipId::MortarCrewFire, MORTAR_RGA, "aim/fire/fire01_gunner", "gunner_", Some(MORTAR_ORIENT)),
    crew(SoldierClipId::MortarLoaderOperate, MORTAR_RGA, "armed/ready/tense_idles/hub_a/idle01_loader", "loader_", Some(MORTAR_ORIENT)),
    crew(SoldierClipId::MortarLoaderFire, MORTAR_RGA, "aim/fire/fire01_loader", "loader_", Some(MORTAR_ORIENT)),
    crew(SoldierClipId::MgTripodTearDown, TRIPOD_HMG_RGA, "sync/tear_down_mg42_tri", "gunner_", Some(TRIPOD_HMG_ROOT)),
    crew(SoldierClipId::MortarTearDown, MORTAR_RGA, "sync/teardown_granatwerfer34_gunner", "gunner_", Some(MORTAR_ORIENT)),
    crew(SoldierClipId::MortarLoaderTearDown, MORTAR_RGA, "sync/teardown_granatwerfer34_loader", "loader_", Some(MORTAR_ORIENT)),
    crew(SoldierClipId::HaulLeft, AT_GUN_RGA, "unhitch/positioning/motion/forward2", "gunner_", None),
    crew(SoldierClipId::HaulRight, AT_GUN_RGA, "unhitch/positioning/motion/forward2", "loader_", None),
    crew(SoldierClipId::HaulLightLeft, LE_IG18_RGA, "crew/run_tense", "ig18_gunner_", None),
    crew(SoldierClipId::HaulLightRight, LE_IG18_RGA, "crew/run_tense", "ig18_loader_", None),
];

/// [`SoldierClipId::CarryGun`], of the back, the neck and the arms alone.
const CARRY_POSE: RetailActionClip = action(SoldierClipId::CarryGun, TRIPOD_HMG_RGA, CARRY_POSE_CLIP);
/// It poses the folded gun's joints too.
pub(crate) const CARRY_POSE_CLIP: &str = "mobile/stand/fast/poses/weapon_pose_01";

fn is_crew_pelvis(key: &str) -> bool {
    key == "metarig_pelvis"
}

/// Turn a team-weapon rig clip into a plain soldier clip: keep only the `<prefix>metarig_*`
/// bones (dropping the gun, the other crewman and the rig controls), strip the prefix, fold
/// the weapon-rig parent's rest rotation into the pelvis, and take the pelvis's gun-relative
/// floor offset out so the soldier stays on his own slot (his height and any step he takes
/// in the clip are kept).
pub fn remap_crew_clip(clip: &RgaClip, prefix: &str, parent_rot: Option<Quat>) -> RgaClip {
    let mut channels = HashMap::new();
    for (key, chan) in &clip.channels {
        let Some(bone) = key.strip_prefix(prefix) else {
            continue;
        };
        if !bone.starts_with("metarig_") {
            continue;
        }
        let mut chan = chan.clone();
        if is_crew_pelvis(bone) {
            if let Some(pr) = parent_rot {
                for q in &mut chan.rotations {
                    let r = (pr * Quat::from_array(*q)).normalize();
                    *q = r.to_array();
                }
                if let Some(ts) = chan.translations.as_mut() {
                    for t in ts.iter_mut() {
                        *t = (pr * Vec3::from_array(*t)).to_array();
                    }
                }
            }
            if let Some(ts) = chan.translations.as_mut()
                && let Some(first) = ts.first().copied()
            {
                for t in ts.iter_mut() {
                    t[0] -= first[0];
                    t[2] -= first[2];
                }
            }
        }
        channels.insert(bone.to_string(), chan);
    }
    RgaClip {
        name: format!("{}#{prefix}", clip.name),
        duration: clip.duration,
        channels,
    }
}

/// Rest rotation of `bone` in the retail model at `rgm`, read live; `None` when missing.
fn rgm_bone_rest_rotation(vfs: &Vfs, rgm: &str, bone: &str) -> Option<Quat> {
    let bytes = vfs.read(rgm).ok()?;
    let model = poz2_art::RgmModel::parse(&bytes).ok()?;
    model
        .bones
        .iter()
        .find(|b| b.name.eq_ignore_ascii_case(bone))
        .map(|b| Quat::from_array(b.local_rot).normalize())
}

/// A flamethrower clip moves the wand on a joint of its own that no soldier has: carry its path
/// over to his `rifle_bone`, where [`attach_held_weapon`] hangs the wand.
fn with_wand_in_hand(mut clip: RgaClip) -> RgaClip {
    if !clip.channels.contains_key("rifle_bone")
        && let Some(mut wand) = clip.channels.get("ax_acs_gun_bone").cloned()
    {
        for q in &mut wand.rotations {
            *q = (Quat::from_array(*q).normalize() * crate::units::GRIP_ROLL.inverse()).to_array();
        }
        clip.channels.insert("rifle_bone".into(), wand);
    }
    clip
}

/// Load every [`RETAIL_ACTION_CLIPS`] entry the archives hold into `clips`, and [`CARRY_POSE`].
fn load_action_clips(vfs: &Vfs, clips: &mut HashMap<SoldierClipId, RgaClip>) {
    let all = || RETAIL_ACTION_CLIPS.iter().chain([&CARRY_POSE]);
    let mut by_rga: Vec<&str> = all().map(|c| c.rga).collect();
    by_rga.sort_unstable();
    by_rga.dedup();
    let mut parents: HashMap<(&str, &str), Quat> = HashMap::new();
    for rga in by_rga {
        let Ok(bytes) = vfs.read(rga) else {
            continue;
        };
        let wanted: Vec<&str> = all()
            .filter(|c| c.rga == rga)
            .map(|c| c.clip)
            .collect();
        let Ok(parsed) = RgaArchive::parse_filtered(&bytes, &wanted) else {
            continue;
        };
        for entry in all().filter(|c| c.rga == rga) {
            let Some(raw) = parsed.get(&poz2_art::rga::normalize_clip_name(entry.clip)) else {
                continue;
            };
            let clip = match entry.crew {
                Some(prefix) => {
                    let parent = entry.parent_bone.map(|(rgm, bone)| {
                        *parents.entry((rgm, bone)).or_insert_with(|| {
                            rgm_bone_rest_rotation(vfs, rgm, bone)
                                .unwrap_or_else(|| Quat::from_array(crew_parent_rest(bone)).normalize())
                        })
                    });
                    remap_crew_clip(raw, prefix, parent)
                }
                None => with_wand_in_hand(raw.clone()),
            };
            if !clip.channels.is_empty() {
                clips.insert(entry.id, clip);
            }
        }
    }
}

/// Retail `.rga` names of the prone set in `rifle.rga` (armed) and `basemotion.rga` (fallbacks).
pub const RIFLE_PRONE_CLIPS: [(&str, SoldierClipId); 5] = [
    ("aim/prone/stop/hub_pose/aim_01", SoldierClipId::ProneIdle),
    ("ready/prone/stop/pinned/pinned_01", SoldierClipId::PronePinned),
    ("ready/prone/very_slow/prone_crawl_armed", SoldierClipId::ProneCrawl),
    ("aim/prone/stop/aim/m_centre", SoldierClipId::ProneAim),
    ("aim/prone/stop/fire/m_centre", SoldierClipId::ProneFireOverlay),
];

/// M85: retail's ways down to the ground and up again with a rifle (`rifle.rga`).
pub const RIFLE_STANCE_CLIPS: [(&str, SoldierClipId); 4] = [
    ("ready/transitions/crouch/run_to_prone", SoldierClipId::RunToProne),
    ("ready/transitions/crouch/stop_to_prone", SoldierClipId::StopToProne),
    ("ready/transitions/prone/prone_to_run", SoldierClipId::ProneToRun),
    ("ready/transitions/prone/prone_to_stop", SoldierClipId::ProneToStop),
];

/// Startup-loaded bank of real CoH2 `.rga` soldier skeletal animation clips.
#[derive(Resource, Default)]
pub struct SoldierAnimBank {
    pub clips: HashMap<SoldierClipId, RgaClip>,
}

impl SoldierAnimBank {
    pub fn load_from_vfs(vfs: &Vfs) -> Self {
        let mut clips = HashMap::new();

        // 1. Full-body locomotion, vaulting & motion-captured death falls from basemotion.rga
        if let Ok(bytes) = vfs.read("data/art/armies/common/base/basemotion/basemotion.rga") {
            let wanted = [
                "ready/stand/fast/forward",
                "aim/stand/medium/forward",
                "ready/crouch/fast/forward",
                "ready/stand/slow/forward",
                "aim/stand/slow/forward",
                "ready/stand/v_fast/forward",
                "vault/vault_01",
                "death/death_forward01",
                "death/death_forward02",
                "death/death_back01",
                "death/death_right_side01",
                "death/death_left_side01",
                "death/death_run_snipe01",
                "death/death_prone_01",
                "ready/prone/v_slow/forward",
                "ready/prone/stop/hub_pose/base_prone",
            ];
            if let Ok(mut parsed) = RgaArchive::parse_filtered(&bytes, &wanted) {
                if let Some(c) = parsed.remove("ready/stand/fast/forward") {
                    clips.insert(SoldierClipId::Run, c);
                }
                if let Some(c) = parsed.remove("aim/stand/medium/forward") {
                    clips.insert(SoldierClipId::CombatJog, c);
                }
                if let Some(c) = parsed.remove("ready/crouch/fast/forward") {
                    clips.insert(SoldierClipId::CrouchRun, c);
                }
                if let Some(c) = parsed.remove("ready/stand/slow/forward") {
                    clips.insert(SoldierClipId::Walk, c);
                }
                if let Some(c) = parsed.remove("aim/stand/slow/forward") {
                    clips.insert(SoldierClipId::CombatWalk, c);
                }
                if let Some(c) = parsed.remove("ready/stand/v_fast/forward") {
                    clips.insert(SoldierClipId::Sprint, c);
                }
                if let Some(c) = parsed.remove("vault/vault_01") {
                    clips.insert(SoldierClipId::Vault, c);
                }
                if let Some(c) = parsed.remove("death/death_forward01") {
                    clips.insert(SoldierClipId::DeathForward1, c);
                }
                if let Some(c) = parsed.remove("death/death_forward02") {
                    clips.insert(SoldierClipId::DeathForward2, c);
                }
                if let Some(c) = parsed.remove("death/death_back01") {
                    clips.insert(SoldierClipId::DeathBack1, c);
                }
                if let Some(c) = parsed.remove("death/death_right_side01") {
                    clips.insert(SoldierClipId::DeathRight1, c);
                }
                if let Some(c) = parsed.remove("death/death_left_side01") {
                    clips.insert(SoldierClipId::DeathLeft1, c);
                }
                if let Some(c) = parsed.remove("death/death_run_snipe01") {
                    clips.insert(SoldierClipId::DeathSnipe, c);
                }
                if let Some(c) = parsed.remove("death/death_prone_01") {
                    clips.insert(SoldierClipId::DeathProne, c);
                }
                // Unarmed prone crawl and rest pose; the armed rifle set below replaces them.
                if let Some(c) = parsed.remove("ready/prone/v_slow/forward") {
                    clips.insert(SoldierClipId::ProneCrawl, c);
                }
                if let Some(c) = parsed.remove("ready/prone/stop/hub_pose/base_prone") {
                    clips.insert(SoldierClipId::ProneIdle, c);
                }
            }
        }

        // 2. Rifle stances, idles, aiming, and upper-body firing recoil from rifle.rga
        if let Ok(bytes) = vfs.read("data/art/armies/common/weapons/rifle/rifle.rga") {
            let wanted = [
                "ready/stand/stop/calm_idles/hub_a/02",
                "ready/stand/stop/cold_idles/standidle01",
                "ready/crouch/stop/tense_idles/hub_a/idle01",
                "aim/stand/stop/aim/aim",
                "aim/crouch/stop/aim/aim",
                "aim/stand/medium/fire/fire",
                "aim/crouch/medium/fire/fire",
            ];
            let wanted: Vec<&str> = wanted
                .iter()
                .copied()
                .chain(RIFLE_PRONE_CLIPS.iter().chain(&RIFLE_STANCE_CLIPS).map(|(name, _)| *name))
                .collect();
            if let Ok(mut parsed) = RgaArchive::parse_filtered(&bytes, &wanted) {
                for (name, id) in RIFLE_PRONE_CLIPS.into_iter().chain(RIFLE_STANCE_CLIPS) {
                    if let Some(c) = parsed.remove(name) {
                        clips.insert(id, c);
                    }
                }
                if let Some(c) = parsed
                    .remove("ready/stand/stop/calm_idles/hub_a/02")
                    .or_else(|| parsed.remove("ready/stand/stop/cold_idles/standidle01"))
                {
                    clips.insert(SoldierClipId::StandIdle, c);
                }
                if let Some(c) = parsed.remove("ready/crouch/stop/tense_idles/hub_a/idle01") {
                    clips.insert(SoldierClipId::CrouchIdle, c);
                }
                if let Some(c) = parsed.remove("aim/stand/stop/aim/aim") {
                    clips.insert(SoldierClipId::StandAim, c);
                }
                if let Some(c) = parsed.remove("aim/crouch/stop/aim/aim") {
                    clips.insert(SoldierClipId::CrouchAim, c);
                }
                if let Some(c) = parsed.remove("aim/stand/medium/fire/fire") {
                    clips.insert(SoldierClipId::StandFireOverlay, c);
                }
                if let Some(c) = parsed.remove("aim/crouch/medium/fire/fire") {
                    clips.insert(SoldierClipId::CrouchFireOverlay, c);
                }
            }
        }

        // 3. Engineer kneeling / shoveling construction loop from shovel_digin.rga
        if let Ok(bytes) = vfs.read("data/art/armies/common/props/shovel_digin/shovel_digin.rga") {
            let wanted = ["dig_digging01"];
            if let Ok(mut parsed) = RgaArchive::parse_filtered(&bytes, &wanted)
                && let Some(c) = parsed.remove("dig_digging01") {
                    clips.insert(SoldierClipId::Build, c);
                }
        }

        // 4. Milestone 32 combat actions: grenades, reloads, flamers, engineer work and the
        //    MG / AT-gun / mortar crews, each from its own retail archive.
        load_action_clips(vfs, &mut clips);

        // 5. M85: paratroopers and what else comes down under a canopy.
        crate::air_drops::load_clips(vfs, &mut clips);

        Self { clips }
    }

    /// The clip to play for `id`, following [`SoldierClipId::fallback`] when it is missing.
    pub fn resolve(&self, id: SoldierClipId) -> Option<(SoldierClipId, &RgaClip)> {
        let mut cur = Some(id);
        while let Some(c) = cur {
            if let Some(clip) = self.clips.get(&c) {
                return Some((c, clip));
            }
            cur = c.fallback();
        }
        None
    }

    /// True when a pinned soldier plays a real retail prone clip (not the crouch fallback),
    /// so the render root must not pitch the body over a second time.
    pub fn has_prone_clips(&self) -> bool {
        [SoldierClipId::PronePinned, SoldierClipId::ProneCrawl]
            .iter()
            .all(|&id| self.resolve(id).is_some_and(|(got, _)| got.is_prone()))
    }
}

/// The bone a man bends at.
const LOWER_BACK: &str = "metarig_spine1";

/// Where joint `name` of a drawn soldier is from the root of his body.
pub(crate) fn joint_in_body<'a>(
    skel: &crate::units::UnitSkeleton,
    joints: &[Entity],
    place: impl Fn(Entity) -> Option<&'a Transform>,
    name: &str,
) -> Option<Transform> {
    let mut bone = skel.bone_keys.iter().position(|k| k == name)?;
    let mut at = *place(*joints.get(bone)?)?;
    while let Ok(parent) = usize::try_from(skel.bones[bone].parent) {
        at = *place(*joints.get(parent)?)? * at;
        bone = parent;
    }
    Some(at)
}

/// Marker on spawned skeletal joint entities so their `Transform` queries stay disjoint.
#[derive(Component)]
pub struct SkeletonJoint;

/// Attached to an infantry `SquadMemberVisual` entity when GPU skeletal skinning is active.
#[derive(Component)]
pub struct SoldierSkeletonRoot {
    pub squad_id: SquadId,
    pub slot_index: usize,
    pub art_kind: UnitArtKind,
    pub joint_entities: Vec<Entity>,
    pub phase: f32,
    pub fire_timer: f32,
    pub aim_timer: f32,
    pub last_shot_tick: u64,
    /// Set while this skeleton is playing its one-shot death fall, so a revive starts clean.
    pub dying: bool,
    /// Seconds left of the one-shot grenade / Molotov / rifle-grenade throw.
    pub grenade_timer: f32,
    /// Length of the throw now playing (its clip runs once over this span).
    pub grenade_total: f32,
    /// Which throw clip plays.
    pub grenade_clip: SoldierClipId,
    /// Highest `ActiveGrenade` id this squad launched that the skeleton has reacted to.
    pub last_grenade_id: u32,
    /// The squad's current wind-up (`Squad::pending_throw`) already started a throw.
    pub windup_seen: bool,
    /// Seconds left of the weapon reload.
    pub reload_timer: f32,
    pub reload_total: f32,
    /// Rounds in the magazine last frame (`u32::MAX` before the first frame).
    pub last_mag: u32,
    /// Seconds left of a team-weapon crew's firing / loading reaction.
    pub crew_fire_timer: f32,
    pub crew_fire_total: f32,
    /// Seconds since the last throw started (large before the first).
    pub since_throw: f32,
    /// M85: on his feet, on the ground or between the two, and his limbs on the way from
    /// one thing he does to the next.
    pub stance: crate::soldier_pose::Stance,
    pub ease: crate::soldier_pose::BodyEase,
}

/// One-shot action timers of one soldier, advanced once per frame. Kept apart from the
/// ECS component so the trigger rules are testable on their own.
impl SoldierSkeletonRoot {
    /// Start a throw of `clip` lasting `secs`, unless one is already playing.
    pub fn start_throw(&mut self, clip: SoldierClipId, secs: f32) -> bool {
        if self.grenade_timer > 0.0 {
            return false;
        }
        let secs = secs.clamp(0.6, MAX_THROW_SECS);
        self.grenade_clip = clip;
        self.grenade_timer = secs;
        self.grenade_total = secs;
        true
    }

    /// Start `clip` for a wind-up that began `elapsed` seconds ago, all of it `secs` long.
    pub fn start_windup(&mut self, clip: SoldierClipId, secs: f32, elapsed: f32) -> bool {
        if self.grenade_timer > 0.0 {
            return false;
        }
        let secs = secs.clamp(0.6, MAX_WINDUP_CLIP_SECS);
        self.grenade_clip = clip;
        self.grenade_timer = (secs - elapsed).clamp(0.05, secs);
        self.grenade_total = secs;
        self.since_throw = 0.0;
        true
    }

    /// The squad's wind-up is over, by a shot or because it was called off: a man who has not
    /// fired by now, or who has been ordered on, leaves the rest of his clip.
    pub fn end_windup(&mut self, moving: bool) {
        let u = one_shot_u(self.grenade_timer, self.grenade_total);
        match self.grenade_clip {
            SoldierClipId::PanzerfaustFire if moving || u < PANZERFAUST_SHOT_U - 0.12 => {
                self.grenade_timer = 0.0;
            }
            SoldierClipId::RifleGrenadeFire if moving || u < RIFLE_GRENADE_SHOT_U - 0.12 => {
                self.grenade_timer = 0.0;
            }
            SoldierClipId::PanzerfaustFire | SoldierClipId::RifleGrenadeFire => {}
            // A throw called off before the release just stops.
            _ if self.grenade_timer > 0.0 && u < THROW_RELEASE_U - 0.12 => self.grenade_timer = 0.0,
            // Thrown: the wind-up was stretched over the sim's, the follow-through is not.
            _ if self.grenade_total > MAX_THROW_SECS => {
                self.grenade_total = MAX_THROW_SECS;
                self.grenade_timer = (1.0 - u) * MAX_THROW_SECS;
            }
            _ => {}
        }
    }

    /// Start a reload lasting `secs`, unless one is already playing.
    pub fn start_reload(&mut self, secs: f32) -> bool {
        if self.reload_timer > 0.0 {
            return false;
        }
        let secs = secs.clamp(0.8, MAX_RELOAD_SECS);
        self.reload_timer = secs;
        self.reload_total = secs;
        true
    }

    /// Start a crew firing / loading reaction lasting `secs` (a new shot restarts it).
    pub fn start_crew_fire(&mut self, secs: f32) {
        let secs = secs.clamp(0.6, MAX_CREW_FIRE_SECS);
        self.crew_fire_timer = secs;
        self.crew_fire_total = secs;
    }

    pub fn tick_actions(&mut self, dt: f32) {
        self.grenade_timer = (self.grenade_timer - dt).max(0.0);
        self.reload_timer = (self.reload_timer - dt).max(0.0);
        self.crew_fire_timer = (self.crew_fire_timer - dt).max(0.0);
        self.since_throw = (self.since_throw + dt).min(1.0e4);
    }
}

/// A throw clip plays once over at most this long, however long its retail clip runs.
pub const MAX_THROW_SECS: f32 = 2.4;
/// The same for a clip that waits on a wind-up of the sim's.
pub const MAX_WINDUP_CLIP_SECS: f32 = 9.0;
/// A reload plays at most this long (a longer weapon cooldown holds the last frame's aim).
pub const MAX_RELOAD_SECS: f32 = 3.2;
/// A crew reaction after an AT-gun or mortar shot plays at most this long.
pub const MAX_CREW_FIRE_SECS: f32 = 3.0;

/// Normalised time in a one-shot action that has `remaining` of `total` seconds left.
pub fn one_shot_u(remaining: f32, total: f32) -> f32 {
    if !(total.is_finite() && total > 1.0e-4) {
        return 1.0;
    }
    (1.0 - remaining / total).clamp(0.0, 1.0)
}

/// Throw clip for a grenade `payload`; `None` for shells and barrages, which no soldier throws.
pub fn throw_clip_for(payload: poz2_sim::GrenadePayload) -> Option<SoldierClipId> {
    use poz2_sim::GrenadePayload as P;
    match payload {
        P::Molotov => Some(SoldierClipId::MolotovThrow),
        P::RifleGrenade => Some(SoldierClipId::RifleGrenadeFire),
        P::Blast | P::BundleGrenade | P::IncendiaryGrenade | P::SatchelCharge => {
            Some(SoldierClipId::GrenadeThrow)
        }
        P::Shell { .. } | P::IncendiaryShell => None,
    }
}

/// How far through retail's `panzerfaust_100/kneel/fire` the round leaves the tube: raised and
/// brought to bear before it, thrown away empty after.
pub const PANZERFAUST_SHOT_U: f32 = 0.465;
/// How far through the rifle-grenade clip the rifle kicks.
pub const RIFLE_GRENADE_SHOT_U: f32 = 0.45;
/// How far through the throw clip the grenade leaves the hand.
pub const THROW_RELEASE_U: f32 = 0.55;

/// BUG-244 (M66b): what the thrower plays over a throw wind-up
/// (`Squad::active_throw_windup`), as `(clip, seconds)`: `snare` is the anti-tank weapon he
/// winds up, `payload` the grenade. A clip that fires something is timed so that its own shot
/// falls on the end of the wind-up, when the sim lets the round fly. PT-11: a grenade or
/// Molotov too, the hand opening at [`THROW_RELEASE_U`] of its clip exactly when the grenade
/// appears (it used to end its clip there, so the arm was down before anything flew).
pub fn windup_clip(
    windup: &poz2_sim::abilities::at_snares::ThrowWindup,
    payload: Option<poz2_sim::GrenadePayload>,
    snare: Option<crate::handheld_at::AtRound>,
) -> (SoldierClipId, f32) {
    use crate::handheld_at::AtRound;
    use poz2_sim::abilities::at_snares::ThrowWindupKind as K;
    let left = windup.total_secs.unwrap_or(windup.remaining_secs).max(windup.remaining_secs);
    match windup.kind {
        K::AtSnare => match snare {
            Some(AtRound::HandGrenade) => (SoldierClipId::GrenadeThrow, left / THROW_RELEASE_U),
            Some(AtRound::RifleGrenade) => (SoldierClipId::RifleGrenadeFire, left / RIFLE_GRENADE_SHOT_U),
            _ => (SoldierClipId::PanzerfaustFire, left / PANZERFAUST_SHOT_U),
        },
        K::RifleGrenade => (SoldierClipId::RifleGrenadeFire, left / RIFLE_GRENADE_SHOT_U),
        K::Grenade => {
            let clip = payload.and_then(throw_clip_for).unwrap_or(SoldierClipId::GrenadeThrow);
            (clip, left / THROW_RELEASE_U)
        }
    }
}

/// The soldier who throws a squad's grenade or fires its snare: its lowest living one.
pub fn windup_thrower_slot(sq: &poz2_sim::Squad) -> Option<usize> {
    (0..sq.models as usize).find(|&s| !soldier_slot_is_dead(sq, s))
}

/// The squad's magazine just emptied into a reload: the sim refills `mag_remaining` on the
/// last round and puts the reload on `shot_cooldown` (or leaves an empty magazine at 0).
/// Single-round weapons (`mag_size <= 1`) cycle their bolt inside the fire clip and never
/// play the magazine reload.
pub fn weapon_reload_started(last_mag: u32, mag_remaining: u32, mag_size: u32) -> bool {
    if mag_size <= 1 || last_mag == u32::MAX {
        return false;
    }
    (last_mag <= 1 && mag_remaining > last_mag) || (mag_remaining == 0 && last_mag > 0)
}

/// Engineer work at the site.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SoldierWork {
    /// Buildings, sandbags, wire, tank traps and every other construction.
    Build,
    /// Welding a vehicle back together.
    Repair,
}

/// Which team weapon a crewman serves.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CrewWeapon {
    /// A low machine gun whose gunner lies behind it (Maxim, DShK, M2HB).
    MachineGun,
    /// A tall tripod machine gun whose gunner kneels at the grips (MG42 and MG34 on the
    /// Lafette, Vickers): [`crate::units::is_tripod_hmg`].
    TripodMachineGun,
    AtGun,
    Mortar,
}

/// A crewman's place at the gun: slot 0 lays and fires it, slot 1 loads it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CrewSeat {
    Gunner,
    Loader,
}

/// BUG-296: where the kneeling gunner's pelvis sits from a tall tripod MG's origin (m,
/// `(left, forward)` of the gun): read off `aim_mg42_tri/m_centre`, whose rig shares its
/// root with `mg42_heavy_tripod.rgm`, `mg34_heavy_tripod.rgm` and `vickers_hmg.rgm`. Set
/// there, his hands close on the receiver.
pub const TRIPOD_HMG_GUNNER_STATION: Vec2 = Vec2::new(0.06, -0.12);
/// The same for a low MG whose gunner lies behind it (`idle_prone` of `hmg_platforms.rga`
/// and of the M2HB's own `.rga`): hips 0.68 m behind the gun's origin, hands on the grips.
pub const LOW_HMG_GUNNER_STATION: Vec2 = Vec2::new(0.02, -0.68);
/// Where an MG's loader kneels, on the belt side (left) of the gun, facing with it.
pub const HMG_LOADER_STATION: Vec2 = Vec2::new(0.85, -0.10);

/// The gunner's `(left, forward)` station from the origin of `sq`'s set-up machine gun;
/// `None` for every other squad.
pub fn hmg_gunner_station(sq: &poz2_sim::Squad) -> Option<Vec2> {
    crate::units::is_hmg(sq).then(|| {
        if crate::units::is_tripod_hmg(sq) { TRIPOD_HMG_GUNNER_STATION } else { LOW_HMG_GUNNER_STATION }
    })
}

/// Setup progress at which a machine gun's crew has it down on its mount: the gunner takes
/// his seat behind it for the rest of the setup.
pub const HMG_PLANTED_PROGRESS: f32 = 0.5;

/// BUG-296: whether a machine gun is at its mount, its crew at their places round it: set up,
/// far enough into its setup, or being taken down, which begins on the mount. False while it is
/// walked or still being unfolded.
pub fn hmg_planted(sq: &poz2_sim::Squad) -> bool {
    use crate::team_weapon_phase::TeamWeaponPhase as P;
    sq.role == poz2_sim::SquadRole::MachineGun
        && match crate::team_weapon_phase::team_weapon_phase(sq) {
            P::SetUp | P::TearingDown => true,
            P::SettingUp => sq.setup_progress >= HMG_PLANTED_PROGRESS,
            P::Mobile => false,
        }
}

/// Whether crewman `slot` of team weapon `sq` is a spare hand turned on an enemy with his
/// own rifle or pistol (Milestone 35: [`poz2_sim::Squad::crew_aim_yaw`]): he leaves the gun
/// drill to its servers and aims and fires like a rifleman.
pub fn crew_sidearm_engaged(sq: &poz2_sim::Squad, slot: usize) -> bool {
    sq.role.is_team_weapon()
        && sq.crew_aim_yaw.is_some()
        && slot as u32 >= poz2_sim::combat::team_weapon_crews::team_weapon_gun_servers(sq.role)
}

/// The team weapon and seat of `slot` in `sq`, while the gun is set up or being taken down.
///
/// A machine gun's crew take their seats only once the gun is down on its mount: a gunner
/// carrying or setting up the gun stays on his feet, never prone beside a gun in his arms.
pub fn crew_seat(sq: &poz2_sim::Squad, slot: usize) -> Option<(CrewWeapon, CrewSeat)> {
    if !team_weapon_crew_settled(sq) || crew_sidearm_engaged(sq, slot) {
        return None;
    }
    let weapon = if sq.weapon.is_mortar || sq.role == poz2_sim::SquadRole::Mortar {
        CrewWeapon::Mortar
    } else if sq.role == poz2_sim::SquadRole::MachineGun {
        if !hmg_planted(sq) {
            return None;
        }
        if crate::units::is_tripod_hmg(sq) {
            CrewWeapon::TripodMachineGun
        } else {
            CrewWeapon::MachineGun
        }
    } else {
        CrewWeapon::AtGun
    };
    let seat = match slot {
        0 => CrewSeat::Gunner,
        1 => CrewSeat::Loader,
        _ => return None,
    };
    Some((weapon, seat))
}

/// Retail crew clip for a seat at a set-up gun, firing or not.
pub fn crew_clip(weapon: CrewWeapon, seat: CrewSeat, firing: bool) -> SoldierClipId {
    use SoldierClipId as C;
    match (weapon, seat, firing) {
        (CrewWeapon::MachineGun, CrewSeat::Gunner, false) => C::MgCrewOperate,
        (CrewWeapon::MachineGun, CrewSeat::Gunner, true) => C::MgCrewFire,
        (CrewWeapon::TripodMachineGun, CrewSeat::Gunner, false) => C::MgTripodOperate,
        (CrewWeapon::TripodMachineGun, CrewSeat::Gunner, true) => C::MgTripodFire,
        // BUG-296: retail has no MG loader clip; the second man kneels by the gun with his
        // own weapon, facing as the gun does. The AT loader's art played here before is
        // authored at a breech to his side: it turned him 65 degrees off the gun, and up to
        // 155 degrees (his back to the enemy) while firing.
        (CrewWeapon::MachineGun | CrewWeapon::TripodMachineGun, CrewSeat::Loader, _) => C::CrouchIdle,
        (CrewWeapon::AtGun, CrewSeat::Loader, false) => C::CrewLoaderOperate,
        (CrewWeapon::AtGun, CrewSeat::Loader, true) => C::CrewLoaderFire,
        (CrewWeapon::AtGun, CrewSeat::Gunner, false) => C::CrewOperate,
        (CrewWeapon::AtGun, CrewSeat::Gunner, true) => C::CrewFire,
        (CrewWeapon::Mortar, CrewSeat::Gunner, false) => C::MortarCrewOperate,
        (CrewWeapon::Mortar, CrewSeat::Gunner, true) => C::MortarCrewFire,
        (CrewWeapon::Mortar, CrewSeat::Loader, false) => C::MortarLoaderOperate,
        (CrewWeapon::Mortar, CrewSeat::Loader, true) => C::MortarLoaderFire,
    }
}

/// What the man in a seat plays while his gun is taken down. The gunner of a low machine gun
/// has no teardown of his own in retail: he works on it with both hands, stooped.
pub fn pack_clip(weapon: CrewWeapon, seat: CrewSeat) -> SoldierClipId {
    use SoldierClipId as C;
    match (weapon, seat) {
        (CrewWeapon::TripodMachineGun, CrewSeat::Gunner) => C::MgTripodTearDown,
        (CrewWeapon::MachineGun, CrewSeat::Gunner) => C::BuildKneel,
        (CrewWeapon::MachineGun | CrewWeapon::TripodMachineGun, CrewSeat::Loader) => C::MortarTearDown,
        (CrewWeapon::Mortar, CrewSeat::Gunner) => C::MortarTearDown,
        (CrewWeapon::Mortar, CrewSeat::Loader) => C::MortarLoaderTearDown,
        (CrewWeapon::AtGun, _) => crew_clip(weapon, seat, false),
    }
}

/// How far into a [`pack_clip`] a man is when his crew is `u` of the way through. Retail's go on
/// to him on his feet with the gun in his arms, turning it round on the way; he is bent over it
/// here until it is down.
fn pack_clip_u(clip: SoldierClipId, u: f32) -> Option<f32> {
    match clip {
        SoldierClipId::MgTripodTearDown => Some(0.10 * (u / 0.4).min(1.0) + 0.05 * ((u - 0.4) / 0.6).max(0.0)),
        SoldierClipId::MortarTearDown | SoldierClipId::MortarLoaderTearDown => Some(0.68 * u),
        _ => None,
    }
}

/// What a living soldier is doing beyond his stance this frame.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct SoldierActions {
    /// An ordered vault (`SimCommand::VaultCover`) is under way.
    pub vaulting: bool,
    /// A throw is playing: the clip of that throw.
    pub throwing: Option<SoldierClipId>,
    /// At the construction site or at the damaged vehicle.
    pub work: Option<SoldierWork>,
    pub reloading: bool,
    /// The squad's primary weapon throws flame (`poz2_sim::squad_fires_flame`).
    pub flamer: bool,
    /// A shot left the soldier's weapon a moment ago.
    pub firing: bool,
    /// Seat at a set-up MG, AT gun or mortar.
    pub crew: Option<(CrewWeapon, CrewSeat)>,
    /// The crew's gun just fired.
    pub crew_firing: bool,
    /// The crew is this far through taking its gun down (0 to 1).
    pub packing: Option<f32>,
    /// He pushes a gun on its wheels: the clip of it.
    pub hauling: Option<SoldierClipId>,
    /// M85: under his canopy, or landing: the clip of it.
    pub jumping: Option<SoldierClipId>,
}

/// Clip for a soldier, by milestone 32's priority:
/// `Dying > Jump > Vault > GrenadeThrow > Pinned/Crawl > Build/Repair > Crew > Reload > Fire > Aim/Move/Idle`.
/// Fire for riflemen stays the upper-body overlay laid over the chosen clip; flamers fire
/// with their own full-body clip.
#[allow(clippy::too_many_arguments)]
pub fn select_action_clip(
    life: SoldierLife,
    state: SuppressionState,
    crawling: bool,
    moving: bool,
    sprinting: bool,
    in_cover: bool,
    aiming: bool,
    death_variant: usize,
    act: &SoldierActions,
) -> SoldierClipId {
    if life == SoldierLife::Dying {
        return select_soldier_clip(
            life,
            state,
            crawling,
            moving,
            sprinting,
            in_cover,
            aiming,
            death_variant,
        );
    }
    if let Some(jump) = act.jumping {
        return jump;
    }
    if act.vaulting {
        return SoldierClipId::Vault;
    }
    if let Some(throw) = act.throwing {
        return if soldier_is_prone(state) {
            SoldierClipId::GrenadeThrowProne
        } else {
            throw
        };
    }
    // Yellow suppression lays riflemen down, but a crew at a set-up gun keeps serving it
    // (retail suppressed MG and AT crews stay on the weapon until pinned).
    let crew_holds = act.crew.is_some() && state == SuppressionState::Suppressed;
    // M85: a suppressed rifleman works his bolt where he lies; a pinned one keeps his head down.
    if state == SuppressionState::Suppressed && act.reloading && act.crew.is_none() && !moving && !crawling {
        return SoldierClipId::ReloadProne;
    }
    if (soldier_is_prone(state) && !crew_holds) || (crawling && moving) {
        return soldier_stance_clip(state, crawling, moving, sprinting, in_cover, aiming);
    }
    if let Some(haul) = act.hauling {
        return haul;
    }
    if !moving {
        match act.work {
            Some(SoldierWork::Build) => return SoldierClipId::BuildKneel,
            Some(SoldierWork::Repair) => return SoldierClipId::RepairWeld,
            None => {}
        }
        if let Some((weapon, seat)) = act.crew {
            if act.packing.is_some() {
                return pack_clip(weapon, seat);
            }
            return crew_clip(weapon, seat, act.crew_firing);
        }
        if act.reloading {
            let low = state != SuppressionState::None || in_cover;
            return if low {
                SoldierClipId::ReloadKneel
            } else {
                SoldierClipId::Reload
            };
        }
        if act.flamer && act.firing {
            return SoldierClipId::FlameFire;
        }
        if act.flamer && aiming {
            return SoldierClipId::FlameIdle;
        }
    }
    soldier_stance_clip(state, crawling, moving, sprinting, in_cover, aiming)
}

/// A skeleton driven by its own system (building attendants, fleeing crewmen), not by a
/// squad slot. [`animate_soldier_skeletons`] skips it: with no squad behind it, that system
/// would read it as a casualty and snap it into a death fall every frame.
#[derive(Component)]
pub struct ScriptedSkeleton;

/// Pose a skeleton on a looping clip at normalized time `u`, easing each joint toward it by
/// `blend` (`1.0` snaps).
pub fn pose_skeleton_cycle(
    joints: &mut Query<&mut Transform, With<SkeletonJoint>>,
    joint_entities: &[Entity],
    skel: &crate::units::UnitSkeleton,
    clip: &RgaClip,
    u: f32,
    blend: f32,
) {
    for (bi, bone) in skel.bones.iter().enumerate() {
        let Some(&j_ent) = joint_entities.get(bi) else {
            continue;
        };
        let Ok(mut j_tf) = joints.get_mut(j_ent) else {
            continue;
        };
        let mut rot = Quat::from_xyzw(
            bone.local_rot[0],
            bone.local_rot[1],
            bone.local_rot[2],
            bone.local_rot[3],
        );
        let mut pos = Vec3::from_array(bone.local_pos);
        if let Some(chan) = clip.channels.get(&skel.bone_keys[bi]) {
            let (q, t_opt) = chan.sample(u);
            rot = Quat::from_xyzw(q[0], q[1], q[2], q[3]);
            if let Some(t) = t_opt {
                pos = Vec3::from_array(t);
            }
        }
        j_tf.rotation = j_tf.rotation.slerp(rot.normalize(), blend);
        j_tf.translation = j_tf.translation.lerp(pos, blend);
    }
}

/// A model stood on its joints: they and its parts are children of one entity.
pub(crate) struct Rigged {
    pub joints: Vec<Entity>,
    pub parts: Vec<Entity>,
}

/// Stands the joints of `art_kind`'s real CoH2 `FOLDSKEL` hierarchy under `node`, in `pose` or
/// else at rest, and hangs its GPU-skinned parts on them. `None`, and nothing spawned, for a
/// model without a skin.
pub(crate) fn stand_on_joints(
    commands: &mut Commands,
    node: Entity,
    art_kind: UnitArtKind,
    unit_lib: &UnitRenderLibrary,
    pose: Option<&[Transform]>,
) -> Option<Rigged> {
    let parts = unit_lib.parts.get(&art_kind)?;
    let skel = unit_lib.skeletons.get(&art_kind)?;
    let skins = unit_lib.skin_palettes.get(&art_kind)?;
    if skel.bones.is_empty() || skins.len() != parts.len() || skins.iter().all(|s| s.is_none()) {
        return None;
    }
    let pose = pose.filter(|p| p.len() == skel.bones.len());
    let mut out = Rigged { joints: Vec::with_capacity(skel.bones.len()), parts: Vec::with_capacity(parts.len()) };
    for (i, bone) in skel.bones.iter().enumerate() {
        let rest = || {
            Transform::from_translation(Vec3::from_array(bone.local_pos))
                .with_rotation(Quat::from_array(bone.local_rot).normalize())
        };
        let joint = commands.spawn((pose.map_or_else(rest, |p| p[i]), Visibility::Inherited, SkeletonJoint)).id();
        out.joints.push(joint);
    }
    for (bone, &joint) in skel.bones.iter().zip(&out.joints) {
        let parent = usize::try_from(bone.parent).ok().and_then(|p| out.joints.get(p).copied());
        commands.entity(parent.unwrap_or(node)).add_child(joint);
    }
    for ((mesh, material), skin) in parts.iter().zip(skins) {
        let mut part = commands.spawn((Mesh3d(mesh.clone()), MeshMaterial3d(material.clone())));
        if let Some(skin) = skin {
            let joint = |bone: &Option<usize>| bone.map_or(node, |i| out.joints[i]);
            part.insert(SkinnedMesh {
                inverse_bindposes: skin.inverse_bindposes.clone(),
                joints: skin.palette_to_skel.iter().map(joint).collect(),
            });
        }
        let part = part.id();
        commands.entity(node).add_child(part);
        out.parts.push(part);
    }
    Some(out)
}

/// Spawn a soldier's joints and GPU-skinned parts under `member_node`. Returns `true` if GPU
/// skinning was attached, `false` if the caller should fall back to static submeshes.
pub fn spawn_skinned_soldier_parts(
    commands: &mut Commands,
    member_node: Entity,
    squad_id: SquadId,
    slot_index: usize,
    art_kind: UnitArtKind,
    unit_lib: &UnitRenderLibrary,
) -> bool {
    let Some(Rigged { joints: joint_entities, .. }) =
        stand_on_joints(commands, member_node, art_kind, unit_lib, None)
    else {
        return false;
    };

    // Attach the faction's real CoH2 handheld rifle (Mosin-Nagant / Kar98k / M1 Garand / Lee-Enfield)
    // directly to the soldier's animated `rifle_bone` joint! `sync_held_slot_weapons`
    // swaps it for the slot weapon the sim hands this soldier (Milestone 37).
    let held_kind = art_kind.rifle_for_infantry();
    let held_meshes = held_kind.map_or_else(Vec::new, |kind| {
        attach_held_weapon(commands, member_node, (art_kind, &joint_entities), kind, unit_lib)
    });
    commands.entity(member_node).insert(HeldWeapon {
        kind: held_kind,
        meshes: held_meshes,
    });

    // Attach animation driver state with per-soldier phase stagger
    let phase = (slot_index as f32) * 0.41 + ((squad_id % 17) as f32) * 0.23;
    commands.entity(member_node).insert(SoldierSkeletonRoot {
        squad_id,
        slot_index,
        art_kind,
        joint_entities,
        phase,
        fire_timer: 0.0,
        aim_timer: 0.0,
        last_shot_tick: 0,
        dying: false,
        grenade_timer: 0.0,
        grenade_total: 0.0,
        grenade_clip: SoldierClipId::GrenadeThrow,
        last_grenade_id: 0,
        windup_seen: false,
        reload_timer: 0.0,
        reload_total: 0.0,
        last_mag: u32::MAX,
        crew_fire_timer: 0.0,
        crew_fire_total: 0.0,
        since_throw: 1.0e4,
        stance: Default::default(),
        ease: Default::default(),
    });
    true
}

/// One-shot motion-captured death fall played on a battlefield casualty until it settles on the ground.
#[derive(Component)]
pub struct DyingCorpseSkeleton {
    pub art_kind: UnitArtKind,
    pub clip_id: SoldierClipId,
    pub joint_entities: Vec<Entity>,
    pub elapsed: f32,
    pub finished: bool,
    /// M85: his limbs on the way from what he was doing into the fall.
    pub ease: crate::soldier_pose::BodyEase,
    /// M85: how his body stood when he was hit, and how it comes to lie.
    pub from: Transform,
    pub lies: Quat,
    /// M85: he was shot on the lines of his canopy: his way down, and how long (s) it was then.
    pub hangs: Option<(crate::air_drops::Jump, f32)>,
}

/// M85: time (s) a man's body takes from the way he stood to the way he lies.
pub(crate) const FALL_LIE_DOWN_SECS: f32 = 1.1;

/// Spawn a GPU-skinned dying soldier under `body_node` that plays `clip_id`, one of CoH2's real
/// motion-captured death falls, and freezes on the ground. M85: his joints start from the
/// `pose` he was last drawn in and the way they were going (empty: from the rest pose), and
/// his body from `from`, how he stood, on its way to `lies`, by way of the rest of his `jump`.
#[allow(clippy::too_many_arguments)]
pub fn spawn_dying_soldier_corpse(
    commands: &mut Commands,
    body_node: Entity,
    art_kind: UnitArtKind,
    clip_id: SoldierClipId,
    (pose, ease): (&[Transform], crate::soldier_pose::BodyEase),
    from: Transform,
    lies: Quat,
    jump: Option<crate::air_drops::Jump>,
    unit_lib: &UnitRenderLibrary,
) -> bool {
    let bones = unit_lib.skeletons.get(&art_kind).map_or(0, |skel| skel.bones.len());
    let pose = Some(pose).filter(|p| p.len() == bones);
    let Some(Rigged { joints: joint_entities, .. }) =
        stand_on_joints(commands, body_node, art_kind, unit_lib, pose)
    else {
        return false;
    };

    commands.entity(body_node).insert(DyingCorpseSkeleton {
        art_kind,
        clip_id,
        joint_entities,
        elapsed: 0.0,
        finished: false,
        ease: if pose.is_some() { ease } else { Default::default() },
        from,
        lies,
        hangs: jump.map(|j| (j, j.left)),
    });
    true
}

/// How a falling body stands `elapsed` seconds into its fall, on the way from `from` to lying
/// at its root turned to `lies`.
pub(crate) fn lie_down(from: Transform, lies: Quat, elapsed: f32) -> Transform {
    let t = (elapsed / FALL_LIE_DOWN_SECS).clamp(0.0, 1.0);
    let t = t * t * (3.0 - 2.0 * t);
    Transform {
        translation: from.translation * (1.0 - t),
        rotation: from.rotation.slerp(lies, t),
        scale: from.scale,
    }
}

/// Light or heavy cover: the squad crouches behind it. Open ground and negative (road) cover
/// give no protection, so the squad stands.
pub fn cover_protects(cover: CoverLevel) -> bool {
    cover == CoverLevel::Light || cover == CoverLevel::Heavy
}

/// Suppressed (yellow) and pinned (red) soldiers hit the dirt and lie prone (retail
/// `ready/prone`): JD's Milestone 35 playtest, "squads receiving yellow suppression should
/// lay down and crawl". The sim slows them and the enemy's weapons hit them less
/// (`poz2_sim::combat::pinned_infantry::target_suppression_mods`).
pub fn soldier_is_prone(state: SuppressionState) -> bool {
    matches!(state, SuppressionState::Suppressed | SuppressionState::Pinned)
}

/// Milestone 47d: the suppression state a squad's soldiers are drawn with. Guards in
/// "Firing Positions" (`guard_hit_the_dirt_mp`) lie flat and aim and fire from the ground,
/// as a yellow-suppressed squad does (`ProneAim`, `ProneIdle`, `ProneFireOverlay`, the
/// prone body height); a pinned squad stays pinned. The HUD keeps the real state.
pub fn body_stance_state(sq: &poz2_sim::Squad) -> SuppressionState {
    let state = sq.suppression_state();
    if state == SuppressionState::None && sq.is_prone_firing_positions() {
        SuppressionState::Suppressed
    } else {
        state
    }
}

/// Slowest sim speed (m/s) that still counts as a crawl.
pub const CRAWL_MIN_SPEED: f32 = 0.05;

/// BUG-088: a suppressed or pinned squad crawls only while it really moves. One that has
/// stopped to shoot with a move order still pending, or is pinned to the spot, lies still
/// and aims (`Squad::is_crawling` also counts a pending move order as a crawl).
pub fn crawling_in_motion(sq: &poz2_sim::Squad) -> bool {
    sq.is_crawling() && sq.cur_speed > CRAWL_MIN_SPEED
}

/// Locomotion clip once vaulting and construction have been ruled out.
/// Suppressed and pinned soldiers crawl and aim prone; a pinned soldier who is not
/// shooting cowers, a suppressed one holds the prone rest pose. Everyone else stands, jogs
/// or sprints (crouching in cover).
pub fn soldier_stance_clip(
    state: SuppressionState,
    crawling: bool,
    moving: bool,
    sprinting: bool,
    in_cover: bool,
    aiming: bool,
) -> SoldierClipId {
    if soldier_is_prone(state) {
        return if moving || crawling {
            SoldierClipId::ProneCrawl
        } else if aiming {
            SoldierClipId::ProneAim
        } else if state == SuppressionState::Pinned {
            SoldierClipId::PronePinned
        } else {
            SoldierClipId::ProneIdle
        };
    }
    let low = state != SuppressionState::None || crawling || in_cover;
    if moving {
        if state != SuppressionState::None || crawling {
            SoldierClipId::CrouchRun
        } else if sprinting {
            SoldierClipId::Run
        } else {
            SoldierClipId::CombatJog
        }
    } else if aiming {
        if low {
            SoldierClipId::CrouchAim
        } else {
            SoldierClipId::StandAim
        }
    } else if low {
        SoldierClipId::CrouchIdle
    } else {
        SoldierClipId::StandIdle
    }
}

/// `vault/vault_01` plays only during an explicit player-ordered vault: the sim sets
/// `vault_timer` solely from `SimCommand::VaultCover` (milestone 21) and clears it on every
/// other order, so a normal move never vaults.
pub fn soldier_plays_vault_clip(vault_timer: f32) -> bool {
    vault_timer.is_finite() && vault_timer > 0.0
}

/// Normalized time in the vault clip: 0 when the order lands, 1 as the soldier lands.
pub fn vault_clip_u(vault_timer: f32) -> f32 {
    (1.0 - vault_timer / VAULT_COVER_SECS).clamp(0.0, 1.0)
}

/// M87: the ordered-vault timer at this frame's moment, `alpha` of the way from the last tick
/// to this one: the simulation takes a whole tick off it at a time.
pub fn frame_vault_timer(vault_timer: f32, alpha: f32) -> f32 {
    if !soldier_plays_vault_clip(vault_timer) {
        return 0.0;
    }
    (vault_timer + (1.0 - alpha.clamp(0.0, 1.0)) * poz2_sim::SIM_DT).min(VAULT_COVER_SECS)
}

/// BUG-105: where soldier `slot` of a squad is in his own hop, or `None` when he is not
/// going over a wall this frame. `model_progress` is the sim's
/// `SimWorld::model_vault_progress` (retail `squad_vault_ext` sends the squad over in pairs
/// at 0, 0.5 and 0.75 s): a soldier still waiting his turn (0) or already over (1) keeps
/// his normal stance, the one in the air plays the vault at his own progress. With no sim
/// vault the ordered-vault timer drives the whole squad as before.
pub fn soldier_vault_u(model_progress: Option<f32>, vault_timer: f32) -> Option<f32> {
    match model_progress {
        Some(p) if p.is_finite() => (p > 0.0 && p < 1.0).then_some(p),
        _ => soldier_plays_vault_clip(vault_timer).then(|| vault_clip_u(vault_timer)),
    }
}

/// BUG-099: stance of a garrisoned soldier drawn at his window, `(suppression, crawling)`:
/// always upright and still, so the retail aim and fire clips frame his upper body in the
/// window however hard the house is suppressed (a prone or crawling body would vanish
/// below the sill).
pub fn garrison_window_stance() -> (SuppressionState, bool) {
    (SuppressionState::None, false)
}

/// Clip a garrisoned window soldier plays: the retail rifle aim while the squad is in a
/// fight, the standing idle otherwise (the fire recoil is laid over the aim per shot).
/// (`animate_soldier_skeletons` reaches the same clip through
/// [`garrison_window_stance`]; this names it for the tests.)
#[cfg(test)]
pub fn garrison_window_clip(aiming: bool) -> SoldierClipId {
    let (state, crawling) = garrison_window_stance();
    soldier_stance_clip(state, crawling, false, false, false, aiming)
}

/// Peak height (m) the procedural hurdle lifts the pelvis over a wall.
pub const VAULT_HURDLE_LIFT_M: f32 = 0.42;
/// Peak forward lean (rad) of the procedural hurdle.
pub const VAULT_HURDLE_LEAN_RAD: f32 = 0.38;

/// The hurdle laid on a soldier whose bank has no retail vault clip (it plays the crouch
/// run instead): `(lift, lean)` at vault time `u`, a smooth arc that is 0 at take-off and
/// landing and peaks halfway, so he springs up, leans over the wall and lands.
pub fn vault_hurdle_pose(u: f32) -> (f32, f32) {
    let arc = (std::f32::consts::PI * u.clamp(0.0, 1.0)).sin().max(0.0);
    (VAULT_HURDLE_LIFT_M * arc, VAULT_HURDLE_LEAN_RAD * arc)
}

/// Playback rate while a suppressed squad is crawling: a yellow-suppressed crawl is brisker
/// than a pinned one.
pub fn soldier_crawl_rate(state: SuppressionState) -> f32 {
    if state == SuppressionState::Pinned {
        0.45
    } else {
        0.75
    }
}

/// Alive soldiers take a stance clip. A dying soldier or a corpse plays only the death fall.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SoldierLife {
    Alive,
    Dying,
}

/// Clip chosen for one soldier. Death wins over crawl, suppression, pin, movement and fire.
pub fn select_soldier_clip(
    life: SoldierLife,
    state: SuppressionState,
    crawling: bool,
    moving: bool,
    sprinting: bool,
    in_cover: bool,
    aiming: bool,
    death_variant: usize,
) -> SoldierClipId {
    if life == SoldierLife::Dying {
        // A pinned soldier is already flat on the ground: the prone death keeps him there.
        if soldier_is_prone(state) {
            return SoldierClipId::DeathProne;
        }
        return death_clip_for_variant(death_variant);
    }
    soldier_stance_clip(state, crawling, moving, sprinting, in_cover, aiming)
}

/// Prone collapse. The run-snipe clip is a locomotion cycle and reads as crawling while dying.
fn death_clip_for_variant(variant: usize) -> SoldierClipId {
    match variant % 3 {
        0 => SoldierClipId::DeathForward1,
        1 => SoldierClipId::DeathForward2,
        _ => SoldierClipId::DeathBack1,
    }
}

pub fn is_death_clip(clip: SoldierClipId) -> bool {
    matches!(
        clip,
        SoldierClipId::DeathForward1
            | SoldierClipId::DeathForward2
            | SoldierClipId::DeathBack1
            | SoldierClipId::DeathRight1
            | SoldierClipId::DeathLeft1
            | SoldierClipId::DeathSnipe
            | SoldierClipId::DeathProne
            | SoldierClipId::DeathLanding
    )
}

/// Normalized time in a clip. Death clamps at the end. Locomotion wraps.
pub fn sample_clip_phase(clip: SoldierClipId, elapsed: f32, duration: f32) -> f32 {
    if is_death_clip(clip) {
        death_sample_u(elapsed, duration)
    } else {
        let dur = finite_duration(duration);
        elapsed.max(0.0).rem_euclid(dur) / dur
    }
}

/// Death playback time in `[0, 1]`. `elapsed == duration` stays on the final frame.
/// A modulo clock would return 0 there and replay the crawl.
pub fn death_sample_u(elapsed: f32, duration: f32) -> f32 {
    let dur = finite_duration(duration);
    (elapsed.max(0.0) / dur).clamp(0.0, 1.0)
}

fn finite_duration(duration: f32) -> f32 {
    if duration.is_finite() && duration > 1.0e-4 {
        duration
    } else {
        1.0e-4
    }
}

/// Horizontal scoot added on top of a clip. Dying soldiers do not crawl.
pub fn crawl_body_offset(
    life: SoldierLife,
    state: SuppressionState,
    crawling: bool,
    moving: bool,
    phase: f32,
) -> f32 {
    if life == SoldierLife::Dying || !crawling || !moving || state == SuppressionState::None {
        return 0.0;
    }
    let amp = if state == SuppressionState::Pinned {
        0.045
    } else {
        0.03
    };
    phase.sin() * amp
}

/// Pose a soldier would show. Death is a clamped one-shot with no crawl scoot.
pub struct SampledPose {
    pub clip: SoldierClipId,
    pub u: f32,
    pub crawl_offset: f32,
}

pub fn sample_pose(
    life: SoldierLife,
    state: SuppressionState,
    crawling: bool,
    moving: bool,
    sprinting: bool,
    in_cover: bool,
    aiming: bool,
    death_variant: usize,
    elapsed: f32,
    clip_duration: f32,
) -> SampledPose {
    let clip = select_soldier_clip(
        life,
        state,
        crawling,
        moving,
        sprinting,
        in_cover,
        aiming,
        death_variant,
    );
    SampledPose {
        clip,
        u: sample_clip_phase(clip, elapsed, clip_duration),
        crawl_offset: crawl_body_offset(life, state, crawling, moving, elapsed),
    }
}

/// Sample a death channel. A loop key that copies frame 0 is held on the frame before it,
/// so the corpse stays in the prone pose instead of standing back up.
fn sample_death_channel(chan: &RgaChannel, u: f32) -> ([f32; 4], Option<[f32; 3]>) {
    chan.sample(held_death_u(chan, u.clamp(0.0, 1.0)))
}

fn held_death_u(chan: &RgaChannel, u: f32) -> f32 {
    let n = chan.times.len().min(chan.rotations.len());
    if n < 2 {
        return u;
    }
    let last = n - 1;
    let prev_t = chan.times[last - 1];
    if chan.times[last] >= 0.98 && prev_t < chan.times[last] && channel_keys_match(chan, 0, last) {
        return u.min(prev_t.max(0.0));
    }
    u
}

fn channel_keys_match(chan: &RgaChannel, a: usize, b: usize) -> bool {
    let qa = chan.rotations[a];
    let qb = chan.rotations[b];
    let dot = (qa[0] * qb[0] + qa[1] * qb[1] + qa[2] * qb[2] + qa[3] * qb[3]).abs();
    if dot < 0.9995 {
        return false;
    }
    match &chan.translations {
        Some(ts) if ts.len() > a && ts.len() > b => {
            let d = (ts[a][0] - ts[b][0]).powi(2)
                + (ts[a][1] - ts[b][1]).powi(2)
                + (ts[a][2] - ts[b][2]).powi(2);
            d < 1.0e-4
        }
        _ => true,
    }
}

fn is_locomotion_root(parent: i32, key: &str) -> bool {
    parent < 0
        || key == "metarig"
        || key == "metarig_pelvis"
        || key == "pelvis"
        || key.ends_with("_pelvis")
}

/// True when this skeleton slot no longer has a living model.
fn soldier_slot_is_dead(sq: &poz2_sim::Squad, slot: usize) -> bool {
    (slot as u32) >= sq.models || sq.model_hps.get(slot).is_some_and(|hp| *hp <= 0.0)
}

/// Put a skeleton onto a death clip: no crawl scoot, no blend back into the crouch cycle.
/// M85: with `ease` its limbs pass into it from what they were doing, in a frame so long.
fn apply_death_pose(
    joints: &mut Query<&mut Transform, With<SkeletonJoint>>,
    joint_entities: &[Entity],
    skel: &crate::units::UnitSkeleton,
    clip: &RgaClip,
    pose: &SampledPose,
    mut ease: Option<(&mut crate::soldier_pose::BodyEase, f32)>,
) {
    // Only a death fall may drive the clamped prone pose. A living stance sampled here
    // would freeze the soldier mid-stride on its last frame.
    if !is_death_clip(pose.clip) && pose.clip != SoldierClipId::ParaHangDead {
        return;
    }
    // M85: his canopy goes by the same clip as he: he swings and drops with it.
    let jumps = pose.clip.is_jump();
    for (bi, bone) in skel.bones.iter().enumerate() {
        let Some(&j_ent) = joint_entities.get(bi) else {
            continue;
        };
        let Ok(mut j_tf) = joints.get_mut(j_ent) else {
            continue;
        };
        let bkey = &skel.bone_keys[bi];
        let at = |u: f32| {
            let (q, t_opt) = if let Some(chan) = clip.channels.get(bkey) {
                if jumps { chan.sample(u) } else { sample_death_channel(chan, u) }
            } else {
                (bone.local_rot, None)
            };
            let rest = Vec3::from_array(bone.local_pos);
            let mut pos = t_opt.map(Vec3::from_array).unwrap_or(rest);
            if !jumps && is_locomotion_root(bone.parent, bkey) {
                // The fall's rotations lay the body down. Horizontal root motion is the crawl.
                pos.x = rest.x;
                pos.z = rest.z + pose.crawl_offset;
            }
            (Quat::from_xyzw(q[0], q[1], q[2], q[3]).normalize(), pos)
        };
        let mut to = at(pose.u);
        if let Some((ease, secs)) = ease.as_mut() {
            let earlier = || at((pose.u - *secs / clip.duration.max(0.05)).max(0.0));
            to = ease.joint(bi, (j_tf.rotation, j_tf.translation), to, earlier, *secs);
        }
        (j_tf.rotation, j_tf.translation) = to;
    }
}

/// Whether a team weapon's crew is standing at a set-up gun (`MachineGun`, `AtGun`,
/// `Mortar` with no move order and next to no speed): its crew must not play a run
/// cycle, however the sim nudges the squad while the gun traverses. Nor may a crew that is
/// ordered away but has its gun to take down first.
pub fn team_weapon_crew_settled(sq: &poz2_sim::Squad) -> bool {
    use crate::team_weapon_phase::{TeamWeaponPhase, team_weapon_phase};
    let stays = sq.target_pos.is_none()
        && sq.waypoints.is_empty()
        && !sq.retreating
        && (sq.cur_speed < 0.15 || sq.is_deployed());
    (sq.role.is_team_weapon() || sq.weapon.is_mortar)
        && (stays || team_weapon_phase(sq) == TeamWeaponPhase::TearingDown)
}

/// Seconds after its last exchange of fire a squad keeps its weapons up (BUG-077).
pub(crate) const ENGAGED_AIM_SECS: f32 = 3.5;

/// Whether `sq` is in a fight at `tick`: it has an attack target, or it shot or was shot
/// at within [`ENGAGED_AIM_SECS`]. Its soldiers hold their aim between shots.
pub(crate) fn combat_engaged(sq: &poz2_sim::Squad, tick: u64) -> bool {
    let window = (ENGAGED_AIM_SECS * poz2_sim::SIM_TICK_HZ as f32) as u64;
    // M58 R6: a hold-fire gun's focus target is not a fight (it never shoots it).
    (sq.focus_target.is_some() && !crate::primary_holds_fire(sq))
        || sq
            .last_combat_tick
            .is_some_and(|t| tick.saturating_sub(t) <= window)
}

/// Model indices of `sq` that fire as one gun, so the sim names no soldier for their
/// shots: a weapon only one soldier carries, team weapons, snipers. Every soldier when
/// the squad has no per-soldier weapon at all.
pub(crate) fn squad_wide_shooter_slots(sq: &poz2_sim::Squad) -> Vec<usize> {
    let models = sq.models as usize;
    let mut out = Vec::new();
    let mut first = 0usize;
    let mut any_per_soldier = false;
    for (i, sw) in sq.slot_weapons.iter().enumerate() {
        let n = (sw.carriers as usize).min(models.saturating_sub(first));
        if poz2_sim::combat::soldier_fire_cycles::per_soldier_shooters(sq, Some(i)).is_some() {
            any_per_soldier = true;
        } else {
            out.extend(first..first + n);
        }
        first += n;
    }
    if poz2_sim::combat::soldier_fire_cycles::per_soldier_shooters(sq, None).is_some() {
        any_per_soldier = true;
    } else {
        out.extend(first.min(models)..models);
    }
    if any_per_soldier { out } else { (0..models).collect() }
}

/// The small-arms shot soldier `slot` of `sq` fired this tick, if any (BUG-075). A shot
/// the sim names a soldier for (`SimWorld::last_shot_shooters`) is his alone; a
/// squad-wide shot from beside the squad belongs to its [`squad_wide_shooter_slots`].
/// Team-weapon crew sidearm shots are left to the crewman who fired them.
pub(crate) fn soldier_small_arms_shot<'a>(
    world: &'a poz2_sim::SimWorld,
    sq: &poz2_sim::Squad,
    slot: usize,
) -> Option<&'a poz2_sim::ShotEvent> {
    let mut wide: Option<Vec<usize>> = None;
    let mine = |&(i, sh): &(usize, &poz2_sim::ShotEvent)| {
        if sh.is_cannon || world.last_crew_shots.iter().any(|c| c.shot_index == i) {
            return false;
        }
        if let Some(who) = world.last_shot_shooters.iter().find(|s| s.shot_index == i) {
            return who.squad_id == sq.id && who.model_index as usize == slot;
        }
        // The machine gun of the tank beside him is not his.
        let near = sh.shooter_id.is_none_or(|id| id == sq.id)
            && sh.team == sq.team
            && (sh.from.0 - sq.x).powi(2) + (sh.from.1 - sq.z).powi(2) < 25.0;
        near && wide
            .get_or_insert_with(|| squad_wide_shooter_slots(sq))
            .contains(&slot)
    };
    world.last_shots.iter().enumerate().find(mine).map(|(_, sh)| sh)
}

/// Whether soldier `slot` of `sq` fired a small-arms shot this tick.
pub(crate) fn soldier_fired_small_arms(world: &poz2_sim::SimWorld, sq: &poz2_sim::Squad, slot: usize) -> bool {
    soldier_small_arms_shot(world, sq, slot).is_some()
}

/// Seconds a soldier's rifle kicks after his shot.
pub(crate) const FIRE_KICK_SECS: f32 = 0.40;

/// #79: note where the barrel of every soldier with his weapon up ends, as he is drawn this
/// frame, so his muzzle flash starts there ([`crate::soldier_shot_muzzle`]).
pub(crate) fn mark_drawn_muzzles(
    lib: Res<UnitRenderLibrary>,
    drawn: Option<ResMut<crate::DrawnSoldierSpots>>,
    men: Query<(&SoldierSkeletonRoot, &HeldWeapon, &Transform, &Visibility), Without<SkeletonJoint>>,
    joints: Query<&Transform, With<SkeletonJoint>>,
) {
    let Some(mut drawn) = drawn else { return };
    drawn.1.clear();
    for (root, held, stands, vis) in &men {
        if root.aim_timer <= 0.0 || root.dying || *vis == Visibility::Hidden {
            continue;
        }
        let Some(tip) = held.kind.and_then(|k| lib.held_muzzles.get(&k)) else { continue };
        let Some(grip) = lib
            .skeletons
            .get(&root.art_kind)
            .and_then(|skel| joint_in_body(skel, &root.joint_entities, |j| joints.get(j).ok(), "rifle_bone"))
        else {
            continue;
        };
        let (yaw, ..) = stands.rotation.to_euler(EulerRot::YXZ);
        let at = Quat::from_rotation_y(-yaw) * (stands.rotation * grip.transform_point(*tip));
        drawn.1.insert((root.squad_id, root.slot_index), (at, yaw));
    }
}

/// Drive every visible infantry soldier's real CoH2 `.rga` skeletal animation at 60+ FPS!
pub fn animate_soldier_skeletons(
    time: BattleTime,
    sim: Res<SimResource>,
    unit_lib: Res<UnitRenderLibrary>,
    anim_bank: Res<SoldierAnimBank>,
    mut roots: Query<(&mut SoldierSkeletonRoot, &Visibility, Option<&mut MemberGait>), Without<ScriptedSkeleton>>,
    mut dying: Query<(&mut DyingCorpseSkeleton, &mut Transform), Without<SkeletonJoint>>,
    mut joints: Query<&mut Transform, With<SkeletonJoint>>,
    interp: Option<Res<crate::SimPoseInterpolation>>,
) {
    if anim_bank.clips.is_empty() {
        return;
    }
    let dt = time.frame_secs(0.08);
    let interp = interp.as_deref();
    let pace = interp.and_then(|i| i.pace).unwrap_or(1.0);
    let sim_tick = sim.world.tick;

    for (mut root, vis, mut gait) in &mut roots {
        let squad = sim.world.squads.get(&root.squad_id);
        let dying = match squad {
            None => true,
            Some(sq) => soldier_slot_is_dead(sq, root.slot_index),
        };
        if !dying {
            // A reinforced soldier leaves the death fall. Clear the latch even while hidden,
            // or the next wound would skip the fall and hold the previous corpse pose.
            let hidden = *vis == Visibility::Hidden;
            if root.dying || hidden {
                // M85: nobody sees him get there.
                root.ease.forget();
                root.stance = Default::default();
            }
            root.dying = false;
            if hidden {
                continue;
            }
        }
        let Some(skel) = unit_lib.skeletons.get(&root.art_kind) else {
            continue;
        };
        if dying {
            let (state, crawling, moving, sprinting, in_cover, aiming) = if let Some(sq) = squad {
                let suppress = body_stance_state(sq);
                let crawling = crawling_in_motion(sq);
                let moving = crawling || sq.cur_speed > 0.35;
                let aiming =
                    root.fire_timer > 0.0 || root.aim_timer > 0.0 || sq.shot_cooldown > 0.05;
                let in_cover = cover_protects(sq.cover) && !sq.retreating;
                let sprinting =
                    moving && (sq.oorah_ticks > 0 || sq.retreating || sq.cur_speed > 2.8);
                (suppress, crawling, moving, sprinting, in_cover, aiming)
            } else {
                // Wiped by the blast this frame. The entity despawns at the end of the stage.
                (SuppressionState::Pinned, true, true, false, false, true)
            };
            let clip_id = select_soldier_clip(
                SoldierLife::Dying,
                state,
                crawling,
                moving,
                sprinting,
                in_cover,
                aiming,
                root.slot_index,
            );
            let Some((clip_id, clip)) = anim_bank
                .resolve(clip_id)
                .or_else(|| anim_bank.resolve(SoldierClipId::DeathForward1))
            else {
                continue;
            };
            let dur = clip.duration.max(0.05);
            if !root.dying {
                root.dying = true;
                // A squad that is already gone only has this frame left. Hold the prone end
                // so that frame is not the crawl they died in.
                root.phase = if squad.is_none() { dur } else { 0.0 };
            }
            root.phase = (root.phase + dt).min(dur);
            let pose = sample_pose(
                SoldierLife::Dying,
                state,
                crawling,
                moving,
                sprinting,
                in_cover,
                aiming,
                root.slot_index,
                root.phase,
                dur,
            );
            let pose = SampledPose { clip: clip_id, ..pose };
            apply_death_pose(&mut joints, &root.joint_entities, skel, clip, &pose, None);
            continue;
        }
        let Some(sq) = squad else {
            continue;
        };

        // Detect live shots fired by this squad: small arms trigger the rifle recoil kick,
        // a cannon shot (AT gun) the crew's firing reaction.
        let mut cannon_fired = false;
        let sidearm = crew_sidearm_engaged(sq, root.slot_index);
        if root.last_shot_tick != sim_tick {
            let near = |sh: &poz2_sim::ShotEvent| {
                sh.team == sq.team && (sh.from.0 - sq.x).powi(2) + (sh.from.1 - sq.z).powi(2) < 25.0
            };
            // A team-weapon crewman's sidearm shot is his own (Milestone 35): it neither
            // works the gun's drill nor makes the rest of the crew flinch.
            let fired = if sidearm {
                sim.world.last_crew_shots.iter().any(|c| {
                    c.squad_id == sq.id && c.crew_model_index as usize == root.slot_index
                })
            } else {
                soldier_fired_small_arms(&sim.world, sq, root.slot_index)
            };
            cannon_fired = sim.world.last_shots.iter().any(|sh| sh.is_cannon && near(sh));
            if fired || cannon_fired {
                root.last_shot_tick = sim_tick;
            }
            if fired {
                // BUG-075: only the soldier the sim names fires (muzzle kick, recoil).
                root.aim_timer = 2.4;
                root.fire_timer = FIRE_KICK_SECS;
            }
        }
        root.fire_timer = (root.fire_timer - dt).max(0.0);
        root.aim_timer = (root.aim_timer - dt).max(0.0);
        root.tick_actions(dt);

        let clip_secs = |id: SoldierClipId, fallback: f32| {
            anim_bank.resolve(id).map_or(fallback, |(_, c)| c.duration)
        };
        // BUG-099: a garrisoned soldier stands at his window sill, never at a team weapon.
        let garrisoned = sq.garrisoned_in.is_some();
        let crew = if garrisoned { None } else { crew_seat(sq, root.slot_index) };
        let flamer = poz2_sim::squad_fires_flame(sq);

        // Grenades: the squad's lowest living soldier winds up and throws, once per throw.
        // BUG-244 (M66b): he plays the whole sim wind-up (`Squad::active_throw_windup`):
        // a grenade's throw clip timed to let go as it ends, or a Panzerfaust kneeling at
        // aim, so nothing leaves an idle hand.
        let thrower = windup_thrower_slot(sq) == Some(root.slot_index);
        match sq.active_throw_windup() {
            Some(w) if !root.windup_seen => {
                root.windup_seen = true;
                if thrower {
                    let snare = crate::handheld_at::snare_round(&sim.world, sq);
                    let (clip, secs) = windup_clip(&w, sq.pending_throw.map(|pt| pt.payload), snare);
                    let elapsed = w.total_secs.map_or(0.0, |t| (t - w.remaining_secs).max(0.0));
                    root.start_windup(clip, secs, elapsed);
                }
            }
            Some(_) => {}
            None => {
                let ordered_on = sq.target_pos.is_some() || sq.retreating;
                if root.windup_seen || ordered_on {
                    root.end_windup(ordered_on);
                }
                root.windup_seen = false;
            }
        }
        let mut mortar_fired = false;
        for g in &sim.world.grenades {
            if g.source_squad != Some(sq.id) || g.id <= root.last_grenade_id {
                continue;
            }
            root.last_grenade_id = g.id;
            // M58 R8 (BUG-154): a grenade assault is a volley, one grenade per man. The
            // first man winds up as before; every other man throws his own as it appears.
            let volley_man = crate::grenade_volley_rank(&sim.world.grenades, g)
                .filter(|(rank, _)| *rank > 0)
                .is_some_and(|(rank, _)| crate::volley_thrower_slot(sq, rank) == Some(root.slot_index));
            if g.source_mortar {
                mortar_fired = sq.weapon.is_mortar || sq.role == poz2_sim::SquadRole::Mortar;
                cannon_fired |= sq.role == poz2_sim::SquadRole::AtGun;
            } else if volley_man && root.grenade_timer <= 0.0 {
                if let Some(clip) = throw_clip_for(g.payload) {
                    root.start_throw(clip, clip_secs(clip, 1.5));
                }
            } else if thrower
                && root.grenade_timer <= 0.0
                && root.since_throw > MAX_THROW_SECS
                && let Some(clip) = throw_clip_for(g.payload)
            {
                // Launched without a wind-up the skeleton saw: throw as it leaves the hand.
                root.start_throw(clip, clip_secs(clip, 1.5));
            }
        }
        if root.grenade_timer > 0.0 && root.grenade_timer >= root.grenade_total - dt * 1.5 {
            root.since_throw = 0.0;
        }

        // Team-weapon crews react to their own gun: the AT gunner rides the recoil and the
        // loader rams the next round; the mortar crew drops and ducks the next bomb.
        if let Some((weapon, seat)) = crew {
            let shot = match weapon {
                CrewWeapon::AtGun => cannon_fired,
                CrewWeapon::Mortar => mortar_fired,
                CrewWeapon::MachineGun | CrewWeapon::TripodMachineGun => false,
            };
            if shot {
                root.start_crew_fire(clip_secs(crew_clip(weapon, seat, true), 1.5));
            }
        }

        // Reloads: the sim refills the magazine on its last round and puts the reload on
        // the shot cooldown. Crews and flamers have no rifle magazine to swap.
        let mag = sq.mag_remaining;
        if crew.is_none()
            && !flamer
            && !(sq.role.is_team_weapon() || sq.weapon.is_mortar)
            && weapon_reload_started(root.last_mag, mag, sq.weapon.mag_size)
        {
            let secs = if sq.shot_cooldown > 0.3 {
                sq.shot_cooldown
            } else {
                sq.weapon.reload_secs
            };
            root.start_reload(secs);
        }
        root.last_mag = mag;

        let work = if matches!(
            sq.order,
            OrderKind::ConstructBuilding(_)
                | OrderKind::ConstructDefense(_)
                | OrderKind::RepairVehicle(_)
        ) && sq.cur_speed < 0.4
        {
            Some(if matches!(sq.order, OrderKind::RepairVehicle(_)) {
                SoldierWork::Repair
            } else {
                SoldierWork::Build
            })
        } else {
            None
        };
        let (suppress, crawling) = if garrisoned {
            garrison_window_stance()
        } else {
            // M85: he who has got there lies still, whatever the others do.
            (body_stance_state(sq), crawling_in_motion(sq) && gait.as_deref().is_none_or(|g| g.moving))
        };
        let dirt = suppress != SuppressionState::None || crawling;
        let in_cover = !garrisoned && cover_protects(sq.cover) && !sq.retreating;
        let moving = if garrisoned || team_weapon_crew_settled(sq) {
            // A set-up MG, AT gun or mortar: the crew crouch and aim round the gun,
            // never run on the spot while the weapon traverses or settles.
            false
        } else if dirt {
            crawling || on_foot_moving(sq, gait.as_deref())
        } else {
            on_foot_moving(sq, gait.as_deref())
        };
        // M85: each man's legs go by his own speed, latched, not by his squad's.
        let legs = match gait.as_deref_mut().filter(|_| moving && !dirt) {
            Some(g) => {
                g.legs = g.legs.at(g.speed);
                Some(g.legs)
            }
            None => None,
        };
        // #79: he who shoots on the run has his rifle at the shoulder, not across his chest.
        let quick = legs.map_or(sq.cur_speed > SQUAD_SPRINT_MIN_SPEED, |l| l.quick) && root.aim_timer <= 0.0;
        let sprinting = moving && !dirt && (sq.oorah_ticks > 0 || sq.retreating || quick);
        // A spare crewman with an enemy in his sights keeps his sidearm up between shots;
        // a squad in a fight keeps its weapons shouldered between bursts (BUG-077).
        let aiming = root.fire_timer > 0.0
            || root.aim_timer > 0.0
            || sq.shot_cooldown > 0.05
            || sidearm
            || combat_engaged(sq, sim_tick);
        let crew_firing = match crew {
            Some((CrewWeapon::MachineGun | CrewWeapon::TripodMachineGun, _)) => {
                root.aim_timer > 1.0
            }
            Some(_) => root.crew_fire_timer > 0.0,
            None => false,
        };
        // BUG-105: each soldier hops at his own time in the sim's paired vault. M87: at this
        // frame's moment, not at the last tick's: eight poses a second were a slide show.
        let climb = interp.and_then(|i| i.climb(sq, root.slot_index));
        let vault_timer = frame_vault_timer(sq.vault_timer, interp.map_or(1.0, |i| i.alpha));
        let by_the_clock = vault_timer > 0.0 && !sim.world.is_vaulting(sq.id);
        let vault_u = soldier_vault_u(
            climb
                .filter(|_| !by_the_clock)
                .or_else(|| sim.world.model_vault_progress(sq.id, root.slot_index)),
            vault_timer,
        );
        // M85: a paratrooper hangs on his lines and lands, whatever his squad is doing.
        let jump = gait.as_deref().and_then(|g| g.jump).and_then(|j| j.clip(&anim_bank, false));
        let actions = SoldierActions {
            // `vault/vault_01` plays only while the sim has this soldier going over a wall
            // (an ordered `VaultCover`, `VaultBarrier` or an auto-vault).
            vaulting: vault_u.is_some(),
            throwing: (root.grenade_timer > 0.0).then_some(root.grenade_clip),
            work,
            reloading: root.reload_timer > 0.0,
            flamer,
            firing: root.fire_timer > 0.0 || root.aim_timer > 1.6,
            crew,
            crew_firing,
            packing: crew.and_then(|_| {
                crate::team_weapon_phase::pack_progress(sq, interp.map_or(1.0, |i| i.alpha))
            }),
            hauling: crate::team_weapon_rig::haul_clip(sq, root.slot_index),
            jumping: jump.map(|(id, _)| id),
        };

        let prone = soldier_is_prone(suppress);
        let want_id = select_action_clip(
            SoldierLife::Alive,
            suppress,
            crawling,
            moving,
            sprinting,
            in_cover,
            aiming,
            root.slot_index,
            &actions,
        );
        // M85: he runs and walks with his weapon up only when there is somebody to shoot at.
        let want_id = legs.map_or(want_id, |l| l.clip(want_id, aiming));
        // M85: and gets down on the ground and up again as retail's soldiers do.
        let change = if jump.is_some() {
            // His landing lays him down, and he gets up from there.
            root.stance = crate::soldier_pose::Stance::held(gait.as_deref().is_some_and(|g| g.lying));
            None
        } else {
            root.stance.go(want_id, moving, dt, |id| anim_bank.clips.get(&id).map(|c| c.duration.max(0.05)))
        };
        let want_id = change.map_or(want_id, |(id, _)| id);
        let fixed_u = jump.or(change).map(|(_, u)| u).or_else(|| match want_id {
            SoldierClipId::Vault => vault_u.or(Some(vault_clip_u(vault_timer))),
            SoldierClipId::GrenadeThrow
            | SoldierClipId::GrenadeThrowProne
            | SoldierClipId::MolotovThrow
            | SoldierClipId::RifleGrenadeFire
            | SoldierClipId::PanzerfaustFire => {
                Some(one_shot_u(root.grenade_timer, root.grenade_total))
            }
            SoldierClipId::Reload | SoldierClipId::ReloadKneel | SoldierClipId::ReloadProne => {
                Some(one_shot_u(root.reload_timer, root.reload_total))
            }
            SoldierClipId::CrewFire
            | SoldierClipId::CrewLoaderFire
            | SoldierClipId::MortarCrewFire
            | SoldierClipId::MortarLoaderFire => {
                Some(one_shot_u(root.crew_fire_timer, root.crew_fire_total))
            }
            SoldierClipId::MgTripodTearDown
            | SoldierClipId::MortarTearDown
            | SoldierClipId::MortarLoaderTearDown => actions.packing.and_then(|u| pack_clip_u(want_id, u)),
            _ => None,
        });
        let rate = if moving && dirt {
            soldier_crawl_rate(suppress)
        } else if moving {
            (sq.cur_speed / 3.2).clamp(0.65, 1.55)
        } else {
            1.0
        };

        let Some((base_id, base_clip)) = anim_bank
            .resolve(want_id)
            .or_else(|| anim_bank.resolve(SoldierClipId::StandIdle))
        else {
            continue;
        };
        let action_base = base_id.is_action();
        // No retail vault in the bank: lift the crouch run over the wall.
        let hurdle = (want_id == SoldierClipId::Vault && base_id != SoldierClipId::Vault)
            .then(|| vault_hurdle_pose(fixed_u.unwrap_or(0.0)));

        root.phase += dt * rate;
        // M85: his feet stand still on the ground: his place in the stride moves on with the
        // ground he covers, and carries over from one gait to the next.
        let stride = gait
            .as_deref_mut()
            .filter(|_| moving && fixed_u.is_none())
            .and_then(|g| Some((g, loop_ground_m(base_id)?)))
            .map(|(g, metres)| {
                let step = g.speed * dt / metres;
                g.beat = (g.beat + step).rem_euclid(1.0);
                (g.beat, step)
            });
        // How far through the clip he is, and how far he was a frame ago.
        let frame_u = dt / base_clip.duration.max(0.05);
        let (u_base, u_was) = if let Some(u) = fixed_u {
            (u, (u - frame_u).max(0.0))
        } else if let Some((u, step)) = stride {
            (u, (u - step).rem_euclid(1.0))
        } else {
            // Death clamps. A `% duration` clock wraps onto frame 0, which is the crawl.
            let u = sample_clip_phase(base_id, root.phase, base_clip.duration);
            (u, (u - frame_u * rate).max(0.0))
        };
        let again = root.ease.starts_over(base_id, u_base) && stride.is_none();

        // basemotion.rga locomotion swings empty hands: lay the rifle-holding arms of a
        // matching rifle.rga pose over any base clip that carries no `rifle_bone`, so both hands
        // grip the rifle while running, vaulting or crawling. The armed retail prone crawl
        // already holds its rifle and takes no overlay. A soldier reloading on the move
        // works the magazine with the retail reload's arms instead.
        let unarmed_base = !base_clip.channels.contains_key("rifle_bone");
        let reloading_on_the_move = moving && actions.reloading && !base_id.is_prone();
        // M85: the rifle comes up to the shoulder with the clips that aim, never for a
        // slow step on a quiet march.
        let at_the_ready =
            sprinting || matches!(base_id, SoldierClipId::Walk | SoldierClipId::Run | SoldierClipId::Sprint);
        // The gunner of a folded gun has it in both arms, his own rifle on his back.
        let carries = (crate::team_weapon_rig::in_arms(sq, root.slot_index) && !action_base && !base_id.is_prone())
            .then(|| anim_bank.clips.get(&SoldierClipId::CarryGun))
            .flatten();
        let loco_rifle_overlay = if let Some(clip) = carries {
            Some((SoldierClipId::CarryGun, clip, 0.0))
        } else if (moving || base_id == SoldierClipId::Vault)
            && !action_base
            && change.is_none()
            && (unarmed_base || reloading_on_the_move)
        {
            if reloading_on_the_move
                && let Some((id, c)) = anim_bank.resolve(SoldierClipId::Reload)
            {
                Some((id, c, one_shot_u(root.reload_timer, root.reload_total)))
            } else {
                let carry_id = if base_id.is_prone() {
                    SoldierClipId::ProneAim
                } else if dirt {
                    SoldierClipId::CrouchAim
                } else if at_the_ready {
                    SoldierClipId::StandIdle
                } else {
                    SoldierClipId::StandAim
                };
                anim_bank
                    .resolve(carry_id)
                    .or_else(|| anim_bank.resolve(SoldierClipId::StandIdle))
                    .map(|(id, c)| (id, c, 0.0))
            }
        } else {
            None
        };
        // Grenades, engineer work and crew drills need both hands: the rifle rides the back.
        let sling_rifle = carries.is_some()
            || (action_base && !matches!(base_id, SoldierClipId::FlameIdle | SoldierClipId::FlameFire));

        // Optional upper-body rifle firing recoil overlay layered cleanly on top of stance!
        let overlay = if root.fire_timer > 0.0 && !moving && !action_base && change.is_none() {
            let ov_id = if prone {
                SoldierClipId::ProneFireOverlay
            } else if dirt || in_cover {
                SoldierClipId::CrouchFireOverlay
            } else {
                SoldierClipId::StandFireOverlay
            };
            anim_bank
                .resolve(ov_id)
                // A crouch shot over a prone body would stand the pelvis back up.
                .filter(|(got, _)| got.is_prone() == base_id.is_prone())
                .map(|(id, c)| {
                    let u_ov = ((FIRE_KICK_SECS - root.fire_timer) / FIRE_KICK_SECS).clamp(0.0, 1.0);
                    (id, c, u_ov)
                })
        } else {
            None
        };

        // Where the clips want bone `bi` when the base clip is `u` of the way through.
        let pose_of = |bi: usize, bone: &poz2_art::RgmBone, u: f32| -> (Quat, Vec3) {
            let mut target_rot = Quat::from_xyzw(
                bone.local_rot[0],
                bone.local_rot[1],
                bone.local_rot[2],
                bone.local_rot[3],
            );
            let mut target_pos = Vec3::from_array(bone.local_pos);

            let bkey = &skel.bone_keys[bi];
            if let Some(chan) = base_clip.channels.get(bkey) {
                let (q, t_opt) = chan.sample(u);
                target_rot = Quat::from_xyzw(q[0], q[1], q[2], q[3]);
                if let Some(t) = t_opt {
                    target_pos = Vec3::from_array(t);
                }
            }
            if let Some((_, carry_clip, u_carry)) = loco_rifle_overlay.filter(|_| carries.is_none() || bkey != "rifle_bone") {
                let back = carries.is_some() && (bkey.starts_with("metarig_spine") || bkey.starts_with("metarig_neck"));
                if (bkey == "rifle_bone"
                    || back
                    || bkey.starts_with("metarig_larm")
                    || bkey.starts_with("metarig_rarm"))
                    && let Some(chan) = carry_clip.channels.get(bkey) {
                        let (q, t_opt) = chan.sample(u_carry);
                        target_rot = Quat::from_xyzw(q[0], q[1], q[2], q[3]);
                        if let Some(t) = t_opt {
                            target_pos = Vec3::from_array(t);
                        }
                    }
                if carries.is_some() && bkey == LOWER_BACK {
                    // Bent under the load, about his hips and not about his bent back.
                    let hips = skel.bone_keys.iter().position(|k| k == "metarig_pelvis");
                    let hips = hips.and_then(|h| base_clip.channels.get(&skel.bone_keys[h])).map(|c| c.sample(u).0);
                    let hips = hips.map_or(Quat::IDENTITY, |q| Quat::from_array(q).normalize());
                    let bent = Quat::from_rotation_x(crate::team_weapon_rig::CARRY_LEAN_RAD);
                    target_rot = hips.inverse() * bent * hips * target_rot;
                }
            } else if bkey == "rifle_bone" && (carries.is_some() || !base_clip.channels.contains_key("rifle_bone")) {
                if sling_rifle {
                    // Sling rifle cleanly across the soldier's back while throwing, building,
                    // welding or serving the gun.
                    target_pos = Vec3::new(0.06, -0.14, -0.18);
                    target_rot = Quat::from_euler(EulerRot::YXZ, 0.25, 0.85, -1.15);
                } else if let Some(chan) = anim_bank
                    .clips
                    .get(&SoldierClipId::StandIdle)
                    .and_then(|c| c.channels.get("rifle_bone"))
                {
                    let (q, t_opt) = chan.sample(0.0);
                    target_rot = Quat::from_xyzw(q[0], q[1], q[2], q[3]);
                    if let Some(t) = t_opt {
                        target_pos = Vec3::from_array(t);
                    }
                }
            }
            if let Some((_, ov_clip, u_ov)) = overlay
                && let Some(chan) = ov_clip.channels.get(bkey) {
                    let (q, t_opt) = chan.sample(u_ov);
                    target_rot = Quat::from_xyzw(q[0], q[1], q[2], q[3]);
                    if let Some(t) = t_opt {
                        target_pos = Vec3::from_array(t);
                    }
                }

            if let Some((lift, lean)) = hurdle
                && bone.parent < 0
            {
                target_pos.y += lift;
                target_rot = Quat::from_rotation_x(lean) * target_rot;
            }
            (target_rot.normalize(), target_pos)
        };
        let doing = crate::soldier_pose::Doing {
            base: Some(base_id),
            arms: loco_rifle_overlay.map(|(id, ..)| id),
            kick: overlay.map(|(id, ..)| (id, root.last_shot_tick)),
            slung: sling_rifle,
            lifted: hurdle.is_some(),
        };
        let root = &mut *root;
        root.ease.frame(doing, again, skel.bones.len(), dt);
        for (bi, bone) in skel.bones.iter().enumerate() {
            let Some(&j_ent) = root.joint_entities.get(bi) else {
                continue;
            };
            let Ok(mut j_tf) = joints.get_mut(j_ent) else {
                continue;
            };
            let shown = (j_tf.rotation, j_tf.translation);
            (j_tf.rotation, j_tf.translation) =
                root.ease.joint(bi, shown, pose_of(bi, bone, u_base), || pose_of(bi, bone, u_was), dt);
        }
        root.ease.framed(dt);
    }

    // One-shot death falls. Time clamps at the end and the last pose is reapplied so a
    // finished corpse cannot wrap into the crawl the soldier died in.
    for (mut corpse, mut body) in &mut dying {
        let corpse = &mut *corpse;
        let skel = unit_lib.skeletons.get(&corpse.art_kind);
        // M85: a man shot on his lines comes down under his canopy, in the match's own time.
        let dt = if corpse.clip_id.is_jump() { time.wall_secs(0.08) * pace } else { dt };
        if let Some((jump, from)) = corpse.hangs.as_mut() {
            jump.left -= dt;
            if jump.hangs() {
                *body = corpse.from.with_translation(corpse.from.translation * (jump.left / *from));
                if let Some((skel, (id, u))) = skel.zip(jump.clip(&anim_bank, true)) {
                    let hangs = crate::soldier_pose::Doing { base: Some(id), ..Default::default() };
                    let pose = SampledPose { clip: id, u, crawl_offset: 0.0 };
                    corpse.ease.frame(hangs, false, skel.bones.len(), dt);
                    let ease = Some((&mut corpse.ease, dt));
                    apply_death_pose(&mut joints, &corpse.joint_entities, skel, &anim_bank.clips[&id], &pose, ease);
                    corpse.ease.framed(dt);
                }
                continue;
            }
            corpse.elapsed = (-jump.left - dt).max(0.0);
            corpse.from.translation = Vec3::ZERO;
            corpse.hangs = None;
        }
        let clip = anim_bank
            .clips
            .get(&corpse.clip_id)
            .or_else(|| anim_bank.clips.get(&SoldierClipId::DeathForward1));
        let (Some(skel), Some(clip)) = (skel, clip) else {
            corpse.finished = true;
            *body = lie_down(corpse.from, corpse.lies, FALL_LIE_DOWN_SECS);
            continue;
        };
        let dur = clip.duration.max(0.05);
        // M85: from what he was doing into the fall, and down onto the slope under him.
        if corpse.finished {
            corpse.elapsed = dur;
        } else {
            *body = lie_down(corpse.from, corpse.lies, (corpse.elapsed + dt) * (FALL_LIE_DOWN_SECS / dur).max(1.0));
            corpse.elapsed = (corpse.elapsed + dt).min(dur);
            if corpse.elapsed >= dur {
                corpse.elapsed = dur;
                corpse.finished = true;
            }
        }
        // Pinned, crawling, moving and firing are all set. Death still wins, and the scoot is 0.
        let pose = sample_pose(
            SoldierLife::Dying,
            SuppressionState::Pinned,
            true,
            true,
            false,
            false,
            true,
            0,
            corpse.elapsed,
            dur,
        );
        let falls = crate::soldier_pose::Doing { base: Some(corpse.clip_id), ..Default::default() };
        corpse.ease.frame(falls, false, skel.bones.len(), dt);
        apply_death_pose(&mut joints, &corpse.joint_entities, skel, clip, &pose, Some((&mut corpse.ease, dt)));
        corpse.ease.framed(dt);
    }
}

#[cfg(test)]
mod stance_tests {
    use super::*;

    #[test]
    fn suppressed_and_pinned_soldiers_lie_prone_and_crawl() {
        assert_eq!(
            soldier_stance_clip(SuppressionState::Pinned, true, true, false, false, false),
            SoldierClipId::ProneCrawl
        );
        assert_eq!(
            soldier_stance_clip(SuppressionState::Pinned, false, false, false, false, false),
            SoldierClipId::PronePinned
        );
        assert_eq!(
            soldier_stance_clip(SuppressionState::Pinned, false, false, false, true, true),
            SoldierClipId::ProneAim
        );
        // Milestone 35: yellow suppression lays the squad down and it crawls.
        assert!(soldier_is_prone(SuppressionState::Suppressed));
        assert!(!soldier_is_prone(SuppressionState::None));
        assert_eq!(
            soldier_stance_clip(SuppressionState::Suppressed, true, true, false, false, false),
            SoldierClipId::ProneCrawl
        );
        assert_eq!(
            soldier_stance_clip(SuppressionState::Suppressed, false, false, false, false, true),
            SoldierClipId::ProneAim
        );
        // Stopped and not shooting: the prone rest pose, not the pinned cower.
        assert_eq!(
            soldier_stance_clip(SuppressionState::Suppressed, false, false, false, false, false),
            SoldierClipId::ProneIdle
        );
        for moving in [false, true] {
            for aiming in [false, true] {
                let clip = soldier_stance_clip(
                    SuppressionState::Suppressed,
                    moving,
                    moving,
                    false,
                    false,
                    aiming,
                );
                assert!(clip.is_prone(), "suppressed soldiers lie prone, got {clip:?}");
            }
        }
        // The full selector agrees, and a suppressed soldier's shot is the prone one.
        let act = SoldierActions { firing: true, ..Default::default() };
        assert_eq!(
            select_action_clip(
                SoldierLife::Alive,
                SuppressionState::Suppressed,
                true,
                true,
                false,
                false,
                false,
                0,
                &act
            ),
            SoldierClipId::ProneCrawl
        );
        // Unsuppressed soldiers still stand.
        assert_eq!(
            soldier_stance_clip(SuppressionState::None, false, false, false, false, false),
            SoldierClipId::StandIdle
        );
        // A yellow crawl is brisker than a red one.
        assert!(
            soldier_crawl_rate(SuppressionState::Suppressed)
                > soldier_crawl_rate(SuppressionState::Pinned)
        );
        assert!((soldier_crawl_rate(SuppressionState::Pinned) - 0.45).abs() < 1.0e-4);
    }

    #[test]
    fn a_suppressed_crew_keeps_serving_its_gun() {
        let act = SoldierActions {
            crew: Some((CrewWeapon::TripodMachineGun, CrewSeat::Gunner)),
            ..Default::default()
        };
        let pick = |state| {
            select_action_clip(SoldierLife::Alive, state, false, false, false, false, false, 0, &act)
        };
        assert_eq!(pick(SuppressionState::Suppressed), SoldierClipId::MgTripodOperate);
        assert_eq!(pick(SuppressionState::None), SoldierClipId::MgTripodOperate);
        // Pinned crews still hit the dirt.
        assert!(pick(SuppressionState::Pinned).is_prone());
    }

    #[test]
    fn prone_clips_fall_back_to_their_crouch_twins() {
        assert_eq!(
            SoldierClipId::ProneCrawl.fallback(),
            Some(SoldierClipId::CrouchRun)
        );
        assert_eq!(
            SoldierClipId::PronePinned.fallback(),
            Some(SoldierClipId::ProneIdle)
        );
        assert_eq!(
            SoldierClipId::ProneIdle.fallback(),
            Some(SoldierClipId::CrouchIdle)
        );
        assert_eq!(
            SoldierClipId::ProneAim.fallback(),
            Some(SoldierClipId::CrouchAim)
        );
        assert_eq!(
            SoldierClipId::DeathProne.fallback(),
            Some(SoldierClipId::DeathForward1)
        );
        assert_eq!(SoldierClipId::Run.fallback(), None);

        let clip = |name: &str| RgaClip {
            name: name.to_string(),
            duration: 1.0,
            channels: HashMap::new(),
        };
        let mut bank = SoldierAnimBank::default();
        bank.clips.insert(SoldierClipId::CrouchRun, clip("crouch_run"));
        bank.clips.insert(SoldierClipId::CrouchIdle, clip("crouch_idle"));
        assert!(!bank.has_prone_clips());
        let (got, _) = bank.resolve(SoldierClipId::ProneCrawl).expect("crouch fallback");
        assert_eq!(got, SoldierClipId::CrouchRun);
        let (got, _) = bank.resolve(SoldierClipId::PronePinned).expect("crouch fallback");
        assert_eq!(got, SoldierClipId::CrouchIdle);
        // No retail vault: the crouch run, which `vault_hurdle_pose` lifts over the wall.
        let (got, _) = bank.resolve(SoldierClipId::Vault).expect("hurdle fallback");
        assert_eq!(got, SoldierClipId::CrouchRun);

        bank.clips.insert(SoldierClipId::ProneCrawl, clip("prone_crawl_armed"));
        bank.clips.insert(SoldierClipId::PronePinned, clip("pinned_01"));
        assert!(bank.has_prone_clips());
        assert_eq!(
            bank.resolve(SoldierClipId::ProneCrawl).map(|(id, _)| id),
            Some(SoldierClipId::ProneCrawl)
        );
    }

    #[test]
    fn retail_prone_clip_names_cover_the_whole_prone_set() {
        let ids: Vec<SoldierClipId> = RIFLE_PRONE_CLIPS.iter().map(|(_, id)| *id).collect();
        for id in [
            SoldierClipId::ProneIdle,
            SoldierClipId::PronePinned,
            SoldierClipId::ProneCrawl,
            SoldierClipId::ProneAim,
            SoldierClipId::ProneFireOverlay,
        ] {
            assert!(ids.contains(&id), "{id:?} has no retail rifle.rga clip");
            assert!(id.is_prone());
        }
        for (name, _) in RIFLE_PRONE_CLIPS {
            assert!(name.contains("/prone/"), "{name} is not a prone clip");
            assert_eq!(name, poz2_art::rga::normalize_clip_name(name));
        }
        // M85: the ways down and up are neither: his hips go from one height to the other.
        for (name, id) in RIFLE_STANCE_CLIPS {
            assert!(name.contains("/transitions/") && !id.is_prone() && !id.is_low(), "{name}");
            assert_eq!(name, poz2_art::rga::normalize_clip_name(name));
        }
    }

    /// M85: the installed clips take a man from standing to lying and back, rifle in hand.
    #[test]
    fn m85_retail_clips_take_him_down_and_up() {
        let Some(vfs) = crate::building_texture_audit::modded_vfs() else { return };
        let bank = SoldierAnimBank::load_from_vfs(&vfs);
        let bones = crate::soldier_film_tests::soldier_bones(&vfs);
        let hips = bones.iter().position(|b| b.name.to_ascii_lowercase().ends_with("pelvis")).expect("he has hips");
        for (name, id) in RIFLE_STANCE_CLIPS {
            let c = bank.clips.get(&id).unwrap_or_else(|| panic!("{name} is in the install"));
            assert!(c.channels.contains_key("rifle_bone"), "{name} drops the rifle");
            assert!((0.4..0.9).contains(&c.duration), "{name} takes {} s", c.duration);
            let h = |u: f32| crate::soldier_film_tests::posed(&bones, c, u)[hips].y;
            let (from, to) = (h(0.0), h(1.0));
            let down = matches!(id, SoldierClipId::RunToProne | SoldierClipId::StopToProne);
            let (high, low) = if down { (from, to) } else { (to, from) };
            assert!(high > 0.85 && low < 0.3, "{name} goes from {from:.2} to {to:.2} m");
        }
    }

    #[test]
    fn only_an_ordered_vault_plays_the_vault_clip() {
        // Normal moves leave `vault_timer` at 0: no vault clip.
        assert!(!soldier_plays_vault_clip(0.0));
        assert!(!soldier_plays_vault_clip(-0.1));
        assert!(!soldier_plays_vault_clip(f32::NAN));
        assert_eq!(
            soldier_stance_clip(SuppressionState::None, false, true, false, false, false),
            SoldierClipId::CombatJog
        );
        // `SimCommand::VaultCover` sets `vault_timer = VAULT_COVER_SECS` and counts it down.
        assert!(soldier_plays_vault_clip(VAULT_COVER_SECS));
        assert!(soldier_plays_vault_clip(0.32));
        assert_eq!(vault_clip_u(VAULT_COVER_SECS), 0.0);
        assert!((vault_clip_u(VAULT_COVER_SECS * 0.5) - 0.5).abs() < 1.0e-5);
        assert_eq!(vault_clip_u(0.0), 1.0);
    }

    #[test]
    fn road_and_open_ground_never_crouch_a_squad_as_if_in_cover() {
        assert!(cover_protects(CoverLevel::Heavy));
        assert!(cover_protects(CoverLevel::Light));
        assert!(!cover_protects(CoverLevel::Open));
    }

    #[test]
    fn a_pinned_soldier_that_dies_plays_the_prone_death() {
        let clip = select_soldier_clip(
            SoldierLife::Dying,
            SuppressionState::Pinned,
            false,
            false,
            false,
            false,
            false,
            0,
        );
        assert_eq!(clip, SoldierClipId::DeathProne);
        assert!(is_death_clip(clip));
        // Milestone 35: a yellow-suppressed soldier lies prone too, so he dies prone.
        let suppressed = select_soldier_clip(
            SoldierLife::Dying,
            SuppressionState::Suppressed,
            false,
            false,
            false,
            false,
            false,
            0,
        );
        assert_eq!(suppressed, SoldierClipId::DeathProne);
        let standing = select_soldier_clip(
            SoldierLife::Dying,
            SuppressionState::None,
            false,
            false,
            false,
            false,
            false,
            0,
        );
        assert_ne!(standing, SoldierClipId::DeathProne);
        assert!(is_death_clip(standing));
    }

    #[test]
    fn a_pinned_crawling_soldier_that_dies_plays_death_not_crawl() {
        let clip = select_soldier_clip(
            SoldierLife::Dying,
            SuppressionState::Pinned,
            true,
            true,
            false,
            false,
            true,
            0,
        );
        assert!(is_death_clip(clip));
        assert_ne!(clip, SoldierClipId::CrouchRun);
        assert_ne!(clip, SoldierClipId::CrouchAim);
        assert_ne!(clip, SoldierClipId::DeathSnipe);
        let pose = sample_pose(
            SoldierLife::Dying,
            SuppressionState::Pinned,
            true,
            true,
            false,
            true,
            true,
            1,
            0.0,
            1.4,
        );
        assert!(is_death_clip(pose.clip));
        assert_eq!(pose.u, 0.0);
        assert_eq!(pose.crawl_offset, 0.0);
        assert!(
            crawl_body_offset(
                SoldierLife::Alive,
                SuppressionState::Pinned,
                true,
                true,
                1.2,
            )
            .abs()
                > 0.0
        );
    }

    #[test]
    fn death_sample_past_the_end_clamps_to_the_prone_pose() {
        let duration = 1.0;
        let elapsed = duration * 4.0;
        // A wrapping clock lands on frame 0 here. Death must not.
        assert_eq!((elapsed % duration) / duration, 0.0);
        assert_eq!(death_sample_u(elapsed, duration), 1.0);
        let pose = sample_pose(
            SoldierLife::Dying,
            SuppressionState::Suppressed,
            true,
            true,
            false,
            false,
            false,
            2,
            elapsed,
            duration,
        );
        assert_eq!(pose.u, 1.0);
        assert_eq!(pose.crawl_offset, 0.0);
        assert!(is_death_clip(pose.clip));

        let stand = [0.0, 1.2, 0.0];
        let prone = [0.0, 0.12, 0.35];
        let identity = [0.0, 0.0, 0.0, 1.0];
        let fall = RgaChannel {
            times: vec![0.0, 1.0],
            rotations: vec![identity, identity],
            translations: Some(vec![stand, prone]),
        };
        let (_, end) = sample_death_channel(&fall, death_sample_u(elapsed, duration));
        let end = end.expect("translation");
        assert!(
            (end[1] - prone[1]).abs() < 1.0e-4,
            "final frame, not the stand"
        );
        assert!((end[2] - prone[2]).abs() < 1.0e-4);

        // Exporters repeat frame 0 at t=1 so the clip loops. Hold the prone key before it.
        let looping = RgaChannel {
            times: vec![0.0, 0.84, 1.0],
            rotations: vec![identity, identity, identity],
            translations: Some(vec![stand, prone, stand]),
        };
        let (_, held) = sample_death_channel(&looping, death_sample_u(elapsed, duration));
        let held = held.expect("translation");
        assert!(
            (held[1] - prone[1]).abs() < 1.0e-4,
            "loop key would stand the corpse back up, got {held:?}"
        );
        let (_, start) = sample_death_channel(&looping, 0.0);
        assert!((start.expect("start")[1] - stand[1]).abs() < 1.0e-4);
    }
}

#[cfg(test)]
mod m26_crew_tests {
    use super::*;

    #[test]
    fn a_set_up_team_weapon_crew_never_runs_in_place() {
        let mut world = poz2_sim::SimWorld::from_map(crate::fog::tests::flat_map(), 7);
        let id = world
            .spawn_squad(0, poz2_sim::SquadRole::MachineGun)
            .expect("mg team");
        let sq = world.squads.get_mut(&id).unwrap();
        sq.target_pos = None;
        sq.waypoints.clear();
        sq.cur_speed = 0.05;
        assert!(team_weapon_crew_settled(sq), "stationary MG crew stays put");
        // Traversing a set-up gun jiggles the squad's speed; the crew still holds.
        sq.setup_progress = 1.0;
        sq.cur_speed = 0.5;
        assert!(team_weapon_crew_settled(sq));
        // An ordered move packs up, at the gun, and walks.
        sq.target_pos = Some((30.0, 0.0));
        assert!(!team_weapon_crew_settled(sq));
        sq.packup_timer_secs = 0.5;
        assert!(team_weapon_crew_settled(sq));
        // Riflemen are never pinned in place by this rule.
        let rid = world.spawn_squad(0, poz2_sim::SquadRole::LineInfantry).expect("rifles");
        let r = world.squads.get_mut(&rid).unwrap();
        r.target_pos = None;
        r.cur_speed = 0.05;
        assert!(!team_weapon_crew_settled(r));
    }

    #[test]
    fn mg42_gunner_kneels_at_the_set_up_gun_and_spare_crew_take_up_their_sidearms() {
        let mut world = poz2_sim::SimWorld::from_map(crate::fog::tests::flat_map(), 7);
        let id = world
            .spawn_squad(1, poz2_sim::SquadRole::MachineGun)
            .expect("mg team");
        let sq = world.squads.get_mut(&id).unwrap();
        sq.origin_faction = poz2_sim::Faction::Wehrmacht;
        sq.retail_squad = "mg42_heavy_machine_gun_squad_mp".to_string();
        sq.target_pos = None;
        sq.waypoints.clear();
        sq.cur_speed = 0.0;
        sq.crew_aim_yaw = None;
        assert!(crate::units::is_tripod_hmg(sq));
        // Still packed or setting up: the gunner holds the gun on his feet, no seat.
        sq.setup_progress = 0.4;
        assert_eq!(crew_seat(sq, 0), None);
        sq.setup_progress = 1.0;
        let (weapon, seat) = crew_seat(sq, 0).expect("gunner seat");
        assert_eq!((weapon, seat), (CrewWeapon::TripodMachineGun, CrewSeat::Gunner));
        assert!(!crew_clip(weapon, seat, false).is_prone(), "MG42 gunner never lies flat");
        assert_eq!(crew_seat(sq, 1).map(|(_, s)| s), Some(CrewSeat::Loader));
        // An enemy in sidearm range: the gunner keeps the gun, the others turn and shoot.
        sq.crew_aim_yaw = Some(1.2);
        assert!(!crew_sidearm_engaged(sq, 0));
        assert!(crew_seat(sq, 0).is_some());
        for slot in 1..4 {
            assert!(crew_sidearm_engaged(sq, slot), "slot {slot}");
            assert_eq!(crew_seat(sq, slot), None, "slot {slot}");
        }
        // A Maxim gunner still lies behind his low wheeled gun.
        sq.origin_faction = poz2_sim::Faction::Soviet;
        sq.retail_squad = "maxim_heavy_machine_gun_squad_mp".to_string();
        assert!(!crate::units::is_tripod_hmg(sq));
        assert_eq!(crew_seat(sq, 0).map(|(w, _)| w), Some(CrewWeapon::MachineGun));
    }
}

#[cfg(test)]
mod m32_combat_anim_tests {
    use super::*;
    use std::collections::HashSet;

    fn live_vfs() -> Option<Vfs> {
        let dir = poz2_vfs::discover_coh2_install(None).ok()?;
        Vfs::mount(&dir, "english").ok()
    }

    fn pick(
        state: SuppressionState,
        crawling: bool,
        moving: bool,
        in_cover: bool,
        aiming: bool,
        act: SoldierActions,
    ) -> SoldierClipId {
        select_action_clip(SoldierLife::Alive, state, crawling, moving, false, in_cover, aiming, 0, &act)
    }

    #[test]
    fn combat_clips_follow_the_m32_priority_order() {
        let none = SuppressionState::None;
        let pinned = SuppressionState::Pinned;
        let all = SoldierActions {
            vaulting: true,
            throwing: Some(SoldierClipId::GrenadeThrow),
            work: Some(SoldierWork::Build),
            reloading: true,
            flamer: true,
            firing: true,
            crew: None,
            crew_firing: false,
            packing: None,
            hauling: None,
            jumping: None,
        };
        // Dying beats everything.
        let dying = select_action_clip(SoldierLife::Dying, none, false, false, false, false, true, 0, &all);
        assert!(is_death_clip(dying));
        // A man on the lines of his canopy does nothing else.
        let hung = SoldierActions { jumping: Some(SoldierClipId::ParaHang), ..all };
        assert_eq!(pick(pinned, true, true, false, true, hung), SoldierClipId::ParaHang);
        // Vault > GrenadeThrow.
        assert_eq!(pick(none, false, false, false, true, all), SoldierClipId::Vault);
        // GrenadeThrow > Pinned/Crawl (a pinned soldier throws from the ground).
        let throw = SoldierActions { vaulting: false, ..all };
        assert_eq!(pick(none, false, false, false, true, throw), SoldierClipId::GrenadeThrow);
        assert_eq!(pick(pinned, false, false, false, true, throw), SoldierClipId::GrenadeThrowProne);
        // Pinned/Crawl > Build/Repair.
        let work = SoldierActions { throwing: None, ..throw };
        assert!(pick(pinned, false, false, false, false, work).is_prone());
        assert_eq!(
            pick(SuppressionState::Suppressed, true, true, false, false, work),
            SoldierClipId::ProneCrawl
        );
        // Build/Repair > Reload.
        assert_eq!(pick(none, false, false, false, true, work), SoldierClipId::BuildKneel);
        let repair = SoldierActions { work: Some(SoldierWork::Repair), ..work };
        assert_eq!(pick(none, false, false, false, true, repair), SoldierClipId::RepairWeld);
        // Reload > Fire (flamer burst), kneeling in cover.
        let reload = SoldierActions { work: None, ..work };
        assert_eq!(pick(none, false, false, false, true, reload), SoldierClipId::Reload);
        assert_eq!(pick(none, false, false, true, true, reload), SoldierClipId::ReloadKneel);
        // Fire > Aim > Idle.
        let fire = SoldierActions { reloading: false, ..reload };
        assert_eq!(pick(none, false, false, false, true, fire), SoldierClipId::FlameFire);
        let aim = SoldierActions { firing: false, ..fire };
        assert_eq!(pick(none, false, false, false, true, aim), SoldierClipId::FlameIdle);
        assert_eq!(pick(none, false, false, false, false, aim), SoldierClipId::StandIdle);
        // Moving soldiers keep their locomotion (a reload rides on the arms).
        assert_eq!(pick(none, false, true, false, true, reload), SoldierClipId::CombatJog);
        // Crews: gunner and loader drills at a set-up gun, firing reaction on a shot.
        let gun = SoldierActions {
            crew: Some((CrewWeapon::AtGun, CrewSeat::Gunner)),
            ..SoldierActions::default()
        };
        assert_eq!(pick(none, false, false, false, true, gun), SoldierClipId::CrewOperate);
        let shot = SoldierActions { crew_firing: true, ..gun };
        assert_eq!(pick(none, false, false, false, true, shot), SoldierClipId::CrewFire);
        // Build beats a crew seat; pinned beats both.
        let both = SoldierActions { work: Some(SoldierWork::Build), ..shot };
        assert_eq!(pick(none, false, false, false, true, both), SoldierClipId::BuildKneel);
        assert!(pick(pinned, false, false, false, true, shot).is_prone());
        assert_eq!(
            crew_clip(CrewWeapon::MachineGun, CrewSeat::Gunner, true),
            SoldierClipId::MgCrewFire
        );
        // Milestone 35: the MG42 gunner stands at the tall Lafette, never prone.
        for firing in [false, true] {
            let c = crew_clip(CrewWeapon::TripodMachineGun, CrewSeat::Gunner, firing);
            assert!(!c.is_prone() && c.is_crew(), "{c:?}");
            assert!(!c.fallback().is_some_and(|f| f.is_prone()), "{c:?} falls back prone");
        }
        assert_eq!(
            crew_clip(CrewWeapon::Mortar, CrewSeat::Loader, false),
            SoldierClipId::MortarLoaderOperate
        );
    }

    #[test]
    fn action_fallbacks_never_stand_a_prone_soldier_up() {
        let mut bank = SoldierAnimBank::default();
        let clip = |name: &str| RgaClip { name: name.into(), duration: 1.0, channels: HashMap::new() };
        bank.clips.insert(SoldierClipId::ProneAim, clip("prone_aim"));
        bank.clips.insert(SoldierClipId::CrouchAim, clip("crouch_aim"));
        bank.clips.insert(SoldierClipId::StandAim, clip("stand_aim"));
        for id in [
            SoldierClipId::GrenadeThrowProne,
            SoldierClipId::ReloadProne,
            SoldierClipId::MgCrewFire,
        ] {
            let (got, _) = bank.resolve(id).expect("fallback");
            assert!(got.is_prone(), "{id:?} fell back to standing {got:?}");
        }
        assert_eq!(bank.resolve(SoldierClipId::MortarLoaderFire).map(|(g, _)| g), Some(SoldierClipId::CrouchAim));
        assert_eq!(bank.resolve(SoldierClipId::FlameFire).map(|(g, _)| g), Some(SoldierClipId::StandAim));
        for c in RETAIL_ACTION_CLIPS {
            assert!(c.id.is_action(), "{:?}", c.id);
            assert_eq!(c.id.is_crew() || c.id.is_haul(), c.crew.is_some(), "{:?}", c.id);
        }
        let ids: HashSet<SoldierClipId> = RETAIL_ACTION_CLIPS.iter().map(|c| c.id).collect();
        assert_eq!(ids.len(), RETAIL_ACTION_CLIPS.len(), "one retail clip per id");
    }

    #[test]
    fn reload_grenade_and_crew_triggers() {
        // First frame never reloads; the last round refills the magazine into a reload.
        assert!(!weapon_reload_started(u32::MAX, 5, 5));
        assert!(weapon_reload_started(1, 5, 5));
        assert!(weapon_reload_started(3, 0, 5));
        assert!(!weapon_reload_started(4, 3, 5));
        assert!(!weapon_reload_started(1, 1, 1), "single-shot weapons cycle in the fire clip");
        use poz2_sim::GrenadePayload as P;
        assert_eq!(throw_clip_for(P::Molotov), Some(SoldierClipId::MolotovThrow));
        assert_eq!(throw_clip_for(P::BundleGrenade), Some(SoldierClipId::GrenadeThrow));
        assert_eq!(throw_clip_for(P::SatchelCharge), Some(SoldierClipId::GrenadeThrow));
        assert_eq!(throw_clip_for(P::RifleGrenade), Some(SoldierClipId::RifleGrenadeFire));
        assert_eq!(throw_clip_for(P::Shell { radius_dm: 30, damage: 80 }), None);
        assert_eq!(one_shot_u(1.5, 1.5), 0.0);
        assert!((one_shot_u(0.75, 1.5) - 0.5).abs() < 1e-6);
        assert_eq!(one_shot_u(0.0, 1.5), 1.0);
        assert_eq!(one_shot_u(0.3, 0.0), 1.0);

        let mut world = poz2_sim::SimWorld::from_map(crate::fog::tests::flat_map(), 7);
        let id = world.spawn_squad(0, poz2_sim::SquadRole::AtGun).expect("at gun");
        let sq = world.squads.get_mut(&id).unwrap();
        sq.target_pos = None;
        sq.waypoints.clear();
        sq.cur_speed = 0.0;
        assert_eq!(crew_seat(sq, 0), Some((CrewWeapon::AtGun, CrewSeat::Gunner)));
        assert_eq!(crew_seat(sq, 1), Some((CrewWeapon::AtGun, CrewSeat::Loader)));
        assert_eq!(crew_seat(sq, 2), None);
        sq.target_pos = Some((40.0, 0.0));
        assert_eq!(crew_seat(sq, 0), None, "a crew on the move packs up");
    }

    #[test]
    fn crew_rig_clips_drop_the_gun_and_fold_the_weapon_parent() {
        let identity = [0.0, 0.0, 0.0, 1.0];
        let chan = |t: [f32; 3]| RgaChannel {
            times: vec![0.0, 1.0],
            rotations: vec![identity, identity],
            translations: Some(vec![t, [t[0] + 0.1, t[1], t[2]]]),
        };
        let mut channels = HashMap::new();
        channels.insert("gunner_metarig_pelvis".to_string(), chan([0.7, 0.45, -0.8]));
        channels.insert("gunner_metarig_head".to_string(), chan([0.0, 0.1, 0.0]));
        channels.insert("loader_metarig_pelvis".to_string(), chan([-0.6, 0.75, -1.2]));
        channels.insert("bone_at_gun_barrel".to_string(), chan([0.0, 1.0, 0.0]));
        let clip = RgaClip { name: "fire".into(), duration: 1.4, channels };
        let gunner = remap_crew_clip(&clip, "gunner_", None);
        let keys: HashSet<&str> = gunner.channels.keys().map(|k| k.as_str()).collect();
        assert_eq!(keys, HashSet::from(["metarig_pelvis", "metarig_head"]));
        let pel = gunner.channels["metarig_pelvis"].translations.as_ref().unwrap();
        assert_eq!(pel[0], [0.0, 0.45, 0.0], "gun-relative floor offset removed, height kept");
        assert!((pel[1][0] - 0.1).abs() < 1e-6, "the crewman's own step is kept");
        // A pelvis keyed under a z-up weapon node comes back y-up.
        let z_up = Quat::from_rotation_x(-std::f32::consts::FRAC_PI_2);
        let mut ch = HashMap::new();
        ch.insert("gunner_metarig_pelvis".to_string(), chan([0.0, 0.0, 0.5]));
        let tilted = RgaClip { name: "m".into(), duration: 1.0, channels: ch };
        let fixed = remap_crew_clip(&tilted, "gunner_", Some(z_up));
        let t = fixed.channels["metarig_pelvis"].translations.as_ref().unwrap()[0];
        assert!((t[1] - 0.5).abs() < 1e-5, "height after the parent fold: {t:?}");
    }

    /// World-space bone positions of `bones` posed by `clip` at `u`, applying every channel
    /// exactly as `animate_soldier_skeletons` does (root translation included).
    fn pose_world(bones: &[poz2_art::RgmBone], clip: &RgaClip, u: f32) -> Vec<Vec3> {
        let mut wr = vec![Quat::IDENTITY; bones.len()];
        let mut wp = vec![Vec3::ZERO; bones.len()];
        for (i, b) in bones.iter().enumerate() {
            let key = b.name.to_ascii_lowercase();
            let mut r = Quat::from_array(b.local_rot).normalize();
            let mut t = Vec3::from_array(b.local_pos);
            if let Some(ch) = clip.channels.get(&key) {
                let (q, tt) = ch.sample(u);
                let q = Quat::from_array(q);
                assert!(q.is_finite() && (q.length() - 1.0).abs() < 0.02, "{} {key}: bad quat {q:?}", clip.name);
                r = q.normalize();
                if let Some(tt) = tt {
                    t = Vec3::from_array(tt);
                }
            }
            if b.parent >= 0 {
                let p = b.parent as usize;
                wr[i] = wr[p] * r;
                wp[i] = wp[p] + wr[p] * t;
            } else {
                wr[i] = r;
                wp[i] = t;
            }
        }
        wp
    }

    #[test]
    fn every_m32_combat_clip_loads_and_poses_cleanly_from_the_live_archives() {
        let Some(vfs) = live_vfs() else {
            eprintln!("CoH2 install not found; skipping live .rga check");
            return;
        };
        let bank = SoldierAnimBank::load_from_vfs(&vfs);
        let mut report = Vec::new();
        for soldier in [
            "data/art/armies/soviet/soldiers/conscript/conscript.rgm",
            "data/art/armies/german/soldiers/hmg/hmg.rgm",
            "data/art/armies/german/soldiers/mortar/mortar.rgm",
            "data/art/armies/german/soldiers/at_gun/at_gun.rgm",
        ] {
            let model = poz2_art::RgmModel::parse(&vfs.read(soldier).expect("soldier rgm")).expect("parse rgm");
            let bones = &model.bones;
            let idx = |n: &str| bones.iter().position(|b| b.name.eq_ignore_ascii_case(n)).expect(n);
            let (pelvis, head) = (idx("metarig_pelvis"), idx("metarig_head"));
            let feet = [idx("metarig_llegankle"), idx("metarig_rlegankle")];
            for entry in RETAIL_ACTION_CLIPS {
                let clip = bank
                    .clips
                    .get(&entry.id)
                    .unwrap_or_else(|| panic!("{:?} ({} : {}) missing from the live archives", entry.id, entry.rga, entry.clip));
                assert!(clip.duration > 0.05, "{:?} has no length", entry.id);
                let matched = bones
                    .iter()
                    .filter(|b| clip.channels.contains_key(&b.name.to_ascii_lowercase()))
                    .count();
                assert!(matched >= 25, "{:?}: only {matched}/{} bone tracks on {soldier}", entry.id, bones.len());
                assert!(clip.channels.contains_key("metarig_pelvis"), "{:?} has no pelvis track", entry.id);
                for k in 0..=8 {
                    let u = k as f32 / 8.0;
                    let w = pose_world(bones, clip, u);
                    let low = w.iter().map(|p| p.y).fold(f32::INFINITY, f32::min);
                    assert!(low > -0.15, "{:?} u={u}: a bone sinks {low:.2} m underground on {soldier}", entry.id);
                    let foot = feet.iter().map(|&f| w[f].y).fold(f32::INFINITY, f32::min);
                    assert!(foot < 0.45, "{:?} u={u}: both feet off the ground ({foot:.2} m)", entry.id);
                    // Upright clips carry the head well over the hips; a prone body lies flat
                    // but never buries its face; the sandbag build bows to the pile.
                    let (rise, min_head) = if entry.id.is_prone() {
                        (-0.1, 0.12)
                    } else if entry.id == SoldierClipId::BuildKneel {
                        (-0.15, 0.5)
                    } else {
                        // A kneeling crewman ducking the mortar blast still keeps his head up.
                        (0.15, 0.6)
                    };
                    assert!(w[head].y > w[pelvis].y + rise, "{:?} u={u}: head {:.2} below the pelvis {:.2} (twisted) on {soldier}", entry.id, w[head].y, w[pelvis].y);
                    assert!(w[head].y > min_head, "{:?} u={u}: head at {:.2} m on {soldier}", entry.id, w[head].y);
                    let reach = w.iter().map(|p| p.x.hypot(p.z)).fold(0.0f32, f32::max);
                    assert!(reach < 2.2, "{:?} u={u}: a limb reaches {reach:.2} m off the slot", entry.id);
                    if entry.crew.is_some() {
                        let off = w[pelvis].x.hypot(w[pelvis].z);
                        assert!(off < 0.6, "{:?}: crewman pelvis {off:.2} m off his slot", entry.id);
                    }
                }
                if soldier.ends_with("conscript.rgm") {
                    report.push(format!("{:?} <- {} : {} ({matched}/{} tracks, {:.2}s)", entry.id, entry.rga, entry.clip, bones.len(), clip.duration));
                }
            }
        }
        for line in report {
            eprintln!("{line}");
        }
    }

    #[test]
    fn retail_throw_and_reload_clips_hold_their_weapon_bones() {
        let Some(vfs) = live_vfs() else {
            return;
        };
        let bank = SoldierAnimBank::load_from_vfs(&vfs);
        for id in [SoldierClipId::Reload, SoldierClipId::ReloadKneel, SoldierClipId::ReloadProne, SoldierClipId::MolotovThrow] {
            assert!(bank.clips[&id].channels.contains_key("rifle_bone"), "{id:?} drops the rifle");
        }
        for id in [SoldierClipId::GrenadeThrow, SoldierClipId::GrenadeThrowProne] {
            assert!(bank.clips[&id].channels.contains_key("grenade_bone"), "{id:?} is not a throw");
        }
        assert!(bank.clips[&SoldierClipId::RepairWeld].channels.contains_key("torchunit_bone01"));
        assert!(bank.clips[&SoldierClipId::BuildKneel].channels.contains_key("sandbag_bone"));
        // Crew rigs keep only the crewman: no gun bones, no second crewman.
        for c in RETAIL_ACTION_CLIPS.iter().filter(|c| c.crew.is_some()) {
            let clip = &bank.clips[&c.id];
            assert!(clip.channels.keys().all(|k| k.starts_with("metarig_")), "{:?}", c.id);
        }
        // Prone and kneeling variants really are lower than the standing reload.
        let model = poz2_art::RgmModel::parse(&vfs.read("data/art/armies/soviet/soldiers/conscript/conscript.rgm").unwrap()).unwrap();
        let pelvis = model.bones.iter().position(|b| b.name.eq_ignore_ascii_case("metarig_pelvis")).unwrap();
        let h = |id: SoldierClipId| pose_world(&model.bones, &bank.clips[&id], 0.5)[pelvis].y;
        assert!(h(SoldierClipId::ReloadProne) < 0.35);
        assert!(h(SoldierClipId::ReloadKneel) < h(SoldierClipId::Reload) - 0.2);
        assert!(h(SoldierClipId::MgCrewOperate) < 0.35, "the Maxim gunner lies behind the gun");
        // BUG-296: the MG42 gunner kneels at the Lafette (pelvis 0.50 m) with his hands on
        // the grips (retail `mg42_heavy_tripod.rgm` carries its receiver 0.9-1.17 m up).
        for id in [SoldierClipId::MgTripodOperate, SoldierClipId::MgTripodFire] {
            assert!((0.4..0.6).contains(&h(id)), "{id:?}: the MG42 gunner kneels, pelvis {:.2} m", h(id));
        }
        let palm = model.bones.iter().position(|b| b.name.eq_ignore_ascii_case("metarig_rarmpalm")).unwrap();
        let hand = pose_world(&model.bones, &bank.clips[&SoldierClipId::MgTripodOperate], 0.5)[palm];
        assert!((0.85..1.25).contains(&hand.y), "MG42 gunner's hand at {:.2} m", hand.y);
        // From the gun's origin: the Lafette's grips end 0.3-0.6 m ahead of it.
        let from_gun = hand.z + TRIPOD_HMG_GUNNER_STATION.y;
        assert!((0.25..0.65).contains(&from_gun), "hand {from_gun:.2} m ahead of the gun's origin");
        assert!(h(SoldierClipId::CrewOperate) < 0.6, "the AT gunner kneels at the sight");
        assert!(h(SoldierClipId::MortarCrewOperate) < 0.6, "the mortar gunner kneels at the tube");
    }

    /// BUG-296: at every machine gun the gunner and the loader face the way the gun points
    /// (model +Z), the gunner's hands are ahead of him at the grips, and neither is
    /// authored turned to the side or to the rear.
    #[test]
    fn bug296_hmg_crews_face_with_their_gun() {
        let Some(vfs) = live_vfs() else {
            return;
        };
        let bank = SoldierAnimBank::load_from_vfs(&vfs);
        for soldier in [
            "data/art/armies/soviet/soldiers/conscript/conscript.rgm",
            "data/art/armies/german/soldiers/grenadier/grenadier.rgm",
        ] {
            let model = poz2_art::RgmModel::parse(&vfs.read(soldier).expect("soldier rgm")).expect("parse rgm");
            let bone = |n: &str| model.bones.iter().position(|b| b.name.eq_ignore_ascii_case(n)).expect("bone");
            let (lsh, rsh) = (bone("metarig_larmupper1"), bone("metarig_rarmupper1"));
            let (lh, rh) = (bone("metarig_larmpalm"), bone("metarig_rarmpalm"));
            let (pelvis, head) = (bone("metarig_pelvis"), bone("metarig_head"));
            for weapon in [CrewWeapon::TripodMachineGun, CrewWeapon::MachineGun] {
                for firing in [false, true] {
                    for seat in [CrewSeat::Gunner, CrewSeat::Loader] {
                        let id = crew_clip(weapon, seat, firing);
                        let clip = bank.clips.get(&id).unwrap_or_else(|| panic!("{id:?} missing"));
                        for u in [0.0, 0.25, 0.5, 0.75] {
                            let w = pose_world(&model.bones, clip, u);
                            // Left is +X for a body facing +Z.
                            let across = w[lsh] - w[rsh];
                            let yaw = (-across.z).atan2(across.x).to_degrees();
                            eprintln!("{weapon:?} {seat:?} firing {firing} {id:?} u{u}: shoulders {yaw:.0} deg");
                            let max = if seat == CrewSeat::Gunner { 45.0 } else { 60.0 };
                            assert!(yaw.abs() < max, "{id:?} u={u}: body turned {yaw:.0} deg off the gun");
                            if seat == CrewSeat::Gunner {
                                assert!(w[lh].z > w[pelvis].z + 0.2 && w[rh].z > w[pelvis].z + 0.2, "{id:?}: hands ahead");
                                assert!(w[head].z > w[pelvis].z, "{id:?}: leaning onto the gun");
                            }
                        }
                    }
                }
            }
        }
    }

    /// BUG-105: the retail vault (`basemotion.rga` `vault/vault_01`) loads from the live
    /// archives as `AnimClipId::Vault` and poses cleanly over the whole hop on real soldier
    /// skeletons: no bone under the ground, the head above the hips, the spine its own
    /// length (nothing twisted), and the body clears the ground mid-hop.
    #[test]
    fn m55_retail_vault_loads_and_poses_cleanly_from_the_live_archives() {
        let Some(vfs) = live_vfs() else {
            eprintln!("CoH2 install not found; skipping live vault check");
            return;
        };
        let bank = SoldierAnimBank::load_from_vfs(&vfs);
        let (got, clip) = bank.resolve(AnimClipId::Vault).expect("vault clip");
        assert_eq!(got, AnimClipId::Vault, "the real retail clip, not the hurdle fallback");
        assert!(clip.duration > 0.3 && clip.duration < 4.0, "vault lasts {}", clip.duration);
        assert!(clip.channels.contains_key("metarig_pelvis"));
        for soldier in [
            "data/art/armies/soviet/soldiers/conscript/conscript.rgm",
            "data/art/armies/german/soldiers/grenadier/grenadier.rgm",
            "data/art/armies/aef/soldiers/paratrooper/paratrooper.rgm",
        ] {
            let model = poz2_art::RgmModel::parse(&vfs.read(soldier).expect("soldier rgm")).expect("parse rgm");
            let bones = &model.bones;
            let idx = |n: &str| bones.iter().position(|b| b.name.eq_ignore_ascii_case(n)).expect(n);
            let (pelvis, head) = (idx("metarig_pelvis"), idx("metarig_head"));
            let matched = bones.iter().filter(|b| clip.channels.contains_key(&b.name.to_ascii_lowercase())).count();
            assert!(matched >= 25, "only {matched} vault tracks on {soldier}");
            let rest = pose_world(bones, clip, 0.0);
            let spine = (rest[head] - rest[pelvis]).length();
            let mut peak = f32::MIN;
            for k in 0..=16 {
                let u = k as f32 / 16.0;
                let w = pose_world(bones, clip, u);
                let low = w.iter().map(|p| p.y).fold(f32::INFINITY, f32::min);
                assert!(low > -0.15, "u={u}: a bone sinks {low:.2} m underground on {soldier}");
                assert!(w[head].y > w[pelvis].y + 0.15, "u={u}: head below the hips on {soldier}");
                let len = (w[head] - w[pelvis]).length();
                assert!((len - spine).abs() < 0.12, "u={u}: spine {len:.2} vs {spine:.2} m, twisted on {soldier}");
                peak = peak.max(w[pelvis].y);
            }
            assert!(peak > rest[pelvis].y - 0.3 && peak < 2.2, "pelvis peak {peak:.2} on {soldier}");
        }
    }

    #[test]
    fn m55_each_soldier_vaults_at_his_own_sim_progress() {
        // The sim's per-model progress wins over the squad timer.
        assert_eq!(soldier_vault_u(Some(0.4), 0.0), Some(0.4));
        assert_eq!(soldier_vault_u(Some(0.4), VAULT_COVER_SECS * 0.9), Some(0.4));
        // A model that has not left (0) or has landed (1) keeps his stance...
        assert_eq!(soldier_vault_u(Some(0.0), 0.0), None);
        assert_eq!(soldier_vault_u(Some(1.0), 0.0), None);
        // ...and with no sim vault the legacy order timer drives the clip.
        assert_eq!(soldier_vault_u(None, 0.0), None);
        let u = soldier_vault_u(None, VAULT_COVER_SECS * 0.5).unwrap();
        assert!((u - 0.5).abs() < 1e-4);
        assert_eq!(soldier_vault_u(Some(f32::NAN), 0.0), None);
    }

    #[test]
    fn m55_hurdle_fallback_lifts_and_leans_only_mid_hop() {
        let (l0, a0) = vault_hurdle_pose(0.0);
        let (l1, a1) = vault_hurdle_pose(1.0);
        assert!(l0.abs() < 1e-4 && a0.abs() < 1e-4 && l1.abs() < 1e-4 && a1.abs() < 1e-4);
        let (lm, am) = vault_hurdle_pose(0.5);
        assert!((lm - VAULT_HURDLE_LIFT_M).abs() < 1e-4 && (am - VAULT_HURDLE_LEAN_RAD).abs() < 1e-4);
        for k in 0..=20 {
            let (l, a) = vault_hurdle_pose(k as f32 / 20.0);
            assert!((0.0..=VAULT_HURDLE_LIFT_M + 1e-4).contains(&l) && a.is_finite());
        }
        // Without a retail vault the clip resolves to the crouch run the hurdle lifts.
        let bank = SoldierAnimBank::default();
        assert_eq!(SoldierClipId::Vault.fallback(), Some(SoldierClipId::CrouchRun));
        assert!(bank.resolve(AnimClipId::Vault).is_none());
    }

    #[test]
    fn m55_garrison_window_soldiers_stand_at_the_sill() {
        assert_eq!(garrison_window_stance(), (SuppressionState::None, false));
        assert_eq!(garrison_window_clip(true), SoldierClipId::StandAim);
        assert_eq!(garrison_window_clip(false), SoldierClipId::StandIdle);
    }
}


// ---------------------------------------------------------------------------------------
// Milestone 37: the slot weapon in each soldier's hands.
// ---------------------------------------------------------------------------------------

/// M80: whether a soldier on foot is running or standing, from the speed his own body is
/// drawn moving at (`sync_squad_visuals` in `main.rs` latches it with hysteresis). M85: and
/// how fast, so that his legs keep up with the ground.
#[derive(Component, Debug, Clone, Copy, PartialEq)]
pub struct MemberGait {
    pub moving: bool,
    /// How fast he travels on screen (m/s).
    pub speed: f32,
    /// Where he is in his stride, `0..1` through the loop of his walk or run.
    pub beat: f32,
    pub legs: Legs,
    /// He lies on the ground: suppressed, or firing from it.
    pub lying: bool,
    /// He is under his canopy, or landing.
    pub jump: Option<crate::air_drops::Jump>,
}

impl MemberGait {
    /// A soldier seen for the first time, no two of a squad in step.
    pub fn new(moving: bool, speed: f32, squad: SquadId, slot: usize) -> Self {
        let beat = (slot as f32 * 0.41 + (squad % 17) as f32 * 0.23).fract();
        Self { moving, speed, beat, legs: Legs::default(), lying: false, jump: None }
    }
}

/// What a man on foot does with his legs: retail has a walk, a jog, a run and a sprint, each
/// made for one speed. Each choice holds until he is well past it, so no man flickers between
/// two of them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Legs {
    /// Faster than a jog: the run with the weapon across the chest.
    pub quick: bool,
    walk: bool,
    sprint: bool,
}

/// Squad speed (m/s) from which soldiers with no gait of their own run flat out.
const SQUAD_SPRINT_MIN_SPEED: f32 = 2.8;

impl Legs {
    /// The legs of a man now moving at `speed` (m/s).
    pub fn at(self, speed: f32) -> Self {
        let latch = |was: bool, from: f32, until: f32| if was { speed > until } else { speed > from };
        Self {
            quick: latch(self.quick, SQUAD_SPRINT_MIN_SPEED, SQUAD_SPRINT_MIN_SPEED - 0.35),
            walk: !latch(!self.walk, WALK_UP_TO_MPS + 0.2, WALK_UP_TO_MPS - 0.2),
            sprint: latch(self.sprint, SPRINT_FROM_MPS + 0.2, SPRINT_FROM_MPS - 0.2),
        }
    }

    /// The loop for his speed in place of the run or jog `clip`, his weapon up when he is
    /// `aiming` and ready in his hands when he is not.
    pub fn clip(self, clip: SoldierClipId, aiming: bool) -> SoldierClipId {
        match clip {
            SoldierClipId::Run if self.sprint => SoldierClipId::Sprint,
            SoldierClipId::CombatJog if !aiming && !self.walk => SoldierClipId::Run,
            SoldierClipId::CombatJog if !aiming => SoldierClipId::Walk,
            SoldierClipId::Run if self.walk => SoldierClipId::Walk,
            SoldierClipId::CombatJog if self.walk => SoldierClipId::CombatWalk,
            _ => clip,
        }
    }
}

/// A walk up to this speed (m/s) and a sprint from this one: midway, as a stretch, between
/// the speeds of retail's loops (1.5, 3.2 to 3.6 and 6.2 m/s).
const WALK_UP_TO_MPS: f32 = 2.2;
const SPRINT_FROM_MPS: f32 = 4.7;

/// Ground (m) a man covers in one loop of a walk or run clip: the speed at which its planted
/// foot travels back under the body, times its length. Measured on the installed clips
/// (`soldier_film_tests`, which also checks these).
pub fn loop_ground_m(clip: SoldierClipId) -> Option<f32> {
    Some(match clip {
        SoldierClipId::Walk => 4.77,
        SoldierClipId::CombatWalk => 4.92,
        SoldierClipId::CombatJog => 7.82,
        SoldierClipId::Run | SoldierClipId::CrouchRun => 8.38,
        SoldierClipId::Sprint => 11.60,
        SoldierClipId::ProneCrawl => 0.77,
        SoldierClipId::HaulLeft => 2.75,
        SoldierClipId::HaulRight => 3.09,
        SoldierClipId::HaulLightLeft => 6.37,
        SoldierClipId::HaulLightRight => 7.52,
        _ => return None,
    })
}

/// Squad speed (m/s) above which a soldier with no gait of his own plays his run.
pub const SQUAD_RUN_MIN_SPEED: f32 = 0.35;

/// M80: whether a standing soldier of `sq` plays his run or his idle.
///
/// The squad's speed alone decided it, for every man at once and on one threshold: a
/// soldier still jogging the last metres to his cover seat after the squad had stopped
/// slid there in his idle pose, and a squad easing through 0.35 m/s flickered between the
/// two clips. Each soldier's own latched gait decides now; the squad's speed is the
/// fallback for bodies that have none (window soldiers, riders, the first frame).
pub fn on_foot_moving(sq: &poz2_sim::Squad, gait: Option<&MemberGait>) -> bool {
    match gait {
        Some(g) if sq.garrisoned_in.is_none() && sq.boarded_in.is_none() => g.moving,
        _ => sq.cur_speed > SQUAD_RUN_MIN_SPEED,
    }
}

/// The handheld weapon a skinned soldier shows now, and its mesh entities.
#[derive(Component, Debug, Clone, PartialEq)]
pub struct HeldWeapon {
    pub kind: Option<UnitArtKind>,
    pub meshes: Vec<Entity>,
}

/// Marker on the skinned meshes of a soldier's handheld weapon.
#[derive(Component)]
pub struct HeldWeaponMesh;

/// Put the retail handheld `kind` in the hands of the soldier `member_node`, drawn as `body` on
/// `joints`, and what belongs to it on his back. Returns the spawned mesh entities (children of
/// `member_node`).
pub fn attach_held_weapon(
    commands: &mut Commands,
    member_node: Entity,
    (body, joints): (UnitArtKind, &[Entity]),
    kind: UnitArtKind,
    unit_lib: &UnitRenderLibrary,
) -> Vec<Entity> {
    let Some(skel) = unit_lib.skeletons.get(&body) else {
        return Vec::new();
    };
    let Some(hands) = skel.rifle_bone_index.and_then(|i| joints.get(i)).copied() else {
        return Vec::new();
    };
    let body_joint = |name: &str| skel.bone_keys.iter().position(|k| k == name).and_then(|i| joints.get(i)).copied();
    let Some(rifle_meshes) = unit_lib.rifle_parts.get(&kind) else {
        return Vec::new();
    };
    let mut out = Vec::with_capacity(rifle_meshes.len());
    for rp in rifle_meshes {
        let joints: Vec<Entity> = rp
            .palette
            .iter()
            .map(|joint| match joint {
                HeldJoint::Soldier => member_node,
                HeldJoint::Hands => hands,
                HeldJoint::Body(name) => body_joint(name).unwrap_or(hands),
            })
            .collect();
        let r_sub = commands
            .spawn((
                Mesh3d(rp.mesh.clone()),
                MeshMaterial3d(rp.material.clone()),
                SkinnedMesh {
                    inverse_bindposes: rp.inverse_bindposes.clone(),
                    joints,
                },
                HeldWeaponMesh,
            ))
            .id();
        commands.entity(member_node).add_child(r_sub);
        out.push(r_sub);
    }
    out
}

/// Swap each soldier's handheld for the slot weapon the sim hands him (DP-28, PTRS,
/// LMG 42, Panzerschreck, BAR, Bazooka, Bren, PIAT, Vickers K, flamethrower, mine
/// detector), and back to the line rifle when the squad drops it or its carrier dies.
pub fn sync_held_slot_weapons(
    mut commands: Commands,
    sim: Res<SimResource>,
    unit_lib: Option<Res<UnitRenderLibrary>>,
    mut soldiers: Query<(Entity, &SoldierSkeletonRoot, &mut HeldWeapon)>,
    mut cache: Local<(u64, HashMap<SquadId, (String, Vec<String>)>)>,
) {
    let Some(unit_lib) = unit_lib else {
        return;
    };
    let tick = sim.world.tick;
    if cache.0 != tick {
        cache.0 = tick;
        cache.1.clear();
    }
    for (member, root, mut held) in &mut soldiers {
        if root.dying {
            continue;
        }
        let Some(sq) = sim.world.squads.get(&root.squad_id) else {
            continue;
        };
        let (code, weapons) = cache.1.entry(root.squad_id).or_insert_with(|| {
            let faction = sim
                .world
                .players
                .get(sq.owner as usize)
                .map(|p| p.faction)
                .unwrap_or(sq.origin_faction);
            (faction.code().to_string(), sq.visual_states().held_slot_weapons)
        });
        // M80: a machine gun's gunner carries the gun, not a rifle as well.
        let want = crate::units::held_weapon_for_member(code, root.art_kind, sq, weapons, root.slot_index);
        if want == held.kind {
            continue;
        }
        if unit_lib.skeletons.get(&root.art_kind).is_none_or(|s| s.rifle_bone_index.is_none()) {
            continue;
        }
        for e in held.meshes.drain(..) {
            commands.entity(e).despawn();
        }
        held.meshes = match want {
            Some(kind) => {
                attach_held_weapon(&mut commands, member, (root.art_kind, &root.joint_entities), kind, &unit_lib)
            }
            None => Vec::new(),
        };
        held.kind = want;
    }
}

#[cfg(test)]
mod m47d_anim_tests {
    use super::*;
    use poz2_sim::SquadRole;

    /// Guards "Firing Positions" (`guard_hit_the_dirt_mp`) lays the squad flat: retail prone
    /// aim, prone rest and the prone shot, the prone body height, and a prone death.
    #[test]
    fn guards_in_firing_positions_lie_prone_and_shoot_from_the_ground() {
        let mut w = crate::input::m44_lane_b_input_tests::world();
        let id = crate::input::m44_lane_b_input_tests::squad_at(&mut w, 0, SquadRole::LineInfantry, 0.0, 0.0);
        let sq = w.squads.get_mut(&id).unwrap();
        assert_eq!(sq.suppression_state(), SuppressionState::None);
        assert_eq!(body_stance_state(sq), SuppressionState::None, "standing before the ability");
        sq.firing_positions_active = true;
        assert!(sq.is_prone_firing_positions());
        let stance = body_stance_state(sq);
        assert!(soldier_is_prone(stance), "Firing Positions lies prone");
        // The HUD still reads the squad as unsuppressed.
        assert_eq!(sq.suppression_state(), SuppressionState::None);

        let idle = SoldierActions::default();
        let firing = SoldierActions { firing: true, ..Default::default() };
        let pick = |aiming: bool, act: &SoldierActions| {
            select_action_clip(SoldierLife::Alive, stance, false, false, false, false, aiming, 0, act)
        };
        assert_eq!(pick(true, &idle), SoldierClipId::ProneAim);
        assert_eq!(pick(false, &idle), SoldierClipId::ProneIdle, "rest pose, not the pinned cower");
        assert!(pick(true, &firing).is_prone(), "the shot never stands him up");
        assert_eq!(
            select_soldier_clip(SoldierLife::Dying, stance, false, false, false, false, true, 0),
            SoldierClipId::DeathProne
        );
        // Prone clips fall back to crouch twins, never to standing ones.
        assert_eq!(SoldierClipId::ProneFireOverlay.fallback(), Some(SoldierClipId::CrouchFireOverlay));

        // The ability ending stands the squad back up.
        sq.firing_positions_active = false;
        assert_eq!(body_stance_state(sq), SuppressionState::None);
    }
}
