//! Device role shared by native phones and embedded/Linux adapters.
mod capabilities;
mod feedback;
mod recognition;
mod runtime;
pub use capabilities::{DeviceCapabilities, DevicePlatform};
pub use feedback::Feedback;
pub use recognition::recognize_vosk;
pub use runtime::{DeviceRuntime, LocalRecognition};

// Native bindings must live behind both an opt-in feature and their OS target.
// Enabling all features on a host never selects a different platform's adapter.
#[cfg(all(feature = "device-android", target_os = "android"))]
#[path = "platform/android.rs"]
pub mod platform;
#[cfg(all(feature = "device-ios", target_os = "ios"))]
#[path = "platform/ios.rs"]
pub mod platform;
#[cfg(all(feature = "device-linux", target_os = "linux"))]
#[path = "platform/linux.rs"]
pub mod platform;

#[cfg(test)]
mod tests;
