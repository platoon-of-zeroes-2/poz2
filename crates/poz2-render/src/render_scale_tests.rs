use bevy::ecs::schedule::ScheduleLabel;
use bevy::render::camera::camera_system;
use bevy::render::texture::ManualTextureViews;
use bevy::ui::IsDefaultUiCamera;
use bevy::window::{WindowCreated, WindowResized, WindowResolution, WindowScaleFactorChanged};

use super::*;
use crate::menu_scene::menu_camera;

#[derive(ScheduleLabel, Debug, Hash, PartialEq, Eq, Clone)]
struct Frame;

/// The battlefield's camera over a window, sized by Bevy's own system.
struct Desk {
    world: World,
    eye: GlobalTransform,
    camera: Entity,
    menu: Entity,
    window: Entity,
}

impl Desk {
    fn new(physical: UVec2, factor: f32) -> Self {
        let mut world = World::new();
        world.init_resource::<SceneScale>();
        world.init_resource::<Assets<Image>>();
        world.init_resource::<ManualTextureViews>();
        world.init_resource::<GizmoConfigStore>();
        world.init_resource::<Messages<WindowResized>>();
        world.init_resource::<Messages<WindowCreated>>();
        world.init_resource::<Messages<WindowScaleFactorChanged>>();
        world.init_resource::<Messages<AssetEvent<Image>>>();
        let resolution = WindowResolution::new(physical.x, physical.y).with_scale_factor_override(factor);
        let window = world.spawn((Window { resolution, ..default() }, PrimaryWindow)).id();
        let rts = RtsCamera {
            focus: Vec3::ZERO,
            distance: 40.0,
            yaw: 0.3,
            pitch: 0.7,
            bounds_half_x: 100.0,
            bounds_half_z: 100.0,
            base_elevation: 0.0,
        };
        let eye = Transform::from_xyz(8.0, 26.0, 29.0).looking_at(Vec3::ZERO, Vec3::Y);
        let camera = world
            .spawn((Camera3d::default(), Projection::Perspective(default()), IsDefaultUiCamera, eye, rts))
            .id();
        let menu = world.spawn(menu_camera()).id();
        let mut frame = Schedule::new(Frame);
        frame.add_systems((fit_the_scene, thin_the_lines, camera_system).chain());
        world.add_schedule(frame);
        let mut desk = Self { world, eye: eye.into(), camera, menu, window };
        desk.at(1.0);
        desk
    }

    fn at(&mut self, scale: f32) {
        self.world.resource_mut::<SceneScale>().0 = scale;
        self.world.run_schedule(Frame);
    }

    fn resize(&mut self, physical: UVec2) {
        self.world.get_mut::<Window>(self.window).unwrap().resolution.set_physical_resolution(physical.x, physical.y);
        let (window, size) = (self.window, physical.as_vec2());
        self.world.write_message(WindowResized { window, width: size.x, height: size.y });
        self.world.run_schedule(Frame);
    }

    fn camera(&self) -> &Camera {
        self.world.get(self.camera).unwrap()
    }

    /// Where the ray through a pixel of the window meets the ground.
    fn ground(&self, cursor: Vec2) -> Vec3 {
        let ray = self.camera().viewport_to_world(&self.eye, cursor).unwrap();
        ray.origin + *ray.direction * (-ray.origin.y / ray.direction.y)
    }

    fn on_screen(&self, at: Vec3) -> Vec2 {
        self.camera().world_to_viewport(&self.eye, at).unwrap()
    }

    fn pictures(&mut self) -> usize {
        self.world.query_filtered::<(), With<ScenePicture>>().iter(&self.world).count()
    }
}

/// Clicks, the selection box, bars and badges all go through these two calls, in the window's
/// logical pixels. At every scale, resolution and desktop scaling they give what they give at
/// full resolution, to the pixel.
#[test]
fn a_click_and_a_badge_land_on_the_same_pixel_at_every_scale() {
    for (physical, factor) in [
        (UVec2::new(1920, 1080), 1.0),
        (UVec2::new(1280, 720), 1.0),
        (UVec2::new(1366, 768), 1.0),
        (UVec2::new(2560, 1440), 1.25),
        (UVec2::new(3840, 2160), 1.7),
    ] {
        let mut desk = Desk::new(physical, factor);
        let logical = physical.as_vec2() / factor;
        assert!((desk.camera().logical_viewport_size().unwrap() - logical).abs().max_element() < 0.01);
        let cursors: Vec<Vec2> =
            [(0.02, 0.05), (0.98, 0.04), (0.5, 0.5), (0.31, 0.77), (0.03, 0.97), (0.99, 0.99)].map(|(x, y)| logical * Vec2::new(x, y)).into();
        let full: Vec<(Vec3, Vec2)> = cursors.iter().map(|c| (desk.ground(*c), desk.on_screen(desk.ground(*c)))).collect();
        for scale in SCALES {
            desk.at(scale);
            let drawn = desk.camera().physical_target_size().unwrap();
            assert_eq!(drawn, picture_size(physical, scale), "the picture is as small as it was asked to be");
            assert!((desk.camera().logical_viewport_size().unwrap() - logical).abs().max_element() <= 1.0, "{physical} {scale}");
            for (cursor, (ground, on_screen)) in cursors.iter().zip(&full) {
                // The badge over that spot, and the spot under the cursor seen from the full picture.
                let badge = desk.on_screen(*ground);
                assert!((badge - *on_screen).abs().max_element() < 1.0, "{physical} {scale}: {badge} for {on_screen}");
                let hit = desk.on_screen(desk.ground(*cursor));
                assert!((hit - *cursor).abs().max_element() < 0.05, "{physical} {scale}: {hit} for {cursor}");
            }
        }
    }
}

