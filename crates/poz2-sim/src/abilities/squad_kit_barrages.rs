//! Barrages fired from a squad's kit, one shell at a time.
//!
//! - Mortar and artillery barrages fire one shell every `shell_interval_secs` from a
//!   sequential queue ([`ActiveKitBarrage`]) instead of dumping the salvo at once.
//!
//! Retail numbers come from `AttribArchive.sga`, patch 4.0.24336.0.

use poz2_map::portable_math::PortableMath;
use serde::{Deserialize, Serialize};
use crate::{*, SimWorld, SquadId};
use crate::abilities::grenade_aim::SharedUse;
use crate::squad_kits::{AbilityArchetype, RetailAbilitySpec, RetailSquadKit};

/// Mortar illumination flare: fog lifted around the impact (m) and for how long (s).
pub const KIT_FLARE_REVEAL_RADIUS_M: f32 = 30.0;
pub const KIT_FLARE_REVEAL_SECS: f32 = 25.0;
/// Fire of a flame attack or a scorched-earth trap (an incendiary barrage burns by its own
/// weapon's numbers, [`crate::indirect::retail_barrages::RetailBurn`]).
pub const INCENDIARY_BARRAGE_FIRE_SECS: f32 = 10.0;
pub const INCENDIARY_BARRAGE_FIRE_DPS: f32 = 10.0;
/// Extra fuse of a delayed-fuse shell after it lands (s), of a weapon that
/// `retail_indirect.json` does not list. Those it lists lie there for their own
/// ([`crate::SimWorld::shell_ground_secs`]: 3 s the 120 mm bomb, 2 s the 81 mm).
pub const DELAYED_FUSE_EXTRA_SECS: f32 = 1.0;
/// Shell flight time limits (s).
pub const KIT_SHELL_FLIGHT_MIN_SECS: f32 = 1.6;
pub const KIT_SHELL_FLIGHT_MAX_SECS: f32 = 4.0;

/// A barrage walking shells onto its target one at a time.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ActiveKitBarrage {
    pub squad_id: SquadId,
    pub owner: PlayerId,
    pub team: TeamId,
    pub stem: String,
    pub archetype: AbilityArchetype,
    pub target: (f32, f32),
    /// Far end of a creeping barrage.
    pub creep_end: Option<(f32, f32)>,
    pub shells_total: u32,
    pub shells_remaining: u32,
    /// Seconds until the next shell leaves the tube.
    pub next_shell_secs: f32,
    pub interval_secs: f32,
    pub damage: f32,
    pub radius: f32,
    /// Scatter cap (`distance_scatter_max`, m).
    pub scatter: f32,
    /// `distance_scatter_ratio`: the scatter disc is this fraction of the shot distance,
    /// capped at [`Self::scatter`] (Milestone 26).
    #[serde(default)]
    pub scatter_ratio: f32,
    pub name: String,
    pub role: SquadRole,
    pub is_mortar: bool,
    /// Sim tick each shell left (for tests and the HUD).
    pub fired_ticks: Vec<u64>,
}

/// A shell whose impact leaves something besides a blast (smoke, fire, a flare).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct KitImpact {
    pub x: f32,
    pub z: f32,
    pub secs: f32,
    pub team: TeamId,
    pub owner: PlayerId,
    pub archetype: AbilityArchetype,
    pub squad_id: SquadId,
}

const SHELL_LOG_CAP: usize = 256;

/// The squad's main barrage: what the legacy `Barrage` command fires.
pub(crate) fn primary_barrage(kit: &RetailSquadKit) -> Option<&RetailAbilitySpec> {
    // The OKW Stuka zu Fuss's only main barrage is its creeping one.
    let order = [
        AbilityArchetype::BarrageHe,
        AbilityArchetype::BarrageRocket,
        AbilityArchetype::BarrageDelayedFuse,
        AbilityArchetype::Airburst,
        AbilityArchetype::BarrageCreeping,
    ];
    order.iter().find_map(|&arch| {
        kit.abilities_of(arch)
            .min_by_key(|a| (a.vet_required, a.gates.len(), a.ui_pos_raw))
    })
}

