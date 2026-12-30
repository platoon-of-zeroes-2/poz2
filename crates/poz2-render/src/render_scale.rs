//! Options → Render Scale: the battlefield drawn at a share of the window's resolution and
//! stretched over it, with the whole interface on top at the window's own.
//!
//! Below 100% the battlefield's camera draws into a picture of its own, and the camera of the
//! menus ([`crate::menu_scene::MenuCamera`]) stays awake to put that picture on the window and the interface over
//! it. Multisampling, depth, ambient occlusion, glow and every lit pixel shrink with it.
//!
//! The picture tells Bevy a scale factor smaller by the same share, so in *logical* pixels the
//! camera is exactly as large as the window. The cursor, the selection box, the health bars and
//! the badges all work in those, and know nothing of the scale.

use bevy::camera::{CameraOutputMode, CameraUpdateSystems, ImageRenderTarget, RenderTarget};
use bevy::image::ImageSampler;
use bevy::light::{Cascades, SimulationLightSystems};
use bevy::prelude::*;
use bevy::render::render_resource::{
    BlendComponent, BlendFactor, BlendOperation, BlendState, Extent3d, TextureDimension, TextureFormat, TextureUsages,
};
use bevy::asset::RenderAssetUsages;
use bevy::window::PrimaryWindow;
use serde::{Deserialize, Deserializer};

use crate::RtsCamera;
use crate::menu_scene::MenuCamera;
use crate::ui_park::NeverParkUi;

/// The shares to choose from.
pub(crate) const SCALES: [f32; 6] = [0.5, 0.6, 0.7, 0.75, 0.85, 1.0];

/// The choice nearest to `scale`; the window's own resolution for anything odd.
pub(crate) fn nearest(scale: f32) -> f32 {
    if !scale.is_finite() {
        return 1.0;
    }
    SCALES.into_iter().min_by(|a, b| (a - scale).abs().total_cmp(&(b - scale).abs())).unwrap_or(1.0)
}

/// The choice `steps` away from `now`; `wrap` cycles past either end.
pub(crate) fn step(now: f32, steps: i32, wrap: bool) -> f32 {
    crate::hud_scale::step_choice(&SCALES, nearest(now), steps, wrap)
}

/// The scale in a file: a number, or the default. Anything odd costs the player this one choice
/// and not the file.
pub(crate) fn scale_on_file<'de, D: Deserializer<'de>>(d: D) -> Result<f32, D::Error> {
    Ok(serde_json::Value::deserialize(d)?.as_f64().map_or(1.0, |v| v as f32))
}

/// The share the battlefield is drawn at this frame. [`crate::menu_scene::sync_menu_scene`]
/// settles it together with which cameras are awake, so no frame is without one on the window.
#[derive(Resource, Debug, Clone, Copy, PartialEq)]
pub(crate) struct SceneScale(pub f32);

impl Default for SceneScale {
    fn default() -> Self {
        SceneScale(1.0)
    }
}

impl SceneScale {
    /// Whether the battlefield has a picture of its own.
    pub(crate) fn apart(self) -> bool {
        self.0 < 0.995
    }
}

/// The battlefield as the window shows it below 100%.
#[derive(Component)]
pub(crate) struct ScenePicture;

/// Size of the picture (px) of a window of `window` px: of the few heights next to `scale`, the
/// one that whole pixels give the window's shape best. With another shape, what the camera says
/// is under the cursor would drift by a pixel or two towards the edge.
pub(crate) fn picture_size(window: UVec2, scale: f32) -> UVec2 {
    let shape = window.x as f32 / window.y.max(1) as f32;
    let near = (window.y as f32 * scale).round() as i32;
    let sizes = [0, -1, 1, -2, 2].map(|off| {
        let height = (near + off).max(1) as f32;
        Vec2::new((height * shape).round().max(1.0), height)
    });
    // The nearest height of those that are as good.
    let off = |size: Vec2| ((size.x / size.y / shape - 1.0).abs() * 1e5) as i32;
    sizes.into_iter().min_by_key(|size| off(*size)).unwrap_or(Vec2::ONE).as_uvec2()
}

/// What the battlefield's camera draws on. The scale factor is taken from the size itself, so
/// that rounding to whole pixels does not move anything.
fn target(handle: Handle<Image>, size: UVec2, window: UVec2, window_factor: f32) -> RenderTarget {
    RenderTarget::Image(ImageRenderTarget { handle, scale_factor: window_factor * size.y as f32 / window.y.max(1) as f32 })
}

fn blank(size: UVec2) -> Image {
    let mut image = Image::new_uninit(
        Extent3d { width: size.x, height: size.y, depth_or_array_layers: 1 },
        TextureDimension::D2,
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::default(),
    );
    image.texture_descriptor.label = Some("battlefield at render scale");
    image.texture_descriptor.usage |= TextureUsages::RENDER_ATTACHMENT;
    image.sampler = ImageSampler::linear();
    image
}

