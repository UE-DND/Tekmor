use super::{Debouncer, SerialDevice, UsbIdentity};
use core_foundation::base::{CFType, TCFType};
use core_foundation::number::CFNumber;
use core_foundation::runloop::{CFRunLoop, CFRunLoopSource, kCFRunLoopDefaultMode};
use core_foundation::string::CFString;
use io_kit_sys::ret::kIOReturnSuccess;
use io_kit_sys::serial::keys::{kIOCalloutDeviceKey, kIOSerialBSDServiceValue};
use io_kit_sys::types::{io_iterator_t, io_service_t};
use io_kit_sys::{
    IOIteratorNext, IONotificationPortCreate, IONotificationPortDestroy,
    IONotificationPortGetRunLoopSource, IOObjectConformsTo, IOObjectRelease,
    IORegistryEntryCreateCFProperty, IORegistryEntryCreateIterator,
    IORegistryEntryGetRegistryEntryID, IOServiceAddMatchingNotification,
    IOServiceGetMatchingServices, IOServiceMatching, kIOMasterPortDefault,
};
use std::ffi::{CStr, c_void};
use std::path::Path;
use std::sync::{Arc, Mutex};

const K_IO_REGISTRY_ITERATE_RECURSIVELY: u32 = 0x0000_0001;
const K_IO_REGISTRY_ITERATE_PARENTS: u32 = 0x0000_0002;

pub fn enumerate_serial_ports() -> crate::error::Result<Vec<SerialDevice>> {
    let mut devices = Vec::new();
    // SAFETY: Standard IOKit service enumeration; all returned iterators/objects are released.
    unsafe {
        let matching = IOServiceMatching(kIOSerialBSDServiceValue);
        if matching.is_null() {
            return Err(crate::error::OchetosError::tr(
                "core.hardware.serialEnumeration",
            ));
        }
        let mut iter: io_iterator_t = 0;
        if IOServiceGetMatchingServices(kIOMasterPortDefault, matching, &raw mut iter)
            != kIOReturnSuccess
        {
            return Err(crate::error::OchetosError::tr(
                "core.hardware.serialEnumeration",
            ));
        }
        loop {
            let service = IOIteratorNext(iter);
            if service == 0 {
                break;
            }
            if let Some(dev) = read_serial_device(service) {
                devices.push(dev);
            }
            IOObjectRelease(service);
        }
        IOObjectRelease(iter);
    }
    devices.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(devices)
}

unsafe fn read_serial_device(service: io_service_t) -> Option<SerialDevice> {
    let path = unsafe { cf_string_property(service, kIOCalloutDeviceKey)? };
    if !path.starts_with("/dev/cu.")
        || path.ends_with("Bluetooth-Incoming-Port")
        || path.ends_with("debug-console")
    {
        return None;
    }
    let mut registry_id: u64 = 0;
    if unsafe { IORegistryEntryGetRegistryEntryID(service, &raw mut registry_id) }
        != kIOReturnSuccess
    {
        return None;
    }
    let label = Path::new(&path)
        .file_name()
        .map_or_else(|| path.clone(), |s| s.to_string_lossy().into_owned());
    let (is_usb, product_name, usb_identity) = unsafe { usb_device_info(service) };
    Some(SerialDevice {
        id: path,
        label,
        registry_id,
        is_usb,
        product_name,
        usb_identity,
    })
}

unsafe fn usb_device_info(service: io_service_t) -> (bool, Option<String>, Option<UsbIdentity>) {
    let mut iter: io_iterator_t = 0;
    let status = unsafe {
        IORegistryEntryCreateIterator(
            service,
            c"IOService".as_ptr().cast(),
            K_IO_REGISTRY_ITERATE_RECURSIVELY | K_IO_REGISTRY_ITERATE_PARENTS,
            &raw mut iter,
        )
    };
    if status != kIOReturnSuccess {
        return (false, None, None);
    }

    let mut interface_number: Option<u8> = None;
    let mut result = (false, None, None);
    loop {
        let parent = unsafe { IOIteratorNext(iter) };
        if parent == 0 {
            break;
        }
        if interface_number.is_none()
            && unsafe { conforms_to(parent, &[c"IOUSBHostInterface", c"IOUSBInterface"]) }
        {
            interface_number = unsafe { cf_i64_property(parent, c"bInterfaceNumber".as_ptr()) }
                .and_then(|v| u8::try_from(v).ok());
        }
        if unsafe { conforms_to(parent, &[c"IOUSBHostDevice", c"IOUSBDevice"]) } {
            let product_name =
                trimmed_usb_string(parent, &[c"USB Product Name", c"kUSBProductString"]);
            let vendor_id = unsafe { cf_i64_property(parent, c"idVendor".as_ptr()) }
                .and_then(|v| u16::try_from(v).ok());
            let product_id = unsafe { cf_i64_property(parent, c"idProduct".as_ptr()) }
                .and_then(|v| u16::try_from(v).ok());
            let serial_number =
                trimmed_usb_string(parent, &[c"USB Serial Number", c"kUSBSerialNumberString"]);
            let identity = match (vendor_id, product_id, serial_number) {
                (Some(vid), Some(pid), Some(sn)) => Some(UsbIdentity {
                    vendor_id: vid,
                    product_id: pid,
                    serial_number: sn,
                    interface_number,
                }),
                _ => None,
            };
            result = (true, product_name, identity);
            unsafe { IOObjectRelease(parent) };
            break;
        }
        unsafe { IOObjectRelease(parent) };
    }
    unsafe { IOObjectRelease(iter) };
    result
}

