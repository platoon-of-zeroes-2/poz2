//! What may never be drawn goes to the card when something draws it.
//!
//! A match has two to four of the five armies, and of those it builds a few of all their kinds;
//! the interface has a picture for every unit, commander, medal and page of the game. All of it
//! used to lie on the card from the start. Now a mesh of [`crate::units`] and a picture of
//! [`crate::gui::UiIconBank`] are only in system memory (`RenderAssetUsages::MAIN_WORLD`) until
//! an entity wears them. They are on the card in that same frame, so nothing pops in.
//!
//! Every screen of the game stands ready from the start, hidden, with all its pictures on. A
//! picture of a node goes to the card once that node has room on the screen, not before.

use bevy::asset::{AssetEventSystems, RenderAssetUsages};
use bevy::prelude::*;
use bevy::ui::UiSystems;

use crate::TerrainSurface;

pub(crate) struct OnFirstUsePlugin;

impl Plugin for OnFirstUsePlugin {
    fn build(&self, app: &mut App) {
        // The renderer hears of a change by the events of the frame.
        let pictures = send_pictures.after(UiSystems::Layout).after(crate::ui_chrome::paint_chrome);
        app.add_systems(PostUpdate, (send_meshes, pictures).before(AssetEventSystems));
    }
}

/// `mesh`, small and off the card until it is drawn.
pub(crate) fn mesh(mut mesh: Mesh) -> Mesh {
    crate::mesh_pack::make_small(&mut mesh);
    mesh.asset_usage = RenderAssetUsages::MAIN_WORLD;
    mesh
}

/// Not the ground: its whole mesh is read all the time and drawn by its tiles.
#[allow(clippy::type_complexity)]
fn send_meshes(worn: Query<&Mesh3d, (Changed<Mesh3d>, Without<TerrainSurface>)>, mut meshes: ResMut<Assets<Mesh>>) {
    for Mesh3d(mesh) in &worn {
        if meshes.get(mesh).is_some_and(|m| m.asset_usage == RenderAssetUsages::MAIN_WORLD)
            && let Some(mut mesh) = meshes.get_mut(mesh)
        {
            // For good: nobody reads it here.
            mesh.asset_usage = RenderAssetUsages::RENDER_WORLD;
        }
    }
}

#[allow(clippy::type_complexity)]
fn send_pictures(
    shown: Query<(&ImageNode, &ComputedNode), Or<(Changed<ImageNode>, Changed<ComputedNode>)>>,
    mut painted: MessageReader<AssetEvent<StandardMaterial>>,
    materials: Option<Res<Assets<StandardMaterial>>>,
    mut images: ResMut<Assets<Image>>,
) {
    for (node, _) in shown.iter().filter(|(_, laid_out)| laid_out.size().min_element() > 0.0) {
        send_picture(&node.image, &mut images);
    }
    let Some(materials) = materials else { return };
    for event in painted.read() {
        let (AssetEvent::Added { id } | AssetEvent::Modified { id }) = event else { continue };
        let Some(material) = materials.get(*id) else { continue };
        for picture in [&material.base_color_texture, &material.emissive_texture].into_iter().flatten() {
            send_picture(picture, &mut images);
        }
    }
}

fn send_picture(picture: &Handle<Image>, images: &mut Assets<Image>) {
    if images.get(picture).is_some_and(|i| i.asset_usage == RenderAssetUsages::MAIN_WORLD)
        && let Some(mut image) = images.get_mut(picture)
    {
        // Glyphs of the map are cut from these pictures, so the pixels stay.
        image.asset_usage |= RenderAssetUsages::RENDER_WORLD;
    }
}

#[cfg(test)]
#[path = "on_first_use_tests.rs"]
mod tests;
