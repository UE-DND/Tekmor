use crate::theme::mono_font_family;
use crate::ui;
use crate::workspace::{PendingOptionBytes, Workspace};
use gpui_kit::component::alert::Alert;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::description_list::DescriptionList;
use gpui_kit::component::dialog::{DialogFooter, DialogId};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::separator::Separator;
use gpui_kit::component::{ActiveTheme, Sizable as _, WindowExt as _, v_flex};
use gpui_kit::{App, ClipboardItem, Entity, Window, div, prelude::*, px};
use std::rc::Rc;
use tekmor_core::cube_cli::RdpLevel;
use tekmor_core::l10n;

pub fn open_option_bytes_dialog(
    ob: PendingOptionBytes,
    ws_entity: Entity<Workspace>,
    on_closed: impl Fn(&mut App) + 'static,
    window: &mut Window,
    cx: &mut App,
) -> DialogId {
    let value = ob.info.rdp_value.as_deref().unwrap_or("—");
    let rdp_label = match ob.info.rdp_level {
        RdpLevel::Level0 => l10n::tr_args("optionBytes.rdp.level0", &[value]),
        RdpLevel::LevelHalf => l10n::tr_args("optionBytes.rdp.levelHalf", &[value]),
        RdpLevel::Level1 => l10n::tr_args("optionBytes.rdp.level1", &[value]),
        RdpLevel::Level2 => l10n::tr_args("optionBytes.rdp.level2", &[value]),
        RdpLevel::Unknown => l10n::tr("optionBytes.rdp.unknown"),
    };
    let subtitle = format!("{} ({})", ob.chip.title(), ob.chip.id_label());
    let on_closed = Rc::new(on_closed);

    window.open_dialog(cx, move |dialog, _, cx| {
        let ws_close = ws_entity.clone();
        let ws_done = ws_entity.clone();
        let on_closed = on_closed.clone();
        let raw = ob.info.raw_output.clone();

        let rdp_alert = match ob.info.rdp_level {
            RdpLevel::Level2 => Alert::error("ob-rdp-status", rdp_label.clone()),
            RdpLevel::Level1 | RdpLevel::LevelHalf => {
                Alert::warning("ob-rdp-status", rdp_label.clone())
            }
            RdpLevel::Level0 | RdpLevel::Unknown => Alert::info("ob-rdp-status", rdp_label.clone()),
        }
        .small();

        let entries_body = if ob.info.entries.is_empty() {
            ui::caption(l10n::tr("optionBytes.empty"), cx).into_any_element()
        } else {
            let mut list = DescriptionList::horizontal()
                .bordered(true)
                .columns(1)
                .small();
            for entry in &ob.info.entries {
                list = list.item(
                    entry.name.clone(),
                    div()
                        .font_family(mono_font_family())
                        .text_color(cx.theme().foreground)
                        .child(entry.value.clone())
                        .into_any_element(),
                    1,
                );
            }
            div()
                .id("ob-entries-scroll")
                .max_h(px(300.))
                .child(list)
                .overflow_y_scrollbar()
                .into_any_element()
        };

        let ws_ok = ws_done.clone();
        dialog
            .title(l10n::tr("optionBytes.title"))
            .width(px(520.))
            .on_ok(move |_, _, cx| {
                ws_ok.update(cx, |w, cx| {
                    w.pending_option_bytes = None;
                    cx.notify();
                });
                true
            })
            .on_close(move |_, _, cx| {
                on_closed(cx);
                ws_close.update(cx, |w, cx| {
                    if w.pending_option_bytes.take().is_some() {
                        cx.notify();
                    }
                });
            })
            .child(
                v_flex()
                    .gap(px(10.))
                    .child(ui::caption(subtitle.clone(), cx))
                    .child(rdp_alert)
                    .child(Separator::horizontal())
                    .child(entries_body),
            )
            .footer(
                DialogFooter::new()
                    .child(
                        Button::new("ob-copy-raw")
                            .outline()
                            .small()
                            .label(l10n::tr("optionBytes.copyRaw"))
                            .on_click(move |_, _, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(raw.clone()));
                            }),
                    )
                    .child(
                        Button::new("ob-done")
                            .primary()
                            .small()
                            .label(l10n::tr("action.done"))
                            .on_click(move |_, window, cx| {
                                ws_done.update(cx, |w, cx| {
                                    w.pending_option_bytes = None;
                                    cx.notify();
                                });
                                window.close_dialog(cx);
                            }),
                    ),
            )
    })
}
