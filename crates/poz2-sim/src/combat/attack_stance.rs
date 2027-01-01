//! Attack stances, and when armour in reach beats the infantry an AT gun is shooting.
//!
//! * **AT guns (BUG-413).** `priority.penetration` 140 against `current_target` 8: armour
//!   in reach beats the infantry being shot.
//! * **Attack stances (BUG-414).** [`AttackStance`]: Classic (retail) holds in range. A
//!   squad follows its own stance, else its player's for its [`StanceUnitClass`], else its
//!   player's for every squad.
//! * **Close-quarters infantry (issue #73)** is a class of its own, told from the weapons in the
//!   squad's hands ([`fights_close_up`]). The class is asked for with every order, never kept:
//!   Conscripts are close-quarters infantry from the moment their PPSh-41s arrive, and follow
//!   that stance unless the player has given the squad one of its own.
//!
//! Retail numbers come from `AttribArchive.sga`, patch 4.0.24336.0.

use serde::{Deserialize, Serialize};
use crate::combat::weapon_profile::fights_close_up;
use crate::{PlayerId, SimWorld, Squad, SquadId, SquadRole};

/// BUG-414: how a squad given an attack order (or an attack-move target) closes on it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum AttackStance {
    /// Retail: fire from where it stands when the target is in range; walk into range
    /// only when it is not, and follow a target that leaves range.
    #[default]
    Classic,
    /// Close to the weapon's best (mid) range before firing, then hold there.
    SmartCloseIn,
    /// Classic, but never follow a target into the fog of war.
    NoFowChase,
    /// Never move for an attack: fire if in range, otherwise hold.
    StandGround,
}

impl AttackStance {
    pub const ALL: [AttackStance; 4] = [
        AttackStance::Classic,
        AttackStance::SmartCloseIn,
        AttackStance::NoFowChase,
        AttackStance::StandGround,
    ];

    /// Short label for the UI.
    pub fn label(self) -> &'static str {
        match self {
            AttackStance::Classic => "Classic",
            AttackStance::SmartCloseIn => "Smart close-in",
            AttackStance::NoFowChase => "No fog chase",
            AttackStance::StandGround => "Stand ground",
        }
    }
}

/// The kinds of unit a player can give a default attack stance of their own
/// ([`crate::SimCommand::SetClassAttackStance`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum StanceUnitClass {
    /// Everyone on foot without a crewed weapon who is not [`Self::CloseInfantry`]: rifles,
    /// light machine guns, snipers.
    Infantry,
    /// Machine guns, mortars, AT guns, infantry guns and pack howitzers.
    TeamWeapon,
    /// Armoured cars, half-tracks, trucks and light tanks.
    LightVehicle,
    /// Medium and heavy tanks, flame tanks and assault guns made for soft targets.
    Tank,
    /// Tank destroyers and the assault guns that fight as them (SU-76M, StuG III G).
    TankDestroyer,
    /// Rocket artillery, self-propelled and emplaced howitzers, mortar half-tracks.
    IndirectFire,
    /// Infantry armed for close quarters: submachine guns, assault rifles that fade like them,
    /// flamethrowers ([`fights_close_up`]). Without a stance for it, it follows [`Self::Infantry`]'s.
    CloseInfantry,
}

/// Emplaced howitzers and rocket launchers whose crews fight as mortar teams in the sim.
const ARTILLERY_PIECES: &[&str] = &["howitzer_105mm", "203mm", "152mm_ml", "land_mattress", "land mattress"];
/// Self-propelled guns that lob their shells.
const SELF_PROPELLED_ARTILLERY: &[&str] = &["priest", "sexton", "m8a1", "hmc"];
/// Hulls that carry the tank destroyer or StuG name but not the gun, and the Panther, a
/// medium tank with the tank destroyers' role.
const TANKS_BY_NAME: &[&str] = &["panther", "stug_iii_e", "stug iii ausf. e"];
const TANK_DESTROYERS: &[&str] = &["su-76", "stug", "jagdpanzer", "firefly", "m10"];
/// Light vehicles with the tanks' or assault guns' role.
const LIGHT_VEHICLES: &[&str] =
    &["t-70", "t70", "stuart", "luchs", "aec", "greyhound", "sdkfz221", "goliath", "glider"];

impl StanceUnitClass {
    /// In the order Options lists them.
    pub const ALL: [StanceUnitClass; 7] = [
        StanceUnitClass::Infantry,
        StanceUnitClass::CloseInfantry,
        StanceUnitClass::TeamWeapon,
        StanceUnitClass::LightVehicle,
        StanceUnitClass::Tank,
        StanceUnitClass::TankDestroyer,
        StanceUnitClass::IndirectFire,
    ];

