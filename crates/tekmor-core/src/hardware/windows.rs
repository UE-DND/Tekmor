use super::{Debouncer, SerialDevice, SessionIdTracker, UsbIdentity};
use nusb::MaybeFuture;
use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Mutex};
use windows_sys::Win32::Devices::DeviceAndDriverInstallation::{
    CM_NOTIFY_ACTION, CM_NOTIFY_ACTION_DEVICEINTERFACEARRIVAL,
    CM_NOTIFY_ACTION_DEVICEINTERFACEREMOVAL, CM_NOTIFY_EVENT_DATA, CM_NOTIFY_FILTER,
    CM_NOTIFY_FILTER_FLAG_ALL_INTERFACE_CLASSES, CM_NOTIFY_FILTER_TYPE_DEVICEINTERFACE,
    CM_Register_Notification, CM_Unregister_Notification, CR_SUCCESS, DIGCF_DEVICEINTERFACE,
    DIGCF_PRESENT, HCMNOTIFICATION, HDEVINFO, SP_DEVINFO_DATA, SPDRP_FRIENDLYNAME,
    SPDRP_HARDWAREID, SetupDiDestroyDeviceInfoList, SetupDiEnumDeviceInfo, SetupDiGetClassDevsW,
    SetupDiGetDeviceInstanceIdW, SetupDiGetDeviceRegistryPropertyW,
};
use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
use windows_sys::core::GUID;

// GUID_DEVINTERFACE_COMPORT {86E0D1E0-8089-11D0-9CE4-08003E301F73}
const GUID_DEVINTERFACE_COMPORT: GUID = GUID {
    data1: 0x86E0_D1E0,
    data2: 0x8089,
    data3: 0x11D0,
    data4: [0x9C, 0xE4, 0x08, 0x00, 0x3E, 0x30, 0x1F, 0x73],
};

static SERIAL_SESSION_IDS: LazyLock<SessionIdTracker> = LazyLock::new(SessionIdTracker::default);

pub fn enumerate_serial_ports() -> crate::error::Result<Vec<SerialDevice>> {
    let ports = serial2::SerialPort::available_ports()?;
    let metadata = query_com_port_metadata()?;
    let usb_devices: Vec<nusb::DeviceInfo> = nusb::list_devices().wait()?.collect();

    let port_names: Vec<String> = ports
        .iter()
        .map(|p| p.to_string_lossy().into_owned())
        .collect();
    let session_ids = SERIAL_SESSION_IDS.reconcile(&port_names);

    let mut result = Vec::new();
    for port_name in port_names {
        let meta = metadata.get(&port_name.to_ascii_uppercase());
        let (is_usb, product_name, usb_identity) = if let Some(m) = meta {
            if let (Some(vid), Some(pid)) = (m.vid, m.pid) {
                let matched_usb = usb_devices.iter().find(|d| {
                    d.vendor_id() == vid
                        && d.product_id() == pid
                        && m.serial
                            .as_ref()
                            .is_none_or(|sn| d.serial_number() == Some(sn.as_str()))
                });
                let prod = matched_usb
                    .and_then(|d| d.product_string().map(str::to_string))
                    .or_else(|| m.friendly_base.clone());
                let identity = m.serial.as_ref().map(|sn| UsbIdentity {
                    vendor_id: vid,
                    product_id: pid,
                    serial_number: sn.clone(),
                    interface_number: m.interface_number,
                });
                (true, prod, identity)
            } else {
                (false, m.friendly_base.clone(), None)
            }
        } else {
            (false, None, None)
        };

        result.push(SerialDevice {
            id: port_name.clone(),
            label: port_name.clone(),
            registry_id: session_ids[&port_name],
            is_usb,
            product_name,
            usb_identity,
        });
    }
    result.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(result)
}

struct ComMetadata {
    friendly_base: Option<String>,
    vid: Option<u16>,
    pid: Option<u16>,
    serial: Option<String>,
    interface_number: Option<u8>,
}

