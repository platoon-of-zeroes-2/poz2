//! MG42, Medic Station and Command Post bunker upgrades.

use poz2_map::portable_math::PortableMath;
use crate::*;
use crate::combat::structure_guns::received_fire_mods;

// ---- BUG-277: MG42, Medic Station and Command Post bunker upgrades ------------------------

/// Retail price of every bunker upgrade (`bunker_mg42_addition_mp`,
/// `bunker_medic_station_mp`, `bunker_command_mp`, `fighting_position_mg_addition_mp`).
pub const BUNKER_UPGRADE_COST_MUN: f32 = 60.0;
/// Retail seconds each of them takes.
pub const BUNKER_UPGRADE_SECS: f32 = 20.0;
/// `bunker_command_mp`: reinforce radius +25 m on a bunker that has none.
pub const COMMAND_BUNKER_REINFORCE_M: f32 = 25.0;
/// `bunker_mg42_addition_mp`: sight +5 m.
pub const BUNKER_MG_SIGHT_BONUS_M: f32 = 5.0;
/// `bunker_medic_station_mp`, `bunker_command_mp`, `fighting_position_mg_addition_mp`:
/// sight +25 m.
pub const BUNKER_SUPPORT_SIGHT_BONUS_M: f32 = 25.0;
/// Reach (m) of every bunker machine gun.
pub const BUNKER_MG_RANGE_M: f32 = 45.0;
/// Traverse either side of the bunker's front (`tracking/normal` -45..45 degrees).
pub const BUNKER_MG_HALF_ARC: f32 = std::f32::consts::FRAC_PI_4;

/// A bunker upgrade under way.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct BunkerResearch {
    pub upgrade: BunkerUpgrade,
    pub remaining_secs: f32,
}

/// Milestone 69 sim state.
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct M69State {
    /// Bunker upgrades under way, by field defense id.
    #[serde(default)]
    pub(crate) bunker_research: BTreeMap<u32, BunkerResearch>,
    /// Paid for and waiting for the one under way, by field defense id. One is enough: only
    /// the Medic Station and the Command Post go together.
    #[serde(default)]
    pub(crate) bunker_queue: BTreeMap<u32, BunkerUpgrade>,
    /// Bursts left in each bunker machine gun's belt.
    #[serde(default)]
    pub(crate) bunker_belts: BTreeMap<u32, u32>,
    /// Players an sWS half-track has reached (retail `call_sws_upgrade`, BUG-278).
    #[serde(default)]
    pub(crate) sws_called: std::collections::BTreeSet<crate::PlayerId>,
}

/// What render shows on a bunker's upgrade card.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BunkerUpgradeStatus {
    /// The upgrade fitted or under way ([`BunkerUpgrade::None`] when neither).
    pub upgrade: BunkerUpgrade,
    /// 0..1 while under way, 1 once fitted.
    pub progress: f32,
    pub done: bool,
}

/// The upgrades a `Bunker`-kind structure offers, in retail card order. Only the Wehrmacht
/// bunker has three. A USF Fighting Position takes a .50 cal and an OKW bunker an MG42;
/// the Soviet nest and the concrete MG bunker come armed, and forward headquarters, field
/// camps, repair stations and gun pits take none. `ebp` is the retail blueprint when the
/// structure was raised from one.
pub fn bunker_upgrade_choices(ebp: Option<&str>, faction: Faction) -> &'static [BunkerUpgrade] {
    const ALL: &[BunkerUpgrade] = &[
        BunkerUpgrade::Mg,
        BunkerUpgrade::Medic,
        BunkerUpgrade::Command,
    ];
    const MG: &[BunkerUpgrade] = &[BunkerUpgrade::Mg];
    match ebp {
        Some("bunker_mp") => ALL,
        Some("fighting_position_mp" | "fighting_position_riflemen_mp" | "bunker_westgerman_mp") => {
            MG
        }
        Some(_) => &[],
        None => match faction {
            Faction::Wehrmacht => ALL,
            Faction::UsForces | Faction::Okw => MG,
            Faction::Soviet | Faction::British => &[],
        },
    }
}