    /// Short label for the UI.
    pub fn label(self) -> &'static str {
        match self {
            StanceUnitClass::Infantry => "Standard infantry",
            StanceUnitClass::CloseInfantry => "SMG / CQC infantry",
            StanceUnitClass::TeamWeapon => "Team weapons",
            StanceUnitClass::LightVehicle => "Light vehicles",
            StanceUnitClass::Tank => "Tanks",
            StanceUnitClass::TankDestroyer => "Tank destroyers",
            StanceUnitClass::IndirectFire => "Indirect fire",
        }
    }

    /// The class of `sq` as it is armed now. Its role decides, but for the units whose role is a stand-in (a
    /// Panther has the tank destroyers', a Jagdpanzer the assault guns', a T-70 the tanks').
    pub fn of_squad(sq: &Squad) -> StanceUnitClass {
        let name = if sq.retail_squad.is_empty() { &sq.display_name } else { &sq.retail_squad };
        let name = name.to_ascii_lowercase();
        let named = |keys: &[&str]| keys.iter().any(|k| name.contains(k));
        match sq.role {
            SquadRole::Pioneer
            | SquadRole::LineInfantry
            | SquadRole::EliteInfantry
            | SquadRole::Sniper => {
                if fights_close_up(sq) { StanceUnitClass::CloseInfantry } else { StanceUnitClass::Infantry }
            }
            SquadRole::MachineGun | SquadRole::AtGun | SquadRole::Mortar => {
                if named(ARTILLERY_PIECES) {
                    StanceUnitClass::IndirectFire
                } else {
                    StanceUnitClass::TeamWeapon
                }
            }
            SquadRole::RocketArtillery => StanceUnitClass::IndirectFire,
            _ if sq.weapon.is_mortar || named(SELF_PROPELLED_ARTILLERY) => {
                StanceUnitClass::IndirectFire
            }
            SquadRole::ScoutVehicle | SquadRole::Halftrack => StanceUnitClass::LightVehicle,
            _ if named(LIGHT_VEHICLES) => StanceUnitClass::LightVehicle,
            // The flame Hetzer is a tank destroyer only by its hull.
            _ if named(TANKS_BY_NAME) || sq.weapon.weapon_stem.contains("flamethrower") => {
                StanceUnitClass::Tank
            }
            SquadRole::TankDestroyer => StanceUnitClass::TankDestroyer,
            _ if named(TANK_DESTROYERS) => StanceUnitClass::TankDestroyer,
            SquadRole::LightTank | SquadRole::AssaultGun => StanceUnitClass::Tank,
        }
    }
}

/// BUG-413: whether `attacker`'s focus on a non-vehicle gives way to a vehicle in reach.
/// Only AT guns with Prioritize Vehicles on: retail AT gun weapons weight
/// `priority.penetration` 140 against `priority.current_target` 8, so armour in reach
/// beats the squad already being shot.
pub fn at_focus_yields_to_vehicles(attacker: &Squad, vehicles_only: bool) -> bool {
    vehicles_only && attacker.role == crate::SquadRole::AtGun
}

impl Squad {
    /// Whether its player gave this squad an attack stance by hand. No weapon it picks up or is
    /// issued changes that one; handing it back to the defaults does
    /// ([`crate::SimCommand::SetSquadAttackStance`] without a stance).
    pub fn stance_manually_overridden(&self) -> bool {
        self.attack_stance.is_some()
    }
}

impl SimWorld {
    /// BUG-414: `squad_id`'s own attack stance (`None`: its player's).
    pub(crate) fn set_squad_attack_stance(
        &mut self,
        player_id: PlayerId,
        squad_id: SquadId,
        stance: Option<AttackStance>,
    ) {
        if let Some(sq) = self
            .squads
            .get_mut(&squad_id)
            .filter(|s| s.owner == player_id)
        {
            sq.attack_stance = stance;
        }
    }

    /// `player_id`'s attack stance for one class of unit; `None` makes the class follow the
    /// player's stance for every squad.
    pub(crate) fn set_class_attack_stance(
        &mut self,
        player_id: PlayerId,
        class: StanceUnitClass,
        stance: Option<AttackStance>,
    ) {
        if let Some(p) = self.players.get_mut(player_id as usize) {
            match stance {
                Some(stance) => p.class_attack_stances.insert(class, stance),
                None => p.class_attack_stances.remove(&class),
            };
        }
    }

    /// Whether `squad_id` was given an attack stance of its own.
    pub fn squad_has_explicit_stance(&self, squad_id: SquadId) -> bool {
        self.squads.get(&squad_id).is_some_and(Squad::stance_manually_overridden)
    }

    /// The attack stance `player_id`'s units of `class` follow unless a squad has its own:
    /// the player's for that class (close-quarters infantry without one: for infantry), else the
    /// player's for every squad.
    pub fn effective_class_attack_stance(
        &self,
        player_id: PlayerId,
        class: StanceUnitClass,
    ) -> AttackStance {
        self.players.get(player_id as usize).map_or_else(AttackStance::default, |p| {
            let of = |class| p.class_attack_stances.get(&class).copied();
            let wider = || of(StanceUnitClass::Infantry).filter(|_| class == StanceUnitClass::CloseInfantry);
            of(class).or_else(wider).unwrap_or(p.attack_stance)
        })
    }

    /// BUG-414: the attack stance `squad_id` follows: its own, else its player's for its
    /// class ([`StanceUnitClass::of_squad`]), else its player's.
    pub fn effective_attack_stance(&self, squad_id: SquadId) -> AttackStance {
        let Some(sq) = self.squads.get(&squad_id) else {
            return AttackStance::default();
        };
        sq.attack_stance.unwrap_or_else(|| {
            self.effective_class_attack_stance(sq.owner, StanceUnitClass::of_squad(sq))
        })
    }
}

/// BUG-414: share of its full range a Classic squad walks to when its target is out of
/// range (just inside, so the target drifting a step does not restart the walk).
pub const CLASSIC_RANGE_FRACTION: f32 = 0.97;

/// BUG-414: `(distance, engage range, target x, target z, target seen)` of an attack order
/// as `stance` plays it: `(distance, engage, x, z)`, the squad holding while
/// `distance <= engage`. Stand ground never moves; no-fog-chase holds while the target
/// is hidden.
pub fn stance_gap(stance: AttackStance, gap: (f32, f32, f32, f32, bool)) -> (f32, f32, f32, f32) {
    let (dist, engage, x, z, seen) = gap;
    let engage = match stance {
        AttackStance::StandGround => f32::INFINITY,
        AttackStance::NoFowChase if !seen => f32::INFINITY,
        _ => engage,
    };
    (dist, engage, x, z)
}
