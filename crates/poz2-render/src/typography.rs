//! Retail type.
//!
//! Company of Heroes 2 sets its UI in three families embedded in `coh2ui.gfx`: PT Serif Bold
//! for titles, buttons and counters, PT Sans for running text, and Special Elite (a worn
//! typewriter) on paper. [`RetailFaces`] converts them from the player's own install at run
//! time (`poz2_art::gfx_font`); without one the HUD keeps its system font everywhere.
//!
//! Retail also bakes a soft drop shadow into its type. Bevy's own `TextShadow` has one
//! colour for a whole text, and no text here says whether it wants one; [`TextShadowPlugin`]
//! takes it from the colour of each letter while the glyphs are extracted for rendering: no
//! component to remember, no layout cost.

use bevy::prelude::*;
use bevy::math::Affine2;
use bevy::render::{Extract, ExtractSchedule, RenderApp};
use bevy::text::{FontSize, FontSource};
use bevy::ui_render::{ExtractedGlyph, ExtractedUiItem, ExtractedUiNode, ExtractedUiNodes, RenderUiSystems};
use poz2_art::{GfxFont, find_gfx_font, load_gfx_fonts};
use poz2_vfs::Vfs;

use crate::ui_button::Button;
use crate::ui_font::{REQUIRED_UI_GLYPHS, font_covers};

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
/// and on every button label. Text that already names a font keeps it, and so does text a theme
/// has dressed: its running text stays the body face on a row that is pressed whole.
#[allow(clippy::type_complexity)]
pub fn assign_retail_faces(
    title: Option<Res<crate::hud_panels::BoldUiFont>>,
    typewriter: Option<Res<TypewriterFont>>,
    mut texts: Query<(Entity, &mut TextFont, Has<PaperText>), (Added<TextFont>, Without<BodyText>, Without<crate::ui_theme::Worn>)>,
    parents: Query<&ChildOf>,
    buttons: Query<(), With<Button>>,
) {
    for (entity, mut font, paper) in &mut texts {
        if font.font != FontSource::default() {
            continue;
        }
        if paper {
            if let Some(face) = &typewriter {
                font.font = face.0.clone().into();
            }
            continue;
        }
        let Some(title) = &title else { continue };
        let on_button = || parents.iter_ancestors(entity).take(BUTTON_SEARCH_DEPTH).any(|e| buttons.contains(e));
        if matches!(font.font_size, FontSize::Px(px) if px >= HEADING_PX) || on_button() {
            font.font = title.handle().into();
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
        let font = self.typewriter.clone().map(Font::from_bytes);
        if let Some(font) = font
            && let Some(mut fonts) = app.world_mut().get_resource_mut::<Assets<Font>>()
        {
            let handle = fonts.add(font);
            app.insert_resource(TypewriterFont(handle));
        }
        app.add_systems(PostUpdate, assign_retail_faces.before(bevy::ui::UiSystems::Prepare))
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
            render_app.add_systems(ExtractSchedule, extract_text_shadows.after(RenderUiSystems::ExtractText));
        }
    }
}

/// The shadow colour for text of `color`, or `None` for dark ink and invisible text.
pub fn shadow_color(color: LinearRgba) -> Option<LinearRgba> {
    (color.alpha > 0.02 && color.luminance() >= SHADOW_MIN_LUMINANCE)
        .then(|| LinearRgba::new(0.0, 0.0, 0.0, color.alpha * SHADOW_ALPHA))
}

/// How far under its letters a shadow is drawn: over the picture behind them
/// (`stack_z_offsets::MATERIAL`), under every letter of the same text.
const SHADOW_UNDER: f32 = 0.004;

/// Draw every run of light glyphs a second time, dark and one logical pixel down-right.
///
/// Bevy keeps what it extracted until the text changes, and then drops all of it, shadows
/// included: only the texts of this frame's changes are looked at.
pub fn extract_text_shadows(
    mut commands: Commands,
    mut extracted: ResMut<ExtractedUiNodes>,
    ui_scale: Extract<Option<Res<UiScale>>>,
) {
    let offset = ui_scale.as_ref().map_or(1.0, |s| s.0).round().max(1.0);
    let ExtractedUiNodes { uinodes, changed } = &mut *extracted;
    for text in changed.iter() {
        let Some((_, nodes)) = uinodes.get_mut(text) else { continue };
        let shadows: Vec<ExtractedUiNode> = nodes.values().filter_map(|node| shadow_of(node, offset)).collect();
        for shadow in shadows {
            nodes.insert(commands.spawn_empty().id(), shadow);
        }
    }
}

/// The shadow of a run of glyphs, or `None` when no letter of it casts one.
fn shadow_of(node: &ExtractedUiNode, offset: f32) -> Option<ExtractedUiNode> {
    let ExtractedUiItem::Glyphs { glyphs } = &node.item else { return None };
    let dark: Vec<ExtractedGlyph> = glyphs
        .iter()
        .filter_map(|glyph| {
            shadow_color(glyph.color).map(|color| ExtractedGlyph {
                color,
                translation: glyph.translation,
                rect: glyph.rect,
            })
        })
        .collect();
    (!dark.is_empty()).then(|| ExtractedUiNode {
        z_order: node.z_order - SHADOW_UNDER,
        image: node.image,
        clip: node.clip.clone(),
        item: ExtractedUiItem::Glyphs { glyphs: dark },
        transform: Affine2::from_translation(Vec2::splat(offset)) * node.transform,
    })
}

