//! British emplacement abilities: barrages, hold fire and piercing shot.
//!
//! Retail numbers come from `AttribArchive.sga`, patch 4.0.24336.0.

use std::collections::{BTreeMap, BTreeSet};

use crate::{Faction, SimWorld};
use crate::base::forward_assembly::{FaResearch, ForwardAssemblyUpgrade};

// ---- M66 state -----------------------------------------------------------------------------

/// Milestone 66 sim state: Forward Assembly research, emplacement abilities.
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct M66State {
    /// Forward Assembly research under way, by field defense id.
    #[serde(default)]
    pub(crate) fa_research: BTreeMap<u32, FaResearch>,
    /// Forward Assembly upgrades finished, by field defense id.
    #[serde(default)]
    pub(crate) fa_done: BTreeMap<u32, ForwardAssemblyUpgrade>,
    /// Emplacement ability recharges left (s), by (field defense id, ability).
    #[serde(default)]
    pub(crate) ability_cooldowns: BTreeMap<(u32, EmplacementAbility), f32>,
    /// Emplacements told to hold their fire (`usf_hold_fire_mp`).
    #[serde(default)]
    pub(crate) hold_fire: BTreeSet<u32>,
    /// Players who switched their forward retreat point off
    /// ([`crate::SimCommand::SetForwardRetreat`]).
    #[serde(default)]
    pub(crate) forward_retreat_off: BTreeSet<crate::PlayerId>,
    /// 17-pounders with the piercing shell loaded: seconds left.
    #[serde(default)]
    pub(crate) piercing: BTreeMap<u32, f32>,
    /// Emplacement rounds in the air or waiting their turn.
    #[serde(default)]
    pub(crate) rounds: Vec<EmplacementRound>,
    /// The tick each squad's current throw wind-up began (BUG-244): a move order in that
    /// same batch does not call it off.
    #[serde(default)]
    pub(crate) throw_started: BTreeMap<crate::SquadId, u64>,
    /// Set while a wound-up kit snare fires, so the kit runs its effect.
    #[serde(skip)]
    pub(crate) releasing_snare: bool,
}

/// One emplacement round: it lands after `delay_secs`.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct EmplacementRound {
    pub defense_id: u32,
    pub owner: crate::PlayerId,
    pub team: crate::TeamId,
    pub x: f32,
    pub z: f32,
    pub delay_secs: f32,
    /// Seconds of those it spends in the air: until then it is still in the gun (M85).
    #[serde(default)]
    pub flight_secs: f32,
    pub kind: RoundKind,
    /// Where the gun stands whose shot event still has to be shown (a tank's smoke shell
    /// fired from a command, outside the tick): the next tick emits it.
    #[serde(default)]
    pub shot_from: Option<(f32, f32)>,
}

/// What an [`EmplacementRound`] does when it lands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum RoundKind {
    /// 3-inch light HE of a barrage ([`crate::indirect::mortar_pit`]), no suppression (BUG-235).
    MortarHe,
    /// 3-inch smoke.
    MortarSmoke,
    /// 40 mm suppressive round (`bofors_suppressive_barrage_round_item_mp`).
    BoforsSuppressive,
    /// A tank gun's smoke shell (Cromwell `cromwell_smoke_shell_shot_mp`, BUG-242): a
    /// smoke cloud where it lands.
    TankSmoke,
    /// The 10 lb shell of a mortar pit's heavy barrage (M74).
    MortarHeavyHe,
    /// A mortar pit's auto-fire shell (M74): no barrage, so no artillery zone warns of it.
    MortarAutoHe,
    /// A white phosphorus shell of a pit's barrage (#54): it burns and smokes, with no blast.
    MortarPhosphorus,
}

