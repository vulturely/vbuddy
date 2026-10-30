//! Compile-time identity for the android native binding.
//! Audio and recognition capabilities must be supplied by the native host.
use super::{DevicePlatform, DeviceRuntime};
use uuid::Uuid;

pub const PLATFORM: DevicePlatform = DevicePlatform::Android;

pub fn runtime(device: Uuid) -> DeviceRuntime {
    DeviceRuntime::new(device)
}
