//! Milestone 68b: what the rank 16-20 AI may read for JD's elite micro (BUG-271 .. BUG-274).
//!
//! Everything here is what a human player reads off the screen, nothing more:
//!
//! - **Enemies in sight now** ([`SeenEnemy`]): only squads the team sees this tick (no
//!   memory, no fog): their health bar, model count, the retreat icon, the pinned and
//!   suppressed icons, whether a team weapon is set up, how fast and which way they move,
//!   and the unit type a player recognises (an ambulance, a Priest, a Katyusha).
//! - **Retreat points** ([`KnownRetreatPoint`]): every enemy HQ (public start positions),
//!   plus forward retreat points and medical sites the team sees now.
//! - **Enemy structures in sight** ([`SeenStructure`]): OKW trucks, Forward Assemblies.
//! - **Enemy air in sight**: strafing corridors and recon planes over the team's side.
//! - **The AI's own kit** ([`OwnKit`]): its grenade (range and throw-to-blast seconds),
//!   barrage recharge, veterancy, crush capability and what each vehicle is, and which
//!   commander slots are recon or strafe calls and whether they are ready: the command
//!   card a player looks at.

use serde::{Deserialize, Serialize};

use crate::{BuildingKind, Faction, PlayerId, SimWorld, Squad, SquadId, SquadRole};

/// What a player recognises a unit as (by its model), for target priorities.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum UnitTag {
    #[default]
    Other,
    /// BM-13 Katyusha.
    Katyusha,
    /// Wehrmacht Walking Stuka (SdKfz 251 Wurfrahmen 40) or OKW Stuka zu Fuss.
    WalkingStuka,
    /// Panzerwerfer 42.
    Panzerwerfer,
    /// M7 Priest.
    Priest,
    /// Sexton SPG.
    Sexton,
    /// M4 Calliope.
    Calliope,
    /// USF WC54 Ambulance.
    Ambulance,
    /// The fast medium and heavy tanks of BUG-272 (T-34/76, T-34/85, Cromwell, Sherman,
    /// Panzer IV, Panther, Comet).
    FastCrusher,
}

impl UnitTag {
    /// The tag of a squad of retail stem `stem` named `name`.
    pub fn of(stem: &str, name: &str) -> Self {
        let k = format!("{stem} {name}").to_ascii_lowercase();
        let has = |w: &[&str]| w.iter().any(|x| k.contains(x));
        if has(&["katyusha", "bm-13", "bm13"]) {
            Self::Katyusha
        } else if has(&["wurfrahmen", "walking stuka", "stuka zu fu", "stuka_zu_fu"]) {
            Self::WalkingStuka
        } else if has(&["panzerwerfer"]) {
            Self::Panzerwerfer
        } else if has(&["priest"]) {
            Self::Priest
        } else if has(&["sexton"]) {
            Self::Sexton
        } else if has(&["calliope"]) {
            Self::Calliope
        } else if has(&["ambulance", "wc54", "wc_54"]) {
            Self::Ambulance
        } else if has(&[
            "t-34",
            "t34",
            "t_34",
            "cromwell",
            "sherman",
            "m4a3",
            "panzer iv",
            "panzer_iv",
            "pziv",
            "panzeriv",
            "panther",
            "comet",
        ]) && !has(&["calliope", "easy_8_hunter", "firefly", "bulldozer_hunter"])
        {
            Self::FastCrusher
        } else {
            Self::Other
        }
    }

    /// Rocket and self-propelled artillery that barrages (BUG-273).
    pub fn is_artillery(self) -> bool {
        matches!(
            self,
            Self::Katyusha
                | Self::WalkingStuka
                | Self::Panzerwerfer
                | Self::Priest
                | Self::Sexton
                | Self::Calliope
        )
    }
}

/// An enemy squad the team sees this tick.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct SeenEnemy {
    pub squad_id: SquadId,
    pub owner: PlayerId,
    pub role: SquadRole,
    pub tag: UnitTag,
    pub x: f32,
    pub z: f32,
    /// Health bar, 0 .. 1.
    pub hp_ratio: f32,
    pub models: u32,
    pub max_models: u32,
    /// The retreat icon.
    pub retreating: bool,
    /// The pinned icon.
    pub pinned: bool,
    /// The suppressed icon.
    pub suppressed: bool,
    /// A team weapon set up on its tripod or trails.
    pub set_up: bool,
    /// Ground speed (m/s) and heading (rad, `atan2(dx, dz)`).
    pub speed: f32,
    pub heading: f32,
}