/// Sight (m) of a finished field defense, its bunker upgrade included.
pub fn defense_vision_m(d: &FieldDefense) -> Option<f32> {
    let base = visibility::static_vision::field_defense_vision_m(d.kind)?;
    if d.kind != FieldDefenseKind::Bunker {
        return Some(base);
    }
    Some(
        base + match (d.bunker_upgrade, d.faction) {
            (BunkerUpgrade::None, _) => 0.0,
            (BunkerUpgrade::Mg, Faction::UsForces)
            // Both author the same bonus as `exclusive`: together they still give it once.
            | (
                BunkerUpgrade::Medic | BunkerUpgrade::Command | BunkerUpgrade::MedicCommand,
                _,
            ) => BUNKER_SUPPORT_SIGHT_BONUS_M,
            (BunkerUpgrade::Mg, _) => BUNKER_MG_SIGHT_BONUS_M,
        },
    )
}

/// The machine gun inside a bunker of `faction`: `bunker_mg42_mp` (also the concrete
/// bunker's `pillbox_mg42_mp`), `m2hb_50cal_fighting_position_mp` or
/// `dshk38_bunker_emplacement_mp`. Suppression carries the x100 infantry row.
pub(crate) fn bunker_gun(faction: Faction) -> stats::WeaponStats {
    let mut w = stats::WeaponStats {
        range_near: 10.0,
        range_far: BUNKER_MG_RANGE_M,
        rounds_per_burst: 1,
        nearby_suppression_radius: 13.0,
        nearby_suppression_mult: 0.8,
        target_suppressed_acc_mult: 0.5,
        target_pinned_acc_mult: 0.25,
        target_suppressed_supp_mult: 0.5,
        target_pinned_supp_mult: 0.1,
        disable_moving_firing: true,
        ..Default::default()
    };
    if matches!(faction, Faction::UsForces | Faction::Soviet) {
        let us = faction == Faction::UsForces;
        w.name = if us { "M2HB .50 cal" } else { "DShK 38" }.to_string();
        w.damage = 16.0;
        (w.range_mid, w.range_far_band) = (25.0, 45.0);
        (w.acc_near, w.acc_mid, w.acc_far) = (0.6, 0.55, 0.4);
        (w.pen_near, w.pen_mid, w.pen_far) = if us { (3.0, 2.0, 1.0) } else { (2.0, 2.0, 2.0) };
        w.burst_duration_secs = 1.0;
        (
            w.burst_dur_mult_near,
            w.burst_dur_mult_mid,
            w.burst_dur_mult_far,
        ) = (1.375, 1.125, 1.0);
        w.burst_rate_of_fire = 6.0;
        (
            w.burst_rof_mult_near,
            w.burst_rof_mult_mid,
            w.burst_rof_mult_far,
        ) = (1.0, 0.8333, 0.6667);
        w.cooldown_secs = 1.575;
        (w.cd_mult_near, w.cd_mult_mid, w.cd_mult_far) = (0.75, 1.0, 1.75);
        (w.mag_size, w.reload_secs) = (12, 3.5);
        w.aim_time_secs = if us { 0.4375 } else { 0.125 };
        w.suppression_per_shot = 0.06;
    } else {
        w.name = "MG42".to_string();
        w.damage = 3.0;
        // Mid and far bands are unset: the engine puts them at their defaults.
        (w.range_mid, w.range_far_band) = (-1.0, -1.0);
        (w.acc_near, w.acc_mid, w.acc_far) = (0.5, 0.3125, 0.125);
        (w.pen_near, w.pen_mid, w.pen_far) = (2.2, 1.8, 1.4);
        w.burst_duration_secs = 1.975;
        (
            w.burst_dur_mult_near,
            w.burst_dur_mult_mid,
            w.burst_dur_mult_far,
        ) = (2.0, 1.5, 1.0);
        w.burst_rate_of_fire = 16.0;
        (
            w.burst_rof_mult_near,
            w.burst_rof_mult_mid,
            w.burst_rof_mult_far,
        ) = (1.2, 1.1, 1.0);
        w.cooldown_secs = 2.0;
        (w.cd_mult_near, w.cd_mult_mid, w.cd_mult_far) = (0.5, 0.75, 1.0);
        (w.mag_size, w.reload_secs) = (5, 6.0);
        (w.reload_mult_near, w.reload_mult_mid, w.reload_mult_far) = (0.5, 0.75, 1.0);
        w.aim_time_secs = 0.125;
        w.suppression_per_shot = 0.0125;
    }
    w.cover_table.heavy = stats::CoverMods::new(0.5, 0.5, 0.1);
    w.cover_table.light = stats::CoverMods::new(0.5, 1.0, 0.5);
    w.cover_table.garrison = stats::CoverMods::new(0.55, 0.5, 0.0);
    w.cover_table.negative = stats::CoverMods::new(1.25, 1.25, 1.5);
    w
}

