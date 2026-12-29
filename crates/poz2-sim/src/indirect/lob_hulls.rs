//! Shells the lobbing tank guns (Brummbär, Sherman 105 mm bulldozer, StuG III E) put on a
//! vehicle.
//!
//! Retail rolls accuracy when the gun fires; a round that hits then flies to its vehicle,
//! wherever that drives, and meets the plate it finds there. The sim used to deal the damage in
//! the tick of the shot. A round that misses scatters like one fired at the ground, and needs
//! nothing from this file but its flight.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::{
    DamageSource, IntelBulletinId, SimWorld, Squad, SquadId, SquadRole, TickerKind, WeaponStats,
    det_roll, is_rear_armor_hit, penetration_ratio, shot_penetrates,
};

/// A shell in the air that will strike its vehicle.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LobHull {
    pub vehicle: SquadId,
    /// Where the gun stood: the side the shell comes from.
    pub from: (f32, f32),
    /// The gun's penetration at the range it fired from.
    pub pen: f32,
    /// What the shell does when it goes through the plate, and when it glances off.
    pub damage: f32,
    pub deflected: f32,
}

/// A shell in the air at an empty gun its squad was ordered to break.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LobDrop {
    /// `DroppedWeapon::id`.
    pub drop: u32,
    /// What the shell does to it: whether it goes through was rolled when it was fired.
    pub damage: f32,
}

/// Lobbed shells on their way to a vehicle or an empty gun, by `ActiveGrenade::id`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct LobHulls {
    hulls: BTreeMap<u32, LobHull>,
    #[serde(default)]
    drops: BTreeMap<u32, LobDrop>,
}

/// What a [`LobHull`] did to its vehicle.
#[derive(Debug, Clone, Copy)]
pub(crate) struct LobStrike {
    pub vehicle: SquadId,
    pub damage: f32,
    penetrated: bool,
    rear: bool,
}

/// The projectile `gun` lobs with its main gun; `None` for a gun that fires flat.
fn lobbed_projectile(gun: &Squad) -> Option<&'static str> {
    if crate::vehicles::howitzer_motor_carriage::is_m8_howitzer_weapon(&gun.weapon) {
        return Some(crate::vehicles::howitzer_motor_carriage::M8_SHELL_PROJECTILE);
    }
    crate::squads::retail_roster_tables::fire_rule(&gun.retail_squad, &gun.weapon)
        .map(|r| r.lob_projectile)
        .filter(|p| !p.is_empty())
}

impl SimWorld {
    /// Shell `id` will strike `hull`.
    pub(crate) fn lob_at_hull(&mut self, id: u32, hull: LobHull) {
        self.lob_hulls.hulls.insert(id, hull);
    }

    /// Shell `id` will strike an empty gun.
    pub(crate) fn lob_at_drop(&mut self, id: u32, drop: LobDrop) {
        self.lob_hulls.drops.insert(id, drop);
    }

    /// Shell `id` arrives: the empty gun it was meant for takes it, if it still stands.
    pub(crate) fn lob_drop_struck(&mut self, id: u32) {
        if let Some(d) = self.lob_hulls.drops.remove(&id) {
            self.hurt_dropped_weapon(d.drop, d.damage);
        }
    }

    /// Lobbed shells follow the vehicles they will strike. One whose vehicle is gone lands
    /// where it was.
    pub(crate) fn step_lob_hulls(&mut self) {
        if self.lob_hulls.hulls.is_empty() {
            return;
        }
        let (grenades, squads) = (&mut self.grenades, &self.squads);
        let arcs = &mut self.m53.shell_arcs;
        self.lob_hulls.hulls.retain(|id, hull| {
            let shell = grenades.iter_mut().find(|g| g.id == *id);
            let vehicle = squads
                .get(&hull.vehicle)
                .filter(|v| v.models > 0 && v.boarded_in.is_none());
            let (Some(g), Some(v)) = (shell, vehicle) else {
                return false;
            };
            (g.target_x, g.target_z) = (v.x, v.z);
            if let Some(arc) = arcs.get_mut(id) {
                arc.to = (v.x, v.z);
            }
            true
        });
    }

