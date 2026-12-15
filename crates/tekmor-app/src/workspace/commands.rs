#![expect(
    clippy::derive_partial_eq_without_eq,
    reason = "gpui_kit::actions! derives PartialEq without Eq"
)]

use gpui_kit::{App, KeyBinding, actions};

actions!(
    tekmor,
    [
        OpenProject,
        BuildProject,
        BuildAndFlash,
        ResetTarget,
        StopWorkflow,
        ToggleSerialMonitor,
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