/// Kit ability `a` as squad `sq` uses it at its veterancy (Milestone 63, BUG-214): retail
/// ranks shorten the recharge, lengthen the range, cut the munitions price or stretch the
/// duration of single abilities (`apply_to_ability` modifiers,
/// [`crate::stats::VetAbilityMod`]).
pub(crate) fn vet_ability(sq: &Squad, a: &RetailAbilitySpec) -> RetailAbilitySpec {
    let mut out = a.clone();
    let mut m = crate::stats::VetAbilityMod::new(&a.stem);
    let mut any = false;
    for r in sq
        .vet_ranks
        .iter()
        .filter(|r| r.rank > 0 && r.rank <= sq.vet_level)
    {
        if let Some(x) = r.ability_mod(&a.stem) {
            m.combine(x);
            any = true;
        }
    }
    // Milestone 72: an upgrade may reprice one ability too (a Veteran Squad Leader's
    // Grenadiers heal for free).
    if let Some(x) = sq
        .upgrade_mods
        .as_ref()
        .and_then(|u| u.ability_mod(&a.stem))
    {
        m.combine(x);
        any = true;
    }
    if any {
        out.recharge_secs = m.recharge(a.recharge_secs);
        out.range_max = m.range(a.range_max);
        out.cost_mun = m.cost_mun(a.cost_mun);
        out.duration_secs = m.duration(a.duration_secs);
    }
    out
}

pub(crate) fn is_primary_barrage(kit: Option<&RetailSquadKit>, a: &RetailAbilitySpec) -> bool {
    kit.and_then(primary_barrage)
        .is_some_and(|p| p.stem == a.stem)
}

/// Legacy `Barrage` spec of a kit squad, from the offline kit table (the renderer's
/// reticle reads it through [`barrage_spec`] too); `None` when the squad has no kit
/// barrage.
pub(crate) fn kit_legacy_barrage_spec(
    sq: &Squad,
    legacy: Option<BarrageSpec>,
) -> Option<BarrageSpec> {
    let kit = crate::squad_kits::offline_kit_static(&sq.retail_squad)?;
    let a = primary_barrage(kit)?;
    Some(barrage_spec_from_ability(a, legacy))
}

/// A [`BarrageSpec`] carrying a kit ability's retail numbers. Names and icons come from
/// the offline table (`'static`), else a fixed label.
pub(crate) fn barrage_spec_from_ability(
    a: &RetailAbilitySpec,
    legacy: Option<BarrageSpec>,
) -> BarrageSpec {
    let (name, icon): (&'static str, &'static str) =
        crate::squad_kits::offline_ability_static(&a.stem)
            .map(|s| (s.display_name.as_str(), s.icon_name.as_str()))
            .unwrap_or(("Barrage", ""));
    let fallback = legacy.unwrap_or(BarrageSpec {
        name,
        icon,
        shells: 4,
        first_delay_secs: 1.5,
        interval_secs: 5.0,
        range: 80.0,
        recharge_secs: 30.0,
        cost_mun: 0.0,
        damage: 80.0,
        radius: 4.0,
        scatter: 5.0,
    });
    BarrageSpec {
        name,
        icon,
        shells: if a.shells > 0 {
            u32::from(a.shells)
        } else {
            fallback.shells.max(1)
        },
        first_delay_secs: if a.windup_secs > 0.0 {
            a.windup_secs.clamp(0.5, 2.5)
        } else {
            fallback.first_delay_secs
        },
        interval_secs: if a.shell_interval_secs > 0.0 {
            a.shell_interval_secs
        } else {
            fallback.interval_secs
        },
        range: if a.range_max > 0.0 {
            a.range_max
        } else {
            fallback.range
        },
        recharge_secs: a.recharge_secs,
        cost_mun: a.cost_mun,
        damage: if a.damage > 0.0 {
            a.damage
        } else {
            fallback.damage
        },
        radius: if a.aoe_radius > 0.0 {
            a.aoe_radius
        } else {
            fallback.radius
        },
        scatter: if a.scatter > 0.0 {
            a.scatter
        } else {
            fallback.scatter
        },
    }
}

