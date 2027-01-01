use super::*;

const OFF: RenderAssetUsages = RenderAssetUsages::MAIN_WORLD;
const ON: RenderAssetUsages = RenderAssetUsages::RENDER_WORLD;

fn app() -> App {
    let mut app = App::new();
    app.add_plugins((MinimalPlugins, AssetPlugin::default(), OnFirstUsePlugin));
    app.init_asset::<Image>().init_asset::<Mesh>().init_asset::<StandardMaterial>();
    app
}

/// Only what is drawn is sent, and the whole ground never is.
#[test]
fn a_mesh_goes_to_the_card_when_something_wears_it() {
    let mut app = app();
    let mut meshes = app.world_mut().resource_mut::<Assets<Mesh>>();
    let mut tank = || {
        let mut model = Mesh::from(Cuboid::from_length(1.0));
        model.asset_usage = ON;
        meshes.add(mesh(model))
    };
    let [ours, theirs, ground] = [tank(), tank(), tank()];
    app.world_mut().spawn((Mesh3d(ground.clone()), TerrainSurface));
    let usage = |app: &App, mesh: &Handle<Mesh>| app.world().resource::<Assets<Mesh>>().get(mesh).unwrap().asset_usage;
    app.update();
    assert_eq!([&ours, &theirs, &ground].map(|m| usage(&app, m)), [OFF; 3]);

    let body = app.world_mut().spawn(Mesh3d(ours.clone())).id();
    app.update();
    assert_eq!([&ours, &theirs, &ground].map(|m| usage(&app, m)), [ON, OFF, OFF]);
    app.world_mut().entity_mut(body).insert(Mesh3d(theirs.clone()));
    app.update();
    assert_eq!(usage(&app, &theirs), ON, "the other look of the same entity");
}

#[test]
fn a_picture_goes_to_the_card_when_a_node_or_a_material_shows_it_and_stays_readable() {
    let mut app = app();
    let mut images = app.world_mut().resource_mut::<Assets<Image>>();
    let [node, hidden, sign, unseen] = [0; 4].map(|_| {
        let mut picture = crate::ui_chrome::ui_texture(8, 8, vec![200; 256], false);
        picture.asset_usage = OFF;
        images.add(picture)
    });
    let on_screen = ComputedNode { size: Vec2::splat(20.0), ..default() };
    // A screen that is hidden wears its pictures too.
    let shut = app.world_mut().spawn((ImageNode::new(hidden.clone()), ComputedNode::default())).id();
    app.world_mut().spawn((ImageNode::new(node.clone()), on_screen));
    let material = StandardMaterial { base_color_texture: Some(sign.clone()), ..default() };
    let _kept = app.world_mut().resource_mut::<Assets<StandardMaterial>>().add(material);
    app.update();
    let usage = |app: &App, id: &Handle<Image>| app.world().resource::<Assets<Image>>().get(id).unwrap().asset_usage;
    assert_eq!(usage(&app, &node), OFF | ON, "in the frame it is shown");
    app.update();
    assert_eq!([&sign, &hidden, &unseen].map(|i| usage(&app, i)), [OFF | ON, OFF, OFF]);
    app.world_mut().entity_mut(shut).insert(on_screen);
    app.update();
    assert_eq!(usage(&app, &hidden), OFF | ON, "in the frame its screen opens");
}
