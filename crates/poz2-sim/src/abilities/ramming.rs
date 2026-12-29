//! The T-34/76's ram: what the charge and the crash do to both tanks.
//!
//! Retail `t-34_ramming_ability_mp`. The rammer pays for it: the blow takes its main gun and
//! its tracks (`ram_self_weapon`), and the charge its engine even when it hits nobody. The
//! rammed vehicle loses health, its engine when the blow goes through the plate, and its crew
//! is shaken either way (`ram_target_weapon`). It keeps its gun.

use super::squad_kit_actions::{KIT_RAM_CONTACT_M, KitRam};
use crate::vehicles::vehicle_criticals::VehicleCritical;
use crate::*;

/// The numbers of one retail ramming ability and of its two weapons.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RetailRam {
    pub ability: &'static str,
    /// `speed_maximum_modifier` while it charges.
    pub speed_mult: f32,
    /// Seconds from the start of the charge until the rammer's own engine gives
    /// (`start_self_actions/delay`), whether it struck anything or not.
    pub self_engine_secs: f32,
    /// `ram_self_weapon`: `weapon_bag/damage`.
    pub self_damage: f32,
    /// `ram_target_weapon`: `weapon_bag/damage`.
    pub target_damage: f32,
    /// `weapon_bag/penetration`, the same at every distance.
    pub target_penetration: f32,
    /// `weapon_bag/deflection/deflection_damage_multiplier`.
    pub deflection_mult: f32,
}

/// Generated from the installed game:
/// `cargo test -p poz2-sim --lib print_retail_ram -- --ignored --nocapture`.
pub const RETAIL_T34_RAM: RetailRam = RetailRam {
    ability: "t-34_ramming_ability_mp",
    speed_mult: 2.0,
    self_engine_secs: 2.5,
    self_damage: 160.0,
    target_damage: 160.0,
    target_penetration: 160.0,
    deflection_mult: 0.5,
};

/// Whether the engine or the tracks of `sq` are hurt: retail refuses the ram to such a tank
/// (`requirements/required_all_in_list`, one `required_critical` for each).
pub(crate) fn too_damaged_to_ram(sq: &Squad) -> bool {
    sq.engine_damaged || sq.engine_destroyed || sq.engine_damaged_ticks > 0
}

impl SimWorld {
    /// One tick of every ram under way: the charge, and the crash at the end of it.
    pub(crate) fn step_kit_rams(&mut self) {
        self.step_ram_engines();
        let rams: Vec<(SquadId, KitRam)> =
            self.m23.rams.iter().map(|(k, v)| (*k, v.clone())).collect();
        for (id, mut ram) in rams {
            ram.secs_left -= SIM_DT;
            let Some((sx, sz, retreating, owner, role)) = self
                .squads
                .get(&id)
                .map(|s| (s.x, s.z, s.retreating, s.owner, s.role))
            else {
                self.m23.rams.remove(&id);
                continue;
            };
            let target = self
                .squads
                .get(&ram.target)
                .filter(|t| t.models > 0)
                .map(|t| (t.x, t.z));
            let Some((tx, tz)) = target.filter(|_| ram.secs_left > 0.0 && !retreating) else {
                self.m23.rams.remove(&id);
                self.end_kit_buff(id, &ram.stem);
                continue;
            };
            if dist_sq(sx, sz, tx, tz) <= KIT_RAM_CONTACT_M * KIT_RAM_CONTACT_M {
                self.m23.rams.remove(&id);
                // The crash takes the tracks: nothing is left of the engine to give.
                self.m23.ram_engines.remove(&id);
                self.end_kit_buff(id, &ram.stem);
                let source = DamageSource::labeled(owner, "RAM", role, false);
                self.ram_strikes(id, ram.target, (sx, sz), &source);
                self.push_ticker(tx, tz, "RAMMED!", TickerKind::Critical);
                continue;
            }
            if let Some(me) = self.squads.get_mut(&id) {
                me.waypoints = vec![(tx, tz)];
                me.target_pos = Some((tx, tz));
            }
            self.m23.rams.insert(id, ram);
        }
    }

