//! What each team knows of the other side's buildings.
//!
//! An enemy headquarters, base building, yard extension, bunker, emplacement or field
//! defense is unknown until one of the team's sight sources (a squad, a recon plane, a
//! flare, a building of its own) first covers the ground it stands on. While it is in sight
//! the team sees it as it is. Back in the fog the team keeps the last picture of it: later
//! damage, repairs, upgrades and even its loss stay unknown until the spot is seen again.
//!
//! Mines are not part of this: they follow [`SimWorld::is_field_defense_visible_to_team`].
//!
//! The renderer draws the world and the minimap from
//! [`SimWorld::placed_buildings_for_viewer`], [`SimWorld::field_defenses_for_viewer`] and
//! [`SimWorld::base_modules_for_viewer`] (the simulation's own types, live or remembered), or
//! from [`SimWorld::visible_buildings_for_team`] when one list of everything is handier.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::base::base_modules::{BaseModule, BaseModuleKind, BaseModuleState};
use crate::construction::retail_constructions::PlacedRetailConstruction;
use crate::protocol::{BunkerUpgrade, Faction, FieldDefense, FieldDefenseKind};
use crate::{
    BaseDefenseKind, BuildingId, BuildingKind, BuildingRubble, PlacedBuilding, PlayerId, SimWorld,
    TeamId,
};

/// Which building: base buildings, field defenses and base modules count their ids apart.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum StructureId {
    /// [`SimWorld::buildings`]: headquarters, base buildings, base bunkers.
    Building(BuildingId),
    /// [`SimWorld::field_defenses`]: bunkers, emplacements, caches, sandbags, wire.
    Defense(u32),
    /// [`SimWorld::base_modules`]: US Forces and British yard extensions.
    Module(u32),
}

/// What kind of building it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum StructureKind {
    Building(BuildingKind),
    Defense(FieldDefenseKind),
    Module(BaseModuleKind),
}

/// A building as the simulation holds it, or as it was when last seen.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum Structure {
    /// Its production queue, rally point and gun clock are its owner's business: empty here.
    Building(PlacedBuilding),
    /// `retail` is the retail construction it was placed as, if any
    /// ([`SimWorld::retail_construction`]).
    Defense {
        defense: FieldDefense,
        retail: Option<PlacedRetailConstruction>,
    },
    Module(BaseModule),
}

/// A picture of one building at one moment.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BuildingMemory {
    /// The army it belongs to.
    pub faction: Faction,
    /// Tick this picture was taken.
    pub seen_tick: u64,
    pub structure: Structure,
}

impl BuildingMemory {
    pub fn id(&self) -> StructureId {
        match &self.structure {
            Structure::Building(b) => StructureId::Building(b.id),
            Structure::Defense { defense, .. } => StructureId::Defense(defense.id),
            Structure::Module(m) => StructureId::Module(m.id),
        }
    }

    pub fn kind(&self) -> StructureKind {
        match &self.structure {
            Structure::Building(b) => StructureKind::Building(b.kind),
            Structure::Defense { defense, .. } => StructureKind::Defense(defense.kind),
            Structure::Module(m) => StructureKind::Module(m.kind),
        }
    }

    pub fn owner(&self) -> PlayerId {
        match &self.structure {
            Structure::Building(b) => b.owner,
            Structure::Defense { defense, .. } => defense.owner,
            Structure::Module(m) => m.owner,
        }
    }

    pub fn team(&self) -> TeamId {
        match &self.structure {
            Structure::Building(b) => b.team,
            Structure::Defense { defense, .. } => defense.team,
            Structure::Module(m) => m.team,
        }
    }

    /// Where it stands: world `(x, z)` in metres.
    pub fn position(&self) -> (f32, f32) {
        match &self.structure {
            Structure::Building(b) => (b.x, b.z),
            Structure::Defense { defense, .. } => (defense.x, defense.z),
            Structure::Module(m) => (m.x, m.z),
        }
    }

