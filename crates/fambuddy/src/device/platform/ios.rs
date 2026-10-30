//! Compile-time identity for the ios native binding.
//! Audio and recognition capabilities must be supplied by the native host.
use super::{DevicePlatform, DeviceRuntime};
use uuid::Uuid;

pub const PLATFORM: DevicePlatform = DevicePlatform::Ios;

pub fn runtime(device: Uuid) -> DeviceRuntime {
    DeviceRuntime::new(device)
}
