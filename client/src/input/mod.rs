// client/src/input/mod.rs

pub mod audio_codec;
pub mod camera; // stub for camera
pub mod inputs; // the aggregator that scans /dev/input and spawns sub-aggregators
pub mod keyboard; // existing keyboard aggregator logic (minus scanning)
pub mod keymap;
pub mod microphone; // stub for mic
pub mod mouse; // a stub aggregator for mice // keyboard keymap logic
