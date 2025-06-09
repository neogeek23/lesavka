// client/src/input/mod.rs

pub mod inputs;      // the aggregator that scans /dev/input and spawns sub-aggregators
pub mod keyboard;    // existing keyboard aggregator logic (minus scanning)
pub mod mouse;       // a stub aggregator for mice
pub mod camera;      // stub for camera
pub mod microphone;  // stub for mic
pub mod keymap;      // keyboard keymap logic
