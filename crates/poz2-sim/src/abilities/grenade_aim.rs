//! Where a grenade is thrown from, whom it is aimed at and the timers thrown abilities share.
//!
//! * **Thrown abilities (BUG-410).** Grenades and smoke leave the hand of the soldier
//!   nearest the target after the weapon's wind-up; a suppressed squad's reach is cut by
//!   `ability_max_range_modifier` 0.67; abilities with one `shared_timer` recharge together.
//!
//! Retail numbers come from `AttribArchive.sga`, patch 4.0.24336.0.

use poz2_map::portable_math::PortableMath;
use crate::abilities::squad_kit_barrages::{is_primary_barrage, primary_barrage};
use crate::abilities::squad_kit_actions::payload_archetypes;
use crate::squad_kits::{AbilityArchetype, RetailAbilitySpec, RetailSquadKit};
use crate::{dist_sq, Faction, SimWorld, Squad, SquadId};

// =======================================================================================
// BUG-173: a grenade thrown at a squad lands on a man
// =======================================================================================

/// A grenade aimed within this of an enemy soldier the thrower's team can see lands on
/// him (m). A retail squad's position is one of its members, so a grenade thrown "at the
/// squad" always lands among its men; the sim's squad position is the middle of a line
/// with 1.9 m between files, where nobody stands, and the rifle grenade's full-damage
/// band is 0.75 m (`grenadier_kar_98k_rifle_grenade_mp`: damage 80, radius 3, distance
/// 0.75 / 1.5 / 2.25, damage 1 / 0.75 / 0.25).
pub const GRENADE_AIM_SNAP_M: f32 = 1.6;

impl SimWorld {
    /// Where a grenade `squad_id` throws at `(x, z)` is really aimed: the nearest enemy
    /// soldier on foot within [`GRENADE_AIM_SNAP_M`] that the thrower's team sees, else the
    /// point itself.
    pub fn m60_grenade_aim(&self, squad_id: SquadId, x: f32, z: f32) -> (f32, f32) {
        let Some(team) = self.squads.get(&squad_id).map(|s| s.team) else {
            return (x, z);
        };
        let mut best: Option<(f32, (f32, f32))> = None;
        for s in self.squads.values() {
            if s.team == team
                || s.models == 0
                || s.role.is_vehicle()
                || s.garrisoned_in.is_some()
                || s.boarded_in.is_some()
            {
                continue;
            }
            if dist_sq(s.x, s.z, x, z) > 15.0 * 15.0 {
                continue;
            }
            for o in s.slot_offsets.iter().take(s.models as usize) {
                let man = (s.x + o.0, s.z + o.1);
                let d2 = dist_sq(man.0, man.1, x, z);
                if d2 <= GRENADE_AIM_SNAP_M * GRENADE_AIM_SNAP_M
                    && best.is_none_or(|b| d2 < b.0)
                    && self.is_point_revealed_to_team(team, man.0, man.1)
                {
                    best = Some((d2, man));
                }
            }
        }
        best.map_or((x, z), |b| b.1)
    }
}

/// BUG-410: where a thrown grenade or smoke leaves the hand: the soldier of `sq` nearest
/// the target (the squad centre with no soldier placed).
pub fn throw_origin(sq: &Squad, tx: f32, tz: f32) -> (f32, f32) {
    (0..sq.models as usize)
        .map(|i| crate::model_world_pos(sq, i))
        .min_by(|a, b| {
            crate::dist_sq(a.0, a.1, tx, tz).total_cmp(&crate::dist_sq(b.0, b.1, tx, tz))
        })
        .unwrap_or((sq.x, sq.z))
}

/// Retail `aim/fire_aim_time` of every thrown grenade, satchel, Molotov and rifle grenade
/// (s): the soldier steadies himself between readying the grenade (`ready_aim_time`) and
/// the swing (`fire/wind_up`), the two parts the wind-up constants and
/// [`crate::squad_kits::RetailAbilitySpec::windup_secs`] add up.
pub const THROW_FIRE_AIM_SECS: f32 = 0.125;