impl SimWorld {
    /// Order a kit barrage: walk into range, then [`SimWorld::step_barrages`] queues it.
    pub(crate) fn order_kit_barrage(
        &mut self,
        player_id: PlayerId,
        squad_id: SquadId,
        spec: &RetailAbilitySpec,
        aim: (f32, f32),
        end: Option<(f32, f32)>,
    ) -> bool {
        let Some(sq) = self.squads.get(&squad_id) else {
            return false;
        };
        let range = if spec.range_max > 0.0 {
            spec.range_max
        } else {
            80.0
        };
        let d = dist_sq(sq.x, sq.z, aim.0, aim.1).sqrt();
        if spec.range_min > 0.0 && d < spec.range_min {
            return false;
        }
        let creep = self.creep_box(sq, &spec.stem);
        self.release_garrison_for_order(player_id, squad_id);
        if d > range {
            self.walk_into_range(squad_id, aim, range);
        } else if let Some(sq) = self.squads.get_mut(&squad_id) {
            sq.waypoints.clear();
            sq.target_pos = None;
            sq.cur_speed = 0.0;
        }
        if let Some(sq) = self.squads.get_mut(&squad_id) {
            sq.pending_barrage = Some(aim);
            // Milestone 85 (BUG-505): the drag aims every barrage that walks along a box (two
            // smoke barrages do too), and the box is as long as its ability's.
            sq.pending_creep_end =
                if creep.is_some() || spec.archetype == AbilityArchetype::BarrageCreeping {
                    let length = creep.map_or(CREEPING_BARRAGE_LENGTH_M, |(length, _)| length);
                    let away = (aim.0 - sq.x, aim.1 - sq.z);
                    let (dx, dz) = end
                        .map(|(ex, ez)| (ex - aim.0, ez - aim.1))
                        .filter(|(dx, dz)| dx * dx + dz * dz > 0.01)
                        .unwrap_or(away);
                    let len = (dx * dx + dz * dz).sqrt().max(0.01);
                    Some((aim.0 + dx / len * length, aim.1 + dz / len * length))
                } else {
                    None
                };
            sq.order = OrderKind::None;
        }
        self.m23
            .pending_kit_barrage
            .insert(squad_id, spec.stem.clone());
        true
    }

    /// The [`BarrageSpec`] a pending kit barrage fires with (`step_barrages`).
    pub(crate) fn pending_kit_barrage_spec(
        &self,
        sq: &Squad,
    ) -> Option<(BarrageSpec, AbilityArchetype, String)> {
        let stem = self.m23.pending_kit_barrage.get(&sq.id)?;
        let a = &self.effective_ability(sq, self.squad_kit(sq)?.ability(stem)?);
        let legacy = barrage_spec(
            self.players
                .get(sq.owner as usize)
                .map_or(Faction::Soviet, |p| p.faction),
            sq,
        );
        let mut spec = barrage_spec_from_ability(a, legacy);
        if a.scatter > 0.0 {
            // The fallback spread already carries the bulletin (`barrage_spec`).
            spec.scatter *= sq.bulletin_mods.barrage_scatter;
        }
        if a.shell_interval_secs > 0.0 {
            spec.interval_secs *= sq.bulletin_mods.barrage_reload;
        }
        Some((spec, a.archetype, stem.clone()))
    }

    /// Whether `stem` is the squad's main barrage (the one sharing `barrage_cd_secs`).
    pub(crate) fn kit_barrage_is_primary(&self, squad_id: SquadId, stem: &str) -> bool {
        self.squads
            .get(&squad_id)
            .and_then(|s| self.squad_kit(s))
            .and_then(primary_barrage)
            .is_none_or(|p| p.stem == stem)
    }

    /// The kit ability behind a legacy barrage of a kit squad: its creeping barrage for a
    /// creeping order, else its main barrage. The spec carries the retail numbers.
    pub(crate) fn legacy_kit_barrage(
        &self,
        sq: &Squad,
    ) -> Option<(BarrageSpec, AbilityArchetype, String)> {
        let kit = self.squad_kit(sq)?;
        let a = if sq.pending_creep_end.is_some() {
            kit.abilities_of(AbilityArchetype::BarrageCreeping)
                .min_by_key(|a| (a.vet_required, a.gates.len()))
                .or_else(|| primary_barrage(kit))?
        } else {
            primary_barrage(kit)?
        };
        let faction = self
            .players
            .get(sq.owner as usize)
            .map_or(Faction::Soviet, |p| p.faction);
        let mut spec =
            barrage_spec_from_ability(&self.effective_ability(sq, a), barrage_spec(faction, sq));
        if a.scatter > 0.0 {
            // The fallback spread already carries the bulletin (`barrage_spec`).
            spec.scatter *= sq.bulletin_mods.barrage_scatter;
        }
        if a.shell_interval_secs > 0.0 {
            spec.interval_secs *= sq.bulletin_mods.barrage_reload;
        }
        Some((spec, a.archetype, a.stem.clone()))
    }

