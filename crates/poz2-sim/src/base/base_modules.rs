//! US Forces and British base modules: pads that build themselves once bought, wreck at zero health and work again once repaired.
//!
//! - US Forces and British base modules ([`BaseModule`]): pads that build themselves once
//!   bought, wreck at zero health and work again once repaired to full health.
//!
//! Retail numbers come from `AttribArchive.sga`, patch 4.0.24336.0.

use poz2_map::portable_math::PortableMath;
use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use crate::*;
use crate::commanders::support_aircraft::{PendingSmokeShell, SMOKE_RUN_SMOKE_SECS};
use crate::indirect::base_artillery::{BaseArtilleryMode, BaseShellKind};
use crate::protocol::{BuildingKind, BuildingTech, Faction, SquadRole};

// ---------------------------------------------------------------------------------------
// Private per-match state
// ---------------------------------------------------------------------------------------

#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub(crate) struct M22State {
    /// Tick until which a squad that just broke its ambush camouflage keeps its first-strike
    /// bonus.
    pub(crate) ambush_until: BTreeMap<SquadId, u64>,
    /// Seconds before each S-mine square can go off again, by `(defense id, square)`.
    pub(crate) smine_rearm: BTreeMap<(u32, u8), f32>,
    /// S-mines gone off, by `(defense id, square, mine)`.
    #[serde(default)]
    pub(crate) smine_spent: BTreeSet<(u32, u8, u8)>,
    /// Tick from which each laid mine (Teller: square 0; S-mine field: each square) is armed.
    pub(crate) mine_armed_at: BTreeMap<(u32, u8), u64>,
    next_module_id: u32,
    /// Base artillery recharge by `(player, mode)` (s).
    pub(crate) artillery_cd: BTreeMap<(PlayerId, BaseArtilleryMode), f32>,
    /// Smoke shells of base artillery smoke missions still in the air.
    pub(crate) pending_smoke: Vec<PendingSmokeShell>,
    /// Buildings standing as wrecked husks: their rebuild takes [`SimWorld::husk_rebuild_secs`]
    /// and ends at full health, unlike a first construction.
    pub(crate) wrecked: BTreeSet<BuildingId>,
    /// BUG-238 (M66): base 25-pounder rounds in the air, by grenade id.
    #[serde(default)]
    pub(crate) base_shells: BTreeMap<u32, BaseShellKind>,
    /// The base round now bursting, while its blast is applied.
    #[serde(default)]
    pub(crate) blast_base_shell: Option<BaseShellKind>,
}

// ---------------------------------------------------------------------------------------
// Base modules
// ---------------------------------------------------------------------------------------

/// One extension of a US Forces or British base.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum BaseModuleKind {
    /// US Forces Platoon Command Post (Lieutenant), the sim's [`BuildingKind::Barracks`].
    UsfPlatoonPost,
    /// US Forces Company Command Post (Captain), [`BuildingKind::SupportDepot`].
    UsfCompanyPost,
    /// US Forces Battalion Command Post (Major), [`BuildingKind::MotorPool`].
    UsfBattalionPost,
    /// US Forces weapon racks (BAR, Bazooka).
    UsfWeaponRack,
    /// British Platoon Command Post, [`BuildingKind::Barracks`].
    BritishPlatoonPost,
    /// British Company Command Post, [`BuildingKind::MotorPool`].
    BritishCompanyPost,
    /// British Bren LMG rack (`brit_weapon_rack_bren_lmg_mp`). BUG-463 (M82): the British
    /// base stands two separate racks, this one and [`Self::BritishPiatRack`]; a squad
    /// walks to the rack of the weapon it takes.
    BritishWeaponRack,
    /// British PIAT rack (`brit_weapon_rack_piat_launcher_mp`), BUG-463 (M82).
    BritishPiatRack,
}

impl BaseModuleKind {
    pub const USF: [Self; 4] = [
        Self::UsfPlatoonPost,
        Self::UsfCompanyPost,
        Self::UsfBattalionPost,
        Self::UsfWeaponRack,
    ];
    pub const BRITISH: [Self; 4] = [
        Self::BritishPlatoonPost,
        Self::BritishCompanyPost,
        Self::BritishWeaponRack,
        Self::BritishPiatRack,
    ];

