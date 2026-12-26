use crate::theme::AppearanceMode;
use crate::theme::type_scale;
use crate::ui;
use crate::workspace::{CliTask, Workspace};
use gpui_kit::assets::IconName;
use gpui_kit::component::alert::Alert;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{InputEvent, InputState, NumberInput};
use gpui_kit::component::progress::Progress;
use gpui_kit::component::select::{SearchableVec, Select, SelectEvent, SelectItem, SelectState};
use gpui_kit::component::switch::Switch;
use gpui_kit::component::tab::{Tab, TabBar};
use gpui_kit::component::{ActiveTheme, Disableable as _, IndexPath, Sizable as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, Context, Entity, FontWeight, IntoElement, Render, SharedString, Subscription,
    Window, div, prelude::*, px,
};
use ochetos_core::cli_support::{CliAction, CliInstallStatus, SkillInstallStatus};
use ochetos_core::l10n::{self, AppLanguage};
use ochetos_core::updater::{UpdateAvailability, UpdateFailure, UpdateStatus};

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
                    vec![
                        render_cli_row(ws, &ws_entity, cx),
                        render_skill_row(ws, &ws_entity, cx),
                    ],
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
                            l10n::tr_args("Ochetos %@", &[env!("CARGO_PKG_VERSION")]),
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

fn cli_button(
    ws: &Workspace,
    owner: &Entity<Workspace>,
    action: CliAction,
    label: &str,
    confirm: Option<ui::DestructiveConfirmSpec>,
) -> Button {
    let (id, title) = match action {
        CliAction::InstallCli => ("install-cli-btn", "settings.cli.title"),
        CliAction::RemoveCli { .. } => ("uninstall-cli-btn", "settings.cli.title"),
        CliAction::InstallSkill { .. } => ("install-skill-btn", "settings.skill.title"),
        CliAction::RemoveSkill { .. } => ("uninstall-skill-btn", "settings.skill.title"),
    };
    let owner = owner.clone();
    let task = CliTask::Change(action);
    let label = l10n::tr(label);
    Button::new(id)
        .small()
        .outline()
        .accessibility_label(format!("{} {}", l10n::tr(title), label))
        .label(label)
        .disabled(ws.cli_task.is_some() || matches!(ws.updater.status, UpdateStatus::Installing))
        .loading(ws.cli_task.as_ref() == Some(&task))
        .on_click(move |_, window, cx| {
            let task = task.clone();
            if let Some(spec) = &confirm {
                open_destructive_confirm_dialog(
                    spec.clone(),
                    move |w, cx| w.run_cli_task(task.clone(), cx),
                    &owner,
                    window,
                    cx,
                );
            } else {
                owner.update(cx, |w, cx| w.run_cli_task(task, cx));
            }
        })
}

fn retry_check(ws: &Workspace, owner: &Entity<Workspace>, id: &'static str) -> AnyElement {
    let owner = owner.clone();
    Button::new(id)
        .small()
        .outline()
        .label(l10n::tr("settings.cli.retry"))
        .disabled(ws.cli_task.is_some() || matches!(ws.updater.status, UpdateStatus::Installing))
        .on_click(move |_, _, cx| {
            owner.update(cx, |w, cx| w.run_cli_task(CliTask::Refresh, cx));
        })
        .into_any_element()
}

fn uninstall_dialog(title: &str, body: String) -> ui::DestructiveConfirmSpec {
    ui::DestructiveConfirmSpec {
        title: l10n::tr(title),
        body,
        cancel_id: "uninstall-cancel",
        confirm_id: "uninstall-confirm",
        confirm_label: l10n::tr("settings.cli.confirmUninstallAction"),
    }
}

fn reveal_button(id: &'static str, path: &std::path::Path) -> Button {
    let path = path.to_path_buf();
    let label = l10n::tr_args("settings.cli.reveal", &[&path.display().to_string()]);
    ui::icon_button(id, IconName::ExternalLink, label)
        .small()
        .on_click(move |_, _, cx| cx.reveal_path(&path))
}