/// Where an enemy army's retreating squads go.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum RetreatPointKind {
    /// The HQ (always known: public start positions).
    Hq,
    /// A forward retreat point in sight: Soviet rally point, USF Major point, Forward
    /// Assembly or OKW Battlegroup HQ with its retreat point.
    Forward,
}

/// A retreat destination of an enemy player the team knows.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct KnownRetreatPoint {
    pub owner: PlayerId,
    pub x: f32,
    pub z: f32,
    pub kind: RetreatPointKind,
}

/// What an enemy structure in sight is, for artillery priorities.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum StructureTag {
    /// An OKW sWS headquarters truck (Battlegroup, Mechanized, Schwerer Panzer).
    OkwTruck,
    /// The OKW Battlegroup HQ: its field medics heal there.
    OkwMedicalTruck,
    /// A British or USF Forward Assembly.
    ForwardAssembly,
}

/// An enemy structure the team sees now.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct SeenStructure {
    pub x: f32,
    pub z: f32,
    pub tag: StructureTag,
}

/// An enemy strafing or bombing corridor in sight: from `a` to `b`, `half_width` m wide
/// either side, live for `secs_left`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct StrafeLane {
    pub a: (f32, f32),
    pub b: (f32, f32),
    pub half_width: f32,
    pub secs_left: f32,
}

impl StrafeLane {
    /// `(distance off the lane's centre line, side sign, unit lane direction)` of `(x, z)`.
    pub fn offset(&self, x: f32, z: f32) -> (f32, f32, (f32, f32)) {
        let (dx, dz) = (self.b.0 - self.a.0, self.b.1 - self.a.1);
        let len = (dx * dx + dz * dz).sqrt();
        let dir = if len > 0.01 {
            (dx / len, dz / len)
        } else {
            (0.0, 1.0)
        };
        let (px, pz) = (x - self.a.0, z - self.a.1);
        // Right normal of the lane.
        let n = (dir.1, -dir.0);
        let side = px * n.0 + pz * n.1;
        (side.abs(), if side >= 0.0 { 1.0 } else { -1.0 }, dir)
    }

    /// Whether `(x, z)` lies inside the lane (plus `margin`), between its ends.
    pub fn covers(&self, x: f32, z: f32, margin: f32) -> bool {
        let (off, _, dir) = self.offset(x, z);
        let (dx, dz) = (self.b.0 - self.a.0, self.b.1 - self.a.1);
        let len = (dx * dx + dz * dz).sqrt();
        let along = (x - self.a.0) * dir.0 + (z - self.a.1) * dir.1;
        off <= self.half_width + margin && along >= -margin && along <= len + margin
    }
}

/// An enemy recon plane's sweep in sight over the team's side.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct SeenRecon {
    pub x: f32,
    pub z: f32,
    pub radius: f32,
}

/// One of the AI's own squads: its kit as its command card shows it.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct OwnKit {
    pub squad_id: SquadId,
    pub tag: UnitTag,
    pub vet_level: u8,
    /// A kill grenade (frag, rifle grenade, bundle, Gammon, Mills) ready now:
    /// `(range m, seconds from the order to the blast: wind-up + flight + fuse)`.
    pub grenade: Option<(f32, f32)>,
    /// Barrage recharge left (s); 0 when ready.
    pub barrage_cd: f32,
    /// Runs over infantry.
    pub can_crush: bool,
    /// Weapon reach (m).
    pub range: f32,
}

/// A commander slot that is a recon or strafe call.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct CasSlot {
    pub slot: u8,
    pub recon: bool,
    pub strafe: bool,
    /// Unlocked, recharged and affordable now.
    pub ready: bool,
    /// What it costs.
    #[serde(default)]
    pub munitions: f32,
}

/// Milestone 68b observation fields ([`crate::PlayerObservation::m68b`]).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct M68bObservation {
    #[serde(default)]
    pub enemies: Vec<SeenEnemy>,
    #[serde(default)]
    pub retreat_points: Vec<KnownRetreatPoint>,
    #[serde(default)]
    pub structures: Vec<SeenStructure>,
    #[serde(default)]
    pub strafe_lanes: Vec<StrafeLane>,
    #[serde(default)]
    pub recon: Vec<SeenRecon>,
    #[serde(default)]
    pub own: Vec<OwnKit>,
    #[serde(default)]
    pub cas: Vec<CasSlot>,
}

impl M68bObservation {
    pub fn enemy(&self, id: SquadId) -> Option<&SeenEnemy> {
        self.enemies.iter().find(|e| e.squad_id == id)
    }

