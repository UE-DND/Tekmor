use crate::theme::type_scale;
use crate::ui;
use crate::workspace::Workspace;
use gpui_kit::{
    App, Entity, IntoElement, TestSupportExt,
    assets::IconName,
    component::{ActiveTheme, Selectable as _, Sizable as _, TitleBar, h_flex},
    div,
    prelude::*,
    px,
};
use tekmor_core::l10n;

/// Height shared with the native macOS traffic-light inset and `gpui-component`'s `TitleBar`.
pub const TITLE_BAR_HEIGHT: f32 = 34.;

pub fn render(
    sidebar_visible: bool,
    ws_entity: &Entity<Workspace>,
    cx: &App,
) -> gpui_kit::AnyElement {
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
                    h_flex()
                        .items_center()
                        .gap(px(8.))
                        .child(
                            ui::icon_button(
                                "toggle-sidebar-btn",
                                IconName::PanelLeft,
                                l10n::tr(if sidebar_visible {
                                    "help.hideSidebar"
                                } else {
                                    "help.showSidebar"
                                }),
                            )
                            .xsmall()
                            // Keep the title bar's drag hitbox out of Windows hit testing here.
                            .occlude()
                            .selected(sidebar_visible)
                            .toggled(sidebar_visible)
                            .accessibility_label(l10n::tr("action.sidebar"))
                            .on_click(ui::ws_click(ws_entity, Workspace::toggle_sidebar)),
                        )
                        .child(
                            div()
                                .text_size(type_scale::CAPTION)
                                .text_color(cx.theme().muted_foreground)
                                .child(l10n::tr("Tekmor")),
                        ),
                ),
        )
        .into_any_element()
}