impl Squad {
    /// Turn to throw something at `target`; returns the seconds that pass before the swing
    /// can begin: the turn at a soldier's rate (a vehicle's crew throws from its hatch and a
    /// garrison from its window without one), then [`THROW_FIRE_AIM_SECS`].
    pub(crate) fn turn_to_throw(&mut self, target: (f32, f32)) -> f32 {
        let yaw = (target.0 - self.x).patan2(target.1 - self.z);
        let turn = if self.role.is_vehicle() || self.garrisoned_in.is_some() || self.boarded_in.is_some() {
            0.0
        } else {
            crate::wrap_angle(yaw - self.facing_yaw).abs()
                / crate::movement::infantry_flow::INFANTRY_TURN_RAD_PER_SEC
        };
        crate::vehicles::vehicle_facing::face_or_turn(self, yaw);
        turn + THROW_FIRE_AIM_SECS
    }

    /// Begin a throw at `target`: the squad stops, a man turns, aims and swings for
    /// `windup_secs`, and only then does the grenade leave his hand
    /// (`SimWorld::step_pending_throws`). Nothing flies on the tick of the order.
    pub(crate) fn wind_up_throw(
        &mut self,
        target: (f32, f32),
        windup_secs: f32,
        payload: crate::GrenadePayload,
        fuse_secs: f32,
    ) {
        let total = self.turn_to_throw(target) + windup_secs.max(0.0);
        self.throw_windup_total = total;
        self.pending_throw = Some(crate::PendingThrow {
            target_x: target.0,
            target_z: target.1,
            windup_remaining: total,
            payload,
            fuse_secs,
        });
    }
}

/// BUG-410: retail infantry `suppressed_activate_actions` cut ability reach by
/// `ability_max_range_modifier` 0.67 while suppressed or pinned.
pub const SUPPRESSED_ABILITY_RANGE_MULT: f32 = 0.67;

/// BUG-410: the multiplier on a thrown or targeted ability's reach for `sq` now.
pub fn suppressed_range_mult(sq: &Squad) -> f32 {
    if sq.role.is_infantry() && !sq.role.is_team_weapon() && sq.is_suppressed() {
        SUPPRESSED_ABILITY_RANGE_MULT
    } else {
        1.0
    }
}

/// What a [`crate::SimCommand::ThrowGrenade`] order has a squad throw.
#[derive(Debug, Clone, Copy)]
pub(crate) struct GrenadeInHand {
    /// The squad's own grenade; `None`: a Soviet frag, or the army's (the Molotov).
    pub own: Option<crate::SquadGrenade>,
    pub soviet_frag: bool,
    pub munitions: f32,
    pub recharge_secs: f32,
    /// How far it reaches right now (m), less while the squad is suppressed.
    pub range: f32,
    /// Nearer than this (m) a rifle grenade is refused.
    pub min: f32,
}

