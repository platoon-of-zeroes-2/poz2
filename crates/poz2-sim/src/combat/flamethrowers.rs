//! Flamethrowers close to their own range and burn houses.
//!
//! A KV-8's burst washes over everyone near the man it is aimed at and leaves the ground
//! burning ([`FlameRound`]). A soldier's flamethrower burns everyone within 2 m of him the same
//! way (`area_effect` radius 2, full damage in every band), but leaves no fire behind.
//!
//! The Royal Engineer flamethrower closes to its own range and fires the retail Tommy weapon.
//!
//! Retail numbers come from `AttribArchive.sga`, patch 4.0.24336.0.

use poz2_map::portable_math::PortableMath;
use serde::{Deserialize, Serialize};

use crate::combat::burst_fire::{burst_round_tick, burst_ticks};
use crate::stats::{CoverMods, WeaponStats};
use crate::{DamageSource, SimWorld, Squad, SquadId, det_roll, dist_sq};

pub(crate) fn flame_named(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    n.contains("flame") || n.contains("flammen") || n.contains("roks") || n.contains("ronson")
}

fn flame_weapon_range(w: &WeaponStats) -> Option<f32> {
    if flame_named(&w.name) || flame_named(&w.weapon_stem) {
        Some(w.range_far)
    } else {
        None
    }
}

/// Range a squad should close to before it holds, when it carries a flamethrower that is
/// shorter than its rifle or Bren. A cannon tank with a flame secondary (Churchill
/// Crocodile) keeps its gun range; the flame still fires once the target is inside it.
pub fn flame_closing_range(sq: &Squad) -> Option<f32> {
    if sq.role.is_vehicle() {
        return flame_weapon_range(&sq.weapon);
    }
    let mut best: Option<f32> = None;
    for slot in &sq.slot_weapons {
        if let Some(r) = flame_weapon_range(&slot.weapon) {
            best = Some(best.map_or(r, |b: f32| b.min(r)));
        }
    }
    if sq.has_flamethrower && best.is_none() {
        best = Some(15.0);
    }
    best
}

/// Tommy flamethrower (`attrib/weapon/british/flame_throwers/tommy_flamethrower.rgd`):
/// 16 damage, range 20, heavy cover damage ×2.0, light ×1.25. The commander flame sections
/// carry it; Royal Engineers fire [`sapper_flamethrower`].
pub fn tommy_flamethrower(base: &WeaponStats) -> WeaponStats {
    let mut w = base.clone();
    w.name = "Tommy Flamethrower".to_string();
    w.weapon_stem = "tommy_flamethrower".to_string();
    w.projectile_stem = "portable_flamethrowers_mp".to_string();
    w.damage = 16.0;
    w.range_near = 7.0;
    w.range_mid = 12.0;
    w.range_far = 20.0;
    w.acc_near = 1.0;
    w.acc_mid = 1.0;
    w.acc_far = 1.0;
    w.pen_near = 2.5;
    w.pen_mid = 2.5;
    w.pen_far = 2.5;
    w.cooldown_secs = 1.5;
    w.reload_secs = 2.5;
    w.mag_size = 7;
    w.rounds_per_burst = 1;
    w.burst_duration_secs = 1.0;
    w.burst_rate_of_fire = 1.0;
    w.aim_time_secs = 0.125;
    w.moving_acc_mult = 0.5;
    w.moving_cooldown_mult = 1.0;
    w.disable_moving_firing = true;
    w.aoe_radius = 2.0;
    w.is_cannon = false;
    w.is_mortar = false;
    w.suppression_per_shot = 0.02;
    w.cover_table.heavy = CoverMods::new(1.0, 2.0, 0.1);
    w.cover_table.light = CoverMods::new(1.0, 1.25, 0.5);
    w.cover_table.garrison = CoverMods::new(1.0, 1.25, 0.0);
    w.cover_table.negative = CoverMods::new(1.0, 1.0, 1.0);
    w
}

/// Stem of the weapon British sappers fire once `sapper_flamethrower` is fitted. The
/// upgrade adds slot item `assault_engineer_flamethrower`
/// (`attrib/slot_item/aef/flame_weapon/assault_engineer_flamethrower.rgd`), whose weapon is
/// `attrib/weapon/aef/flame_throwers/assault_engineer_flamethrower.rgd`. It is not the
/// Tommy flamethrower (heavy cover ×2.0), which only the commander flame sections carry.
pub const SAPPER_FLAMETHROWER_WEAPON: &str = "assault_engineer_flamethrower";