unsafe fn conforms_to(obj: io_service_t, class_names: &[&CStr]) -> bool {
    class_names
        .iter()
        .any(|name| unsafe { IOObjectConformsTo(obj, name.as_ptr()) != 0 })
}

fn trimmed_usb_string(service: io_service_t, keys: &[&CStr]) -> Option<String> {
    for key in keys {
        if let Some(raw) = unsafe { cf_string_property(service, key.as_ptr()) } {
            let trimmed = raw.trim();
            if !trimmed.is_empty() {
                return Some(trimmed.to_string());
            }
        }
    }
    None
}

unsafe fn cf_property(
    service: io_service_t,
    key_cstr: *const std::os::raw::c_char,
) -> Option<CFType> {
    let key = unsafe { CStr::from_ptr(key_cstr) }.to_str().ok()?;
    let cf_key = CFString::new(key);
    let raw = unsafe {
        IORegistryEntryCreateCFProperty(
            service,
            cf_key.as_concrete_TypeRef().cast(),
            core_foundation::base::kCFAllocatorDefault.cast(),
            0,
        )
    };
    (!raw.is_null()).then(|| unsafe { CFType::wrap_under_create_rule(raw.cast()) })
}

unsafe fn cf_string_property(
    service: io_service_t,
    key_cstr: *const std::os::raw::c_char,
) -> Option<String> {
    unsafe { cf_property(service, key_cstr) }?
        .downcast::<CFString>()
        .map(|s| s.to_string())
}

unsafe fn cf_i64_property(
    service: io_service_t,
    key_cstr: *const std::os::raw::c_char,
) -> Option<i64> {
    unsafe { cf_property(service, key_cstr) }?
        .downcast::<CFNumber>()
        .and_then(|n| n.to_i64())
}

unsafe fn drain_iterator(iter: io_iterator_t) {
    loop {
        let obj = unsafe { IOIteratorNext(iter) };
        if obj == 0 {
            break;
        }
        unsafe { IOObjectRelease(obj) };
    }
}

unsafe extern "C" fn io_callback(refcon: *mut c_void, iter: io_iterator_t) {
    unsafe { drain_iterator(iter) };
    if refcon.is_null() {
        return;
    }
    let debouncer = unsafe { &*(refcon as *const Arc<Debouncer>) };
    debouncer.trigger();
}

pub struct MacDeviceMonitor {
    state: Mutex<Option<MonitorThread>>,
}

struct MonitorThread {
    debouncer: Arc<Debouncer>,
    run_loop: CFRunLoop,
    join_handle: Option<std::thread::JoinHandle<()>>,
}

// `CFRunLoop` stops safely from another thread via `CFRunLoop::stop()`.
unsafe impl Send for MonitorThread {}

impl MacDeviceMonitor {
    pub fn start(on_change: Arc<dyn Fn() + Send + Sync>) -> Self {
        let debouncer = Debouncer::new(on_change);

        let (tx, rx) = std::sync::mpsc::channel();
        let debouncer_clone = debouncer.clone();
        let join_handle = std::thread::Builder::new()
            .name("ochetos-iokit-monitor".into())
            .spawn(move || {
                let run_loop = CFRunLoop::get_current();
                unsafe {
                    let port = IONotificationPortCreate(kIOMasterPortDefault);
                    if port.is_null() {
                        let _ = tx.send(None);
                        return;
                    }
                    let source_ref = IONotificationPortGetRunLoopSource(port);
                    let source = CFRunLoopSource::wrap_under_get_rule(source_ref.cast());
                    run_loop.add_source(&source, kCFRunLoopDefaultMode);

                    let context_ptr = Box::into_raw(Box::new(debouncer_clone)).cast::<c_void>();
                    let mut iterators = Vec::new();
                    let services = [kIOSerialBSDServiceValue, c"IOUSBHostDevice".as_ptr().cast()];
                    let events = [
                        c"IOServiceFirstMatch".as_ptr().cast(),
                        c"IOServiceTerminate".as_ptr().cast(),
                    ];

                    for service in services {
                        for event in events {
                            let matching = IOServiceMatching(service);
                            if matching.is_null() {
                                continue;
                            }
                            let mut iter: io_iterator_t = 0;
                            if IOServiceAddMatchingNotification(
                                port,
                                event,
                                matching,
                                io_callback,
                                context_ptr,
                                &raw mut iter,
                            ) == kIOReturnSuccess
                            {
                                drain_iterator(iter);
                                iterators.push(iter);
                            }
                        }
                    }

                    let _ = tx.send(Some(run_loop));
                    CFRunLoop::run_current();

                    for iter in iterators {
                        IOObjectRelease(iter);
                    }
                    IONotificationPortDestroy(port);
                    drop(Box::from_raw(context_ptr.cast::<Arc<Debouncer>>()));
                }
            })
            .ok();

        let monitor_thread = rx.recv().ok().flatten().map(|run_loop| MonitorThread {
            debouncer,
            run_loop,
            join_handle,
        });

        Self {
            state: Mutex::new(monitor_thread),
        }
    }

    pub fn stop(&self) {
        let taken = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take();
        if let Some(mut thread) = taken {
            thread.debouncer.deactivate();
            thread.run_loop.stop();
            if let Some(handle) = thread.join_handle.take() {
                let _ = handle.join();
            }
        }
    }
}
