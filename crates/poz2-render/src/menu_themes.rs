//! The main menu's wallpapers: seventeen paintings of the two fronts, inside the program.
//!
//! `assets/menu_themes/manifest.json` names them and says which front each shows. One is
//! drawn behind the main menu and, darker, behind every screen of the lobby. By default each
//! launch draws another one ([`AUTO`]); the arrows of the menu pin one by its slug
//! ([`GameOptions::menu_theme`]). Only the picture on screen is ever decoded and uploaded.

pub(crate) mod jpeg;

use std::sync::LazyLock;

use bevy::image::Image;
use bevy::prelude::*;
use bevy::asset::RenderAssetUsages;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
use serde::Deserialize;

use crate::lobby::{GameOptions, LobbyBackdrop, LobbyState};

/// The saved choice of a player who has pinned no wallpaper.
pub(crate) const AUTO: &str = "auto";

const MANIFEST: &str = include_str!("../assets/menu_themes/manifest.json");

macro_rules! art {
    ($slug:literal) => {
        ($slug, include_bytes!(concat!("../assets/menu_themes/", $slug, ".jpg")) as &[u8])
    };
}

/// The pictures, by slug.
const ART: [(&str, &[u8]); 17] = [
    art!("01_eastern_front_frozen_dawn"),
    art!("02_western_front_ardennes_dusk"),
    art!("03_western_front_normandy_mist"),
    art!("04_eastern_front_quiet_ruin_pz4"),
    art!("05_arnhem_the_bridge"),
    art!("06_across_the_rhine"),
    art!("07_stalingrad_the_watch"),
    art!("08_bastogne_foy_foxholes"),
    art!("09_hill_400_ridge"),
    art!("10_langreskaya_sunken_lane"),
    art!("11_moscow_outskirts_trenches"),
    art!("12_kholodnaya_ferma_steppe"),
    art!("13_seelow_heights_dusk"),
    art!("14_berlin_ruined_plaza"),
    art!("15_redball_express_convoy"),
    art!("16_port_of_hamburg_docks"),
    art!("17_crossing_in_the_woods"),
];

/// Which half of the war a wallpaper shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Front {
    East,
    West,
}

impl Front {
    pub fn label(self) -> &'static str {
        match self {
            Front::East => "EASTERN FRONT",
            Front::West => "WESTERN FRONT",
        }
    }
}

#[derive(Debug, Deserialize)]
pub(crate) struct Theme {
    pub slug: String,
    title: String,
    pub front: Front,
}

impl Theme {
    /// The place alone: the front is told beside it.
    pub fn name(&self) -> &str {
        match self.title.split_once(" \u{2014} ") {
            Some((front, place)) if front.to_uppercase() == self.front.label() => place,
            _ => &self.title,
        }
    }

    fn decode(&self) -> Option<Image> {
        let (_, bytes) = ART.iter().find(|(slug, _)| *slug == self.slug)?;
        let (width, height, rgba) = jpeg::decode(bytes)?;
        let mut picture = Image::new(
            Extent3d { width, height, depth_or_array_layers: 1 },
            TextureDimension::D2,
            rgba,
            TextureFormat::Rgba8UnormSrgb,
            RenderAssetUsages::RENDER_WORLD | RenderAssetUsages::MAIN_WORLD,
        );
        picture.texture_descriptor.label = Some("wallpaper");
        Some(picture)
    }
}

/// Every wallpaper, in the order the arrows go through them.
pub(crate) static THEMES: LazyLock<Vec<Theme>> =
    LazyLock::new(|| serde_json::from_str(MANIFEST).expect("the manifest is built into the program"));

fn index_of(slug: &str) -> Option<usize> {
    THEMES.iter().position(|theme| theme.slug == slug)
}

/// `choice` as it is saved: a slug there is, or [`AUTO`].
pub(crate) fn valid_choice(choice: &str) -> String {
    if index_of(choice).is_some() { choice.to_string() } else { AUTO.to_string() }
}

/// The wallpaper on screen.
#[derive(Resource)]
pub(crate) struct MenuThemes {
    /// What [`AUTO`] shows until the next launch.
    drawn: usize,
    uploaded: Option<usize>,
}

impl MenuThemes {
    /// `roll` is any number that is another one at each launch.
    pub fn new(roll: u64) -> Self {
        // Neighbouring rolls end far apart.
        let mixed = roll.wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 32;
        Self { drawn: (mixed % THEMES.len() as u64) as usize, uploaded: None }
    }

    fn index(&self, options: &GameOptions) -> usize {
        index_of(&options.menu_theme).unwrap_or(self.drawn)
    }

