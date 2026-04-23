// Keyboard aggregation, paste shortcuts, and HID report emission.
include!("keyboard/aggregator.rs");
include!("keyboard/reporting.rs");

#[cfg(test)]
#[path = "tests/keyboard.rs"]
mod tests;
