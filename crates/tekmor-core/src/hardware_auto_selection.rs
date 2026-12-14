use crate::hardware::{DFUDevice, STLinkProbe, SerialDevice};
use crate::project::FlashMethod;
use std::collections::HashSet;

/// Current user-facing hardware selections managed by the workspace.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HardwareSelectionState {
    pub flash_method: FlashMethod,
    pub monitor_port: Option<String>,
    pub flash_port: Option<String>,
    pub selected_probe_id: Option<u64>,
    pub selected_dfu_id: Option<u64>,
}

/// Bitmask controlling which selection domains may update automatically on a scan.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SelectionScope(u8);

impl SelectionScope {
    pub const MONITOR: Self = Self(1 << 0);
    pub const FLASH: Self = Self(1 << 1);
    pub const ALL: Self = Self(Self::MONITOR.0 | Self::FLASH.0);

    #[must_use]
    pub const fn contains(self, other: Self) -> bool {
        (self.0 & other.0) == other.0
    }
}

#[derive(Clone, Debug)]
struct SerialBaseline {
    device_paths: HashSet<String>,
    usb_registry_ids: HashSet<u64>,
}

#[derive(Clone, Debug)]
struct FlashBaseline {
    device_paths: HashSet<String>,
    usb_registry_ids: HashSet<u64>,
    probe_ids: HashSet<u64>,
    dfu_ids: HashSet<u64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct FlashMethodPreference {
    method: FlashMethod,
    is_manual: bool,
}

#[expect(clippy::struct_excessive_bools, reason = "internal change flags")]
struct MethodChanges {
    added_probes: bool,
    removed_probes: bool,
    added_dfu: bool,
    removed_dfu: bool,
    added_usb: bool,
    removed_paths: bool,
}

/// Deterministic hotplug auto-selection state machine respecting explicit user overrides.
#[derive(Clone, Debug, Default)]
pub struct HardwareAutoSelection {
    monitor_baseline: Option<SerialBaseline>,
    flash_baseline: Option<FlashBaseline>,
    suppress_monitor_auto_select: bool,
    suppress_flash_port_auto_select: bool,
    flash_method_preference: Option<FlashMethodPreference>,
}

impl HardwareAutoSelection {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Clears user overrides when switching project contexts while preserving device baselines.
    pub fn reset_overrides(&mut self, preserving_flash_method: Option<FlashMethod>) {
        self.suppress_monitor_auto_select = false;
        self.suppress_flash_port_auto_select = false;
        self.flash_method_preference =
            preserving_flash_method.map(|method| FlashMethodPreference {
                method,
                is_manual: false,
            });
    }

    pub const fn record_manual_monitor_port(&mut self, path: Option<&str>) {
        self.suppress_monitor_auto_select = path.is_none();
    }

    pub const fn record_manual_flash_port(&mut self, path: Option<&str>) {
        self.suppress_flash_port_auto_select = path.is_none();
    }

    pub const fn record_manual_flash_method(&mut self, method: FlashMethod) {
        self.flash_method_preference = Some(FlashMethodPreference {
            method,
            is_manual: true,
        });
    }

