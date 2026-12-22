use crate::theme::AppearanceMode;
use crate::theme::type_scale;
use crate::ui;
use crate::workspace::Workspace;
use gpui_kit::assets::IconName;
use gpui_kit::component::alert::Alert;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::dialog::{Cancel, DialogFooter};
use gpui_kit::component::input::{InputEvent, InputState, NumberInput};
use gpui_kit::component::progress::Progress;
use gpui_kit::component::select::{SearchableVec, Select, SelectEvent, SelectItem, SelectState};
use gpui_kit::component::separator::Separator;
use gpui_kit::component::switch::Switch;
use gpui_kit::component::tab::{Tab, TabBar};
use gpui_kit::component::{
    ActiveTheme, Disableable as _, IndexPath, Sizable as _, WindowExt as _, h_flex, v_flex,
};
use gpui_kit::{
    AnyElement, App, Context, Entity, FontWeight, IntoElement, Render, SharedString, Subscription,
    Window, div, prelude::*, px,
};
use tekmor_core::cli_support::{CliInstallStatus, SkillInstallStatus};
use tekmor_core::l10n::{self, AppLanguage};
use tekmor_core::updater::{UpdateAvailability, UpdateFailure, UpdateStatus};

const SETTINGS_MAX_WIDTH: f32 = 640.;
const MONO_FONT_MIN: f64 = 10.;
const MONO_FONT_MAX: f64 = 24.;
const TERMINAL_CONTRAST_MIN: f64 = 0.;
const TERMINAL_CONTRAST_MAX: f64 = 106.;
const LANGUAGES: [AppLanguage; 3] = [
    AppLanguage::System,
    AppLanguage::English,
    AppLanguage::ZhHans,
];

#[derive(Clone, Debug, PartialEq, Eq)]
struct LanguageOption {
    value: AppLanguage,
    label: SharedString,
}

impl SelectItem for LanguageOption {
    type Value = AppLanguage;

    fn title(&self) -> SharedString {
        self.label.clone()
    }

    fn value(&self) -> &Self::Value {
        &self.value
    }
}

const fn clamp_mono_px(mono: f32) -> i32 {
    mono.round()
        .clamp(MONO_FONT_MIN as f32, MONO_FONT_MAX as f32) as i32
}

fn language_options() -> Vec<LanguageOption> {
    LANGUAGES
        .into_iter()
        .map(|value| LanguageOption {
            value,
            label: match value {
                AppLanguage::System => l10n::tr("language.system").into(),
                AppLanguage::English => l10n::tr("English").into(),
                AppLanguage::ZhHans => l10n::tr("简体中文").into(),
            },
        })
        .collect()
}

fn language_index(lang: AppLanguage) -> IndexPath {
    IndexPath::new(LANGUAGES.iter().position(|&l| l == lang).unwrap_or(0))
}

pub struct SettingsView {
    ws: Entity<Workspace>,
    language_select: Entity<SelectState<SearchableVec<LanguageOption>>>,
    mono_font_input: Entity<InputState>,
    terminal_contrast_input: Entity<InputState>,
    synced_language: AppLanguage,
    synced_mono_font: i32,
    synced_terminal_contrast: i32,
    _subs: Vec<Subscription>,
}