/// One emplacement round in the air, for what draws and hears it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EmplacementRoundInFlight {
    pub defense_id: u32,
    pub owner: crate::PlayerId,
    pub team: crate::TeamId,
    pub kind: RoundKind,
    /// The emplacement it left, while that still stands.
    pub from: Option<(f32, f32)>,
    /// Where it lands.
    pub at: (f32, f32),
    /// Seconds until it lands.
    pub secs_left: f32,
    /// Seconds it spends in the air in all.
    pub flight_secs: f32,
}

// ---- BUG-239 / 248: emplacement abilities ---------------------------------------------------

/// `brit_17_pounder_piercing_shell_ability_mp`: 60 munitions, 34 s, 90 s recharge. The
/// piercing round (`17_pounder_piercing_shot_mp`) deals its retail 320.
pub const PIERCING_SHOT_DAMAGE: f32 = 320.0;
/// Its weapon file.
pub const PIERCING_ROUND: &str = "17_pounder_piercing_shot_mp";

/// The British emplacement abilities (BUG-239, BUG-248). Brace is
/// [`crate::SimCommand::BraceEmplacement`]; hold fire is
/// [`crate::SimCommand::ToggleEmplacementHoldFire`].
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, serde::Serialize, serde::Deserialize,
)]
pub enum EmplacementAbility {
    /// Mortar pit `brit_3_inch_mortar_emplacement_barrage_mp`: 3 shells per tube, range
    /// 120 m, 20 s recharge, free.
    MortarBarrage,
    /// Mortar pit `brit_3_inch_mortar_emplacement_barrage_heavy_twin_mp`: 4 shells per
    /// tube, range 150 m, 100 s recharge, free, with Anvil or Hammer chosen (BUG-511).
    MortarHeavyBarrage,
    /// Mortar pit `brit_3_inch_mortar_emplacement_smoke_barrage_mp`: a creeping barrage of
    /// 5 smoke rounds along a 20 x 8 m box, range 150 m, 40 s recharge.
    MortarSmokeBarrage,
    /// Bofors `bofors_suppressive_barrage_ability_mp`: 25 rounds in a 2-10 m reticule,
    /// range 80 m, 80 s recharge.
    BoforsSuppressionBarrage,
    /// 17-pounder `brit_17_pounder_piercing_shell_ability_mp`: 60 munitions; 34 s of
    /// piercing rounds, 90 s recharge.
    PiercingShot,
    /// Mortar pit `brit_3_inch_mortar_emplacement_barrage_white_phos_{single,twin}_mp` (#54):
    /// for the owner of the commander passive Improved Fortification.
    MortarPhosphorusBarrage,
}

/// What render shows on an emplacement ability card.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EmplacementAbilityView {
    pub ability: EmplacementAbility,
    pub cost_mun: f32,
    pub range_m: f32,
    pub recharge_secs: f32,
    /// Seconds of recharge left (0 = ready).
    pub cooldown_secs: f32,
    /// Seconds the effect still runs (piercing rounds loaded).
    pub active_secs: f32,
    /// Whether it needs a ground target.
    pub targeted: bool,
}

impl EmplacementAbility {
    /// The field defense that carries it.
    pub fn emplacement(self) -> crate::FieldDefenseKind {
        use crate::FieldDefenseKind as K;
        match self {
            Self::MortarBarrage
            | Self::MortarHeavyBarrage
            | Self::MortarSmokeBarrage
            | Self::MortarPhosphorusBarrage => K::MortarPit,
            Self::BoforsSuppressionBarrage => K::Bofors,
            Self::PiercingShot => K::SeventeenPounder,
        }
    }

