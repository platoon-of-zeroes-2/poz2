//! Infantry anti-tank snares: who carries one, the throw's wind-up, its leash and what a deflected snare still does.
//!
//! * **Snares (BUG-448).** Infantry AT snares never roll accuracy: thrown, they home on the
//!   hull and only the penetration roll decides; a deflected snare still lands its
//!   weapon's retail `deflection_damage_multiplier` ([`SNARE_DEFLECTION_DAMAGE`]) of its
//!   damage, and never snares the engine.
//! * **Snares (BUG-474).** A snare whose wind-up has begun follows its target out to
//!   the cast range plus [`SNARE_LEASH_EXTRA_M`] (never less than the weapon's own reach):
//!   a vehicle that backs out of cast range during the wind-up is still hit. A target that
//!   gets beyond the leash, a dead or retreating thrower call it off unpaid.
//!
//! Retail numbers come from `AttribArchive.sga`, patch 4.0.24336.0.

use poz2_map::portable_math::PortableMath;
use crate::{*, PlayerId, SimWorld, Squad, SquadRole};

// =======================================================================================
// BUG-175: every army's mainline squad throws its AT snare
// =======================================================================================

/// Whether `role` of `faction` carries the army's AT snare: Conscripts, Grenadiers,
/// Volksgrenadiers and Riflemen (line infantry), and the British Royal Engineers
/// (`sapper_heat_grenade_mp`; Infantry Sections have none without a commander).
pub fn snare_role(faction: crate::Faction, role: SquadRole) -> bool {
    match faction {
        crate::Faction::British => role == SquadRole::Pioneer,
        _ => role == SquadRole::LineInfantry,
    }
}

impl SimWorld {
    /// Whether `sq`'s retail card carries its army's snare: an AT grenade ability, or the
    /// army's snare by name (the Riflemen's `rifleman_at_rifle_grenade_vet` is filed with
    /// the rifle grenades). A squad without a retail card always does.
    pub(crate) fn m60_kit_carries_snare(&self, sq: &crate::Squad) -> bool {
        let Some(kit) = self.squad_kit(sq) else {
            return true;
        };
        if kit.has_archetype(crate::squad_kits::AbilityArchetype::AtGrenade) {
            return true;
        }
        let Some(p) = self.players.get(sq.owner as usize) else {
            return false;
        };
        let snare = crate::stats::retail_at_snare_for_squad(p.faction, &sq.retail_squad);
        kit.abilities
            .iter()
            .any(|a| a.stem.eq_ignore_ascii_case(snare.ability))
    }

    /// Squad `squad_id` threw a snare. The card's button and the quick order are one weapon with
    /// one `recharge_time`: whichever threw, both wait it out.
    pub(crate) fn snare_recharges(&mut self, squad_id: SquadId, recharge_secs: f32) {
        let Some(sq) = self.squads.get(&squad_id) else {
            return;
        };
        let stems: Vec<String> = self
            .squad_kit(sq)
            .into_iter()
            .flat_map(|k| k.abilities.iter())
            .filter(|a| self.is_snare_ability(sq, a))
            .map(|a| a.stem.clone())
            .collect();
        let state = self.m23.squads.entry(squad_id).or_default();
        for stem in stems {
            state.ability_cooldowns.insert(stem, recharge_secs);
        }
        if let Some(sq) = self.squads.get_mut(&squad_id) {
            sq.at_grenade_cooldown_ticks = secs_to_cooldown_ticks(recharge_secs);
        }
    }

    /// Whether `a` is `sq`'s AT snare, filed as an AT grenade or under its army's name for it.
    pub(crate) fn is_snare_ability(&self, sq: &Squad, a: &crate::squad_kits::RetailAbilitySpec) -> bool {
        a.archetype == crate::squad_kits::AbilityArchetype::AtGrenade
            || self.players.get(sq.owner as usize).is_some_and(|p| {
                let snare = crate::stats::retail_at_snare_for_squad(p.faction, &sq.retail_squad);
                a.stem.eq_ignore_ascii_case(snare.ability)
            })
    }

