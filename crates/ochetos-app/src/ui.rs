use crate::theme::type_scale;
use crate::theme::{icon, inline_status_dot, mono_font_family};
use crate::workspace::{Target, TargetState, Workspace};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::group_box::{GroupBox, GroupBoxVariants as _};
use gpui_kit::component::menu::PopupMenuItem;
use gpui_kit::component::scroll::{Scrollable, ScrollableElement as _};
use gpui_kit::component::separator::Separator;
use gpui_kit::component::tag::Tag;
use gpui_kit::component::{ActiveTheme, Sizable as _, StyledExt as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, ClickEvent, Context, Div, ElementId, Entity, Hsla, IntoElement, SharedString,
    Stateful, StyleRefinement, Window, div, prelude::*, px,
};
use ochetos_core::l10n;

/// Configuration for a destructive confirmation alert dialog.
#[derive(Clone)]
pub struct DestructiveConfirmSpec {
    pub title: String,
    pub body: String,
    pub cancel_id: &'static str,
    pub confirm_id: &'static str,
    pub confirm_label: String,
}

/// Opens a modal `AlertDialog` with backdrop dismissal, close button, and Return-key confirmation disabled.
pub fn open_destructive_alert_dialog(
    spec: DestructiveConfirmSpec,
    on_confirm: impl Fn(&mut Window, &mut App) + 'static,
    on_close: impl Fn(&mut App) + 'static,
    window: &mut Window,
    cx: &mut App,
) -> gpui_kit::component::dialog::DialogId {
    use gpui_kit::component::WindowExt as _;
    use gpui_kit::component::dialog::{Cancel, DialogFooter};
    use std::rc::Rc;

    let on_confirm = Rc::new(on_confirm);
    let on_close = Rc::new(on_close);
    window.open_alert_dialog(cx, move |alert, window, cx| {
        let on_confirm = on_confirm.clone();
        let on_close = on_close.clone();
        alert
            .title(spec.title.clone())
            .description(spec.body.clone())
            .width(px(440.))
            .on_ok(|_, _, _| false)
            .on_close(move |_, _, cx| on_close(cx))
            .footer(
                DialogFooter::new()
                    .child(
                        dialog_button(spec.cancel_id, Cancel, window, cx)
                            .outline()
                            .small()
                            .label(l10n::tr("action.cancel")),
                    )
                    .child(
                        Button::new(spec.confirm_id)
                            .danger()
                            .small()
                            .label(spec.confirm_label.clone())
                            .on_click(move |_, window, cx| {
                                on_confirm(window, cx);
                            }),
                    ),
            )
    })
}

/// Dispatch from the footer so a focused input cannot consume a button's dialog action.
pub fn dialog_button(
    id: &'static str,
    action: impl gpui_kit::Action,
    window: &mut Window,
    cx: &mut App,
) -> Button {
    let anchor = window
        .use_keyed_state((ElementId::from(id), "dialog-action"), cx, |_, cx| {
            cx.focus_handle()
        })
        .read(cx)
        .clone();
    Button::new(id)
        .child(div().absolute().size_0().track_focus(&anchor))
        .on_click(move |_, window, cx| anchor.dispatch_action(&action, window, cx))
}

pub fn ws_click(
    ws: &Entity<Workspace>,
    f: impl Fn(&mut Workspace, &mut Context<'_, Workspace>) + 'static,
) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
    let owner = ws.clone();
    move |_, _, cx| owner.update(cx, |w, cx| f(w, cx))
}

pub fn ws_click_win(
    ws: &Entity<Workspace>,
    f: impl Fn(&mut Workspace, &mut Window, &mut Context<'_, Workspace>) + 'static,
) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
    let owner = ws.clone();
    move |_, window, cx| owner.update(cx, |w, cx| f(w, window, cx))
}

