//! The retail finish of the HUD's drawn panels (BUG-297).
//!
//! * [`HudPanel`]: a lit top and left edge and a shaded bottom and right edge inside the
//!   panel's border, so a flat plate reads as pressed steel like retail's framed sprites.
//! * [`HudTitle`]: panel titles and big figures, in the display face of [`crate::ui_theme`].
//! * [`BoldUiFont`]: the install's own title face, for a screen without that one.

use bevy::prelude::*;
use bevy::ui::FocusPolicy;
use poz2_vfs::Vfs;

use crate::ui_theme::Face;

/// The bold cut of the retail UI font (`Data.sga`).
pub(crate) const RETAIL_BOLD_FONT_VFS: &str = "data/font/trebucbd.ttf";

/// A drawn HUD panel that gets the steel bevel.
#[derive(Component)]
pub struct HudPanel;

/// One edge of a [`HudPanel`]'s bevel.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub enum BevelEdge {
    Top,
    Left,
    Bottom,
    Right,
}

/// A title, whatever its size.
#[derive(Component)]
#[require(Face = Face::Display)]
pub struct HudTitle;

/// The bold UI font. Missing without an install: titles then keep the regular one.
#[derive(Resource)]
pub struct BoldUiFont(pub(crate) Handle<Font>);

impl BoldUiFont {
    pub fn handle(&self) -> Handle<Font> {
        self.0.clone()
    }
}

pub struct HudStylePlugin {
    /// Bytes of the bold font.
    pub bold: Option<Vec<u8>>,
}

impl HudStylePlugin {
    /// The retail title face where the UI movie supplies it, else [`Self::from_vfs`].
    pub fn with_faces(faces: &crate::typography::RetailFaces, vfs: &Vfs) -> Self {
        match &faces.title {
            Some(title) => Self { bold: Some(title.clone()) },
            None => Self::from_vfs(vfs),
        }
    }

    /// The install's loose bold font, if it carries every glyph the HUD needs.
    pub fn from_vfs(vfs: &Vfs) -> Self {
        let covers = |b: &Vec<u8>| crate::ui_font::font_covers(b, crate::ui_font::REQUIRED_UI_GLYPHS);
        Self { bold: vfs.read(RETAIL_BOLD_FONT_VFS).ok().filter(covers) }
    }
}

impl Plugin for HudStylePlugin {
    fn build(&self, app: &mut App) {
        if let Some(bytes) = self.bold.clone()
            && let Some(mut fonts) = app.world_mut().get_resource_mut::<Assets<Font>>()
        {
            let handle = fonts.add(Font::from_bytes(bytes));
            app.insert_resource(BoldUiFont(handle));
        }
        app.add_systems(Update, bevel_hud_panels);
    }
}

fn bevel_node(edge: BevelEdge) -> Node {
    let line = Val::Px(1.0);
    let (zero, auto) = (Val::Px(0.0), Val::Auto);
    let (left, right, top, bottom, width, height) = match edge {
        BevelEdge::Top => (zero, zero, zero, auto, auto, line),
        BevelEdge::Bottom => (zero, zero, auto, zero, auto, Val::Px(2.0)),
        BevelEdge::Left => (zero, auto, zero, zero, line, auto),
        BevelEdge::Right => (auto, zero, zero, zero, line, auto),
    };
    Node { position_type: PositionType::Absolute, left, right, top, bottom, width, height, ..default() }
}

/// Light from the top left, the way retail's steel frames are painted.
fn bevel_color(edge: BevelEdge) -> Color {
    match edge {
        BevelEdge::Top => Color::srgba(0.86, 0.90, 0.95, 0.34),
        BevelEdge::Left => Color::srgba(0.86, 0.90, 0.95, 0.16),
        BevelEdge::Bottom | BevelEdge::Right => Color::srgba(0.0, 0.0, 0.0, 0.55),
    }
}

/// Give each new [`HudPanel`] its four bevel lines. They ignore the pointer and sit outside
/// the panel's own layout.
/// The retail plates of `ui_chrome` bring their own bevel, so chromed panels need none.
pub fn bevel_hud_panels(
    mut commands: Commands,
    chrome: Option<Res<crate::ui_chrome::ChromeBank>>,
    panel_q: Query<Entity, Added<HudPanel>>,
) {
    if chrome.is_some() {
        return;
    }
    for panel in &panel_q {
        commands.entity(panel).with_children(|p| {
            for edge in [BevelEdge::Top, BevelEdge::Left, BevelEdge::Bottom, BevelEdge::Right] {
                p.spawn((
                    edge,
                    bevel_node(edge),
                    BackgroundColor(bevel_color(edge)),
                    FocusPolicy::Pass,
                    Pickable::IGNORE,
                ));
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app(bold: Option<Vec<u8>>) -> App {
        let mut app = App::new();
        app.init_resource::<Assets<Font>>().add_plugins(HudStylePlugin { bold });
        app
    }

    /// Every panel gets one bevel, lit from the top left, that never moves its content or
    /// takes a click.
    #[test]
    fn bug297_panels_get_one_steel_bevel() {
        let mut app = app(None);
        let panel = app.world_mut().spawn((Node::default(), HudPanel)).id();
        for _ in 0..3 {
            app.update();
        }
        let kids = app.world().get::<Children>(panel).expect("bevel").to_vec();
        assert_eq!(kids.len(), 4, "once, not every frame");
        for kid in kids {
            let world = app.world();
            assert_eq!(world.get::<Node>(kid).unwrap().position_type, PositionType::Absolute);
            assert_eq!(world.get::<FocusPolicy>(kid), Some(&FocusPolicy::Pass));
            let edge = *world.get::<BevelEdge>(kid).unwrap();
            let lit = world.get::<BackgroundColor>(kid).unwrap().0.luminance() > 0.5;
            assert_eq!(lit, matches!(edge, BevelEdge::Top | BevelEdge::Left), "{edge:?}");
        }
    }

    /// A title is set in the condensed display face, under every theme and at any size.
    #[test]
    fn a_title_wears_the_display_face_at_any_size() {
        let mut app = app(None);
        app.add_plugins(crate::ui_theme::UiFacesPlugin);
        let font = TextFont { font_size: bevy::text::FontSize::Px(12.0), ..default() };
        let title = app.world_mut().spawn((Text::new("T"), HudTitle, font)).id();
        app.update();
        let display = app.world().resource::<crate::ui_theme::UiFonts>().display.clone();
        assert_eq!(app.world().get::<TextFont>(title).unwrap().font, FontSource::from(display));
    }

    /// The live install ships the bold cut with every glyph the HUD uses.
    #[test]
    fn bug297_the_live_install_has_a_bold_cut() {
        let Some(vfs) = crate::british_model_tests::live_vfs() else { return };
        assert!(HudStylePlugin::from_vfs(&vfs).bold.is_some(), "{RETAIL_BOLD_FONT_VFS}");
    }
}
