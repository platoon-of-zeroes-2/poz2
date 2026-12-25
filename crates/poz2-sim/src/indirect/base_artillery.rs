//! The British base 25-pounders: who may call them, and the barrage at its retail pace.
//!
//! A barrage is a 45-munition smoke marker thrown by a living spotter, not a free button on the
//! command post; the standing posts and commander 25-pounders answer.
//!
//! - The British base 25-pounders ([`BaseArtilleryMode`]), carried by the command posts.
//! * **25-pounders (BUG-481).** Every round of a barrage used to leave the guns on the tick
//!   of the order. The order now drops red signal smoke on the target at once and each gun
//!   works through its own salvos, one shell per [`BASE_GUN_CYCLE_SECS`], each in the air
//!   for [`BASE_SHELL_FLIGHT_SECS`].
//!
//! Retail numbers come from `AttribArchive.sga`, patch 4.0.24336.0.

use serde::{Deserialize, Serialize};
use crate::{dist_sq, *, BuildingKind, BuildingTech, Faction, PlayerId, Squad, SquadRole};
use crate::base::base_modules::BaseModuleKind;
use crate::commanders::support_aircraft::{PendingSmokeShell, SMOKE_RUN_RADIUS_M};
use crate::indirect::shell_flight::ArtilleryArc;
use crate::protocol::FieldDefenseKind;

/// A British base artillery round (BUG-238, M66): what its blast leaves behind.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum BaseShellKind {
    /// A 25-pounder shell from a command post gun: a Light (yellow) crater at most.
    Gun,
    /// An Anvil off-map airburst (`qf_25lb_howitzer_coordinated_airburst_shell_mp`): bursts
    /// in the air, no crater.
    Airburst,
}

/// One indestructible 25-pounder fixed to a standing British command post (BUG-238, M66).
///
/// Live `AttribArchive.sga`: `british_building_1_mp` (Platoon Command Post) and
/// `british_building_2_mp` (Company Command Post) each mount one 25-pounder on every
/// `combat_ext` hardpoint (`qf_25lb_howitzer_he_shell_base_mp`, coordinated fire, smoke,
/// overwatch, direct barrage), at `origin` x -1.5 / z 6.0 on the Platoon Post and x -7.5 /
/// z 6.0 on the Company Post. The gun has no `health_ext` of its own: it stands and fires
/// while its post is whole, and falls silent when the post is wrecked. The Field HQ truck
/// carries none. So a base answers with one gun per standing post.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BritishBaseGun {
    /// The command post building the gun is fixed to.
    pub building_id: BuildingId,
    /// Which post.
    pub post: BaseModuleKind,
    /// World position of the gun.
    pub x: f32,
    pub z: f32,
    /// The post's yaw; the gun points the same way at rest.
    pub yaw: f32,
    /// High-explosive salvos this gun adds to a coordinated-fire call.
    pub salvos: u32,
}

/// Gun position (`x` right, `z` forward) in the frame of the Platoon Command Post
/// (`british_building_1_mp`): the sandbagged pit that is part of the post's own model, in its
/// front half, at the model's marker `bone_25_pounder` (`base_01.rgm`, turned half round like
/// the post). BUG-523 (M85): the guns stood in the open 9.5 m before the posts (BUG-470) and
/// the pits were empty.
pub const BRITISH_PLATOON_POST_GUN_ORIGIN: (f32, f32) = (0.35, 3.18);
/// The same marker of the Company Command Post (`british_building_2_mp`, `base_02.rgm`).
pub const BRITISH_COMPANY_POST_GUN_ORIGIN: (f32, f32) = (0.80, 6.81);

/// A British base 25-pounder fire mission. Retail the 25-pounders are hidden weapons of the
/// command posts themselves (`british_building_1_mp` hardpoints `qf_25lb_*_base_mp`), fired
/// through the posts' base abilities.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum BaseArtilleryMode {
    /// High-explosive barrage on the target.
    HighExplosive,
    /// Smoke screen over the target.
    Smoke,
    /// Counter-battery: shells on the nearest enemy artillery piece seen near the target.
    CounterBattery,
}

