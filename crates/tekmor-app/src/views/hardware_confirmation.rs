use crate::theme::mono_font_family;
use crate::theme::type_scale;
use crate::workspace::{PendingHardwareConfirmation, PendingSafetyAction, Workspace};
use gpui_kit::component::alert::Alert;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::dialog::DialogFooter;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::separator::Separator;
use gpui_kit::component::{
    ActiveTheme, Disableable as _, Sizable as _, StyledExt as _, WindowExt as _, h_flex, v_flex,
};
use gpui_kit::{Context, Entity, IntoElement, Render, Subscription, Window, div, prelude::*, px};
use tekmor_core::cube_cli::ChipConnection;
use tekmor_core::l10n;
use tekmor_core::stm32_workflow::{ConfirmedTarget, WorkflowAction};

pub struct HardwareConfirmationModal {
    ws: Entity<Workspace>,
    addr_input: Entity<InputState>,
    _subs: Vec<Subscription>,
}

impl HardwareConfirmationModal {
    pub fn new(ws: Entity<Workspace>, window: &mut Window, cx: &mut Context<'_, Self>) -> Self {
        let addr_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(l10n::tr("sheet.binary.placeholder"))
        });
        let ws_sub = ws.clone();
        let sub_input = cx.subscribe(&addr_input, move |_, input_ent, ev, cx| {
            if matches!(ev, InputEvent::Change) {
                let text = input_ent.read(cx).value().to_string();
                ws_sub.update(cx, |w, cx| {
                    if let Some(ref mut pending) = w.pending_confirmation {
                        pending.address_input = text;
                        pending.error = if pending.require_bin_address
                            && PendingHardwareConfirmation::parse_hex_address(
                                &pending.address_input,
                            )
                            .is_none()
                        {
                            Some(l10n::tr("sheet.binary.invalidAddress"))
                        } else {
                            None
                        };
                    }
                    cx.notify();
                });
            }
        });
        let sub_ws = cx.observe(&ws, |_, _, cx| cx.notify());

        Self {
            ws,
            addr_input,
            _subs: vec![sub_input, sub_ws],
        }
    }
}

impl Render for HardwareConfirmationModal {
    fn render(&mut self, _: &mut Window, cx: &mut Context<'_, Self>) -> impl IntoElement {
        let Some(pending) = self.ws.read(cx).pending_confirmation.clone() else {
            return div().into_any_element();
        };

        let is_erase = matches!(pending.action, PendingSafetyAction::EraseFlash);
        let valid_addr = pending.resolved_address().is_ok();
        let addr_input = self.addr_input.clone();
        let ws_fill = self.ws.clone();
        let ws_cancel = self.ws.clone();
        let ws_confirm = self.ws.clone();

        let target_label = format!(
            "{} · {} ({})",
            match &pending.connection {
                ChipConnection::Swd(p) => p.serial_number.as_deref().unwrap_or(&p.label),
                ChipConnection::Dfu(d) => d.serial_number.as_deref().unwrap_or(&d.label),
                ChipConnection::Uart(d) => &d.id,
            },
            pending.chip.title(),
            pending.chip.details()
        );
        let file_label = match &pending.action {
            PendingSafetyAction::FlashFile { file, .. } => {
                Some(file.to_string_lossy().into_owned())
            }
            PendingSafetyAction::EraseFlash => None,
        };

        let confirm_btn = Button::new("hw-confirm-ok")
            .small()
            .disabled(!valid_addr)
            .map(|btn| {
                if is_erase {
                    btn.danger()
                } else {
                    btn.primary()
                }
            })
            .label(l10n::tr(if is_erase {
                "action.eraseFlash"
            } else {
                "action.flashFirmware"
            }))
            .on_click(move |_, window, cx| {
                let mut accepted = false;
                ws_confirm.update(cx, |w, cx| {
                    let Some(confirmed_state) = w.pending_confirmation.take() else {
                        return;
                    };
                    let Ok(addr) = confirmed_state.resolved_address() else {
                        w.pending_confirmation = Some(confirmed_state);
                        return;
                    };
                    accepted = true;
                    let confirmed = ConfirmedTarget {
                        connection: confirmed_state.connection.clone(),
                        chip: confirmed_state.chip.clone(),
                    };
                    let action = match confirmed_state.action {
                        PendingSafetyAction::FlashFile { file, standalone } => {
                            WorkflowAction::Flash {
                                file,
                                address: addr,
                                standalone,
                            }
                        }
                        PendingSafetyAction::EraseFlash => WorkflowAction::EraseFlash,
                    };
                    w.run_project_workflow(
                        confirmed_state.project_id,
                        action,
                        Some(confirmed),
                        Some(&confirmed_state.connection),
                        cx,
                    );
                    if w.active_task.is_none() {
                        w.resume_uart(cx);
                    }
                    cx.notify();
                });
                if accepted {
                    window.close_dialog(cx);
                }
            });

        v_flex()
            .gap(px(12.))
            .child(
                div()
                    .text_size(type_scale::BODY)
                    .text_color(cx.theme().secondary_foreground)
                    .child(format!(
                        "{}: {target_label}",
                        l10n::tr("sheet.hardware.target")
                    )),
            )
            .when(is_erase, |d| {
                d.child(Alert::error("hw-erase-warn", l10n::tr("sheet.erase.description")).small())
            })
            .when_some(file_label, |d, f| {
                d.child(
                    div()
                        .p(px(8.))
                        .rounded(px(5.))
                        .border_1()
                        .border_color(cx.theme().border)
                        .bg(cx.theme().sidebar)
                        .font_family(mono_font_family())
                        .text_size(type_scale::CAPTION)
                        .child(f),
                )
            })
            .when(pending.require_bin_address, |d| {
                d.child(
                    v_flex()
                        .gap(px(4.))
                        .child(
                            h_flex()
                                .items_center()
                                .justify_between()
                                .child(
                                    div()
                                        .text_size(type_scale::CAPTION)
                                        .font_medium()
                                        .child(l10n::tr("inspector.loadAddresses")),
                                )
                                .child(
                                    Button::new("fill-default-bin-addr")
                                        .ghost()
                                        .xsmall()
                                        .label(l10n::tr("sheet.binary.fillDefaultAddress"))
                                        .on_click(move |_, window, cx| {
                                            addr_input.update(cx, |st, cx| {
                                                st.set_value("0x08000000", window, cx);
                                            });
                                            ws_fill.update(cx, |w, cx| {
                                                if let Some(ref mut p) = w.pending_confirmation {
                                                    p.address_input = "0x08000000".into();
                                                    p.error = None;
                                                }
                                                cx.notify();
                                            });
                                        }),
                                ),
                        )
                        .child(
                            Input::new(&self.addr_input)
                                .small()
                                .font_family(mono_font_family())
                                .when(!valid_addr, |i| i.border_color(cx.theme().danger)),
                        )
                        .when_some(pending.error.clone(), |d, err| {
                            d.child(Alert::error("hw-addr-error", err).small())
                        }),
                )
            })
            .child(Separator::horizontal())
            .child(
                DialogFooter::new()
                    .child(
                        Button::new("hw-confirm-cancel")
                            .outline()
                            .small()
                            .label(l10n::tr("action.cancel"))
                            .on_click(move |_, window, cx| {
                                ws_cancel.update(cx, |w, cx| {
                                    w.dismiss_confirmation(cx);
                                    cx.notify();
                                });
                                window.close_dialog(cx);
                            }),
                    )
                    .child(confirm_btn),
            )
            .into_any_element()
    }
}