    pub(crate) fn push_kit_smoke(&mut self, x: f32, z: f32, radius: f32, secs: f32) {
        let id = self.next_fx_id;
        self.next_fx_id += 1;
        self.smoke_clouds.push(SmokeCloud {
            id,
            x,
            z,
            radius,
            remaining_secs: secs,
        });
    }

    /// One shell from `squad_id` onto `aim` (fixed flight), with an HE blast.
    pub(crate) fn launch_kit_shell(
        &mut self,
        squad_id: SquadId,
        aim: (f32, f32),
        damage: f32,
        radius: f32,
        flight: f32,
        mortar: bool,
    ) {
        let Some(sq) = self.squads.get(&squad_id) else {
            return;
        };
        let (sx, sz, team, owner, name, role) = (
            sq.x,
            sq.z,
            sq.team,
            sq.owner,
            sq.display_name.clone(),
            sq.role,
        );
        let id = self.next_fx_id;
        self.next_fx_id += 1;
        self.grenades.push(ActiveGrenade {
            id,
            owner_team: team,
            start_x: sx,
            start_z: sz,
            target_x: aim.0,
            target_z: aim.1,
            fuse_total: flight,
            fuse_remaining: flight,
            payload: GrenadePayload::Shell {
                radius_dm: (radius * 10.0).round().clamp(1.0, 65535.0) as u16,
                damage: damage.round().clamp(0.0, 65535.0) as u16,
            },
            source_player: owner,
            source_name: name,
            source_role: role,
            source_mortar: mortar,
            source_squad: Some(squad_id),
        });
    }