/// Retail numbers of one base artillery mission:
/// `(munitions, recharge s, salvos, spread m (twice the scatter), blast radius m, damage)`.
///
/// - High explosive: a spotter's coordinated-fire marker (45 MU, `recharge_time` 80; a
///   commander 25-pounder with fire support 150). The tuple's salvos are the Platoon
///   Command Post's hidden `qf_25lb_coordinated_fire_base_mp` (`num_salvo` 4); the Company
///   Post adds 5, each commander 25-pounder 6 and Anvil 4 airbursts
///   ([`crate::indirect::base_artillery::british_he_mission`]). Shell
///   `qf_25lb_howitzer_coordinated_fire_he_shell_base_accurate_mp` 160 damage, radius 6,
///   `distance_scatter_max` 5; the Company Post's gun scatters 12. BUG-481 (M84b): both
///   guns now use the 12 m circle, the 5 m one dropped every shell on the flare.
/// - Smoke: `qf_25lb_smoke_screen_base_mp` (0 MU, `recharge_time` 90, 4 salvos).
/// - Counter-battery: `howitzer_counter_barrage_commander_mp` ("Counter Battery", 30 MU,
///   `recharge_time` 90, radius 250); shell `qf_25lb_howitzer_counter_battery_he_shell_base_mp`
///   160 damage, radius 6, `distance_scatter_max` 9.25.
pub fn base_artillery_mission(mode: BaseArtilleryMode) -> (f32, f32, u32, f32, f32, f32) {
    match mode {
        BaseArtilleryMode::HighExplosive => (45.0, 80.0, 4, 24.0, 6.0, 160.0),
        BaseArtilleryMode::Smoke => (0.0, 90.0, 4, 10.0, SMOKE_RUN_RADIUS_M, 0.0),
        BaseArtilleryMode::CounterBattery => (30.0, 90.0, 4, 18.5, 6.0, 160.0),
    }
}

/// Counter-battery reach around the clicked point (`howitzer_counter_barrage_commander_mp`
/// radius 250 m).
pub const BASE_COUNTER_BATTERY_RADIUS_M: f32 = 250.0;
/// Seconds between a smoke-screen order and its first shell landing (high explosive:
/// [`crate::base::base_retreat`]).
pub const BASE_ARTILLERY_DELAY_SECS: f32 = 3.0;
/// Seconds between smoke salvos: the shell weapon's `fire/wind_up` 0.7 + `wind_down` 1.4.
pub const BASE_ARTILLERY_INTERVAL_SECS: f32 = 2.1;

impl SimWorld {
    /// BUG-238 (M66): the indestructible 25-pounders fixed to `player_id`'s standing
    /// British command posts, one per post (see [`BritishBaseGun`]). Empty for other armies
    /// and before a post stands; a wrecked post's gun is gone until it is rebuilt.
    pub fn british_base_guns(&self, player_id: PlayerId) -> Vec<BritishBaseGun> {
        let british = self
            .players
            .get(player_id as usize)
            .is_some_and(|p| p.faction == Faction::British);
        if !british {
            return Vec::new();
        }
        let mut out = Vec::new();
        for (post, origin, salvos) in [
            (
                BaseModuleKind::BritishPlatoonPost,
                BRITISH_PLATOON_POST_GUN_ORIGIN,
                crate::indirect::base_artillery::BRITISH_PLATOON_POST_SALVOS,
            ),
            (
                BaseModuleKind::BritishCompanyPost,
                BRITISH_COMPANY_POST_GUN_ORIGIN,
                crate::indirect::base_artillery::BRITISH_COMPANY_POST_SALVOS,
            ),
        ] {
            if !self.has_building_tech(player_id, post.tech()) {
                continue;
            }
            let Some(kind) = post.building() else {
                continue;
            };
            let Some(b) = self
                .buildings
                .iter()
                .filter(|b| b.owner == player_id && b.kind == kind && b.is_complete() && b.hp > 0.0)
                .min_by_key(|b| b.id)
            else {
                continue;
            };
            // Building frame: +x right, +z forward along the yaw (`sin`, `cos`).
            let (fx, fz) = (b.yaw.sin(), b.yaw.cos());
            let (rx, rz) = (fz, -fx);
            out.push(BritishBaseGun {
                building_id: b.id,
                post,
                x: b.x + rx * origin.0 + fx * origin.1,
                z: b.z + rz * origin.0 + fz * origin.1,
                yaw: b.yaw,
                salvos,
            });
        }
        out
    }

    /// Recharge left on `player_id`'s base artillery `mode` (s).
    pub fn base_artillery_cooldown(&self, player_id: PlayerId, mode: BaseArtilleryMode) -> f32 {
        self.m22
            .artillery_cd
            .get(&(player_id, mode))
            .copied()
            .unwrap_or(0.0)
    }

    /// Whether `player_id` may call the base artillery mission `mode`. BUG-109 (M58):
    /// retail `howitzer_counter_barrage_commander_mp` requires the player upgrade
    /// `counter_battery`, which only the commander passive
    /// [`crate::squads::retail_roster_tables::BRITISH_COUNTER_BATTERY_PASSIVE`] grants. No commander of patch
    /// 4.0.24336.0 lists that passive, so in a retail match the mission never unlocks; the
    /// sim offered it to every British player with a Platoon Command Post.
    pub fn base_artillery_unlocked(&self, player_id: PlayerId, mode: BaseArtilleryMode) -> bool {
        match mode {
            BaseArtilleryMode::CounterBattery => {
                self.active_retail_commander(player_id).is_some_and(|c| {
                    c.abilities
                        .iter()
                        .any(|a| a.rgd_path == crate::squads::retail_roster_tables::BRITISH_COUNTER_BATTERY_PASSIVE)
                })
            }
            BaseArtilleryMode::HighExplosive | BaseArtilleryMode::Smoke => true,
        }
    }

