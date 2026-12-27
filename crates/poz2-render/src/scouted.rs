//! What the player at this screen knows of the buildings on the map.
//!
//! An enemy headquarters, base building, field defence or yard extension is not drawn before
//! it has been scouted, and one back in the fog is drawn as it was last seen: the simulation
//! keeps that picture ([`poz2_sim::BuildingMemory`]). Everything that draws, measures or
//! picks a building of the other side asks here and not [`SimWorld::buildings`].

use poz2_sim::construction::retail_constructions::PlacedRetailConstruction;
use poz2_sim::{
    BaseModule, BuildingId, BuildingMemory, BuildingRubble, BuildingVisibility, FieldDefense, PlacedBuilding, PlayerId, SimWorld,
    StructureId, TeamId,
};

use crate::SimResource;

/// The match as one side knows it. `viewer` is `None` for an observer, who sees everything.
#[derive(Clone, Copy)]
pub(crate) struct Known<'w> {
    pub world: &'w SimWorld,
    pub viewer: Option<TeamId>,
}

impl<'w> Known<'w> {
    /// As the side whose fog is drawn knows it.
    pub fn of(sim: &'w SimResource) -> Self {
        Self { world: &sim.world, viewer: crate::pov_team(sim.fog_pov) }
    }

    pub fn to_team(world: &'w SimWorld, team: TeamId) -> Self {
        Self { world, viewer: Some(team) }
    }

    /// All there is.
    #[cfg(test)]
    pub fn to_all(world: &'w SimWorld) -> Self {
        Self { world, viewer: None }
    }

    /// Whether the viewer may be shown what `owner` has unlocked: their own side, or an observer.
    pub fn sees_plans_of(&self, owner: PlayerId) -> bool {
        self.viewer.is_none_or(|team| self.world.players.get(owner as usize).is_some_and(|p| p.team == team))
    }

    fn sight(&self, id: StructureId) -> BuildingVisibility<'w> {
        self.viewer
            .map_or(BuildingVisibility::Live, |team| self.world.building_visibility_for_team(team, id))
    }

    /// The last picture of `id`, if that is all there is of it.
    fn picture(&self, id: StructureId) -> Option<&'w BuildingMemory> {
        match self.sight(id) {
            BuildingVisibility::Ghost(seen) => Some(seen),
            _ => None,
        }
    }

    /// Whether `id` is drawn from memory: it was scouted and lies in the fog again.
    pub fn is_ghost(&self, id: StructureId) -> bool {
        self.picture(id).is_some()
    }

    pub fn buildings(&self) -> Vec<&'w PlacedBuilding> {
        self.world.placed_buildings_for_viewer(self.viewer)
    }

    pub fn building(&self, id: BuildingId) -> Option<&'w PlacedBuilding> {
        match self.sight(StructureId::Building(id)) {
            BuildingVisibility::Hidden => None,
            BuildingVisibility::Live => self.world.buildings.iter().find(|b| b.id == id),
            BuildingVisibility::Ghost(seen) => seen.as_building(),
        }
    }

    /// Standing field defences; enemy mines only where a sweeper shows them.
    pub fn defenses(&self) -> Vec<&'w FieldDefense> {
        self.world.field_defenses_for_viewer(self.viewer)
    }

    pub fn defense(&self, id: u32) -> Option<&'w FieldDefense> {
        match self.sight(StructureId::Defense(id)) {
            BuildingVisibility::Hidden => None,
            BuildingVisibility::Live => self.world.field_defenses.iter().find(|d| d.id == id && !d.destroyed),
            BuildingVisibility::Ghost(seen) => seen.as_defense(),
        }
    }

    /// The retail construction field defence `id` was placed as, as far as it is known.
    pub fn retail_construction(&self, id: u32) -> Option<&'w PlacedRetailConstruction> {
        match self.sight(StructureId::Defense(id)) {
            BuildingVisibility::Hidden => None,
            BuildingVisibility::Live => self.world.retail_construction(id),
            BuildingVisibility::Ghost(seen) => seen.retail_construction(),
        }
    }

    pub fn modules(&self) -> Vec<&'w BaseModule> {
        self.world.base_modules_for_viewer(self.viewer)
    }

    pub fn module(&self, id: u32) -> Option<&'w BaseModule> {
        match self.sight(StructureId::Module(id)) {
            BuildingVisibility::Hidden => None,
            BuildingVisibility::Live => self.world.base_modules.iter().find(|m| m.id == id),
            BuildingVisibility::Ghost(seen) => seen.as_module(),
        }
    }

    pub fn rubble(&self, r: &BuildingRubble) -> bool {
        self.world.building_rubble_known_to_viewer(self.viewer, r)
    }
}

