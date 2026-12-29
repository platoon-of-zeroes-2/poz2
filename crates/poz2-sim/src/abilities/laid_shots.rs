//! Ability shots of guns fixed in their hull: the hull comes round first.
//!
//! A StuG III E's critical shot and an ISU-152's concrete-piercing round left the gun the moment
//! they were clicked, sideways or backwards. Retail holds the ability until its unit faces the
//! target within `ability_bag/facing_angle`. So does [`SimWorld::step_laid_shot`], and nothing
//! is paid before the gun is laid: an order, a dead target or a wrecked gun calls the shot off
//! for free. A barrage (Bunker Buster) waits the same way before it is paid
//! ([`SimWorld::step_barrages`]).

use poz2_map::portable_math::PortableMath;

use crate::abilities::ability_effects::accessory_shot;
use crate::abilities::squad_kit_actions::PendingKitAbility;
use crate::vehicles::vehicle_facing::{
    aim_vehicle_gun, casemate_fire_cone_rad, face_or_turn, vehicle_casemate_half_arc_rad,
};
use crate::*;

/// `ability_bag/facing_angle` (deg) of every ability of
/// [`crate::abilities::ability_effects::ACCESSORY_SHOTS`]. Generated from the installed game:
/// `cargo test -p poz2-sim --lib print_shot_facing -- --ignored --nocapture`.
pub const SHOT_FACING_DEG: &[(&str, f32)] = &[
    ("aec_tread_shot_vet_0_mp", 5.0),
    ("aec_tread_shot_vet_1mp", 5.0),
    ("m5_stuart_damage_engine", 5.0),
    ("stug_e_critical_shots_mp", 5.0),
    ("sniper_boys_anti_tank_critical_shot_mp", 5.0),
    ("pershing_hvap_piercing_shot_ability", 360.0),
    ("firefly_tulip_rocket_barrage_skill_shot_mp", 360.0),
    ("isu152_concrete_piercing_round_mp", 10.0),
    ("puma_aimed_shot_mp", 180.0),
    ("b4_203mm_direct_fire_mp", 10.0),
    ("avre_spigot_mortar_attack_mp", 360.0),
    ("avre_spigot_mortar_attack_vet_3_mp", 360.0),
    ("is2_fragmentation_he_mp", 2.0),
    ("m8_canister_shot", 5.0),
    ("pm_airborne_assassinate_shot", 20.0),
    ("sniper_incendiary_round_mp", 20.0),
];

/// How far off the target (rad) the hull of `sq` may point when it fires ability `stem`.
/// `None` for anything but a special shot of a gun fixed in its hull.
fn shot_facing(sq: &Squad, stem: &str) -> Option<f32> {
    let half = vehicle_casemate_half_arc_rad(sq)?;
    accessory_shot(stem)?;
    let deg = SHOT_FACING_DEG
        .iter()
        .find(|(s, _)| *s == stem)
        .map_or(half.to_degrees(), |(_, deg)| *deg);
    Some(deg.to_radians().min(half))
}

/// Whether `sq` has to come round before it fires ability `stem` at `at`.
pub(crate) fn must_lay_first(sq: &Squad, stem: &str, at: (f32, f32)) -> bool {
    shot_facing(sq, stem).is_some_and(|within| !points_at(sq, bearing(sq, at), within))
}

fn bearing(sq: &Squad, at: (f32, f32)) -> f32 {
    (at.0 - sq.x).patan2(at.1 - sq.z)
}

fn points_at(sq: &Squad, yaw: f32, within: f32) -> bool {
    wrap_angle(yaw - sq.facing_yaw).abs() <= within
        && wrap_angle(yaw - sq.turret_yaw).abs() <= casemate_fire_cone_rad()
}

