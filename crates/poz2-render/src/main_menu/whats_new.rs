//! The panel in the middle of the main menu: what the latest release brought, and the links to
//! the community.
//!
//! **For a new release** change [`RELEASE`] and [`HIGHLIGHTS`] below; nothing else here depends
//! on them. Five short lines fit every window; the layout tests of the menu tell when a line
//! is too long.

use bevy::prelude::*;

use super::steel::{steel_button_in, steel_panel};
use super::{NAV_H, column};
use crate::lobby::widgets::{row, set_text, text};
use crate::lobby::{BRASS, GO_EDGE, MILITARY_BRASS, MUTED, PAPER, ROW_BG, STEEL_EDGE};

/// The release [`HIGHLIGHTS`] are about.
const RELEASE: &str = "v0.95.2";

/// What a player notices, the best first: a headline and one plain sentence.
const HIGHLIGHTS: [(&str, &str); 5] = [
    ("Flying tank shell ricochets", "Bounced AT and tank rounds deflect into the sky with glowing trails and spark fans."),
    ("Explosive armor penetrations", "Penetrating hits burst with fire, soot, sparks and a cooling glow on the hull mesh."),
    ("Muzzle blasts & glowing tracers", "50 mm+ cannons add twin brake jets, ground dust/snow rings and bright tapered tracers."),
    ("Target-positioned hit audio", "Distinct metallic ricochet whines and AP crunches now play right at the struck hull."),
    ("Compact HUD & Options (v0.95.1)", "Live CoH3 Compact HUD, Pathfinder beacon ghost, Music/Voice/SFX & picture sliders."),
];

/// One button of the link strip.
#[derive(Component, Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CommunityLink {
    Website,
    Ladder,
    Fluxer,
    Discord,
    ReleaseNotes,
}

impl CommunityLink {
    pub const ALL: [Self; 5] = [Self::Website, Self::Ladder, Self::Fluxer, Self::Discord, Self::ReleaseNotes];

    fn label(self) -> &'static str {
        match self {
            Self::Website => "WEBSITE",
            Self::Ladder => "LADDER",
            Self::Fluxer => "FLUXER",
            Self::Discord => "DISCORD",
            Self::ReleaseNotes => "RELEASE NOTES",
        }
    }

    pub fn url(self) -> String {
        let origin = poz2_version::baked_web_origin().unwrap_or(poz2_version::DEFAULT_WEB_ORIGIN).trim_end_matches('/');
        match self {
            Self::Website => origin.to_string(),
            Self::Ladder => format!("{origin}/ladder"),
            Self::Fluxer => "https://fluxer.gg/FIZtK81A".to_string(),
            Self::Discord => "https://discord.gg/UrXw6WAsKr".to_string(),
            Self::ReleaseNotes => "https://github.com/platoon-of-zeroes-2/poz2/releases/latest".to_string(),
        }
    }
}

/// How a link is opened; tests put something else than a browser here.
#[derive(Resource)]
pub(crate) struct LinkOpener(pub Box<dyn Fn(&str) -> std::io::Result<()> + Send + Sync>);

impl Default for LinkOpener {
    fn default() -> Self {
        Self(Box::new(crate::bug_report::open_in_browser))
    }
}

#[derive(Component)]
pub(crate) struct WhatsNewPanel;

/// What became of the last click on a link.
#[derive(Component)]
pub(crate) struct LinkNote;

