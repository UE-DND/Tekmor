use crate::theme::type_scale;
use crate::theme::{hex, icon, mono_font_family, palette};
use crate::ui;
use crate::workspace::{PendingToolchainModal, Workspace};
use gpui_kit::assets::IconName;
use gpui_kit::component::alert::Alert;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::tag::Tag;
use gpui_kit::component::{ActiveTheme, Disableable as _, Sizable as _, StyledExt as _, h_flex};
use gpui_kit::{AnyElement, App, Div, Entity, div, prelude::*, px};
use tekmor_core::cube_bundles::{CubeBundle, CubeToolStatus};
use tekmor_core::cube_cli::CubeCLI;
use tekmor_core::l10n;

const TOOLCHAINS_MAX_WIDTH: f32 = 780.;

pub fn render_toolchains(ws: &Workspace, ws_entity: &Entity<Workspace>, cx: &App) -> AnyElement {
    let busy = ws.busy();
    let header_actions = h_flex()
        .gap(px(8.))
        .child(
            Button::new("tools-refresh-btn")
                .outline()
                .small()
                .icon(icon(IconName::RefreshCw))
                .label(l10n::tr("action.refreshTools"))
                .tooltip(l10n::tr("help.refreshTools"))
                .disabled(busy)
                .on_click(ui::ws_click(ws_entity, |w, cx| {
                    w.refresh_tool_status(cx);
                    w.refresh_online_bundles(cx);
                })),
        )
        .when(ws.cube_cli.is_some(), |b| {
            b.child(
                Button::new("tools-prepare-btn")
                    .primary()
                    .small()
                    .icon(icon(IconName::Download))
                    .label(l10n::tr("tools.action.installMissing"))
                    .tooltip(l10n::tr("help.installMissingTools"))
                    .disabled(busy)
                    .on_click(ui::ws_click(ws_entity, Workspace::prepare_all_tools)),
            )
        })
        .into_any_element();

    ui::page_scroll(
        "toolchains-scroll",
        None,
        TOOLCHAINS_MAX_WIDTH,
        20.,
        cx,
        |mut c| {
            c = c
                .child(ui::page_header(
                    l10n::tr("tools.section.bundles"),
                    Some(header_actions),
                    cx,
                ))
                .when(ws.cube_cli.is_none(), |d| {
                    d.child(ui::action_banner(
                        cx.theme().warning,
                        hex(palette(cx).warning_bg),
                        h_flex()
                            .items_center()
                            .gap(px(8.))
                            .text_size(type_scale::BODY)
                            .child(
                                icon(IconName::TriangleAlert)
                                    .size(px(16.))
                                    .text_color(cx.theme().warning),
                            )
                            .child(l10n::tr("cube.notFound")),
                        Some(
                            Button::new("install-cube-btn")
                                .primary()
                                .small()
                                .disabled(busy)
                                .label(l10n::tr("tools.action.install"))
                                .on_click(ui::ws_click(ws_entity, |w, cx| {
                                    w.bootstrap_cube_cli(cx);
                                }))
                                .into_any_element(),
                        ),
                        cx,
                    ))
                });
            if let Some(status) = ws.tool_status.as_ref() {
                c = render_status_sections(c, status, ws, ws_entity, busy, cx);
            }
            c
        },
    )
    .into_any_element()
}

