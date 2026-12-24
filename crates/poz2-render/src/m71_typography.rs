//! Milestone 71 Lane B: retail type.
//!
//! Company of Heroes 2 sets its UI in three families embedded in `coh2ui.gfx`: PT Serif Bold
//! for titles, buttons and counters, PT Sans for running text, and Special Elite (a worn
//! typewriter) on paper. [`RetailFaces`] converts them from the player's own install at run
//! time (`poz2_art::gfx_font`); without one the HUD keeps its system font everywhere.
//!
//! Retail also bakes a soft drop shadow into its type. Bevy 0.15 has no text shadow, so
//! [`TextShadowPlugin`] adds one while the glyphs are extracted for rendering: no extra
//! entities, no layout cost.

use bevy::prelude::*;
use bevy::render::sync_world::TemporaryRenderEntity;
use bevy::render::{Extract, ExtractSchedule, RenderApp};
use bevy::ui::{ExtractedGlyph, ExtractedUiItem, ExtractedUiNode, ExtractedUiNodes, RenderUiSystem};
use poz2_art::{GfxFont, find_gfx_font, load_gfx_fonts};
use poz2_vfs::Vfs;

use crate::m68_lane_c::{REQUIRED_UI_GLYPHS, font_covers};

/// The install's three UI faces as TrueType files in memory.
#[derive(Debug, Clone, Default)]
pub struct RetailFaces {
    /// PT Sans: the default UI font.
    pub body: Option<Vec<u8>>,
    /// PT Serif Bold: titles, button labels, counters and timers. Its digits share one
    /// width, so a ticking clock never shifts.
    pub title: Option<Vec<u8>>,
    /// Special Elite: text on paper.
    pub typewriter: Option<Vec<u8>>,
}

impl RetailFaces {
    pub fn from_vfs(vfs: &Vfs) -> Self {
        let fonts = load_gfx_fonts(vfs);
        // The movie's full-Unicode face lends arrows, stars and ticks to the Latin ones.
        let symbols = find_gfx_font(&fonts, "Arial Unicode MS", false, false);
        let serif = find_gfx_font(&fonts, "PT Serif", false, false);
        let build = |name: &str, bold: bool, family: &str| -> Option<Vec<u8>> {
            let mut face: GfxFont = find_gfx_font(&fonts, name, bold, false)?.clone();
            for other in [serif, symbols].into_iter().flatten() {
                face.borrow_missing(other);
            }
            let ttf = face.to_ttf(family);
            font_covers(&ttf, REQUIRED_UI_GLYPHS).then_some(ttf)
        };
        Self {
            body: build("PT Sans", false, "POZ2 Retail Body"),
            title: build("PT Serif", true, "POZ2 Retail Title"),
            typewriter: build("Special Elite", false, "POZ2 Retail Typewriter"),
        }
    }
}

/// Text set in the typewriter face.
#[derive(Component, Debug, Clone, Copy, Default)]
pub struct PaperText;

/// Text that keeps the body face even on a button or at heading size.
#[derive(Component, Debug, Clone, Copy, Default)]
pub struct BodyText;

#[derive(Resource)]
pub struct TypewriterFont(pub Handle<Font>);

/// At this size and up a line is a heading.
pub const HEADING_PX: f32 = 16.0;

/// How far up a label looks for the button it sits on.
const BUTTON_SEARCH_DEPTH: usize = 3;

/// Give new text its retail face: typewriter on [`PaperText`], the title face on headings
/// and on every button label. Text that already names a font keeps it.
#[allow(clippy::type_complexity)]
pub fn assign_retail_faces(
    title: Option<Res<crate::m70_hud::BoldUiFont>>,
    typewriter: Option<Res<TypewriterFont>>,
    mut texts: Query<(Entity, &mut TextFont, Has<PaperText>), (Added<TextFont>, Without<BodyText>)>,
    parents: Query<&Parent>,
    buttons: Query<(), With<Button>>,
) {
    for (entity, mut font, paper) in &mut texts {
        if font.font != Handle::default() {
            continue;
        }
        if paper {
            if let Some(face) = &typewriter {
                font.font = face.0.clone();
            }
            continue;
        }
        let Some(title) = &title else { continue };
        let on_button = || parents.iter_ancestors(entity).take(BUTTON_SEARCH_DEPTH).any(|e| buttons.contains(e));
        if font.font_size >= HEADING_PX || on_button() {
            font.font = title.handle();
        }
    }
}

