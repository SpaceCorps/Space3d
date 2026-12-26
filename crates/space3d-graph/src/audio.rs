//! `audio` feature: plays [`GraphSound`](crate::GraphSound) requests through `space3d_audio`.

use space3d_audio::{Audio, PlayParams, StaticSoundData};
use space3d_core::{EventReader, Events, SystemCtx};
use std::collections::BTreeMap;

/// Sounds `Play Sound` can play, by name (resource).
#[derive(Default)]
pub struct GraphSoundBank {
    /// Name → sound.
    pub sounds: BTreeMap<String, StaticSoundData>,
    reader: EventReader,
}

/// `Update`: play the sounds requested by scripts.
pub fn play_sounds(sys: &mut SystemCtx) {
    let Some(mut bank) = sys.resources.remove::<GraphSoundBank>() else {
        return;
    };
    let requests: Vec<crate::GraphSound> = match sys.resources.get::<Events<crate::GraphSound>>() {
        Some(ev) => bank.reader.read(ev).cloned().collect(),
        None => Vec::new(),
    };
    if let Some(audio) = sys.resources.get_mut::<Audio>() {
        for r in requests {
            match bank.sounds.get(&r.name) {
                Some(s) => {
                    audio.play(
                        s,
                        PlayParams {
                            volume: r.volume as f32,
                            ..PlayParams::sfx()
                        },
                    );
                }
                None => tracing::warn!(target: "space3d_graph", "Play Sound: no sound `{}`", r.name),
            }
        }
    }
    sys.resources.insert(bank);
}