    /// The British base 25-pounders fire `mode` at `(x, z)`: the Platoon Command Post must be
    /// researched, built and whole (a wrecked post fires nothing), the mode off recharge and
    /// paid for, and the target seen. High explosive is not a free button on the post: a
    /// living spotter (Infantry Section pyrotechnics, Artillery Officer, British sniper,
    /// Forward Assembly, or a commander 25-pounder with fire support) must call it for 45
    /// munitions, and every standing post and commander 25-pounder answers
    /// ([`crate::indirect::base_artillery::british_he_mission`]). Counter-battery picks the nearest enemy artillery seen within
    /// [`BASE_COUNTER_BATTERY_RADIUS_M`] of the click.
    pub(crate) fn fire_base_artillery(
        &mut self,
        player_id: PlayerId,
        mode: BaseArtilleryMode,
        x: f32,
        z: f32,
    ) {
        let Some((team, faction)) = self
            .players
            .get(player_id as usize)
            .map(|p| (p.team, p.faction))
        else {
            return;
        };
        if faction != Faction::British {
            return;
        }
        // BUG-109 (M58): Counter Battery needs the commander's `counter_battery` upgrade.
        if !self.base_artillery_unlocked(player_id, mode) {
            self.push_ticker(
                x,
                z,
                "NEEDS THE COUNTER BATTERY DOCTRINE!",
                TickerKind::Bounce,
            );
            return;
        }
        let he = if mode == BaseArtilleryMode::HighExplosive {
            if crate::indirect::base_artillery::british_he_mission(self, player_id).is_none() {
                return;
            }
            // The marker is thrown by a spotter: it must reach the target. Retail
            // `can_target_in_fow` is true, so the fog does not stop the call.
            match crate::indirect::base_artillery::british_he_mission_at(self, player_id, x, z) {
                Some(m) => Some(m),
                None => {
                    self.push_ticker(x, z, "NO SPOTTER IN RANGE!", TickerKind::Bounce);
                    return;
                }
            }
        } else {
            if !crate::indirect::base_artillery::british_post_standing(
                self,
                player_id,
                BaseModuleKind::BritishPlatoonPost,
            ) {
                return;
            }
            None
        };
        if self.base_artillery_cooldown(player_id, mode) > 0.0 {
            return;
        }
        if he.is_none() && !self.is_point_visible_to_team(team, x, z) {
            self.push_ticker(
                x,
                z,
                DoctrineTargetBlock::FogOfWar.ticker_text(),
                TickerKind::Bounce,
            );
            return;
        }
        let (mun, recharge, shells, spread, radius, damage) = base_artillery_mission(mode);
        let recharge = he.map_or(recharge, |m| m.recharge_secs);
        if self.players[player_id as usize].resources.munitions < mun {
            return;
        }
        let (tx, tz) = if mode == BaseArtilleryMode::CounterBattery {
            match self.nearest_enemy_artillery(team, x, z, BASE_COUNTER_BATTERY_RADIUS_M) {
                Some(p) => p,
                None => {
                    self.push_ticker(x, z, "NO ENEMY ARTILLERY!", TickerKind::Bounce);
                    return;
                }
            }
        } else {
            (x, z)
        };
        self.players[player_id as usize].resources.munitions -= mun;
        self.m22.artillery_cd.insert((player_id, mode), recharge);
        if mode == BaseArtilleryMode::Smoke {
            for i in 0..shells {
                let ox = (self.next_rand_f32() - 0.5) * spread;
                let oz = (self.next_rand_f32() - 0.5) * spread;
                self.m22.pending_smoke.push(PendingSmokeShell {
                    secs: BASE_ARTILLERY_DELAY_SECS + i as f32 * BASE_ARTILLERY_INTERVAL_SECS,
                    x: tx + ox,
                    z: tz + oz,
                    radius,
                });
            }
        } else {
            // BUG-481 (M84b): red signal smoke now, then each gun at its own pace. BUG-238
            // (M66): the shells leave the posts' own 25-pounders, Anvil's airbursts off-map.
            self.m84_call_barrage(
                player_id,
                team,
                (tx, tz),
                he.is_none().then_some(shells),
                spread * 0.5,
                radius,
                damage,
                he.map_or(0, |m| m.airburst_shells),
            );
        }
        let label = match mode {
            BaseArtilleryMode::HighExplosive => "25-POUNDER BARRAGE!",
            BaseArtilleryMode::Smoke => "25-POUNDER SMOKE!",
            BaseArtilleryMode::CounterBattery => "COUNTER-BATTERY FIRE!",
        };
        self.push_ticker(tx, tz, label, TickerKind::Critical);
    }