    /// Munitions `player_id` pays for an AT snare (retail 25, less with the bulletin).
    pub(crate) fn m60_snare_cost(&self, player_id: PlayerId) -> f32 {
        let Some(p) = self.players.get(player_id as usize) else {
            return 0.0;
        };
        let base = match p.faction {
            crate::Faction::Soviet => self.stats.soviet_at_grenade.cost_mun,
            crate::Faction::Wehrmacht | crate::Faction::Okw => {
                self.stats.german_panzerfaust.cost_mun
            }
            f => crate::stats::retail_at_snare_for_squad(f, "").cost_mun,
        };
        let ability = crate::stats::retail_at_snare_for_squad(p.faction, "").ability;
        let base = base
            * self.bulletin_target_mult(
                player_id,
                ability,
                crate::BulletinStat::AbilityMunitionCost,
            );
        if self.has_bulletin(player_id, crate::IntelBulletinId::GrenadeMunitions) {
            base * 0.85
        } else {
            base
        }
    }

    /// Whether `player_id` has what its army's snare needs: the Conscript grenade package
    /// (Soviet), an Infanterie or Leichte Mechanized Kompanie (Wehrmacht), a set-up
    /// Mechanized HQ or the research that stands in for it (OKW), both officers
    /// or one and a command post's research (US Forces Riflemen, `player_sets`) or the Platoon Command Post (Royal Engineers, retail
    /// `required_entity british_building_1_mp`).
    pub(crate) fn m60_snare_unlocked(&self, player_id: PlayerId) -> bool {
        let Some(p) = self.players.get(player_id as usize) else {
            return false;
        };
        let built = |kinds: &[crate::BuildingKind]| {
            self.buildings.iter().any(|b| {
                b.owner == player_id && b.hp > 0.0 && b.is_complete() && kinds.contains(&b.kind)
            })
        };
        match p.faction {
            crate::Faction::UsForces => {
                let snare = crate::stats::retail_at_snare_for_squad(p.faction, "").ability;
                let spec = self.stats.squad_kits.values().find_map(|k| k.ability(snare));
                match spec.map(|a| a.player_sets.as_slice()) {
                    Some(sets) if !sets.is_empty() => self.owns_a_player_set(player_id, sets),
                    _ => built(&[
                        crate::BuildingKind::Barracks,
                        crate::BuildingKind::SupportDepot,
                    ]),
                }
            }
            crate::Faction::British => built(&[crate::BuildingKind::Barracks]),
            // BUG-672: `grenadier_panzerfaust_mp` needs an Infanterie or a Leichte
            // Mechanized Kompanie, `volksgrenadier_panzerfaust_mp` one of `building_1..3`.
            crate::Faction::Wehrmacht => {
                built(&[
                    crate::BuildingKind::Barracks,
                    crate::BuildingKind::SupportDepot,
                ]) || self.fields_grenadiers(player_id)
            }
            crate::Faction::Okw => self
                .okw_headquarters_upgrades(player_id)
                .iter()
                .any(|u| u.starts_with("building_")),
            crate::Faction::Soviet => p.unlocked_at_grenade,
        }
    }
}

/// Retail `trigger_critical_action/remove_at_health` of every snare's `vehicle_damage_engine_snare`:
/// the engine stays damaged on a vehicle left with this share of its health or less. The hit
/// itself counts, so a 400-health car is lamed by its first snare.
pub const SNARE_ENGINE_HEALTH: f32 = 0.75;

/// Whether a snare that left a vehicle at `hp_ratio` of its health damages the engine.
pub fn snares_engine(hp_ratio: f32) -> bool {
    hp_ratio <= SNARE_ENGINE_HEALTH + 1e-3
}

// ---- BUG-244: throw wind-ups -----------------------------------------------------------------