    /// Which way it faces (yaw, radians).
    pub fn facing(&self) -> f32 {
        match &self.structure {
            Structure::Building(b) => b.yaw,
            Structure::Defense { defense, .. } => defense.yaw,
            Structure::Module(m) => m.yaw,
        }
    }

    pub fn hp(&self) -> f32 {
        match &self.structure {
            Structure::Building(b) => b.hp,
            Structure::Defense { defense, .. } => defense.hp,
            Structure::Module(m) => m.hp,
        }
    }

    pub fn max_hp(&self) -> f32 {
        match &self.structure {
            Structure::Building(b) => b.max_hp,
            Structure::Defense { defense, .. } => defense.max_hp,
            Structure::Module(m) => m.max_hp,
        }
    }

    /// How much of the work on it is done, 0 to 1.
    pub fn construction_progress(&self) -> f32 {
        match &self.structure {
            Structure::Building(b) => b.build_progress,
            Structure::Defense { defense, .. } => defense.build_progress,
            Structure::Module(m) => m.progress,
        }
        .clamp(0.0, 1.0)
    }

    /// Built and standing.
    pub fn is_complete(&self) -> bool {
        match &self.structure {
            Structure::Building(b) => b.is_complete(),
            Structure::Defense { defense, .. } => {
                !defense.destroyed && defense.build_progress >= 0.999
            }
            Structure::Module(m) => m.is_functional(),
        }
    }

    /// A wreck its owner can still repair: a headquarters or command post shot to a husk.
    pub fn is_ruin(&self) -> bool {
        match &self.structure {
            Structure::Building(b) => b.hp <= 0.0,
            Structure::Defense { .. } => false,
            Structure::Module(m) => m.state == BaseModuleState::Wrecked,
        }
    }

    /// The upgrade a field bunker carries ([`BunkerUpgrade::None`] for everything else).
    pub fn bunker_upgrade(&self) -> BunkerUpgrade {
        match &self.structure {
            Structure::Defense { defense, .. } => defense.bunker_upgrade,
            _ => BunkerUpgrade::None,
        }
    }

    /// [`SimWorld::base_defense_kind`] of a remembered base bunker.
    pub fn base_defense_kind(&self) -> Option<BaseDefenseKind> {
        (self.kind() == StructureKind::Building(BuildingKind::BaseBunker))
            .then(|| BaseDefenseKind::for_faction(self.faction))
    }

    /// The remembered base building, for code that draws a [`PlacedBuilding`].
    pub fn as_building(&self) -> Option<&PlacedBuilding> {
        match &self.structure {
            Structure::Building(b) => Some(b),
            _ => None,
        }
    }

    /// The remembered field defense, for code that draws a [`FieldDefense`].
    pub fn as_defense(&self) -> Option<&FieldDefense> {
        match &self.structure {
            Structure::Defense { defense, .. } => Some(defense),
            _ => None,
        }
    }

    /// The remembered base module, for code that draws a [`BaseModule`].
    pub fn as_module(&self) -> Option<&BaseModule> {
        match &self.structure {
            Structure::Module(m) => Some(m),
            _ => None,
        }
    }

    /// The retail construction a remembered field defense was placed as.
    pub fn retail_construction(&self) -> Option<&PlacedRetailConstruction> {
        match &self.structure {
            Structure::Defense { retail, .. } => retail.as_ref(),
            _ => None,
        }
    }
}

/// How a team sees one building ([`SimWorld::building_visibility_for_team`]).
#[derive(Debug, Clone, Copy)]
pub enum BuildingVisibility<'a> {
    /// Never scouted, or known to be gone: draw nothing.
    Hidden,
    /// Its own, an ally's, or an enemy's in sight: draw the simulation's building.
    Live,
    /// Scouted, now in the fog: draw this picture of it, whatever has become of it since.
    Ghost(&'a BuildingMemory),
}

impl BuildingVisibility<'_> {
    pub fn is_hidden(&self) -> bool {
        matches!(self, Self::Hidden)
    }

    pub fn is_live(&self) -> bool {
        matches!(self, Self::Live)
    }

    pub fn is_ghost(&self) -> bool {
        matches!(self, Self::Ghost(_))
    }
}