    /// The ability as the retail kits list it, for a pit with both mortars manned. One mortar
    /// has the same text, price, reach and recharge.
    pub fn retail_spec(self) -> Option<&'static crate::squad_kits::RetailAbilitySpec> {
        let (_, stem) = self.retail_barrage(2)?;
        crate::squad_kits::offline_ability_static(stem)
    }

    /// Retail `(munitions, range m, recharge s)`.
    pub fn terms(self) -> (f32, f32, f32) {
        match self {
            Self::MortarBarrage => (0.0, 120.0, 20.0),
            Self::MortarHeavyBarrage => (0.0, 150.0, 100.0),
            Self::MortarSmokeBarrage => (0.0, 150.0, 40.0),
            Self::BoforsSuppressionBarrage => (0.0, 80.0, 80.0),
            Self::PiercingShot => (60.0, 0.0, 90.0),
            Self::MortarPhosphorusBarrage => self
                .retail_spec()
                .map_or((0.0, 0.0, 0.0), |s| (s.cost_mun, s.range_max, s.recharge_secs)),
        }
    }

    pub fn targeted(self) -> bool {
        self != Self::PiercingShot
    }

    /// The abilities of an emplacement kind, in card order.
    pub fn for_kind(kind: crate::FieldDefenseKind) -> &'static [EmplacementAbility] {
        use crate::FieldDefenseKind as K;
        match kind {
            K::MortarPit => &[
                Self::MortarBarrage,
                Self::MortarHeavyBarrage,
                Self::MortarSmokeBarrage,
                Self::MortarPhosphorusBarrage,
            ],
            K::Bofors => &[Self::BoforsSuppressionBarrage],
            K::SeventeenPounder => &[Self::PiercingShot],
            _ => &[],
        }
    }
}

impl SimWorld {
    /// The abilities of British emplacement `defense_id`, with their recharge (BUG-239/248).
    pub fn emplacement_abilities(&self, defense_id: u32) -> Vec<EmplacementAbilityView> {
        let Some(d) = self
            .field_defenses
            .iter()
            .find(|d| d.id == defense_id && !d.destroyed)
        else {
            return Vec::new();
        };
        if d.faction != Faction::British {
            return Vec::new();
        }
        EmplacementAbility::for_kind(d.kind)
            .iter()
            .filter(|a| self.emplacement_ability_unlocked(d.owner, **a))
            .map(|&a| {
                let (cost_mun, range_m, recharge_secs) = a.terms();
                EmplacementAbilityView {
                    ability: a,
                    cost_mun,
                    range_m,
                    recharge_secs,
                    cooldown_secs: self
                        .m66
                        .ability_cooldowns
                        .get(&(defense_id, a))
                        .copied()
                        .unwrap_or(0.0),
                    active_secs: if a == EmplacementAbility::PiercingShot {
                        self.m66.piercing.get(&defense_id).copied().unwrap_or(0.0)
                    } else {
                        0.0
                    },
                    targeted: a.targeted(),
                }
            })
            .collect()
    }

    /// Whether `player_id` may use `ability` yet: the pit's 10 lb shells come with
    /// `company_anvil_mp` or `company_hammer_mp` (M85, BUG-511), its white phosphorus with the
    /// commander passive `improved_fortifcation` (retail's spelling; the player's, whether or
    /// not this pit was hardened with it).
    fn emplacement_ability_unlocked(
        &self,
        player_id: crate::PlayerId,
        ability: EmplacementAbility,
    ) -> bool {
        use crate::BuildingTech as T;
        match ability {
            EmplacementAbility::MortarHeavyBarrage => {
                self.has_building_tech(player_id, T::BritishAnvilSpec)
                    || self.has_building_tech(player_id, T::BritishHammerSpec)
            }
            EmplacementAbility::MortarPhosphorusBarrage => self.has_doctrine_unlock(
                player_id,
                crate::doctrine::DoctrineUnlock::ImprovedFortification,
            ),
            _ => true,
        }
    }

