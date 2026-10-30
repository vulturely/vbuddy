#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DevicePlatform {
    Android,
    Ios,
    Linux,
}

/// Report verified local capabilities, never infer them from the device name.
#[derive(Clone, Copy, Debug, Default)]
pub struct DeviceCapabilities {
    pub on_device_transcription: bool,
    pub enrolled_speaker_matching: bool,
    pub local_playback: bool,
    pub microphone_permission: bool,
}

impl DeviceCapabilities {
    pub(super) fn can_listen(self) -> bool {
        self.on_device_transcription
            && self.enrolled_speaker_matching
            && self.local_playback
            && self.microphone_permission
    }
}
