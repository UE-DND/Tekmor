#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
#![forbid(unsafe_code)]

mod components;
mod preferences;
mod theme;
mod ui;
mod views;
mod workspace;

use gpui_kit::component::{ActiveTheme, TitleBar};
use gpui_kit::{
    AppContext, Bounds, Context, IntoElement, Render, Size, TaskExt, Window, WindowBounds,
    WindowOptions, div, point, prelude::*, px,
};
use ochetos_core::l10n;
use preferences::PreferencesStore;
use views::title_bar::TITLE_BAR_HEIGHT;
use views::workspace_view::WorkspaceView;

struct StartupError(String);

impl Render for StartupError {
    fn render(&mut self, _: &mut Window, cx: &mut Context<'_, Self>) -> impl IntoElement {
        div()
            .size_full()
            .p(px(24.))
            .flex()
            .flex_col()
            .gap(px(12.))
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .child(
                div()
                    .font_weight(gpui_kit::FontWeight::BOLD)
                    .child("Ochetos"),
            )
            .child(self.0.clone())
    }
}

fn load_settings() -> Result<PreferencesStore, String> {
    let path = PreferencesStore::default_file().map_err(|e| e.to_string())?;
    PreferencesStore::load_or_default(path.clone()).map_err(|e| {
        l10n::tr_args(
            "error.configLoad",
            &[&path.display().to_string(), &e.to_string()],
        )
    })
}

fn main() {
    #[cfg(target_os = "windows")]
    if let Some(code) = ochetos_core::cli_support::handle_installer_request() {
        std::process::exit(code);
    }
    let settings = load_settings();

    gpui_kit::application()
        .with_assets(theme::OchetosAssets)
        .run(move |cx| {
            gpui_kit::init(cx);
            workspace::commands::register_keybindings(cx);
            cx.on_window_closed(|cx, _| {
                if cx.windows().is_empty() {
                    cx.quit();
                }
            })
            .detach();
            let store = match settings {
                Ok(store) => store,
                Err(message) => {
                    eprintln!("{message}");
                    theme::apply_theme(theme::AppearanceMode::System, 1., None, cx);
                    gpui_kit::open_window(WindowOptions::default(), cx, |_, cx| {
                        cx.new(|_| StartupError(message))
                    })
                    .detach_and_log_err(cx);
                    return;
                }
            };
            l10n::set_language(store.data().language);
            theme::sync_component_locale(store.data().language);
            workspace::commands::register_menus(cx);
            theme::apply_theme(store.data().appearance, store.data().text_scale, None, cx);

            let mut options = TitleBar::window_options();
            options.window_bounds = Some(WindowBounds::Windowed(Bounds::centered(
                None,
                Size {
                    width: px(1120.),
                    height: px(720.),
                },
                cx,
            )));
            options.window_min_size = Some(gpui_kit::size(px(880.), px(560.)));
            if let Some(tb) = options.titlebar.as_mut() {
                tb.title = Some("Ochetos".into());
                let inset = ((TITLE_BAR_HEIGHT - 14.) / 2.).max(0.);
                tb.traffic_light_position = Some(point(px(inset.min(20.)), px(inset)));
            }
            gpui_kit::open_window(options, cx, |window, cx| {
                cx.new(|cx| WorkspaceView::new(store, window, cx))
            })
            .detach_and_log_err(cx);
        });
}

// Workspace initialization mutates process-wide localization state.
// Serialize headless Workspace tests so they do not race on active language.
#[cfg(test)]
fn lock_workspace_test() -> std::sync::MutexGuard<'static, ()> {
    static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    LOCK.lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    #[test]
    fn every_app_l10n_literal_key_exists_in_en_catalog() {
        fn scan_dir(dir: &std::path::Path, map: &serde_json::Map<String, serde_json::Value>) {
            for entry in std::fs::read_dir(dir).unwrap().flatten() {
                let p = entry.path();
                if p.is_dir() {
                    scan_dir(&p, map);
                } else if p.extension().is_some_and(|e| e == "rs") {
                    let src = std::fs::read_to_string(&p).unwrap();
                    for pat in ["l10n::tr(\"", "l10n::tr_args(\""] {
                        let mut rest = src.as_str();
                        while let Some(idx) = rest.find(pat) {
                            rest = &rest[idx + pat.len()..];
                            if let Some(end) = rest.find('"') {
                                let key = &rest[..end];
                                assert!(
                                    map.contains_key(key),
                                    "Missing localization key `{key}` referenced in {}",
                                    p.display()
                                );
                            }
                        }
                    }
                }
            }
        }

        let catalog: serde_json::Value =
            serde_json::from_str(include_str!("../../../assets/locales/en.json")).unwrap();
        let map = catalog.as_object().unwrap();

        scan_dir(std::path::Path::new("src"), map);
    }
}