    /// The rounds of pits and Bofors guns that have left the gun and not landed yet. What is
    /// still waiting its turn in the tube is nobody's to know.
    pub fn emplacement_rounds_in_flight(
        &self,
    ) -> impl Iterator<Item = EmplacementRoundInFlight> + '_ {
        self.m66.rounds.iter().filter_map(|r| {
            // A tank's smoke shell carries its squad's number, not an emplacement's.
            if r.kind == RoundKind::TankSmoke || r.delay_secs > r.flight_secs {
                return None;
            }
            let gun = self.field_defenses.iter().find(|d| d.id == r.defense_id);
            Some(EmplacementRoundInFlight {
                defense_id: r.defense_id,
                owner: r.owner,
                team: r.team,
                kind: r.kind,
                from: gun.map(|d| (d.x, d.z)),
                at: (r.x, r.z),
                secs_left: r.delay_secs,
                flight_secs: r.flight_secs,
            })
        })
    }

    /// Whether emplacement `defense_id` is busy with a barrage.
    pub(crate) fn emplacement_barraging(&self, defense_id: u32) -> bool {
        (self.m66.rounds.iter())
            .any(|r| r.defense_id == defense_id && r.kind != RoundKind::MortarAutoHe)
    }

    /// Whether emplacement `defense_id` holds its fire.
    pub fn emplacement_hold_fire(&self, defense_id: u32) -> bool {
        self.m66.hold_fire.contains(&defense_id)
    }

    /// Seconds of piercing rounds the 17-pounder `defense_id` has left.
    pub fn piercing_shot_secs(&self, defense_id: u32) -> f32 {
        self.m66.piercing.get(&defense_id).copied().unwrap_or(0.0)
    }

    /// Toggle hold fire on a British Bofors, 17-pounder or mortar pit.
    pub(crate) fn toggle_emplacement_hold_fire(
        &mut self,
        player_id: crate::PlayerId,
        defense_id: u32,
    ) -> bool {
        use crate::FieldDefenseKind as K;
        let ok = self.field_defenses.iter().any(|d| {
            d.id == defense_id
                && d.owner == player_id
                && !d.destroyed
                && d.faction == Faction::British
                && matches!(d.kind, K::Bofors | K::SeventeenPounder | K::MortarPit)
        });
        if !ok {
            return false;
        }
        if !self.m66.hold_fire.remove(&defense_id) {
            self.m66.hold_fire.insert(defense_id);
        }
        true
    }

    /// Fire emplacement ability `ability` of `defense_id` at `(x, z)`. Returns whether it
    /// fired.
    pub(crate) fn use_emplacement_ability(
        &mut self,
        player_id: crate::PlayerId,
        defense_id: u32,
        ability: EmplacementAbility,
        x: f32,
        z: f32,
    ) -> bool {
        let Some((dx, dz, team)) = self
            .field_defenses
            .iter()
            .find(|d| {
                d.id == defense_id
                    && d.owner == player_id
                    && !d.destroyed
                    && d.hp > 0.0
                    && d.build_progress >= 0.999
                    && d.faction == Faction::British
                    && d.kind == ability.emplacement()
            })
            .map(|d| (d.x, d.z, d.team))
        else {
            return false;
        };
        if self
            .m66
            .ability_cooldowns
            .get(&(defense_id, ability))
            .is_some_and(|cd| *cd > 0.0)
        {
            return false;
        }
        // A braced emplacement holds every weapon (`enable_weapon_modifier` -1).
        if self.defense_braced(defense_id) {
            return false;
        }
        if !self.emplacement_ability_unlocked(player_id, ability) {
            return false;
        }
        let (cost_mun, range, recharge) = ability.terms();
        let dist = crate::dist_sq(dx, dz, x, z).sqrt();
        if ability.targeted() && dist > range {
            return false;
        }
        // Milestone 85 (BUG-516): the barrage weapon's own minimum range.
        if ability.targeted() && dist < self.m85_emplacement_min_range(defense_id, ability) {
            self.push_ticker(x, z, "TOO CLOSE: MINIMUM RANGE", crate::TickerKind::Bounce);
            return false;
        }
        let Some(p) = self.players.get_mut(player_id as usize) else {
            return false;
        };
        if p.resources.munitions < cost_mun {
            self.note_resource_denied(player_id, 0.0, cost_mun, 0.0, 0);
            return false;
        }
        p.resources.munitions -= cost_mun;
        self.m66
            .ability_cooldowns
            .insert((defense_id, ability), recharge);
        if ability == EmplacementAbility::PiercingShot {
            self.m66.piercing.insert(defense_id, 34.0);
            self.push_ticker(dx, dz, "PIERCING SHOT", crate::TickerKind::Xp);
        } else {
            self.m85_emplacement_barrage(player_id, team, defense_id, ability, (dx, dz), (x, z));
        }
        true
    }

    fn step_emplacement_abilities(&mut self) {
        let dt = crate::SIM_DT;
        self.m66.ability_cooldowns.retain(|_, cd| {
            *cd -= dt;
            *cd > 0.0
        });
        self.m66.piercing.retain(|_, s| {
            *s -= dt;
            *s > 0.0
        });
        let alive: BTreeSet<u32> = self
            .field_defenses
            .iter()
            .filter(|d| !d.destroyed && d.hp > 0.0)
            .map(|d| d.id)
            .collect();
        self.m66.hold_fire.retain(|id| alive.contains(id));
        if self.m66.rounds.is_empty() {
            return;
        }
        // Milestone 85 (BUG-516): a round still in a gun that is destroyed or braced is never
        // fired.
        let silent: BTreeSet<u32> = (self.m66.rounds.iter())
            .map(|r| r.defense_id)
            .filter(|id| !alive.contains(id) || self.defense_braced(*id))
            .collect();
        self.m66.rounds.retain(|r| {
            r.kind == RoundKind::TankSmoke
                || r.delay_secs <= r.flight_secs
                || !silent.contains(&r.defense_id)
        });
        let guns: BTreeMap<u32, (f32, f32)> = self
            .field_defenses
            .iter()
            .map(|d| (d.id, (d.x, d.z)))
            .collect();
        // The gun's shot shows on the tick after a command fired it.
        for r in &mut self.m66.rounds {
            if let Some(from) = r.shot_from.take() {
                self.last_shots.push(crate::ShotEvent {
                    shooter_id: None,
                    hardpoint: None,
                    from,
                    to: (r.x, r.z),
                    team: r.team,
                    is_cannon: true,
                    hit: true,
                    penetrated: false,
                    is_sniper: false,
                    sniper_kill: false,
                    weapon_stem: crate::combat::weapon_stem::WeaponStem::EMPTY,
                });
            }
        }
        let mut landed = Vec::new();
        let mut i = 0;
        while i < self.m66.rounds.len() {
            let r = &mut self.m66.rounds[i];
            let in_gun = r.delay_secs > r.flight_secs;
            r.delay_secs -= dt;
            if in_gun
                && r.delay_secs <= r.flight_secs
                && let Some(&from) = guns.get(&r.defense_id)
            {
                self.last_shots.push(crate::ShotEvent {
                    shooter_id: None,
                    hardpoint: None,
                    from,
                    to: (r.x, r.z),
                    team: r.team,
                    is_cannon: true,
                    hit: true,
                    penetrated: true,
                    is_sniper: false,
                    sniper_kill: false,
                    weapon_stem: crate::combat::weapon_stem::WeaponStem::EMPTY,
                });
            }
            if self.m66.rounds[i].delay_secs <= 0.0 {
                landed.push(self.m66.rounds.remove(i));
            } else {
                i += 1;
            }
        }
        for r in landed {
            match r.kind {
                RoundKind::MortarHe
                | RoundKind::MortarHeavyHe
                | RoundKind::MortarAutoHe
                | RoundKind::BoforsSuppressive => self.m85_land_emplacement_shell(&r),
                RoundKind::MortarPhosphorus => self.land_pit_phosphorus(&r),
                RoundKind::MortarSmoke | RoundKind::TankSmoke => {
                    let (radius, secs) = if r.kind == RoundKind::TankSmoke {
                        (crate::SMOKE_ZONE_RADIUS, crate::SMOKE_ZONE_SECS)
                    } else {
                        (
                            crate::commanders::offmap_screens::SMOKE_ROUND_RADIUS_M,
                            crate::commanders::offmap_screens::OFFMAP_SMOKE_SECS,
                        )
                    };
                    let id = self.next_fx_id;
                    self.next_fx_id += 1;
                    self.smoke_clouds.push(crate::SmokeCloud {
                        id,
                        x: r.x,
                        z: r.z,
                        radius,
                        remaining_secs: secs,
                    });
                }
            }
        }
    }

    /// Damage a 17-pounder shot deals: the retail piercing round while loaded.
    pub(crate) fn seventeen_pounder_damage(&self, defense_id: u32, base: f32) -> f32 {
        if self.m66.piercing.get(&defense_id).is_some_and(|s| *s > 0.0) {
            PIERCING_SHOT_DAMAGE.max(base)
        } else {
            base
        }
    }

    /// Whether the 17-pounder fires through what stands in its way: with the piercing round
    /// loaded, whose file says `ignore_shot_blocking` and `piercing` ("smashing through most
    /// obstacles").
    pub(crate) fn seventeen_pounder_pierces(&self, defense_id: u32) -> bool {
        self.piercing_shot_secs(defense_id) > 0.0
            && self
                .stats
                .slot_weapon(PIERCING_ROUND)
                .and_then(|w| w.handling)
                .is_some_and(|h| h.ignore_shot_blocking && h.piercing)
    }

    /// Per tick (before combat): Forward Assembly research, emplacement abilities, AT
    /// snares that finish their wind-up.
    pub(crate) fn step_m66(&mut self) {
        self.step_forward_assembly_research();
        self.step_emplacement_abilities();
        self.step_pending_snares();
    }

    /// Words of the M66 state for [`SimWorld::state_hash`].
    pub(crate) fn m66_hash_words(&self) -> Vec<u64> {
        let mut out = Vec::new();
        for (id, r) in &self.m66.fa_research {
            out.push(
                u64::from(*id)
                    ^ (u64::from(r.remaining_secs.to_bits()) << 24)
                    ^ 0x6601_0000_0000_0000,
            );
        }
        for (id, u) in &self.m66.fa_done {
            out.push(u64::from(*id) ^ ((*u as u64) << 40) ^ 0x6602_0000_0000_0000);
        }
        for ((id, a), cd) in &self.m66.ability_cooldowns {
            out.push(
                u64::from(*id)
                    ^ ((*a as u64) << 32)
                    ^ (u64::from(cd.to_bits()) << 8)
                    ^ 0x6603_0000_0000_0000,
            );
        }
        for id in &self.m66.hold_fire {
            out.push(u64::from(*id) ^ 0x6604_0000_0000_0000);
        }
        for pid in &self.m66.forward_retreat_off {
            out.push(u64::from(*pid) ^ 0x660A_0000_0000_0000);
        }
        for (id, s) in &self.m66.piercing {
            out.push(u64::from(*id) ^ (u64::from(s.to_bits()) << 16) ^ 0x6605_0000_0000_0000);
        }
        for (id, t) in &self.m66.throw_started {
            out.push(u64::from(*id) ^ (*t << 24) ^ 0x6607_0000_0000_0000);
        }
        for sq in self.squads.values() {
            if let Some(p) = &sq.pending_snare {
                out.push(
                    u64::from(sq.id)
                        ^ (u64::from(p.windup_remaining.to_bits()) << 24)
                        ^ 0x6608_0000_0000_0000,
                );
            }
        }
        for r in &self.m66.rounds {
            out.push(
                u64::from(r.defense_id)
                    ^ (u64::from(r.x.to_bits()) << 8)
                    ^ (u64::from(r.z.to_bits()) << 24)
                    ^ (u64::from(r.delay_secs.to_bits()) << 32)
                    ^ ((r.kind as u64) << 56)
                    ^ 0x6606_0000_0000_0000,
            );
        }
        out
    }
}
