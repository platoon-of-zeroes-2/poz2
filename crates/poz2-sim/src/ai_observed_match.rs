//! What the AI is told about its guns, barrages, fires, arms racks and healing.

use poz2_map::portable_math::PortableMath;
use crate::{
    dist_sq, wrap_angle, BuildingKind, BunkerUpgrade, Faction, FactionTech, FieldDefenseKind,
    PlayerId, SIM_TICK_HZ, SimCommand, SimWorld, SquadId, SquadRole, SquadUpgrade,
};
use crate::ai_base_barrage::FLARES;
use crate::ai_gun_posts::bearing;
use crate::ai_spending::Refill;

// ---------------------------------------------------------------------------- BUG-534

/// What a player reads off the screen about his own guns and the enemies in sight.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct M85Observation {
    pub guns: Vec<GunPose>,
    /// Enemy squads in sight that run home.
    pub fleeing: Vec<SquadId>,
    /// Weapons the player's squads can be given now.
    pub arms: Vec<ArmsOffer>,
    /// Own squads on their way to a weapon rack, and the munitions they will pay there.
    pub fetching: Vec<(SquadId, f32)>,
    /// Where the wounded are mended at home.
    pub aid: AidView,
    /// Burning ground in sight.
    pub fires: Vec<BurningGround>,
    /// Own vehicles an anti-tank gun kills with a few shots.
    pub light_hulls: Vec<SquadId>,
    /// Own vehicles, and how they stand.
    pub hulls: Vec<HullPose>,
    /// Enemies its vehicles can hit from where they are, for guns that need a halt.
    pub steady_shots: Vec<crate::ai_firing_line::SteadyShot>,
    /// Own squads that can shell a spot now.
    pub batteries: Vec<Battery>,
    /// The British 25-pounders at the base, when they can answer a call now.
    pub base_guns: Option<BaseGuns>,
    /// Own squads that can be given one more man now.
    pub refills: Vec<Refill>,
    /// Own squads whose men lie down and crawl (the yellow or red mark over them).
    pub crawling: Vec<SquadId>,
    /// Own squads that can throw their grenade now.
    pub throws: Vec<GrenadeThrow>,
    /// Own squads in the middle of a throw, a grenade's or a Panzerfaust's.
    pub winding: Vec<SquadId>,
    /// Own squads on foot that have a flamethrower or are being given one.
    pub flamers: Vec<SquadId>,
    /// Milestone 86: the armies on the loading screen, the buttons of the own squads, and
    /// what the enemy built.
    #[serde(default)]
    pub m86: crate::ai_ladder::M86Observation,
    /// Own US vehicles whose crew can climb out and repair them.
    #[serde(default)]
    pub crewed_hulls: Vec<crate::ai_crew_repair::CrewedHull>,
}

/// A grenade ready to be thrown: how far it reaches from where the squad stands, from how
/// near on (a rifle grenade needs some room), and its price.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct GrenadeThrow {
    pub squad: SquadId,
    pub reach: f32,
    pub min: f32,
    pub munitions: f32,
}

/// A mortar, howitzer, rocket launcher or ZiS-3 whose barrage is ready.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Battery {
    pub squad: SquadId,
    pub range: f32,
    pub min: f32,
    pub munitions: f32,
}

/// Who can call the 25-pounders at the base, and how far from himself.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct BaseGuns {
    /// `(x, z, range)` of every spotter.
    pub spotters: Vec<(f32, f32, f32)>,
    /// Infantry Sections that can take the flares, and their price.
    pub candidates: Vec<SquadId>,
    pub flares: f32,
    /// A section has them already or is being given them, wherever it is.
    pub carried: bool,
}

/// A hull with fewer hitpoints than this is a light one (a Luchs has 400, a StuG 560).
const LIGHT_HULL_HP: f32 = 450.0;

/// Ground that burns whoever stands on it (a Molotov, an incendiary shell, napalm).
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct BurningGround {
    pub x: f32,
    pub z: f32,
    pub radius: f32,
    pub secs_left: f32,
}