    /// The modules `faction`'s base carries.
    pub fn for_faction(faction: Faction) -> &'static [Self] {
        match faction {
            Faction::UsForces => &Self::USF,
            Faction::British => &Self::BRITISH,
            _ => &[],
        }
    }

    pub fn faction(self) -> Faction {
        match self {
            Self::UsfPlatoonPost
            | Self::UsfCompanyPost
            | Self::UsfBattalionPost
            | Self::UsfWeaponRack => Faction::UsForces,
            _ => Faction::British,
        }
    }

    /// The base research that builds the module.
    pub fn tech(self) -> BuildingTech {
        match self {
            Self::UsfPlatoonPost => BuildingTech::UsfActivatePlatoon,
            Self::UsfCompanyPost => BuildingTech::UsfActivateCompany,
            Self::UsfBattalionPost => BuildingTech::UsfActivateBattalion,
            Self::UsfWeaponRack => BuildingTech::UsfWeaponRacks,
            Self::BritishPlatoonPost => BuildingTech::BritishPlatoonPost,
            Self::BritishCompanyPost => BuildingTech::BritishCompanyPost,
            Self::BritishWeaponRack | Self::BritishPiatRack => BuildingTech::BritishWeaponRacks,
        }
    }

    /// The production building the module stands for, when it is one.
    pub fn building(self) -> Option<BuildingKind> {
        match self {
            Self::UsfPlatoonPost | Self::BritishPlatoonPost => Some(BuildingKind::Barracks),
            Self::UsfCompanyPost => Some(BuildingKind::SupportDepot),
            Self::UsfBattalionPost | Self::BritishCompanyPost => Some(BuildingKind::MotorPool),
            _ => None,
        }
    }

    /// Full health of a module that is not a production building (those use the building's).
    pub fn max_hp(self) -> f32 {
        match self {
            // `aef_weapon_rack_*` entities carry no `health_ext`: they cannot be destroyed.
            Self::UsfWeaponRack => 0.0,
            // `brit_weapon_rack_bren_lmg_mp` and `brit_weapon_rack_piat_launcher_mp`
            // `health_ext/hitpoints` 600, `delete_when_dead` false.
            Self::BritishWeaponRack | Self::BritishPiatRack => 600.0,
            k => k.building().map_or(600.0, building_max_hp),
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::UsfPlatoonPost | Self::BritishPlatoonPost => "Platoon Command Post",
            Self::UsfCompanyPost | Self::BritishCompanyPost => "Company Command Post",
            Self::UsfBattalionPost => "Battalion Command Post",
            Self::UsfWeaponRack => "Weapon Racks",
            Self::BritishWeaponRack => "Bren Weapon Rack",
            Self::BritishPiatRack => "PIAT Weapon Rack",
        }
    }

    /// Pad offset `(side, forward)` from the HQ, in the HQ's frame (forward looks out of the
    /// base), as the retail base stamps have it (BUG-522, BUG-523, M85). BUG-462 (M82): the
    /// British command posts are the HQ's two wings ([`crate::base::british_base::british_post_pad`]);
    /// BUG-470 (M83): the Bren and PIAT racks side by side in its front yard.
    pub(crate) fn pad_offset(self) -> (f32, f32) {
        match self {
            // BUG-251 (M68): the US Forces posts stand tight round the HQ, inside the
            // base's sandbag ring ([`crate::base::usf_base::USF_BASE_RING_RADIUS_M`]).
            Self::UsfPlatoonPost => crate::base::usf_base::USF_PLATOON_PAD,
            Self::UsfCompanyPost => crate::base::usf_base::USF_COMPANY_PAD,
            Self::UsfBattalionPost => crate::base::usf_base::USF_BATTALION_PAD,
            Self::UsfWeaponRack => crate::base::usf_base::USF_WEAPON_RACK_PAD,
            Self::BritishPlatoonPost | Self::BritishCompanyPost => {
                crate::base::british_base::british_post_pad(self)
            }
            Self::BritishWeaponRack => crate::base::british_base::BRITISH_BREN_RACK_PAD,
            Self::BritishPiatRack => crate::base::british_base::BRITISH_PIAT_RACK_PAD,
        }
    }

    /// How far it is turned from the front of its base (radians), as in the retail base stamps.
    pub fn pad_turn(self) -> f32 {
        match self.faction() {
            Faction::British => crate::base::british_base::british_pad_turn(self),
            _ => crate::base::usf_base::usf_pad_turn(self),
        }
    }
}

