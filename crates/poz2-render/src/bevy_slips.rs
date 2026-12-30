//! Slips in Bevy 0.20's own shaders, put right as they are loaded. A shader that no longer has
//! the slip, in a later Bevy, is left alone.

use bevy::prelude::*;
use bevy::shader::Source;

use crate::plain_ground::{LIGHTING, LIGHTING_OR_PLAIN};

/// What one shader says, and what it should say.
type Slips = &'static [(&'static str, &'static str)];

/// Ambient occlusion marks which parts of the half circle over a pixel are blocked, but has only
/// as many parts as samples (four), and the least touch of one blocks all of it, so open ground
/// goes blotchy from rounding in the depth. The method it follows has 32 parts, each blocked when
/// at least half of it is.
const OCCLUSION: Slips = &[
    ("u32(ceil((max_horizon - min_horizon) * samples_per_slice))", "u32(round((max_horizon - min_horizon) * samples_per_slice))"),
    ("n, samples_per_slice_side * 2.0, &bitmask)", "n, 32.0, &bitmask)"),
    ("(slice_count * 2.0 * samples_per_slice_side)", "(slice_count * 32.0)"),
];

/// A normal map of two channels has its third worked out from them. Between two steep texels, or
/// after packing into blocks, they may be a hair too long together, and the root of what is then
/// below nothing is no number: a black pixel. The same shader takes in the light of what is drawn
/// plainly (`plain_ground.rs`), which is no slip, and nothing without its shader def.
const NORMALS: Slips = &[
    ("Nt.z = sqrt(1.0 - Nt.x * Nt.x - Nt.y * Nt.y);", "Nt.z = sqrt(max(1.0 - Nt.x * Nt.x - Nt.y * Nt.y, 0.0));"),
    (LIGHTING, LIGHTING_OR_PLAIN),
];

/// The shader put right, or nothing when `text` is neither of them as they were in 0.20.
fn corrected(text: &str) -> Option<String> {
    let slips = [OCCLUSION, NORMALS].into_iter().find(|slips| slips.iter().all(|(slip, _)| text.contains(slip)))?;
    Some(slips.iter().fold(text.to_owned(), |t, (slip, right)| t.replace(slip, right)))
}

/// Corrects each shader, once, as soon as Bevy has read it.
pub(crate) fn correct_the_shaders(mut read: MessageReader<AssetEvent<Shader>>, shaders: Option<ResMut<Assets<Shader>>>) {
    let Some(mut shaders) = shaders else {
        return;
    };
    for event in read.read() {
        let AssetEvent::Added { id } = event else { continue };
        let text = match shaders.get(*id).map(|shader| &shader.source) {
            Some(Source::Wesl(text)) => corrected(text),
            _ => None,
        };
        if let Some(text) = text
            && let Some(mut shader) = shaders.get_mut(*id)
        {
            shader.source = Source::Wesl(text.into());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_pictures::Stage;

    /// Both slips are in the shaders this build ships, so both corrections are at work.
    #[test]
    fn both_shaders_are_put_right_as_they_load() {
        let Some(mut stage) = Stage::new(64, 64, |app| {
            app.add_systems(Update, correct_the_shaders);
        }) else {
            return;
        };
        stage.look(Transform::from_xyz(0.0, 2.0, 2.0).looking_at(Vec3::ZERO, Vec3::Y), 1.0, 1.0);
        stage.shoot();
        let shaders = stage.app.world().resource::<Assets<Shader>>();
        let having = |text: &str| {
            shaders.iter().filter(|(_, s)| matches!(&s.source, Source::Wesl(t) if t.contains(text))).count()
        };
        assert_eq!((having(NORMALS[0].0), having(NORMALS[0].1)), (0, 1));
        assert_eq!((having(OCCLUSION[0].0), having(OCCLUSION[0].1)), (0, 1));
    }
}
