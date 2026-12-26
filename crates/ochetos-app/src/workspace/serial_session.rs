use ochetos_core::error::Result;
use ochetos_core::hardware::{SerialConnection, SerialDecoder, SerialDevice};
use ochetos_core::project::SerialSettings;
use ochetos_core::serial_traffic::{SerialFormat, SerialHexView};
use std::sync::Arc;
use uuid::Uuid;

pub struct SerialMonitorSession {
    pub connection_id: Option<Uuid>,
    pub sending: bool,
    pub active_port: Option<String>,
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
        debug_assert!(!self.is_connected());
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

    /// Discard pending bytes and restart the hex grid for an empty console.
    pub fn reset_decoder(&mut self) {
        self.decoder = SerialDecoder::new();
        self.hex_view = SerialHexView::new();
    }

    /// Complete the last text character and close the current hexadecimal row.
    pub(super) fn finish_decoding(&mut self) -> String {
        self.hex_view = SerialHexView::new();
        self.decoder.finish()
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
        // A local TX echo starts its own row, even during a partial RX hex row.
        self.hex_view = SerialHexView::new();
    }
}