    /// Nearest enemy artillery `team` sees within `reach` of `(x, z)`: mortars, rocket
    /// artillery and howitzers, or a mortar pit.
    fn nearest_enemy_artillery(
        &self,
        team: TeamId,
        x: f32,
        z: f32,
        reach: f32,
    ) -> Option<(f32, f32)> {
        let squads = self
            .squads
            .iter()
            .filter(|(_, s)| {
                s.team != team
                    && s.models > 0
                    && matches!(s.role, SquadRole::Mortar | SquadRole::RocketArtillery)
            })
            .filter(|(id, _)| self.is_squad_visible_to_team(**id, team))
            .map(|(_, s)| (s.x, s.z));
        let pits = self
            .field_defenses
            .iter()
            .filter(|d| !d.destroyed && d.team != team && d.kind == FieldDefenseKind::MortarPit)
            .filter(|d| self.is_point_visible_to_team(team, d.x, d.z))
            .map(|d| (d.x, d.z));
        squads
            .chain(pits)
            .filter(|&(px, pz)| dist_sq(px, pz, x, z) <= reach * reach)
            .min_by(|a, b| dist_sq(a.0, a.1, x, z).total_cmp(&dist_sq(b.0, b.1, x, z)))
    }
}

/// `qf_25lb_coordinated_fire_order_mp` / the officer and sniper orders: 45 munitions.
pub const BRITISH_HE_MUNITIONS: f32 = 45.0;
/// Infantry Section, Artillery Officer and sniper flare (`recharge_time` 80).
pub const BRITISH_HE_UNIT_RECHARGE_SECS: f32 = 80.0;
/// Commander 25-pounder with fire support (`qf_25lb_coordinated_fire_order_mp` 150).
pub const BRITISH_HE_SUPPORT_RECHARGE_SECS: f32 = 150.0;
/// Coordinated-fire marker reach (`ability_bag/range`) of each spotter.
pub const BRITISH_HE_SECTION_RANGE_M: f32 = 30.0;
pub const BRITISH_HE_OFFICER_RANGE_M: f32 = 40.0;
pub const BRITISH_HE_SNIPER_RANGE_M: f32 = 35.0;
pub const BRITISH_HE_ASSEMBLY_RANGE_M: f32 = 50.0;
pub const BRITISH_HE_SUPPORT_RANGE_M: f32 = 250.0;
/// Commander 25-pounder salvos (`qf_25lb_coordinated_fire_mp` `num_salvo`).
pub const BRITISH_HE_SALVOS: u32 = 6;

/// One British high-explosive call: the spotter's clock and the guns that answer it.
///
/// Retail chain (`AttribArchive.sga`, 4.0.24336.0): a spotter throws a coordinated-fire
/// smoke marker (`brit_smoke_marker_coordinated_fire_mp`). On detonation it fires every
/// owned entity holding one of three hidden abilities (`ui_position` -1, never a button):
/// the Platoon Command Post's `qf_25lb_coordinated_fire_base_mp` (`num_salvo` 4), the
/// Company Command Post's `qf_25lb_coordinated_fire_base_2_mp` (5) and each commander
/// 25-pounder's `qf_25lb_coordinated_fire_mp` (6). With `company_anvil_mp` it also calls
/// four off-map `qf_25lb_howitzer_coordinated_airburst_shell_mp` (radius 20).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BritishHeMission {
    /// The shortest recharge among the living spotters (80 s or 150 s).
    pub recharge_secs: f32,
    /// 25-pounder shells from the posts and commander howitzers.
    pub gun_shells: u32,
    /// Anvil off-map airbursts.
    pub airburst_shells: u32,
}

/// Platoon Command Post salvos (`qf_25lb_coordinated_fire_base_mp`).
pub const BRITISH_PLATOON_POST_SALVOS: u32 = 4;
/// Company Command Post salvos (`qf_25lb_coordinated_fire_base_2_mp`).
pub const BRITISH_COMPANY_POST_SALVOS: u32 = 5;
/// Anvil off-map airbursts (`brit_smoke_marker_coordinated_fire_mp` `off_map_artillery`).
pub const BRITISH_ANVIL_AIRBURSTS: u32 = 4;
/// Anvil airburst `radius` of the off-map call.
pub const BRITISH_ANVIL_AIRBURST_SPREAD_RADIUS_M: f32 = 20.0;
/// `qf_25lb_howitzer_coordinated_airburst_shell_mp` `area_effect/area_info/radius`.
pub const BRITISH_ANVIL_AIRBURST_BLAST_M: f32 = 10.0;