    pub fn kit(&self, id: SquadId) -> Option<&OwnKit> {
        self.own.iter().find(|k| k.squad_id == id)
    }

    /// The known retreat point an enemy of `owner` at `(x, z)` runs to: the nearest one.
    pub fn retreat_point_for(&self, owner: PlayerId, x: f32, z: f32) -> Option<(f32, f32)> {
        self.retreat_points
            .iter()
            .filter(|p| p.owner == owner)
            .min_by(|a, b| {
                crate::dist_sq(x, z, a.x, a.z).total_cmp(&crate::dist_sq(x, z, b.x, b.z))
            })
            .map(|p| (p.x, p.z))
    }
}

/// The kill grenade `s` of army `faction` carries, ready or not: `(range, order-to-blast s)`.
/// Molotovs, incendiaries and satchels are left out: they do not wipe a squad on the run.
pub fn squad_kill_grenade(faction: Faction, s: &Squad) -> Option<(f32, f32)> {
    use crate::GrenadePayload as P;
    if s.role.is_vehicle() || s.role.is_team_weapon() {
        return None;
    }
    if crate::soviet_line_throws_frag(faction, s.role, &s.display_name) {
        return Some((
            crate::SOVIET_FRAG_GRENADE_RANGE,
            crate::SOVIET_FRAG_WINDUP_SECS + crate::SOVIET_FRAG_FUSE_SECS,
        ));
    }
    let g =
        crate::base_tech::commander_grenade(s).or_else(|| crate::squad_grenade(faction, s.role))?;
    match g.payload {
        P::Blast | P::RifleGrenade | P::BundleGrenade | P::Shell { .. } => {
            Some((g.range, g.windup_secs + g.fuse_secs))
        }
        _ => None,
    }
}