    /// Queue a barrage that just arrived in range: shells leave one at a time.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn queue_kit_barrage(
        &mut self,
        squad_id: SquadId,
        stem: String,
        archetype: AbilityArchetype,
        target: (f32, f32),
        creep_end: Option<(f32, f32)>,
        spec: &BarrageSpec,
    ) {
        self.m85.plans.remove(&squad_id);
        // Milestone 48: an off-map kit call fires its live multi-wave timeline.
        if self.m48_fire_kit_offmap_barrage(squad_id, &stem, target) {
            self.m23.barrages.retain(|b| b.squad_id != squad_id);
            return;
        }
        // Milestone 85 (BUG-501): the gun fires its retail plan, tube by tube.
        let plan = self.m85_plan(squad_id, &stem, archetype, target, creep_end);
        let Some(sq) = self.squads.get(&squad_id) else {
            return;
        };
        let scatter_ratio = self
            .squad_kit(sq)
            .and_then(|k| k.abilities.iter().find(|a| a.stem == stem))
            .or_else(|| crate::squad_kits::offline_ability_static(&stem))
            .map(|a| a.scatter_ratio)
            .filter(|r| *r > 0.0)
            .unwrap_or(crate::combat::attack_ground::BARRAGE_DISTANCE_SCATTER_RATIO);
        self.m23.barrages.retain(|b| b.squad_id != squad_id);
        self.m23.barrages.push(ActiveKitBarrage {
            squad_id,
            owner: sq.owner,
            team: sq.team,
            stem,
            archetype,
            target,
            creep_end: match &plan {
                Some(p) => p.lane.map(|l| l.end()),
                None => creep_end,
            },
            shells_total: plan.as_ref().map_or(spec.shells.max(1), |p| p.total()),
            shells_remaining: plan.as_ref().map_or(spec.shells.max(1), |p| p.total()),
            next_shell_secs: plan
                .as_ref()
                .map_or(spec.first_delay_secs.max(0.0), |p| p.next_in()),
            interval_secs: plan
                .as_ref()
                .map_or(spec.interval_secs, |p| p.mean_gap())
                .max(0.25),
            damage: spec.damage,
            radius: spec.radius,
            scatter: plan.as_ref().map_or(spec.scatter, |p| p.spread_m),
            scatter_ratio,
            name: sq.display_name.clone(),
            role: sq.role,
            is_mortar: sq.weapon.is_mortar || sq.role == SquadRole::Mortar,
            fired_ticks: Vec::new(),
        });
        if let Some(plan) = plan {
            self.m85.plans.insert(squad_id, plan);
        }
    }

    pub(crate) fn step_kit_barrages(&mut self) {
        let mut barrages = std::mem::take(&mut self.m23.barrages);
        let mut launched: Vec<(SquadId, TeamId, (f32, f32))> = Vec::new();
        for b in &mut barrages {
            let Some(sq) = self.squads.get(&b.squad_id) else {
                b.shells_remaining = 0;
                continue;
            };
            if sq.models == 0 || sq.retreating {
                b.shells_remaining = 0;
                continue;
            }
            let (sx, sz) = (sq.x, sq.z);
            if let Some((fired, left)) = self.m85_step_plan(b.squad_id) {
                for _ in 0..fired {
                    b.fired_ticks.push(self.tick);
                    self.m23.shell_log.push((b.squad_id, self.tick));
                    launched.push((b.squad_id, b.team, (sx, sz)));
                }
                b.shells_remaining = left;
                if let Some(plan) = self.m85.plans.get(&b.squad_id) {
                    b.next_shell_secs = plan.next_in();
                    b.interval_secs = plan.mean_gap().max(0.25);
                }
                continue;
            }
            if let Some(sq) = self.squads.get_mut(&b.squad_id) {
                sq.waypoints.clear();
                sq.target_pos = None;
                sq.cur_speed = 0.0;
                crate::vehicles::vehicle_facing::face_or_turn(sq, (b.target.0 - sx).patan2(b.target.1 - sz));
                sq.turret_yaw = sq.facing_yaw;
            }
            b.next_shell_secs -= SIM_DT;
            while b.shells_remaining > 0 && b.next_shell_secs <= 0.0 {
                let index = b.shells_total - b.shells_remaining;
                let aim = match b.creep_end {
                    Some((ex, ez)) => {
                        let t = index as f32 / b.shells_total.saturating_sub(1).max(1) as f32;
                        (
                            b.target.0 + (ex - b.target.0) * t,
                            b.target.1 + (ez - b.target.1) * t,
                        )
                    }
                    None => b.target,
                };
                // Retail distance scatter: the disc grows with shot distance up to the cap.
                let max = if b.scatter > 0.0 { b.scatter } else { 4.0 };
                let shot = dist_sq(sx, sz, aim.0, aim.1).sqrt();
                let scatter = crate::combat::attack_ground::barrage_scatter_at(1.0, shot, b.scatter_ratio, max);
                let r = scatter * self.next_rand_f32().sqrt();
                let a = self.next_rand_f32() * std::f32::consts::TAU;
                let impact = (aim.0 + a.psin() * r, aim.1 + a.pcos() * r);
                let d = dist_sq(sx, sz, impact.0, impact.1).sqrt();
                // Milestone 53 (BUG-093): a gun's flat HE shell flies its retail arc.
                let flight = self.m53_kit_shell_flight(b, d).unwrap_or_else(|| {
                    (d / 25.0).clamp(KIT_SHELL_FLIGHT_MIN_SECS, KIT_SHELL_FLIGHT_MAX_SECS)
                });
                self.fire_kit_shell(b, (sx, sz), impact, flight);
                b.fired_ticks.push(self.tick);
                self.m23.shell_log.push((b.squad_id, self.tick));
                b.shells_remaining -= 1;
                b.next_shell_secs += b.interval_secs;
                launched.push((b.squad_id, b.team, (sx, sz)));
            }
        }
        barrages.retain(|b| b.shells_remaining > 0);
        // Barrages queued while this one stepped (counter-battery) are kept.
        barrages.append(&mut self.m23.barrages);
        self.m23.barrages = barrages;
        if self.m23.shell_log.len() > SHELL_LOG_CAP {
            let cut = self.m23.shell_log.len() - SHELL_LOG_CAP;
            self.m23.shell_log.drain(..cut);
        }
        for (shooter, team, pos) in launched {
            self.answer_counter_battery(shooter, team, pos);
        }
    }

    fn fire_kit_shell(
        &mut self,
        b: &ActiveKitBarrage,
        from: (f32, f32),
        impact: (f32, f32),
        flight: f32,
    ) {
        use AbilityArchetype as A;
        let id = self.next_fx_id;
        self.next_fx_id += 1;
        let (damage, extra) = match b.archetype {
            A::BarrageSmoke | A::BarrageFlare | A::Propaganda => (0.0, 0.0),
            A::BarrageWhitePhosphorus => (b.damage.max(10.0), 0.0),
            A::BarrageDelayedFuse => (b.damage.max(120.0), DELAYED_FUSE_EXTRA_SECS),
            _ => (b.damage, 0.0),
        };
        if damage > 0.0 {
            self.grenades.push(ActiveGrenade {
                id,
                owner_team: b.team,
                start_x: from.0,
                start_z: from.1,
                target_x: impact.0,
                target_z: impact.1,
                fuse_total: flight + extra,
                fuse_remaining: flight + extra,
                payload: GrenadePayload::Shell {
                    radius_dm: (b.radius.max(1.0) * 10.0).round().min(65535.0) as u16,
                    damage: damage.round().min(65535.0) as u16,
                },
                source_player: b.owner,
                source_name: b.name.clone(),
                source_role: b.role,
                source_mortar: b.is_mortar || b.role == SquadRole::AtGun,
                source_squad: Some(b.squad_id),
            });
            self.m53_tag_shell(id, &b.stem, from, impact, flight);
            let pen = self
                .squads
                .get(&b.squad_id)
                .and_then(|s| self.squad_kit(s))
                .and_then(|k| k.abilities.iter().find(|a| a.stem == b.stem))
                .or_else(|| crate::squad_kits::offline_ability_static(&b.stem))
                .map_or(0.0, |a| a.blast_pen);
            if pen > 0.0 {
                self.m72.shell_pen.insert(id, pen);
            }
        }
        if matches!(
            b.archetype,
            A::BarrageSmoke | A::BarrageFlare | A::BarrageWhitePhosphorus | A::BarrageIncendiary
        ) {
            self.m23.impacts.push(KitImpact {
                x: impact.0,
                z: impact.1,
                secs: flight,
                team: b.team,
                owner: b.owner,
                archetype: b.archetype,
                squad_id: b.squad_id,
            });
        }
    }

    pub(crate) fn step_kit_impacts(&mut self) {
        use AbilityArchetype as A;
        let mut landed = Vec::new();
        for imp in &mut self.m23.impacts {
            imp.secs -= SIM_DT;
            if imp.secs <= 0.0 {
                landed.push(imp.clone());
            }
        }
        self.m23.impacts.retain(|i| i.secs > 0.0);
        for imp in landed {
            let name = self
                .squads
                .get(&imp.squad_id)
                .map(|s| s.display_name.clone())
                .unwrap_or_default();
            let source = DamageSource::labeled(imp.owner, name, SquadRole::Mortar, true);
            // Milestone 85 (BUG-514, BUG-515): the round's own smoke and fire.
            let round = self.m85_round_down(imp.x, imp.z);
            let burn = round.as_ref().and_then(|s| s.burn);
            let smoke_secs = round
                .map(|s| s.smoke_secs)
                .filter(|s| *s > 0.0)
                .unwrap_or(crate::commanders::offmap_screens::OFFMAP_SMOKE_SECS);
            match imp.archetype {
                A::BarrageSmoke => {
                    let radius = crate::commanders::offmap_screens::SMOKE_ROUND_RADIUS_M;
                    self.push_kit_smoke(imp.x, imp.z, radius, smoke_secs)
                }
                A::BarrageFlare => {
                    self.recon_reveals.push(ReconReveal {
                        team: imp.team,
                        x: imp.x,
                        z: imp.z,
                        radius: KIT_FLARE_REVEAL_RADIUS_M,
                        remaining_secs: KIT_FLARE_REVEAL_SECS,
                    });
                }
                A::BarrageWhitePhosphorus => {
                    let radius = crate::commanders::offmap_screens::SMOKE_ROUND_RADIUS_M;
                    self.push_kit_smoke(imp.x, imp.z, radius, smoke_secs);
                    let dps = burn.map_or(crate::commanders::offmap_screens::OFFMAP_WP_BURN_DPS, |b| b.dps);
                    self.m50_light_phosphorus(imp.x, imp.z, imp.team, dps, &source);
                }
                A::BarrageIncendiary if burn.is_some() => {
                    if let Some(burn) = burn {
                        self.m85_light((imp.x, imp.z), &burn, imp.team, &source);
                    }
                }
                A::BarrageIncendiary => {
                    self.spawn_fire_zone(
                        imp.x,
                        imp.z,
                        INCENDIARY_FIRE_RADIUS,
                        imp.team,
                        (INCENDIARY_BARRAGE_FIRE_SECS * SIM_TICK_HZ as f32) as u32,
                        INCENDIARY_BARRAGE_FIRE_DPS,
                        &source,
                    );
                }
                _ => {}
            }
        }
    }

    /// Armed counter-battery squads fire their main barrage back at an enemy indirect-fire
    /// squad that just launched within their range.
    fn answer_counter_battery(&mut self, shooter: SquadId, shooter_team: TeamId, pos: (f32, f32)) {
        let armed: Vec<SquadId> = self.m23.counter_battery.keys().copied().collect();
        for id in armed {
            let Some(sq) = self.squads.get(&id) else {
                continue;
            };
            if sq.team == shooter_team || sq.models == 0 || sq.retreating {
                continue;
            }
            if self.m23.barrages.iter().any(|b| b.squad_id == id) || sq.pending_barrage.is_some() {
                continue;
            }
            let Some(kit) = self.squad_kit(sq) else {
                continue;
            };
            let Some(main) = primary_barrage(kit).map(|a| self.effective_ability(sq, a)) else {
                continue;
            };
            let range = if main.range_max > 0.0 {
                main.range_max
            } else {
                80.0
            };
            if dist_sq(sq.x, sq.z, pos.0, pos.1) > range * range {
                continue;
            }
            let on_cd = self
                .m23
                .squads
                .get(&id)
                .and_then(|s| s.ability_cooldowns.get(&main.stem))
                .is_some_and(|c| *c > 0.0)
                || sq.barrage_cd_secs > 0.0;
            if on_cd {
                continue;
            }
            let legacy = barrage_spec(
                self.players
                    .get(sq.owner as usize)
                    .map_or(Faction::Soviet, |p| p.faction),
                sq,
            );
            let spec = barrage_spec_from_ability(&main, legacy);
            if let Some(sq) = self.squads.get_mut(&id) {
                sq.barrage_cd_secs = spec.recharge_secs;
                sq.barrage_cooldown_secs = spec.recharge_secs;
                sq.barrage_max_cooldown_secs = spec.recharge_secs;
            }
            self.m23
                .squads
                .entry(id)
                .or_default()
                .ability_cooldowns
                .insert(main.stem.clone(), spec.recharge_secs.max(SIM_DT));
            self.m75_share_cooldown(id, SharedUse::Kit(&main.stem), spec.recharge_secs);
            self.queue_kit_barrage(id, main.stem.clone(), main.archetype, pos, None, &spec);
            let _ = shooter;
        }
    }
}

impl SimWorld {
    // -----------------------------------------------------------------------------------
    // BUG-092 / BUG-093: barrages
    // -----------------------------------------------------------------------------------

    /// Whether squad `id` is firing a barrage right now (a kit barrage walking its shells
    /// or a rocket salvo): its main weapon holds fire meanwhile.
    pub fn m53_barrage_active(&self, id: SquadId) -> bool {
        self.m23.barrages.iter().any(|b| b.squad_id == id)
            || self
                .squads
                .get(&id)
                .is_some_and(|s| s.active_barrage.is_some())
    }
}

impl SimWorld {
    /// BUG-261: whether `squad_id` is walking to, winding up or firing a barrage (plain or
    /// kit). Such a squad is not idle: an AI move order would cancel the barrage.
    pub fn is_squad_barraging(&self, squad_id: crate::SquadId) -> bool {
        self.squads
            .get(&squad_id)
            .is_some_and(|s| s.pending_barrage.is_some() || s.active_barrage.is_some())
            || self.m23.pending_kit_barrage.contains_key(&squad_id)
            || self.m23.barrages.iter().any(|b| b.squad_id == squad_id)
    }
}
