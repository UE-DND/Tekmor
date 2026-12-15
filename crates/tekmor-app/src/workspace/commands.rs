#![expect(
    clippy::derive_partial_eq_without_eq,
    reason = "gpui_kit::actions! derives PartialEq without Eq"
)]

use gpui_kit::{App, KeyBinding, Menu, MenuItem, actions};
use tekmor_core::l10n;

actions!(
    tekmor,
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
        Menu::new("Tekmor").items([
            MenuItem::action(l10n::tr("sidebar.settings"), OpenSettings),
            MenuItem::separator(),
            MenuItem::action(l10n::tr("action.quit"), QuitApp),
        ]),
        Menu::new(l10n::tr("menu.file")).items([
            MenuItem::action(l10n::tr("action.addProjectEllipsis"), OpenProject),
            MenuItem::separator(),
            MenuItem::action(l10n::tr("action.closeWindow"), CloseWindow),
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
            MenuItem::action(l10n::tr("action.sidebar"), ToggleSidebar),
            MenuItem::action(l10n::tr("action.inspector"), ToggleInspector),
            MenuItem::action(l10n::tr("action.splitConsole"), ToggleWorkbench),
            MenuItem::separator(),
            MenuItem::action(l10n::tr("action.searchActiveConsole"), FindInConsole),
            MenuItem::action(l10n::tr("action.findNext"), FindNextMatch),
            MenuItem::action(l10n::tr("action.findPrevious"), FindPrevMatch),
        ]),
    ]);
}