    pub fn shown(&self, options: &GameOptions) -> &'static Theme {
        &THEMES[self.index(options)]
    }

    /// Pin the wallpaper `by` places on.
    pub fn step(&self, options: &mut GameOptions, by: isize) {
        let next = (self.index(options) as isize + by).rem_euclid(THEMES.len() as isize);
        options.menu_theme = THEMES[next as usize].slug.clone();
    }

    /// Auto off pins what is on screen; on, it stays until the next launch draws.
    pub fn toggle_auto(&mut self, options: &mut GameOptions) {
        self.drawn = self.index(options);
        options.menu_theme = if is_auto(options) { THEMES[self.drawn].slug.clone() } else { AUTO.to_string() };
    }
}

pub(crate) fn is_auto(options: &GameOptions) -> bool {
    index_of(&options.menu_theme).is_none()
}

/// The part of a `picture` that covers a `screen` of another shape without being stretched:
/// all of its width or all of its height, from the middle.
pub(crate) fn cover(picture: Vec2, screen: Vec2) -> Rect {
    let scale = (screen / picture).max_element();
    Rect::from_center_size(picture / 2.0, screen / scale)
}

pub(crate) struct MenuThemesPlugin;

impl Plugin for MenuThemesPlugin {
    fn build(&self, app: &mut App) {
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
        app.insert_resource(MenuThemes::new(now.as_micros() as u64))
            .add_systems(Update, show_menu_theme.before(crate::lobby::handle_lobby_ui_and_network))
            .add_systems(Update, cover_the_screen.after(crate::lobby::handle_lobby_ui_and_network));
    }
}

/// Hand the lobby the wallpaper to draw, once, when it is another one. In a match nobody sees it,
/// so there it lies neither on the card nor in memory.
fn show_menu_theme(
    mut themes: ResMut<MenuThemes>,
    options: Res<GameOptions>,
    mut lobby: ResMut<LobbyState>,
    mut images: ResMut<Assets<Image>>,
    mut walls: Query<&mut ImageNode, With<LobbyBackdrop>>,
) {
    if !lobby.open && !lobby.loading_visible {
        if themes.uploaded.take().is_some() {
            lobby.backdrop_image = Handle::default();
            for mut wall in &mut walls {
                *wall = ImageNode { image_mode: wall.image_mode.clone(), ..default() };
            }
        }
        return;
    }
    let wanted = themes.index(&options);
    if themes.uploaded == Some(wanted) {
        return;
    }
    themes.uploaded = Some(wanted);
    if let Some(picture) = THEMES[wanted].decode() {
        lobby.backdrop_image = images.add(picture);
        lobby.backdrop_ready = true;
    }
}