/// One building a team sees or remembers ([`SimWorld::visible_buildings_for_team`]).
#[derive(Debug, Clone)]
pub struct VisibleBuilding {
    /// In sight now; `false` for the last picture of one back in the fog.
    pub live: bool,
    pub memory: BuildingMemory,
}

/// The enemy buildings each team has scouted, by team.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ScoutedBuildings {
    memory: [BTreeMap<StructureId, BuildingMemory>; 2],
    /// Emplacement rubble ([`BuildingRubble::id`]) each team has seen or left itself.
    rubble: [BTreeSet<u32>; 2],
}

impl SimWorld {
    fn owner_faction(&self, owner: PlayerId) -> Faction {
        self.players
            .get(usize::from(owner))
            .map_or(Faction::Soviet, |p| p.faction)
    }

    fn picture_of_building(&self, b: &PlacedBuilding) -> BuildingMemory {
        BuildingMemory {
            faction: self.owner_faction(b.owner),
            seen_tick: self.tick,
            structure: Structure::Building(PlacedBuilding {
                fire_cooldown: 0.0,
                rally_point: None,
                production_queue: Vec::new(),
                ..*b
            }),
        }
    }

    fn picture_of_defense(&self, d: &FieldDefense) -> BuildingMemory {
        BuildingMemory {
            faction: d.faction,
            seen_tick: self.tick,
            structure: Structure::Defense {
                defense: d.clone(),
                retail: self.retail_construction(d.id).cloned(),
            },
        }
    }

    fn picture_of_module(&self, m: &BaseModule) -> BuildingMemory {
        BuildingMemory {
            faction: m.kind.faction(),
            seen_tick: self.tick,
            structure: Structure::Module(m.clone()),
        }
    }

    /// Take in what each team sees of the other side's buildings this tick, and forget the
    /// remembered ones whose ground is in sight and empty.
    pub(crate) fn step_scouted_buildings(&mut self) {
        let mut scouted = std::mem::take(&mut self.scouted_buildings);
        for team in 0..2u8 {
            let sees = |x: f32, z: f32| self.is_point_visible_to_team(team, x, z);
            let memory = &mut scouted.memory[usize::from(team)];
            for b in &self.buildings {
                if b.team != team && sees(b.x, b.z) {
                    memory.insert(StructureId::Building(b.id), self.picture_of_building(b));
                }
            }
            for d in &self.field_defenses {
                if d.team != team && !d.destroyed && !d.kind.is_mine() && sees(d.x, d.z) {
                    memory.insert(StructureId::Defense(d.id), self.picture_of_defense(d));
                }
            }
            for m in &self.base_modules {
                if m.team != team && sees(m.x, m.z) {
                    memory.insert(StructureId::Module(m.id), self.picture_of_module(m));
                }
            }
            // Whatever was not seen again this tick though its ground is in sight is gone.
            memory.retain(|_, seen| {
                let (x, z) = seen.position();
                seen.seen_tick == self.tick || !sees(x, z)
            });

            let known = &mut scouted.rubble[usize::from(team)];
            for r in self.building_rubbles.iter().filter(|r| !r.is_world_building) {
                let own = || {
                    r.defense_id.is_some_and(|id| {
                        self.field_defenses.iter().any(|d| d.id == id && d.team == team)
                    })
                };
                if !known.contains(&r.id) && (own() || sees(r.x, r.z)) {
                    known.insert(r.id);
                }
            }
        }
        self.scouted_buildings = scouted;
    }

    fn building_memories(&self, team: TeamId) -> impl Iterator<Item = &BuildingMemory> {
        self.scouted_buildings
            .memory
            .get(usize::from(team))
            .into_iter()
            .flat_map(BTreeMap::values)
    }

