pub mod serial;
pub mod usb;

#[cfg(target_os = "macos")]
pub mod macos;
#[cfg(target_os = "windows")]
pub mod windows;

use crate::cube_cli::ChipInformation;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

pub use serial::SerialConnection;

/// USB descriptor values that identify a serial port across re-enumeration.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct UsbIdentity {
    pub vendor_id: u16,
    pub product_id: u16,
    pub serial_number: String,
    pub interface_number: Option<u8>,
}

/// A discovered host serial device (`/dev/cu.*` on macOS, `COMx` on Windows).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct SerialDevice {
    pub id: String,
    pub label: String,
    pub registry_id: u64,
    pub is_usb: bool,
    pub product_name: Option<String>,
    pub usb_identity: Option<UsbIdentity>,
}

/// A connected ST-LINK debug probe discovered through USB.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct STLinkProbe {
    pub id: u64,
    pub label: String,
    pub serial_number: Option<String>,
}

impl STLinkProbe {
    /// Returns whether `CubeProgrammer` can address this probe unambiguously among `probes`.
    #[must_use]
    pub fn can_identify(&self, probes: &[Self]) -> bool {
        can_identify_usb_device(self.serial_number.as_deref(), probes, |p| {
            p.serial_number.as_deref()
        })
    }
}

/// A connected STM32 USB DFU bootloader device (`0x0483:0xDF11`) discovered through USB.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct DFUDevice {
    pub id: u64,
    pub label: String,
    pub serial_number: Option<String>,
}

impl DFUDevice {
    /// Returns whether `CubeProgrammer` can address this DFU device unambiguously among `devices`.
    #[must_use]
    pub fn can_identify(&self, devices: &[Self]) -> bool {
        can_identify_usb_device(self.serial_number.as_deref(), devices, |d| {
            d.serial_number.as_deref()
        })
    }
}

pub(crate) fn can_identify_usb_device<T>(
    serial: Option<&str>,
    items: &[T],
    serial_of: impl Fn(&T) -> Option<&str>,
) -> bool {
    items.len() == 1
        || serial.is_some_and(|sn| {
            items
                .iter()
                .filter(|item| serial_of(item) == Some(sn))
                .count()
                == 1
        })
}

pub(crate) fn is_usable_usb_serial(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if !trimmed.is_empty()
        && trimmed
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
    {
        Some(trimmed.to_string())
    } else {
        None
    }
}

/// Cross-platform hardware discovery facade.
pub struct DeviceDiscovery;

impl DeviceDiscovery {
    pub fn serial() -> crate::error::Result<Vec<SerialDevice>> {
        #[cfg(target_os = "macos")]
        {
            macos::enumerate_serial_ports()
        }
        #[cfg(target_os = "windows")]
        {
            windows::enumerate_serial_ports()
        }
    }

    pub fn probes() -> crate::error::Result<Vec<STLinkProbe>> {
        usb::enumerate_probes()
    }

    pub fn dfu_devices() -> crate::error::Result<Vec<DFUDevice>> {
        usb::enumerate_dfu_devices()
    }
}

pub(crate) struct Debouncer {
    active: AtomicBool,
    generation: AtomicU64,
    on_change: Arc<dyn Fn() + Send + Sync>,
}

impl Debouncer {
    pub(crate) fn new(on_change: Arc<dyn Fn() + Send + Sync>) -> Arc<Self> {
        Arc::new(Self {
            active: AtomicBool::new(true),
            generation: AtomicU64::new(0),
            on_change,
        })
    }

    pub(crate) fn trigger(self: &Arc<Self>) {
        if !self.active.load(Ordering::Acquire) {
            return;
        }
        let ticket = self.generation.fetch_add(1, Ordering::AcqRel) + 1;
        let weak = Arc::downgrade(self);
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(150));
            if let Some(this) = weak.upgrade()
                && this.active.load(Ordering::Acquire)
                && this.generation.load(Ordering::Acquire) == ticket
            {
                (this.on_change)();
            }
        });
    }

    pub(crate) fn deactivate(&self) {
        self.active.store(false, Ordering::Release);
    }
}

/// Debounced USB and serial attach/detach monitor.
pub struct DeviceMonitor {
    #[cfg(target_os = "macos")]
    inner: macos::MacDeviceMonitor,
    #[cfg(target_os = "windows")]
    inner: windows::WinDeviceMonitor,
}

impl DeviceMonitor {
    /// Starts observing OS serial and USB arrival/removal events with 150ms debouncing.
    pub fn new(on_change: impl Fn() + Send + Sync + 'static) -> Self {
        let cb: Arc<dyn Fn() + Send + Sync> = Arc::new(on_change);
        #[cfg(target_os = "macos")]
        {
            Self {
                inner: macos::MacDeviceMonitor::start(cb),
            }
        }
        #[cfg(target_os = "windows")]
        {
            Self {
                inner: windows::WinDeviceMonitor::start(cb),
            }
        }
    }