    /// Computes updated hardware selections from the latest device scan.
    pub fn resolve(
        &mut self,
        state: &HardwareSelectionState,
        devices: &[SerialDevice],
        probes: &[STLinkProbe],
        dfu_devices: &[DFUDevice],
        scope: SelectionScope,
        monitor_connected: bool,
    ) -> HardwareSelectionState {
        let mut next = state.clone();
        let device_paths: HashSet<String> = devices.iter().map(|d| d.id.clone()).collect();
        let usb_devices: Vec<&SerialDevice> = devices.iter().filter(|d| d.is_usb).collect();
        let usb_registry_ids: HashSet<u64> = usb_devices.iter().map(|d| d.registry_id).collect();
        let probe_ids: HashSet<u64> = probes.iter().map(|p| p.id).collect();
        let dfu_ids: HashSet<u64> = dfu_devices.iter().map(|d| d.id).collect();

        if scope.contains(SelectionScope::MONITOR) {
            let added_usb = Self::added_by(
                usb_devices.iter().copied(),
                self.monitor_baseline.as_ref().map(|b| &b.usb_registry_ids),
                |d| d.registry_id,
            );
            let keep_monitor_baseline = if monitor_connected {
                next.monitor_port
                    .as_ref()
                    .is_some_and(|port| device_paths.contains(port))
            } else {
                let prev_paths = self.monitor_baseline.as_ref().map(|b| &b.device_paths);
                next.monitor_port = Self::resolve_serial_port(
                    next.monitor_port,
                    &device_paths,
                    &usb_devices,
                    &added_usb,
                    prev_paths,
                    &mut self.suppress_monitor_auto_select,
                );
                true
            };
            if keep_monitor_baseline {
                self.monitor_baseline = Some(SerialBaseline {
                    device_paths: device_paths.clone(),
                    usb_registry_ids: usb_registry_ids.clone(),
                });
            }
        }

        if scope.contains(SelectionScope::FLASH) {
            let prev = self.flash_baseline.as_ref();
            let added_usb = Self::added_by(
                usb_devices.iter().copied(),
                prev.map(|b| &b.usb_registry_ids),
                |d| d.registry_id,
            );
            let added_probes = Self::added_by(probes, prev.map(|b| &b.probe_ids), |p| p.id);
            let added_dfu = Self::added_by(dfu_devices, prev.map(|b| &b.dfu_ids), |d| d.id);

            next.flash_port = Self::resolve_serial_port(
                next.flash_port,
                &device_paths,
                &usb_devices,
                &added_usb,
                prev.map(|b| &b.device_paths),
                &mut self.suppress_flash_port_auto_select,
            );

            next.selected_probe_id = Self::resolve_target_id(
                next.selected_probe_id,
                probes,
                &probe_ids,
                &added_probes,
                |p| p.id,
                STLinkProbe::can_identify,
            );

            next.selected_dfu_id = Self::resolve_target_id(
                next.selected_dfu_id,
                dfu_devices,
                &dfu_ids,
                &added_dfu,
                |d| d.id,
                DFUDevice::can_identify,
            );

            let mut available = HashSet::new();
            if !probes.is_empty() {
                available.insert(FlashMethod::Swd);
            }
            if !dfu_devices.is_empty() {
                available.insert(FlashMethod::Dfu);
            }
            if next
                .flash_port
                .as_ref()
                .is_some_and(|p| device_paths.contains(p))
                || !usb_devices.is_empty()
            {
                available.insert(FlashMethod::Uart);
            }

            let changes = MethodChanges {
                added_probes: !added_probes.is_empty(),
                removed_probes: Self::any_removed(prev.map(|b| &b.probe_ids), &probe_ids),
                added_dfu: !added_dfu.is_empty(),
                removed_dfu: Self::any_removed(prev.map(|b| &b.dfu_ids), &dfu_ids),
                added_usb: !added_usb.is_empty(),
                removed_paths: Self::any_removed(prev.map(|b| &b.device_paths), &device_paths),
            };
            next.flash_method = self.resolve_flash_method(next.flash_method, &available, &changes);

            self.flash_baseline = Some(FlashBaseline {
                device_paths,
                usb_registry_ids,
                probe_ids,
                dfu_ids,
            });
        }

        next
    }