/// Where a base module stands in its life.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum BaseModuleState {
    /// A deconstructed pad: nothing bought yet.
    Pad,
    /// Bought: building itself, `progress` 0 to 1, no engineer needed.
    Constructing,
    /// Standing and working.
    Built,
    /// Destroyed to a husk (`hp` 0): it does nothing until repaired to full health.
    Wrecked,
}

/// A US Forces or British base extension on its pad beside the HQ.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BaseModule {
    pub id: u32,
    pub owner: PlayerId,
    pub team: TeamId,
    pub kind: BaseModuleKind,
    pub x: f32,
    pub z: f32,
    pub yaw: f32,
    pub state: BaseModuleState,
    /// Self-construction progress, 0 to 1.
    pub progress: f32,
    pub hp: f32,
    pub max_hp: f32,
    /// The production building raised on the pad (posts only).
    pub building_id: Option<BuildingId>,
}

impl BaseModule {
    /// Built and not wrecked: the module does its job. An indestructible module (no hit
    /// points, the US Forces racks) works once built.
    pub fn is_functional(&self) -> bool {
        self.state == BaseModuleState::Built && (self.hp > 0.0 || self.max_hp <= 0.0)
    }
}
/// Hit points engineers restore per second on a base module (per full squad).
pub const BASE_MODULE_REPAIR_HP_PER_SEC: f32 = 22.0;

/// Fallback pad offsets `(side, forward)` tried after a module's own offset.
const PAD_ALTERNATES: [(f32, f32); 10] = [
    (24.0, -6.0),
    (-24.0, -6.0),
    (20.0, -20.0),
    (-20.0, -20.0),
    (28.0, 10.0),
    (-28.0, 10.0),
    (12.0, -28.0),
    (-12.0, -28.0),
    (32.0, -14.0),
    (-32.0, -14.0),
];