/// The Royal Engineer flamethrower: the live `assault_engineer_flamethrower` slot weapon
/// when the archive was read (`live`), else its retail numbers (16 damage, range 20,
/// cooldown 1.25-1.75, reload 2-3 every 5-6 bursts, heavy cover damage ×1.25, garrison
/// ×1.25, light ×1.0, no firing on the move).
pub fn sapper_flamethrower(base: &WeaponStats, live: Option<WeaponStats>) -> WeaponStats {
    if let Some(mut w) = live.filter(|w| w.range_far > 1.0 && w.damage > 0.0) {
        w.name = "Flamethrower".to_string();
        w.weapon_stem = SAPPER_FLAMETHROWER_WEAPON.to_string();
        return w;
    }
    let mut w = tommy_flamethrower(base);
    w.name = "Flamethrower".to_string();
    w.weapon_stem = SAPPER_FLAMETHROWER_WEAPON.to_string();
    w.cover_table.heavy = CoverMods::new(1.0, 1.25, 0.1);
    w.cover_table.light = CoverMods::new(1.0, 1.0, 0.5);
    w.cover_table.garrison = CoverMods::new(1.0, 1.25, 0.0);
    w.cover_table.negative = CoverMods::new(1.0, 1.0, 1.5);
    w
}

/// Patches of burning ground each round of the KV-8's flamethrower leaves
/// (`kv8_ato-41_flamethrower_mp` `damage_over_time.dots_min` / `dots_max`).
pub const KV8_FIRE_PATCHES: u32 = 2;
/// `damage_over_time.radius_min` / `radius_max` (m).
pub const KV8_FIRE_PATCH_RADIUS_M: f32 = 3.0;
/// `damage_over_time.radius_scatter`: how far from the round a patch lies (m).
pub const KV8_FIRE_PATCH_SCATTER_M: f32 = 2.0;
/// `damage_over_time.duration_min` / `duration_max` (s).
pub const KV8_FIRE_PATCH_SECS: u32 = 20;
/// `molotov_cocktail_dotdamage_mp`: 2 damage every `damage_frequency` 1.25 s.
pub const KV8_FIRE_PATCH_DPS: f32 = 2.0 / 1.25;
/// Two patches of one tank closer than this burn as one: the newer keeps it alight. (Sim
/// estimate: the flame plays on one spot for a whole burst.)
const FIRE_PATCH_MERGE_M: f32 = 1.0;
/// `area_effect.damage_friendly` of the KV-8's flamethrower and of every portable one.
const FLAME_FRIENDLY_SHARE: f32 = 0.25;
/// How far a round that misses its man lands from him, at most (m). (Sim estimate: retail
/// still burns whatever stands within the 3 m of where the jet comes down.)
const FLAME_MISS_M: f32 = 4.0;

/// One round (one second) of a tank flamethrower's burst still to land. Retail fires the
/// KV-8's jet for 4 to 6 s at one round a second, each 10 damage to every man within 3 m.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FlameRound {
    /// Tick it lands on.
    pub tick: u64,
    pub squad_id: SquadId,
    pub target_id: SquadId,
    /// It comes down on its man (else beside him).
    pub on_target: bool,
    /// It came from a soldier's flamethrower, not from a tank's.
    #[serde(default)]
    pub portable: bool,
}

/// Whether `w` is a flamethrower a soldier carries on his back.
pub fn is_portable_flamethrower(sq: &Squad, w: &WeaponStats) -> bool {
    !sq.role.is_vehicle() && w.aoe_radius > 0.0 && (flame_named(&w.name) || flame_named(&w.weapon_stem))
}

/// The flamethrower of `sq` that round `r` came from.
fn round_weapon<'a>(sq: &'a Squad, r: &FlameRound) -> Option<&'a WeaponStats> {
    if !r.portable {
        return Some(&sq.weapon);
    }
    portable_flamethrower(sq)
        .or_else(|| is_portable_flamethrower(sq, &sq.weapon).then_some(&sq.weapon))
}

