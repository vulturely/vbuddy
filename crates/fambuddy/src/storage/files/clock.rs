//! Clock synchronization as systemd-timesyncd reports it on disk.
use crate::application::ports::clock::ClockSync;
use std::path::{Path, PathBuf};

/// systemd-timesyncd's runtime directory. It exists whenever timesyncd manages
/// this host's time, whether or not a server has answered yet.
const RUNTIME_DIRECTORY: &str = "/run/systemd/timesync";
/// Created inside that directory once timesyncd has corrected the clock.
/// `time-sync.target` is ordered on the same signal.
const MARKER: &str = "synchronized";

/// Reads timesyncd's marker to decide whether the clock has been corrected.
pub struct SystemdClockSync {
    directory: PathBuf,
}

impl Default for SystemdClockSync {
    fn default() -> Self {
        Self::new(Path::new(RUNTIME_DIRECTORY))
    }
}

impl SystemdClockSync {
    pub fn new(directory: &Path) -> Self {
        Self {
            directory: directory.to_path_buf(),
        }
    }
}

impl ClockSync for SystemdClockSync {
    fn synchronized(&self) -> bool {
        // No runtime directory means timesyncd does not manage this host: chrony,
        // ntpd, a container, or a platform without systemd. The clock may well be
        // correct and we cannot tell, so never block pairing on that.
        if !self.directory.is_dir() {
            return true;
        }
        // The directory exists, so timesyncd owns the clock here and the marker
        // is authoritative: absent means it has not corrected the clock yet.
        self.directory.join(MARKER).exists()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_absent_runtime_directory_cannot_judge_the_clock_and_allows_pairing() {
        let directory = tempfile::tempdir().unwrap();
        let missing = directory.path().join("absent");
        assert!(SystemdClockSync::new(&missing).synchronized());
    }

    #[test]
    fn timesyncd_without_its_marker_reports_an_uncorrected_clock() {
        let directory = tempfile::tempdir().unwrap();
        assert!(!SystemdClockSync::new(directory.path()).synchronized());
    }

    #[test]
    fn the_marker_reports_a_corrected_clock() {
        let directory = tempfile::tempdir().unwrap();
        std::fs::write(directory.path().join(MARKER), b"").unwrap();
        assert!(SystemdClockSync::new(directory.path()).synchronized());
    }

    #[test]
    fn a_file_where_the_runtime_directory_belongs_is_not_a_timesyncd_host() {
        let directory = tempfile::tempdir().unwrap();
        let file = directory.path().join("timesync");
        std::fs::write(&file, b"").unwrap();
        assert!(SystemdClockSync::new(&file).synchronized());
    }
}