impl SimWorld {
    /// The grenade squad `id` of `player` throws, ready or not.
    pub(crate) fn grenade_in_hand(
        &self,
        player: crate::PlayerId,
        id: SquadId,
    ) -> Option<GrenadeInHand> {
        use crate::BulletinStat as B;
        let sq = self.squads.get(&id)?;
        let army = self.players.get(player as usize)?.faction;
        // Guards (PTRS) and Shock Troops throw a frag grenade, not the Conscript Molotov,
        // and need no HQ research for it.
        let soviet_frag = crate::soviet_line_throws_frag(army, sq.role, &sq.display_name);
        let own = if soviet_frag {
            None
        } else {
            crate::base_tech::commander_grenade(sq).or_else(|| crate::squad_grenade(army, sq.role))
        };
        let (munitions, recharge_secs, base_range, range_mult) = if let Some(g) = own {
            // The US Riflemen Mk 2 reads its retail ability's bulletin modifiers.
            match crate::retail_squad_grenade_ability(g.name) {
                Some(name) => {
                    let mult = |stat| self.bulletin_target_mult(player, name, stat);
                    (
                        g.cost_mun * mult(B::AbilityMunitionCost),
                        g.recharge_secs * mult(B::AbilityRecharge),
                        g.range,
                        mult(B::AbilityRange),
                    )
                }
                None => (g.cost_mun, g.recharge_secs, g.range, 1.0),
            }
        } else if soviet_frag {
            (
                crate::SOVIET_FRAG_GRENADE_MUN,
                crate::SOVIET_FRAG_GRENADE_RECHARGE_SECS,
                crate::SOVIET_FRAG_GRENADE_RANGE,
                1.0,
            )
        } else {
            let ab = self.stats.grenade_for_faction(army);
            let mult = |stat| self.bulletin_target_mult(player, &ab.id, stat);
            (
                ab.cost_mun * mult(B::AbilityMunitionCost),
                ab.recharge_secs * mult(B::AbilityRecharge),
                ab.range,
                mult(B::AbilityRange),
            )
        };
        let cheaper = self.has_bulletin(player, crate::IntelBulletinId::GrenadeMunitions);
        // Every grenade keeps its retail range (Milestone 35: stat-driven grenades used to be
        // stretched to at least 22 m). The Conscript Molotov is thrown by
        // `molotov_cocktail_weapon_mp`, whose `range/max` 15 m is shorter than its ability's
        // 20 m: the weapon's reach is the throw.
        let molotov = own.is_none() && !soviet_frag && army == Faction::Soviet;
        let base_range = if molotov {
            base_range.min(crate::MOLOTOV_THROW_RANGE_M)
        } else {
            base_range
        };
        let rifle = own.filter(|g| g.payload == crate::GrenadePayload::RifleGrenade);
        Some(GrenadeInHand {
            own,
            soviet_frag,
            munitions: if cheaper { munitions * 0.85 } else { munitions },
            recharge_secs,
            // BUG-410: retail `ability_max_range_modifier` 0.67 while suppressed.
            range: base_range * range_mult * suppressed_range_mult(sq),
            min: rifle.map_or(0.0, |g| crate::combat::minimum_range::legacy_rifle_grenade_min_range(g.name)),
        })
    }

    /// Whether squad `id` may throw `hand` now: its research done, its recharge over.
    pub(crate) fn grenade_ready(
        &self,
        player: crate::PlayerId,
        id: SquadId,
        hand: &GrenadeInHand,
    ) -> bool {
        use crate::{BuildingTech, FactionTech, SquadRole};
        let (Some(s), Some(p)) = (self.squads.get(&id), self.players.get(player as usize)) else {
            return false;
        };
        let line = s.role == SquadRole::LineInfantry;
        let unlocked = !line
            || match p.faction {
                // Infantry Sections throw the Mills Bomb after the HQ research.
                Faction::British => self.has_building_tech(player, BuildingTech::BritishMillsBomb),
                // US Riflemen throw the Mk 2 Frag after the Grenade Package.
                Faction::UsForces => self.has_faction_tech(player, FactionTech::UsfGrenades),
                Faction::Soviet => hand.soviet_frag || hand.own.is_some() || p.unlocked_molotov,
                Faction::Wehrmacht | Faction::Okw => true,
            };
        unlocked
            && s.owner == player
            && !s.retreating
            && !s.role.is_vehicle()
            && s.grenade_cd_secs <= 0.0
            && s.pending_throw.is_none()
    }
}

/// Whether kit ability `a` is what the plain grenade button throws.
fn thrown_by_the_grenade_button(a: &RetailAbilitySpec) -> bool {
    matches!(
        a.archetype,
        AbilityArchetype::GrenadeFrag
            | AbilityArchetype::GrenadeBundle
            | AbilityArchetype::GrenadeIncendiary
            | AbilityArchetype::RifleGrenade
            | AbilityArchetype::Satchel
    )
}

/// What a squad used when a shared recharge starts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SharedUse<'a> {
    /// The kit ability of this stem.
    Kit(&'a str),
    /// The plain grenade button, which threw this.
    Grenade(crate::GrenadePayload),
    /// The plain smoke button.
    Smoke,
    /// The plain barrage order.
    Barrage,
}