/// How one of the player's vehicles stands.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct HullPose {
    pub squad: SquadId,
    /// Which way its nose points.
    pub nose: f32,
    /// How far behind it (m) it backs up to a place instead of turning round.
    pub backs_up_m: f32,
}

/// How one of the player's crewed weapons stands.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct GunPose {
    pub squad: SquadId,
    /// Where it looks, or is turning to (`atan2(dx, dz)`), and half the arc it covers (rad):
    /// all round for a mortar or an infantry gun.
    pub facing: f32,
    pub half_arc: f32,
    /// 1 ready to fire, 0 packed up.
    pub setup: f32,
    /// The crew can run home (retail `withdraw_only`: towed guns cannot).
    pub retreats: bool,
}

impl SimWorld {
    /// What the order to throw a grenade gets out of squad `s` this moment: the grenade its
    /// card offers, or the one [`SimWorld::grenade_in_hand`] knows.
    fn m85_throw(&self, player: PlayerId, s: &crate::Squad) -> Option<GrenadeThrow> {
        let order = SimCommand::ThrowGrenade {
            squad_id: s.id,
            x: s.x,
            z: s.z,
        };
        if let SimCommand::ActivateSquadAbility { ability_stem, .. } =
            self.m23_gate_command(player, &order)?
        {
            let card = self.squad_kit(s)?.ability(&ability_stem)?;
            let card = self.effective_ability(s, card);
            return Some(GrenadeThrow {
                squad: s.id,
                reach: card.range_max,
                min: crate::combat::minimum_range::rifle_grenade_min_range(&ability_stem).unwrap_or(0.0),
                munitions: card.cost_mun,
            });
        }
        let hand = self.grenade_in_hand(player, s.id)?;
        self.grenade_ready(player, s.id, &hand)
            .then_some(GrenadeThrow {
                squad: s.id,
                reach: hand.range,
                min: hand.min,
                munitions: hand.munitions,
            })
    }

