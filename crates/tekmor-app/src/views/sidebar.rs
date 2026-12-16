use crate::preferences::{Page, ProjectSort};
use crate::theme::type_scale;
use crate::theme::{flat_section_header, icon, inline_status_dot};
use crate::ui;
use crate::workspace::Workspace;
use gpui_kit::assets::IconName;
use gpui_kit::component::menu::{ContextMenuExt as _, DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::separator::Separator;
use gpui_kit::component::{ActiveTheme, Sizable as _, StyledExt as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, ClickEvent, Div, ElementId, Entity, FocusHandle, FontWeight, IntoElement,
    KeyDownEvent, Stateful, TestSupportExt, Window, div, prelude::*, px, relative,
};
use tekmor_core::l10n;
use tekmor_core::updater::UpdateAvailability;

pub fn render_sidebar(
    ws: &Workspace,
    ws_entity: &Entity<Workspace>,
    focus_handle: &FocusHandle,
    scroll: &gpui_kit::ScrollHandle,
    recent: &[uuid::Uuid],
    cx: &App,
) -> impl IntoElement {
    let active = ws.active_page.clone();
    let prefs = ws.store.data();
    let current_sort = prefs.project_sort;
    let mut projects: Vec<_> = ws.projects.iter().collect();
    match current_sort {
        ProjectSort::Added => {}
        ProjectSort::Name => projects.sort_by_cached_key(|p| p.entry.name.to_lowercase()),
        ProjectSort::Recent => projects.sort_by_key(|p| {
            recent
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
    let mut nav_pages: Vec<Page> = projects.iter().map(|p| Page::Project(p.entry.id)).collect();
    nav_pages.extend([
        Page::Devices,
        Page::Flash,
        Page::Serial,
        Page::Toolchains,
        Page::Settings,
    ]);
    let nav_ws = ws_entity.clone();

    v_flex()
        .id("sidebar-nav")
        .track_focus(focus_handle)
        .focus_visible({
            let ring = cx.theme().ring;
            move |style| style.border_1().border_color(ring)
        })
        .on_key_down({
            let focus = focus_handle.clone();
            let scroll = scroll.clone();
            move |ev: &KeyDownEvent, window, cx| {
                if !focus.is_focused(window) {
                    return;
                }
                let delta: isize = match ev.keystroke.key.as_str() {
                    "up" => -1,
                    "down" => 1,
                    _ => return,
                };
                if ev.keystroke.modifiers.modified() || nav_pages.is_empty() {
                    return;
                }
                let current = nav_ws.read(cx).active_page.clone();
                let pos = nav_pages.iter().position(|p| *p == current).unwrap_or(0) as isize;
                let next_idx = (pos + delta).rem_euclid(nav_pages.len() as isize) as usize;
                let target = nav_pages[next_idx].clone();
                if matches!(target, Page::Project(_)) {
                    scroll.scroll_to_item(next_idx);
                }
                nav_ws.update(cx, |w, cx| w.navigate(target, cx));
                cx.stop_propagation();
            }
        })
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
                .max_h(relative(0.58))
                .px(px(9.))
                .py(px(2.))
                .gap(px(2.))
                .overflow_y_scroll()
                .track_scroll(scroll)
                .when(projects.is_empty(), |d| {
                    d.child(
                        ui::caption(l10n::tr("project.empty.add"), cx)
                            .px(px(8.))
                            .py(px(6.)),
                    )
                })
                .children(projects.into_iter().map(|proj| {
                    let id = proj.entry.id;
                    let selected = active == Page::Project(id);
                    let path = proj.entry.path.clone();
                    let ws_menu = ws_entity.clone();
                    let row_uid = id.as_u128() as u64;
                    sidebar_row(
                        ("proj-row", row_uid),
                        IconName::FolderOpen,
                        proj.entry.name.clone(),
                        selected,
                        None,
                        cx,
                        ui::ws_click(ws_entity, move |w, cx| {
                            w.navigate(Page::Project(id), cx);
                        }),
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
                                        move |w, folder, cx| w.relocate_project(id, &folder, cx),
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
                .vertical_scrollbar(scroll),
        )
        .child(div().h(px(8.)).flex_shrink_0())
        .child(flat_section_header(
            l10n::tr("sidebar.section.hardwareAndEnv"),
            cx,
        ))
        .child(
            v_flex()
                .px(px(9.))
                .pb(px(8.))
                .gap(px(2.))
                .child(section_nav_row(
                    "nav-devices",
                    IconName::Usb,
                    l10n::tr("sidebar.devices"),
                    Page::Devices,
                    &active,
                    false,
                    ws_entity,
                    cx,
                ))
                .child(section_nav_row(
                    "nav-flash",
                    IconName::Upload,
                    l10n::tr("action.flashFirmware"),
                    Page::Flash,
                    &active,
                    false,
                    ws_entity,
                    cx,
                ))
                .child(section_nav_row(
                    "nav-monitor",
                    IconName::Cable,
                    l10n::tr("pane.serial"),
                    Page::Serial,
                    &active,
                    false,
                    ws_entity,
                    cx,
                )),
        )
        .child(div().flex_1())
        .child(Separator::horizontal())
        .child(
            v_flex()
                .gap(px(2.))
                .p(px(6.))
                .child(section_nav_row(
                    "nav-toolchains",
                    IconName::Package,
                    l10n::tr("sidebar.tools"),
                    Page::Toolchains,
                    &active,
                    false,
                    ws_entity,
                    cx,
                ))
                .child(section_nav_row(
                    "nav-settings",
                    IconName::Settings,
                    l10n::tr("sidebar.settings"),
                    Page::Settings,
                    &active,
                    has_update,
                    ws_entity,
                    cx,
                )),
        )
}

#[expect(clippy::too_many_arguments)]
fn section_nav_row(
    id: &'static str,
    icon_name: IconName,
    label: String,
    section: Page,
    active: &Page,
    show_dot: bool,
    ws: &Entity<Workspace>,
    cx: &App,
) -> impl IntoElement + use<> {
    let selected = *active == section;
    let trailing = show_dot.then(|| inline_status_dot(cx.theme().primary).into_any_element());
    sidebar_row(
        id,
        icon_name,
        label,
        selected,
        trailing,
        cx,
        ui::ws_click(ws, move |w, cx| w.navigate(section.clone(), cx)),
    )
    .test_support()
}

fn sidebar_row(
    id: impl Into<ElementId>,
    icon_name: IconName,
    label: String,
    selected: bool,
    trailing: Option<AnyElement>,
    cx: &App,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let project = matches!(icon_name, IconName::FolderOpen);
    let highlighted = selected && !project;
    h_flex()
        .id(id)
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
}
