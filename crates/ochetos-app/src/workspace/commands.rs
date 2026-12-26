#![expect(
    clippy::derive_partial_eq_without_eq,
    reason = "gpui_kit::actions! derives PartialEq without Eq"
)]

use gpui_kit::component::input;
use gpui_kit::{App, KeyBinding, Menu, MenuItem, OsAction, actions};
use ochetos_core::l10n;

actions!(
    ochetos,
    [
        OpenProject,
        BuildProject,
        BuildAndFlash,
        ResetTarget,
        StopWorkflow,
        ToggleSerialMonitor,
        ToggleSidebar,
        ToggleInspector,
        ToggleWorkbench,
        FindInConsole,
        FindNextMatch,
        FindPrevMatch,
        ToggleSearchCaseSensitive,
        ToggleSearchWholeWord,
        ToggleSearchRegex,
        CloseFindBar,
        ClearActiveConsole,
        OpenSettings,
        MinimizeWindow,
        ZoomWindow,
        CloseWindow,
        QuitApp,
    ]
);

pub fn register_keybindings(cx: &mut App) {
    macro_rules! bind {
        ($($key:literal => $action:ident),* $(,)?) => {{
            #[cfg(target_os = "macos")]
            cx.bind_keys([$(KeyBinding::new(concat!("cmd-", $key), $action, None)),*]);
            #[cfg(target_os = "windows")]
            cx.bind_keys([$(KeyBinding::new(concat!("ctrl-", $key), $action, None)),*]);
        }};
    }
    #[cfg(target_os = "macos")]
    cx.bind_keys([
        KeyBinding::new("cmd-m", MinimizeWindow, None),
        KeyBinding::new("cmd-w", CloseWindow, None),
        KeyBinding::new("cmd-alt-c", ToggleSearchCaseSensitive, Some("FindBar")),
        KeyBinding::new("cmd-alt-w", ToggleSearchWholeWord, Some("FindBar")),
        KeyBinding::new("cmd-alt-r", ToggleSearchRegex, Some("FindBar")),
        KeyBinding::new("escape", CloseFindBar, Some("FindBar")),
    ]);
    #[cfg(target_os = "windows")]
    cx.bind_keys([
        KeyBinding::new("f3", FindNextMatch, None),
        KeyBinding::new("shift-f3", FindPrevMatch, None),
        KeyBinding::new("alt-c", ToggleSearchCaseSensitive, Some("FindBar")),
        KeyBinding::new("alt-w", ToggleSearchWholeWord, Some("FindBar")),
        KeyBinding::new("alt-r", ToggleSearchRegex, Some("FindBar")),
        KeyBinding::new("escape", CloseFindBar, Some("FindBar")),
    ]);
    bind!(
        "o" => OpenProject,
        "b" => BuildProject,
        "r" => BuildAndFlash,
        "shift-r" => ResetTarget,
        "." => StopWorkflow,
        "shift-s" => ToggleSerialMonitor,
        "shift-b" => ToggleSidebar,
        "alt-i" => ToggleInspector,
        "j" => ToggleWorkbench,
        "f" => FindInConsole,
        "g" => FindNextMatch,
        "shift-g" => FindPrevMatch,
        "k" => ClearActiveConsole,
        "," => OpenSettings,
        "q" => QuitApp,
    );
}

pub fn register_menus(cx: &App) {
    cx.set_menus([
        Menu::new("Ochetos").items([
            MenuItem::action(l10n::tr("menu.about"), OpenSettings),
            MenuItem::separator(),
            MenuItem::action(l10n::tr("menu.settings"), OpenSettings),
            #[cfg(target_os = "macos")]
            MenuItem::separator(),
            #[cfg(target_os = "macos")]
            MenuItem::os_submenu(
                l10n::tr("menu.services"),
                gpui_kit::SystemMenuType::Services,
            ),
            MenuItem::separator(),
            MenuItem::action(l10n::tr("action.quit"), QuitApp),
        ]),
        Menu::new(l10n::tr("menu.file")).items([
            MenuItem::action(l10n::tr("action.addProjectEllipsis"), OpenProject),
            MenuItem::separator(),
            MenuItem::action(l10n::tr("action.closeWindow"), CloseWindow),
        ]),
        Menu::new(l10n::tr("menu.edit")).items([
            MenuItem::os_action(l10n::tr("action.undo"), input::Undo, OsAction::Undo),
            MenuItem::os_action(l10n::tr("action.redo"), input::Redo, OsAction::Redo),
            MenuItem::separator(),
            MenuItem::os_action(l10n::tr("action.cut"), input::Cut, OsAction::Cut),
            MenuItem::os_action(l10n::tr("action.copy"), input::Copy, OsAction::Copy),
            MenuItem::os_action(l10n::tr("action.paste"), input::Paste, OsAction::Paste),
            MenuItem::os_action(
                l10n::tr("action.selectAll"),
                input::SelectAll,
                OsAction::SelectAll,
            ),
        ]),
        Menu::new(l10n::tr("menu.build")).items([
            MenuItem::action(l10n::tr("action.buildAndFlash"), BuildAndFlash),
            MenuItem::action(l10n::tr("action.build"), BuildProject),
            MenuItem::action(l10n::tr("action.resetTarget"), ResetTarget),
            MenuItem::separator(),
            MenuItem::action(l10n::tr("action.cancelTask"), StopWorkflow),
            MenuItem::action(l10n::tr("action.clearActiveConsole"), ClearActiveConsole),
        ]),
        Menu::new(l10n::tr("menu.view")).items([
            MenuItem::action(l10n::tr("menu.toggleSidebar"), ToggleSidebar),
            MenuItem::action(l10n::tr("menu.toggleInspector"), ToggleInspector),
            MenuItem::action(l10n::tr("action.splitConsole"), ToggleWorkbench),
            MenuItem::separator(),
            MenuItem::action(l10n::tr("action.searchActiveConsole"), FindInConsole),
            MenuItem::action(l10n::tr("action.findNext"), FindNextMatch),
            MenuItem::action(l10n::tr("action.findPrevious"), FindPrevMatch),
        ]),
        Menu::new(l10n::tr("menu.window")).items([
            MenuItem::action(l10n::tr("action.minimize"), MinimizeWindow),
            MenuItem::action(l10n::tr("action.zoom"), ZoomWindow),
            MenuItem::separator(),
            MenuItem::action(l10n::tr("action.closeWindow"), CloseWindow),
        ]),
    ]);
}