pub(super) fn spawn_whats_new(body: &mut ChildBuilder<'_>) {
    let node = Node {
        flex_grow: 1.0,
        flex_basis: Val::Px(0.0),
        min_width: Val::Px(0.0),
        // As tall as the navigation beside it, with the links at the bottom.
        min_height: Val::Px(NAV_H),
        padding: UiRect::all(Val::Px(16.0)),
        overflow: Overflow::clip(),
        ..column(12.0)
    };
    steel_panel(body, node, STEEL_EDGE, WhatsNewPanel, |p| {
        p.spawn(Node { justify_content: JustifyContent::SpaceBetween, ..row(12.0) }).with_children(|head| {
            text(head, "WHAT'S NEW", 24.0, MILITARY_BRASS, None, ());
            text(head, RELEASE, 18.0, PAPER, None, ());
        });
        rule(p);
        for (title, line) in HIGHLIGHTS {
            p.spawn(Node { align_items: AlignItems::FlexStart, ..row(12.0) }).with_children(|item| {
                item.spawn((
                    Node {
                        width: Val::Px(8.0),
                        height: Val::Px(8.0),
                        margin: UiRect::top(Val::Px(7.0)),
                        flex_shrink: 0.0,
                        ..default()
                    },
                    BackgroundColor(MILITARY_BRASS),
                ));
                item.spawn(Node { flex_grow: 1.0, flex_basis: Val::Px(0.0), min_width: Val::Px(0.0), ..column(2.0) })
                    .with_children(|lines| {
                        text(lines, title, 17.0, PAPER, None, ());
                        text(lines, line, 13.0, MUTED, None, ());
                    });
            });
        }
        p.spawn(Node { flex_grow: 1.0, ..default() });
        rule(p);
        text(p, "COMMUNITY", 16.0, BRASS, None, ());
        p.spawn(row(5.0)).with_children(|strip| {
            for link in CommunityLink::ALL {
                // Each as wide as its caption asks for, and an even share of what is left.
                let node = Node { flex_grow: 1.0, min_width: Val::Px(0.0), ..default() };
                let edge = if link == CommunityLink::Website { GO_EDGE } else { BRASS };
                steel_button_in(strip, link, link.label(), node, 40.0, 12.0, ROW_BG, edge);
            }
        });
        text(p, "Links open in your web browser.", 12.0, MUTED, None, LinkNote);
    });
}

/// A brass hairline across the panel.
fn rule(parent: &mut ChildBuilder<'_>) {
    parent.spawn((
        Node { width: Val::Percent(100.0), height: Val::Px(2.0), flex_shrink: 0.0, ..default() },
        BackgroundColor(MILITARY_BRASS.with_alpha(0.45)),
    ));
}

pub(crate) fn handle_community_links(
    clicks: Query<(&CommunityLink, &Interaction), Changed<Interaction>>,
    opener: Res<LinkOpener>,
    mut status: Query<&mut Text, With<LinkNote>>,
) {
    for (link, _) in clicks.iter().filter(|(_, interaction)| **interaction == Interaction::Pressed) {
        let url = link.url();
        let line = match (opener.0)(&url) {
            Ok(()) => format!("Opened in your browser: {url}"),
            Err(err) => {
                crate::startup::log_line(&format!("Main menu link: could not start a browser ({err}); link: {url}"));
                format!("Could not open a browser. The address is {url}")
            }
        };
        for mut label in &mut status {
            set_text(&mut label, line.clone());
        }
    }
}

/// The strip answers the pointer like the rest of the menu.
#[allow(clippy::type_complexity)]
pub(crate) fn paint_community_links(
    mut links: Query<(&CommunityLink, &Interaction, &mut BackgroundColor, &mut BorderColor), Changed<Interaction>>,
) {
    for (link, interaction, mut bg, mut edge) in &mut links {
        let idle = if *link == CommunityLink::Website { GO_EDGE } else { BRASS };
        let (fill, border) = crate::lobby::button_hover_style(ROW_BG, idle, *interaction);
        bg.set_if_neq(BackgroundColor(fill));
        edge.set_if_neq(BorderColor(border));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_link_is_a_public_page() {
        let urls = CommunityLink::ALL.map(CommunityLink::url);
        for url in &urls {
            assert!(url.starts_with("http") && !url.contains([' ', '"', '&']) && !url.ends_with('/'), "{url}");
        }
        assert_eq!(urls[1], format!("{}/ladder", urls[0]));
        assert!(urls[4].ends_with("/releases/latest"));
    }

    #[test]
    fn the_highlights_are_short_enough_to_scan() {
        assert!(RELEASE.starts_with('v') && RELEASE.split('.').count() == 3);
        for (title, line) in HIGHLIGHTS {
            assert!((8..=32).contains(&title.len()), "{title}");
            assert!((20..=95).contains(&line.len()) && line.ends_with('.'), "{line}");
        }
    }
}