impl SimWorld {
    /// Lay `pid`'s base module pads (US Forces and British only) on clear ground beside the
    /// HQ, each module on its own pad.
    pub(crate) fn lay_base_module_pads(&mut self, pid: PlayerId) {
        let Some((hx, hz, team, faction)) = self
            .players
            .get(pid as usize)
            .map(|p| (p.hq_x, p.hq_z, p.team, p.faction))
        else {
            return;
        };
        let kinds = BaseModuleKind::for_faction(faction);
        if kinds.is_empty() {
            return;
        }
        let hq_yaw = self
            .buildings
            .iter()
            .find(|b| b.owner == pid && b.kind == BuildingKind::Hq)
            .map_or_else(|| (-hx).patan2(-hz), |b| b.yaw);
        let (fx, fz) = (hq_yaw.psin(), hq_yaw.pcos());
        let (rx, rz) = (fz, -fx);
        let hw = self.playable_width * 0.47;
        let hh = self.playable_height * 0.47;
        let at = |side: f32, fwd: f32| {
            (
                (hx + rx * side + fx * fwd).clamp(-hw, hw),
                (hz + rz * side + fz * fwd).clamp(-hh, hh),
            )
        };
        let mut taken: Vec<(f32, f32)> = Vec::new();
        let mut taken_usf: Vec<(f32, f32, f32)> = Vec::new();
        for &kind in kinds {
            let footprint = kind.building().unwrap_or(BuildingKind::BaseBunker);
            // BUG-251 (M68): US Forces pads try the inner ring first, spaced by footprint.
            if faction == Faction::UsForces {
                let r = crate::base::usf_base::usf_module_radius(kind);
                let inner = std::iter::once(kind.pad_offset())
                    .chain(crate::base::usf_base::usf_inner_pad_alternates())
                    .map(|(side, fwd)| at(side, fwd))
                    .find(|&(x, z)| self.usf_pad_clear(x, z, footprint, r, &taken_usf, None));
                if let Some(site) = inner {
                    taken.push(site);
                    taken_usf.push((site.0, site.1, r));
                    let id = self.m22.next_module_id;
                    self.m22.next_module_id += 1;
                    self.base_modules.push(BaseModule {
                        id,
                        owner: pid,
                        team,
                        kind,
                        x: site.0,
                        z: site.1,
                        yaw: wrap_angle(hq_yaw + kind.pad_turn()),
                        state: BaseModuleState::Pad,
                        progress: 0.0,
                        hp: 0.0,
                        max_hp: kind.max_hp(),
                        building_id: None,
                    });
                    // BUG-524 (M85): a post stands from the start, before its officer comes.
                    if kind.building().is_some() {
                        self.nav.set_obstacle_disc(site.0, site.1, r, true);
                    }
                    continue;
                }
            }
            // BUG-462 (M82): the British posts are the HQ's wings, with the two racks between
            // them, spaced by footprint (the 13.5 m building spacing always failed there).
            if faction == Faction::British
                && let Some(site) = self.m82_british_pad_site(pid, kind, &at, &taken_usf)
            {
                taken.push(site);
                taken_usf.extend(Self::m85_post_discs(kind, site, hq_yaw));
                let id = self.m22.next_module_id;
                self.m22.next_module_id += 1;
                self.base_modules.push(BaseModule {
                    id,
                    owner: pid,
                    team,
                    kind,
                    x: site.0,
                    z: site.1,
                    yaw: wrap_angle(hq_yaw + kind.pad_turn()),
                    state: BaseModuleState::Pad,
                    progress: 0.0,
                    hp: 0.0,
                    max_hp: kind.max_hp(),
                    building_id: None,
                });
                continue;
            }
            let site = std::iter::once(kind.pad_offset())
                .chain(PAD_ALTERNATES)
                .map(|(side, fwd)| at(side, fwd))
                .find(|&(x, z)| {
                    self.can_place_building(x, z, footprint)
                        && !self.nav.is_blocked_world(x, z)
                        && taken
                            .iter()
                            .all(|&(tx, tz)| dist_sq(tx, tz, x, z) >= 13.0 * 13.0)
                })
                .unwrap_or_else(|| {
                    let (side, fwd) = kind.pad_offset();
                    at(side, fwd)
                });
            taken.push(site);
            let id = self.m22.next_module_id;
            self.m22.next_module_id += 1;
            let max_hp = kind.max_hp();
            self.base_modules.push(BaseModule {
                id,
                owner: pid,
                team,
                kind,
                x: site.0,
                z: site.1,
                yaw: wrap_angle(hq_yaw + kind.pad_turn()),
                state: BaseModuleState::Pad,
                progress: 0.0,
                hp: 0.0,
                max_hp,
                building_id: None,
            });
            if faction == Faction::UsForces && kind.building().is_some() {
                let r = crate::base::usf_base::usf_module_radius(kind);
                self.nav.set_obstacle_disc(site.0, site.1, r, true);
            }
        }
    }

    /// The pad a raised US Forces / British post of `kind` stands on, if `player_id` has one
    /// and the post fits there.
    pub(crate) fn module_pad_for_building(
        &self,
        player_id: PlayerId,
        kind: BuildingKind,
    ) -> Option<(f32, f32)> {
        let m = self
            .base_modules
            .iter()
            .find(|m| m.owner == player_id && m.kind.building() == Some(kind))?;
        let fits = if m.kind.faction() == Faction::British {
            // BUG-462 (M82): the post is a wing of the HQ, on its own pad.
            let discs = Self::m85_post_discs(m.kind, (m.x, m.z), self.base_front(player_id));
            self.m82_british_pad_clear(&discs, &[], Some(m.id))
        } else if m.kind.faction() == Faction::UsForces {
            // BUG-251 (M68): an inner-ring US pad is spaced by footprint, not 13.5 m.
            self.usf_pad_clear(
                m.x,
                m.z,
                kind,
                crate::base::usf_base::usf_module_radius(m.kind),
                &[],
                Some(m.id),
            )
        } else {
            self.can_place_building(m.x, m.z, kind)
        };
        fits.then_some((m.x, m.z))
    }