#[cfg(test)]
mod tests {
    use bevy::ui_render::stack_z_offsets;

    use super::*;

    #[test]
    fn m71_ink_casts_no_shadow_and_light_text_does() {
        assert!(shadow_color(Color::srgb(0.14, 0.0, 0.0).into()).is_none());
        assert!(shadow_color(Color::srgba(1.0, 1.0, 1.0, 0.0).into()).is_none());
        let shadow = shadow_color(Color::srgba(1.0, 0.95, 0.7, 0.5).into()).unwrap();
        assert!(shadow.luminance() < 0.01 && (shadow.alpha - 0.5 * SHADOW_ALPHA).abs() < 1e-5);
    }

    /// Every light run gets exactly one shadow that sorts under its own letters, dark ink in
    /// the same text gets none, and a text that did not change is not shadowed a second time.
    #[test]
    fn m71_shadows_draw_under_their_text() {
        let mut main = World::new();
        main.insert_resource(UiScale(2.0));
        let [label, still] = [main.spawn_empty().id(), main.spawn_empty().id()];
        let mut world = World::new();
        world.insert_resource(bevy::render::MainWorld::default());
        let run = |colors: &[LinearRgba]| ExtractedUiNode {
            z_order: 7.0 + stack_z_offsets::TEXT,
            image: AssetId::default(),
            clip: None,
            item: ExtractedUiItem::Glyphs {
                glyphs: colors
                    .iter()
                    .map(|&color| ExtractedGlyph { color, translation: Vec2::ZERO, rect: Rect::default() })
                    .collect(),
            },
            transform: Affine2::IDENTITY,
        };
        let mut nodes = ExtractedUiNodes::default();
        for text in [label, still] {
            let of_text = &mut nodes.uinodes.entry(text.into()).or_insert_with(|| (Entity::PLACEHOLDER, default())).1;
            of_text.insert(world.spawn_empty().id(), run(&[LinearRgba::WHITE]));
            of_text.insert(world.spawn_empty().id(), run(&[LinearRgba::BLACK, LinearRgba::WHITE]));
            of_text.insert(world.spawn_empty().id(), run(&[LinearRgba::BLACK]));
        }
        nodes.changed.insert(label.into());
        world.insert_resource(nodes);
        // `Extract` reads the main world through this resource, as Bevy's own extraction does.
        std::mem::swap(&mut **world.resource_mut::<bevy::render::MainWorld>(), &mut main);
        let mut schedule = Schedule::default();
        schedule.add_systems(extract_text_shadows);
        schedule.run(&mut world);

        let nodes = world.resource::<ExtractedUiNodes>();
        let of = |text: Entity| nodes.uinodes[&bevy::render::sync_world::MainEntity::from(text)].1.values().collect::<Vec<_>>();
        assert_eq!((of(label).len(), of(still).len()), (5, 3));
        let glyphs = |node: &ExtractedUiNode| match &node.item {
            ExtractedUiItem::Glyphs { glyphs } => glyphs.iter().map(|g| g.color).collect::<Vec<_>>(),
            ExtractedUiItem::Node { .. } => panic!("only text here"),
        };
        let (letters, shadows) = (&of(label)[..3], &of(label)[3..]);
        for shadow in shadows {
            assert!(letters.iter().all(|l| shadow.z_order < l.z_order), "under every letter");
            assert!(shadow.z_order > 7.0 + stack_z_offsets::MATERIAL, "over the box behind them");
            assert_eq!(glyphs(shadow), [shadow_color(LinearRgba::WHITE).unwrap()], "one dark letter for the light one");
            assert_eq!(shadow.transform.translation, Vec2::splat(2.0), "one logical pixel at UI scale 2");
        }
    }

    /// The live movie supplies all three faces with every glyph the HUD needs, arrows and
    /// stars included, and the title digits share one advance.
    #[test]
    fn m71_live_retail_faces_cover_the_hud() {
        let Some(vfs) = crate::british_model_tests::live_vfs() else { return };
        let faces = RetailFaces::from_vfs(&vfs);
        for (name, bytes) in [("body", &faces.body), ("title", &faces.title), ("typewriter", &faces.typewriter)] {
            let bytes = bytes.as_ref().unwrap_or_else(|| panic!("{name} face missing"));
            assert!(font_covers(bytes, REQUIRED_UI_GLYPHS), "{name}");
            assert!(font_covers(bytes, "\u{2192}\u{2605}\u{00D7}\u{2022}"), "{name} symbols");
            assert!(font_covers(bytes, "Aa"), "{name} parses");
        }
        let fonts = load_gfx_fonts(&vfs);
        let title = find_gfx_font(&fonts, "PT Serif", true, false).unwrap();
        let widths: Vec<f32> = ('0'..='9').map(|c| title.advance_em(c).unwrap()).collect();
        assert!(widths.iter().all(|w| *w == widths[0]), "{widths:?}");
    }
}