    fn added_by<'a, T>(
        items: impl IntoIterator<Item = &'a T>,
        prev: Option<&HashSet<u64>>,
        id: impl Fn(&T) -> u64,
    ) -> Vec<&'a T> {
        prev.map_or_else(Vec::new, |old| {
            items
                .into_iter()
                .filter(|item| !old.contains(&id(item)))
                .collect()
        })
    }

    fn any_removed<T: Eq + std::hash::Hash>(prev: Option<&HashSet<T>>, curr: &HashSet<T>) -> bool {
        prev.is_some_and(|old| !old.is_subset(curr))
    }

    fn resolve_serial_port(
        current: Option<String>,
        device_paths: &HashSet<String>,
        usb_devices: &[&SerialDevice],
        added_usb: &[&SerialDevice],
        previous_device_paths: Option<&HashSet<String>>,
        suppressed: &mut bool,
    ) -> Option<String> {
        if !added_usb.is_empty() {
            *suppressed = false;
        }
        if let Some(ref cur) = current
            && device_paths.contains(cur)
        {
            return current;
        }
        if let Some(ref cur) = current
            && previous_device_paths.is_some_and(|p| p.contains(cur))
            && added_usb.is_empty()
            && !usb_devices.is_empty()
        {
            *suppressed = true;
            return current;
        }
        if *suppressed {
            return current;
        }
        if added_usb.len() == 1 {
            return Some(added_usb[0].id.clone());
        }
        if usb_devices.len() == 1 {
            return Some(usb_devices[0].id.clone());
        }
        current
    }

    fn resolve_target_id<D>(
        current: Option<u64>,
        devices: &[D],
        present_ids: &HashSet<u64>,
        added: &[&D],
        id_of: impl Fn(&D) -> u64,
        can_identify: impl Fn(&D, &[D]) -> bool,
    ) -> Option<u64> {
        if let Some(cur) = current
            && present_ids.contains(&cur)
        {
            return Some(cur);
        }
        if devices.len() == 1 {
            return Some(id_of(&devices[0]));
        }
        if added.len() == 1 && can_identify(added[0], devices) {
            return Some(id_of(added[0]));
        }
        None
    }

    fn resolve_flash_method(
        &mut self,
        current: FlashMethod,
        available: &HashSet<FlashMethod>,
        changes: &MethodChanges,
    ) -> FlashMethod {
        let best = [FlashMethod::Swd, FlashMethod::Dfu, FlashMethod::Uart]
            .into_iter()
            .find(|m| available.contains(m));
        let Some(pref) = self.flash_method_preference else {
            return best.unwrap_or(current);
        };
        if pref.method != FlashMethod::Swd && changes.added_probes {
            self.flash_method_preference = None;
            return FlashMethod::Swd;
        }
        if pref.method == FlashMethod::Uart && changes.added_dfu {
            self.flash_method_preference = None;
            return FlashMethod::Dfu;
        }
        if !available.contains(&pref.method) {
            let manual_removal_triggered = match pref.method {
                FlashMethod::Uart => changes.removed_paths,
                FlashMethod::Swd => {
                    changes.removed_probes || changes.added_dfu || changes.added_usb
                }
                FlashMethod::Dfu => changes.removed_dfu || changes.added_usb,
            };
            if (!pref.is_manual || manual_removal_triggered)
                && let Some(fallback) = best
            {
                self.flash_method_preference = None;
                return fallback;
            }
        }
        pref.method
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn usb_serial(path: &str, reg: u64) -> SerialDevice {
        SerialDevice {
            id: path.into(),
            label: path.into(),
            registry_id: reg,
            is_usb: true,
            product_name: Some("USB UART".into()),
            usb_identity: None,
        }
    }

    fn probe(id: u64, sn: Option<&str>) -> STLinkProbe {
        STLinkProbe {
            id,
            label: "ST-LINK".into(),
            serial_number: sn.map(str::to_string),
        }
    }

    #[test]
    fn prefers_swd_over_dfu_over_uart_and_protects_bystander_port() {
        let mut tracker = HardwareAutoSelection::new();
        let initial = HardwareSelectionState {
            flash_method: FlashMethod::Uart,
            monitor_port: None,
            flash_port: None,
            selected_probe_id: None,
            selected_dfu_id: None,
        };
        let p1 = usb_serial("COM3", 10);
        let p2 = usb_serial("COM4", 20);
        let s1 = tracker.resolve(
            &initial,
            std::slice::from_ref(&p1),
            &[],
            &[],
            SelectionScope::ALL,
            false,
        );
        assert_eq!(s1.monitor_port.as_deref(), Some("COM3"));
        assert_eq!(s1.flash_port.as_deref(), Some("COM3"));

        // Second port attaches while COM3 remains -> keeps currently active COM3
        let s2 = tracker.resolve(&s1, &[p1, p2], &[], &[], SelectionScope::ALL, false);
        assert_eq!(s2.monitor_port.as_deref(), Some("COM3"));

        // Switch selection to COM4, then unplug COM4 while COM3 remains -> bystander protection
        // keeps COM4 rather than auto-switching to COM3
        tracker.record_manual_monitor_port(Some("COM4"));
        let mut selected_p2 = s2;
        selected_p2.monitor_port = Some("COM4".into());
        let p1_again = usb_serial("COM3", 10);
        let s3 = tracker.resolve(
            &selected_p2,
            std::slice::from_ref(&p1_again),
            &[],
            &[],
            SelectionScope::ALL,
            false,
        );
        assert_eq!(s3.monitor_port.as_deref(), Some("COM4"));

        // Attaching probe upgrades to SWD
        let s4 = tracker.resolve(
            &s3,
            &[p1_again],
            &[probe(99, Some("ABC"))],
            &[],
            SelectionScope::ALL,
            false,
        );
        assert_eq!(s4.flash_method, FlashMethod::Swd);
        assert_eq!(s4.selected_probe_id, Some(99));
    }
}