fn cover_the_screen(images: Res<Assets<Image>>, mut walls: Query<(&mut ImageNode, &ComputedNode), With<LobbyBackdrop>>) {
    for (mut wall, node) in &mut walls {
        let Some(picture) = images.get(&wall.image).filter(|_| node.size().min_element() > 0.0) else { continue };
        let part = Some(cover(picture.size_f32(), node.size()));
        if wall.rect != part {
            wall.rect = part;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn menu_themes_all_decode_at_their_size() {
        assert_eq!((THEMES.len(), ART.len()), (17, 17));
        let listed: Vec<serde_json::Value> = serde_json::from_str(MANIFEST).unwrap();
        for ((theme, (slug, bytes)), entry) in THEMES.iter().zip(ART).zip(&listed) {
            assert_eq!(theme.slug, slug);
            assert_eq!(entry["bytes"], bytes.len(), "{slug}: the file the manifest is about");
            let picture = theme.decode().unwrap_or_else(|| panic!("{slug} does not decode"));
            assert_eq!((entry["width"].as_u64(), entry["height"].as_u64()), (Some(picture.width().into()), Some(picture.height().into())));
            // A picture and not noise or a flat field: neighbours are alike, far apart they are not.
            let luma: Vec<i32> = crate::engine_helpers::pixels(&picture).as_chunks::<4>().0.iter().map(|p| i32::from(p[1])).collect();
            let steps = luma.windows(2).map(|w| (w[0] - w[1]).abs()).sum::<i32>() / luma.len() as i32;
            let (dark, light) = (luma.iter().min().unwrap(), luma.iter().max().unwrap());
            assert!(steps < 16 && light - dark > 120, "{slug}: {steps} a pixel, {dark} to {light}");
            assert!(!theme.name().is_empty() && theme.name().len() <= 40, "{}", theme.name());
        }
        let east = THEMES.iter().filter(|t| t.front == Front::East).count();
        assert!(east > 0 && east < THEMES.len(), "both fronts");
    }

    #[test]
    fn menu_themes_cycle_pin_and_persist() {
        let mut themes = MenuThemes::new(7);
        let mut options = GameOptions::default();
        assert!(is_auto(&options), "every launch draws until one is pinned");
        let first = themes.shown(&options).slug.clone();
        let mut seen = std::collections::BTreeSet::new();
        for _ in 0..THEMES.len() {
            themes.step(&mut options, 1);
            assert!(!is_auto(&options));
            seen.insert(options.menu_theme.clone());
        }
        assert_eq!(seen.len(), THEMES.len(), "the arrow passes every one");
        assert_eq!(options.menu_theme, first, "and comes round");
        themes.step(&mut options, -1);

        let dir = std::env::temp_dir().join(format!("poz2-menu-theme-{}", std::process::id()));
        let path = dir.join("options.json");
        options.save_to(&path).unwrap();
        let back = GameOptions::load_from(&path);
        assert_eq!(back.menu_theme, options.menu_theme);
        assert_eq!(MenuThemes::new(99).shown(&back).slug, options.menu_theme, "whatever the next launch draws");

        themes.toggle_auto(&mut options);
        assert_eq!(options.menu_theme, AUTO);
        assert_eq!(themes.shown(&options).slug, back.menu_theme, "the picture does not jump");
        themes.toggle_auto(&mut options);
        assert_eq!(options.menu_theme, back.menu_theme);

        std::fs::write(&path, r#"{ "menu_theme": "gone" }"#).unwrap();
        assert_eq!(GameOptions::load_from(&path).menu_theme, AUTO);
        std::fs::write(&path, "{}").unwrap();
        assert_eq!(GameOptions::load_from(&path).menu_theme, AUTO, "a file from before the wallpapers");
        let _ = std::fs::remove_dir_all(&dir);

        let drawn: std::collections::BTreeSet<usize> = (0..200).map(|roll| MenuThemes::new(roll).drawn).collect();
        assert_eq!(drawn.len(), THEMES.len(), "any launch may draw any of them");
    }

    #[test]
    fn menu_themes_cover_every_screen_unstretched() {
        let picture = Vec2::new(1344.0, 768.0);
        for screen in [(1280.0, 720.0), (1920.0, 1200.0), (3440.0, 1440.0), (900.0, 1600.0)].map(Vec2::from) {
            let part = cover(picture, screen);
            assert!((part.width() / part.height() - screen.x / screen.y).abs() < 1e-3, "{screen}");
            assert!(part.min.min_element() > -0.01 && part.max.x < picture.x + 0.01 && part.max.y < picture.y + 0.01);
            assert!((part.width() - picture.x).abs() < 0.01 || (part.height() - picture.y).abs() < 0.01, "{screen}");
        }
    }

    /// The menu decodes the picture it shows and no other, and only when that changes.
    #[test]
    fn menu_themes_upload_one_picture_at_a_time() {
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, AssetPlugin::default()))
            .init_asset::<Image>()
            .insert_resource(MenuThemes::new(3))
            .insert_resource(GameOptions::default())
            .insert_resource(LobbyState::new(Vec::new(), "maps/test.sgb", true))
            .add_systems(Update, show_menu_theme);
        app.update();
        let first = app.world().resource::<LobbyState>().backdrop_image.clone();
        app.update();
        assert_eq!(app.world().resource::<LobbyState>().backdrop_image, first, "decoded once");
        assert_eq!(app.world().resource::<Assets<Image>>().len(), 1);
        app.world_mut().resource_scope(|world, themes: Mut<MenuThemes>| {
            themes.step(&mut world.resource_mut::<GameOptions>(), 1);
        });
        app.update();
        assert_ne!(app.world().resource::<LobbyState>().backdrop_image, first);
        drop(first);
        app.update();
        app.update();
        assert_eq!(app.world().resource::<Assets<Image>>().len(), 1, "the one before is let go");

        // The loading screen has it too; the match has not, and the menu has it again.
        let shown = app.world().resource::<LobbyState>().backdrop_image.clone();
        let wall = app.world_mut().spawn((LobbyBackdrop, ImageNode::new(shown))).id();
        let mut show = |open: bool, loading: bool| {
            let mut lobby = app.world_mut().resource_mut::<LobbyState>();
            (lobby.open, lobby.loading_visible) = (open, loading);
            for _ in 0..3 {
                app.update();
            }
            (app.world().resource::<Assets<Image>>().len(), app.world().get::<ImageNode>(wall).unwrap().image == ImageNode::default().image)
        };
        assert_eq!(show(false, true), (1, false));
        assert_eq!(show(false, false), (0, true));
        assert_eq!(show(true, false).0, 1);
    }
}