/// A box dragged round three soldiers at 60% and 70% takes those three and not the fourth just
/// outside it, as at 100%.
#[test]
fn a_selection_box_takes_the_same_soldiers_at_60_and_70_percent() {
    let mut desk = Desk::new(UVec2::new(1920, 1080), 1.0);
    let men = [Vec3::new(-4.0, 1.0, 2.0), Vec3::new(0.0, 1.0, 0.0), Vec3::new(3.0, 1.0, -5.0), Vec3::new(9.0, 1.0, -5.0)];
    let corners = men[..3].iter().map(|m| desk.on_screen(*m)).fold(Rect::EMPTY, |r, p| r.union_point(p)).inflate(3.0);
    let taken = |desk: &Desk| men.map(|m| corners.contains(desk.on_screen(m)));
    assert_eq!(taken(&desk), [true, true, true, false]);
    for scale in [0.6, 0.7] {
        desk.at(scale);
        assert_eq!(taken(&desk), [true, true, true, false], "{scale}");
    }
}

#[test]
fn the_picture_follows_the_window_and_goes_away_at_full_scale() {
    let mut desk = Desk::new(UVec2::new(1920, 1080), 1.0);
    assert_eq!(desk.pictures(), 0, "at full scale the battlefield is drawn straight on the window");
    desk.at(0.5);
    assert_eq!(desk.pictures(), 1);
    let first = desk.world.get::<RenderTarget>(desk.camera).unwrap().as_image().cloned().expect("a picture of its own");
    desk.at(0.5);
    assert_eq!(desk.world.get::<RenderTarget>(desk.camera).unwrap().as_image(), Some(&first), "and the same one every frame");
    desk.resize(UVec2::new(1280, 720));
    assert_eq!(desk.camera().physical_target_size(), Some(UVec2::new(640, 360)));
    assert_eq!(desk.camera().logical_viewport_size(), Some(Vec2::new(1280.0, 720.0)));
    // A minimised window has no size, and nothing is made for it.
    desk.resize(UVec2::ZERO);
    desk.resize(UVec2::new(1280, 720));
    desk.at(1.0);
    assert!(desk.world.get::<RenderTarget>(desk.camera).unwrap().as_image().is_none());
    assert_eq!(desk.camera().physical_target_size(), Some(UVec2::new(1280, 720)), "the window's own size at once");
    let (node, shown) = desk.world.query_filtered::<(&ImageNode, &Visibility), With<ScenePicture>>().single(&desk.world).unwrap();
    assert!(node.image == Handle::default() && *shown == Visibility::Hidden, "the picture's memory is free again");
    desk.at(0.75);
    assert_eq!(desk.pictures(), 1, "one, however often it is switched");
}

/// The picture lies under every screen, takes no click, and is no part of the HUD.
#[test]
fn the_picture_is_out_of_the_interfaces_way() {
    let mut desk = Desk::new(UVec2::new(1920, 1080), 1.0);
    desk.at(0.7);
    let menu = desk.menu;
    let mut picture = desk.world.query_filtered::<EntityRef, With<ScenePicture>>();
    let picture = picture.single(&desk.world).unwrap();
    assert_eq!(picture.get::<GlobalZIndex>(), Some(&GlobalZIndex(i32::MIN)));
    assert_eq!(picture.get::<Pickable>(), Some(&Pickable::IGNORE));
    assert_eq!(picture.get::<UiTargetCamera>().map(|c| c.0), Some(menu));
    assert!(picture.contains::<NeverParkUi>());
    // Behind a menu nothing is drawn on the battlefield, and its last picture is not shown.
    let camera = desk.camera;
    desk.world.get_mut::<Camera>(camera).unwrap().is_active = false;
    desk.at(0.7);
    let shown = *desk.world.query_filtered::<&Visibility, With<ScenePicture>>().single(&desk.world).unwrap();
    assert_eq!(shown, Visibility::Hidden);
}

#[test]
fn only_the_listed_shares_are_ever_drawn() {
    for scale in SCALES {
        assert_eq!(nearest(scale), scale);
    }
    assert_eq!([0.0, 0.62, 0.9, 1.0, 40.0, f32::NAN, f32::INFINITY].map(nearest), [0.5, 0.6, 0.85, 1.0, 1.0, 1.0, 1.0]);
    assert_eq!((step(1.0, -1, false), step(1.0, 1, false), step(1.0, 1, true)), (0.85, 1.0, 0.5));
    assert_eq!(picture_size(UVec2::new(1920, 1080), 0.7), UVec2::new(1344, 756));
    assert_eq!(picture_size(UVec2::new(1, 1), 0.5), UVec2::ONE);
}