    pub(crate) fn m85_observation(&self, player: PlayerId) -> M85Observation {
        let team = self.players.get(player as usize).map_or(0, |p| p.team);
        let army = self
            .players
            .get(player as usize)
            .map_or(Faction::Soviet, |p| p.faction);
        M85Observation {
            m86: self.m86_observation(player),
            crewed_hulls: self.crewed_hulls(player),
            batteries: self
                .squads
                .values()
                .filter(|s| s.owner == player && s.models > 0 && s.barrage_cd_secs <= 0.0)
                .filter(|s| !self.is_squad_barraging(s.id))
                .filter_map(|s| {
                    let spec = crate::barrage_spec(army, s)?;
                    Some(Battery {
                        squad: s.id,
                        range: spec.range,
                        min: crate::combat::minimum_range::ai_barrage_min_range(s.role),
                        munitions: spec.cost_mun,
                    })
                })
                .collect(),
            base_guns: self.m85_base_guns(player),
            throws: self
                .squads
                .values()
                .filter(|s| s.owner == player && s.models > 0 && !s.retreating)
                .filter(|s| !s.role.is_vehicle() && !s.role.is_team_weapon())
                .filter_map(|s| self.m85_throw(player, s))
                .collect(),
            crawling: self
                .squads
                .values()
                .filter(|s| s.owner == player && s.models > 0 && s.is_suppressed())
                .map(|s| s.id)
                .collect(),
            flamers: self
                .squads
                .values()
                .filter(|s| s.owner == player && s.models > 0 && s.role.is_infantry())
                .filter(|s| {
                    let fitting = self
                        .m23
                        .squads
                        .get(&s.id)
                        .and_then(|st| st.pending_kit_upgrade.as_ref());
                    crate::squad_fires_flame(s)
                        || s.pending_upgrade == Some(SquadUpgrade::Flamethrower)
                        || fitting.is_some_and(|(stem, ..)| stem.contains("flamethrower"))
                })
                .map(|s| s.id)
                .collect(),
            winding: self
                .squads
                .values()
                .filter(|s| s.owner == player && s.models > 0)
                .filter(|s| s.pending_throw.is_some() || s.pending_snare.is_some())
                .map(|s| s.id)
                .collect(),
            refills: self
                .squads
                .values()
                .filter(|s| s.owner == player && s.models > 0 && !s.retreating)
                .filter(|s| !s.role.is_vehicle())
                .filter(|s| s.models + u32::from(s.reinforce_queue) < s.max_models)
                .filter(|s| self.can_reinforce_squad_at(s.id))
                .map(|s| Refill {
                    squad: s.id,
                    price: self.reinforce_cost_and_time(army, s.id).0,
                })
                .collect(),
            light_hulls: self
                .squads
                .values()
                .filter(|s| s.owner == player && s.role.is_vehicle())
                .filter(|s| s.max_hp() < LIGHT_HULL_HP)
                .map(|s| s.id)
                .collect(),
            hulls: self
                .squads
                .values()
                .filter(|s| s.owner == player && s.role.is_vehicle())
                .map(|s| HullPose {
                    squad: s.id,
                    nose: s.facing_yaw,
                    backs_up_m: crate::vehicles::vehicle_facing::backs_up_m(s),
                })
                .collect(),
            steady_shots: self.steady_shots(player),
            guns: self
                .squads
                .values()
                .filter(|s| s.owner == player && crate::is_crewed_weapon(s.role))
                .map(|s| GunPose {
                    squad: s.id,
                    facing: s.desired_facing.unwrap_or(s.facing_yaw),
                    half_arc: if crate::combat::at_gun_handling::lobs_its_shells(s) {
                        std::f32::consts::PI
                    } else {
                        crate::crewed_weapon_half_arc(s)
                    },
                    setup: s.setup_progress,
                    retreats: crate::squad_can_manually_retreat(s),
                })
                .collect(),
            fleeing: self
                .squads
                .values()
                .filter(|s| s.team != team && s.retreating && s.models > 0)
                .filter(|s| self.is_squad_visible_to_team(s.id, team))
                .map(|s| s.id)
                .collect(),
            arms: self.m85_arms(player),
            fetching: self
                .squads
                .values()
                .filter(|s| s.owner == player && s.models > 0)
                .filter_map(|s| Some((s.id, self.rack_walk_of(s.id)?)))
                .map(|(id, weapon)| (id, self.squad_upgrade_price(player, weapon).1))
                .collect(),
            aid: self.m85_aid(player),
            fires: self
                .fire_zones
                .iter()
                .filter(|f| self.is_point_visible_to_team(team, f.x, f.z))
                .map(|f| BurningGround {
                    x: f.x,
                    z: f.z,
                    radius: f.radius,
                    secs_left: f.ttl_ticks as f32 / SIM_TICK_HZ as f32,
                })
                .collect(),
        }
    }
}

// ---------------------------------------------------------------- BUG-533 and BUG-536

/// One weapon a squad can be given: what its card offers, or what stands in the racks of its
/// base for it.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ArmsOffer {
    pub squad: SquadId,
    pub upgrade: SquadUpgrade,
    pub munitions: f32,
    /// How far (m) the squad is from the racks; 0 when it only needs the order.
    pub away: f32,
    /// The squad holds one like it already.
    pub second: bool,
}

impl SimWorld {
    fn m85_arms(&self, player: PlayerId) -> Vec<ArmsOffer> {
        let Some(p) = self.players.get(player as usize) else {
            return Vec::new();
        };
        let racks: &[SquadUpgrade] = match p.faction {
            Faction::British if p.unlocked_weapon_racks => {
                &[SquadUpgrade::Bren, SquadUpgrade::Piat]
            }
            Faction::UsForces if p.faction_techs.contains(&FactionTech::UsfWeaponRacks) => {
                &[SquadUpgrade::Bar, SquadUpgrade::Bazooka]
            }
            _ => &[],
        };
        let mut out = Vec::new();
        for sq in self.squads.values() {
            if sq.owner != player || sq.models == 0 || sq.retreating {
                continue;
            }
            let here = self.squad_available_upgrades(sq.id);
            let offer = |upgrade: SquadUpgrade, away: f32| ArmsOffer {
                squad: sq.id,
                upgrade,
                munitions: self.squad_upgrade_price(player, upgrade).1,
                away,
                second: sq.has_upgrade(upgrade),
            };
            out.extend(here.iter().map(|&u| offer(u, 0.0)));
            if sq.role != SquadRole::LineInfantry
                || sq.pending_upgrade.is_some()
                || !sq.has_free_weapon_slot()
            {
                continue;
            }
            let away = dist_sq(sq.x, sq.z, p.hq_x, p.hq_z).sqrt().max(1.0);
            out.extend(
                racks
                    .iter()
                    .filter(|u| !here.contains(u))
                    .map(|&u| offer(u, away)),
            );
        }
        out
    }
}