impl SimWorld {
    /// The [`M68bObservation`] of `player_id`.
    pub(crate) fn m68b_observation(&self, player_id: PlayerId) -> M68bObservation {
        let Some(player) = self.players.get(player_id as usize) else {
            return M68bObservation::default();
        };
        let team = player.team;
        let faction = player.faction;
        let seen = |x: f32, z: f32| self.is_point_visible_to_team(team, x, z);

        let enemies = self
            .squads
            .values()
            .filter(|s| s.team != team && s.models > 0 && s.boarded_in.is_none())
            .filter(|s| self.is_squad_visible_to_team(s.id, team))
            .map(|s| SeenEnemy {
                squad_id: s.id,
                owner: s.owner,
                role: s.role,
                tag: UnitTag::of(&s.retail_squad, &s.display_name),
                x: s.x,
                z: s.z,
                hp_ratio: s.hp_ratio(),
                models: s.models,
                max_models: s.max_models,
                retreating: s.retreating,
                pinned: s.is_pinned(),
                suppressed: s.is_suppressed(),
                set_up: s.role.is_team_weapon() && s.is_deployed() && s.setup_progress >= 1.0,
                speed: s.cur_speed,
                heading: s.facing_yaw,
            })
            .collect();

        let mut retreat_points = Vec::new();
        let mut enemy_ids: Vec<PlayerId> = self
            .players
            .iter()
            .enumerate()
            .filter(|(_, p)| p.team != team)
            .map(|(i, _)| i as PlayerId)
            .collect();
        enemy_ids.sort_unstable();
        for &pid in &enemy_ids {
            let p = &self.players[pid as usize];
            retreat_points.push(KnownRetreatPoint {
                owner: pid,
                x: p.hq_x,
                z: p.hq_z,
                kind: RetreatPointKind::Hq,
            });
            let okw_point = self.has_building_tech(pid, crate::BuildingTech::OkwRetreatPoint);
            let forward = self
                .rally_point_retreats(pid)
                .into_iter()
                .chain(self.officer_retreat_points(pid))
                .chain(self.forward_assembly_retreat_points(pid))
                .chain(
                    self.buildings
                        .iter()
                        .filter(|b| {
                            okw_point
                                && b.owner == pid
                                && b.kind == BuildingKind::Barracks
                                && b.is_complete()
                        })
                        .map(|b| (b.x, b.z)),
                );
            for (x, z) in forward {
                if seen(x, z) {
                    retreat_points.push(KnownRetreatPoint {
                        owner: pid,
                        x,
                        z,
                        kind: RetreatPointKind::Forward,
                    });
                }
            }
        }

        let mut structures = Vec::new();
        for b in self
            .buildings
            .iter()
            .filter(|b| b.team != team && b.hp > 0.0)
        {
            let okw = self
                .players
                .get(b.owner as usize)
                .is_some_and(|p| p.faction == Faction::Okw);
            if okw && b.kind != BuildingKind::Hq && seen(b.x, b.z) {
                let tag = if b.kind == BuildingKind::Barracks {
                    StructureTag::OkwMedicalTruck
                } else {
                    StructureTag::OkwTruck
                };
                structures.push(SeenStructure {
                    x: b.x,
                    z: b.z,
                    tag,
                });
            }
        }
        for d in self
            .field_defenses
            .iter()
            .filter(|d| d.team != team && !d.destroyed)
        {
            if self.is_forward_assembly(d.id) && seen(d.x, d.z) {
                structures.push(SeenStructure {
                    x: d.x,
                    z: d.z,
                    tag: StructureTag::ForwardAssembly,
                });
            }
        }

        let strafe_lanes = self
            .m55
            .strikes
            .iter()
            .filter(|s| s.team != team && s.elapsed_secs < s.last_impact_secs)
            .filter_map(|s| {
                let (a, b) = (s.corridor_start(), s.corridor_end());
                (seen(a.0, a.1) || seen(b.0, b.1) || seen(s.x, s.z)).then_some(StrafeLane {
                    a,
                    b,
                    half_width: s.corridor_half_width_m.max(1.0),
                    secs_left: s.last_impact_secs - s.elapsed_secs,
                })
            })
            .collect();
        // A recon plane is seen by whoever it flies over: its sweep covers own ground.
        let recon = self
            .recon_reveals
            .iter()
            .filter(|r| r.team != team && r.remaining_secs > 0.0)
            .filter(|r| {
                self.squads.values().any(|s| {
                    s.team == team
                        && s.models > 0
                        && crate::dist_sq(s.x, s.z, r.x, r.z) <= r.radius * r.radius
                })
            })
            .map(|r| SeenRecon {
                x: r.x,
                z: r.z,
                radius: r.radius,
            })
            .collect();

        let usf_grenades = self.has_faction_tech(player_id, crate::FactionTech::UsfGrenades);
        let mills = self.has_building_tech(player_id, crate::BuildingTech::BritishMillsBomb);
        let own = self
            .squads
            .values()
            .filter(|s| s.owner == player_id && s.models > 0)
            .map(|s| {
                let gated = s.role == SquadRole::LineInfantry
                    && ((faction == Faction::UsForces && !usf_grenades)
                        || (faction == Faction::British && !mills));
                // The squad's command card must allow the throw now (a locked card grenade,
                // such as an unresearched one, refuses the order).
                let card_allows = || {
                    self.m23_gate_command(
                        player_id,
                        &crate::SimCommand::ThrowGrenade {
                            squad_id: s.id,
                            x: s.x,
                            z: s.z,
                        },
                    )
                    .is_some()
                };
                let grenade = squad_kill_grenade(faction, s).filter(|_| {
                    !gated
                        && s.grenade_cd_secs <= 0.0
                        && s.pending_throw.is_none()
                        && !s.retreating
                        && card_allows()
                });
                OwnKit {
                    squad_id: s.id,
                    tag: UnitTag::of(&s.retail_squad, &s.display_name),
                    vet_level: s.vet_level,
                    grenade,
                    barrage_cd: s.barrage_cd_secs.max(0.0),
                    can_crush: s.can_crush_infantry(),
                    range: s.weapon.range_far.max(1.0),
                }
            })
            .collect();

        let mut cas = Vec::new();
        if let Some(commander) = self.active_retail_commander(player_id) {
            for (i, row) in commander.doctrine().iter().enumerate() {
                let slot = i as u8;
                let effect = row.effect();
                let recon = matches!(effect, crate::doctrine::DoctrineEffect::Recon { .. });
                let strafe = self
                    .ability_is_directional_air_strike(player_id, slot)
                    .is_some()
                    || matches!(
                        effect,
                        crate::doctrine::DoctrineEffect::Barrage { line: true, .. }
                    );
                if recon || strafe {
                    cas.push(CasSlot {
                        slot,
                        recon,
                        strafe,
                        ready: self.retail_ability_block(player_id, slot).is_none(),
                        munitions: self
                            .doctrine_terms(player_id, row)
                            .map_or(0.0, |t| t.munitions),
                    });
                }
            }
        }

        M68bObservation {
            enemies,
            retreat_points,
            structures,
            strafe_lanes,
            recon,
            own,
            cas,
        }
    }
}