    /// Shell `id` arrives: the hull it strikes, by the plate it meets there and then.
    pub(crate) fn lob_hull_struck(&mut self, id: u32) -> Option<LobStrike> {
        let hull = self.lob_hulls.hulls.remove(&id)?;
        let v = self.squads.get(&hull.vehicle)?;
        let rear = is_rear_armor_hit(hull.from.0, hull.from.1, v.x, v.z, v.facing_yaw);
        let vet = v.vet_mods();
        let mut armor = vet.armor(if rear { v.armor_rear } else { v.armor_front });
        if v.role == SquadRole::LightTank && self.has_bulletin(v.owner, IntelBulletinId::TankArmor)
        {
            armor *= crate::TANK_ARMOR_BULLETIN_MULT;
        }
        let roll = det_roll(self.tick, hull.vehicle, 0x10b ^ id);
        let penetrated = shot_penetrates(roll, penetration_ratio(hull.pen, armor));
        let damage = if penetrated {
            hull.damage
        } else {
            hull.deflected
        } * vet.received_damage_mult;
        Some(LobStrike {
            vehicle: hull.vehicle,
            damage,
            penetrated,
            rear,
        })
    }

    /// The tickers and the critical of `strike`, after its damage. (A hull the shell kills is
    /// wrecked: blasts never leave one abandoned, unlike a flat shot's lethal hit.)
    pub(crate) fn lob_hull_after(&mut self, strike: LobStrike) {
        let Some(v) = self.squads.get(&strike.vehicle).filter(|v| v.models > 0) else {
            return;
        };
        let (x, z) = (v.x, v.z);
        let health = (v.total_hp() / v.max_hp().max(1.0)).clamp(0.0, 1.0);
        if !strike.penetrated {
            self.push_ticker(x, z, "DEFLECTED!", TickerKind::Bounce);
            return;
        }
        if strike.rear {
            self.push_ticker(x, z, "REAR PEN!", TickerKind::Penetration);
        }
        let roll = det_roll(self.tick, strike.vehicle, 0x10c);
        self.roll_vehicle_criticals(strike.vehicle, health, roll);
    }

    /// Shell `id` of `source`, when it left a lobbing main gun, hurts buildings, bunkers and
    /// house walls by that gun's own numbers instead of its ordnance class's. `true` when it did
    /// leave one.
    pub(crate) fn note_lobbed_shell(
        &mut self,
        id: u32,
        source: &DamageSource,
        damage: f32,
    ) -> bool {
        let gun = source.squad_id.and_then(|s| self.squads.get(&s));
        let (Some(gun), Some(arc)) = (gun, self.m53.shell_arcs.get(&id)) else {
            return false;
        };
        if lobbed_projectile(gun) != Some(arc.projectile_stem.as_str()) {
            return false;
        }
        let shell = WeaponStats {
            damage,
            ..gun.weapon.clone()
        };
        self.note_blast_shell(&shell);
        true
    }

    /// Hitpoints of the base buildings `team` can shell. A gun that lobs learns from what its
    /// shell took off them, as a flat gun does from its volley.
    pub(crate) fn hostile_building_hp(&self, team: crate::TeamId) -> f32 {
        self.buildings
            .iter()
            .filter(|b| b.team != team)
            .map(|b| b.hp.max(0.0))
            .sum()
    }

    /// Mix the shells into the state hash.
    pub(crate) fn hash_lob_hulls(&self, h: &mut u64) {
        for (id, d) in &self.lob_hulls.drops {
            for v in [*id, d.drop, d.damage.to_bits()] {
                *h = (*h ^ u64::from(v)).wrapping_mul(0x0000_0100_0000_01b3);
            }
        }
        for (id, l) in &self.lob_hulls.hulls {
            for v in [
                *id,
                l.vehicle,
                l.from.0.to_bits(),
                l.from.1.to_bits(),
                l.pen.to_bits(),
                l.damage.to_bits(),
                l.deflected.to_bits(),
            ] {
                *h = (*h ^ u64::from(v)).wrapping_mul(0x0000_0100_0000_01b3);
            }
        }
    }
}
