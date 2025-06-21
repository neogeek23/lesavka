// server/src/usb_reset.rs
//! Helpers to (re‑)power GC311 if udev reports a disconnect.

use std::process::Command;
use tracing::{info, warn};

/// Try to cycle power on the USB port where the GC311 was.
/// Works only when the Pi is behind a hub that supports per‑port power control.
/// Uses `uhubctl`, which must be `apt install uhubctl`.
pub fn cycle_port(busnum: &str, devnum: &str) {
    warn!("GC311 disappeared ({}:{}), cycling port power", busnum, devnum);
    // example: uhubctl -l 1-1 -p 2 -a cycle
    // mapping port# requires lsusb -t; we fall back to a generic bus reset
    let _ = Command::new("sh")
        .arg("-c")
        .arg(format!("echo 0 | sudo tee /sys/bus/usb/devices/{busnum}-{devnum}/authorized; \
                      sleep 1; \
                      echo 1 | sudo tee /sys/bus/usb/devices/{busnum}-{devnum}/authorized"))
        .status();
    info!("port cycle issued");
}
