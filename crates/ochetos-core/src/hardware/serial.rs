use super::{DeviceDiscovery, SerialDevice};
use crate::error::{ErrorCode, OchetosError, Result};
use crate::l10n;
use crate::project::{Parity, SerialSettings};
use serial2::{CharSize, FlowControl, SerialPort, StopBits};
use std::io::ErrorKind;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// Active serial connection with concurrent reading, single-writer 5s stall-checked send,
/// and deterministic handle-release barrier on close.
pub struct SerialConnection {
    pub device: SerialDevice,
    port: Arc<SerialPort>,
    closed: Arc<AtomicBool>,
    sending: Mutex<bool>,
    reader_thread: Mutex<Option<JoinHandle<()>>>,
}

impl SerialConnection {
    /// Opens and configures `device` exclusively using `settings`.
    pub fn open(
        device: SerialDevice,
        settings: &SerialSettings,
        receive: impl Fn(&[u8]) + Send + Sync + 'static,
        disconnected: impl Fn(&str) + Send + Sync + 'static,
    ) -> Result<Self> {
        settings.validate()?;
        if !DeviceDiscovery::serial()?.iter().any(|d| d == &device) {
            return Err(OchetosError::coded(
                ErrorCode::DeviceNotFound,
                "core.hardware.serialDisconnected",
            ));
        }

        let port = SerialPort::open(&device.id, |mut cfg: serial2::Settings| {
            cfg.set_raw();
            cfg.set_char_size(CharSize::Bits8);
            cfg.set_flow_control(FlowControl::None);
            cfg.set_parity(match settings.parity {
                Parity::None => serial2::Parity::None,
                Parity::Even => serial2::Parity::Even,
                Parity::Odd => serial2::Parity::Odd,
            });
            cfg.set_stop_bits(if settings.stop_bits == 2 {
                StopBits::Two
            } else {
                StopBits::One
            });
            cfg.set_baud_rate(settings.baud)?;
            Ok(cfg)
        })
        .map_err(|e| map_serial_open_error(&e, &device))?;

        // Windows opens COM ports exclusively in SerialPort::open.
        #[cfg(target_os = "macos")]
        Self::configure_exclusive(&port, &device)?;
        Self::from_open_port(device, port, receive, disconnected)
    }

    pub(crate) fn from_open_port(
        device: SerialDevice,
        mut port: SerialPort,
        receive: impl Fn(&[u8]) + Send + Sync + 'static,
        disconnected: impl Fn(&str) + Send + Sync + 'static,
    ) -> Result<Self> {
        // Short read timeout allows the reader loop to observe `closed` cleanly on close().
        port.set_read_timeout(Duration::from_millis(80))
            .map_err(|e| map_serial_open_error(&e, &device))?;
        port.set_write_timeout(Duration::from_millis(250))?;

        let port = Arc::new(port);
        let closed = Arc::new(AtomicBool::new(false));

        let read_port = port.clone();
        let read_closed = closed.clone();
        let read_device = device.clone();
        let handle = std::thread::Builder::new()
            .name("ochetos-serial-rx".into())
            .spawn(move || {
                let mut buf = [0u8; 4096];
                while !read_closed.load(Ordering::Acquire) {
                    match read_port.read(&mut buf) {
                        Ok(n) if n > 0 => receive(&buf[..n]),
                        Err(e)
                            if matches!(
                                e.kind(),
                                ErrorKind::TimedOut
                                    | ErrorKind::WouldBlock
                                    | ErrorKind::Interrupted
                            ) => {}
                        Ok(_) | Err(_) => {
                            if !read_closed.swap(true, Ordering::AcqRel) {
                                let msg = l10n::tr_args(
                                    "core.hardware.serialPortDisconnected",
                                    &[&read_device.label],
                                );
                                disconnected(&msg);
                            }
                            break;
                        }
                    }
                }
            })
            .map_err(|e| OchetosError::Io(e.to_string()))?;

        Ok(Self {
            device,
            port,
            closed,
            sending: Mutex::new(false),
            reader_thread: Mutex::new(Some(handle)),
        })
    }

