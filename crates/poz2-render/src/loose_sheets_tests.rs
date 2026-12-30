use super::*;
use crate::props::{MipMode, normal_image_rg8, prop_linear_image};
use crate::test_pictures::Stage;

fn sheet(px: u32, alpha: u8) -> Image {
    let texels = (0..px * px).flat_map(|i| [(i % px) as u8, (i / px) as u8, 90, alpha]).collect();
    let mut image = prop_linear_image(px, px, texels, MipMode::Color);
    image.texture_descriptor.format = TextureFormat::Rgba8UnormSrgb;
    image
}

#[test]
fn a_sheet_says_itself_what_it_is() {
    assert!(matches!(kind_of(&sheet(256, 255)), Some(Sheet::Opaque(None))));
    assert!(matches!(kind_of(&sheet(256, 90)), Some(Sheet::Alpha(None))));
    assert!(matches!(kind_of(&normal_image_rg8(256, 256, vec![128; 256 * 256 * 4])), Some(Sheet::Pair)));
    assert!(matches!(kind_of(&prop_linear_image(256, 256, vec![9; 256 * 256 * 4], MipMode::Linear)), Some(Sheet::Data)));

    assert!(kind_of(&sheet(128, 255)).is_none(), "small");
    let picture = crate::ui_chrome::ui_texture(512, 512, vec![200; 512 * 512 * 4], true);
    assert!(kind_of(&picture).is_none(), "the interface is drawn texel for texel");
    let mut read = sheet(256, 255);
    read.asset_usage = RenderAssetUsages::default();
    assert!(kind_of(&read).is_none(), "somebody reads it");
    assert!(kind_of(&Finish { blocks: true, max_px: None }.finish(sheet(256, 255), Sheet::Opaque(None))).is_none(), "done");
}

/// In the frame it is added, and no bigger than the preset has it.
#[test]
fn a_sheet_is_packed_before_the_card_has_it() {
    let Some(mut stage) = Stage::new(64, 64, |app| {
        app.add_plugins(LooseSheetsPlugin);
        app.insert_resource(GameOptions {
            graphics_quality: crate::graphics_presets::GraphicsQuality::UltraLow,
            ..default()
        });
    }) else {
        return;
    };
    let world = stage.app.world_mut();
    let blocks = takes_blocks(world.resource::<RenderDevice>());
    let handle = world.resource_mut::<Assets<Image>>().add(sheet(1024, 90));
    stage.app.update();
    let images = stage.app.world().resource::<Assets<Image>>();
    let made = &images.get(&handle).unwrap().texture_descriptor;
    assert_eq!(made.size.width, 512);
    assert_eq!(made.format == TextureFormat::Bc3RgbaUnormSrgb, blocks);
}