/// Whether a squad may throw the coordinated-fire marker: alive, not retreating, not
/// pinned (`required_not required_in_state pinned`).
fn spotter_ready(sq: &Squad, player_id: PlayerId) -> bool {
    sq.owner == player_id
        && sq.models > 0
        && !sq.retreating
        && sq.garrisoned_in.is_none()
        && !sq.is_pinned()
}

/// One living British high-explosive spotter: where it stands, how far it may throw the
/// coordinated-fire marker (`ability_bag/range`) and its recharge.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BritishHeSpotter {
    pub x: f32,
    pub z: f32,
    pub range_m: f32,
    pub recharge_secs: f32,
}

/// Every living British high-explosive spotter of `player_id`. Live abilities:
/// - Infantry Section with `tommy_pyrotechnics_supplies`
///   (`qf_25lb_coordinated_fire_order_officer_mp`: 45 MU, 80 s, range 30);
/// - Artillery Officer `air_support_officer_squad_mp`
///   (`qf_25lb_coordinated_fire_order_officer_no_smoke_mp`: 45 MU, 80 s, range 40);
/// - British sniper `sniper_british_squad_mp` (`qf_25lb_coordinated_fire_order_sniper_mp`:
///   45 MU, 80 s, range 35);
/// - a finished Forward Assembly `brit_forward_hq_mp`
///   (`qf_25lb_coordinated_fire_order_fwd_hq_mp`: 45 MU, 80 s, range 50);
/// - a commander 25-pounder with `qf_25lb_fire_support_mp`
///   (`qf_25lb_coordinated_fire_order_mp`: 45 MU, 150 s, range 250).
///
/// The 3-inch mortar pit is not a spotter: its abilities are its own mortar barrages.
pub fn british_he_spotters(world: &crate::SimWorld, player_id: PlayerId) -> Vec<BritishHeSpotter> {
    let mut out = Vec::new();
    let british = world
        .players
        .get(player_id as usize)
        .is_some_and(|p| p.faction == Faction::British);
    if !british {
        return out;
    }
    for sq in world.squads.values() {
        if !spotter_ready(sq, player_id) {
            continue;
        }
        let range = if sq.retail_squad.starts_with("air_support_officer") {
            Some(BRITISH_HE_OFFICER_RANGE_M)
        } else if sq.retail_squad.starts_with("sniper_british") || sq.role == SquadRole::Sniper {
            Some(BRITISH_HE_SNIPER_RANGE_M)
        } else if sq
            .installed_upgrades
            .iter()
            .any(|u| u == "tommy_pyrotechnics_supplies")
        {
            Some(BRITISH_HE_SECTION_RANGE_M)
        } else {
            None
        };
        if let Some(range_m) = range {
            out.push(BritishHeSpotter {
                x: sq.x,
                z: sq.z,
                range_m,
                recharge_secs: BRITISH_HE_UNIT_RECHARGE_SECS,
            });
        }
        if is_commander_25_pounder(sq)
            && sq
                .installed_upgrades
                .iter()
                .any(|u| u == "qf_25lb_fire_support_mp")
        {
            out.push(BritishHeSpotter {
                x: sq.x,
                z: sq.z,
                range_m: BRITISH_HE_SUPPORT_RANGE_M,
                recharge_secs: BRITISH_HE_SUPPORT_RECHARGE_SECS,
            });
        }
    }
    for d in &world.field_defenses {
        let assembly = d.owner == player_id
            && !d.destroyed
            && d.hp > 0.0
            && d.build_progress >= 0.999
            && world.retail_placed.get(&d.id).is_some_and(|p| {
                p.ebp == "brit_forward_hq_mp" || p.ebp == "brit_forward_hq_commander_mp"
            });
        if assembly {
            out.push(BritishHeSpotter {
                x: d.x,
                z: d.z,
                range_m: BRITISH_HE_ASSEMBLY_RANGE_M,
                recharge_secs: BRITISH_HE_UNIT_RECHARGE_SECS,
            });
        }
    }
    out
}

/// Recharge of the quickest living British high-explosive spotter anywhere, or `None`
/// when nobody can call the 25-pounders (see [`british_he_spotters`]).
pub fn british_he_caster_recharge(world: &crate::SimWorld, player_id: PlayerId) -> Option<f32> {
    british_he_spotters(world, player_id)
        .iter()
        .map(|s| s.recharge_secs)
        .reduce(f32::min)
}

/// Recharge of the quickest spotter whose marker reaches `(x, z)`, or `None`.
pub fn british_he_spotter_recharge_at(
    world: &crate::SimWorld,
    player_id: PlayerId,
    x: f32,
    z: f32,
) -> Option<f32> {
    british_he_spotters(world, player_id)
        .iter()
        .filter(|s| dist_sq(s.x, s.z, x, z) <= s.range_m * s.range_m)
        .map(|s| s.recharge_secs)
        .reduce(f32::min)
}