impl SimWorld {
    /// The upgrades field defense `id` can still or could ever take ([`bunker_upgrade_choices`]);
    /// empty for anything but a bunker.
    pub fn bunker_upgrades_offered(&self, id: u32) -> &'static [BunkerUpgrade] {
        match self.field_defenses.iter().find(|d| d.id == id) {
            Some(d) if d.kind == FieldDefenseKind::Bunker => bunker_upgrade_choices(
                self.retail_placed.get(&id).map(|p| p.ebp.as_str()),
                d.faction,
            ),
            _ => &[],
        }
    }

    /// The upgrade fitted to, or under way in, bunker `id`.
    pub fn bunker_upgrade_status(&self, id: u32) -> BunkerUpgradeStatus {
        if let Some(r) = self.m69.bunker_research.get(&id) {
            let progress = (1.0 - r.remaining_secs / BUNKER_UPGRADE_SECS).clamp(0.0, 1.0);
            return BunkerUpgradeStatus {
                upgrade: r.upgrade,
                progress,
                done: false,
            };
        }
        let upgrade = self
            .field_defenses
            .iter()
            .find(|d| d.id == id)
            .map_or(BunkerUpgrade::None, |d| d.bunker_upgrade);
        let done = upgrade != BunkerUpgrade::None;
        BunkerUpgradeStatus {
            upgrade,
            progress: if done { 1.0 } else { 0.0 },
            done,
        }
    }

    /// What bunker `id` holds with what is under way and waiting (retail counts a queued
    /// upgrade too: `include_queued`).
    fn bunker_committed(&self, id: u32) -> BunkerUpgrade {
        let fitted = self
            .field_defenses
            .iter()
            .find(|d| d.id == id)
            .map_or(BunkerUpgrade::None, |d| d.bunker_upgrade);
        let work = self.m69.bunker_research.get(&id).map(|r| r.upgrade);
        let next = self.m69.bunker_queue.get(&id).copied();
        fitted
            .with(work.unwrap_or_default())
            .with(next.unwrap_or_default())
    }

    /// Where upgrade `up` of bunker `id` stands, for its own card tile: fitted (`done`), under
    /// way (`progress`), waiting (`up`, 0) or shut out (the upgrade that rules it out, 0).
    /// `upgrade` is [`BunkerUpgrade::None`] when it can still be bought.
    pub fn bunker_upgrade_state(&self, id: u32, up: BunkerUpgrade) -> BunkerUpgradeStatus {
        let state = |upgrade, progress, done| BunkerUpgradeStatus {
            upgrade,
            progress,
            done,
        };
        let fitted = self.field_defenses.iter().find(|d| d.id == id);
        if fitted.is_some_and(|d| d.bunker_upgrade.has(up)) {
            return state(up, 1.0, true);
        }
        if let Some(r) = self.m69.bunker_research.get(&id).filter(|r| r.upgrade == up) {
            let progress = (1.0 - r.remaining_secs / BUNKER_UPGRADE_SECS).clamp(0.0, 1.0);
            return state(up, progress, false);
        }
        let committed = self.bunker_committed(id);
        if committed.has(up) {
            return state(up, 0.0, false);
        }
        match up.barred_by().iter().find(|&&b| committed.has(b)) {
            Some(&by) => state(by, 0.0, false),
            None => state(BunkerUpgrade::None, 0.0, false),
        }
    }

    /// Whether bunker `id` of `player_id` is free to take `upgrade` (its price aside): it
    /// offers it, stands finished in connected friendly ground, and neither has it nor holds
    /// one that rules it out ([`BunkerUpgrade::barred_by`]), work under way included. The
    /// ground counts when it is bought, never later: retail keeps `required_in_territory` on
    /// the upgrade, not on what the upgrade does.
    pub fn bunker_upgrade_available(
        &self,
        player_id: PlayerId,
        id: u32,
        upgrade: BunkerUpgrade,
    ) -> bool {
        let has = self.bunker_committed(id);
        self.bunker_upgrades_offered(id).contains(&upgrade)
            && !has.has(upgrade)
            && !upgrade.barred_by().iter().any(|&b| has.has(b))
            && self.field_defenses.iter().any(|d| {
                d.id == id
                    && d.owner == player_id
                    && !d.destroyed
                    && d.hp > 0.0
                    && d.build_progress >= 0.999
                    && self
                        .territory_block(player_id, base::base_territory::TerritoryRule::FriendlySupplied, d.x, d.z)
                        .is_none()
            })
    }

    /// Pay for `upgrade` and start its 20 s of work, or have it wait for the one under way.
    /// Returns whether it was taken.
    pub(crate) fn start_bunker_upgrade(
        &mut self,
        player_id: PlayerId,
        id: u32,
        upgrade: BunkerUpgrade,
    ) -> bool {
        if !self.bunker_upgrade_available(player_id, id, upgrade) {
            return false;
        }
        let Some((x, z)) = self
            .field_defenses
            .iter()
            .find(|d| d.id == id)
            .map(|d| (d.x, d.z))
        else {
            return false;
        };
        let purse = &mut self.players[player_id as usize].resources;
        if purse.munitions < BUNKER_UPGRADE_COST_MUN {
            self.note_resource_denied(player_id, 0.0, BUNKER_UPGRADE_COST_MUN, 0.0, 0);
            return false;
        }
        purse.munitions -= BUNKER_UPGRADE_COST_MUN;
        if self.m69.bunker_research.contains_key(&id) {
            self.m69.bunker_queue.insert(id, upgrade);
            return true;
        }
        self.m69.bunker_research.insert(
            id,
            BunkerResearch {
                upgrade,
                remaining_secs: BUNKER_UPGRADE_SECS,
            },
        );
        self.push_ticker(x, z, "UPGRADING BUNKER", TickerKind::Xp);
        true
    }

    /// Per tick: work on bunker upgrades; a lost bunker loses its work.
    pub(crate) fn step_m69(&mut self) {
        if self.m69.bunker_research.is_empty() && self.m69.bunker_belts.is_empty() {
            return;
        }
        let standing: BTreeSet<u32> = self
            .field_defenses
            .iter()
            .filter(|d| !d.destroyed && d.hp > 0.0)
            .map(|d| d.id)
            .collect();
        self.m69
            .bunker_research
            .retain(|id, _| standing.contains(id));
        self.m69.bunker_queue.retain(|id, _| standing.contains(id));
        self.m69.bunker_belts.retain(|id, _| standing.contains(id));
        for r in self.m69.bunker_research.values_mut() {
            r.remaining_secs -= SIM_DT;
        }
        let done: Vec<(u32, BunkerUpgrade)> = self
            .m69
            .bunker_research
            .iter()
            .filter(|(_, r)| r.remaining_secs <= 0.0)
            .map(|(id, r)| (*id, r.upgrade))
            .collect();
        for (id, upgrade) in done {
            self.m69.bunker_research.remove(&id);
            if let Some(next) = self.m69.bunker_queue.remove(&id) {
                self.m69.bunker_research.insert(
                    id,
                    BunkerResearch {
                        upgrade: next,
                        remaining_secs: BUNKER_UPGRADE_SECS,
                    },
                );
            }
            let Some(d) = self.field_defenses.iter_mut().find(|d| d.id == id) else {
                continue;
            };
            d.bunker_upgrade = d.bunker_upgrade.with(upgrade);
            d.fire_cd = 0.0;
            let (x, z) = (d.x, d.z);
            let label = match upgrade {
                BunkerUpgrade::Mg => "MG BUNKER READY!",
                BunkerUpgrade::Medic => "MEDIC STATION READY!",
                BunkerUpgrade::Command => "COMMAND POST READY!",
                BunkerUpgrade::None | BunkerUpgrade::MedicCommand => continue,
            };
            self.push_ticker(x, z, label, TickerKind::Xp);
        }
    }

    /// Words of the M69 state for [`SimWorld::state_hash`].
    pub(crate) fn m69_hash_words(&self) -> Vec<u64> {
        let research = self.m69.bunker_research.iter().map(|(id, r)| {
            u64::from(*id)
                ^ ((r.upgrade as u64) << 56)
                ^ (u64::from(r.remaining_secs.to_bits()) << 20)
                ^ 0x6901
        });
        let queue = self
            .m69
            .bunker_queue
            .iter()
            .map(|(id, u)| u64::from(*id) ^ ((*u as u64) << 56) ^ 0x6904_0000);
        let belts = self
            .m69
            .bunker_belts
            .iter()
            .map(|(id, n)| (u64::from(*id) << 8) ^ (u64::from(*n) << 40) ^ 0x6902);
        let sws = self
            .m69
            .sws_called
            .iter()
            .map(|&p| u64::from(p) ^ 0x6903_0000);
        research.chain(queue).chain(belts).chain(sws).collect()
    }

    /// One burst of the machine gun in bunker `self.field_defenses[i]` at the nearest enemy
    /// it sees within 45 m and 45 degrees of its front. The gun rolls every round and works
    /// through its belt like a squad's machine gun. `None` when nothing is in the arc.
    pub(crate) fn fire_bunker_mg(&mut self, i: usize) -> Option<ShotEvent> {
        let d = &self.field_defenses[i];
        let (id, owner, team, faction, x, z, yaw) =
            (d.id, d.owner, d.team, d.faction, d.x, d.z, d.yaw);
        let gun = bunker_gun(faction);
        let in_arc = |sq: &Squad| {
            let off = (sq.x - x).patan2(sq.z - z) - yaw;
            let off = (off + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU)
                - std::f32::consts::PI;
            off.abs() <= BUNKER_MG_HALF_ARC
        };
        let (tid, d2) = self
            .squads
            .values()
            .filter(|s| {
                s.team != team && s.models > 0 && s.boarded_in.is_none() && !s.abandoned_vehicle
            })
            // Rounds chip scout cars and half-tracks; tanks are not worth the belt.
            .filter(|s| s.armor_front <= 40.0)
            .map(|s| (s, dist_sq(x, z, s.x, s.z)))
            .filter(|&(s, d2)| {
                d2 <= BUNKER_MG_RANGE_M * BUNKER_MG_RANGE_M
                    && in_arc(s)
                    && self.is_squad_visible_to_team(s.id, team)
                    && !self.line_blocked_by_smoke(x, z, s.x, s.z)
                    && !self.hedgerow_blocks_los(x, z, s.x, s.z)
                    && !self.shot_blocker_between(x, z, s.x, s.z)
            })
            .min_by(|a, b| a.1.total_cmp(&b.1).then(a.0.id.cmp(&b.0.id)))
            .map(|(s, d2)| (s.id, d2))?;
        let dist = d2.sqrt();
        let target = self.squads.get(&tid)?.clone();
        let rounds = gun.rounds_in_burst(dist, false);
        let mut per_round = gun.suppression_per_shot;
        if self.has_bulletin(owner, IntelBulletinId::MgSuppression) {
            per_round *= 1.08;
        }
        let burst = combat::suppression::SuppressionBurst {
            weapon: &gun,
            per_round,
            rounds,
            team,
            from: (x, z),
        };
        let mut supp = self.nearby_suppression(&burst, (target.x, target.z), &[tid]);
        if !target.role.is_vehicle() {
            supp.push((tid, self.suppression_share_on(&burst, &target, 1.0)));
        }
        self.receive_suppression_hits(supp);
        let (cover, negative) = self.cover_against_shot(&target, x, z, gun.point_blank);
        let (cov_acc, cov_dmg, _) =
            gun.received_cover_mods_on(target.garrisoned_in.is_some(), cover, negative);
        let (recv_acc, recv_dmg) = received_fire_mods(&target, &gun);
        let acc = (gun.interp_accuracy(dist) * target.target_size * cov_acc * recv_acc).max(0.0);
        let vehicle = target.role.is_vehicle();
        let armor = if is_rear_armor_hit(x, z, target.x, target.z, target.facing_yaw) {
            target.armor_rear
        } else {
            target.armor_front
        };
        let pen = penetration_ratio(gun.interp_penetration(dist), armor);
        let source = DamageSource::labeled(
            owner,
            FieldDefenseKind::Bunker.display_name(faction),
            SquadRole::MachineGun,
            false,
        );
        let (mut hit, mut penetrated, mut wiped) = (false, false, false);
        for _ in 0..rounds {
            if self.next_rand_f32() > acc {
                continue;
            }
            hit = true;
            if vehicle && !shot_penetrates(self.next_rand_f32(), pen) {
                continue;
            }
            penetrated = true;
            wiped |= self.hurt_and_record(
                tid,
                gun.damage * cov_dmg * recv_dmg / target.m86.work_damage,
                &source,
            );
        }
        if wiped {
            self.cleanup_dead_squads(vec![tid]);
        }
        let mut belt = self.m69.bunker_belts.get(&id).copied().unwrap_or(0);
        self.field_defenses[i].fire_cd =
            combat::weapon_cycle::next_secondary_cycle(&gun, &mut belt, dist, false, 1.0, 1.0);
        self.m69.bunker_belts.insert(id, belt);
        Some(ShotEvent {
            shooter_id: None,
            hardpoint: Some(1),
            from: (x, z),
            to: (target.x, target.z),
            team,
            is_cannon: false,
            hit,
            penetrated,
            is_sniper: false,
            sniper_kill: false,
            weapon_stem: crate::combat::weapon_stem::WeaponStem::EMPTY,
        })
    }
}