fn query_com_port_metadata() -> std::io::Result<HashMap<String, ComMetadata>> {
    let mut map = HashMap::new();
    unsafe {
        let dev_info = SetupDiGetClassDevsW(
            &GUID_DEVINTERFACE_COMPORT,
            std::ptr::null(),
            std::ptr::null_mut(),
            DIGCF_PRESENT | DIGCF_DEVICEINTERFACE,
        );
        if dev_info == INVALID_HANDLE_VALUE as HDEVINFO {
            return Err(std::io::Error::last_os_error());
        }
        let _cleanup = std::mem::DropGuard::new(dev_info, |handle| {
            SetupDiDestroyDeviceInfoList(handle);
        });

        let mut index = 0u32;
        loop {
            let mut dev_data: SP_DEVINFO_DATA = std::mem::zeroed();
            dev_data.cbSize = std::mem::size_of::<SP_DEVINFO_DATA>() as u32;
            if SetupDiEnumDeviceInfo(dev_info, index, &mut dev_data) == 0 {
                let error = std::io::Error::last_os_error();
                if error.raw_os_error()
                    != Some(windows_sys::Win32::Foundation::ERROR_NO_MORE_ITEMS as i32)
                {
                    return Err(error);
                }
                break;
            }
            index += 1;

            let friendly = get_dev_property_string(dev_info, &dev_data, SPDRP_FRIENDLYNAME);
            let Some(com_name) = friendly.as_deref().and_then(extract_com_name) else {
                continue;
            };
            let friendly_base = friendly
                .as_deref()
                .and_then(|f| f.rfind(" (COM").map(|i| f[..i].trim().to_string()))
                .filter(|s| !s.is_empty());

            let instance_id = get_device_instance_id(dev_info, &dev_data).unwrap_or_default();
            let hw_id =
                get_dev_property_string(dev_info, &dev_data, SPDRP_HARDWAREID).unwrap_or_default();
            let (vid, pid, interface_number) = parse_vid_pid_mi(&instance_id, &hw_id);
            let serial = parse_usb_serial(&instance_id);

            map.insert(
                com_name.to_ascii_uppercase(),
                ComMetadata {
                    friendly_base,
                    vid,
                    pid,
                    serial,
                    interface_number,
                },
            );
        }
    }
    Ok(map)
}

fn read_utf16_buf(fill: impl FnOnce(&mut [u16]) -> i32) -> Option<String> {
    let mut buf = vec![0u16; 512];
    if fill(&mut buf) == 0 {
        return None;
    }
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    Some(String::from_utf16_lossy(&buf[..end]))
}

unsafe fn get_dev_property_string(
    dev_info: HDEVINFO,
    dev_data: &SP_DEVINFO_DATA,
    property: u32,
) -> Option<String> {
    let mut reg_type = 0u32;
    read_utf16_buf(|buf| unsafe {
        SetupDiGetDeviceRegistryPropertyW(
            dev_info,
            dev_data,
            property,
            &mut reg_type,
            buf.as_mut_ptr().cast(),
            (buf.len() * 2) as u32,
            std::ptr::null_mut(),
        )
    })
}

unsafe fn get_device_instance_id(dev_info: HDEVINFO, dev_data: &SP_DEVINFO_DATA) -> Option<String> {
    read_utf16_buf(|buf| unsafe {
        SetupDiGetDeviceInstanceIdW(
            dev_info,
            dev_data,
            buf.as_mut_ptr(),
            buf.len() as u32,
            std::ptr::null_mut(),
        )
    })
}

fn extract_com_name(friendly: &str) -> Option<String> {
    let start = friendly.rfind("(COM")?;
    let rest = &friendly[start + 1..];
    let end = rest.find(')')?;
    let port = &rest[..end];
    if port.starts_with("COM") && port[3..].bytes().all(|b| b.is_ascii_digit()) {
        Some(port.to_string())
    } else {
        None
    }
}