#[cfg(test)]
mod tests {
    use bevy::ecs::system::RunSystemOnce;
    use bevy::prelude::*;
    use poz2_sim::{BuildingKind, FieldDefenseKind, SquadRole};

    use super::*;
    use crate::units::UnitRenderLibrary;
    use crate::{
        BuildingRubbleVisual, BuildingVisual, FieldDefenseVisual, FogPov, SharedAssets, SimResource,
    };

    /// A match on open ground whose two bases are out of sight of each other.
    fn field() -> SimWorld {
        let mut world = SimWorld::from_map(crate::fog::tests::flat_map(), 7);
        world.squads.clear();
        world.step();
        world
    }

    fn enemy_hq(world: &SimWorld) -> (BuildingId, f32, f32) {
        let hq = world.buildings.iter().find(|b| b.owner == 1 && b.kind == BuildingKind::Hq).expect("an enemy HQ");
        (hq.id, hq.x, hq.z)
    }

    /// The client's own systems for what stands on the map, without any model loaded.
    fn screen(world: SimWorld) -> App {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .insert_resource(SharedAssets::default())
            .insert_resource(UnitRenderLibrary::default())
            .insert_resource(crate::m21_render_clarity_tests::sim_with(world, FogPov::Team0Blue))
            .add_systems(
                Update,
                (crate::sync_buildings_and_destruction, crate::sync_field_defenses, crate::sync_base_perimeters),
            );
        app.update();
        app
    }

