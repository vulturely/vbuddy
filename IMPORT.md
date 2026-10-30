# Import provenance

Device source imported without behavioral changes from `swavan/vulture` commit `0f7954ca6fbf133961eaaccaa1bd0c22614af99d` for swavan/vulture#132 and swavan/vbuddy#1. Original history remains available at https://github.com/swavan/vulture/tree/0f7954ca6fbf133961eaaccaa1bd0c22614af99d.

Moved: `crates/fambuddy`, device runtime/provisioning under `devices/fambuddy`, device architecture/security documentation, and the standalone simulator previously inside `crates/vulture-server`. Installed identity, protocol and data paths are preserved. Follow-up fixes add a root Cargo workspace and lockfile, move build outputs to the root `target/`, and replace the device host and quality tools with native Rust. Only dependency paths and the simulator's former server-library coupling changed.

Parent UI tests, native parent storage tests, the LAN app preview and cloud PostgreSQL tests remain in Vulture. The parent app, native credential vault and cloud implementation are not part of this repository.
