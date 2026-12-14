use std::sync::Arc;
use tekmor_core::error::Result;
use tekmor_core::hardware::{SerialConnection, SerialDecoder, SerialDevice};
use tekmor_core::project::SerialSettings;
use tekmor_core::serial_traffic::{SerialFormat, SerialHexView};
use uuid::Uuid;

pub struct SerialMonitorSession {
    pub connection_id: Option<Uuid>,
    pub sending: bool,
    pub active_port: Option<String>,
    pub paused_port_to_resume: Option<String>,
    connection: Option<Arc<SerialConnection>>,
    decoder: SerialDecoder,
    hex_view: SerialHexView,
    pub total_rx_bytes: usize,
    pub total_tx_bytes: usize,
}

impl SerialMonitorSession {
    pub fn new() -> Self {
        Self {
            connection_id: None,
            sending: false,
            active_port: None,
            paused_port_to_resume: None,
            connection: None,
            decoder: SerialDecoder::new(),
            hex_view: SerialHexView::new(),
            total_rx_bytes: 0,
            total_tx_bytes: 0,
        }
    }

    pub const fn is_connected(&self) -> bool {
        self.connection.is_some()
    }

    pub fn connect(
        &mut self,
        id: Uuid,
        device: &SerialDevice,
        settings: &SerialSettings,
        on_rx: impl Fn(&[u8]) + Send + Sync + 'static,
        on_disconnect: impl Fn(&str) + Send + Sync + 'static,
    ) -> Result<()> {
        self.disconnect();
        self.reset_decoder();

        let conn = SerialConnection::open(device.clone(), settings, on_rx, on_disconnect)?;
        self.connection_id = Some(id);
        self.active_port = Some(device.id.clone());
        self.connection = Some(Arc::new(conn));
        Ok(())
    }

    pub fn disconnect(&mut self) {
        if let Some(conn) = self.connection.take() {
            conn.close();
        }
        self.connection_id = None;
        self.sending = false;
        self.active_port = None;
    }

    /// Releases the serial port temporarily while flashing/erasing uses the same hardware port.
    pub fn pause_for_flash(&mut self, flash_port: Option<&str>) -> Option<String> {
        let active = self.active_port.clone()?;
        if let Some(target) = flash_port
            && target != active
        {
            return None;
        }
        self.disconnect();
        self.paused_port_to_resume = Some(active.clone());
        Some(active)
    }

    pub const fn take_paused_port_to_resume(&mut self) -> Option<String> {
        self.paused_port_to_resume.take()
    }

    pub fn reset_decoder(&mut self) {
        self.decoder = SerialDecoder::new();
        self.hex_view = SerialHexView::new();
    }

    pub fn decode_received_bytes(&mut self, bytes: &[u8], format: SerialFormat) -> String {
        self.total_rx_bytes = self.total_rx_bytes.saturating_add(bytes.len());
        match format {
            SerialFormat::Text => self.decoder.append(bytes),
            SerialFormat::Hex => self.hex_view.append(bytes),
        }
    }

    pub fn begin_send(&mut self) -> Option<(Uuid, Arc<SerialConnection>)> {
        if self.sending {
            return None;
        }
        let (id, port) = (self.connection_id?, self.connection.clone()?);
        self.sending = true;
        Some((id, port))
    }

    pub const fn record_sent(&mut self, len: usize) {
        self.total_tx_bytes = self.total_tx_bytes.saturating_add(len);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pause_for_flash_tracks_matching_port_and_restores_cleanly() {
        let mut session = SerialMonitorSession::new();
        session.active_port = Some("/dev/cu.usbmodem1".into());

        // Non-matching flash port does not pause monitor
        assert!(session.pause_for_flash(Some("/dev/cu.other")).is_none());
        assert_eq!(session.active_port.as_deref(), Some("/dev/cu.usbmodem1"));

        // Matching flash port pauses and remembers port to resume
        assert_eq!(
            session
                .pause_for_flash(Some("/dev/cu.usbmodem1"))
                .as_deref(),
            Some("/dev/cu.usbmodem1")
        );
        assert!(session.active_port.is_none());
        assert_eq!(
            session.paused_port_to_resume.as_deref(),
            Some("/dev/cu.usbmodem1")
        );
        assert_eq!(
            session.take_paused_port_to_resume().as_deref(),
            Some("/dev/cu.usbmodem1")
        );
        assert!(session.paused_port_to_resume.is_none());
    }
}