impl SettingsView {
    pub fn new(ws: Entity<Workspace>, window: &mut Window, cx: &mut Context<'_, Self>) -> Self {
        let (initial_lang, initial_mono, initial_contrast) = {
            let data = ws.read(cx).store.data();
            (
                data.language,
                clamp_mono_px(data.console_font_size),
                data.terminal_minimum_contrast.round() as i32,
            )
        };

        let language_select = cx.new(|cx| {
            SelectState::new(
                SearchableVec::new(language_options()),
                Some(language_index(initial_lang)),
                window,
                cx,
            )
        });
        let mono_font_input = cx.new(|cx| {
            InputState::new(window, cx)
                .default_value(initial_mono.to_string())
                .step(1.0)
                .min(MONO_FONT_MIN)
                .max(MONO_FONT_MAX)
        });
        let terminal_contrast_input = cx.new(|cx| {
            InputState::new(window, cx)
                .default_value(initial_contrast.to_string())
                .step(1.0)
                .min(TERMINAL_CONTRAST_MIN)
                .max(TERMINAL_CONTRAST_MAX)
        });

        let sub_lang = cx.subscribe_in(
            &language_select,
            window,
            |this, _, event: &SelectEvent<SearchableVec<LanguageOption>>, window, cx| {
                if let SelectEvent::Confirm(Some(lang)) = event {
                    let lang = *lang;
                    this.ws.update(cx, |ws, cx| ws.set_language(lang, cx));
                    this.sync_from_workspace(window, cx);
                }
            },
        );
        let sub_mono = cx.subscribe_in(
            &mono_font_input,
            window,
            |this, input, event: &InputEvent, _, cx| {
                if matches!(event, InputEvent::Change)
                    && let Ok(parsed) = input.read(cx).value().trim().parse::<f32>()
                {
                    let clamped_px = clamp_mono_px(parsed);
                    let clamped = clamped_px as f32;
                    let current = this.ws.read(cx).store.data().console_font_size;
                    if (current - clamped).abs() >= 0.5 {
                        this.synced_mono_font = clamped_px;
                        this.ws.update(cx, |ws, cx| {
                            ws.store.data_mut().console_font_size = clamped;
                            ws.store.data_mut().terminal_font_size = clamped;
                            ws.save_preferences();
                            cx.notify();
                        });
                    }
                }
            },
        );
        let sub_terminal_contrast = cx.subscribe_in(
            &terminal_contrast_input,
            window,
            |this, input, event: &InputEvent, _, cx| {
                if matches!(event, InputEvent::Change)
                    && let Ok(parsed) = input.read(cx).value().trim().parse::<f32>()
                    && parsed.is_finite()
                {
                    let clamped = parsed
                        .clamp(TERMINAL_CONTRAST_MIN as f32, TERMINAL_CONTRAST_MAX as f32)
                        .round();
                    let current = this.ws.read(cx).store.data().terminal_minimum_contrast;
                    if (current - clamped).abs() >= 0.5 {
                        this.synced_terminal_contrast = clamped.round() as i32;
                        this.ws.update(cx, |ws, cx| {
                            ws.store.data_mut().terminal_minimum_contrast = clamped;
                            ws.save_preferences();
                            cx.notify();
                        });
                    }
                }
            },
        );
        let sub_ws = cx.observe_in(&ws, window, |this, ws, window, cx| {
            if ws.read(cx).active_page == crate::preferences::Page::Settings {
                this.sync_from_workspace(window, cx);
                cx.notify();
            }
        });

        Self {
            ws,
            language_select,
            mono_font_input,
            terminal_contrast_input,
            synced_language: initial_lang,
            synced_mono_font: initial_mono,
            synced_terminal_contrast: initial_contrast,
            _subs: vec![sub_lang, sub_mono, sub_terminal_contrast, sub_ws],
        }
    }

    fn sync_from_workspace(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        let (lang, mono_px, terminal_contrast) = {
            let data = self.ws.read(cx).store.data();
            (
                data.language,
                clamp_mono_px(data.console_font_size),
                data.terminal_minimum_contrast.round() as i32,
            )
        };
        if self.synced_language != lang {
            self.synced_language = lang;
            self.language_select.update(cx, |select, cx| {
                select.set_items(SearchableVec::new(language_options()), window, cx);
                select.set_selected_index(Some(language_index(lang)), window, cx);
            });
        }
        if self.synced_mono_font != mono_px {
            self.synced_mono_font = mono_px;
            self.mono_font_input.update(cx, |input, cx| {
                input.set_value(mono_px.to_string(), window, cx);
            });
        }
        if self.synced_terminal_contrast != terminal_contrast {
            self.synced_terminal_contrast = terminal_contrast;
            self.terminal_contrast_input.update(cx, |input, cx| {
                input.set_value(terminal_contrast.to_string(), window, cx);
            });
        }
    }
}