    /// The engine does not stand the charge: not when the ram misses, is called off or loses
    /// its mark.
    fn step_ram_engines(&mut self) {
        let squads = &self.squads;
        let mut gave = Vec::new();
        self.m23.ram_engines.retain(|id, secs| {
            let Some(tank) = squads.get(id).filter(|s| s.models > 0) else {
                return false;
            };
            *secs -= SIM_DT;
            if *secs > 0.0 {
                return true;
            }
            if !tank.engine_damaged {
                gave.push(*id);
            }
            false
        });
        for id in gave {
            self.apply_vehicle_critical(id, VehicleCritical::EngineDamaged);
        }
    }

    /// Tank `id` at `from` crashes into `target`.
    fn ram_strikes(
        &mut self,
        id: SquadId,
        target: SquadId,
        from: (f32, f32),
        source: &DamageSource,
    ) {
        let retail = &RETAIL_T34_RAM;
        let Some(t) = self.squads.get(&target) else {
            return;
        };
        let rear = is_rear_armor_hit(from.0, from.1, t.x, t.z, t.facing_yaw);
        let plate = t
            .vet_mods()
            .armor(if rear { t.armor_rear } else { t.armor_front });
        let penetrated = shot_penetrates(
            det_roll(self.tick, id, 0x7a11 ^ target),
            penetration_ratio(retail.target_penetration, plate),
        );
        let mut dead = Vec::new();
        let damage = if penetrated {
            retail.target_damage
        } else {
            retail.target_damage * retail.deflection_mult
        };
        if self.hurt_and_record(target, damage, source) {
            dead.push(target);
        } else {
            self.apply_vehicle_critical(target, VehicleCritical::CrewShocked);
            if penetrated {
                self.apply_vehicle_critical(target, VehicleCritical::EngineDamaged);
                if let Some(t) = self.squads.get_mut(&target) {
                    t.engine_damaged_ticks = t.engine_damaged_ticks.max(ENGINE_SNARE_TICKS);
                }
            }
        }
        if self.hurt_and_record(id, retail.self_damage, source) {
            dead.push(id);
        } else {
            self.apply_vehicle_critical(id, VehicleCritical::MainGunDestroyed);
            self.apply_vehicle_critical(id, VehicleCritical::EngineDestroyed);
            if let Some(me) = self.squads.get_mut(&id) {
                me.waypoints.clear();
                me.target_pos = None;
                me.cur_speed = 0.0;
                me.order = OrderKind::None;
            }
        }
        self.cleanup_dead_squads(dead);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use poz2_rgd::{RgdTable, RgdValue};

    const ABILITY: &str =
        "attrib/abilities/soviet/modal_ability/ramming_abilities/t-34_ramming_ability_mp.rgd";

    fn number(root: &RgdTable, keys: &[&str]) -> f32 {
        root.get_path(keys)
            .and_then(RgdValue::as_f32)
            .unwrap_or_else(|| panic!("no {keys:?}"))
    }

    /// Every table below `t`, itself included.
    fn tables<'a>(t: &'a RgdTable, out: &mut Vec<&'a RgdTable>) {
        out.push(t);
        for e in &t.entries {
            if let RgdValue::Table(sub) | RgdValue::List(sub) = &e.value {
                tables(sub, out);
            }
        }
    }

    /// The criticals named anywhere below `t`.
    fn criticals(t: &RgdTable) -> Vec<String> {
        let mut all = Vec::new();
        tables(t, &mut all);
        all.iter()
            .filter_map(|t| t.get_path(&["critical"]))
            .filter_map(|v| v.as_str().map(crate::squad_kits::ref_stem))
            .collect()
    }