pub fn menu_item(
    label: impl Into<SharedString>,
    disabled: bool,
    ws: &Entity<Workspace>,
    f: impl Fn(&mut Workspace, &mut Context<'_, Workspace>) + 'static,
) -> PopupMenuItem {
    PopupMenuItem::new(label)
        .disabled(disabled)
        .on_click(ws_click(ws, f))
}

pub fn target_pref_item(
    label: impl Into<SharedString>,
    checked: bool,
    disabled: bool,
    ws: &Entity<Workspace>,
    target: impl Into<Target> + Copy + 'static,
    f: impl Fn(&mut TargetState) + 'static,
) -> PopupMenuItem {
    let owner = ws.clone();
    PopupMenuItem::new(label)
        .disabled(disabled)
        .checked(checked)
        .on_click(move |_, _, cx| {
            owner.update(cx, |w, cx| w.update_target_prefs(target, cx, &f));
        })
}

pub fn icon_button(
    id: impl Into<ElementId>,
    icon_name: IconName,
    tooltip: impl Into<SharedString>,
) -> Button {
    let tip: SharedString = tooltip.into();
    Button::new(id)
        .ghost()
        .icon(icon(icon_name))
        .accessibility_label(tip.clone())
        .tooltip(tip)
}

pub fn choice_button(
    id: impl Into<ElementId>,
    active: bool,
    label: impl Into<SharedString>,
) -> Button {
    Button::new(id)
        .small()
        .map(|btn| if active { btn.primary() } else { btn.outline() })
        .label(label)
}

pub fn compact_dropdown_button(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Button {
    Button::new(id)
        .ghost()
        .small()
        .compact()
        .min_w(px(0.))
        .flex_shrink(1.)
        .label(label)
        .dropdown_caret(true)
        .max_w(px(194.))
}

/// Build a compact dropdown trigger that keeps a muted role label and its value together.
pub fn config_menu_button(
    id: impl Into<ElementId>,
    role: impl Into<SharedString>,
    value: impl Into<SharedString>,
    warning: bool,
    cx: &App,
) -> Button {
    let role = role.into();
    let value = value.into();
    let accessible = format!("{role}: {value}");
    Button::new(id)
        .ghost()
        .small()
        .compact()
        .min_w(px(0.))
        .max_w(px(220.))
        .flex_shrink(1.)
        .accessibility_label(accessible)
        .dropdown_caret(true)
        .child(
            h_flex()
                .min_w(px(0.))
                .flex_shrink(1.)
                .items_center()
                .gap(px(5.))
                .when(warning, |button| {
                    button.child(inline_status_dot(cx.theme().warning))
                })
                .child(
                    div()
                        .flex_shrink_0()
                        .text_size(type_scale::CAPTION)
                        .text_color(cx.theme().muted_foreground)
                        .child(role),
                )
                .child(
                    div()
                        .min_w(px(0.))
                        .flex_shrink(1.)
                        .truncate()
                        .text_color(if warning {
                            cx.theme().warning
                        } else {
                            cx.theme().foreground
                        })
                        .child(value),
                ),
        )
}

pub fn outline_tag(tag: Tag, label: impl Into<SharedString>) -> Tag {
    tag.outline().xsmall().child(label.into())
}

pub fn caption(text: impl Into<SharedString>, cx: &App) -> Div {
    div()
        .text_size(type_scale::CAPTION)
        .text_color(cx.theme().muted_foreground)
        .child(text.into())
}

/// Render a bordered monospace inset box for paths, snippets, or raw output.
pub fn mono_box(text: impl Into<SharedString>, cx: &App) -> Div {
    div()
        .p(px(8.))
        .rounded(px(5.))
        .border_1()
        .border_color(cx.theme().border)
        .bg(cx.theme().sidebar)
        .font_family(mono_font_family())
        .text_size(type_scale::CAPTION)
        .child(text.into())
}

pub fn page_scroll(
    scroll_id: &'static str,
    max_w: f32,
    gap: f32,
    cx: &App,
    build: impl FnOnce(Div) -> Div,
) -> Scrollable<Stateful<Div>> {
    let centered = build(v_flex().w_full().gap(px(gap)))
        .max_w(px(max_w))
        .mx_auto();
    div()
        .id(scroll_id)
        .size_full()
        .bg(cx.theme().background)
        .px(px(28.))
        .py(px(24.))
        .child(centered)
        .overflow_y_scrollbar()
}

/// Shared spacing for the device and toolchain lists.
pub fn list_page(
    id: &'static str,
    cx: &App,
    build: impl FnOnce(Div) -> Div,
) -> Scrollable<Stateful<Div>> {
    page_scroll(id, 780., 20., cx, build)
        .px(px(24.))
        .py(px(18.))
}

/// Flat list heading shared by hardware and toolchain pages.
pub fn list_section(title: &str, cx: &App) -> Div {
    v_flex()
        .w_full()
        .flex_shrink_0()
        .text_color(cx.theme().secondary_foreground)
        .child(
            div()
                .text_size(type_scale::BODY)
                .font_semibold()
                .pb(px(8.))
                .border_b_1()
                .border_color(cx.theme().border)
                .child(l10n::tr(title)),
        )
}

pub fn page_header(title: impl Into<SharedString>, trailing: Option<AnyElement>, cx: &App) -> Div {
    h_flex()
        .items_center()
        .justify_between()
        .child(
            div()
                .text_size(type_scale::PAGE_TITLE)
                .font_semibold()
                .text_color(cx.theme().foreground)
                .child(title.into()),
        )
        .when_some(trailing, ParentElement::child)
}

pub fn section_group(
    id: &'static str,
    title: impl Into<SharedString>,
    rows: Vec<AnyElement>,
    cx: &App,
) -> GroupBox {
    let inset = px(10.);
    let mut group = GroupBox::new()
        .id(id)
        .fill()
        .gap(px(8.))
        .title(title.into())
        .title_style(
            StyleRefinement::default()
                .px(inset)
                .text_size(type_scale::BODY)
                .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                .text_color(cx.theme().foreground),
        )
        .content_style(
            StyleRefinement::default()
                .px(inset)
                .py(px(0.))
                .gap(px(0.))
                .rounded(cx.theme().radius_lg),
        );

    for (idx, row) in rows.into_iter().enumerate() {
        if idx > 0 {
            group = group.child(Separator::horizontal().color(cx.theme().border.opacity(0.6)));
        }
        group = group.child(row);
    }
    group
}

pub fn titled_row(
    id: impl Into<ElementId>,
    title: impl Into<SharedString>,
    tags: Vec<AnyElement>,
    subtitle: impl Into<SharedString>,
    detail: Option<String>,
    actions: impl IntoElement,
    cx: &App,
) -> Stateful<Div> {
    let subtitle: SharedString = subtitle.into();
    h_flex()
        .id(id)
        .px(px(16.))
        .py(px(12.))
        .items_center()
        .justify_between()
        .gap(px(14.))
        .child(
            v_flex()
                .flex_1()
                .min_w(px(0.))
                .gap(px(3.))
                .child(
                    h_flex()
                        .items_center()
                        .flex_wrap()
                        .gap(px(6.))
                        .child(
                            div()
                                .text_size(type_scale::BODY)
                                .text_color(cx.theme().foreground)
                                .child(title.into()),
                        )
                        .children(tags),
                )
                .when(!subtitle.is_empty(), |d| {
                    d.child(
                        caption(subtitle, cx)
                            .font_family(mono_font_family())
                            .truncate(),
                    )
                })
                .when_some(detail, |d, det| {
                    d.child(
                        div()
                            .text_size(type_scale::CAPTION)
                            .text_color(cx.theme().secondary_foreground)
                            .child(det),
                    )
                }),
        )
        .child(div().flex_shrink_0().child(actions))
}

pub fn action_banner(
    border: Hsla,
    bg: Hsla,
    leading: impl IntoElement,
    trailing: Option<AnyElement>,
    cx: &App,
) -> Div {
    h_flex()
        .px(px(14.))
        .py(px(10.))
        .rounded(cx.theme().radius_lg)
        .border_1()
        .border_color(border)
        .bg(bg)
        .items_center()
        .justify_between()
        .gap(px(12.))
        .child(leading)
        .when_some(trailing, ParentElement::child)
}

pub fn connection_rate_label(swd: bool, v: Option<u32>) -> String {
    v.map_or_else(
        || l10n::tr("quickbar.swd.frequencyAuto"),
        |f| {
            if swd {
                format!("{f} kHz")
            } else {
                format!("{f} bps")
            }
        },
    )
}
pub fn connection_rates(
    mut menu: gpui_kit::component::menu::PopupMenu,
    ws_entity: &Entity<Workspace>,
    target: impl Into<Target> + Copy + 'static,
    swd: bool,
    selected: Option<u32>,
    busy: bool,
) -> gpui_kit::component::menu::PopupMenu {
    use ochetos_core::project::FlashOptions;
    let choices = if swd {
        std::iter::once(None)
            .chain(FlashOptions::SWD_FREQUENCIES_KHZ.map(Some))
            .collect::<Vec<_>>()
    } else {
        FlashOptions::UART_BAUD_RATES.map(Some).to_vec()
    };
    for &value in &choices {
        menu = menu.item(target_pref_item(
            connection_rate_label(swd, value),
            selected == value,
            busy,
            ws_entity,
            target,
            move |p| {
                let options = &mut p.prefs.configuration.flash_options;
                if swd {
                    options.swd_frequency_khz = value;
                } else if let Some(rate) = value {
                    options.uart_baud_rate = rate;
                }
            },
        ));
    }
    menu
}

/// Lay out a page's own header and body without consulting navigation.
pub fn page(
    title: String,
    actions: impl IntoElement,
    body: impl IntoElement,
    cx: &App,
) -> gpui_kit::AnyElement {
    v_flex()
        .size_full()
        .child(
            h_flex()
                .h(px(44.))
                .flex_shrink_0()
                .items_center()
                .px(px(18.))
                .gap(px(8.))
                .bg(cx.theme().background)
                .border_b_1()
                .border_color(cx.theme().border)
                .child(
                    div()
                        .flex_1()
                        .min_w(px(124.))
                        .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                        .truncate()
                        .child(title),
                )
                .child(actions),
        )
        .child(div().flex_1().overflow_hidden().child(body))
        .into_any_element()
}