    fn sim(app: &mut App) -> Mut<'_, SimResource> {
        app.world_mut().resource_mut::<SimResource>()
    }

    fn drawn(app: &mut App) -> Vec<BuildingId> {
        app.update();
        let world = app.world_mut();
        let mut ids: Vec<_> = world.query::<&BuildingVisual>().iter(world).map(|b| b.building_id).collect();
        ids.sort_unstable();
        ids
    }

    /// Sends a squad of player 0 to look at `(x, z)`, or home with it.
    fn look_at(world: &mut SimWorld, at: Option<(f32, f32)>) {
        world.squads.clear();
        if let Some((x, z)) = at {
            let id = world.spawn_squad(0, SquadRole::LineInfantry).expect("a squad");
            let squad = world.squads.get_mut(&id).unwrap();
            (squad.x, squad.z) = (x - 14.0, z);
        }
        world.step();
    }

    #[test]
    fn an_enemy_base_is_drawn_once_scouted_and_then_as_it_was_last_seen() {
        let mut app = screen(field());
        let (hq, x, z) = enemy_hq(&sim(&mut app).world);
        let own: Vec<_> = sim(&mut app).world.buildings.iter().filter(|b| b.team == 0).map(|b| b.id).collect();
        let mut shown = drawn(&mut app);
        assert!(own.iter().all(|id| shown.contains(id)), "one's own base stands");
        assert_eq!(shown.len(), own.len(), "nothing of the enemy's");

        look_at(&mut sim(&mut app).world, Some((x, z)));
        shown = drawn(&mut app);
        assert!(shown.contains(&hq), "scouted");

        // Back in the fog it takes damage and is lost; the screen shows it whole.
        look_at(&mut sim(&mut app).world, None);
        sim(&mut app).world.buildings.iter_mut().find(|b| b.id == hq).unwrap().hp = 5.0;
        look_at(&mut sim(&mut app).world, None);
        assert!(drawn(&mut app).contains(&hq));
        let it = sim(&mut app);
        let known = Known::of(&it);
        assert!(known.is_ghost(StructureId::Building(hq)));
        let ghost = known.building(hq).unwrap();
        assert_eq!(ghost.hp, ghost.max_hp, "its health is what it was");
        sim(&mut app).world.buildings.retain(|b| b.id != hq);
        look_at(&mut sim(&mut app).world, None);
        assert!(drawn(&mut app).contains(&hq), "its loss is not known");

        look_at(&mut sim(&mut app).world, Some((x, z)));
        assert!(!drawn(&mut app).contains(&hq), "seen to be gone");
    }

    #[test]
    fn an_observer_sees_every_building_and_the_other_side_of_a_replay_only_its_own() {
        let mut app = screen(field());
        let all = sim(&mut app).world.buildings.len();
        sim(&mut app).fog_pov = FogPov::ObserverAll;
        assert_eq!(drawn(&mut app).len(), all);
        sim(&mut app).fog_pov = FogPov::Team1Red;
        let theirs = sim(&mut app).world.buildings.iter().filter(|b| b.team == 1).count();
        assert_eq!(drawn(&mut app).len(), theirs);
    }

    #[test]
    fn enemy_field_defences_and_their_rubble_wait_for_a_scout() {
        let mut world = field();
        let (_, x, z) = enemy_hq(&world);
        let (x, z) = (x - 40.0, z);
        let kind = FieldDefenseKind::Bunker;
        world.field_defenses.push(FieldDefense {
            id: 501,
            owner: 1,
            team: 1,
            faction: world.players[1].faction,
            kind,
            x,
            z,
            yaw: 0.0,
            hp: kind.max_hp(),
            max_hp: kind.max_hp(),
            build_progress: 1.0,
            build_time_secs: kind.build_secs(),
            fire_cd: 0.0,
            destroyed: false,
            bunker_upgrade: poz2_sim::BunkerUpgrade::None,
            point_index: None,
            squares_built: 0,
            squares_target: 0,
            square_mines: Vec::new(),
        });
        world.step();
        let mut app = screen(world);
        let shown = |app: &mut App| {
            app.update();
            let world = app.world_mut();
            world.query::<&FieldDefenseVisual>().iter(world).filter(|d| d.defense_id == 501).count()
        };
        assert_eq!(shown(&mut app), 0, "in the fog");
        look_at(&mut sim(&mut app).world, Some((x, z)));
        assert_eq!(shown(&mut app), 1, "in sight");
        look_at(&mut sim(&mut app).world, None);
        sim(&mut app).world.field_defenses.iter_mut().find(|d| d.id == 501).unwrap().destroyed = true;
        sim(&mut app).world.building_rubbles.push(BuildingRubble {
            id: 77,
            x,
            z,
            yaw: 0.0,
            radius: 2.0,
            faction: None,
            is_world_building: false,
            defense_id: Some(501),
        });
        look_at(&mut sim(&mut app).world, None);
        assert_eq!(shown(&mut app), 1, "lost in the fog: still believed in");
        let it = sim(&mut app);
        let known = Known::of(&it);
        assert!(!known.rubble(it.world.building_rubbles.iter().find(|r| r.id == 77).unwrap()));
        look_at(&mut sim(&mut app).world, Some((x, z)));
        assert_eq!(shown(&mut app), 0);
        let it = sim(&mut app);
        assert!(Known::of(&it).rubble(it.world.building_rubbles.iter().find(|r| r.id == 77).unwrap()));
    }

    /// Rubble that the side now looking has not found is taken away.
    #[test]
    fn rubble_goes_with_the_side_that_found_it() {
        let mut world = field();
        let (_, x, z) = enemy_hq(&world);
        world.building_rubbles.push(BuildingRubble {
            id: 78,
            x,
            z,
            yaw: 0.0,
            radius: 2.0,
            faction: None,
            is_world_building: false,
            defense_id: None,
        });
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .insert_resource(SharedAssets::default())
            .insert_resource(crate::RetailSetPieceAssets::default())
            .insert_resource(crate::m21_render_clarity_tests::sim_with(world, FogPov::Team0Blue));
        let piles = |app: &mut App| {
            app.world_mut().run_system_once(crate::sync_building_rubble).unwrap();
            app.world_mut().flush();
            let world = app.world_mut();
            world.query::<&BuildingRubbleVisual>().iter(world).count()
        };
        assert_eq!(piles(&mut app), 0);
        sim(&mut app).fog_pov = FogPov::ObserverAll;
        assert_eq!(piles(&mut app), 1);
        sim(&mut app).fog_pov = FogPov::Team0Blue;
        assert_eq!(piles(&mut app), 0);
    }
}