/// A commander 25-pounder howitzer (`brit_25_pounder_howitzer_squad_mp`).
pub fn is_commander_25_pounder(sq: &Squad) -> bool {
    sq.retail_squad.contains("25_pounder_howitzer")
}

/// Whether `player_id`'s British command post `kind` is researched, built and whole.
pub fn british_post_standing(
    world: &crate::SimWorld,
    player_id: PlayerId,
    kind: crate::base::base_modules::BaseModuleKind,
) -> bool {
    world.has_building_tech(player_id, kind.tech())
        && kind.building().is_some_and(|b| {
            world
                .buildings
                .iter()
                .any(|pb| pb.owner == player_id && pb.kind == b && pb.is_complete() && pb.hp > 0.0)
        })
}

/// The guns that would answer a high-explosive call from `player_id`, with `recharge_secs`
/// as given. `None` when no gun stands.
fn british_he_guns(
    world: &crate::SimWorld,
    player_id: PlayerId,
    recharge_secs: f32,
) -> Option<BritishHeMission> {
    use crate::base::base_modules::BaseModuleKind as K;
    let mut gun_shells = 0;
    if british_post_standing(world, player_id, K::BritishPlatoonPost) {
        gun_shells += BRITISH_PLATOON_POST_SALVOS;
    }
    if british_post_standing(world, player_id, K::BritishCompanyPost) {
        gun_shells += BRITISH_COMPANY_POST_SALVOS;
    }
    let howitzers = world
        .squads
        .values()
        .filter(|s| s.owner == player_id && s.models > 0 && is_commander_25_pounder(s))
        .count() as u32;
    gun_shells += howitzers * BRITISH_HE_SALVOS;
    let airburst_shells = if world.has_building_tech(player_id, BuildingTech::BritishAnvilSpec) {
        BRITISH_ANVIL_AIRBURSTS
    } else {
        0
    };
    (gun_shells + airburst_shells > 0).then_some(BritishHeMission {
        recharge_secs,
        gun_shells,
        airburst_shells,
    })
}

/// The high-explosive call `player_id` could make with any living spotter, ignoring
/// where it stands: `None` when no spotter lives or no gun would answer.
pub fn british_he_mission(
    world: &crate::SimWorld,
    player_id: PlayerId,
) -> Option<BritishHeMission> {
    let recharge = british_he_caster_recharge(world, player_id)?;
    british_he_guns(world, player_id, recharge)
}

/// The high-explosive call on `(x, z)`: some living spotter's marker must reach it.
pub fn british_he_mission_at(
    world: &crate::SimWorld,
    player_id: PlayerId,
    x: f32,
    z: f32,
) -> Option<BritishHeMission> {
    let recharge = british_he_spotter_recharge_at(world, player_id, x, z)?;
    british_he_guns(world, player_id, recharge)
}

pub(crate) fn platoon_open(world: &crate::SimWorld, player_id: PlayerId) -> bool {
    world.has_building_tech(player_id, BuildingTech::BritishPlatoonPost)
        || world
            .buildings
            .iter()
            .any(|b| b.owner == player_id && b.kind == BuildingKind::Barracks && b.is_complete())
}

// ---------------------------------------------------------------------------------------
// BUG-481: the 25-pounder base barrage
// ---------------------------------------------------------------------------------------

/// Seconds between the order (and its red signal smoke) and the first gun's first shell:
/// the shell weapon's `aim_time` 0.125 + `fire/wind_up` 0.7.
pub const BASE_GUN_LAY_SECS: f32 = 0.825;
/// Seconds between two shells of one gun. Retail reloads after every round: 4.7 s on the
/// Platoon Post's gun, 4.0 s on the Company Post's; one figure for both keeps the two guns
/// firing in turn, a shell every 2.2 s from a base with both posts.
pub const BASE_GUN_CYCLE_SECS: f32 = 4.4;
/// Least time between two shells of a barrage, however many guns answer (s; sim choice).
pub const BASE_GUN_MIN_INTERVAL_SECS: f32 = 1.5;
/// Seconds a 25-pounder shell is in the air, shortest and longest (sim choice: the retail
/// arc below gives 2.6 to 4.1 s over 100 to 250 m).
pub const BASE_SHELL_FLIGHT_SECS: (f32, f32) = (3.5, 4.5);
/// Retail `british_88mm_he_artillery_base_mp`.
const BASE_SHELL_ARC: ArtilleryArc = ArtilleryArc {
    speed: 40.0,
    gravity: 30.0,
    speed_per_m: 0.1,
    speed_increment: 0.5,
    high_angle: false,
};
/// Seconds between two of Anvil's off-map airbursts, shortest and longest (retail 3 to 10).
const ANVIL_AIRBURST_GAP_SECS: (f32, f32) = (3.0, 10.0);