/// Writes what was drawn as wholly solid. The interface blends the picture over the window, and
/// smoke and glass leave holes in its alpha.
fn solid() -> CameraOutputMode {
    let keep = BlendComponent { src_factor: BlendFactor::Zero, dst_factor: BlendFactor::One, operation: BlendOperation::Add };
    CameraOutputMode::Write {
        blend_state: Some(BlendState { color: BlendComponent::REPLACE, alpha: keep }),
        clear_color: ClearColorConfig::Custom(Color::BLACK),
    }
}

/// Points the battlefield's camera at its picture or back at the window, and hangs the picture
/// under the interface.
#[allow(clippy::type_complexity)]
fn fit_the_scene(
    mut commands: Commands,
    scale: Res<SceneScale>,
    images: Option<ResMut<Assets<Image>>>,
    windows: Query<&Window, With<PrimaryWindow>>,
    mut scene: Query<(&mut Camera, &mut RenderTarget, &mut Projection), (With<RtsCamera>, Without<MenuCamera>)>,
    menu: Query<Entity, With<MenuCamera>>,
    mut pictures: Query<(&mut ImageNode, &mut Visibility), With<ScenePicture>>,
    mut drawn: Local<Option<(UVec2, f32)>>,
) {
    let (Ok((mut camera, mut on, mut projection)), Ok(menu), Ok(window)) = (scene.single_mut(), menu.single(), windows.single())
    else {
        return;
    };
    let Some(mut images) = images else { return };
    let shown = if scale.apart() && camera.is_active { Visibility::Inherited } else { Visibility::Hidden };
    for (_, mut visible) in &mut pictures {
        visible.set_if_neq(shown);
    }
    if !scale.apart() {
        if drawn.take().is_some() {
            *on = RenderTarget::default();
            camera.output_mode = CameraOutputMode::default();
            // Bevy looks at a camera's size again only when its projection changes.
            projection.set_changed();
            for (mut node, _) in &mut pictures {
                node.image = Handle::default();
            }
        }
        return;
    }
    let whole = window.physical_size();
    if whole.x == 0 || whole.y == 0 {
        return;
    }
    let want = (picture_size(whole, scale.0), window.scale_factor());
    if *drawn == Some(want) {
        return;
    }
    *drawn = Some(want);
    let handle = images.add(blank(want.0));
    *on = target(handle.clone(), want.0, whole, want.1);
    camera.output_mode = solid();
    projection.set_changed();
    if let Ok((mut node, _)) = pictures.single_mut() {
        node.image = handle;
        return;
    }
    commands.spawn((
        ScenePicture,
        Node {
            position_type: PositionType::Absolute,
            left: px(0),
            top: px(0),
            width: percent(100),
            height: percent(100),
            ..default()
        },
        ImageNode { image: handle, image_mode: NodeImageMode::Stretch, ..default() },
        // Under everything the interface has, and no part of it: Hide HUD leaves it be.
        GlobalZIndex(i32::MIN),
        UiTargetCamera(menu),
        Pickable::IGNORE,
        NeverParkUi,
        shown,
    ));
}

/// The camera of the menus looks at no battlefield, but Bevy would fit shadow maps to it like to
/// any other that is awake, and go through every caster for them.
fn no_shadows_for_the_menus(menu: Query<Entity, With<MenuCamera>>, mut suns: Query<&mut Cascades>) {
    for menu in &menu {
        for mut cascades in &mut suns {
            if cascades.cascades.contains_key(&menu) {
                cascades.cascades.remove(&menu);
            }
        }
    }
}

/// Lines drawn on the battlefield are as many pixels thick as Bevy is told, and the picture's
/// pixels are larger.
fn thin_the_lines(scale: Res<SceneScale>, gizmos: Option<ResMut<GizmoConfigStore>>, mut at: Local<Option<f32>>) {
    let before = at.unwrap_or(1.0);
    if before == scale.0 {
        return;
    }
    let Some(mut gizmos) = gizmos else { return };
    *at = Some(scale.0);
    for (_, config, _) in gizmos.iter_mut() {
        config.line.width *= scale.0 / before;
    }
}

pub(crate) struct RenderScalePlugin;

impl Plugin for RenderScalePlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<SceneScale>().add_systems(
            PostUpdate,
            (
                (fit_the_scene, thin_the_lines).before(CameraUpdateSystems).before(bevy::ui::UiSystems::Prepare),
                no_shadows_for_the_menus
                    .after(SimulationLightSystems::UpdateDirectionalLightCascades)
                    .before(SimulationLightSystems::UpdateLightFrusta),
            ),
        );
    }
}

#[cfg(test)]
#[path = "render_scale_tests.rs"]
mod tests;