    #[cfg(target_os = "macos")]
    fn configure_exclusive(port: &SerialPort, device: &SerialDevice) -> Result<()> {
        use std::os::unix::io::AsRawFd;
        const TIOCEXCL: libc::c_ulong = 0x2000_740d;
        let res = unsafe { libc::ioctl(port.as_raw_fd(), TIOCEXCL) };
        if res != 0 {
            let err = std::io::Error::last_os_error();
            return Err(map_serial_open_error(&err, device));
        }
        Ok(())
    }

    /// Writes `bytes` synchronously with a 5-second progress stall deadline.
    pub fn send(&self, bytes: &[u8]) -> Result<()> {
        if bytes.is_empty() {
            return Ok(());
        }
        let send_err =
            || OchetosError::tr_args("core.hardware.serialSendFailed", &[&self.device.label]);
        {
            let mut active = self
                .sending
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if *active {
                return Err(send_err());
            }
            *active = true;
        }
        let _guard = std::mem::DropGuard::new(&self.sending, |sending| {
            *sending
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner) = false;
        });

        let mut offset = 0usize;
        let mut deadline = Instant::now() + Duration::from_secs(5);
        while offset < bytes.len() {
            if self.closed.load(Ordering::Acquire) {
                return Err(send_err());
            }
            match self.port.write(&bytes[offset..]) {
                Ok(n) if n > 0 => {
                    offset += n;
                    deadline = Instant::now() + Duration::from_secs(5);
                }
                Err(e)
                    if !matches!(
                        e.kind(),
                        ErrorKind::Interrupted | ErrorKind::WouldBlock | ErrorKind::TimedOut
                    ) =>
                {
                    return Err(send_err());
                }
                Ok(_) | Err(_) => {
                    if Instant::now() >= deadline {
                        return Err(send_err());
                    }
                    std::thread::sleep(Duration::from_millis(10));
                }
            }
        }
        Ok(())
    }

    /// Signals shutdown and blocks until the background reader thread exits and drops the OS handle.
    pub fn close(&self) {
        self.closed.store(true, Ordering::Release);
        let handle = self
            .reader_thread
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take();
        if let Some(handle) = handle {
            let _ = handle.join();
        }
    }
}

impl Drop for SerialConnection {
    fn drop(&mut self) {
        self.close();
    }
}

fn map_serial_open_error(err: &std::io::Error, device: &SerialDevice) -> OchetosError {
    match err.kind() {
        ErrorKind::PermissionDenied | ErrorKind::ResourceBusy => OchetosError::coded_args(
            ErrorCode::PortBusy,
            "core.hardware.serialOpenFailed",
            &[&device.label],
        ),
        ErrorKind::NotFound => OchetosError::coded(
            ErrorCode::DeviceNotFound,
            "core.hardware.serialDisconnected",
        ),
        _ => OchetosError::tr_args(
            "core.hardware.serialConfigFailed",
            &[&device.label, &err.to_string()],
        ),
    }
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::os::unix::io::OwnedFd;
    use std::os::unix::net::UnixStream;
    use std::sync::mpsc;

    #[test]
    fn full_duplex_pty_roundtrip_and_post_close_send_rejection() {
        let (stream_a, mut stream_b) = UnixStream::pair().unwrap();
        stream_a.set_nonblocking(true).unwrap();
        stream_b
            .set_read_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        let port_a = SerialPort::from(OwnedFd::from(stream_a));

        let (tx, rx) = mpsc::channel::<Vec<u8>>();
        let dev = SerialDevice {
            id: "/dev/cu.test".into(),
            label: "cu.test".into(),
            registry_id: 1,
            is_usb: true,
            product_name: None,
            usb_identity: None,
        };
        let conn = SerialConnection::from_open_port(
            dev,
            port_a,
            move |bytes| {
                let _ = tx.send(bytes.to_vec());
            },
            |_| {},
        )
        .unwrap();

        conn.send(b"PING").unwrap();
        let mut read_buf = [0u8; 16];
        let n = stream_b.read(&mut read_buf).unwrap();
        assert_eq!(&read_buf[..n], b"PING");

        stream_b.write_all(b"PONG").unwrap();
        let received = rx.recv_timeout(Duration::from_secs(2)).unwrap();
        assert_eq!(received, b"PONG");

        conn.close();
        assert!(conn.send(b"AFTER").is_err());
    }
}
