use super::workspace_view::WorkspaceView;
use crate::preferences::{Page, ProjectSort};
use crate::theme::type_scale;
use crate::theme::{icon, inline_status_dot};
use crate::ui;
use crate::workspace::Workspace;
use gpui_kit::assets::IconName;
use gpui_kit::component::menu::{ContextMenuExt as _, DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::separator::Separator;
use gpui_kit::component::{
    ActiveTheme, Sizable as _, StyledExt as _, ThemeStyled as _, h_flex, v_flex,
};
use gpui_kit::{
    ClickEvent, Context, ElementId, Entity, FocusHandle, FontWeight, IntoElement, KeyDownEvent,
    Role, ScrollHandle, SharedString, TestSupportExt, Window, div, prelude::*, px,
};
use tekmor_core::l10n;
use tekmor_core::updater::UpdateAvailability;

/// One Tab stop for the rows. Moving the cursor never updates project recency.
pub(super) struct SidebarState {
    focus: FocusHandle,
    scroll: ScrollHandle,
    cursor: Option<Page>,
    revealed: Option<(Page, usize)>,
}

impl SidebarState {
    pub(super) fn new(cx: &Context<'_, WorkspaceView>) -> Self {
        Self {
            focus: cx.focus_handle().tab_stop(true),
            scroll: ScrollHandle::new(),
            cursor: None,
            revealed: None,
        }
    }

    pub(super) fn render(
        &mut self,
        ws: &Workspace,
        ws_entity: &Entity<Workspace>,
        window: &Window,
        cx: &Context<'_, WorkspaceView>,
    ) -> impl IntoElement + use<> {
        let active = ws.active_page.clone();
        let prefs = ws.store.data();
        let current_sort = prefs.project_sort;
        let mut projects: Vec<_> = ws.projects.iter().collect();
        match current_sort {
            ProjectSort::Added => {}
            ProjectSort::Name => projects.sort_by_cached_key(|p| p.entry.name.to_lowercase()),
            ProjectSort::Recent => projects.sort_by_key(|p| {
                prefs
                    .recent_projects
                    .iter()
                    .position(|id| *id == p.entry.id)
                    .unwrap_or(usize::MAX)
            }),
        }
        let has_update = matches!(
            ws.updater.availability,
            Some(UpdateAvailability::Downloadable { .. } | UpdateAvailability::Announcement { .. })
        );
        let busy = ws.busy();
        let sort_ws = ws_entity.clone();
        let add_ws = ws_entity.clone();
        let hardware = [
            (
                "nav-devices",
                IconName::Usb,
                "sidebar.devices",
                Page::Devices,
            ),
            (
                "nav-flash",
                IconName::Upload,
                "action.flashFirmware",
                Page::Flash,
            ),
            ("nav-monitor", IconName::Cable, "pane.serial", Page::Serial),
        ];
        let footer = [
            (
                "nav-toolchains",
                IconName::Package,
                "sidebar.tools",
                Page::Toolchains,
            ),
            (
                "nav-settings",
                IconName::Settings,
                "sidebar.settings",
                Page::Settings,
            ),
        ];
        let sections = [(hardware.as_slice(), 9., 8.), (footer.as_slice(), 6., 6.)];
        let pages: Vec<_> = projects
            .iter()
            .map(|p| Page::Project(p.entry.id))
            .chain(
                sections
                    .iter()
                    .flat_map(|(items, _, _)| *items)
                    .map(|(_, _, _, page)| page.clone()),
            )
            .collect();
        if self
            .cursor
            .as_ref()
            .is_some_and(|page| !pages.contains(page))
        {
            self.cursor = None;
        }
        let focused = self
            .focus
            .is_focused(window)
            .then(|| self.cursor.as_ref().unwrap_or(&active));
        let keyboard = window.last_input_was_keyboard();
        // Reveal once per keyboard target or reorder, without fighting manual scrolling.
        let reveal = focused
            .filter(|page| keyboard && matches!(page, Page::Project(_)))
            .and_then(|page| {
                pages
                    .iter()
                    .position(|p| p == page)
                    .map(|i| (page.clone(), i))
            });
        if reveal != self.revealed {
            if let Some((_, i)) = &reveal {
                self.scroll.scroll_to_item(*i);
            }
            self.revealed = reveal;
        }

        let row = |id: ElementId, icon_name: IconName, label: String, page: Page| {
            let selected = page == active;
            let is_focused = focused == Some(&page);
            let trailing = (page == Page::Settings && has_update)
                .then(|| inline_status_dot(cx.theme().primary));
            let on_click = cx.listener(move |view, _: &ClickEvent, window, cx| {
                view.activate_sidebar_page(page.clone(), window, cx);
            });
            let project = matches!(icon_name, IconName::FolderOpen);
            let highlighted = selected && !project;
            h_flex()
                .id(id)
                .test_support()
                .role(Role::TreeItem)
                .aria_selected(selected)
                .when(
                    is_focused,
                    StatefulInteractiveElement::aria_active_descendant,
                )
                .aria_label(label.clone())
                .items_center()
                .justify_between()
                .gap(px(6.))
                .px(px(8.))
                .h(px(32.))
                .flex_shrink_0()
                .rounded(px(8.))
                .cursor_pointer()
                .when(selected, |d| {
                    d.bg(if highlighted {
                        cx.theme().sidebar_primary
                    } else {
                        cx.theme().sidebar_accent
                    })
                    .text_color(if highlighted {
                        cx.theme().sidebar_primary_foreground
                    } else {
                        cx.theme().foreground
                    })
                })
                .when(!selected, |d| {
                    d.hover(|h| h.bg(cx.theme().sidebar_accent))
                        .text_color(cx.theme().foreground)
                })
                .on_click(on_click)
                .child(
                    h_flex()
                        .flex_1()
                        .min_w(px(0.))
                        .items_center()
                        .gap(px(8.))
                        .child(icon(icon_name).size(px(18.)).text_color(if highlighted {
                            cx.theme().sidebar_primary_foreground
                        } else if project {
                            cx.theme().foreground
                        } else {
                            cx.theme().primary
                        }))
                        .child(
                            div()
                                .flex_1()
                                .truncate()
                                .text_size(type_scale::BODY)
                                .font_weight(FontWeight::NORMAL)
                                .child(label),
                        ),
                )
                .when_some(trailing, ParentElement::child)
                .when(is_focused && keyboard, |d| d.focus_ring_style(window, cx))
        };
        v_flex()
            .id("sidebar-nav")
            .test_support()
            .role(Role::Tree)
            .aria_label(l10n::tr("action.sidebar"))
            .track_focus(&self.focus)
            .on_key_down(cx.listener(move |view, ev: &KeyDownEvent, window, cx| {
                view.sidebar_key_down(&pages, ev, window, cx);
            }))
            .size_full()
            .bg(cx.theme().sidebar)
            .child(
                h_flex()
                    .items_center()
                    .justify_between()
                    .h(px(44.))
                    .flex_shrink_0()
                    .px(px(10.))
                    .child(
                        div()
                            .truncate()
                            .text_size(type_scale::CONTROL)
                            .font_semibold()
                            .text_color(cx.theme().muted_foreground)
                            .child(l10n::tr("sidebar.projects"))
                            .flex_1(),
                    )
                    .child(
                        ui::icon_button(
                            "sort-projects",
                            IconName::ArrowUpDown,
                            l10n::tr("sidebar.sort"),
                        )
                        .small()
                        .dropdown_menu(move |mut menu, _, _| {
                            for (mode, label) in [
                                (ProjectSort::Added, "sidebar.sort.added"),
                                (ProjectSort::Name, "sidebar.sort.name"),
                                (ProjectSort::Recent, "sidebar.sort.recent"),
                            ] {
                                menu = menu.item(
                                    PopupMenuItem::new(l10n::tr(label))
                                        .checked(current_sort == mode)
                                        .on_click(ui::ws_click(&sort_ws, move |w, cx| {
                                            w.store.data_mut().project_sort = mode;
                                            w.save_preferences();
                                            cx.notify();
                                        })),
                                );
                            }
                            menu
                        }),
                    )
                    .child(
                        div().id("add-project-control").test_support().child(
                            ui::icon_button(
                                "sidebar-add-project",
                                IconName::Plus,
                                l10n::tr("action.addProjectEllipsis"),
                            )
                            .small()
                            .on_click(move |_, _, cx| {
                                Workspace::choose_path(&add_ws, true, cx, Workspace::add_project);
                            }),
                        ),
                    ),
            )
            .child(
                v_flex()
                    .id("sidebar-project-list")
                    .flex_1()
                    .min_h(px(0.))
                    .px(px(9.))
                    .py(px(2.))
                    .gap(px(2.))
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .when(projects.is_empty(), |d| {
                        d.child(
                            ui::caption(l10n::tr("project.empty.add"), cx)
                                .px(px(8.))
                                .py(px(6.)),
                        )
                    })
                    .children(projects.into_iter().map(|proj| {
                        let id = proj.entry.id;
                        let path = proj.entry.path.clone();
                        let ws_menu = ws_entity.clone();
                        row(
                            SharedString::from(format!("project-{id}")).into(),
                            IconName::FolderOpen,
                            proj.entry.name.clone(),
                            Page::Project(id),
                        )
                        .context_menu(move |menu, _, _| {
                            let path_reveal = path.clone();
                            let ws_reloc = ws_menu.clone();
                            menu.item(
                                PopupMenuItem::new(l10n::tr("action.revealProjectInFinder"))
                                    .on_click(move |_, _, cx| cx.reveal_path(&path_reveal)),
                            )
                            .item(
                                PopupMenuItem::new(l10n::tr("action.locateFolderEllipsis"))
                                    .disabled(busy)
                                    .on_click(move |_, _, cx| {
                                        Workspace::choose_path(
                                            &ws_reloc,
                                            true,
                                            cx,
                                            move |w, folder, cx| {
                                                w.relocate_project(id, &folder, cx);
                                            },
                                        );
                                    }),
                            )
                            .item(ui::menu_item(
                                l10n::tr("action.cleanProjectCache"),
                                busy,
                                &ws_menu,
                                move |w, cx| w.clean_project_cache(id, cx),
                            ))
                            .separator()
                            .item(
                                ui::menu_item(
                                    l10n::tr("action.removeProjectFromSidebar"),
                                    busy,
                                    &ws_menu,
                                    move |w, cx| w.remove_project(id, cx),
                                )
                                .danger(),
                            )
                        })
                    }))
                    .vertical_scrollbar(&self.scroll),
            )
            .children(sections.into_iter().map(|(items, horizontal, vertical)| {
                v_flex()
                    .flex_shrink_0()
                    .child(Separator::horizontal())
                    .child(
                        v_flex()
                            .px(px(horizontal))
                            .py(px(vertical))
                            .gap(px(2.))
                            .children(items.iter().map(|(id, icon, label, page)| {
                                row((*id).into(), *icon, l10n::tr(label), page.clone())
                            })),
                    )
            }))
    }
}

impl WorkspaceView {
    fn activate_sidebar_page(
        &mut self,
        page: Page,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        self.sidebar.focus.focus(window, cx);
        self.sidebar.cursor = Some(page.clone());
        self.workspace.update(cx, |w, cx| w.navigate(page, cx));
    }

    fn sidebar_key_down(
        &mut self,
        pages: &[Page],
        ev: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        if !self.sidebar.focus.is_focused(window)
            || ev.keystroke.modifiers.modified()
            || window.default_prevented()
        {
            return;
        }
        let current = self
            .sidebar
            .cursor
            .as_ref()
            .unwrap_or_else(|| &self.workspace.read(cx).active_page);
        let Some(pos) = pages.iter().position(|page| page == current) else {
            return;
        };
        let next = match ev.keystroke.key.as_str() {
            "up" => pos.checked_sub(1).and_then(|i| pages.get(i)),
            "down" => pages.get(pos + 1),
            "home" => pages.first(),
            "end" => pages.last(),
            "enter" | "space" => {
                if !ev.is_held {
                    self.activate_sidebar_page(pages[pos].clone(), window, cx);
                }
                None
            }
            _ => return,
        };
        if let Some(page) = next {
            self.sidebar.cursor = Some(page.clone());
            cx.notify();
        }
        window.prevent_default();
        cx.stop_propagation();
    }
}