/// Seconds a base 25-pounder shell flies to a target `dist` m away.
pub fn base_shell_flight_secs(dist: f32) -> f32 {
    BASE_SHELL_ARC
        .flight_secs(dist)
        .clamp(BASE_SHELL_FLIGHT_SECS.0, BASE_SHELL_FLIGHT_SECS.1)
}

/// What fires a barrage round.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum BaseRoundSource {
    /// The gun of this command post.
    Post(BuildingId),
    /// A commander's 25-pounder howitzer.
    Howitzer(SquadId),
    /// Anvil's off-map battery.
    OffMap,
}

/// A barrage round not fired yet.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BaseRound {
    /// Seconds until its gun fires it.
    pub secs: f32,
    pub source: BaseRoundSource,
    pub owner: PlayerId,
    pub team: TeamId,
    /// Muzzle.
    pub from: (f32, f32),
    /// Where it lands, scatter included.
    pub target: (f32, f32),
    pub radius: f32,
    pub damage: f32,
}

/// Red signal smoke burning on a 25-pounder target (retail `brit_smoke_marker_*`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SignalSmoke {
    pub id: u32,
    pub owner: PlayerId,
    pub x: f32,
    pub z: f32,
    /// Seconds left: it burns until the barrage's last shell has landed.
    pub secs_left: f32,
}

/// How far from the red smoke the shells it calls can hurt (m): the 12 m they scatter over
/// and their blast.
pub const SIGNAL_SMOKE_ZONE_M: f32 = 16.0;

/// One gun (or battery) answering a call: `(source, muzzle, rounds)`.
type Battery = (BaseRoundSource, (f32, f32), u32);

/// When each round of `batteries` is fired: `(battery index, seconds after the order)`. The
/// guns fire in turn, the one with the most rounds first.
fn barrage_schedule(batteries: &[Battery]) -> Vec<(usize, f32)> {
    let n = batteries.len() as f32;
    let cycle = BASE_GUN_CYCLE_SECS.max(BASE_GUN_MIN_INTERVAL_SECS * n);
    let mut order: Vec<usize> = (0..batteries.len()).collect();
    order.sort_by_key(|&i| std::cmp::Reverse(batteries[i].2));
    let mut out: Vec<(usize, f32)> = Vec::new();
    for (turn, &i) in order.iter().enumerate() {
        out.extend(
            (0..batteries[i].2).map(|k| (i, BASE_GUN_LAY_SECS + cycle * (k as f32 + turn as f32 / n))),
        );
    }
    out.sort_by(|a, b| a.1.total_cmp(&b.1));
    out
}

impl SimWorld {
    /// Red signal smoke burning on 25-pounder targets.
    pub fn signal_smokes(&self) -> &[SignalSmoke] {
        &self.m84.signal_smokes
    }

    /// Barrage rounds `player_id`'s guns have still to fire.
    pub fn base_rounds_waiting(&self, player_id: PlayerId) -> usize {
        self.m84.base_rounds.iter().filter(|r| r.owner == player_id).count()
    }

    /// The guns that answer `player_id`'s high-explosive call, each with its own salvos.
    fn m84_he_batteries(&self, player_id: PlayerId) -> Vec<Battery> {
        let posts = self
            .british_base_guns(player_id)
            .into_iter()
            .map(|g| (BaseRoundSource::Post(g.building_id), (g.x, g.z), g.salvos));
        let howitzers = self
            .squads
            .values()
            .filter(|s| s.owner == player_id && s.models > 0 && crate::indirect::base_artillery::is_commander_25_pounder(s))
            .map(|s| (BaseRoundSource::Howitzer(s.id), (s.x, s.z), crate::indirect::base_artillery::BRITISH_HE_SALVOS));
        posts.chain(howitzers).collect()
    }

    /// A point uniformly spread over the disc of `radius` m round `(x, z)`.
    fn m84_scatter(&mut self, (x, z): (f32, f32), radius: f32) -> (f32, f32) {
        let r = radius * self.next_rand_f32().sqrt();
        let a = self.next_rand_f32() * std::f32::consts::TAU;
        (x + r * a.sin(), z + r * a.cos())
    }