    /// The team of building `id`, `None` when the simulation has it no more.
    fn structure_team(&self, id: StructureId) -> Option<TeamId> {
        match id {
            StructureId::Building(id) => self.buildings.iter().find(|b| b.id == id).map(|b| b.team),
            StructureId::Defense(id) => self
                .field_defenses
                .iter()
                .find(|d| d.id == id && !d.destroyed)
                .map(|d| d.team),
            StructureId::Module(id) => self.base_modules.iter().find(|m| m.id == id).map(|m| m.team),
        }
    }

    /// Whether `team` holds a picture of the enemy building `id` taken this very tick.
    fn scouted_now(&self, team: TeamId, id: StructureId) -> bool {
        self.scouted_buildings
            .memory
            .get(usize::from(team))
            .and_then(|m| m.get(&id))
            .is_some_and(|seen| seen.seen_tick == self.tick)
    }

    /// How `team` sees building `id`: [`BuildingVisibility::Live`] for its own side's and
    /// enemy ones in sight, [`BuildingVisibility::Ghost`] for a scouted one back in the fog
    /// (also one that has been destroyed there), else [`BuildingVisibility::Hidden`]. An
    /// enemy mine is live only where a sweeper shows it.
    pub fn building_visibility_for_team(&self, team: TeamId, id: StructureId) -> BuildingVisibility<'_> {
        let standing = self.structure_team(id);
        if standing == Some(team) {
            return BuildingVisibility::Live;
        }
        if let StructureId::Defense(did) = id
            && let Some(mine) = self
                .field_defenses
                .iter()
                .find(|d| d.id == did && !d.destroyed && d.kind.is_mine())
        {
            return if self.is_field_defense_visible_to_team(team, mine) {
                BuildingVisibility::Live
            } else {
                BuildingVisibility::Hidden
            };
        }
        match self
            .scouted_buildings
            .memory
            .get(usize::from(team))
            .and_then(|m| m.get(&id))
        {
            Some(seen) if seen.seen_tick == self.tick && standing.is_some() => BuildingVisibility::Live,
            Some(seen) if seen.seen_tick != self.tick => BuildingVisibility::Ghost(seen),
            // Gone since this tick's step (a cancelled site), in plain sight.
            _ => BuildingVisibility::Hidden,
        }
    }

    /// The scouted enemy buildings `team` has out of sight, as it last saw them. Some may be
    /// damaged, finished or destroyed by now.
    pub fn ghost_buildings_for_team(&self, team: TeamId) -> Vec<&BuildingMemory> {
        self.building_memories(team)
            .filter(|seen| seen.seen_tick != self.tick)
            .collect()
    }

    /// Everything `team` sees or remembers standing: its own side's buildings and the enemy
    /// ones it has scouted. See [`Self::visible_buildings_for_viewer`].
    pub fn visible_buildings_for_team(&self, team: TeamId) -> Vec<VisibleBuilding> {
        self.visible_buildings_for_viewer(Some(team))
    }

    /// Everything `viewer` sees or remembers standing; `None` is an observer, a replay with
    /// all vision or a match with the fog off, who sees every building as it is.
    pub fn visible_buildings_for_viewer(&self, viewer: Option<TeamId>) -> Vec<VisibleBuilding> {
        let live = |memory| VisibleBuilding { live: true, memory };
        let mut out: Vec<VisibleBuilding> = Vec::new();
        for b in &self.buildings {
            if self.building_is_live(viewer, b) {
                out.push(live(self.picture_of_building(b)));
            }
        }
        for d in &self.field_defenses {
            if self.defense_is_live(viewer, d) {
                out.push(live(self.picture_of_defense(d)));
            }
        }
        for m in &self.base_modules {
            if self.module_is_live(viewer, m) {
                out.push(live(self.picture_of_module(m)));
            }
        }
        out.extend(self.ghosts(viewer).cloned().map(|memory| VisibleBuilding { live: false, memory }));
        out
    }

    fn building_is_live(&self, viewer: Option<TeamId>, b: &PlacedBuilding) -> bool {
        viewer.is_none_or(|team| b.team == team || self.scouted_now(team, StructureId::Building(b.id)))
    }

    fn defense_is_live(&self, viewer: Option<TeamId>, d: &FieldDefense) -> bool {
        !d.destroyed
            && viewer.is_none_or(|team| {
                d.team == team
                    || if d.kind.is_mine() {
                        self.is_field_defense_visible_to_team(team, d)
                    } else {
                        self.scouted_now(team, StructureId::Defense(d.id))
                    }
            })
    }

    fn module_is_live(&self, viewer: Option<TeamId>, m: &BaseModule) -> bool {
        viewer.is_none_or(|team| m.team == team || self.scouted_now(team, StructureId::Module(m.id)))
    }

    fn ghosts(&self, viewer: Option<TeamId>) -> impl Iterator<Item = &BuildingMemory> {
        viewer
            .into_iter()
            .flat_map(|team| self.building_memories(team))
            .filter(|seen| seen.seen_tick != self.tick)
    }

    /// The base buildings to draw for `viewer` (`None` sees all): the simulation's own where
    /// they are in sight, the last picture of the scouted ones in the fog. Draw these where
    /// [`SimWorld::buildings`] was drawn.
    pub fn placed_buildings_for_viewer(&self, viewer: Option<TeamId>) -> Vec<&PlacedBuilding> {
        let live = self.buildings.iter().filter(|b| self.building_is_live(viewer, b));
        live.chain(self.ghosts(viewer).filter_map(BuildingMemory::as_building))
            .collect()
    }

    /// [`Self::placed_buildings_for_viewer`] for [`SimWorld::field_defenses`]: standing ones
    /// only, enemy mines only where a sweeper of the viewer's team shows them.
    pub fn field_defenses_for_viewer(&self, viewer: Option<TeamId>) -> Vec<&FieldDefense> {
        let live = self.field_defenses.iter().filter(|d| self.defense_is_live(viewer, d));
        live.chain(self.ghosts(viewer).filter_map(BuildingMemory::as_defense))
            .collect()
    }

    /// [`Self::placed_buildings_for_viewer`] for [`SimWorld::base_modules`].
    pub fn base_modules_for_viewer(&self, viewer: Option<TeamId>) -> Vec<&BaseModule> {
        let live = self.base_modules.iter().filter(|m| self.module_is_live(viewer, m));
        live.chain(self.ghosts(viewer).filter_map(BuildingMemory::as_module))
            .collect()
    }

    /// Whether `viewer` knows of rubble `r` (`None` sees all). The ruins of map houses always
    /// show; an emplacement's only once its team has seen the spot, so rubble never gives
    /// away, or stands in, a building the team still believes in.
    pub fn building_rubble_known_to_viewer(&self, viewer: Option<TeamId>, r: &BuildingRubble) -> bool {
        r.is_world_building
            || viewer.is_none_or(|team| {
                self.scouted_buildings
                    .rubble
                    .get(usize::from(team))
                    .is_some_and(|known| known.contains(&r.id))
            })
    }

    /// The scouted buildings in [`SimWorld::state_hash`] (no words before the first contact).
    pub(crate) fn scouted_buildings_hash_words(&self) -> Vec<u64> {
        let mut words = Vec::new();
        for (team, memory) in self.scouted_buildings.memory.iter().enumerate() {
            for (id, seen) in memory {
                let id = match *id {
                    StructureId::Building(id) => u64::from(id),
                    StructureId::Defense(id) => u64::from(id) | 1 << 40,
                    StructureId::Module(id) => u64::from(id) | 2 << 40,
                };
                words.push(id | (team as u64) << 48);
                words.push(seen.seen_tick);
                words.push(u64::from(seen.hp().to_bits()) | u64::from(seen.construction_progress().to_bits()) << 32);
            }
        }
        for (team, known) in self.scouted_buildings.rubble.iter().enumerate() {
            words.extend(known.iter().map(|id| u64::from(*id) | (team as u64) << 48 | 1 << 56));
        }
        words
    }
}