fn parse_vid_pid_mi(instance_id: &str, hw_id: &str) -> (Option<u16>, Option<u16>, Option<u8>) {
    let combined = format!("{instance_id} {hw_id}").to_ascii_uppercase();
    let vid = find_hex_tag(&combined, "VID_").and_then(|s| u16::from_str_radix(s, 16).ok());
    let pid = find_hex_tag(&combined, "PID_").and_then(|s| u16::from_str_radix(s, 16).ok());
    let mi = find_hex_tag(&combined, "MI_").and_then(|s| u8::from_str_radix(s, 16).ok());
    (vid, pid, mi)
}

fn find_hex_tag<'a>(text: &'a str, tag: &str) -> Option<&'a str> {
    let idx = text.find(tag)?;
    let rest = &text[idx + tag.len()..];
    let len = rest.bytes().take_while(|b| b.is_ascii_hexdigit()).count();
    (len >= 2).then(|| &rest[..len])
}

fn parse_usb_serial(instance_id: &str) -> Option<String> {
    if !instance_id.to_ascii_uppercase().starts_with("USB\\") {
        return None;
    }
    let candidate = instance_id.split('\\').nth(2)?.trim();
    (!candidate.is_empty() && !candidate.contains('&')).then(|| candidate.to_string())
}

unsafe extern "system" fn cm_notify_callback(
    _notify: HCMNOTIFICATION,
    context: *const std::ffi::c_void,
    action: CM_NOTIFY_ACTION,
    _event_data: *const CM_NOTIFY_EVENT_DATA,
    _event_data_size: u32,
) -> u32 {
    if !context.is_null()
        && (action == CM_NOTIFY_ACTION_DEVICEINTERFACEARRIVAL
            || action == CM_NOTIFY_ACTION_DEVICEINTERFACEREMOVAL)
    {
        let debouncer = unsafe { &*(context as *const Arc<Debouncer>) };
        debouncer.trigger();
    }
    0
}

pub struct WinDeviceMonitor {
    state: Mutex<Option<WinMonitorInner>>,
}

struct WinMonitorInner {
    debouncer: Arc<Debouncer>,
    cm_handle: isize,
    context_ptr: usize,
}

impl WinDeviceMonitor {
    pub fn start(on_change: Arc<dyn Fn() + Send + Sync>) -> Self {
        let debouncer = Debouncer::new(on_change);

        let context_box = Box::new(debouncer.clone());
        let context_ptr = Box::into_raw(context_box) as *const std::ffi::c_void;

        let mut cm_handle: HCMNOTIFICATION = std::ptr::null_mut();
        unsafe {
            let mut filter: CM_NOTIFY_FILTER = std::mem::zeroed();
            filter.cbSize = std::mem::size_of::<CM_NOTIFY_FILTER>() as u32;
            filter.FilterType = CM_NOTIFY_FILTER_TYPE_DEVICEINTERFACE;
            // A zero ClassGuid with ALL_INTERFACE_CLASSES covers COM, ST-LINK and DFU.
            filter.Flags = CM_NOTIFY_FILTER_FLAG_ALL_INTERFACE_CLASSES;
            let res = CM_Register_Notification(
                &filter,
                context_ptr,
                Some(cm_notify_callback),
                &mut cm_handle,
            );
            if res != CR_SUCCESS {
                eprintln!("CM_Register_Notification: {res}");
                cm_handle = std::ptr::null_mut();
            }
        }

        Self {
            state: Mutex::new(Some(WinMonitorInner {
                debouncer,
                cm_handle: cm_handle as isize,
                context_ptr: context_ptr as usize,
            })),
        }
    }

    pub fn stop(&self) {
        let taken = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take();
        if let Some(inner) = taken {
            inner.debouncer.deactivate();
            unsafe {
                if inner.cm_handle != 0 {
                    let status = CM_Unregister_Notification(inner.cm_handle as HCMNOTIFICATION);
                    if status != CR_SUCCESS {
                        // The callback may still dereference its context.
                        eprintln!("CM_Unregister_Notification: {status}");
                        return;
                    }
                }
                if inner.context_ptr != 0 {
                    drop(Box::from_raw(inner.context_ptr as *mut Arc<Debouncer>));
                }
            }
        }
    }
}