    /// Red smoke on `target` now, and the rounds of a paid 25-pounder call queued on their
    /// guns. `salvos` caps the call (counter-battery: 4 rounds from the posts); `None` fires
    /// every gun's own salvos plus `airbursts` of Anvil's.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn m84_call_barrage(
        &mut self,
        owner: PlayerId,
        team: TeamId,
        target: (f32, f32),
        salvos: Option<u32>,
        scatter_m: f32,
        radius: f32,
        damage: f32,
        airbursts: u32,
    ) {
        let hq = self
            .players
            .get(owner as usize)
            .map_or(target, |p| (p.hq_x, p.hq_z));
        let batteries: Vec<Battery> = match salvos {
            None => self.m84_he_batteries(owner),
            Some(total) => {
                let guns = self.british_base_guns(owner);
                let n = guns.len() as u32;
                guns.into_iter()
                    .zip(0u32..)
                    .map(|(g, i)| {
                        let share = total / n + u32::from(i < total % n);
                        (BaseRoundSource::Post(g.building_id), (g.x, g.z), share)
                    })
                    .collect()
            }
        };
        let mut last = 0.0f32;
        for (i, secs) in barrage_schedule(&batteries) {
            let (source, from, _) = batteries[i];
            let at = self.m84_scatter(target, scatter_m);
            last = last.max(secs);
            self.m84.base_rounds.push(BaseRound {
                secs,
                source,
                owner,
                team,
                from,
                target: at,
                radius,
                damage,
            });
        }
        let mut secs = 0.0;
        for _ in 0..airbursts {
            let (lo, hi) = ANVIL_AIRBURST_GAP_SECS;
            secs += lo + (hi - lo) * self.next_rand_f32();
            let at = self.m84_scatter(target, crate::indirect::base_artillery::BRITISH_ANVIL_AIRBURST_SPREAD_RADIUS_M);
            last = last.max(secs);
            self.m84.base_rounds.push(BaseRound {
                secs,
                source: BaseRoundSource::OffMap,
                owner,
                team,
                from: hq,
                target: at,
                radius: crate::indirect::base_artillery::BRITISH_ANVIL_AIRBURST_BLAST_M,
                damage,
            });
        }
        let id = self.next_fx_id;
        self.next_fx_id += 1;
        self.m84.signal_smokes.push(SignalSmoke {
            id,
            owner,
            x: target.0,
            z: target.1,
            secs_left: last + BASE_SHELL_FLIGHT_SECS.1,
        });
    }

    /// Fire the barrage rounds that are due and burn the signal smoke down. A round whose
    /// gun is gone (its post wrecked, its crew dead) is lost.
    pub(crate) fn m84_step_barrages(&mut self) {
        for s in &mut self.m84.signal_smokes {
            s.secs_left -= SIM_DT;
        }
        self.m84.signal_smokes.retain(|s| s.secs_left > 0.0);
        if self.m84.base_rounds.is_empty() {
            return;
        }
        let mut due = Vec::new();
        self.m84.base_rounds.retain_mut(|r| {
            r.secs -= SIM_DT;
            let fire = r.secs <= 0.0;
            if fire {
                due.push(r.clone());
            }
            !fire
        });
        for r in due {
            let stands = match r.source {
                BaseRoundSource::Post(id) => self
                    .buildings
                    .iter()
                    .any(|b| b.id == id && b.hp > 0.0 && b.is_complete()),
                BaseRoundSource::Howitzer(id) => {
                    self.squads.get(&id).is_some_and(|s| s.models > 0 && s.owner == r.owner)
                }
                BaseRoundSource::OffMap => true,
            };
            if !stands {
                continue;
            }
            let id = self.next_fx_id;
            self.next_fx_id += 1;
            let kind = if r.source == BaseRoundSource::OffMap {
                BaseShellKind::Airburst
            } else {
                BaseShellKind::Gun
            };
            self.m22.base_shells.insert(id, kind);
            let fuse = base_shell_flight_secs(dist_sq(r.from.0, r.from.1, r.target.0, r.target.1).sqrt());
            self.grenades.push(ActiveGrenade {
                id,
                owner_team: r.team,
                start_x: r.from.0,
                start_z: r.from.1,
                target_x: r.target.0,
                target_z: r.target.1,
                fuse_total: fuse,
                fuse_remaining: fuse,
                payload: GrenadePayload::Shell {
                    radius_dm: (r.radius * 10.0).round() as u16,
                    damage: r.damage.round() as u16,
                },
                source_player: r.owner,
                source_name: "25-Pounder Howitzer".to_string(),
                source_role: SquadRole::Mortar,
                source_mortar: true,
                source_squad: None,
            });
        }
    }

    /// Milestone 84b state hash.
    pub(crate) fn m84b_hash(&self, h: &mut u64) {
        let mut mix = |v: u64| crate::match_play::queued_orders::mix_u64(h, v);
        let bits = |a: f32, b: f32| u64::from(a.to_bits()) | (u64::from(b.to_bits()) << 32);
        for (id, p) in &self.m84.musters {
            mix(u64::from(*id));
            mix(bits(p.0, p.1));
        }
        for r in &self.m84.base_rounds {
            mix(bits(r.secs, r.radius));
            mix(bits(r.target.0, r.target.1));
            mix(bits(r.from.0, r.from.1));
        }
        for s in &self.m84.signal_smokes {
            mix(u64::from(s.id));
            mix(bits(s.x, s.z));
            mix(u64::from(s.secs_left.to_bits()));
        }
    }
}
