//! Takes the last battlefield off the graphics card: in a menu nobody goes back to a match
//! from, and behind the loading screen, before the next one is put there.
//!
//! A map's textures and meshes are freed a few frames after the last thing that shows them is
//! gone. A launch that cleared the old map and uploaded the new one in one go had both on the
//! card at once, and a menu kept the last one for as long as it was open.

use bevy::ecs::system::SystemParam;
use bevy::prelude::*;

use crate::lobby::{LobbyState, NetMode};
use crate::match_loading::MatchLoader;
use crate::sky_ibl::SkyDome;
use crate::{
    BattlefieldCorpse, BuildingVisual, CombatVfxParticle, CorpseTracker, CrushingProp, DebrisChunk, FieldDefenseVisual,
    FogShroudMesh, MapPropVisual, MapScopedEntity, OverheadHealthBarUi, PointBadgeUi, SmokeVisual, SquadVisual,
    TerrainMaterials, TerrainSurface, TickerUi, falling_trees::FallingTree,
};

/// Everything that belongs to one map or to the match on it.
pub(crate) type OfTheMap = Or<(
    With<TerrainSurface>,
    With<MapPropVisual>,
    With<FogShroudMesh>,
    With<MapScopedEntity>,
    With<SquadVisual>,
    With<BuildingVisual>,
    With<FieldDefenseVisual>,
    With<SmokeVisual>,
    With<OverheadHealthBarUi>,
    With<TickerUi>,
    With<PointBadgeUi>,
    With<BattlefieldCorpse>,
    Or<(With<CrushingProp>, With<FallingTree>)>,
    Or<(With<DebrisChunk>, With<CombatVfxParticle>)>,
)>;

/// The battlefield that is there, with all that holds on to its textures and meshes.
#[derive(SystemParam)]
pub(crate) struct OldBattlefield<'w, 's> {
    things: Query<'w, 's, Entity, OfTheMap>,
    ground: Query<'w, 's, (), With<TerrainSurface>>,
    sky: Query<'w, 's, Entity, With<SkyDome>>,
    tiles: Option<ResMut<'w, crate::ground_tiles::GroundTiles>>,
    stamps: Option<ResMut<'w, crate::ground_stamps::Grounds>>,
    seats: Option<ResMut<'w, crate::seated::Ground>>,
    paint: Option<ResMut<'w, crate::seated::PaintPatches>>,
    corpses: Option<ResMut<'w, CorpseTracker>>,
    units: Option<ResMut<'w, crate::units::UnitRenderLibrary>>,
}

impl OldBattlefield<'_, '_> {
    pub fn is_there(&self) -> bool {
        !self.ground.is_empty()
    }

    /// Clears the field. The sky goes too: the next map brings its own.
    pub fn clear(&mut self, commands: &mut Commands) {
        for thing in self.things.iter().chain(&self.sky) {
            commands.entity(thing).despawn();
        }
        // What the next map would replace anyway, but not before its own textures are there.
        if let Some(tiles) = &mut self.tiles {
            **tiles = default();
        }
        if let Some(stamps) = &mut self.stamps {
            **stamps = default();
        }
        if let Some(seats) = &mut self.seats {
            seats.leave();
        }
        if let Some(paint) = &mut self.paint {
            paint.clear();
        }
        if let Some(corpses) = &mut self.corpses {
            corpses.prev_squads.clear();
            corpses.spawned_corpses.clear();
        }
        if let Some(units) = &mut self.units
            && units.has_coats()
        {
            units.hang_up_the_coats();
        }
    }
}

/// Whether nobody can go back to the field any more. A launch that may still fail (mods that do
/// not fit, another player's game files) leaves a match one could resume alone; the launch itself
/// clears that away.
fn is_past(lobby: &LobbyState, launching: bool) -> bool {
    if !launching {
        return lobby.leaves_no_match();
    }
    let no_mods = lobby.enabled_mod_ids().is_empty() && lobby.native_mods.mod_set().is_vanilla();
    let certain = matches!(lobby.net, NetMode::Offline) && no_mods;
    !lobby.match_behind || certain
}

/// Clears the field as soon as it is past.
fn leave_it_behind(
    mut commands: Commands,
    lobby: Option<ResMut<LobbyState>>,
    loader: Option<Res<MatchLoader>>,
    painted: Option<ResMut<TerrainMaterials>>,
    mut old: OldBattlefield,
) {
    let Some(mut lobby) = lobby else { return };
    if !old.is_there() {
        return;
    }
    if is_past(&lobby, loader.is_some_and(|loader| loader.has_a_map())) {
        old.clear(&mut commands);
        if let Some(mut painted) = painted {
            *painted = default();
        }
        lobby.match_behind = false;
    }
}

pub(crate) struct OldBattlefieldPlugin;

impl Plugin for OldBattlefieldPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(
            Update,
            leave_it_behind.after(crate::menu_scene::sync_menu_scene).before(crate::handle_sim_controls),
        );
    }
}

#[cfg(test)]
#[path = "old_battlefield_tests.rs"]
mod tests;