impl SimWorld {
    /// Squad `id` stands in reach of `at` with ability `p` pending: turn its gun there when it
    /// is one that has to be laid. `true` while the shot has to wait.
    pub(crate) fn step_laid_shot(
        &mut self,
        id: SquadId,
        p: &PendingKitAbility,
        at: (f32, f32),
    ) -> bool {
        let gone = p
            .target_squad
            .is_some_and(|t| self.squads.get(&t).is_none_or(|t| t.models == 0));
        let Some(sq) = self.squads.get_mut(&id) else {
            return false;
        };
        let Some(within) = shot_facing(sq, &p.stem) else {
            return false;
        };
        if gone || sq.main_gun_destroyed || sq.is_disarmed() {
            self.m23.pending_abilities.remove(&id);
            return true;
        }
        sq.waypoints.clear();
        sq.target_pos = None;
        sq.desired_facing = None;
        sq.cur_speed = 0.0;
        if sq.crew_shocked_ticks > 0 {
            return true;
        }
        let yaw = bearing(sq, at);
        if wrap_angle(yaw - sq.facing_yaw).abs() > within {
            face_or_turn(sq, yaw);
        }
        if wrap_angle(yaw - sq.facing_yaw).abs() <= within {
            aim_vehicle_gun(sq, yaw);
        }
        !points_at(sq, yaw, within)
    }

    /// Whether the main gun of squad `id` is being laid for a special shot or a barrage: it
    /// fires at nothing else meanwhile, and is not swung away.
    pub(crate) fn lays_for_ability(&self, id: SquadId) -> bool {
        let Some(sq) = self.squads.get(&id) else {
            return false;
        };
        let pending = self.m23.pending_abilities.get(&id);
        let shot = pending.is_some_and(|p| shot_facing(sq, &p.stem).is_some());
        let barrage = sq.pending_barrage.is_some() && vehicle_casemate_half_arc_rad(sq).is_some();
        (shot || barrage) && sq.waypoints.is_empty() && sq.target_pos.is_none()
    }