/// Registers the typewriter face and the face assignment. The body face is installed by
/// `UiFontPlugin`, the title face by `HudStylePlugin`.
pub struct TypographyPlugin {
    pub typewriter: Option<Vec<u8>>,
}

impl Plugin for TypographyPlugin {
    fn build(&self, app: &mut App) {
        let font = self.typewriter.clone().and_then(|bytes| Font::try_from_bytes(bytes).ok());
        if let Some(font) = font
            && let Some(mut fonts) = app.world_mut().get_resource_mut::<Assets<Font>>()
        {
            let handle = fonts.add(font);
            app.insert_resource(TypewriterFont(handle));
        }
        app.add_systems(PostUpdate, assign_retail_faces.before(bevy::ui::UiSystem::Prepare))
            .add_plugins(TextShadowPlugin);
    }
}

// =======================================================================================
// Text shadow
// =======================================================================================

/// Shadow opacity under fully opaque text.
const SHADOW_ALPHA: f32 = 0.85;

/// Text darker than this (ink on paper) has no shadow.
const SHADOW_MIN_LUMINANCE: f32 = 0.10;

pub struct TextShadowPlugin;

impl Plugin for TextShadowPlugin {
    fn build(&self, app: &mut App) {
        if let Some(render_app) = app.get_sub_app_mut(RenderApp) {
            render_app.add_systems(ExtractSchedule, extract_text_shadows.after(RenderUiSystem::ExtractText));
        }
    }
}

/// The shadow colour for text of `color`, or `None` for dark ink and invisible text.
pub fn shadow_color(color: LinearRgba) -> Option<LinearRgba> {
    (color.alpha > 0.02 && color.luminance() >= SHADOW_MIN_LUMINANCE)
        .then(|| LinearRgba::new(0.0, 0.0, 0.0, color.alpha * SHADOW_ALPHA))
}