    /// Whether a destroyed `b` stays as a repairable husk instead of rubble: the HQ, and the
    /// US Forces and British command posts (base modules).
    pub(crate) fn building_leaves_husk(&self, b: &PlacedBuilding) -> bool {
        if b.kind == BuildingKind::Hq {
            return true;
        }
        let faction = self.players.get(b.owner as usize).map(|p| p.faction);
        matches!(faction, Some(Faction::UsForces | Faction::British))
            && matches!(
                b.kind,
                BuildingKind::Barracks
                    | BuildingKind::SupportDepot
                    | BuildingKind::MotorPool
                    | BuildingKind::TankDepot
            )
    }

    /// Seconds an engineer squad takes to rebuild a husk of `b` from nothing.
    pub(crate) fn husk_rebuild_secs(&self, b: &PlacedBuilding) -> f32 {
        if b.kind == BuildingKind::Hq {
            26.0
        } else {
            (b.max_hp / BASE_MODULE_REPAIR_HP_PER_SEC).max(10.0)
        }
    }

    /// Whether `player_id`'s module of `kind` works (built and not wrecked). A player without
    /// that module (another army) counts as working, so older rules still apply.
    pub fn base_module_functional(&self, player_id: PlayerId, kind: BaseModuleKind) -> bool {
        let mut mine = self
            .base_modules
            .iter()
            .filter(|m| m.owner == player_id && m.kind == kind)
            .peekable();
        if mine.peek().is_none() {
            return true;
        }
        mine.any(BaseModule::is_functional)
    }

    /// Whether the weapon racks of `player_id` stand (US Forces and British): a wrecked
    /// rack module hands out nothing until engineers repair it to full health.
    pub(crate) fn weapon_rack_module_ok(&self, player_id: PlayerId) -> bool {
        !self.base_modules.iter().any(|m| {
            m.owner == player_id
                && matches!(
                    m.kind,
                    BaseModuleKind::UsfWeaponRack
                        | BaseModuleKind::BritishWeaponRack
                        | BaseModuleKind::BritishPiatRack
                )
                && m.state == BaseModuleState::Wrecked
                // BUG-463 (M82): a wrecked British rack closes only its own weapon
                // ([`Self::british_rack_in_reach`]).
                && m.kind == BaseModuleKind::UsfWeaponRack
        })
    }

