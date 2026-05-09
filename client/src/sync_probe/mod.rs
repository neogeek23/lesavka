//! End-to-end upstream A/V sync probe tooling.
//!
//! This module exists to answer one narrow operational question: when the
//! client captures audio and video at the same moment, do those streams arrive
//! on Tethys in sync? The probe emits deterministic marker pulses through the
//! normal Lesavka relay path so the downstream consumer can be measured
//! precisely instead of judged by eye.

pub mod analyze;
mod capture;
mod config;
mod runner;
mod schedule;
mod signature;
mod timeline;

pub use runner::run_sync_probe_from_args;