/// Retail `panzerfaust_atw_mp`: `fire/wind_up` 1.53 s plus `ready_aim_time` and
/// `fire_aim_time` 0.125 s each, the 1.655 s the Grenadier and Volksgrenadier kits author.
pub const PANZERFAUST_WINDUP_SECS: f32 = 1.655;
/// A snare whose kit authors no wind-up.
pub const DEFAULT_SNARE_WINDUP_SECS: f32 = 1.0;

/// An AT snare being readied (BUG-244).
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct PendingSnare {
    /// The vehicle aimed at, when there is one.
    pub target_squad: Option<crate::SquadId>,
    /// The point aimed at (followed when the target moves).
    pub x: f32,
    pub z: f32,
    pub windup_remaining: f32,
    pub windup_total: f32,
    /// The kit ability that fires (`None`: the legacy [`crate::SimCommand::ThrowAtGrenade`]).
    #[serde(default)]
    pub kit_spec: Option<Box<crate::squad_kits::RetailAbilitySpec>>,
}

/// What a squad is winding up (BUG-244), for render's kneel / load / aim / throw.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ThrowWindupKind {
    /// A hand grenade, Molotov, bundle or satchel.
    Grenade,
    /// A rifle grenade.
    RifleGrenade,
    /// A Panzerfaust, RPG, AT rifle grenade or HEAT grenade.
    AtSnare,
}

/// A throw being wound up (BUG-244).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ThrowWindup {
    pub kind: ThrowWindupKind,
    pub target: (f32, f32),
    pub remaining_secs: f32,
    /// The whole wind-up, when known.
    pub total_secs: Option<f32>,
}

impl Squad {
    /// The throw this squad is winding up, if any (BUG-244): it stands, loads and aims
    /// until `remaining_secs` runs out, then the grenade or snare flies. Dying, retreating
    /// or a move order calls it off.
    pub fn active_throw_windup(&self) -> Option<ThrowWindup> {
        if let Some(p) = &self.pending_snare {
            return Some(ThrowWindup {
                kind: ThrowWindupKind::AtSnare,
                target: (p.x, p.z),
                remaining_secs: p.windup_remaining.max(0.0),
                total_secs: Some(p.windup_total),
            });
        }
        self.pending_throw.map(|t| ThrowWindup {
            kind: if t.payload == crate::GrenadePayload::RifleGrenade {
                ThrowWindupKind::RifleGrenade
            } else {
                ThrowWindupKind::Grenade
            },
            target: (t.target_x, t.target_z),
            remaining_secs: t.windup_remaining.max(0.0),
            // `None`: a throw begun by an older save.
            total_secs: (self.throw_windup_total > 0.0).then_some(self.throw_windup_total),
        })
    }
}

impl SimWorld {
    /// The retail wind-up of the snare `sq` throws: its kit ability's `windup_secs`, else
    /// the Panzerfaust's 1.655 s for a Panzerfaust, else 1 s.
    pub fn snare_windup_secs(&self, sq: &Squad) -> f32 {
        let faction = self
            .players
            .get(sq.owner as usize)
            .map_or(sq.origin_faction, |p| p.faction);
        let snare = crate::stats::retail_at_snare_for_squad(faction, &sq.retail_squad);
        if let Some(w) = self
            .squad_kit(sq)
            .and_then(|k| k.ability(snare.ability))
            .map(|a| a.windup_secs)
            .filter(|w| *w > 0.0)
        {
            return w;
        }
        if snare.weapon.contains("panzerfaust") {
            PANZERFAUST_WINDUP_SECS
        } else {
            DEFAULT_SNARE_WINDUP_SECS
        }
    }

