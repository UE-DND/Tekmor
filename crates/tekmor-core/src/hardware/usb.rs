#[cfg(target_os = "windows")]
use super::SessionIdTracker;
use super::{DFUDevice, STLinkProbe, is_usable_usb_serial};
use nusb::MaybeFuture;
#[cfg(target_os = "windows")]
use std::sync::LazyLock;

const ST_VENDOR_ID: u16 = 0x0483;
const ST_LINK_PIDS: [u16; 9] = [
    0x3744, 0x3748, 0x374b, 0x374d, 0x374e, 0x374f, 0x3752, 0x3753, 0x3754,
];
const STM32_DFU_PID: u16 = 0xDF11;

#[cfg(target_os = "windows")]
static PROBE_IDS: LazyLock<SessionIdTracker> = LazyLock::new(SessionIdTracker::default);
#[cfg(target_os = "windows")]
static DFU_IDS: LazyLock<SessionIdTracker> = LazyLock::new(SessionIdTracker::default);

pub fn enumerate_probes() -> crate::error::Result<Vec<STLinkProbe>> {
    Ok(scan_st_devices(&ST_LINK_PIDS, "ST-LINK")?
        .into_iter()
        .map(|(id, label, serial_number)| STLinkProbe {
            id,
            label,
            serial_number,
        })
        .collect())
}

pub fn enumerate_dfu_devices() -> crate::error::Result<Vec<DFUDevice>> {
    let mut devices: Vec<DFUDevice> = scan_st_devices(&[STM32_DFU_PID], "STM32 DFU")?
        .into_iter()
        .map(|(id, label, serial_number)| DFUDevice {
            id,
            label,
            serial_number,
        })
        .collect();
    devices.sort_by_key(|d| d.id);
    Ok(devices)
}

fn scan_st_devices(
    pids: &[u16],
    default_name: &str,
) -> crate::error::Result<Vec<(u64, String, Option<String>)>> {
    let list = nusb::list_devices().wait()?;
    let matches: Vec<nusb::DeviceInfo> = list
        .filter(|dev| dev.vendor_id() == ST_VENDOR_ID && pids.contains(&dev.product_id()))
        .collect();

    #[cfg(target_os = "macos")]
    let ids: Vec<u64> = matches
        .iter()
        .map(nusb::DeviceInfo::registry_entry_id)
        .collect();
    #[cfg(target_os = "windows")]
    let ids: Vec<u64> = {
        let keys: Vec<String> = matches
            .iter()
            .map(|dev| {
                format!(
                    "{}:{}",
                    dev.instance_id().to_string_lossy(),
                    dev.device_address()
                )
            })
            .collect();
        // Each scan reconciles just one class. A DFU scan must not retire
        // all probe IDs (or vice versa). Reserve disjoint identifier ranges.
        let dfu = pids == [STM32_DFU_PID];
        let map = if dfu { &DFU_IDS } else { &PROBE_IDS }.reconcile(&keys);
        let tag = if dfu { 1 << 62 } else { 1 << 61 };
        keys.iter().map(|k| map[k] | tag).collect()
    };

    Ok(matches
        .into_iter()
        .zip(ids)
        .map(|(dev, id)| {
            let label = dev
                .product_string()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(default_name)
                .to_string();
            (
                id,
                label,
                dev.serial_number().and_then(is_usable_usb_serial),
            )
        })
        .collect())
}