fn render_status_sections(
    container: Div,
    status: &CubeToolStatus,
    ws: &Workspace,
    ws_entity: &Entity<Workspace>,
    busy: bool,
    cx: &App,
) -> Div {
    let mut bundle_rows: Vec<AnyElement> = status
        .build_bundles
        .iter()
        .chain(&status.programmer_bundles)
        .enumerate()
        .map(|(idx, bundle)| {
            let online = ws.online_bundles.get(&bundle.name).filter(|o| {
                bundle.installed && CubeCLI::is_newer_version(&o.version, &bundle.version)
            });
            let prev = status
                .previous_bundles
                .iter()
                .find(|p| p.name == bundle.name);
            let status_tag = if bundle.installed {
                ui::outline_tag(Tag::success(), l10n::tr("tools.status.installed"))
            } else {
                ui::outline_tag(Tag::warning(), l10n::tr("tools.status.pending"))
            };
            let subtitle = if bundle.installed {
                format!("{} · {}", bundle.version, bundle.platform)
            } else {
                l10n::tr("tools.status.pending")
            };
            let actions = h_flex()
                .items_center()
                .gap(px(6.))
                .when_some(online, |act, o| {
                    let target_ver = o.version.clone();
                    let bundle_upd = bundle.clone();
                    act.child(
                        Button::new(("bundle-upd", idx))
                            .primary()
                            .small()
                            .disabled(busy)
                            .label(l10n::tr_args(
                                "tools.bundle.updateVersion",
                                &[&bundle.version, &o.version],
                            ))
                            .on_click(ui::ws_click(ws_entity, move |w, cx| {
                                w.request_bundle_update(&bundle_upd, &target_ver, cx);
                            })),
                    )
                })
                .when_some(prev.cloned(), |act, prev_b| {
                    let cur_b = bundle.clone();
                    let prev_ver = prev_b.version.clone();
                    act.child(
                        Button::new(("bundle-restore", idx))
                            .outline()
                            .small()
                            .disabled(busy)
                            .label(l10n::tr_args("tools.restore.action", &[&prev_ver]))
                            .on_click(ui::ws_click(ws_entity, move |w, cx| {
                                w.pending_toolchain_modal =
                                    Some(PendingToolchainModal::RestoreBundle {
                                        previous: prev_b.clone(),
                                        current: cur_b.clone(),
                                    });
                                cx.notify();
                            })),
                    )
                });
            ui::titled_row(
                ("bundle-row", idx),
                bundle.name.clone(),
                vec![status_tag.into_any_element()],
                subtitle,
                None,
                actions,
                cx,
            )
            .into_any_element()
        })
        .collect();

    bundle_rows.push(
        h_flex()
            .px(px(16.))
            .py(px(12.))
            .items_center()
            .justify_between()
            .gap(px(14.))
            .child(
                div()
                    .text_size(type_scale::BODY)
                    .font_medium()
                    .text_color(cx.theme().foreground)
                    .child(status.system_make.name.clone()),
            )
            .child(
                ui::caption(
                    status
                        .system_make
                        .version
                        .clone()
                        .or_else(|| status.system_make.detail.clone())
                        .unwrap_or_else(|| l10n::tr("tools.status.upToDate")),
                    cx,
                )
                .font_family(mono_font_family()),
            )
            .into_any_element(),
    );

    container
        .when_some(status.build_issue.clone(), |d, issue| {
            d.child(Alert::warning("tools-build-issue", issue).small())
        })
        .when_some(status.programmer_issue.clone(), |d, issue| {
            d.child(Alert::warning("tools-prog-issue", issue).small())
        })
        .when(!status.obsolete_bundles.is_empty(), |d| {
            let obs: Vec<CubeBundle> = status.obsolete_bundles.clone();
            let msg = l10n::tr_plural("tools.obsolete.message", obs.len());
            d.child(ui::action_banner(
                cx.theme().border,
                cx.theme().sidebar,
                div()
                    .text_size(type_scale::BODY)
                    .text_color(cx.theme().foreground)
                    .child(msg),
                Some(
                    Button::new("review-obsolete-btn")
                        .outline()
                        .small()
                        .disabled(busy)
                        .label(l10n::tr("tools.action.reviewOldVersions"))
                        .on_click(ui::ws_click(ws_entity, move |w, cx| {
                            w.pending_toolchain_modal =
                                Some(PendingToolchainModal::RemoveObsolete {
                                    bundles: obs.clone(),
                                });
                            cx.notify();
                        }))
                        .into_any_element(),
                ),
                cx,
            ))
        })
        .child(ui::section_group(
            "toolchains-group-bundles",
            None,
            bundle_rows,
            None,
            cx,
        ))
}