    struct Live {
        table: RetailRam,
        self_hit: Vec<String>,
        charge: Vec<String>,
        through: Vec<String>,
        glanced: Vec<String>,
    }

    fn live() -> Option<Live> {
        let l = crate::combat::veterancy_and_ballistics_tests::live()?;
        let ability = l.rgd(ABILITY).root;
        let bag = |keys: &[&str]| match ability.get_path(keys) {
            Some(RgdValue::Table(t) | RgdValue::List(t)) => t.clone(),
            _ => panic!("no {keys:?}"),
        };
        let start = bag(&["ability_bag", "action_list", "start_self_actions"]);
        let ram = bag(&["ability_bag", "action_list", "start_target_actions"]);
        let mut all = Vec::new();
        tables(&start, &mut all);
        let find = |keys: &[&str]| {
            all.iter()
                .find_map(|t| t.get_path(keys).and_then(RgdValue::as_f32))
                .unwrap_or_else(|| panic!("no {keys:?}"))
        };
        let mut below = Vec::new();
        tables(&ram, &mut below);
        let weapon = |key: &str| {
            let stem = below
                .iter()
                .find_map(|t| t.get_path(&[key]).and_then(RgdValue::as_str))
                .map(crate::squad_kits::ref_stem)
                .unwrap_or_else(|| panic!("no {key}"));
            l.rgd(&l.weapons[&stem]).root
        };
        let (me, him) = (weapon("ram_self_weapon"), weapon("ram_target_weapon"));
        let pen = ["near", "mid", "far"].map(|b| number(&him, &["weapon_bag", "penetration", b]));
        assert!(
            pen.iter().all(|p| *p == pen[0]),
            "one penetration at every distance"
        );
        for w in [&me, &him] {
            assert_eq!(
                number(w, &["weapon_bag", "damage", "min"]),
                number(w, &["weapon_bag", "damage", "max"])
            );
        }
        let below = |w: &RgdTable, keys: &[&str]| match w.get_path(keys) {
            Some(RgdValue::Table(t) | RgdValue::List(t)) => criticals(t),
            _ => panic!("no {keys:?}"),
        };
        Some(Live {
            table: RetailRam {
                ability: RETAIL_T34_RAM.ability,
                speed_mult: find(&["speed_maximum_modifier", "value"]),
                self_engine_secs: find(&["delay", "delay"]),
                self_damage: number(&me, &["weapon_bag", "damage", "max"]),
                target_damage: number(&him, &["weapon_bag", "damage", "max"]),
                target_penetration: pen[0],
                deflection_mult: number(
                    &him,
                    &["weapon_bag", "deflection", "deflection_damage_multiplier"],
                ),
            },
            self_hit: below(&me, &["weapon_bag", "damage", "on_penetrated_actions"]),
            charge: criticals(&start),
            through: below(&him, &["weapon_bag", "damage", "on_penetrated_actions"]),
            glanced: below(&him, &["weapon_bag", "deflection", "on_deflected_actions"]),
        })
    }

    #[test]
    #[ignore]
    fn print_retail_ram() {
        if let Some(l) = live() {
            println!("{:#?}", l.table);
        }
    }

    /// The table is what the installed game says, and so is who suffers which critical.
    #[test]
    fn live_the_ram_matches_the_installed_game() {
        let Some(l) = live() else { return };
        assert_eq!(l.table, RETAIL_T34_RAM);
        assert_eq!(
            l.self_hit,
            [
                "vehicle_destroy_maingun_ramming",
                "vehicle_lose_treads_or_wheels"
            ]
        );
        assert_eq!(l.charge, ["vehicle_damage_engine_rear_ramming"]);
        assert_eq!(
            l.through,
            ["vehicle_crew_shocked_pak40", "vehicle_damage_engine"]
        );
        assert_eq!(l.glanced, ["vehicle_crew_shocked_pak40"]);
    }
}
