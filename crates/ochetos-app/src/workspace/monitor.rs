use super::{
    Context, LineKind, MonitorState, Result, SerialCommand, SerialSnippet, Target, Uuid, Workspace,
    l10n, theme,
};

impl MonitorState {
    pub(super) fn finish_stream(&mut self) {
        let tail = self.session.finish_decoding();
        if !tail.is_empty() {
            self.output.append_stream(&tail);
        }
        self.output.finish_stream();
    }

    fn disconnect(&mut self) {
        self.session.disconnect();
        self.finish_stream();
    }
}

impl Workspace {
    pub fn monitor(&self, owner: Target) -> Option<&MonitorState> {
        match owner {
            Target::Project(id) => Some(&self.project(id)?.monitor),
            Target::Serial => Some(&self.serial.monitor),
            Target::Flash => None,
        }
    }
    pub fn monitor_mut(&mut self, owner: Target) -> Option<&mut MonitorState> {
        match owner {
            Target::Project(id) => Some(&mut self.project_mut(id)?.monitor),
            Target::Serial => Some(&mut self.serial.monitor),
            Target::Flash => None,
        }
    }

    fn connected_monitor_mut(&mut self, id: Target, session: Uuid) -> Option<&mut MonitorState> {
        self.monitor_mut(id)
            .filter(|p| p.session.connection_id == Some(session))
    }
    pub fn toggle_serial_monitor(&mut self, target: impl Into<Target>, cx: &mut Context<'_, Self>) {
        let target = target.into();
        let Some(proj) = self.monitor_mut(target) else {
            return;
        };
        if proj.session.is_connected() {
            proj.disconnect();
            proj.output
                .append_direct(&l10n::tr("status.serialStopped"), LineKind::Info);
            cx.notify();
            return;
        }
        let Some(state) = self.target(target) else {
            return;
        };
        let settings = state.prefs.configuration.serial.clone();
        let Some(port_id) = state.prefs.selected_monitor_port.clone() else {
            self.set_banner(
                theme::CalloutKind::Warning,
                l10n::tr("error.selectMonitorSerial"),
            );
            cx.notify();
            return;
        };
        let Some(device) = self
            .serial_devices
            .iter()
            .find(|d| d.id == port_id)
            .cloned()
        else {
            self.set_banner(theme::CalloutKind::Warning, l10n::tr("issue.noSerialPort"));
            cx.notify();
            return;
        };
        if let Some(err) = self.port_conflict(&port_id) {
            return self.report_error(err, cx);
        }
        let tx_rx = self.event_tx.clone();
        let tx_disc = self.event_tx.clone();
        let session = Uuid::new_v4();
        let Some(proj) = self.monitor_mut(target) else {
            return;
        };

        match proj.session.connect(
            session,
            &device,
            &settings,
            move |bytes| {
                let bytes = bytes.to_vec();
                tx_rx.post(move |w, _| {
                    let Some(format) = w.target(target).map(|s| s.prefs.receive_format) else {
                        return;
                    };
                    if let Some(proj) = w.connected_monitor_mut(target, session) {
                        let decoded = proj.session.decode_received_bytes(&bytes, format);
                        if !decoded.is_empty() {
                            proj.output.append_stream(&decoded);
                        }
                    }
                });
            },
            move |reason| {
                let reason = reason.to_string();
                tx_disc.post(move |w, _| {
                    if let Some(proj) = w.connected_monitor_mut(target, session) {
                        proj.disconnect();
                        proj.output.append_direct(&reason, LineKind::Warning);
                    }
                });
            },
        ) {
            Ok(()) => {
                proj.output.append_direct(
                    &l10n::tr_args("status.serialListening", &[&device.label]),
                    LineKind::Success,
                );
            }
            Err(err) => {
                self.set_banner(theme::CalloutKind::Danger, err.to_string());
            }
        }
        cx.notify();
    }

    pub fn send_serial_command(
        &mut self,
        target: Target,
        command: SerialCommand,
        cx: &mut Context<'_, Self>,
    ) -> Option<gpui_kit::Task<bool>> {
        let proj = self.monitor_mut(target)?;
        let encoded = match command.payload() {
            Ok(bytes) => bytes,
            Err(e) => {
                self.report_error(e, cx);
                return None;
            }
        };
        let (session, port) = proj.session.begin_send()?;
        cx.notify();
        let write = cx.background_executor().spawn(async move {
            port.send(&encoded)?;
            Result::Ok(encoded)
        });
        Some(cx.spawn(async move |this, cx| {
            let result = write.await;
            this.update(cx, |w, cx| {
                let Some(proj) = w.connected_monitor_mut(target, session) else {
                    return false;
                };
                proj.session.sending = false;
                cx.notify();
                match result {
                    Ok(bytes) => {
                        proj.session.record_sent(bytes.len());
                        proj.output
                            .append_direct(&command.echo_text(&bytes), LineKind::Tx);
                        true
                    }
                    Err(e) => {
                        w.report_error(e, cx);
                        false
                    }
                }
            })
            .unwrap_or(false)
        }))
    }

    pub fn add_snippet(&mut self, snippet: SerialSnippet, cx: &mut Context<'_, Self>) {
        self.store.data_mut().serial_snippets.push(snippet);
        self.save_preferences();
        cx.notify();
    }

    pub fn remove_snippet(&mut self, id: Uuid, cx: &mut Context<'_, Self>) {
        self.store.data_mut().serial_snippets.retain(|s| s.id != id);
        self.save_preferences();
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::MonitorState;
    use ochetos_core::serial_traffic::SerialFormat;

    #[test]
    fn format_changes_separate_rows_and_reset_incomplete_utf8_ansi_and_hex() {
        let mut monitor = MonitorState::new();
        for (format, bytes) in [
            (SerialFormat::Text, &b"first\xe4"[..]),
            (SerialFormat::Hex, &[0xab]),
            (SerialFormat::Text, b"\x1b[31mred\x1b["),
            (SerialFormat::Hex, &[0x31, 0xff]),
        ] {
            let text = monitor.session.decode_received_bytes(bytes, format);
            monitor.output.append_stream(&text);
            monitor.finish_stream();
        }
        assert_eq!(
            monitor.output.buffer.transcript(),
            "first�\nAB\nred\n31 FF\n"
        );
        let lines = monitor.output.buffer.lines();
        assert_eq!(lines.len(), 4);
        assert_eq!(lines[3].style_runs, []);
    }
}
