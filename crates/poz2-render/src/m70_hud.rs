//! Milestone 70 Lane B, BUG-297: the retail finish of the HUD's drawn panels.
//!
//! * [`HudPanel`]: a lit top and left edge and a shaded bottom and right edge inside the
//!   panel's border, so a flat plate reads as pressed steel like retail's framed sprites.
//! * [`HudTitle`]: panel titles in the install's bold title face: PT Serif Bold from the
//!   retail UI movie (M71), else the loose Trebuchet MS Bold.

use bevy::prelude::*;
use bevy::ui::FocusPolicy;
use poz2_vfs::Vfs;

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

/// A title drawn in the bold font when the install has it.
#[derive(Component)]
pub struct HudTitle;

/// The bold UI font. Missing without an install: titles then keep the regular one.
#[derive(Resource)]
pub struct BoldUiFont(Handle<Font>);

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
    pub fn with_faces(faces: &crate::m71_typography::RetailFaces, vfs: &Vfs) -> Self {
        match &faces.title {
            Some(title) => Self { bold: Some(title.clone()) },
            None => Self::from_vfs(vfs),
        }
    }

    /// The install's loose bold font, if it carries every glyph the HUD needs.
    pub fn from_vfs(vfs: &Vfs) -> Self {
        let covers = |b: &Vec<u8>| crate::m68_lane_c::font_covers(b, crate::m68_lane_c::REQUIRED_UI_GLYPHS);
        Self { bold: vfs.read(RETAIL_BOLD_FONT_VFS).ok().filter(covers) }
    }
}

impl Plugin for HudStylePlugin {
    fn build(&self, app: &mut App) {
        let font = self.bold.clone().and_then(|bytes| Font::try_from_bytes(bytes).ok());
        if let Some(font) = font
            && let Some(mut fonts) = app.world_mut().get_resource_mut::<Assets<Font>>()
        {
            let handle = fonts.add(font);
            app.insert_resource(BoldUiFont(handle));
        }
        app.add_systems(Update, (bevel_hud_panels, embolden_hud_titles));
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
/// The retail plates of `m71_ui_chrome` bring their own bevel, so chromed panels need none.
pub fn bevel_hud_panels(
    mut commands: Commands,
    chrome: Option<Res<crate::m71_ui_chrome::ChromeBank>>,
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
                    PickingBehavior::IGNORE,
                ));
            }
        });
    }
}

/// Switch new titles to the bold font.
pub fn embolden_hud_titles(bold: Option<Res<BoldUiFont>>, mut title_q: Query<&mut TextFont, Added<HudTitle>>) {
    let Some(bold) = bold else { return };
    for mut font in &mut title_q {
        font.font = bold.0.clone();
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
        let title = app.world_mut().spawn((Text::new("T"), HudTitle)).id();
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
        // No bold font: the title keeps the regular one and still draws.
        assert_eq!(app.world().get::<TextFont>(title).unwrap().font, Handle::default());
    }

    /// The live install ships the bold cut with every glyph the HUD uses.
    #[test]
    fn bug297_live_titles_use_trebuchet_bold() {
        let Some(vfs) = crate::m66_model_tests::live_vfs() else { return };
        let plugin = HudStylePlugin::from_vfs(&vfs);
        assert!(plugin.bold.is_some(), "{RETAIL_BOLD_FONT_VFS}");
        let mut app = app(plugin.bold);
        let title = app.world_mut().spawn((Text::new("T"), HudTitle)).id();
        app.update();
        let font = app.world().get::<TextFont>(title).unwrap().font.clone();
        assert_ne!(font, Handle::default());
        assert!(app.world().resource::<Assets<Font>>().get(&font).is_some());
    }
}