fn render_cli_row(ws: &Workspace, owner: &Entity<Workspace>, cx: &App) -> AnyElement {
    let cli_subtitle = match ws.cli_status.as_ref() {
        Some(Err(e)) => e.to_string(),
        None => l10n::tr("settings.cli.checking"),
        Some(Ok(CliInstallStatus::Installed { path, .. })) => {
            l10n::tr_args("settings.cli.installedAt", &[&path.display().to_string()])
        }
        Some(Ok(CliInstallStatus::NotInstalled { .. })) => l10n::tr("settings.cli.notInstalled"),
        Some(Ok(CliInstallStatus::Conflicting { target })) => {
            l10n::tr_args("settings.cli.conflicting", &[&target.display().to_string()])
        }
        Some(Ok(CliInstallStatus::Occupied { path, is_dir })) => {
            let key = if *is_dir {
                "settings.cli.occupiedDir"
            } else {
                "settings.cli.occupiedFile"
            };
            l10n::tr_args(key, &[&path.display().to_string()])
        }
        Some(Ok(CliInstallStatus::BundledNotFound)) => l10n::tr("settings.cli.bundledMissing"),
    };

    let control = match &ws.cli_status {
        Some(Err(_)) => Some(retry_check(ws, owner, "retry-cli")),
        Some(Ok(CliInstallStatus::Installed { path, .. })) => {
            let skill = match &ws.skill_status {
                Some(Ok(state @ SkillInstallStatus::Installed { .. })) => Some(state.clone()),
                _ => None,
            };
            let (title, body) = if skill.is_some() {
                (
                    "settings.cli.confirmBothTitle",
                    "settings.cli.confirmBothBody",
                )
            } else {
                (
                    "settings.cli.confirmUninstallTitle",
                    "settings.cli.confirmUninstallBody",
                )
            };
            Some(
                h_flex()
                    .gap(px(6.))
                    .items_center()
                    .child(reveal_button("reveal-cli-btn", path))
                    .child(cli_button(
                        ws,
                        owner,
                        CliAction::RemoveCli { skill },
                        "settings.cli.uninstall",
                        Some(uninstall_dialog(title, l10n::tr(body))),
                    ))
                    .into_any_element(),
            )
        }
        Some(Ok(CliInstallStatus::Occupied { path, .. })) => {
            Some(reveal_button("reveal-cli-btn", path).into_any_element())
        }
        Some(Ok(CliInstallStatus::NotInstalled { .. })) => Some(
            cli_button(
                ws,
                owner,
                CliAction::InstallCli,
                "settings.cli.install",
                None,
            )
            .into_any_element(),
        ),
        _ => None,
    };
    setting_row_optional(
        l10n::tr("settings.cli.title"),
        Some(cli_subtitle),
        control,
        cx,
    )
}