    /// Per tick: modules follow their research (self-construction), their production
    /// building, and the base artillery's pending smoke.
    pub(crate) fn step_base_modules(&mut self) {
        let mut done: Vec<(f32, f32, &'static str)> = Vec::new();
        let solid = self.m86_solid_modules();
        for i in 0..self.base_modules.len() {
            let (owner, kind, state) = {
                let m = &self.base_modules[i];
                (m.owner, m.kind, m.state)
            };
            let tech = kind.tech();
            let researched = self.has_building_tech(owner, tech);
            let progress = self
                .building_tech_progress(owner, tech)
                .map(|(left, total)| (1.0 - left / total.max(0.01)).clamp(0.0, 1.0));
            if let Some(bk) = kind.building() {
                let building = self
                    .buildings
                    .iter()
                    .find(|b| b.owner == owner && b.kind == bk)
                    .map(|b| (b.id, b.hp, b.max_hp, b.is_complete()));
                let m = &mut self.base_modules[i];
                match building {
                    Some((id, hp, max_hp, complete)) => {
                        m.building_id = Some(id);
                        m.max_hp = max_hp;
                        m.hp = hp.max(0.0);
                        m.progress = 1.0;
                        m.state = if complete && hp > 0.0 {
                            BaseModuleState::Built
                        } else {
                            BaseModuleState::Wrecked
                        };
                    }
                    None => {
                        m.building_id = None;
                        match progress {
                            Some(p) => {
                                m.state = BaseModuleState::Constructing;
                                m.progress = p;
                                m.hp = m.max_hp * p.max(0.05);
                            }
                            None if !researched => {
                                m.state = BaseModuleState::Pad;
                                m.progress = 0.0;
                                m.hp = 0.0;
                            }
                            None => {}
                        }
                    }
                }
                continue;
            }
            let m = &mut self.base_modules[i];
            match state {
                BaseModuleState::Pad | BaseModuleState::Constructing => {
                    if researched {
                        m.state = BaseModuleState::Built;
                        m.progress = 1.0;
                        m.hp = m.max_hp;
                        done.push((m.x, m.z, kind.label()));
                    } else if let Some(p) = progress {
                        m.state = BaseModuleState::Constructing;
                        m.progress = p;
                        m.hp = m.max_hp * p.max(0.05);
                    } else {
                        m.state = BaseModuleState::Pad;
                        m.progress = 0.0;
                        m.hp = 0.0;
                    }
                }
                BaseModuleState::Built | BaseModuleState::Wrecked => {}
            }
        }
        self.m86_stamp_modules(&solid);
        for (x, z, label) in done {
            self.push_ticker(
                x,
                z,
                format!("{} READY!", label.to_uppercase()),
                TickerKind::Xp,
            );
        }
        // Base artillery smoke shells land.
        let mut landed = Vec::new();
        for s in &mut self.m22.pending_smoke {
            s.secs -= SIM_DT;
            if s.secs <= 0.0 {
                landed.push(*s);
            }
        }
        self.m22.pending_smoke.retain(|s| s.secs > 0.0);
        for s in landed {
            let id = self.next_fx_id;
            self.next_fx_id += 1;
            self.smoke_clouds.push(SmokeCloud {
                id,
                x: s.x,
                z: s.z,
                radius: s.radius,
                remaining_secs: SMOKE_RUN_SMOKE_SECS,
            });
        }
        for cd in self.m22.artillery_cd.values_mut() {
            *cd = (*cd - SIM_DT).max(0.0);
        }
        self.advance_base_module_repairs();
    }

    /// Damage `module_id` (a weapon rack or the base artillery; command posts take damage as
    /// their production building). At zero health it becomes a wrecked husk.
    pub(crate) fn damage_base_module(&mut self, module_id: u32, dmg: f32) {
        if dmg <= 0.0 {
            return;
        }
        let Some(m) = self
            .base_modules
            .iter_mut()
            .find(|m| m.id == module_id && m.kind.building().is_none())
        else {
            return;
        };
        if !matches!(m.state, BaseModuleState::Built | BaseModuleState::Wrecked) || m.hp <= 0.0 {
            return;
        }
        m.hp = (m.hp - dmg).max(0.0);
        if m.hp <= 0.0 {
            m.state = BaseModuleState::Wrecked;
            let (x, z, label) = (m.x, m.z, m.kind.label());
            self.push_ticker(
                x,
                z,
                format!("{} WRECKED!", label.to_uppercase()),
                TickerKind::Critical,
            );
        }
    }

    /// A blast at `(x, z)` hurts the enemy weapon racks and base artillery inside it.
    pub(crate) fn blast_base_modules(
        &mut self,
        x: f32,
        z: f32,
        radius: f32,
        dmg: f32,
        attacker: Option<TeamId>,
    ) {
        let hits: Vec<(u32, f32)> = self
            .base_modules
            .iter()
            .filter(|m| m.kind.building().is_none() && m.hp > 0.0 && Some(m.team) != attacker)
            .filter_map(|m| {
                let reach = radius + 3.0;
                let d = dist_sq(m.x, m.z, x, z).sqrt();
                (d <= reach).then(|| (m.id, dmg * (1.0 - d / reach).clamp(0.2, 1.0) * 0.85))
            })
            .collect();
        for (id, amount) in hits {
            self.damage_base_module(id, amount);
        }
    }

    /// Nearest enemy weapon rack or base artillery a squad at `(x, z)` of `team` may shoot
    /// at within `range`: `(module id, squared distance, x, z)`.
    pub(crate) fn nearest_enemy_base_module(
        &self,
        team: TeamId,
        x: f32,
        z: f32,
        range: f32,
    ) -> Option<(u32, f32, f32, f32)> {
        self.base_modules
            .iter()
            .filter(|m| m.team != team && m.kind.building().is_none() && m.hp > 0.0)
            .filter(|m| matches!(m.state, BaseModuleState::Built | BaseModuleState::Wrecked))
            .map(|m| (m.id, dist_sq(x, z, m.x, m.z), m.x, m.z))
            .filter(|&(_, d2, mx, mz)| {
                d2 <= range * range && self.is_point_visible_to_team(team, mx, mz)
            })
            .min_by(|a, b| a.1.total_cmp(&b.1))
    }

    /// Engineers of `player_id` walk to a damaged or wrecked module and repair it.
    pub(crate) fn order_repair_base_module(
        &mut self,
        player_id: PlayerId,
        squad_id: SquadId,
        module_id: u32,
    ) {
        let Some((mx, mz, building)) = self
            .base_modules
            .iter()
            .find(|m| m.id == module_id && m.owner == player_id)
            .map(|m| (m.x, m.z, m.building_id))
        else {
            return;
        };
        // A command post is its production building: repair it the usual way.
        if let Some(bid) = building {
            self.apply_commands(
                player_id,
                &[SimCommand::ConstructBuilding {
                    squad_id,
                    building_id: bid,
                }],
            );
            return;
        }
        let Some((sx, sz, agent)) = self
            .squads
            .get(&squad_id)
            .filter(|s| {
                s.owner == player_id
                    && s.models > 0
                    && !s.retreating
                    && s.role == SquadRole::Pioneer
            })
            .map(|s| (s.x, s.z, s.nav_agent()))
        else {
            return;
        };
        let path = self.nav.find_path_for(sx, sz, mx, mz, agent);
        if let Some(sq) = self.squads.get_mut(&squad_id) {
            sq.capturing_point = None;
            sq.desired_facing = None;
            sq.waypoints = if path.is_empty() {
                vec![(mx, mz)]
            } else {
                path
            };
            sq.target_pos = sq.waypoints.first().copied();
            sq.order = OrderKind::RepairBaseModule(module_id);
        }
    }

    /// Where a squad repairing `module_id` heads, or `None` once there is nothing to repair.
    pub(crate) fn base_module_repair_site(&self, module_id: u32) -> Option<(f32, f32)> {
        self.base_modules
            .iter()
            .find(|m| m.id == module_id)
            .filter(|m| {
                matches!(m.state, BaseModuleState::Built | BaseModuleState::Wrecked)
                    && m.hp < m.max_hp - 0.5
            })
            .map(|m| (m.x, m.z))
    }

    fn advance_base_module_repairs(&mut self) {
        let repairers: Vec<(SquadId, u32, f32, f32, f32)> = self
            .squads
            .values()
            .filter_map(|sq| match sq.order {
                OrderKind::RepairBaseModule(mid) if sq.models > 0 && !sq.retreating => {
                    let ratio = (sq.models as f32 / sq.max_models.max(1) as f32).clamp(0.4, 1.5);
                    Some((sq.id, mid, ratio, sq.x, sq.z))
                }
                _ => None,
            })
            .collect();
        let mut finished = Vec::new();
        let mut busy = Vec::new();
        for (sid, mid, ratio, sx, sz) in repairers {
            let Some(m) = self.base_modules.iter_mut().find(|m| m.id == mid) else {
                finished.push((sid, None));
                continue;
            };
            if !matches!(m.state, BaseModuleState::Built | BaseModuleState::Wrecked)
                || m.hp >= m.max_hp - 0.5
            {
                finished.push((sid, None));
                continue;
            }
            if dist_sq(sx, sz, m.x, m.z) > 9.0 * 9.0 {
                continue;
            }
            busy.push(sid);
            m.hp = (m.hp + BASE_MODULE_REPAIR_HP_PER_SEC * ratio * SIM_DT).min(m.max_hp);
            if m.hp >= m.max_hp - 0.5 {
                m.hp = m.max_hp;
                let back = m.state == BaseModuleState::Wrecked;
                // A husk works again only once it is whole.
                m.state = BaseModuleState::Built;
                finished.push((sid, back.then_some((m.x, m.z, m.kind.label()))));
            }
        }
        for sid in busy {
            self.m86_note_work(sid, crate::combat::situational_modifiers::Work::Repair);
        }
        for (sid, restored) in finished {
            if let Some(sq) = self.squads.get_mut(&sid) {
                sq.order = OrderKind::None;
                sq.target_pos = None;
                sq.waypoints.clear();
            }
            if let Some((x, z, label)) = restored {
                self.push_ticker(
                    x,
                    z,
                    format!("{} REPAIRED!", label.to_uppercase()),
                    TickerKind::Xp,
                );
            }
        }
    }
}