    /// [`crate::SimCommand::ThrowAtGrenade`]: when the squad may throw and a vehicle is in
    /// reach, it stops and aims; [`Self::step_pending_snares`] fires it after the wind-up
    /// (paying then, with every check run again).
    pub(crate) fn queue_at_snare(
        &mut self,
        player_id: crate::PlayerId,
        squad_id: crate::SquadId,
        x: f32,
        z: f32,
    ) {
        let Some(faction) = self.players.get(player_id as usize).map(|p| p.faction) else {
            return;
        };
        let Some(sq) = self.squads.get(&squad_id) else {
            return;
        };
        if sq.owner != player_id
            || sq.models == 0
            || sq.retreating
            || sq.pending_snare.is_some()
            || sq.at_grenade_cooldown_ticks > 0
            || !crate::abilities::at_snares::snare_role(faction, sq.role)
            || !self.m60_snare_unlocked(player_id)
            || self.players[player_id as usize].resources.munitions < self.m60_snare_cost(player_id)
        {
            return;
        }
        let snare = *crate::stats::retail_at_snare_for_squad(faction, &sq.retail_squad);
        let reach = snare.range
            * self.bulletin_target_mult(
                player_id,
                snare.ability,
                crate::BulletinStat::AbilityRange,
            );
        let (sx, sz, team) = (sq.x, sq.z, sq.team);
        let target = self
            .squads
            .values()
            .filter(|t| t.team != team && t.models > 0 && t.role.is_vehicle())
            .filter(|t| crate::dist_sq(sx, sz, t.x, t.z) <= reach * reach)
            .min_by(|a, b| {
                crate::dist_sq(x, z, a.x, a.z).total_cmp(&crate::dist_sq(x, z, b.x, b.z))
            })
            .map(|t| (t.id, t.x, t.z));
        let Some((tid, tx, tz)) = target else {
            // BUG-671: nothing in reach, but a vehicle was clicked: walk up to it.
            let snare = self.squad_kit(sq).and_then(|k| {
                k.abilities_of(crate::squad_kits::AbilityArchetype::AtGrenade)
                    .find(|a| self.ability_lock(sq, a).is_none())
                    .map(|a| a.stem.clone())
            });
            if let (Some(stem), Some(t)) = (snare, self.enemy_vehicle_under_click(team, (x, z))) {
                self.activate_squad_ability(player_id, squad_id, &stem, (x, z), Some(t), None);
            }
            return;
        };
        let windup = self.snare_windup_secs(sq);
        self.begin_snare(squad_id, Some(tid), (tx, tz), windup, None);
    }

    /// A kit AT snare ([`crate::squad_kits::AbilityArchetype::AtGrenade`]): aim now, fire
    /// after the kit's `windup_secs`.
    pub(crate) fn queue_kit_snare(
        &mut self,
        squad_id: crate::SquadId,
        spec: &crate::squad_kits::RetailAbilitySpec,
        aim: (f32, f32),
        target_squad: Option<crate::SquadId>,
    ) -> bool {
        let Some(sq) = self.squads.get(&squad_id) else {
            return false;
        };
        if sq.pending_snare.is_some() || sq.models == 0 || sq.retreating {
            return false;
        }
        let windup = if spec.windup_secs > 0.0 {
            spec.windup_secs
        } else {
            self.snare_windup_secs(sq)
        };
        self.begin_snare(
            squad_id,
            target_squad,
            aim,
            windup,
            Some(Box::new(spec.clone())),
        );
        true
    }

    fn begin_snare(
        &mut self,
        squad_id: crate::SquadId,
        target_squad: Option<crate::SquadId>,
        aim: (f32, f32),
        windup: f32,
        kit_spec: Option<Box<crate::squad_kits::RetailAbilitySpec>>,
    ) {
        let Some(sq) = self.squads.get_mut(&squad_id) else {
            return;
        };
        sq.waypoints.clear();
        sq.target_pos = None;
        sq.cur_speed = 0.0;
        crate::vehicles::vehicle_facing::face_or_turn(sq, (aim.0 - sq.x).patan2(aim.1 - sq.z));
        sq.pending_snare = Some(PendingSnare {
            target_squad,
            x: aim.0,
            z: aim.1,
            windup_remaining: windup,
            windup_total: windup,
            kit_spec,
        });
    }