fn render_skill_row(ws: &Workspace, owner: &Entity<Workspace>, cx: &App) -> AnyElement {
    let install_cli = match &ws.cli_status {
        Some(Ok(CliInstallStatus::Installed { .. })) => Some(false),
        Some(Ok(CliInstallStatus::NotInstalled { .. })) => Some(true),
        _ => None,
    };
    let (note, control) = match &ws.skill_status {
        None => (l10n::tr("settings.cli.checking"), None),
        Some(Err(e)) => (
            l10n::tr_args("settings.skill.error", &[&e.to_string()]),
            Some(retry_check(ws, owner, "retry-skill")),
        ),
        Some(Ok(SkillInstallStatus::BundledNotFound)) => {
            (l10n::tr("settings.skill.bundledMissing"), None)
        }
        Some(Ok(state @ SkillInstallStatus::NotInstalled { .. })) => install_cli.map_or_else(
            || (l10n::tr("settings.skill.cliBlocked"), None),
            |install_cli| {
                let note = if install_cli {
                    "settings.skill.requiresCli"
                } else {
                    "settings.skill.missing"
                };
                (
                    l10n::tr(note),
                    Some(
                        cli_button(
                            ws,
                            owner,
                            CliAction::InstallSkill {
                                expected: state.clone(),
                                install_cli,
                            },
                            "settings.cli.install",
                            None,
                        )
                        .into_any_element(),
                    ),
                )
            },
        ),
        Some(Ok(
            state @ (SkillInstallStatus::Installed { link, target }
            | SkillInstallStatus::Conflicting { link, target, .. }),
        )) => {
            let mut row = h_flex()
                .gap(px(6.))
                .items_center()
                .child(reveal_button("reveal-skill-btn", link));
            let note = if let SkillInstallStatus::Conflicting {
                target,
                bundled,
                dangling,
                ..
            } = state
            {
                let key = if *dangling {
                    "settings.skill.dangling"
                } else {
                    "settings.skill.conflicting"
                };
                let mut note = l10n::tr_args(key, &[&target.display().to_string()]);
                if let Some(install_cli) = install_cli {
                    let body = if install_cli {
                        "settings.skill.confirmRelinkWithCli"
                    } else {
                        "settings.skill.confirmRelinkBody"
                    };
                    row = row.child(cli_button(
                        ws,
                        owner,
                        CliAction::InstallSkill {
                            expected: state.clone(),
                            install_cli,
                        },
                        "settings.cli.relink",
                        Some(ui::DestructiveConfirmSpec {
                            title: l10n::tr("settings.skill.confirmRelinkTitle"),
                            body: l10n::tr_args(
                                body,
                                &[
                                    &target.display().to_string(),
                                    &bundled.display().to_string(),
                                ],
                            ),
                            cancel_id: "skill-relink-cancel",
                            confirm_id: "skill-relink-confirm",
                            confirm_label: l10n::tr("settings.skill.confirmRelinkAction"),
                        }),
                    ));
                } else {
                    note.push(' ');
                    note.push_str(&l10n::tr("settings.skill.cliBlocked"));
                }
                note
            } else {
                l10n::tr("settings.skill.installed")
            };
            row = row.child(cli_button(
                ws,
                owner,
                CliAction::RemoveSkill {
                    expected: state.clone(),
                },
                "settings.cli.uninstall",
                Some(uninstall_dialog(
                    "settings.skill.confirmRemoveTitle",
                    l10n::tr_args(
                        "settings.skill.confirmRemoveBody",
                        &[&target.display().to_string()],
                    ),
                )),
            ));
            (note, Some(row.into_any_element()))
        }
        Some(Ok(SkillInstallStatus::Occupied { link, is_dir })) => {
            let key = if *is_dir {
                "settings.skill.occupiedDir"
            } else {
                "settings.skill.occupiedFile"
            };
            (
                l10n::tr_args(key, &[&link.display().to_string()]),
                Some(reveal_button("reveal-skill-btn", link).into_any_element()),
            )
        }
    };
    setting_row_optional(l10n::tr("settings.skill.title"), Some(note), control, cx)
}

fn open_destructive_confirm_dialog(
    spec: ui::DestructiveConfirmSpec,
    on_confirm: impl Fn(&mut Workspace, &mut Context<'_, Workspace>) + 'static,
    ws_entity: &Entity<Workspace>,
    window: &mut Window,
    cx: &mut App,
) {
    use gpui_kit::component::WindowExt as _;
    let ws = ws_entity.clone();

    let _ = ui::open_destructive_alert_dialog(
        spec,
        move |window, cx| {
            window.close_dialog(cx);
            ws.update(cx, |w, cx| on_confirm(w, cx));
        },
        |_| {},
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
            let ready = ws.updater.can_restart() && !ws.busy() && ws.cli_task.is_none();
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