    /// Stops receiving notifications and joins background monitor threads cleanly (idempotent).
    pub fn stop(&self) {
        self.inner.stop();
    }
}

impl Drop for DeviceMonitor {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Decodes a byte stream while retaining incomplete UTF-8 sequences between reads.
#[derive(Clone, Debug, Default)]
pub struct SerialDecoder {
    bytes: Vec<u8>,
}

impl SerialDecoder {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    pub fn append(&mut self, input: &[u8]) -> String {
        self.bytes.extend_from_slice(input);
        let end = self.bytes.len();
        let mut index = end;
        while index > end.saturating_sub(3) && (self.bytes[index - 1] & 0xC0) == 0x80 {
            index -= 1;
        }
        if index > 0 {
            let lead = self.bytes[index - 1];
            let width = match lead {
                0xC0..0xE0 => 2,
                0xE0..0xF0 => 3,
                0xF0..0xF8 => 4,
                _ => 1,
            };
            if end - (index - 1) < width {
                let text = String::from_utf8_lossy(&self.bytes[..index - 1]).into_owned();
                self.bytes.drain(..index - 1);
                return text;
            }
        }
        self.finish()
    }

    /// Finishes the stream, replacing any trailing incomplete UTF-8 sequence with U+FFFD.
    pub fn finish(&mut self) -> String {
        String::from_utf8_lossy_owned(std::mem::take(&mut self.bytes))
    }
}

/// Per-device chip-read state.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ChipReadStatus {
    Reading,
    NeedsTool(String),
    Failed(String),
    Ready(ChipInformation),
}

/// Cache of chip readings keyed by device session `u64` ID.
#[derive(Clone, Debug, Default)]
pub struct ChipReadings {
    entries: HashMap<u64, ChipReadStatus>,
}

impl ChipReadings {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    #[must_use]
    pub fn get(&self, id: u64) -> Option<&ChipReadStatus> {
        self.entries.get(&id)
    }

    pub fn insert(&mut self, id: u64, status: ChipReadStatus) {
        self.entries.insert(id, status);
    }

    pub fn retain_connections(&mut self, connected: &HashSet<u64>) {
        self.entries.retain(|id, _| connected.contains(id));
    }
}

/// Assigns stable per-attachment monotonic `u64` session IDs for keys whose OS path/instance
/// may repeat across unplug/replug cycles (used on Windows where COM numbers can recur).
#[cfg(any(target_os = "windows", test))]
#[derive(Default)]
pub(crate) struct SessionIdTracker {
    state: std::sync::Mutex<SessionTrackerState>,
}

#[cfg(any(target_os = "windows", test))]
struct SessionTrackerState {
    next_id: u64,
    active: HashMap<String, u64>,
}

#[cfg(any(target_os = "windows", test))]
impl Default for SessionTrackerState {
    fn default() -> Self {
        Self {
            next_id: 1,
            active: HashMap::new(),
        }
    }
}

#[cfg(any(target_os = "windows", test))]
impl SessionIdTracker {
    pub fn reconcile(&self, current_keys: &[String]) -> HashMap<String, u64> {
        let present: HashSet<&str> = current_keys.iter().map(String::as_str).collect();
        let mut guard = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.active.retain(|k, _| present.contains(k.as_str()));
        for key in current_keys {
            if !guard.active.contains_key(key) {
                let id = guard.next_id;
                guard.next_id = guard.next_id.wrapping_add(1).max(1);
                guard.active.insert(key.clone(), id);
            }
        }
        guard.active.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn serial_decoder_retains_partial_utf8_across_chunks() {
        let mut decoder = SerialDecoder::new();
        let bytes = "你好STM32".as_bytes();
        assert_eq!(decoder.append(&bytes[..2]), "");
        assert_eq!(decoder.append(&bytes[2..5]), "你");
        assert_eq!(decoder.append(&bytes[5..]), "好STM32");
    }

    #[test]
    fn chip_readings_retains_connected_ids() {
        let mut readings = ChipReadings::new();
        readings.insert(1, ChipReadStatus::NeedsTool("install".into()));
        readings.insert(2, ChipReadStatus::Reading);
        readings.retain_connections(&HashSet::from([2]));
        assert!(readings.get(1).is_none());
        assert_eq!(readings.get(2), Some(&ChipReadStatus::Reading));
    }

    #[test]
    fn device_monitor_stop_is_idempotent() {
        let monitor = DeviceMonitor::new(|| {});
        monitor.stop();
        monitor.stop();
    }

    #[test]
    fn session_id_tracker_rotates_id_after_unplug_replug() {
        let tracker = SessionIdTracker::default();
        let first = tracker.reconcile(&["COM3".to_string()]);
        let second = tracker.reconcile(&["COM3".to_string()]);
        assert_eq!(first["COM3"], second["COM3"]);
        assert!(tracker.reconcile(&[]).is_empty());
        let replugged = tracker.reconcile(&["COM3".to_string()]);
        assert_ne!(replugged["COM3"], first["COM3"]);
    }
}
