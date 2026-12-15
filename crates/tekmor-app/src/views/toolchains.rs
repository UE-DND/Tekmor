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
            if ws.tool_status.as_ref().is_some_and(|status| {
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
            }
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
                        Button::new(format!("bundle-upd-{}", bundle.name))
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
                        Button::new(format!("bundle-restore-{}", bundle.name))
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
                })
                .when_some(
                    bundle.path.clone().filter(|_| bundle.installed),
                    |act, path| {
                        act.child(
                            ui::icon_button(
                                format!("bundle-open-folder-{}", bundle.name),
                                IconName::FolderOpen,
                                l10n::tr("help.openToolchainFolder"),
                            )
                            .small()
                            .on_click(move |_, _, cx| cx.open_with_system(&path)),
                        )
                    },
                );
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

#[cfg(test)]
mod tests {
    use crate::preferences::{Page, PreferencesStore};
    use crate::theme::{self, AppearanceMode};
    use crate::views::workspace_view::WorkspaceView;
    use crate::workspace::{Workspace, commands};
    use gpui_kit::{
        AppContext, Context, Entity, TestAppContext, base::Root, px, size, test::TestWindowExt,
    };
    use tekmor_core::cube_bundles::{CubeBundle, CubeOnlineBundle, CubeToolStatus};
    use tekmor_core::cube_cli::CubeCLI;
    use tekmor_core::l10n;
    use uuid::Uuid;

    #[gpui_kit::test]
    fn open_folder_button_is_per_installed_toolchain_row_and_absent_from_toolbar(
        cx: &mut TestAppContext,
    ) {
        let root = std::env::temp_dir().join(format!("tekmor-toolchains-ui-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let _cleanup =
            std::mem::DropGuard::new(root.clone(), |dir| std::fs::remove_dir_all(dir).unwrap());
        let mut store = PreferencesStore::load_or_default(root.join("settings.json")).unwrap();
        store.data_mut().auto_check_updates = false;

        cx.update(|cx| {
            gpui_kit::init(cx);
            commands::register_keybindings(cx);
            theme::apply_theme(AppearanceMode::Light, 1.0, None, cx);
        });

        let mut owner: Option<Entity<Workspace>> = None;
        let handle = cx.open_window(
            size(px(1080.), px(720.)),
            |window, cx: &mut Context<'_, Root>| {
                let view = cx.new(|cx| WorkspaceView::new(store, window, cx));
                owner = Some(view.read(cx).workspace.clone());
                Root::new(view, window, cx)
            },
        );
        let owner = owner.unwrap();

        cx.update_window(handle.into(), |_, window, cx| {
            let cmake_dir = root.join("bundles").join("cmake").join("3.28.0");
            let ninja_dir = root.join("bundles").join("ninja").join("1.11.1");
            let prog_dir = root.join("bundles").join("programmer").join("2.18.0");

            owner.update(cx, |w, cx| {
                w.cube_cli = Some(CubeCLI::new(root.join("cube"), Some(root.clone())));
                w.tool_status = Some(CubeToolStatus {
                    build_bundles: vec![
                        CubeBundle {
                            name: "cmake".into(),
                            version: "3.28.0".into(),
                            platform: "x86_64-windows".into(),
                            path: Some(cmake_dir),
                            installed: true,
                        },
                        CubeBundle {
                            name: "gnu-tools-for-stm32".into(),
                            version: String::new(),
                            platform: "x86_64-windows".into(),
                            path: None,
                            installed: false,
                        },
                        CubeBundle {
                            name: "ninja".into(),
                            version: "1.11.1".into(),
                            platform: "x86_64-windows".into(),
                            path: Some(ninja_dir),
                            installed: true,
                        },
                    ],
                    programmer_bundles: vec![CubeBundle {
                        name: "programmer".into(),
                        version: "2.18.0".into(),
                        platform: "x86_64-windows".into(),
                        path: Some(prog_dir),
                        installed: true,
                    }],
                    previous_bundles: vec![CubeBundle {
                        name: "cmake".into(),
                        version: "3.27.0".into(),
                        platform: "x86_64-windows".into(),
                        path: Some(root.join("bundles").join("cmake").join("3.27.0")),
                        installed: true,
                    }],
                    obsolete_bundles: Vec::new(),
                    build_issue: Some("missing gnu-tools-for-stm32".into()),
                    programmer_issue: None,
                });
                w.online_bundles.insert(
                    "cmake".into(),
                    CubeOnlineBundle {
                        name: "cmake".into(),
                        version: "3.29.0".into(),
                        platform: "x86_64-windows".into(),
                        packed_size: None,
                    },
                );
                w.navigate(Page::Toolchains, cx);
            });
            window.render_frame(cx);

            assert!(window.try_find("tools-open-folder-btn").is_none());
            assert!(window.try_find("tools-refresh-btn").is_some());

            let expected_label = l10n::tr("help.openToolchainFolder");
            let cmake_open = window.find("bundle-open-folder-cmake");
            let ninja_open = window.find("bundle-open-folder-ninja");
            let prog_open = window.find("bundle-open-folder-programmer");
            assert!(
                window
                    .try_find("bundle-open-folder-gnu-tools-for-stm32")
                    .is_none()
            );

            assert_eq!(cmake_open.label(), Some(expected_label.as_str()));
            assert_eq!(ninja_open.label(), Some(expected_label.as_str()));
            assert_eq!(prog_open.label(), Some(expected_label.as_str()));

            let cmake_upd = window.find("bundle-upd-cmake");
            let cmake_restore = window.find("bundle-restore-cmake");
            assert!(cmake_upd.bounds().right() < cmake_restore.bounds().left());
            assert!(cmake_restore.bounds().right() < cmake_open.bounds().left());
            assert!(
                (f32::from(cmake_upd.bounds().center().y)
                    - f32::from(cmake_open.bounds().center().y))
                .abs()
                    < 1.0
            );

            assert!(
                (f32::from(cmake_open.bounds().right()) - f32::from(ninja_open.bounds().right()))
                    .abs()
                    < 1.0
            );
            assert!(
                (f32::from(ninja_open.bounds().right()) - f32::from(prog_open.bounds().right()))
                    .abs()
                    < 1.0
            );
            assert!(cmake_open.bounds().bottom() < ninja_open.bounds().top());
            assert!(ninja_open.bounds().bottom() < prog_open.bounds().top());
        })
        .unwrap();
    }
}