    /// Wind AT snares up; fire the ones that are ready. A dead or retreating thrower drops
    /// its snare unpaid.
    pub(crate) fn step_pending_snares(&mut self) {
        let mut ready = Vec::new();
        for sq in self.squads.values_mut() {
            let Some(p) = sq.pending_snare.as_mut() else {
                continue;
            };
            if sq.models == 0 || sq.retreating {
                sq.pending_snare = None;
                continue;
            }
            p.windup_remaining -= crate::SIM_DT;
            sq.cur_speed = 0.0;
            if p.windup_remaining <= 0.0 {
                ready.push((sq.id, sq.owner, sq.pending_snare.take().expect("checked")));
            }
        }
        let started = &mut self.m66.throw_started;
        let squads = &self.squads;
        started.retain(|id, _| {
            squads
                .get(id)
                .is_some_and(|s| s.pending_throw.is_some() || s.pending_snare.is_some())
        });
        for (id, owner, p) in ready {
            // BUG-474 (M84): a snare whose wind-up has begun follows the vehicle it was aimed
            // at out to its leash (cast range + 12 m): backing off does not cancel it. A
            // target beyond the leash, or dead, calls it off unpaid.
            let leash = self.snare_leash_m(id, p.kit_spec.as_deref());
            if let Some(t) = p.target_squad
                && !self.m84_snare_in_leash(id, t, leash)
            {
                if let Some(sq) = self.squads.get(&id) {
                    let (x, z) = (sq.x, sq.z);
                    self.push_ticker(x, z, "TARGET OUT OF RANGE", crate::TickerKind::Bounce);
                }
                continue;
            }
            // Follow the target.
            let aim = p
                .target_squad
                .and_then(|t| self.squads.get(&t))
                .filter(|t| t.models > 0)
                .map_or((p.x, p.z), |t| (t.x, t.z));
            self.m84.release = Some(crate::abilities::at_snares::SnareRelease {
                target: p.target_squad,
                leash_m: leash,
            });
            match p.kit_spec {
                Some(spec) => {
                    self.m66.releasing_snare = true;
                    self.execute_kit_ability(id, &spec, aim, p.target_squad, None);
                    self.m66.releasing_snare = false;
                }
                None => {
                    // BUG-448 (M79): the wound-up snare is in the air: it homes on its target
                    // out to the weapon's reach, never misses for range.
                    self.m66.releasing_snare = true;
                    self.try_throw_at_grenade(owner, id, aim.0, aim.1);
                    self.m66.releasing_snare = false;
                }
            }
            self.m84.release = None;
        }
    }

    /// An order to move, retreat, capture or stop calls off a wind-up begun on an earlier
    /// tick (BUG-244); the snare is not paid.
    pub(crate) fn m66_cancel_throw_on_move(
        &mut self,
        player_id: crate::PlayerId,
        cmd: &crate::SimCommand,
    ) {
        use crate::SimCommand as C;
        let id = match cmd {
            C::Move { squad_id, .. }
            | C::AttackMove { squad_id, .. }
            | C::Retreat { squad_id }
            | C::Capture { squad_id, .. }
            | C::Stop { squad_id } => *squad_id,
            _ => return,
        };
        if self.m66.throw_started.get(&id) == Some(&self.tick) {
            return;
        }
        if let Some(sq) = self.squads.get_mut(&id).filter(|s| s.owner == player_id) {
            sq.pending_throw = None;
            sq.pending_snare = None;
            self.m66.throw_started.remove(&id);
            self.m58.pending_volleys.remove(&id);
        }
    }
}

