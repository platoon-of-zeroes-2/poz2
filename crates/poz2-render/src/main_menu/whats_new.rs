//! The card *What's New* opens on the main menu: what the latest release brought, and the links to
//! the community.
//!
//! **For a new release** change [`RELEASE`] and [`HIGHLIGHTS`] below; nothing else here depends
//! on them. Five short lines fit every window; the layout tests of the menu tell when a line
//! is too long.

use bevy::prelude::*;

use super::flat::{ACCENT, FAINT, IVORY, Look, TEXT, flat_button, hairline};
use crate::ui_button::Interaction;
use crate::lobby::widgets::{row, set_text, text};

/// The release [`HIGHLIGHTS`] are about.
const RELEASE: &str = "v0.99.4";

/// What a player notices, the best first: a headline and one plain sentence.
const HIGHLIGHTS: [(&str, &str); 5] = [
    ("Play on Multiple Computers", "Link Steam on a second PC to add it to your account, with the same #XXXX tag & Elo."),
    ("One-Time Device Pairing Codes", "No Steam? An encrypted code moves your account, loadouts & vetoes to another PC."),
    ("Manage & Revoke Devices", "See your linked PCs in Options > Profile and remove a lost one on poz2.org/link."),
    ("Shared Friends, DMs & Queues", "Linked PCs share friends, DMs & presence; a new search replaces the older one."),
    ("Seamless Upgrade & Backup", "Your account carries over as it is, and pairing by code backs up the PC's old key."),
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
            Self::ReleaseNotes => "https://github.com/platoon-of-zeroes/poz2/releases/latest".to_string(),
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

/// What became of the last click on a link.
#[derive(Component)]
pub(crate) struct LinkNote;

pub(super) fn spawn_whats_new(p: &mut ChildSpawnerCommands<'_>) {
    p.spawn(Node { justify_content: JustifyContent::SpaceBetween, ..row(12.0) }).with_children(|head| {
        text(head, "WHAT'S NEW", 20.0, IVORY, None, ());
        text(head, RELEASE, 14.0, FAINT, None, ());
    });
    hairline(p);
    for (title, line) in HIGHLIGHTS {
        p.spawn(super::column(2.0)).with_children(|item| {
            text(item, title, 15.0, ACCENT, None, ());
            text(item, line, 13.0, TEXT, None, ());
        });
    }
    hairline(p);
    p.spawn(row(6.0)).with_children(|strip| {
        for link in CommunityLink::ALL {
            flat_button(strip, link, link.label(), Look::Chip, Val::Percent(18.8), 34.0, 11.0, ());
        }
    });
    text(p, "Links open in your web browser.", 12.0, FAINT, None, LinkNote);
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
