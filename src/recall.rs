// Lo último que sonó: se enseña al abrir, hasta que Soloist tenga algo real.

use crate::ui::Track;

#[derive(Default)]
pub struct Recall {
    track: Option<Track>,
    stale: bool,
}

impl Recall {
    pub fn track(&self) -> Option<&Track> {
        self.track.as_ref()
    }

    /// Soloist ya tiene algo: desde ahora manda él.
    pub fn real(&mut self) {
        (self.track, self.stale) = (None, true);
    }

    pub fn arrive(&mut self, found: Option<Track>) {
        if !self.stale {
            self.track = found;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_real_thing_wins_in_either_order() {
        let song = Track {
            uri: "spotify:track:a".into(),
            title: "a".into(),
            artist: "b".into(),
            album: "c".into(),
            cover_url: None,
            thumb_url: None,
            duration_ms: 1,
        };
        let mut before = Recall::default();
        before.real();
        before.arrive(Some(song.clone()));
        assert!(before.track().is_none());

        let mut after = Recall::default();
        after.arrive(Some(song));
        assert!(after.track().is_some());
        after.real();
        assert!(after.track().is_none());
    }
}
