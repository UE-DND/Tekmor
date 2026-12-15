use crate::theme::type_scale;
use gpui_kit::{
    App, IntoElement, TestSupportExt,
    component::{ActiveTheme, TitleBar},
    div,
    prelude::*,
    px,
};
use tekmor_core::l10n;

/// Height shared with the native macOS traffic-light inset and `gpui-component`'s `TitleBar`.
pub const TITLE_BAR_HEIGHT: f32 = 34.;

pub fn render(cx: &App) -> gpui_kit::AnyElement {
    div()
        .id("window-controls-bar")
        .test_support()
        .flex_shrink_0()
        .child(
            TitleBar::new()
                .h(px(TITLE_BAR_HEIGHT))
                .bg(cx.theme().title_bar)
                .border_b_1()
                .border_color(cx.theme().title_bar_border)
                .child(
                    div()
                        .text_size(type_scale::CAPTION)
                        .text_color(cx.theme().muted_foreground)
                        .child(l10n::tr("Tekmor")),
                ),
        )
        .into_any_element()
}