#[cfg(test)]
impl SimWorld {
    /// Tests: run every AT snare wind-up to its end now (BUG-244), as if its 1-2 s passed
    /// with the world standing still.
    pub(crate) fn finish_snare_windups(&mut self) {
        for sq in self.squads.values_mut() {
            if let Some(p) = sq.pending_snare.as_mut() {
                p.windup_remaining = 0.0;
            }
        }
        self.step_pending_snares();
    }
}

/// BUG-448: retail `weapon_bag/deflection/deflection_damage_multiplier` of every infantry
/// AT snare weapon (`has_deflection_damage` true on all of them): the share of its damage a
/// deflected snare still lands. Read from `AttribArchive.sga` 4.0.24336.0.
pub const SNARE_DEFLECTION_DAMAGE: &[(&str, f32)] = &[
    ("conscript_rpg_40_anti_tank_grenade_assault_mp", 0.8),
    ("grenadier_kar_98k_antitank_rifle_grenade_mp", 0.0),
    ("heat_grenade", 0.8),
    ("panzerfaust_atw_mp", 0.45),
    ("panzerfusilier_at_rifle_grenade", 0.8),
    ("rifleman_at_rifle_grenade", 0.8),
    ("rpg_43_anti_tank_grenade_mp", 0.8),
    ("volksgrenadier_panzerfaust_atw_mp", 0.8),
];

/// BUG-448: share of its damage a deflected snare from `weapon` lands; `0` when unknown.
pub fn snare_deflection_damage_mult(weapon: &str) -> f32 {
    SNARE_DEFLECTION_DAMAGE
        .iter()
        .find(|(w, _)| *w == weapon)
        .map_or(0.0, |&(_, m)| m)
}

// ---------------------------------------------------------------------------------------
// BUG-474: snare leash
// ---------------------------------------------------------------------------------------

/// How far past its cast range a snare whose wind-up has begun still reaches its target
/// (m; sim reading of retail's wind-up, which no backing vehicle escapes).
pub const SNARE_LEASH_EXTRA_M: f32 = 12.0;

/// The snare being released this tick: its locked target and leash (m).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SnareRelease {
    pub target: Option<SquadId>,
    pub leash_m: f32,
}

impl SimWorld {
    /// BUG-474: the leash (m) of the snare `squad_id` winds up: cast range (the kit
    /// ability's `range_max`, else the squad's retail snare's, with bulletins) plus
    /// [`SNARE_LEASH_EXTRA_M`], never short of the snare weapon's own reach.
    pub fn snare_leash_m(
        &self,
        squad_id: SquadId,
        kit: Option<&crate::squad_kits::RetailAbilitySpec>,
    ) -> f32 {
        let Some(sq) = self.squads.get(&squad_id) else {
            return SNARE_LEASH_EXTRA_M;
        };
        let faction = self
            .players
            .get(sq.owner as usize)
            .map_or(sq.origin_faction, |p| p.faction);
        let snare = kit
            .and_then(|k| crate::stats::retail_at_snare(&k.stem))
            .copied()
            .unwrap_or(*crate::stats::retail_at_snare_for_squad(
                faction,
                &sq.retail_squad,
            ));
        let cast = kit
            .map(|k| k.range_max)
            .filter(|r| *r > 0.0)
            .unwrap_or_else(|| {
                snare.range
                    * self.bulletin_target_mult(
                        sq.owner,
                        snare.ability,
                        BulletinStat::AbilityRange,
                    )
            });
        (cast + SNARE_LEASH_EXTRA_M).max(snare.weapon_range)
    }

    /// BUG-474: whether a wound-up snare of `thrower` still reaches `target` (alive, a
    /// vehicle, inside the leash).
    pub(crate) fn m84_snare_in_leash(
        &self,
        thrower: SquadId,
        target: SquadId,
        leash: f32,
    ) -> bool {
        let (Some(a), Some(t)) = (self.squads.get(&thrower), self.squads.get(&target)) else {
            return false;
        };
        t.models > 0 && t.role.is_vehicle() && dist_sq(a.x, a.z, t.x, t.z) <= leash * leash
    }
}