impl SimWorld {
    /// BUG-410: squad `squad_id` used an ability that recharges for `secs`. Every other
    /// ability of its `ability_bag/shared_timer` recharges at least as long, the plain
    /// grenade, smoke, snare and barrage clocks included. A timer with
    /// `shared_timer_player_wide` runs for all the player's squads.
    pub(crate) fn m75_share_cooldown(&mut self, squad_id: SquadId, used: SharedUse<'_>, secs: f32) {
        if secs <= 0.0 {
            return;
        }
        let Some(sq) = self.squads.get(&squad_id) else {
            return;
        };
        let owner = sq.owner;
        let Some(kit) = self.squad_kit(sq) else {
            return;
        };
        let source = match used {
            SharedUse::Kit(stem) => kit.ability(stem),
            SharedUse::Grenade(thrown) => self.button_grenade(sq, kit, thrown),
            SharedUse::Smoke => kit.abilities_of(AbilityArchetype::SmokeGrenade).next(),
            SharedUse::Barrage => primary_barrage(kit),
        };
        let Some((timer, wide)) = source
            .filter(|a| !a.shared_timer.is_empty())
            .map(|a| (a.shared_timer.clone(), a.shared_timer_player_wide))
        else {
            return;
        };
        let holders: Vec<SquadId> = if wide {
            self.squads
                .iter()
                .filter(|(_, s)| s.owner == owner && s.models > 0)
                .map(|(id, _)| *id)
                .collect()
        } else {
            vec![squad_id]
        };
        for id in holders {
            self.run_shared_timer(id, &timer, secs, id != squad_id);
        }
    }

    /// The kit ability the plain grenade button of `sq` stands for when it throws `thrown`: the
    /// one the order was let through for ([`SimWorld::m23_gate_command`]). A grenade only a
    /// commander brings comes first in many kits, and is locked without him.
    fn button_grenade<'a>(
        &self,
        sq: &Squad,
        kit: &'a RetailSquadKit,
        thrown: crate::GrenadePayload,
    ) -> Option<&'a RetailAbilitySpec> {
        payload_archetypes(thrown)
            .iter()
            .find_map(|&kind| kit.abilities_of(kind).find(|a| self.lock_allows_legacy(sq, a)))
    }

    /// Put every ability of `timer` that squad `id` carries on a recharge of `secs`; of
    /// `another` squad than the one that used it, only those that share it across the army.
    fn run_shared_timer(&mut self, id: SquadId, timer: &str, secs: f32, another: bool) {
        let Some(sq) = self.squads.get(&id) else {
            return;
        };
        let Some(kit) = self.squad_kit(sq) else {
            return;
        };
        let group: Vec<&RetailAbilitySpec> =
            kit.abilities
            .iter()
            .filter(|a| a.shared_timer == timer && (a.shared_timer_player_wide || !another))
            .collect();
        if group.is_empty() {
            return;
        }
        let smoke = group.iter().any(|a| a.archetype == AbilityArchetype::SmokeGrenade);
        let grenade = group.iter().any(|a| thrown_by_the_grenade_button(a));
        let snare = group.iter().any(|a| self.is_snare_ability(sq, a));
        let barrage = group.iter().any(|a| is_primary_barrage(Some(kit), a));
        let stems: Vec<String> = group.iter().map(|a| a.stem.clone()).collect();
        let state = self.m23.squads.entry(id).or_default();
        for stem in stems {
            let cd = state.ability_cooldowns.entry(stem).or_insert(0.0);
            *cd = cd.max(secs);
        }
        let Some(sq) = self.squads.get_mut(&id) else {
            return;
        };
        if smoke {
            sq.smoke_cd_secs = sq.smoke_cd_secs.max(secs);
        }
        if grenade {
            sq.grenade_cd_secs = sq.grenade_cd_secs.max(secs);
        }
        if snare {
            sq.at_grenade_cooldown_ticks =
                sq.at_grenade_cooldown_ticks.max(crate::secs_to_cooldown_ticks(secs));
        }
        if barrage && sq.barrage_cd_secs < secs {
            sq.barrage_cd_secs = secs;
            sq.barrage_cooldown_secs = secs;
            sq.barrage_max_cooldown_secs = secs;
        }
    }
}