impl Render for SettingsView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<'_, Self>) -> impl IntoElement {
        let ws = self.ws.read(cx);
        let ws_entity = self.ws.clone();
        let data = ws.store.data();
        let current_scale = data.text_scale;
        let appearance_idx = AppearanceMode::ALL
            .iter()
            .position(|&m| m == data.appearance)
            .unwrap_or(0);

        let appearance_control = TabBar::new("settings-appearance-seg")
            .segmented()
            .small()
            .selected_index(appearance_idx)
            .children(AppearanceMode::ALL.iter().map(|&mode| {
                let label = match mode {
                    AppearanceMode::System => l10n::tr("appearance.system"),
                    AppearanceMode::Light => l10n::tr("appearance.light"),
                    AppearanceMode::Dark => l10n::tr("appearance.dark"),
                };
                Tab::new().label(label)
            }))
            .on_click({
                let owner = ws_entity.clone();
                move |&idx, window, cx| {
                    if let Some(&mode) = AppearanceMode::ALL.get(idx) {
                        owner.update(cx, |ws, cx| ws.set_appearance(mode, window, cx));
                    }
                }
            });

        let language_control = Select::new(&self.language_select)
            .small()
            .w(px(168.))
            .accessibility_label(l10n::tr("settings.language"));

        let scale_control =
            h_flex()
                .gap(px(6.))
                .children([0.9f32, 1.0, 1.1, 1.2].iter().enumerate().map(|(i, &s)| {
                    ui::choice_button(
                        ("scale", i),
                        (current_scale - s).abs() < 0.02,
                        format!("{:.0}%", s * 100.0),
                    )
                    .on_click(ui::ws_click_win(
                        &ws_entity,
                        move |ws, w, cx| {
                            ws.set_text_scale(s, w, cx);
                        },
                    ))
                }));

        let mono_font_control = NumberInput::new(&self.mono_font_input)
            .small()
            .w(px(108.))
            .suffix(ui::caption("px", cx))
            .accessibility_label(l10n::tr("settings.consoleFontSize"));

        let terminal_contrast_control = NumberInput::new(&self.terminal_contrast_input)
            .small()
            .w(px(108.))
            .suffix(ui::caption("Lc", cx))
            .accessibility_label(l10n::tr("settings.terminalMinimumContrast"));

        let terminal_path_control = Switch::new("terminal-managed-path")
            .small()
            .checked(data.terminal_managed_path)
            .accessibility_label(l10n::tr("settings.terminalManagedPATH"))
            .on_change({
                let owner = ws_entity.clone();
                move |on, _, cx| {
                    owner.update(cx, |w, cx| {
                        w.store.data_mut().terminal_managed_path = *on;
                        w.save_preferences();
                        cx.notify();
                    });
                }
            });

        let auto_update_control = Switch::new("auto-update-switch")
            .small()
            .checked(data.auto_check_updates)
            .accessibility_label(l10n::tr("settings.updates.automatic"))
            .on_change({
                let owner = ws_entity.clone();
                move |on, _, cx| {
                    owner.update(cx, |ws, cx| {
                        ws.store.data_mut().auto_check_updates = *on;
                        ws.updater.automatically_checks = *on;
                        ws.save_preferences();
                        cx.notify();
                    });
                }
            });

        let check_updates_btn = Button::new("check-updates-btn")
            .outline()
            .small()
            .disabled(!ws.updater.can_check())
            .label(l10n::tr("settings.updates.check"))
            .on_click(ui::ws_click(&ws_entity, Workspace::check_for_updates));

        let clean_build_caches_btn = Button::new("clean-all-build-caches-btn")
            .danger()
            .small()
            .disabled(ws.busy())
            .label(l10n::tr("settings.buildCache.clear"))
            .on_click(ui::ws_click(&ws_entity, Workspace::clean_all_build_caches));

        let cli_status = ws.cli_status.as_ref();
        let skill_status = ws.skill_status.as_ref();
        #[cfg(target_os = "macos")]
        let cli_action = ws.cli_action;
        #[cfg(target_os = "macos")]
        let cli_busy = cli_action != crate::workspace::CliActionState::Idle;
        let skill_note = match skill_status {
            None => None,
            Some(Err(err)) => Some(err.to_string()),
            Some(Ok(SkillInstallStatus::Installed { dir })) => Some(l10n::tr_args(
                "settings.cli.skillSuffixInstalled",
                &[&dir.display().to_string()],
            )),
            Some(Ok(SkillInstallStatus::NotInstalled { dir })) => Some(l10n::tr_args(
                "settings.cli.skillSuffixMissing",
                &[&dir.display().to_string()],
            )),
            Some(Ok(SkillInstallStatus::Outdated { dir })) => Some(l10n::tr_args(
                "settings.cli.skillSuffixOutdated",
                &[&dir.display().to_string()],
            )),
        };
        let mut cli_subtitle = match cli_status {
            None => l10n::tr("settings.cli.checking"),
            Some(CliInstallStatus::Installed { path, .. }) => {
                l10n::tr_args("settings.cli.installedAt", &[&path.display().to_string()])
            }
            Some(CliInstallStatus::NotInstalled { .. }) => l10n::tr("settings.cli.notInstalled"),
            Some(CliInstallStatus::Outdated { current_target, .. }) => {
                let target = current_target.as_ref().map_or_else(
                    || l10n::tr("settings.cli.unknownTarget"),
                    |p| p.display().to_string(),
                );
                l10n::tr_args("settings.cli.outdated", &[&target])
            }
            Some(CliInstallStatus::Occupied { path, is_dir }) => {
                let key = if *is_dir {
                    "settings.cli.occupiedDir"
                } else {
                    "settings.cli.occupiedFile"
                };
                l10n::tr_args(key, &[&path.display().to_string()])
            }
            Some(CliInstallStatus::BundledNotFound) => l10n::tr("settings.cli.bundledMissing"),
        };
        if let Some(note) = skill_note
            && matches!(
                cli_status,
                Some(
                    CliInstallStatus::Installed { .. }
                        | CliInstallStatus::Outdated { .. }
                        | CliInstallStatus::NotInstalled { .. }
                )
            )
            && !(matches!(cli_status, Some(CliInstallStatus::NotInstalled { .. }))
                && matches!(
                    skill_status,
                    Some(Ok(SkillInstallStatus::NotInstalled { .. }))
                ))
        {
            cli_subtitle.push('\n');
            cli_subtitle.push_str(&note);
        }
        #[cfg(target_os = "macos")]
        let outdated_skill_dir = match skill_status {
            Some(Ok(SkillInstallStatus::Outdated { dir })) => Some(dir.clone()),
            _ => None,
        };
        #[cfg(target_os = "macos")]
        let skill_needs_sync = matches!(
            skill_status,
            Some(Ok(
                SkillInstallStatus::NotInstalled { .. } | SkillInstallStatus::Outdated { .. }
            ))
        );
        #[cfg(target_os = "macos")]
        let skill_is_present = matches!(
            skill_status,
            Some(Ok(
                SkillInstallStatus::Installed { .. } | SkillInstallStatus::Outdated { .. }
            ))
        );
        #[cfg(target_os = "macos")]
        let make_cli_btn = |btn_id: &'static str, label_key: &'static str| {
            let is_installing = cli_action == crate::workspace::CliActionState::Installing;
            let label = if is_installing {
                l10n::tr("settings.cli.installing")
            } else {
                l10n::tr(label_key)
            };
            let confirm_dir = outdated_skill_dir.clone();
            let owner = ws_entity.clone();
            Button::new(btn_id)
                .outline()
                .small()
                .loading(is_installing)
                .disabled(cli_busy)
                .label(label)
                .on_click(move |_, window, cx| {
                    if let Some(ref dir) = confirm_dir {
                        open_skill_overwrite_dialog(dir, &owner, window, cx);
                    } else {
                        owner.update(cx, Workspace::install_cli_command);
                    }
                })
                .into_any_element()
        };
        #[cfg(target_os = "macos")]
        let skill_dir_display = match skill_status {
            Some(Ok(
                SkillInstallStatus::Installed { dir }
                | SkillInstallStatus::NotInstalled { dir }
                | SkillInstallStatus::Outdated { dir },
            )) => dir.display().to_string(),
            _ => tekmor_core::cli_support::skill_target_dir(
                tekmor_core::cli_support::SkillTarget::Agents,
            )
            .map_or_else(|_| String::new(), |dir| dir.display().to_string()),
        };
        #[cfg(target_os = "macos")]
        let make_uninstall_btn = |link_path: std::path::PathBuf| {
            let is_uninstalling = cli_action == crate::workspace::CliActionState::Uninstalling;
            let label = if is_uninstalling {
                l10n::tr("settings.cli.uninstalling")
            } else {
                l10n::tr("settings.cli.uninstall")
            };
            let skill_dir = skill_dir_display.clone();
            let owner = ws_entity.clone();
            Button::new("uninstall-cli-btn")
                .outline()
                .small()
                .loading(is_uninstalling)
                .disabled(cli_busy)
                .label(label)
                .on_click(move |_, window, cx| {
                    open_cli_uninstall_dialog(&link_path, &skill_dir, &owner, window, cx);
                })
        };
        let cli_control: Option<AnyElement> = match cli_status {
            #[cfg(target_os = "macos")]
            Some(CliInstallStatus::Installed { path, .. }) if skill_needs_sync => Some(
                h_flex()
                    .items_center()
                    .gap(px(6.))
                    .child(make_cli_btn("update-cli-btn", "settings.cli.reinstall"))
                    .child(make_uninstall_btn(path.clone()))
                    .into_any_element(),
            ),
            Some(CliInstallStatus::Installed { path, .. }) => {
                let reveal_path = path.clone();
                let mut row = h_flex()
                    .items_center()
                    .gap(px(6.))
                    .child(ui::caption(l10n::tr("settings.cli.installedBadge"), cx))
                    .child(
                        ui::icon_button(
                            "reveal-cli-btn",
                            IconName::ExternalLink,
                            l10n::tr("settings.cli.reveal"),
                        )
                        .small()
                        .on_click(move |_, _, cx| cx.reveal_path(&reveal_path)),
                    );
                #[cfg(target_os = "macos")]
                {
                    row = row.child(make_uninstall_btn(path.clone()));
                }
                Some(row.into_any_element())
            }
            Some(CliInstallStatus::Occupied { path, .. }) => {
                let reveal_path = path.clone();
                Some(
                    ui::icon_button(
                        "reveal-cli-btn",
                        IconName::ExternalLink,
                        l10n::tr("settings.cli.reveal"),
                    )
                    .small()
                    .on_click(move |_, _, cx| cx.reveal_path(&reveal_path))
                    .into_any_element(),
                )
            }
            #[cfg(target_os = "macos")]
            Some(CliInstallStatus::NotInstalled { .. }) if skill_is_present => Some(
                h_flex()
                    .items_center()
                    .gap(px(6.))
                    .child(make_cli_btn("install-cli-btn", "settings.cli.install"))
                    .child(make_uninstall_btn(std::path::PathBuf::from(
                        tekmor_core::cli_support::MACOS_CLI_LINK_PATH,
                    )))
                    .into_any_element(),
            ),
            #[cfg(target_os = "macos")]
            Some(CliInstallStatus::NotInstalled { .. }) => {
                Some(make_cli_btn("install-cli-btn", "settings.cli.install"))
            }
            #[cfg(target_os = "macos")]
            Some(CliInstallStatus::Outdated { .. }) => {
                Some(make_cli_btn("update-cli-btn", "settings.cli.reinstall"))
            }
            _ => None,
        };

        let body = ui::page_scroll("settings-scroll", SETTINGS_MAX_WIDTH, 22., cx, |d| {
            d.child(ui::page_header(l10n::tr("settings.tab.general"), None, cx))
                .child(ui::section_group(
                    "settings-group-appearance",
                    l10n::tr("settings.section.appearanceAndLanguage"),
                    vec![
                        setting_row(
                            l10n::tr("settings.appearance"),
                            None,
                            appearance_control,
                            cx,
                        ),
                        setting_row(
                            l10n::tr("settings.language"),
                            Some(l10n::tr("settings.language.systemNote")),
                            language_control,
                            cx,
                        ),
                        setting_row(
                            l10n::tr("settings.workbenchTextSize"),
                            Some(format!("{:.0}%", current_scale * 100.0)),
                            scale_control,
                            cx,
                        ),
                    ],
                    cx,
                ))
                .child(ui::section_group(
                    "settings-group-console",
                    l10n::tr("settings.section.console"),
                    vec![
                        setting_row(
                            l10n::tr("settings.consoleFontSize"),
                            None,
                            mono_font_control,
                            cx,
                        ),
                        setting_row(
                            l10n::tr("settings.terminalMinimumContrast"),
                            Some(l10n::tr("settings.terminalMinimumContrastHelp")),
                            terminal_contrast_control,
                            cx,
                        ),
                        setting_row(
                            l10n::tr("settings.terminalManagedPATH"),
                            Some(l10n::tr("settings.terminalManagedPATHHelp")),
                            terminal_path_control,
                            cx,
                        ),
                    ],
                    cx,
                ))
                .child(ui::section_group(
                    "settings-group-build-cache",
                    l10n::tr("settings.section.buildCache"),
                    vec![setting_row(
                        l10n::tr("settings.buildCache.title"),
                        Some(l10n::tr("settings.buildCache.description")),
                        clean_build_caches_btn,
                        cx,
                    )],
                    cx,
                ))
                .child(ui::section_group(
                    "settings-group-cli",
                    l10n::tr("settings.section.cliAndSkill"),
                    vec![setting_row_optional(
                        l10n::tr("settings.cli.title"),
                        Some(cli_subtitle),
                        cli_control,
                        cx,
                    )],
                    cx,
                ))
                .child(ui::section_group(
                    "settings-group-updates",
                    l10n::tr("settings.updates.title"),
                    vec![
                        setting_row(
                            l10n::tr("settings.updates.automatic"),
                            None,
                            auto_update_control,
                            cx,
                        ),
                        setting_row(
                            l10n::tr_args("Tekmor %@", &[env!("CARGO_PKG_VERSION")]),
                            Some(l10n::tr("settings.about.subtitle")),
                            check_updates_btn,
                            cx,
                        ),
                    ],
                    cx,
                ))
                .child(render_update_status(ws, &ws_entity, cx))
        });
        ui::page(l10n::tr("sidebar.settings"), div(), body, cx)
    }
}

