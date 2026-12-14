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
        ToggleSidebar,
        ToggleInspector,
        ToggleWorkbench,
        FindInConsole,
        FindNextMatch,
        FindPrevMatch,
        ClearActiveConsole,
        OpenSettings,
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
    bind!(
        "o" => OpenProject,
        "b" => BuildProject,
        "r" => BuildAndFlash,
        "shift-r" => ResetTarget,
        "." => StopWorkflow,
        "shift-s" => ToggleSerialMonitor,
        "0" => ToggleSidebar,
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