/// Draw every run of light glyphs a second time, dark and one logical pixel down-right.
///
/// Nodes of one entity share a stack index and are then ordered by render entity index, so
/// the shadows take the lowest indices of the entity's runs and the letters the highest.
pub fn extract_text_shadows(
    mut commands: Commands,
    mut extracted: ResMut<ExtractedUiNodes>,
    ui_scale: Extract<Option<Res<UiScale>>>,
) {
    let offset = ui_scale.as_ref().map_or(1.0, |s| s.0).round().max(1.0);
    let mut runs: Vec<(Entity, Entity)> = extracted
        .uinodes
        .iter()
        .filter(|(_, node)| matches!(node.item, ExtractedUiItem::Glyphs { .. }) && shadow_color(node.color).is_some())
        .map(|(id, node)| (node.main_entity.id(), *id))
        .collect();
    runs.sort_unstable();
    for group in runs.chunk_by(|a, b| a.0 == b.0) {
        let mut ids: Vec<Entity> = group.iter().map(|r| r.1).collect();
        ids.extend(group.iter().map(|_| commands.spawn(TemporaryRenderEntity).id()));
        ids.sort_unstable_by_key(|e| e.index());
        let (under, over) = ids.split_at(group.len());
        let nodes: Vec<ExtractedUiNode> =
            group.iter().filter_map(|(_, id)| extracted.uinodes.remove(id)).collect();
        for ((node, &shadow_id), &text_id) in nodes.into_iter().zip(under).zip(over) {
            if let (ExtractedUiItem::Glyphs { atlas_scaling, range }, Some(color)) = (&node.item, shadow_color(node.color)) {
                let start = extracted.glyphs.len();
                for i in range.clone() {
                    let glyph = &extracted.glyphs[i];
                    let (transform, rect) = (glyph.transform, glyph.rect);
                    extracted.glyphs.push(ExtractedGlyph {
                        transform: Mat4::from_translation(Vec3::new(offset, offset, 0.0)) * transform,
                        rect,
                    });
                }
                let item = ExtractedUiItem::Glyphs {
                    atlas_scaling: *atlas_scaling,
                    range: start..extracted.glyphs.len(),
                };
                extracted.uinodes.insert(
                    shadow_id,
                    ExtractedUiNode {
                        stack_index: node.stack_index,
                        color,
                        rect: node.rect,
                        image: node.image,
                        clip: node.clip,
                        camera_entity: node.camera_entity,
                        item,
                        main_entity: node.main_entity,
                    },
                );
            }
            extracted.uinodes.insert(text_id, node);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn m71_ink_casts_no_shadow_and_light_text_does() {
        assert!(shadow_color(Color::srgb(0.14, 0.0, 0.0).into()).is_none());
        assert!(shadow_color(Color::srgba(1.0, 1.0, 1.0, 0.0).into()).is_none());
        let shadow = shadow_color(Color::srgba(1.0, 0.95, 0.7, 0.5).into()).unwrap();
        assert!(shadow.luminance() < 0.01 && (shadow.alpha - 0.5 * SHADOW_ALPHA).abs() < 1e-5);
    }

    /// Every light run gets exactly one shadow that sorts under its own letters.
    #[test]
    fn m71_shadows_draw_under_their_text() {
        let mut main = World::new();
        main.insert_resource(UiScale(2.0));
        let label = main.spawn_empty().id();
        let mut world = World::new();
        world.insert_resource(bevy::render::MainWorld::default());
        let old: Vec<Entity> = (0..2).map(|_| world.spawn(TemporaryRenderEntity).id()).collect();
        let mut nodes = ExtractedUiNodes::default();
        for (i, id) in old.iter().enumerate() {
            nodes.glyphs.push(ExtractedGlyph { transform: Mat4::IDENTITY, rect: Rect::default() });
            nodes.uinodes.insert(
                *id,
                ExtractedUiNode {
                    stack_index: 7,
                    color: LinearRgba::WHITE,
                    rect: Rect::default(),
                    image: AssetId::default(),
                    clip: None,
                    camera_entity: Entity::PLACEHOLDER,
                    item: ExtractedUiItem::Glyphs { atlas_scaling: Vec2::ONE, range: i..i + 1 },
                    main_entity: label.into(),
                },
            );
        }
        world.insert_resource(nodes);
        // `Extract` reads the main world through this resource, as Bevy's own extraction does.
        std::mem::swap(&mut **world.resource_mut::<bevy::render::MainWorld>(), &mut main);
        let mut schedule = Schedule::default();
        schedule.add_systems(extract_text_shadows);
        schedule.run(&mut world);

        let nodes = world.resource::<ExtractedUiNodes>();
        assert_eq!((nodes.uinodes.len(), nodes.glyphs.len()), (4, 4));
        let split = |dark: bool| {
            nodes
                .uinodes
                .iter()
                .filter(move |(_, n)| (n.color.luminance() < 0.5) == dark)
                .map(|(id, _)| id.index())
                .collect::<Vec<u32>>()
        };
        let (shadows, letters) = (split(true), split(false));
        assert_eq!((shadows.len(), letters.len()), (2, 2));
        assert!(shadows.iter().max() < letters.iter().min(), "{shadows:?} under {letters:?}");
        let moved = nodes.glyphs[2].transform.w_axis.truncate();
        assert_eq!(moved, Vec3::new(2.0, 2.0, 0.0), "one logical pixel at UI scale 2");
    }

    /// The live movie supplies all three faces with every glyph the HUD needs, arrows and
    /// stars included, and the title digits share one advance.
    #[test]
    fn m71_live_retail_faces_cover_the_hud() {
        let Some(vfs) = crate::m66_model_tests::live_vfs() else { return };
        let faces = RetailFaces::from_vfs(&vfs);
        for (name, bytes) in [("body", &faces.body), ("title", &faces.title), ("typewriter", &faces.typewriter)] {
            let bytes = bytes.as_ref().unwrap_or_else(|| panic!("{name} face missing"));
            assert!(font_covers(bytes, REQUIRED_UI_GLYPHS), "{name}");
            assert!(font_covers(bytes, "\u{2192}\u{2605}\u{00D7}\u{2022}"), "{name} symbols");
            assert!(Font::try_from_bytes(bytes.clone()).is_ok(), "{name} parses");
        }
        let fonts = load_gfx_fonts(&vfs);
        let title = find_gfx_font(&fonts, "PT Serif", true, false).unwrap();
        let widths: Vec<f32> = ('0'..='9').map(|c| title.advance_em(c).unwrap()).collect();
        assert!(widths.iter().all(|w| *w == widths[0]), "{widths:?}");
    }
}