#[cfg(target_os = "macos")]
struct ConfirmDialogSpec {
    title: String,
    body: String,
    cancel_id: &'static str,
    confirm_id: &'static str,
    confirm_label: String,
}

#[cfg(target_os = "macos")]
fn open_destructive_confirm_dialog(
    spec: ConfirmDialogSpec,
    on_confirm: impl Fn(&mut Workspace, &mut Context<'_, Workspace>) + 'static,
    ws_entity: &Entity<Workspace>,
    window: &mut Window,
    cx: &mut App,
) {
    let ws = ws_entity.clone();
    let on_confirm = std::rc::Rc::new(on_confirm);
    window.open_dialog(cx, move |dialog, window, cx| {
        let ws_confirm = ws.clone();
        let on_confirm = on_confirm.clone();
        dialog
            .title(spec.title.clone())
            .width(px(440.))
            .on_ok(|_, _, _| false)
            .child(
                v_flex()
                    .gap(px(10.))
                    .child(
                        div()
                            .text_size(type_scale::BODY)
                            .text_color(cx.theme().secondary_foreground)
                            .child(spec.body.clone()),
                    )
                    .child(Separator::horizontal()),
            )
            .footer(
                DialogFooter::new()
                    .child(
                        ui::dialog_button(spec.cancel_id, Cancel, window, cx)
                            .outline()
                            .small()
                            .label(l10n::tr("action.cancel")),
                    )
                    .child(
                        Button::new(spec.confirm_id)
                            .danger()
                            .small()
                            .label(spec.confirm_label.clone())
                            .on_click(move |_, window, cx| {
                                window.close_dialog(cx);
                                ws_confirm.update(cx, |ws, cx| on_confirm(ws, cx));
                            }),
                    ),
            )
    });
}

#[cfg(target_os = "macos")]
fn open_cli_uninstall_dialog(
    cli_path: &std::path::Path,
    skill_dir: &str,
    ws_entity: &Entity<Workspace>,
    window: &mut Window,
    cx: &mut App,
) {
    open_destructive_confirm_dialog(
        ConfirmDialogSpec {
            title: l10n::tr("settings.cli.confirmUninstallTitle"),
            body: l10n::tr_args(
                "settings.cli.confirmUninstallBody",
                &[&cli_path.display().to_string(), skill_dir],
            ),
            cancel_id: "cli-uninstall-cancel",
            confirm_id: "cli-uninstall-confirm",
            confirm_label: l10n::tr("settings.cli.confirmUninstallAction"),
        },
        Workspace::uninstall_cli_command,
        ws_entity,
        window,
        cx,
    );
}

#[cfg(target_os = "macos")]
fn open_skill_overwrite_dialog(
    dir: &std::path::Path,
    ws_entity: &Entity<Workspace>,
    window: &mut Window,
    cx: &mut App,
) {
    open_destructive_confirm_dialog(
        ConfirmDialogSpec {
            title: l10n::tr("settings.skill.confirmUpdateTitle"),
            body: l10n::tr_args(
                "settings.skill.confirmUpdateBody",
                &[&dir.display().to_string()],
            ),
            cancel_id: "skill-update-cancel",
            confirm_id: "skill-update-confirm",
            confirm_label: l10n::tr("settings.skill.confirmUpdateAction"),
        },
        Workspace::install_cli_command,
        ws_entity,
        window,
        cx,
    );
}

fn setting_row(
    title: impl Into<SharedString>,
    subtitle: Option<String>,
    control: impl IntoElement,
    cx: &App,
) -> AnyElement {
    setting_row_optional(title, subtitle, Some(control.into_any_element()), cx)
}

fn setting_row_optional(
    title: impl Into<SharedString>,
    subtitle: Option<String>,
    control: Option<AnyElement>,
    cx: &App,
) -> AnyElement {
    h_flex()
        .items_center()
        .justify_between()
        .gap(px(20.))
        .min_h(px(37.))
        .py(px(7.))
        .child(
            v_flex()
                .flex_1()
                .min_w(px(0.))
                .gap(px(2.))
                .child(
                    div()
                        .text_size(type_scale::BODY)
                        .font_weight(FontWeight::NORMAL)
                        .text_color(cx.theme().foreground)
                        .child(title.into()),
                )
                .when_some(subtitle, |d, sub| d.child(ui::caption(sub, cx))),
        )
        .when_some(control, |d, ctrl| {
            d.child(div().flex_shrink_0().child(ctrl))
        })
        .into_any_element()
}

fn update_failure_message(failure: UpdateFailure) -> String {
    l10n::tr(match failure {
        UpdateFailure::Cancelled => "status.cancelled",
        UpdateFailure::Configuration => "settings.updates.error.configuration",
        UpdateFailure::Check => "settings.updates.error.check",
        UpdateFailure::Incompatible => "settings.updates.error.incompatible",
        UpdateFailure::Verification => "settings.updates.error.verification",
        UpdateFailure::Location => "settings.updates.error.location",
        UpdateFailure::Installation => "settings.updates.error.installation",
    })
}

fn render_update_status(ws: &Workspace, ws_entity: &Entity<Workspace>, cx: &App) -> AnyElement {
    let alert = match (&ws.updater.status, &ws.updater.availability) {
        (UpdateStatus::Unavailable, _) => Alert::info(
            "update-status-unavailable",
            l10n::tr("settings.updates.unavailable"),
        ),
        (UpdateStatus::Checking, _) => Alert::info(
            "update-status-checking",
            l10n::tr("settings.updates.checking"),
        ),
        (UpdateStatus::Verifying, _) => Alert::info(
            "update-status-verifying",
            l10n::tr("settings.updates.verifying"),
        ),
        (UpdateStatus::Installing, _) => Alert::info(
            "update-status-installing",
            l10n::tr("settings.updates.installing"),
        ),
        (UpdateStatus::Failed(failure), _) => {
            Alert::error("update-status-failed", update_failure_message(*failure))
        }
        (UpdateStatus::Idle, Some(UpdateAvailability::UpToDate)) => Alert::success(
            "update-status-current",
            l10n::tr_args("settings.updates.current", &[&ws.updater.current_version]),
        ),
        (UpdateStatus::Idle, Some(UpdateAvailability::Announcement { version, url })) => {
            let base = l10n::tr_args("settings.updates.announcement", &[version]);
            let msg = match url {
                Some(u) => format!("{base} — {u}"),
                None => base,
            };
            Alert::info("update-status-announcement", msg)
        }
        (UpdateStatus::Downloading { received, expected }, _) => {
            let frac = expected
                .filter(|&e| e > 0)
                .map(|e| (*received as f32 / e as f32).min(1.0));
            return v_flex()
                .gap(px(8.))
                .child(
                    h_flex()
                        .items_center()
                        .gap(px(8.))
                        .child(
                            div().flex_1().child(
                                Alert::info(
                                    "update-status-downloading",
                                    l10n::tr("settings.updates.downloading"),
                                )
                                .small(),
                            ),
                        )
                        .child(
                            Button::new("cancel-download-btn")
                                .outline()
                                .small()
                                .label(l10n::tr("settings.updates.cancel"))
                                .on_click(ui::ws_click(
                                    ws_entity,
                                    Workspace::cancel_update_download,
                                )),
                        ),
                )
                .child(
                    Progress::new("update-dl-progress")
                        .loading(frac.is_none())
                        .value(frac.unwrap_or(0.) * 100.)
                        .xsmall()
                        .accessibility_label(l10n::tr("settings.updates.downloading")),
                )
                .into_any_element();
        }
        (UpdateStatus::WaitingToRestart, _) => {
            let ready = ws.updater.can_restart() && !ws.busy();
            let restart = ws.updater.staged_package.is_some().then(|| {
                Button::new("launch-installer-btn")
                    .primary()
                    .small()
                    .disabled(!ready)
                    .label(l10n::tr("settings.updates.restart"))
                    .on_click(ui::ws_click(ws_entity, Workspace::launch_update))
                    .into_any_element()
            });
            return ui::action_banner(
                cx.theme().success,
                cx.theme().green_light,
                div()
                    .text_size(type_scale::BODY)
                    .child(l10n::tr("settings.updates.readyToRestart")),
                restart,
                cx,
            )
            .into_any_element();
        }
        (UpdateStatus::Idle, Some(UpdateAvailability::Downloadable { version, artifact })) => {
            let ver = version.clone();
            let art = artifact.clone();
            let ver_skip = version.clone();
            let btns = h_flex()
                .gap(px(8.))
                .child(
                    Button::new("install-update-btn")
                        .primary()
                        .small()
                        .label(l10n::tr("settings.updates.install"))
                        .on_click(ui::ws_click(ws_entity, move |w, cx| {
                            w.download_and_stage_update(ver.clone(), art.clone(), cx);
                        })),
                )
                .child(
                    Button::new("skip-update-btn")
                        .outline()
                        .small()
                        .label(l10n::tr("settings.updates.skip"))
                        .on_click(ui::ws_click(ws_entity, move |w, cx| {
                            w.store.data_mut().skipped_update_version = Some(ver_skip.clone());
                            w.updater.availability = None;
                            w.save_preferences();
                            cx.notify();
                        })),
                )
                .into_any_element();
            return ui::action_banner(
                cx.theme().input,
                cx.theme().sidebar,
                div()
                    .text_size(type_scale::BODY)
                    .child(l10n::tr_args("settings.updates.available", &[version])),
                Some(btns),
                cx,
            )
            .into_any_element();
        }
        (UpdateStatus::Idle, None) => return div().into_any_element(),
    };
    alert.small().into_any_element()
}
