//! What a player reads off the field for the finer points of the game: which of his squads can
//! hide in a crater, whose gun a crew serves, what lies about to be picked up, who can merge
//! into whom, where the forward retreat point is, and which wire can be cut.
//!
//! All of it is the player's own army or what his team sees. The rules that use it are
//! [`crate::ai_infiltration`], [`crate::ai_salvage_crew`] and [`crate::ai_forward_ground`].

use crate::squad_kits::AbilityArchetype;
use crate::visibility::cover_camouflage::cover_camo;
use crate::{PlayerId, SimWorld, SquadId, SquadRole, SquadUpgrade, dist_sq};

/// Wire this near (m) to a squad that can cut it is told to it.
const WIRE_SEEN_M: f32 = 26.0;

/// A squad that hides wherever there is cover: Commandos, Stormtroopers, Jäger Light Infantry,
/// Partisans, Fallschirmjäger.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Infiltrator {
    pub squad: SquadId,
    pub vet: u8,
    /// The smoke grenade on its card, when it can be thrown and paid for now.
    pub smoke: Option<String>,
}

/// A crewed gun that was built for another army.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct BorrowedGun {
    pub squad: SquadId,
    pub vet: u8,
}

/// A handheld weapon on the ground, in the team's sight.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct LooseWeapon {
    pub id: u32,
    pub x: f32,
    pub z: f32,
    /// It hurts armour.
    pub anti_tank: bool,
    /// Own squads with a free hand for it.
    pub takers: Vec<SquadId>,
}

/// The forward retreat point.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ForwardPoint {
    pub on: bool,
    pub at: Vec<(f32, f32)>,
}

/// A piece of the map's barbed wire near a squad with cutters.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct WireAhead {
    pub squad: SquadId,
    pub prop_id: u32,
    pub x: f32,
    pub z: f32,
}

/// See the module's documentation.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct CraftView {
    pub infiltrators: Vec<Infiltrator>,
    pub borrowed: Vec<BorrowedGun>,
    pub loose: Vec<LooseWeapon>,
    /// Conscripts that can merge into others.
    pub conscripts: Vec<SquadId>,
    pub forward: Option<ForwardPoint>,
    pub wire: Vec<WireAhead>,
    /// Own mortars and guns at a barrage, or on their way to where they fire it from.
    pub barraging: Vec<SquadId>,
}

impl SimWorld {
    pub(crate) fn craft_view(&self, player: PlayerId) -> CraftView {
        let Some(p) = self.players.get(player as usize) else {
            return CraftView::default();
        };
        let own = || {
            (self.squads.values())
                .filter(move |s| s.owner == player && s.models > 0 && s.boarded_in.is_none())
        };
        CraftView {
            infiltrators: own()
                .filter(|s| s.role.is_infantry() && !s.role.is_team_weapon())
                .filter(|s| s.role != SquadRole::Sniper && cover_camo(s).is_some())
                .map(|s| Infiltrator {
                    squad: s.id,
                    vet: s.vet_level,
                    smoke: self.smoke_in_hand(s),
                })
                .collect(),
            borrowed: own()
                .filter(|s| s.role.is_team_weapon() && s.origin_faction != p.faction)
                .map(|s| BorrowedGun {
                    squad: s.id,
                    vet: s.vet_level,
                })
                .collect(),
            loose: (self.dropped_slot_items.iter())
                .filter(|i| self.is_point_visible_to_team(p.team, i.x, i.z))
                .map(|i| LooseWeapon {
                    id: i.id,
                    x: i.x,
                    z: i.z,
                    anti_tank: matches!(
                        i.upgrade,
                        SquadUpgrade::Ptrs
                            | SquadUpgrade::Panzerschreck
                            | SquadUpgrade::Bazooka
                            | SquadUpgrade::Piat
                    ),
                    takers: own()
                        .filter(|s| !s.retreating && crate::slot_item_fits(s, i.upgrade))
                        .map(|s| s.id)
                        .collect(),
                })
                .collect(),
            conscripts: own()
                .filter(|s| p.faction == crate::Faction::Soviet && !s.retreating)
                .filter(|s| crate::is_conscript_squad(p.faction, s.role, &s.display_name))
                .map(|s| s.id)
                .collect(),
            forward: self.forward_point(player),
            wire: self.wire_ahead(player),
            barraging: own()
                .filter(|s| self.is_squad_barraging(s.id))
                .map(|s| s.id)
                .collect(),
        }
    }

    fn smoke_in_hand(&self, s: &crate::Squad) -> Option<String> {
        let kit = self.squad_kit(s)?;
        (kit.abilities.iter())
            .find(|a| {
                a.archetype == AbilityArchetype::SmokeGrenade
                    && s.vet_level >= a.vet_required
                    && self.ability_lock(s, a).is_none()
            })
            .map(|a| a.stem.clone())
    }

    fn forward_point(&self, player: PlayerId) -> Option<ForwardPoint> {
        if !self.has_forward_retreat(player) {
            return None;
        }
        let on = self.forward_retreat_enabled(player);
        let truck = self.has_building_tech(player, crate::BuildingTech::OkwRetreatPoint);
        let mut at: Vec<(f32, f32)> = (self.buildings.iter())
            .filter(|b| truck && b.owner == player && b.kind == crate::BuildingKind::Barracks)
            .filter(|b| b.is_complete())
            .map(|b| (b.x, b.z))
            .collect();
        at.extend(
            (self.field_defenses.iter())
                .filter(|d| d.owner == player && !d.destroyed)
                .filter(|d| {
                    let point = crate::base::forward_assembly::ForwardAssemblyUpgrade::RetreatPoint;
                    self.forward_assembly_has(d.id, point)
                })
                .map(|d| (d.x, d.z)),
        );
        (!at.is_empty()).then_some(ForwardPoint { on, at })
    }

    fn wire_ahead(&self, player: PlayerId) -> Vec<WireAhead> {
        let mut out = Vec::new();
        for s in self.squads.values() {
            let free = s.owner == player
                && s.role == SquadRole::Pioneer
                && s.target_pos.is_none()
                && self.squad_can_cut_wire(s.id);
            if !free {
                continue;
            }
            for solid in self.nav.solids() {
                if dist_sq(solid.x, solid.z, s.x, s.z) > WIRE_SEEN_M * WIRE_SEEN_M {
                    continue;
                }
                let prop = (self.map.placed_entities.iter()).find(|e| e.id == solid.entity_id);
                if prop.is_some_and(|e| {
                    crate::vehicles::vehicle_crush::is_map_barbed_wire(&e.ebp_name)
                }) {
                    out.push(WireAhead {
                        squad: s.id,
                        prop_id: solid.entity_id,
                        x: solid.x,
                        z: solid.z,
                    });
                }
            }
        }
        out
    }
}
