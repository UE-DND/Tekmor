use crate::theme::type_scale;
use crate::theme::{hex, icon, palette};
use crate::ui;
use crate::workspace::{PendingToolchainModal, Workspace};
use gpui_kit::assets::IconName;
use gpui_kit::component::alert::Alert;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::tag::Tag;
use gpui_kit::component::{ActiveTheme, Disableable as _, Sizable as _, h_flex};
use gpui_kit::{AnyElement, App, Div, Entity, div, prelude::*, px};
use tekmor_core::cube_bundles::{CubeBundle, CubeToolStatus};
use tekmor_core::cube_cli::CubeCLI;
use tekmor_core::l10n;

pub fn render_toolchains(ws: &Workspace, ws_entity: &Entity<Workspace>, cx: &App) -> AnyElement {
    let busy = ws.busy();
    let actions = h_flex()
        .items_center()
        .gap(px(5.))
        .when(ws.cube_cli.is_some(), |b| {
            let b = if ws.tool_status.as_ref().is_some_and(|status| {
                status.build_issue.is_none() && status.programmer_issue.is_none()
            }) {
                b.child(ui::outline_tag(
                    Tag::success(),
                    l10n::tr("tools.status.allInstalled"),
                ))
            } else {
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
            };
            // Revealing the installed CLI folder opens its parent, Toolchains.
            let path = ws.cube_install.directory.join("cube");
            b.child(
                ui::icon_button(
                    "tools-open-folder-btn",
                    IconName::FolderOpen,
                    l10n::tr("help.openToolchainsFolder"),
                )
                .on_click(move |_, _, cx| cx.reveal_path(&path)),
            )
        })
        .child(
            ui::icon_button(
                "tools-refresh-btn",
                IconName::RefreshCw,
                l10n::tr("help.refreshTools"),
            )
            .disabled(busy)
            .on_click(ui::ws_click(ws_entity, |w, cx| {
                w.refresh_tool_status(cx);
                w.refresh_online_bundles(cx);
            })),
        );
    ui::page(
        l10n::tr("sidebar.tools"),
        actions,
        render_sections(ws, ws_entity, cx),
        cx,
    )
}

fn render_sections(ws: &Workspace, ws_entity: &Entity<Workspace>, cx: &App) -> AnyElement {
    let busy = ws.busy();
    ui::list_page("toolchains-scroll", cx, |mut c| {
        c = c.when(ws.cube_cli.is_none(), |d| {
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
    })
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
    let bundle_rows: Vec<AnyElement> = status
        .build_bundles
        .iter()
        .chain(&status.programmer_bundles)
        .map(|bundle| {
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
                        Button::new("bundle-upd")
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
                        Button::new("bundle-restore")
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
                format!("bundle-row-{}", bundle.name),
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
        .child(ui::list_section("tools.section.bundles", cx).children(bundle_rows))
}