    /// How far off its target (deg) the hull of `sq` may point when it fires barrage `stem`:
    /// `None` when its gun is not fixed in the hull, or the shells come from elsewhere.
    pub(crate) fn casemate_barrage_facing(&self, sq: &Squad, stem: &str) -> Option<f32> {
        vehicle_casemate_half_arc_rad(sq)?;
        Some(self.squad_barrage(sq, stem)?.facing_deg)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::abilities::ability_effects::ACCESSORY_SHOTS;
    use crate::abilities::execution_audit_tests::{self, put, range_world, spawn};
    use crate::combat::veterancy_and_ballistics_tests::{Live, live};
    use std::f32::consts::{FRAC_PI_2, PI};

    fn retail_facing(l: &Live) -> Vec<(&'static str, f32)> {
        let mut paths: Vec<&str> = l.vfs.iter().map(|e| e.vfs_path.as_str()).collect();
        paths.sort_unstable();
        ACCESSORY_SHOTS
            .iter()
            .map(|s| {
                let file = format!("/{}.rgd", s.stem);
                let path = paths
                    .iter()
                    .find(|p| p.contains("abilities/") && p.ends_with(&file))
                    .unwrap_or_else(|| panic!("no {file}"));
                let deg = l
                    .rgd(path)
                    .root
                    .get_path(&["ability_bag", "facing_angle"])
                    .and_then(poz2_rgd::RgdValue::as_f32)
                    .unwrap_or_else(|| panic!("no facing_angle in {path}"));
                (s.stem, deg)
            })
            .collect()
    }

    #[test]
    #[ignore]
    fn print_shot_facing() {
        if let Some(l) = live() {
            println!("{:#?}", retail_facing(&l));
        }
    }

    #[test]
    fn live_shot_facing_is_retails() {
        let Some(l) = live() else { return };
        assert_eq!(retail_facing(&l), SHOT_FACING_DEG);
    }

    /// `stem` of player 0 at the origin looking along +z, that shoots only when told to, and a
    /// tank of player 1 at `at` that never shoots.
    fn gunnery(l: &Live, stem: &str, at: (f32, f32)) -> Option<(SimWorld, SquadId, SquadId)> {
        let army = execution_audit_tests::army_of(&l.db, stem);
        let mut w = range_world(&l.db, army, 41);
        w.points.clear();
        let id = spawn(&mut w, l, 0, stem, 0.0, 0.0, 0.0)?;
        let sq = w.squads.get_mut(&id)?;
        (sq.hold_fire, sq.vision_radius, sq.vet_level) = (true, 200.0, 5);
        let axis = matches!(army, Faction::Wehrmacht | Faction::Okw);
        let foe = if axis {
            "t_34_76_squad_mp"
        } else {
            "panzer_iv_squad_mp"
        };
        let foe = spawn(&mut w, l, 1, foe, at.0, at.1, 0.0)?;
        let sq = w.squads.get_mut(&foe)?;
        (sq.hold_fire, sq.model_hps) = (true, vec![9000.0]);
        Some((w, id, foe))
    }

    /// Rounds of its own that `id` has in the air or fired this tick.
    fn rounds(w: &SimWorld, id: SquadId) -> usize {
        w.last_shots
            .iter()
            .filter(|s| s.shooter_id == Some(id))
            .count()
            + w.grenades
                .iter()
                .filter(|g| g.source_squad == Some(id))
                .count()
            + w.m23.impacts.iter().filter(|i| i.squad_id == id).count()
    }

    /// Whether `id` has paid for ability `stem`.
    fn paid(w: &SimWorld, id: SquadId, stem: &str) -> bool {
        w.squads.get(&id).is_some_and(|s| s.barrage_cd_secs > 0.0)
            || w.m23
                .squads
                .get(&id)
                .is_some_and(|s| s.ability_cooldowns.contains_key(stem))
    }

    /// No ability of a casemate leaves the gun, or costs anything, before the hull points where
    /// retail wants it.
    #[test]
    fn live_every_casemate_ability_turns_the_hull_first() {
        let Some(l) = live() else { return };
        let mut stems: Vec<&String> = l.db.squad_kits.keys().collect();
        stems.sort();
        let mut seen = Vec::new();
        for stem in stems {
            let kit = l.db.squad_kits[stem].clone();
            for a in &kit.abilities {
                let far = a.range_max.clamp(20.0, 80.0) * 0.8;
                let at = (far * 0.6, far * -0.8);
                let Some((mut w, id, foe)) = gunnery(&l, stem, at) else {
                    continue;
                };
                let sq = &w.squads[&id];
                let facing = shot_facing(sq, &a.stem)
                    .or(w.casemate_barrage_facing(sq, &a.stem).map(f32::to_radians));
                let Some(within) = facing.filter(|f| *f < FRAC_PI_2) else {
                    continue;
                };
                execution_audit_tests::grant(&mut w, id, &a.gates);
                execution_audit_tests::grant(&mut w, id, &a.display_gates);
                let who = format!("{stem} {}", a.stem);
                assert!(
                    w.activate_squad_ability(0, id, &a.stem, at, Some(foe), None),
                    "{who}: refused, {:?}",
                    w.ability_lock(&w.squads[&id], a)
                );
                let mut fired = false;
                for _ in 0..60 * SIM_TICK_HZ {
                    let sq = &w.squads[&id];
                    let off = wrap_angle(bearing(sq, at) - sq.facing_yaw).abs();
                    if paid(&w, id, &a.stem) || rounds(&w, id) > 0 {
                        assert!(off <= within + 0.02, "{who}: {off} rad off its bow");
                    }
                    if rounds(&w, id) > 0 {
                        fired = true;
                        break;
                    }
                    w.step();
                }
                assert!(fired, "{who}: it never fired");
                assert!(
                    paid(&w, id, &a.stem) || a.recharge_secs == 0.0,
                    "{who}: for free"
                );
                seen.push(who);
            }
        }
        for want in [
            "brummbar_bunker_buster_mp",
            "stug_e_critical_shots_mp",
            "isu152_concrete_piercing_round_mp",
        ] {
            assert!(seen.iter().any(|s| s.ends_with(want)), "{want} of {seen:?}");
        }
    }

    /// A shot called off before the gun is laid costs nothing.
    #[test]
    fn live_a_shot_called_off_is_free() {
        let Some(l) = live() else { return };
        const SHOT: &str = "stug_e_critical_shots_mp";
        const BARRAGE: &str = "brummbar_bunker_buster_mp";
        for (stem, ability) in [
            ("stug_iii_e_commander_squad_mp", SHOT),
            ("brummbar_squad_mp", BARRAGE),
        ] {
            for how in ["ordered elsewhere", "target dead", "gun wrecked"] {
                let at = (0.0, -30.0);
                let (mut w, id, foe) = gunnery(&l, stem, at).unwrap();
                let kit = l.db.squad_kits[stem].clone();
                let a = kit.ability(ability).unwrap();
                execution_audit_tests::grant(&mut w, id, &a.gates);
                execution_audit_tests::grant(&mut w, id, &a.display_gates);
                let bank = w.players[0].resources.munitions;
                assert!(w.activate_squad_ability(0, id, ability, at, Some(foe), None));
                w.step();
                assert!(w.lays_for_ability(id), "{stem}");
                let saved = SimWorld::from_snapshot_bytes(&w.snapshot_bytes().unwrap()).unwrap();
                assert_eq!(saved.state_hash(), w.state_hash());
                match how {
                    "ordered elsewhere" => {
                        w.apply_commands(0, &[SimCommand::Stop { squad_id: id }]);
                    }
                    "target dead" if ability == SHOT => {
                        w.squads.remove(&foe);
                    }
                    // The Bunker Buster is aimed at the ground: nobody has to stand there.
                    "target dead" => continue,
                    _ => w.squads.get_mut(&id).unwrap().main_gun_destroyed = true,
                }
                for _ in 0..20 * SIM_TICK_HZ {
                    w.step();
                    assert_eq!(rounds(&w, id), 0, "{stem}: fired although {how}");
                }
                assert!(!paid(&w, id, ability), "{stem}: paid although {how}");
                assert!(
                    w.players[0].resources.munitions >= bank,
                    "{stem}: paid although {how}"
                );
                assert!(!w.lays_for_ability(id));
            }
        }
    }

    /// An enemy before its gun does not keep a casemate from coming round for its special shot.
    #[test]
    fn live_a_special_shot_goes_before_the_next_target() {
        let Some(l) = live() else { return };
        let (mut w, id, foe) = gunnery(&l, "stug_iii_e_commander_squad_mp", (0.0, -30.0)).unwrap();
        let near = spawn(&mut w, &l, 1, "conscript_squad_mp", 0.0, 20.0, PI).unwrap();
        let sq = w.squads.get_mut(&near).unwrap();
        (sq.hold_fire, sq.model_hps) = (true, vec![9000.0; sq.models as usize]);
        w.squads.get_mut(&id).unwrap().hold_fire = false;
        put(&mut w, id, 0.0, 0.0, 0.0);
        let at = (0.0, -30.0);
        let kit = l.db.squad_kits["stug_iii_e_commander_squad_mp"].clone();
        let a = kit.ability("stug_e_critical_shots_mp").unwrap();
        execution_audit_tests::grant(&mut w, id, &a.gates);
        execution_audit_tests::grant(&mut w, id, &a.display_gates);
        assert!(w.activate_squad_ability(0, id, &a.stem, at, Some(foe), None));
        for _ in 0..15 * SIM_TICK_HZ {
            w.step();
            if paid(&w, id, &a.stem) {
                return;
            }
        }
        panic!("it never came round");
    }
}