/// The portable flamethrower `sq` carries.
pub fn portable_flamethrower(sq: &Squad) -> Option<&WeaponStats> {
    sq.slot_weapons
        .iter()
        .find(|s| s.carriers > 0 && is_portable_flamethrower(sq, &s.weapon))
        .map(|s| &s.weapon)
}

/// Whether `sq` fires a tank flamethrower whose rounds burn everyone near the target.
pub fn fires_tank_flame(sq: &Squad) -> bool {
    crate::vehicles::kv8_weapons::is_kv8(sq)
        && crate::squad_fires_flame(sq)
        && !sq.weapon.is_cannon
        && sq.weapon.aoe_radius > 0.0
}

impl SimWorld {
    /// Queue a flame burst of `attacker` at `target`: round `i` lands `i` seconds in, on the
    /// man it is aimed at when `on_target[i]`. `portable`: a soldier's burst, not a tank's.
    pub(crate) fn open_flame_burst(
        &mut self,
        attacker: &Squad,
        target: &Squad,
        burst_secs: f32,
        on_target: &[bool],
        portable: bool,
    ) {
        let ticks = burst_ticks(burst_secs);
        let rounds = on_target.len() as u32;
        for (i, &hit) in on_target.iter().enumerate() {
            self.m60.flame_rounds.push(FlameRound {
                tick: self.tick + u64::from(burst_round_tick(rounds, ticks, i as u32)),
                squad_id: attacker.id,
                target_id: target.id,
                on_target: hit,
                portable,
            });
        }
    }

    /// Land this tick's flame rounds. The rest of a burst goes out with its tank, with its
    /// target, or with a switch to the 45 mm gun.
    pub(crate) fn land_flame_rounds(&mut self) {
        if self.m60.flame_rounds.is_empty() {
            return;
        }
        let (tick, squads) = (self.tick, &self.squads);
        let mut due = Vec::new();
        self.m60.flame_rounds.retain(|r| {
            let tank = squads.get(&r.squad_id).filter(|s| {
                s.models > 0
                    && !s.abandoned_vehicle
                    && !s.hold_fire
                    && !s.is_disarmed()
                    && if r.portable { !s.retreating } else { fires_tank_flame(s) }
            });
            let target = squads.get(&r.target_id).filter(|t| t.models > 0);
            let (Some(tank), Some(target)) = (tank, target) else {
                return false;
            };
            // The jet reaches no farther than its range.
            let Some(far) = round_weapon(tank, r).map(|w| w.range_far) else {
                return false;
            };
            if dist_sq(tank.x, tank.z, target.x, target.z) > (far + 5.0).powi(2) {
                return false;
            }
            if r.tick > tick {
                return true;
            }
            due.push(r.clone());
            false
        });
        for r in due {
            self.land_flame_round(&r);
        }
    }

    fn land_flame_round(&mut self, r: &FlameRound) {
        let (Some(tank), Some(target)) = (
            self.squads.get(&r.squad_id).cloned(),
            self.squads.get(&r.target_id).filter(|t| t.models > 0),
        ) else {
            return;
        };
        let Some(w) = round_weapon(&tank, r) else {
            return;
        };
        let source = DamageSource::from_squad(&tank);
        // Rank damage bonuses are the squad's own guns', not the slot weapon's.
        let damage = w.damage * if r.portable { 1.0 } else { tank.vet_mods().damage_mult };
        let hold = target.garrisoned_in.filter(|_| target.boarded_in.is_none());
        let (x, z) = if r.on_target {
            let i = (det_roll(self.tick, r.squad_id, 0x0F1A_0001) * target.models as f32) as usize;
            crate::model_world_pos(target, i.min(target.model_hps.len().saturating_sub(1)))
        } else {
            let a = det_roll(self.tick, r.squad_id, 0x0F1A_0002) * std::f32::consts::TAU;
            let d = det_roll(self.tick, r.squad_id, 0x0F1A_0003).sqrt() * FLAME_MISS_M;
            (target.x + a.psin() * d, target.z + a.pcos() * d)
        };
        if let Some(house) = hold {
            // `damage_all_in_hold`: every man inside burns, at the garrison cover row. The
            // house itself burned with the burst's opening volley.
            let dmg = damage * w.cover_table.garrison.damage_multiplier;
            self.burn_everyone_in_hold(house, tank.team, dmg, &source);
            return;
        }
        self.flame_bursts_at((x, z), w, damage, &source);
        if r.portable {
            return;
        }
        for i in 0..KV8_FIRE_PATCHES {
            let a = det_roll(self.tick, r.squad_id, 0x0F1A_0010 + i) * std::f32::consts::TAU;
            let d = det_roll(self.tick, r.squad_id, 0x0F1A_0020 + i).sqrt()
                * KV8_FIRE_PATCH_SCATTER_M;
            self.light_flame_patch(x + a.psin() * d, z + a.pcos() * d, tank.team, &source);
        }
    }

