use super::{PendingSafetyAction, Workspace};
use crate::theme::CalloutKind;
use gpui_kit::{App, Context, Entity, PathPromptOptions};
use std::future::Future;
use std::path::PathBuf;

impl Workspace {
    fn finish_export(
        &mut self,
        res: tekmor_core::error::Result<PathBuf>,
        cx: &mut Context<'_, Self>,
    ) {
        match res {
            Ok(path) => self.set_banner(
                CalloutKind::Success,
                tekmor_core::l10n::tr_args("notice.exportedFile", &[&path.display().to_string()]),
            ),
            Err(e) => self.report_error(e, cx),
        }
        cx.notify();
    }

    pub fn export_log(owner: &Entity<Self>, text: String, cx: &mut App) {
        Self::choose_destination(owner, "Tekmor.log", cx, move |ws, path, cx| {
            let res = std::fs::write(&path, text)
                .map(|()| path)
                .map_err(Into::into);
            ws.finish_export(res, cx);
        });
    }

    pub fn export_artifact(owner: &Entity<Self>, source: PathBuf, binary: bool, cx: &mut App) {
        let destination = source.with_extension(if binary { "bin" } else { "hex" });
        let name = destination
            .file_name()
            .unwrap_or(destination.as_os_str())
            .to_string_lossy();
        Self::choose_destination(owner, &name, cx, move |ws, path, _| {
            ws.spawn_thread(
                move || {
                    let image =
                        tekmor_core::firmware_image::FirmwareImage::from_file(&source, None)?;
                    let bytes = if binary {
                        image.flat_binary(0xff)?.1
                    } else {
                        image.intel_hex()
                    };
                    std::fs::write(&path, bytes)?;
                    Ok(path)
                },
                Self::finish_export,
            );
        });
    }

    pub fn choose_and_flash_firmware(
        ws: &Entity<Self>,
        target: impl Into<super::Target>,
        cx: &App,
    ) {
        let target = target.into();
        Self::choose_path(ws, false, cx, move |w, path, cx| {
            w.request_confirmed_safety_action(
                target,
                PendingSafetyAction::FlashFile {
                    file: path,
                    standalone: true,
                },
                cx,
            );
        });
    }

    // Blocking native panels re-enter App::update when activation or animation
    // events arrive during dispatch. Await the platform receiver outside dispatch.
    fn spawn_path_prompt(
        owner: &Entity<Self>,
        prompt: impl Future<Output = std::result::Result<Option<PathBuf>, String>> + 'static,
        apply: impl FnOnce(&mut Self, PathBuf, &mut Context<'_, Self>) + 'static,
        cx: &App,
    ) {
        let owner = owner.downgrade();
        cx.spawn(async move |cx| {
            let result = prompt.await;
            let _ = owner.update(cx, |ws, cx| match result {
                Ok(Some(path)) => apply(ws, path, cx),
                Ok(None) => {}
                Err(e) => ws.report_error(e, cx),
            });
        })
        .detach();
    }

    pub fn choose_path(
        owner: &Entity<Self>,
        directories: bool,
        cx: &App,
        apply: impl FnOnce(&mut Self, PathBuf, &mut Context<'_, Self>) + 'static,
    ) {
        let selected = cx.prompt_for_paths(PathPromptOptions {
            files: !directories,
            directories,
            multiple: false,
            prompt: None,
        });
        Self::spawn_path_prompt(
            owner,
            async move {
                match selected.await {
                    Ok(Ok(paths)) => Ok(paths.and_then(|mut v| v.pop())),
                    Ok(Err(e)) => Err(e.to_string()),
                    Err(e) => Err(e.to_string()),
                }
            },
            apply,
            cx,
        );
    }

    pub fn choose_destination(
        owner: &Entity<Self>,
        name: &str,
        cx: &mut App,
        apply: impl FnOnce(&mut Self, PathBuf, &mut Context<'_, Self>) + 'static,
    ) {
        let Some(home) = std::env::home_dir() else {
            owner.update(cx, |ws, cx| {
                ws.report_error(tekmor_core::l10n::tr("error.home"), cx);
            });
            return;
        };
        let selected = cx.prompt_for_new_path(&home, Some(name));
        Self::spawn_path_prompt(
            owner,
            async move {
                match selected.await {
                    Ok(r) => r.map_err(|e| e.to_string()),
                    Err(e) => Err(e.to_string()),
                }
            },
            apply,
            cx,
        );
    }

    #[expect(
        clippy::needless_pass_by_value,
        reason = "accepts both owned String and borrowed error values"
    )]
    pub fn report_error(&mut self, error: impl ToString, cx: &mut Context<'_, Self>) {
        self.set_banner(CalloutKind::Danger, error.to_string());
        cx.notify();
    }
}
