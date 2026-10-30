//! Speaker volume. The speaker amplifier has no mixer control, so the agent scales
//! every sound it plays (answers, cues, live talk) by this process-wide level.
use crate::{application::ports::display::VolumeControl, domain::volume::FULL};
use std::sync::atomic::{AtomicU8, Ordering};

static LEVEL: AtomicU8 = AtomicU8::new(FULL);

/// The level playback scales by, 0 to 100.
pub fn level() -> u8 {
    LEVEL.load(Ordering::Relaxed)
}

pub struct SoftwareVolume;

impl VolumeControl for SoftwareVolume {
    fn get(&self) -> crate::Result<u8> {
        Ok(level())
    }
    fn set(&self, level: u8) -> crate::Result<()> {
        if level > FULL {
            return Err("Volume must be 0 to 100".into());
        }
        LEVEL.store(level, Ordering::Relaxed);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::{level, SoftwareVolume};
    use crate::application::ports::display::VolumeControl;

    #[test]
    fn keeps_one_level_for_all_playback() {
        let volume = SoftwareVolume;
        assert!(volume.set(101).is_err());
        volume.set(100).unwrap();
        assert_eq!(volume.get().unwrap(), 100);
        assert_eq!(level(), 100);
    }
}