    /// The jet of flamethrower `w` comes down at `at`: `damage` to everyone within its radius.
    pub(crate) fn flame_bursts_at(
        &mut self,
        at: (f32, f32),
        w: &WeaponStats,
        damage: f32,
        source: &DamageSource,
    ) {
        // Neither sandbags nor stone walls stop flame: the KV-8's cover rows are all 1.0, the
        // portable ones even burn men behind heavy cover harder (x1.25).
        self.m70.blast_cover = Some((
            w.cover_table.heavy.damage_multiplier,
            w.cover_table.garrison.damage_multiplier,
        ));
        let friendly = self.m26.ff_override.replace(FLAME_FRIENDLY_SHARE);
        self.m21.flame_splash = true;
        self.apply_aoe_blast_hit(at.0, at.1, w.aoe_radius, damage, 0.0, Some(source), 0.0, w.aoe, None);
        self.m21.flame_splash = false;
        self.m26.ff_override = friendly;
        self.m70.blast_cover = None;
    }

    /// Burning ground of a tank's flame, or a fresh life for the patch already there.
    fn light_flame_patch(&mut self, x: f32, z: f32, team: crate::TeamId, source: &DamageSource) {
        let ttl = KV8_FIRE_PATCH_SECS * crate::SIM_TICK_HZ;
        if let Some(zone) = self.fire_zones.iter_mut().find(|f| {
            f.source_squad == source.squad_id
                && (f.radius - KV8_FIRE_PATCH_RADIUS_M).abs() < 1e-3
                && dist_sq(f.x, f.z, x, z) < FIRE_PATCH_MERGE_M * FIRE_PATCH_MERGE_M
        }) {
            zone.ttl_ticks = ttl;
            return;
        }
        self.spawn_fire_zone(
            x,
            z,
            KV8_FIRE_PATCH_RADIUS_M,
            team,
            ttl,
            KV8_FIRE_PATCH_DPS,
            source,
        );
    }

    /// `dmg` to every enemy of `team` inside world building `house`.
    fn burn_everyone_in_hold(
        &mut self,
        house: u32,
        team: crate::TeamId,
        dmg: f32,
        source: &DamageSource,
    ) {
        let inside: Vec<SquadId> = self
            .squads
            .values()
            .filter(|s| s.garrisoned_in == Some(house) && s.team != team && s.models > 0)
            .map(|s| s.id)
            .collect();
        let mut dead = Vec::new();
        for id in inside {
            if self.hurt_every_man_and_record(id, dmg, source) {
                dead.push(id);
            }
            self.note_under_attack(id);
        }
        self.cleanup_dead_squads(dead);
    }

    /// BUG-168. Flame squad `attacker_id` just fired at the garrison of house `building_id`:
    /// the retail flame damage that lands on the house. The sim's flamethrowers fire far
    /// more often than the retail weapon (and a whole squad fires them), so the house is
    /// burned at the retail rate ([`crate::FLAME_HOUSE_DPS`]) for the time since this
    /// squad's last volley at it, one retail burst cycle at most.
    pub(crate) fn m60_flame_volley_on_house(
        &mut self,
        attacker_id: SquadId,
        building_id: u32,
    ) -> f32 {
        let tick = self.tick;
        let cycle = crate::building_fire::flame_cycle_ticks();
        let elapsed = match self.m60.flame_on_house.get(&attacker_id) {
            Some(&(bid, last)) if bid == building_id => tick.saturating_sub(last).min(cycle),
            _ => cycle,
        };
        self.m60
            .flame_on_house
            .insert(attacker_id, (building_id, tick));
        crate::FLAME_HOUSE_DPS * elapsed as f32 * crate::SIM_DT
    }
}
