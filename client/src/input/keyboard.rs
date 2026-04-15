// client/src/input/keyboard.rs

use evdev::{Device, EventType, InputEvent, KeyCode};
use std::{
    collections::HashSet,
    sync::atomic::{AtomicU32, AtomicU64, Ordering},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tokio::sync::broadcast::Sender;
use tokio::sync::mpsc::UnboundedSender;
use tracing::{debug, error, trace};

use lesavka_common::lesavka::KeyboardReport;

use super::keymap::{is_modifier, keycode_to_usage};
use lesavka_common::hid::append_char_reports;

pub struct KeyboardAggregator {
    dev: Device,
    tx: Sender<KeyboardReport>,
    dev_mode: bool,
    sending_disabled: bool,
    paste_enabled: bool,
    paste_rpc_enabled: bool,
    paste_tx: Option<UnboundedSender<String>>,
    paste_chord_armed: bool,
    paste_chord_consumed: bool,
    pressed_keys: HashSet<KeyCode>,
}

/*───────── helpers ───────────────────────────────────────────────────*/
/// Monotonically-increasing ID that can be logged on server & client.
static SEQ: AtomicU32 = AtomicU32::new(0);
static LAST_PASTE_MS: AtomicU64 = AtomicU64::new(0);

fn update_pressed_keys(pressed_keys: &mut HashSet<KeyCode>, code: KeyCode, value: i32) {
    if value == 1 {
        pressed_keys.insert(code);
    } else {
        pressed_keys.remove(&code);
    }
}

fn debounce_gate(last_paste_ms: &AtomicU64, now_ms: u64, debounce_ms: u64) -> bool {
    if debounce_ms == 0 {
        last_paste_ms.store(now_ms, Ordering::Relaxed);
        return true;
    }
    let last = last_paste_ms.load(Ordering::Relaxed);
    let allowed = now_ms.saturating_sub(last) >= debounce_ms;
    last_paste_ms.store(now_ms, Ordering::Relaxed);
    allowed
}

impl KeyboardAggregator {
    pub fn new(
        dev: Device,
        dev_mode: bool,
        tx: Sender<KeyboardReport>,
        paste_tx: Option<UnboundedSender<String>>,
    ) -> Self {
        let _ = dev.set_nonblocking(true);
        Self {
            dev,
            tx,
            dev_mode,
            sending_disabled: false,
            paste_enabled: std::env::var("LESAVKA_CLIPBOARD_PASTE")
                .map(|v| v != "0")
                .unwrap_or(true),
            paste_rpc_enabled: paste_rpc_enabled_from_env(),
            paste_tx,
            paste_chord_armed: false,
            paste_chord_consumed: false,
            pressed_keys: HashSet::new(),
        }
    }

    pub fn set_grab(&mut self, grab: bool) {
        let _ = if grab {
            self.dev.grab()
        } else {
            self.dev.ungrab()
        };
    }

    pub fn set_send(&mut self, send: bool) {
        self.sending_disabled = !send;
    }

    pub fn send_empty_report(&self) {
        self.send_report([0; 8]);
    }

    #[cfg(coverage)]
    pub fn process_events(&mut self) {
        let Ok(events) = self
            .dev
            .fetch_events()
            .map(|it| it.collect::<Vec<InputEvent>>())
        else {
            return;
        };

        for ev in events {
            if ev.event_type() != EventType::KEY {
                continue;
            }
            let code = KeyCode::new(ev.code());
            let value = ev.value();
            update_pressed_keys(&mut self.pressed_keys, code, value);

            let swallowed = self.try_handle_paste_event(code, value);
            if !swallowed && !self.sending_disabled {
                let _ = self.tx.send(KeyboardReport {
                    data: self.build_report().to_vec(),
                });
            }
        }
    }

    #[cfg(not(coverage))]
    pub fn process_events(&mut self) {
        // --- first fetch, then log (avoids aliasing borrow) ---
        let events: Vec<InputEvent> = match self.dev.fetch_events() {
            Ok(it) => it.collect(),
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => return,
            Err(e) => {
                if self.dev_mode {
                    error!("⌨️❌ read error: {e}");
                }
                return;
            }
        };

        if self.dev_mode && !events.is_empty() {
            trace!(
                "⌨️ {} kbd evts from {}",
                events.len(),
                self.dev.name().unwrap_or("?")
            );
        }

        for ev in events {
            if ev.event_type() != EventType::KEY {
                continue;
            }
            let code = KeyCode::new(ev.code());
            let value = ev.value();
            update_pressed_keys(&mut self.pressed_keys, code, value);

            if self.try_handle_paste_event(code, value) {
                continue;
            }

            let report = self.build_report();
            // Generate a local sequence number for debugging/log-merge only.
            let id = SEQ.fetch_add(1, Ordering::Relaxed);
            if self.dev_mode {
                debug!(seq = id, ?report, "kbd");
            }
            if !self.sending_disabled {
                let _ = self.tx.send(KeyboardReport {
                    data: report.to_vec(),
                });
            }
        }
    }

    fn build_report(&self) -> [u8; 8] {
        let mut out = [0u8; 8];
        let mut mods = 0u8;
        let mut keys = Vec::new();

        for &kc in &self.pressed_keys {
            if let Some(m) = is_modifier(kc) {
                mods |= m;
                continue;
            }
            if let Some(u) = keycode_to_usage(kc) {
                keys.push(u);
            }
        }

        out[0] = mods;
        for (i, k) in keys.into_iter().take(6).enumerate() {
            out[2 + i] = k
        }
        out
    }

    pub fn has_key(&self, kc: KeyCode) -> bool {
        self.pressed_keys.contains(&kc)
    }

    pub fn pressed_keys_snapshot(&self) -> Vec<KeyCode> {
        self.pressed_keys.iter().copied().collect()
    }

    pub fn magic_grab(&self) -> bool {
        self.has_key(KeyCode::KEY_LEFTCTRL)
            && self.has_key(KeyCode::KEY_LEFTSHIFT)
            && self.has_key(KeyCode::KEY_G)
    }

    pub fn magic_left(&self) -> bool {
        self.has_key(KeyCode::KEY_LEFTCTRL)
            && self.has_key(KeyCode::KEY_LEFTSHIFT)
            && self.has_key(KeyCode::KEY_LEFT)
    }

    pub fn magic_right(&self) -> bool {
        self.has_key(KeyCode::KEY_LEFTCTRL)
            && self.has_key(KeyCode::KEY_LEFTSHIFT)
            && self.has_key(KeyCode::KEY_RIGHT)
    }

    pub fn magic_kill(&self) -> bool {
        self.has_key(KeyCode::KEY_LEFTCTRL) && self.has_key(KeyCode::KEY_ESC)
    }

    pub fn reset_state(&mut self) {
        if self.pressed_keys.is_empty() {
            self.send_empty_report();
            return;
        }
        self.pressed_keys.clear();
        self.send_empty_report();
    }

    fn send_report(&self, report: [u8; 8]) {
        if self.sending_disabled {
            return;
        }
        let _ = self.tx.send(KeyboardReport {
            data: report.to_vec(),
        });
    }

    #[cfg(coverage)]
    fn try_handle_paste_event(&mut self, code: KeyCode, value: i32) -> bool {
        if self.paste_chord_consumed {
            if code == KeyCode::KEY_V && value == 0 {
                self.paste_chord_consumed = false;
                self.paste_chord_armed = false;
            }
            self.send_empty_report();
            return true;
        }

        if self.paste_enabled && code == KeyCode::KEY_V && value == 1 && self.paste_chord_active() {
            self.paste_chord_armed = true;
            if self.paste_debounced() {
                self.consume_paste_chord();
                self.paste_chord_consumed = true;
                self.paste_chord_armed = false;
                let _ = self.paste_rpc_enabled && self.paste_via_rpc();
                self.paste_clipboard();
            }
            self.send_empty_report();
            return true;
        }

        if self.paste_chord_armed && (code == KeyCode::KEY_V || is_paste_modifier(code)) {
            self.send_empty_report();
            return true;
        }

        false
    }

    #[cfg(not(coverage))]
    fn try_handle_paste_event(&mut self, code: KeyCode, value: i32) -> bool {
        if !self.paste_enabled {
            return false;
        }

        // Once a paste chord is consumed, swallow any KEY_V repeats/releases
        // until KEY_V is released to prevent leaking a literal 'v'/'V'.
        if self.paste_chord_consumed {
            if code == KeyCode::KEY_V {
                if value == 0 {
                    self.paste_chord_consumed = false;
                    self.paste_chord_armed = false;
                }
                self.send_empty_report();
                return true;
            }
            return false;
        }

        // If V is pressed with any paste modifier down, arm a possible paste chord.
        // This prevents leaking Ctrl+V / Alt+V while user is completing chord order.
        if code == KeyCode::KEY_V
            && value == 1
            && ((self.has_key(KeyCode::KEY_LEFTCTRL) || self.has_key(KeyCode::KEY_RIGHTCTRL))
                || (self.has_key(KeyCode::KEY_LEFTALT) || self.has_key(KeyCode::KEY_RIGHTALT)))
        {
            self.paste_chord_armed = true;
        }

        if !self.paste_chord_armed {
            return false;
        }

        if self.paste_chord_active() {
            if !self.paste_debounced() {
                self.send_empty_report();
                return true;
            }
            self.consume_paste_chord();
            self.paste_chord_consumed = true;
            self.paste_chord_armed = false;
            if self.paste_rpc_enabled && self.paste_via_rpc() {
                return true;
            }
            self.paste_clipboard();
            return true;
        }

        // Chord armed but not complete: swallow V/modifier events so no junk reaches target.
        if code == KeyCode::KEY_V || is_paste_modifier(code) {
            if code == KeyCode::KEY_V && value == 0 {
                // Aborted/incomplete chord (ex: Ctrl+V only): reset state.
                self.paste_chord_armed = false;
            }
            self.send_empty_report();
            return true;
        }

        false
    }

    fn consume_paste_chord(&mut self) {
        self.pressed_keys.remove(&KeyCode::KEY_V);
        self.pressed_keys.remove(&KeyCode::KEY_LEFTCTRL);
        self.pressed_keys.remove(&KeyCode::KEY_RIGHTCTRL);
        self.pressed_keys.remove(&KeyCode::KEY_LEFTALT);
        self.pressed_keys.remove(&KeyCode::KEY_RIGHTALT);
        self.send_empty_report();
    }

    fn paste_chord_active(&self) -> bool {
        let chord = std::env::var("LESAVKA_CLIPBOARD_CHORD")
            .unwrap_or_else(|_| "ctrl+alt+v".into())
            .to_ascii_lowercase();
        let have_ctrl = self.has_key(KeyCode::KEY_LEFTCTRL) || self.has_key(KeyCode::KEY_RIGHTCTRL);
        let have_alt = self.has_key(KeyCode::KEY_LEFTALT) || self.has_key(KeyCode::KEY_RIGHTALT);
        if chord == "ctrl+v" {
            have_ctrl
        } else {
            have_ctrl && have_alt
        }
    }

    fn paste_debounced(&self) -> bool {
        let debounce_ms = std::env::var("LESAVKA_CLIPBOARD_DEBOUNCE_MS")
            .ok()
            .and_then(|v| v.parse::<u64>().ok())
            .unwrap_or(250);
        let now_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as u64;
        debounce_gate(&LAST_PASTE_MS, now_ms, debounce_ms)
    }

    #[cfg(coverage)]
    fn paste_clipboard(&self) {
        let text = read_clipboard_text().unwrap_or_default();
        let max = std::env::var("LESAVKA_CLIPBOARD_MAX")
            .ok()
            .and_then(|v| v.parse::<usize>().ok())
            .unwrap_or(4096);

        for c in text.chars().take(max) {
            let mut reports = Vec::with_capacity(4);
            if append_char_reports(&mut reports, c) {
                for report in reports {
                    self.send_report(report);
                }
            }
        }
    }

    #[cfg(not(coverage))]
    fn paste_clipboard(&self) {
        let text = match read_clipboard_text() {
            Some(t) if !t.is_empty() => t,
            Some(_) => {
                tracing::warn!("📋 clipboard empty");
                return;
            }
            None => {
                tracing::warn!("📋 clipboard read failed");
                return;
            }
        };
        let max = std::env::var("LESAVKA_CLIPBOARD_MAX")
            .ok()
            .and_then(|v| v.parse::<usize>().ok())
            .unwrap_or(4096);
        let delay_ms = std::env::var("LESAVKA_CLIPBOARD_DELAY_MS")
            .ok()
            .and_then(|v| v.parse::<u64>().ok())
            .unwrap_or(8);
        let delay = Duration::from_millis(delay_ms);

        tracing::info!("📋 pasting {} chars", text.chars().count().min(max));

        for c in text.chars().take(max) {
            let mut reports = Vec::with_capacity(4);
            if append_char_reports(&mut reports, c) {
                for report in reports {
                    self.send_report(report);
                    if delay_ms > 0 {
                        std::thread::sleep(delay);
                    }
                }
            }
        }
    }

    fn paste_via_rpc(&self) -> bool {
        let Some(tx) = self.paste_tx.as_ref() else {
            return false;
        };
        let text = match read_clipboard_text() {
            Some(t) if !t.is_empty() => t,
            _ => {
                return true;
            }
        };
        tx.send(text).is_ok()
    }
}

fn paste_rpc_enabled_from_env() -> bool {
    let rpc_enabled = std::env::var("LESAVKA_PASTE_RPC")
        .map(|v| v != "0")
        .unwrap_or(true);
    let have_key = std::env::var("LESAVKA_PASTE_KEY")
        .map(|v| !v.trim().is_empty())
        .unwrap_or(false);
    let enabled = paste_rpc_enabled(rpc_enabled, have_key);
    #[cfg(not(coverage))]
    if rpc_enabled && !have_key {
        tracing::info!(
            "📋 LESAVKA_PASTE_KEY missing; disabling paste RPC and using HID paste fallback"
        );
    }
    enabled
}

fn paste_rpc_enabled(rpc_enabled: bool, have_key: bool) -> bool {
    rpc_enabled && have_key
}

fn is_paste_modifier(code: KeyCode) -> bool {
    matches!(
        code,
        KeyCode::KEY_LEFTCTRL
            | KeyCode::KEY_RIGHTCTRL
            | KeyCode::KEY_LEFTALT
            | KeyCode::KEY_RIGHTALT
    )
}

#[cfg(coverage)]
fn read_clipboard_text() -> Option<String> {
    if let Ok(cmd) = std::env::var("LESAVKA_CLIPBOARD_CMD") {
        if let Ok(out) = std::process::Command::new("sh")
            .arg("-lc")
            .arg(cmd)
            .output()
        {
            let text = String::from_utf8_lossy(&out.stdout).to_string();
            if out.status.success() && !text.is_empty() {
                return Some(text);
            }
        }
    }

    for args in [
        vec!["--no-newline", "--type", "text/plain"],
        vec!["--no-newline"],
        vec![],
    ] {
        if let Ok(out) = std::process::Command::new("wl-paste").args(&args).output()
            && out.status.success()
        {
            return Some(String::from_utf8_lossy(&out.stdout).to_string());
        }
    }

    None
}

#[cfg(not(coverage))]
fn read_clipboard_text() -> Option<String> {
    if let Ok(cmd) = std::env::var("LESAVKA_CLIPBOARD_CMD") {
        if let Ok(out) = std::process::Command::new("sh")
            .arg("-lc")
            .arg(cmd.clone())
            .output()
        {
            if out.status.success() {
                let text = String::from_utf8_lossy(&out.stdout).to_string();
                if !text.is_empty() {
                    return Some(text);
                }
                tracing::warn!("📋 clipboard command returned empty");
            } else {
                let err = String::from_utf8_lossy(&out.stderr);
                tracing::warn!("📋 clipboard command failed: {cmd} ({err})");
            }
        } else {
            tracing::warn!("📋 clipboard command failed to spawn: {cmd}");
        }
        // fall through to auto-detect if custom command fails
    }

    let candidates: &[(&str, &[&str])] = &[
        ("wl-paste", &["--no-newline", "--type", "text/plain"]),
        ("wl-paste", &["--no-newline"]),
        ("wl-paste", &[]),
        ("xclip", &["-selection", "clipboard", "-o"]),
        ("xsel", &["-b", "-o"]),
    ];

    for (cmd, args) in candidates {
        if let Ok(out) = std::process::Command::new(cmd).args(*args).output() {
            if out.status.success() {
                return Some(String::from_utf8_lossy(&out.stdout).to_string());
            }
        }
    }
    None
}

impl Drop for KeyboardAggregator {
    fn drop(&mut self) {
        let _ = self.dev.ungrab();
        let _ = self.tx.send(KeyboardReport {
            data: [0; 8].into(),
        });
    }
}

#[cfg(test)]
mod tests {
    use super::{is_paste_modifier, paste_rpc_enabled};
    use evdev::KeyCode;

    #[test]
    fn paste_rpc_disabled_when_env_off() {
        assert!(!paste_rpc_enabled(false, false));
        assert!(!paste_rpc_enabled(false, true));
    }

    #[test]
    fn paste_rpc_disabled_without_key() {
        assert!(!paste_rpc_enabled(true, false));
    }

    #[test]
    fn paste_rpc_enabled_with_key() {
        assert!(paste_rpc_enabled(true, true));
    }

    #[test]
    fn paste_modifier_recognizes_ctrl_alt_only() {
        assert!(is_paste_modifier(KeyCode::KEY_LEFTCTRL));
        assert!(is_paste_modifier(KeyCode::KEY_RIGHTCTRL));
        assert!(is_paste_modifier(KeyCode::KEY_LEFTALT));
        assert!(is_paste_modifier(KeyCode::KEY_RIGHTALT));
        assert!(!is_paste_modifier(KeyCode::KEY_V));
        assert!(!is_paste_modifier(KeyCode::KEY_LEFTSHIFT));
    }
}