impl SimWorld {
    fn m85_base_guns(&self, player: PlayerId) -> Option<BaseGuns> {
        use crate::BaseArtilleryMode::HighExplosive;
        let p = self.players.get(player as usize)?;
        if p.faction != Faction::British
            || !crate::indirect::base_artillery::british_post_standing(
                self,
                player,
                crate::BaseModuleKind::BritishPlatoonPost,
            )
            || self.base_artillery_cooldown(player, HighExplosive) > 0.0
        {
            return None;
        }
        let flares = |s: &crate::Squad| {
            let kit = self.squad_kit(s)?;
            let u = self.effective_upgrade(player, kit.upgrade(FLARES)?);
            let open = !Self::kit_upgrade_hidden(s, kit, &u)
                && self
                    .upgrade_lock(s, kit, &u)
                    .is_none_or(|l| l == crate::UpgradeLockReason::Resources);
            open.then_some(u.cost_mun)
        };
        let offers: Vec<(SquadId, f32)> = self
            .squads
            .values()
            .filter(|s| s.owner == player && s.models > 0 && !s.retreating)
            .filter_map(|s| Some((s.id, flares(s)?)))
            .collect();
        let carried = self.squads.values().any(|s| {
            let fitting = || self.m23.squads.get(&s.id)?.pending_kit_upgrade.as_ref();
            s.owner == player
                && s.models > 0
                && (s.installed_upgrades.iter().any(|u| u == FLARES)
                    || fitting().is_some_and(|p| p.0 == FLARES))
        });
        Some(BaseGuns {
            carried,
            spotters: crate::indirect::base_artillery::british_he_spotters(self, player)
                .iter()
                .map(|s| (s.x, s.z, s.range_m))
                .collect(),
            flares: offers.first().map_or(0.0, |o| o.1),
            candidates: offers.into_iter().map(|o| o.0).collect(),
        })
    }
}

// ---------------------------------------------------------------------------- BUG-538

/// What there is in the player's own base to mend wounded squads.
#[derive(Debug, Clone, Copy, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct AidView {
    /// Medics work there or will soon: an upgrade under way, a bunker going up, an ambulance.
    pub medics: bool,
    /// A finished bunker (British: Forward Assembly) in the base that can take medics.
    pub station: Option<u32>,
    /// Open ground beside the yard where squads muster, and the way it looks: for a medical
    /// bunker, or for the ambulance to stand on.
    pub site: Option<(f32, f32, f32)>,
    /// An ambulance that stands with its heal area switched off.
    pub asleep: Option<SquadId>,
}

/// A station this near (m) to the HQ mends the squads that muster before it.
pub(crate) const AID_HOME_M: f32 = 30.0;
/// Where it is looked for, metres to the side of the HQ and before it.
const AID_SIDES_M: [f32; 6] = [13.0, -13.0, 15.0, -15.0, 17.5, -17.5];
const AID_FORWARD_M: [f32; 4] = [11.0, 8.0, 14.0, 17.0];

