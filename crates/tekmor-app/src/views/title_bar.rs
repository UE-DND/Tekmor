use crate::theme::{icon, type_scale};
use gpui_kit::{
    App, IntoElement, TestSupportExt, Window, WindowControlArea,
    assets::IconName,
    component::{ActiveTheme, TitleBar, h_flex},
    div,
    prelude::*,
    px,
};
use tekmor_core::l10n;
/// Height shared with the native macOS traffic-light inset.
pub const TITLE_BAR_HEIGHT: f32 = 34.;
pub fn render(window: &Window, cx: &App) -> gpui_kit::AnyElement {
    if cfg!(target_os = "windows") {
        return render_window_controls(window, cx).into_any_element();
    }
    div()
        .id("window-controls-bar")
        .test_support()
        .flex_shrink_0()
        .child(
            TitleBar::new()
                .window_controls(false)
                .h(px(TITLE_BAR_HEIGHT))
                .bg(cx.theme().title_bar)
                .border_b_1()
                .border_color(cx.theme().title_bar_border)
                .child(div().pl(px(84.)).child(l10n::tr("Tekmor"))),
        )
        .into_any_element()
}
fn render_window_controls(window: &Window, cx: &App) -> impl IntoElement {
    let controls = window.window_controls();
    let mut buttons = h_flex().h_full().flex_shrink_0();
    if controls.minimize {
        buttons = buttons.child(
            div()
                .id("window-minimize")
                .window_control_area(WindowControlArea::Min)
                .flex()
                .w(px(46.))
                .h_full()
                .items_center()
                .justify_center()
                .text_color(cx.theme().foreground)
                .hover(|style| style.bg(cx.theme().secondary_hover))
                .child(icon(IconName::WindowMinimize)),
        );
    }
    if controls.maximize {
        buttons = buttons.child(
            div()
                .id("window-maximize")
                .window_control_area(WindowControlArea::Max)
                .flex()
                .w(px(46.))
                .h_full()
                .items_center()
                .justify_center()
                .text_color(cx.theme().foreground)
                .hover(|style| style.bg(cx.theme().secondary_hover))
                .child(icon(if window.is_maximized() {
                    IconName::WindowRestore
                } else {
                    IconName::WindowMaximize
                })),
        );
    }
    buttons = buttons.child(
        div()
            .id("window-close")
            .window_control_area(WindowControlArea::Close)
            .flex()
            .w(px(46.))
            .h_full()
            .items_center()
            .justify_center()
            .text_color(cx.theme().foreground)
            .hover(|style| {
                style
                    .bg(cx.theme().danger)
                    .text_color(cx.theme().danger_foreground)
            })
            .child(icon(IconName::WindowClose)),
    );

    h_flex()
        .id("window-controls-bar")
        .test_support()
        .w_full()
        .h(px(TITLE_BAR_HEIGHT))
        .flex_shrink_0()
        .bg(cx.theme().title_bar)
        .border_b_1()
        .border_color(cx.theme().title_bar_border)
        .child(
            div()
                .window_control_area(WindowControlArea::Drag)
                .flex_1()
                .h_full()
                .flex()
                .items_center()
                .px(px(12.))
                .text_size(type_scale::CAPTION)
                .text_color(cx.theme().muted_foreground)
                .child(l10n::tr("Tekmor")),
        )
        .child(buttons)
}
