//! Where a grenade is thrown from, whom it is aimed at and the timers thrown abilities share.
//!
//! * **Thrown abilities (BUG-410).** Grenades and smoke leave the hand of the soldier
//!   nearest the target after the weapon's wind-up; a suppressed squad's reach is cut by
//!   `ability_max_range_modifier` 0.67; abilities with one `shared_timer` recharge together.
//!
//! Retail numbers come from `AttribArchive.sga`, patch 4.0.24336.0.

use poz2_map::portable_math::PortableMath;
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

/// BUG-410: retail ability groups that share one recharge (`ability_bag.shared_timer`),
/// by the squad that carries them: using one puts every other on the same cooldown.
pub const SHARED_ABILITY_TIMERS: &[(&str, &[&str])] = &[
    ("commando_squad_mp", &["tommy_gammon_bomb_medium_mp", "cover_smoke_grenades"]),
    ("commando_squad_piat_mp", &["tommy_gammon_bomb_medium_mp", "cover_smoke_grenades"]),
    ("commissar_commander_squad_mp", &["commissar_hold_the_line", "commissar_not_one_step_back"]),
    (
        "guards_airbourne_mp",
        &["rgd_1_smoke_grenade_airbourne_mp", "guards_airborne_throw_defensive_grenade_mp"],
    ),
    ("infiltration_commando_squad_mp", &["tommy_gammon_bomb_medium_mp", "cover_smoke_grenades"]),
    (
        "jaeger_officer_squad_mp",
        &["grenadier_rifle_grenade_ability_mp", "model_24_smoke_grenade_command_squad_mp"],
    ),
    (
        "panzer_grenadier_squad_mp",
        &["panzer_grenadier_bundled_grenade_mp", "model_24_smoke_grenade_panzergrenadiers_mp"],
    ),
    ("partisans_smg_mp", &["rgd_33_partisan_grenade_mp", "partisan_molotov_cocktail_mp"]),
    (
        "partisans_squad_mp",
        &["rgd_33_partisan_squad_grenade_mp", "partisan_squad_molotov_cocktail_mp"],
    ),
    (
        "penal_battalion_mp",
        &["satchel_charge_throw_ability_mp", "satchel_charge_throw_ability_homing_mp"],
    ),
    (
        "tommy_squad_assault_mp",
        &["tommy_mills_bomb_mp", "tommy_gammon_bomb_heavy_assault_section_mp", "british_smoke_grenade_mp"],
    ),
    ("tommy_squad_flame_mp", &["tommy_mills_bomb_mp", "tommy_gammon_bomb_heavy_mp"]),
    ("tommy_squad_mp", &["tommy_mills_bomb_mp", "tommy_gammon_bomb_heavy_mp"]),
    (
        "tommy_squad_tank_hunter_mp",
        &["tommy_mills_bomb_mp", "tommy_gammon_bomb_heavy_mp", "tommy_heat_grenade_mp"],
    ),
];

/// BUG-410: the abilities that share one recharge on squad `squad_stem`, if any.
pub fn shared_ability_timer(squad_stem: &str) -> Option<&'static [&'static str]> {
    SHARED_ABILITY_TIMERS
        .iter()
        .find(|(s, _)| *s == squad_stem)
        .map(|(_, a)| *a)
}

impl SimWorld {
    /// BUG-410: squad `squad_id` used kit ability `stem` (empty: its legacy grenade or
    /// smoke button) with a `secs` recharge: every other ability of its retail shared timer
    /// recharges for as long, the legacy grenade and smoke clocks included.
    pub(crate) fn m75_share_cooldown(&mut self, squad_id: SquadId, stem: &str, secs: f32) {
        if secs <= 0.0 {
            return;
        }
        let Some(group) = self
            .squads
            .get(&squad_id)
            .and_then(|s| shared_ability_timer(&s.retail_squad))
        else {
            return;
        };
        if !stem.is_empty() && !group.contains(&stem) {
            return;
        }
        let state = self.m23.squads.entry(squad_id).or_default();
        for other in group.iter().filter(|o| **o != stem) {
            let cd = state.ability_cooldowns.entry((*other).to_string()).or_insert(0.0);
            *cd = cd.max(secs);
        }
        // The legacy grenade and smoke buttons keep their own clocks: both run out with
        // the group (the one just used is already at least `secs`).
        let has_smoke = group.iter().any(|a| a.contains("smoke"));
        let has_grenade = group.iter().any(|a| !a.contains("smoke"));
        if let Some(sq) = self.squads.get_mut(&squad_id) {
            if has_smoke {
                sq.smoke_cd_secs = sq.smoke_cd_secs.max(secs);
            }
            if has_grenade {
                sq.grenade_cd_secs = sq.grenade_cd_secs.max(secs);
            }
        }
    }
}