impl SimWorld {
    fn m85_aid(&self, player: PlayerId) -> AidView {
        let mut out = AidView::default();
        let Some(p) = self.players.get(player as usize) else {
            return out;
        };
        let home = |x: f32, z: f32| dist_sq(x, z, p.hq_x, p.hq_z) <= AID_HOME_M * AID_HOME_M;
        match p.faction {
            Faction::Wehrmacht | Faction::British => {
                for d in &self.field_defenses {
                    if d.owner != player || d.destroyed || !home(d.x, d.z) {
                        continue;
                    }
                    if p.faction == Faction::British {
                        if !self.is_forward_assembly(d.id) {
                            continue;
                        }
                        match self.forward_assembly_status(d.id).upgrade {
                            Some(u) => {
                                out.medics |= u == crate::ForwardAssemblyUpgrade::MedicStation;
                            }
                            None if d.build_progress >= 0.999 => out.station = Some(d.id),
                            None => out.medics = true,
                        }
                    } else if d.kind == FieldDefenseKind::Bunker {
                        let medic = BunkerUpgrade::Medic;
                        if self.bunker_upgrade_state(d.id, medic).upgrade == medic
                            || (d.build_progress < 0.999
                                && self.bunker_upgrades_offered(d.id).contains(&medic))
                        {
                            out.medics = true;
                        } else if self.bunker_upgrade_available(player, d.id, medic) {
                            out.station = Some(d.id);
                        }
                    }
                }
                if out.medics || out.station.is_some() {
                    return out;
                }
            }
            Faction::UsForces => {
                for s in self
                    .squads
                    .values()
                    .filter(|s| s.owner == player && s.models > 0 && crate::is_ambulance(s))
                {
                    out.medics = true;
                    let stands =
                        s.target_pos.is_none() && s.waypoints.is_empty() && !s.abandoned_vehicle;
                    if stands && !s.ambulance_heal_active {
                        out.asleep = Some(s.id);
                    }
                }
            }
            Faction::Soviet | Faction::Okw => return out,
        }
        out.site = self.m85_aid_site(player);
        out
    }

    /// Open ground beside the yard before `player`'s HQ, with room to walk round what stands
    /// there.
    fn m85_aid_site(&self, player: PlayerId) -> Option<(f32, f32, f32)> {
        let hq = self
            .buildings
            .iter()
            .find(|b| b.owner == player && b.kind == BuildingKind::Hq)?;
        let (fx, fz) = (hq.yaw.psin(), hq.yaw.pcos());
        let discs = self.structure_footprints();
        let radius = crate::building_obstacle_radius(BuildingKind::BaseBunker);
        let infantry = crate::NavAgent::Infantry;
        AID_FORWARD_M
            .iter()
            .flat_map(|fwd| AID_SIDES_M.iter().map(move |side| (*side, *fwd)))
            .map(|(side, fwd)| (hq.x + fz * side + fx * fwd, hq.z - fx * side + fz * fwd))
            .find(|&(x, z)| {
                !crate::motion_blocked(&self.nav, &discs, x, z, radius + 2.5, infantry)
                    && (0..12).all(|i| {
                        let a = i as f32 * std::f32::consts::TAU / 12.0;
                        let (px, pz) = (x + a.psin() * (radius + 1.5), z + a.pcos() * (radius + 1.5));
                        !self.nav.is_blocked_world_for(px, pz, infantry)
                    })
                    && !self
                        .field_defenses
                        .iter()
                        .any(|d| !d.destroyed && dist_sq(d.x, d.z, x, z) < 36.0)
            })
            .map(|(x, z)| (x, z, hq.yaw))
    }
}

impl HullPose {
    /// Which way the nose points on the way from `here` to `to`, told to go backwards or not.
    pub(crate) fn on_way(&self, here: (f32, f32), to: (f32, f32), back: bool) -> f32 {
        let way = bearing(here, to);
        let tail_first = wrap_angle(way + std::f32::consts::PI);
        let behind = wrap_angle(tail_first - self.nose).abs()
            < crate::vehicles::vehicle_facing::AUTO_REVERSE_REAR_HALF_ARC_RAD
            && dist_sq(here.0, here.1, to.0, to.1) <= self.backs_up_m * self.backs_up_m;
        if back || behind { tail_first } else { way }
    }
}
