use crate::theme::type_scale;
use crate::theme::{FIND_HIGHLIGHT, hex, hexa, mono_font_family, palette};
use crate::workspace::Workspace;
use crate::workspace::terminal_sessions::TerminalSessionHandle;
use alacritty_terminal::Term;
use alacritty_terminal::event::{Event as PtyEvent, EventListener, WindowSize};
use alacritty_terminal::event_loop::{EventLoop, EventLoopSender, Msg};
use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::index::Line;
use alacritty_terminal::sync::FairMutex;
use alacritty_terminal::term::Config;
use alacritty_terminal::term::cell::Flags as CellFlags;
use alacritty_terminal::tty::{self, Options as PtyOptions, Shell as PtyShell};
use alacritty_terminal::vte::ansi::{Color as TermColor, NamedColor};
use gpui_kit::component::alert::Alert;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::dialog::DialogFooter;
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::separator::Separator;
use gpui_kit::component::{ActiveTheme, Sizable as _, WindowExt as _, h_flex, v_flex};
use gpui_kit::{
    App, ClipboardItem, Context, Entity, FocusHandle, Focusable, FontStyle, FontWeight,
    HighlightStyle, Hsla, IntoElement, KeyDownEvent, MouseButton, Render, Rgba, StyledText,
    Subscription, Window, canvas, combine_highlights, div, prelude::*, px,
};
use std::collections::HashMap;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tekmor_core::l10n;
use uuid::Uuid;

#[derive(Clone, Copy)]
struct TermDims {
    cols: usize,
    rows: usize,
}

impl Dimensions for TermDims {
    fn total_lines(&self) -> usize {
        self.rows
    }

    fn screen_lines(&self) -> usize {
        self.rows
    }

    fn columns(&self) -> usize {
        self.cols
    }
}

struct ActivePty {
    term: Arc<FairMutex<Term<TerminalListener>>>,
    sender: EventLoopSender,
    cols: usize,
    rows: usize,
    exited: Option<i32>,
}

#[derive(Clone)]
struct TerminalListener {
    sender: crate::workspace::WorkspaceEventTx<TerminalEvent>,
    session: Arc<TerminalSessionHandle>,
}

impl EventListener for TerminalListener {
    fn send_event(&self, event: PtyEvent) {
        match event {
            PtyEvent::Wakeup => self.sender.send(TerminalEvent::Wakeup),
            PtyEvent::PtyWrite(text) => {
                self.sender.send(TerminalEvent::PtyInput(text.into_bytes()));
            }
            PtyEvent::ChildExit(code) => {
                self.session.exited();
                self.sender.send(TerminalEvent::Exited(code));
            }
            _ => {}
        }
    }
}

enum TerminalEvent {
    Wakeup,
    PtyInput(Vec<u8>),
    Exited(i32),
}

pub struct ProjectTerminalView {
    project_id: Uuid,
    ws: Entity<Workspace>,
    handle: Option<Arc<TerminalSessionHandle>>,
    pty: Option<ActivePty>,
    search_open: bool,
    search_input: Entity<InputState>,
    search_query: String,
    error_message: Option<String>,
    focus_handle: FocusHandle,
    _sub_search: Subscription,
}

impl ProjectTerminalView {
    pub fn new(
        project_id: Uuid,
        ws: Entity<Workspace>,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> Self {
        let search_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(l10n::tr("action.searchActiveConsole"))
        });
        let sub_search = cx.subscribe(&search_input, |this, input_ent, ev, cx| {
            if matches!(ev, InputEvent::Change) {
                this.search_query = input_ent.read(cx).value().to_string();
                cx.notify();
            }
        });
        let focus_handle = cx.focus_handle().tab_stop(true);
        Self {
            project_id,
            ws,
            handle: None,
            pty: None,
            search_open: false,
            search_input,
            search_query: String::new(),
            error_message: None,
            focus_handle,
            _sub_search: sub_search,
        }
    }

    pub const fn is_search_open(&self) -> bool {
        self.search_open
    }

    pub const fn search_input(&self) -> &Entity<InputState> {
        &self.search_input
    }

    pub fn open_output_snapshot_dialog(entity: &Entity<Self>, window: &mut Window, cx: &mut App) {
        let snapshot = entity.read(cx).snapshot_transcript();
        window.open_dialog(cx, move |dialog, _, cx| {
            let copy_text = snapshot.clone();
            let display_text = snapshot.clone();
            dialog
                .title(l10n::tr("terminal.output"))
                .width(px(640.))
                .child(
                    v_flex().gap(px(8.)).child(Separator::horizontal()).child(
                        div()
                            .id("term-snap-scroll")
                            .max_h(px(340.))
                            .overflow_y_scroll()
                            .p(px(8.))
                            .rounded(px(5.))
                            .border_1()
                            .border_color(cx.theme().border)
                            .bg(cx.theme().sidebar)
                            .font_family(mono_font_family())
                            .text_size(type_scale::CAPTION)
                            .child(display_text),
                    ),
                )
                .footer(
                    DialogFooter::new()
                        .child(
                            Button::new("term-snap-copy")
                                .outline()
                                .small()
                                .label(l10n::tr("action.copy"))
                                .on_click(move |_, _, cx| {
                                    cx.write_to_clipboard(ClipboardItem::new_string(
                                        copy_text.clone(),
                                    ));
                                }),
                        )
                        .child(
                            Button::new("term-snap-done")
                                .primary()
                                .small()
                                .label(l10n::tr("action.done"))
                                .on_click(|_, window, cx| {
                                    window.close_dialog(cx);
                                }),
                        ),
                )
        });
    }

    pub fn focus_terminal(&self, window: &mut Window, cx: &mut App) {
        self.focus_handle.focus(window, cx);
    }
    pub fn find(&mut self, toggle: bool, window: &mut Window, cx: &mut Context<'_, Self>) {
        self.search_open = !toggle || !self.search_open;
        if self.search_open {
            self.search_input
                .read(cx)
                .focus_handle(cx)
                .focus(window, cx);
        } else {
            self.focus_terminal(window, cx);
        }
        cx.notify();
    }

    fn resolve_shell_target(
        &self,
        cx: &App,
    ) -> std::result::Result<(PathBuf, Option<tekmor_core::cube_cli::CubeCLI>), String> {
        let w = self.ws.read(cx);
        let p = w
            .project(self.project_id)
            .ok_or_else(|| l10n::tr("error.projectFolderMissing"))?;
        let dir = if self.project_id.is_nil() {
            std::env::home_dir().ok_or_else(|| l10n::tr("error.home"))?
        } else {
            p.entry.path.clone()
        };
        if !dir.is_dir() {
            return Err(l10n::tr("error.projectFolderMissing"));
        }
        let cube = if w.store.data().terminal_managed_path {
            Some(
                w.cube_cli
                    .clone()
                    .ok_or_else(|| l10n::tr("core.workflow.requireCube"))?,
            )
        } else {
            None
        };
        Ok((dir, cube))
    }

    pub fn spawn_shell(&mut self, cx: &mut Context<'_, Self>) {
        self.ws.update(cx, |w, _| {
            w.terminal_sessions.close_project(self.project_id);
        });
        self.handle = None;
        self.pty = None;
        self.error_message = None;
        let (dir, cube) = match self.resolve_shell_target(cx) {
            Ok(target) => target,
            Err(err) => {
                self.error_message = Some(err);
                return;
            }
        };

        let handle = self
            .ws
            .update(cx, |w, _| w.terminal_sessions.start(self.project_id));
        self.handle = Some(handle.clone());
        let cancel = handle.cancel.clone();
        let managed = cube.is_some();
        let prepare = cx.background_executor().spawn(async move {
            let mut env: HashMap<String, String> = std::env::vars().collect();
            if let Some(cube) = cube {
                let additions = cube.terminal_environment(
                    &env,
                    &cancel,
                    &tekmor_core::command_runner::noop_log(),
                )?;
                #[cfg(target_os = "windows")]
                env.retain(|key, _| !key.eq_ignore_ascii_case("PATH"));
                env.extend(additions);
            }
            cancel.check()?;
            tekmor_core::error::Result::Ok(env)
        });
        cx.spawn(async move |this, cx| {
            let result = prepare.await;
            let _ = this.update(cx, |v, cx| {
                if handle.cancel.is_cancelled() {
                    return;
                }
                if let Err(err) = result
                    .map_err(|e| e.to_string())
                    .and_then(|env| v.open_shell(&dir, &env, managed, &handle, cx))
                {
                    v.error_message = Some(err);
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn open_shell(
        &mut self,
        dir: &Path,
        env: &HashMap<String, String>,
        managed: bool,
        handle: &Arc<TerminalSessionHandle>,
        cx: &Context<'_, Self>,
    ) -> std::result::Result<(), String> {
        let (cols, rows) = (96usize, 26usize);
        let (program, args) = default_shell_command(env, managed);
        let options = PtyOptions {
            shell: Some(PtyShell::new(program, args)),
            working_directory: Some(dir.to_path_buf()),
            drain_on_exit: true,
            env: env.clone(),
            #[cfg(target_os = "windows")]
            escape_args: true,
        };
        let window_size = WindowSize {
            num_lines: rows as u16,
            num_cols: cols as u16,
            cell_width: 0,
            cell_height: 0,
        };
        let pty = tty::new(&options, window_size, self.project_id.as_u128() as u64)
            .map_err(|e| e.to_string())?;
        let (tx_wake, rx_wake) = crate::workspace::workspace_channel::<TerminalEvent>();
        let listener = TerminalListener {
            sender: tx_wake,
            session: handle.clone(),
        };
        let term = Arc::new(FairMutex::new(Term::new(
            Config::default(),
            &TermDims { cols, rows },
            listener.clone(),
        )));
        let event_loop =
            EventLoop::new(term.clone(), listener, pty, true, false).map_err(|e| e.to_string())?;
        let sender = event_loop.channel();
        let stop_sender = sender.clone();
        handle.set_stop_callback(move || {
            let _ = stop_sender.send(Msg::Shutdown);
        });
        let _event_loop_thread = event_loop.spawn();

        let current = term.clone();
        let event_sender = sender.clone();
        cx.spawn(async move |this, cx| {
            while let Some(batch) = rx_wake.recv_batch().await {
                let mut exit_code = None;
                let mut input_bytes = Vec::new();
                for event in batch {
                    match event {
                        TerminalEvent::Wakeup => {}
                        TerminalEvent::PtyInput(bytes) => input_bytes.extend(bytes),
                        TerminalEvent::Exited(code) => exit_code = Some(code),
                    }
                }
                let finished = exit_code.is_some();
                let ok = this.update(cx, |view, cx| {
                    if !input_bytes.is_empty()
                        && let Err(error) = event_sender.send(Msg::Input(input_bytes.into()))
                    {
                        view.error_message = Some(error.to_string());
                    }
                    if let Some(code) = exit_code
                        && let Some(ref mut pty) = view.pty
                        && Arc::ptr_eq(&current, &pty.term)
                    {
                        pty.exited = Some(code);
                        view.handle = None;
                    }
                    cx.notify();
                });
                if ok.is_err() || finished {
                    break;
                }
            }
        })
        .detach();

        self.pty = Some(ActivePty {
            term,
            sender,
            cols,
            rows,
            exited: None,
        });
        Ok(())
    }

    fn write_bytes(&mut self, bytes: &[u8], cx: &mut Context<'_, Self>) {
        let Some(pty) = self.pty.as_ref().filter(|pty| pty.exited.is_none()) else {
            return;
        };
        if let Err(e) = pty.sender.send(Msg::Input(bytes.to_vec().into())) {
            self.error_message = Some(e.to_string());
            cx.notify();
        }
    }

    fn snapshot_transcript(&self) -> String {
        let Some(ref pty) = self.pty else {
            return String::new();
        };
        let guard = pty.term.lock();
        let grid = guard.grid();
        let top = -(grid.history_size() as i32);
        let bottom = grid.screen_lines() as i32;
        let mut out = String::new();
        for l in top..bottom {
            let row = &grid[Line(l)];
            let mut line_str = String::with_capacity(grid.columns());
            for c in 0..grid.columns() {
                let cell = &row[alacritty_terminal::index::Column(c)];
                if !cell.flags.contains(CellFlags::WIDE_CHAR_SPACER) {
                    line_str.push(cell.c);
                }
            }
            let trimmed = line_str.trim_end();
            if !trimmed.is_empty() || !out.is_empty() {
                out.push_str(trimmed);
                out.push('\n');
            }
        }
        drop(guard);
        out.trim_end().to_string()
    }

    fn ensure_grid_size(&mut self, avail_w: f32, avail_h: f32, font_px: f32) {
        let Some(ref mut pty) = self.pty else {
            return;
        };
        let cell_w = (font_px * 0.62).max(6.0);
        let cell_h = (font_px * 1.4).ceil().max(12.0);
        let next_cols = ((avail_w - 16.0) / cell_w).floor().max(24.0) as usize;
        let next_rows = ((avail_h - 16.0) / cell_h).floor().max(6.0) as usize;
        if next_cols != pty.cols || next_rows != pty.rows {
            pty.cols = next_cols;
            pty.rows = next_rows;
            pty.term.lock().resize(TermDims {
                cols: next_cols,
                rows: next_rows,
            });
            if let Err(e) = pty.sender.send(Msg::Resize(WindowSize {
                num_lines: next_rows as u16,
                num_cols: next_cols as u16,
                cell_width: 0,
                cell_height: 0,
            })) {
                self.error_message = Some(e.to_string());
            }
        }
    }
}

fn default_shell_command(env: &HashMap<String, String>, managed: bool) -> (String, Vec<String>) {
    #[cfg(target_os = "macos")]
    let shell = env
        .get("SHELL")
        .cloned()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "/bin/zsh".into());
    #[cfg(target_os = "windows")]
    let shell = env
        .iter()
        .find(|(key, _)| key.eq_ignore_ascii_case("COMSPEC"))
        .map(|(_, v)| v.clone())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "powershell.exe".into());

    let mut args = Vec::new();
    if managed
        && let Some(name) = std::path::Path::new(&shell)
            .file_name()
            .and_then(|s| s.to_str())
    {
        match name.to_ascii_lowercase().as_str() {
            "zsh" => args.push("-f".into()),
            "bash" => args.extend(["--noprofile".into(), "--norc".into()]),
            "fish" => args.push("--no-config".into()),
            "cmd.exe" => args.push("/D".into()),
            "powershell.exe" | "pwsh.exe" => args.push("-NoProfile".into()),
            _ => {}
        }
    }
    (shell, args)
}

fn map_term_color(c: TermColor, default_color: Hsla, cx: &App) -> Hsla {
    let t = cx.theme();
    match c {
        TermColor::Spec(rgb) => Rgba {
            r: f32::from(rgb.r) / 255.0,
            g: f32::from(rgb.g) / 255.0,
            b: f32::from(rgb.b) / 255.0,
            a: 1.0,
        }
        .into(),
        TermColor::Named(named) => match named {
            NamedColor::Foreground
            | NamedColor::BrightForeground
            | NamedColor::White
            | NamedColor::BrightWhite => t.foreground,
            NamedColor::Black | NamedColor::BrightBlack | NamedColor::DimForeground => {
                t.muted_foreground
            }
            NamedColor::Red | NamedColor::BrightRed | NamedColor::DimRed => t.danger,
            NamedColor::Green | NamedColor::BrightGreen | NamedColor::DimGreen => t.success,
            NamedColor::Yellow | NamedColor::BrightYellow | NamedColor::DimYellow => t.warning,
            NamedColor::Blue | NamedColor::BrightBlue | NamedColor::DimBlue => t.info,
            NamedColor::Magenta | NamedColor::BrightMagenta | NamedColor::DimMagenta => t.magenta,
            NamedColor::Cyan | NamedColor::BrightCyan | NamedColor::DimCyan => t.cyan,
            _ => default_color,
        },
        TermColor::Indexed(idx) if idx < 16 => match idx % 8 {
            1 => t.danger,
            2 => t.success,
            3 => t.warning,
            4 => t.info,
            5 => t.magenta,
            6 => t.cyan,
            _ => default_color,
        },
        TermColor::Indexed(_) => default_color,
    }
}

fn key_bytes(ev: &KeyDownEvent) -> Option<Vec<u8>> {
    let ks = &ev.keystroke;
    if ks.modifiers.control && ks.key.len() == 1 {
        let ch = ks.key.bytes().next()?;
        if ch.is_ascii_lowercase() {
            return Some(vec![ch - b'a' + 1]);
        }
    }
    if ks.modifiers.platform {
        return match ks.key.as_str() {
            "backspace" => Some(vec![0x15]),
            "left" => Some(vec![0x01]),
            "right" => Some(vec![0x05]),
            _ => None,
        };
    }
    if ks.modifiers.alt {
        match ks.key.as_str() {
            "backspace" => return Some(b"\x1b\x7f".to_vec()),
            "left" => return Some(b"\x1bb".to_vec()),
            "right" => return Some(b"\x1bf".to_vec()),
            _ => {}
        }
    }
    match ks.key.as_str() {
        "enter" => Some(b"\r".to_vec()),
        "backspace" => Some(vec![0x7f]),
        "tab" => Some(b"\t".to_vec()),
        "escape" => Some(vec![0x1b]),
        "up" => Some(b"\x1b[A".to_vec()),
        "down" => Some(b"\x1b[B".to_vec()),
        "right" => Some(b"\x1b[C".to_vec()),
        "left" => Some(b"\x1b[D".to_vec()),
        "home" => Some(b"\x1b[H".to_vec()),
        "end" => Some(b"\x1b[F".to_vec()),
        "pageup" => Some(b"\x1b[5~".to_vec()),
        "pagedown" => Some(b"\x1b[6~".to_vec()),
        "delete" => Some(b"\x1b[3~".to_vec()),
        _ => ks.key_char.as_ref().map(|s| s.as_bytes().to_vec()),
    }
}

impl Render for ProjectTerminalView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) -> impl IntoElement {
        type RenderedRow = (String, Vec<(Range<usize>, HighlightStyle)>);
        let font_size = self.ws.read(cx).store.data().terminal_font_size;
        let line_height = (font_size * 1.4).ceil();
        if self.pty.is_none() && self.error_message.is_none() && self.handle.is_none() {
            cx.on_next_frame(window, |view, window, cx| {
                if view.pty.is_none() && view.error_message.is_none() && view.handle.is_none() {
                    view.spawn_shell(cx);
                    view.focus_terminal(window, cx);
                    cx.notify();
                }
            });
        }
        let size_owner = cx.weak_entity();
        let focus = self.focus_handle.clone();
        let this_key = cx.entity();
        let this_scroll = cx.entity();

        let exited = self.pty.as_ref().and_then(|p| p.exited);
        let rows_rendered: Vec<RenderedRow> = if let Some(ref pty) = self.pty {
            let guard = pty.term.lock();
            let content = guard.renderable_content();
            let num_lines = pty.rows;
            let num_cols = pty.cols;
            let mut texts = vec![String::with_capacity(num_cols); num_lines];
            let mut row_highlights: Vec<Vec<(Range<usize>, HighlightStyle)>> =
                vec![Vec::new(); num_lines];
            let cursor_pt = content.cursor.point;

            for indexed in content.display_iter {
                let row_idx = indexed.point.line.0 + guard.grid().display_offset() as i32;
                if row_idx < 0 || (row_idx as usize) >= num_lines {
                    continue;
                }
                let r = row_idx as usize;
                let cell = indexed.cell;
                if cell.flags.contains(CellFlags::WIDE_CHAR_SPACER) {
                    continue;
                }
                let start = texts[r].len();
                texts[r].push(if cell.c == '\0' { ' ' } else { cell.c });
                let end = texts[r].len();

                let is_cursor = indexed.point == cursor_pt && exited.is_none();
                let mut fg_hsla = map_term_color(cell.fg, cx.theme().foreground, cx);
                let mut bg_hsla = match cell.bg {
                    TermColor::Named(NamedColor::Background) => None,
                    other => Some(map_term_color(other, cx.theme().background, cx)),
                };
                if cell.flags.contains(CellFlags::INVERSE) || is_cursor {
                    let prev_fg = fg_hsla;
                    fg_hsla = bg_hsla.unwrap_or(cx.theme().background);
                    bg_hsla = Some(prev_fg);
                }
                let bold = cell.flags.contains(CellFlags::BOLD);
                let italic = cell.flags.contains(CellFlags::ITALIC);
                let underline = cell.flags.contains(CellFlags::UNDERLINE);
                if fg_hsla != cx.theme().foreground
                    || bg_hsla.is_some()
                    || bold
                    || italic
                    || underline
                {
                    row_highlights[r].push((
                        start..end,
                        HighlightStyle {
                            color: Some(fg_hsla),
                            background_color: bg_hsla,
                            font_weight: bold.then_some(FontWeight::BOLD),
                            font_style: italic.then_some(FontStyle::Italic),
                            ..Default::default()
                        },
                    ));
                }
            }

            drop(guard);
            let search = self
                .search_open
                .then_some(self.search_query.as_str())
                .filter(|q| !q.is_empty());
            texts
                .into_iter()
                .zip(row_highlights)
                .map(|(line, mut hl)| {
                    hl.retain(|(rng, _)| rng.end <= line.len());
                    if let Some(q) = search {
                        for m in tekmor_workbench::search::find_case_insensitive_ranges(&line, q) {
                            hl.push((
                                m,
                                HighlightStyle {
                                    background_color: Some(hexa(FIND_HIGHLIGHT)),
                                    ..Default::default()
                                },
                            ));
                        }
                    }
                    (line, hl)
                })
                .collect()
        } else {
            Vec::new()
        };

        v_flex()
            .id(("term-root", self.project_id.as_u128() as u64))
            .track_focus(&self.focus_handle)
            .size_full()
            .bg(cx.theme().background)
            .on_key_down(move |ev, window, cx| {
                let view = this_key.read(cx);
                if !view.focus_handle.is_focused(window) {
                    return;
                }
                if (ev.keystroke.modifiers.platform
                    || (cfg!(target_os = "windows")
                        && ev.keystroke.modifiers.control
                        && ev.keystroke.modifiers.shift))
                    && ev.keystroke.key == "v"
                {
                    if let Some(item) = cx.read_from_clipboard()
                        && let Some(text) = item.text()
                    {
                        this_key.update(cx, |v, cx| v.write_bytes(text.as_bytes(), cx));
                        cx.stop_propagation();
                    }
                    return;
                }
                if let Some(bytes) = key_bytes(ev) {
                    this_key.update(cx, |v, cx| v.write_bytes(&bytes, cx));
                    cx.stop_propagation();
                }
            })
            .on_scroll(move |ev, _, cx| {
                let delta_lines =
                    (f32::from(ev.delta.pixel_delta(px(14.)).y) / 14.0).round() as i32;
                if delta_lines != 0 {
                    this_scroll.update(cx, |term_view, cx| {
                        if let Some(ref pty) = term_view.pty {
                            pty.term.lock().scroll_display(Scroll::Delta(delta_lines));
                            cx.notify();
                        }
                    });
                }
            })
            .when_some(self.error_message.clone(), |d, err| {
                d.child(
                    div()
                        .p(px(8.))
                        .child(Alert::error("term-error-alert", err).small()),
                )
            })
            .when_some(exited, |d, code| {
                let r_ent = cx.entity();
                d.child(
                    h_flex()
                        .px(px(10.))
                        .py(px(6.))
                        .border_b_1()
                        .border_color(cx.theme().warning)
                        .bg(hex(palette(cx).warning_bg))
                        .items_center()
                        .justify_between()
                        .text_size(type_scale::CAPTION)
                        .child(l10n::tr_args("terminal.exited", &[&code.to_string()]))
                        .child(
                            Button::new("term-banner-restart")
                                .outline()
                                .xsmall()
                                .label(l10n::tr("action.restart"))
                                .on_click(move |_, _, cx| {
                                    r_ent.update(cx, |v, cx| {
                                        v.spawn_shell(cx);
                                        cx.notify();
                                    });
                                }),
                        ),
                )
            })
            .child(
                v_flex()
                    .id("terminal-screen")
                    .relative()
                    .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                        focus.focus(window, cx);
                    })
                    .child(
                        canvas(
                            move |bounds, _, cx| {
                                let _ = size_owner.update(cx, |view, cx| {
                                    let previous = view.pty.as_ref().map(|p| (p.cols, p.rows));
                                    view.ensure_grid_size(
                                        bounds.size.width.into(),
                                        bounds.size.height.into(),
                                        font_size,
                                    );
                                    if previous != view.pty.as_ref().map(|p| (p.cols, p.rows)) {
                                        cx.notify();
                                    }
                                });
                            },
                            |_, (), _, _| {},
                        )
                        .absolute()
                        .size_full(),
                    )
                    .flex_1()
                    .overflow_hidden()
                    .p(px(8.))
                    .font_family(mono_font_family())
                    .text_size(px(font_size))
                    .children(
                        rows_rendered
                            .into_iter()
                            .enumerate()
                            .map(|(ix, (txt, hl))| {
                                div()
                                    .id(("term-row", ix))
                                    .h(px(line_height))
                                    .flex_shrink_0()
                                    .whitespace_nowrap()
                                    .overflow_hidden()
                                    .child(
                                        StyledText::new(if txt.is_empty() {
                                            " ".into()
                                        } else {
                                            txt
                                        })
                                        .with_highlights(combine_highlights(hl, [])),
                                    )
                            }),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::{KeyDownEvent, Keystroke, Modifiers};

    #[cfg(target_os = "windows")]
    #[derive(Clone)]
    struct PtyTestListener(std::sync::mpsc::Sender<PtyEvent>);

    #[cfg(target_os = "windows")]
    impl EventListener for PtyTestListener {
        fn send_event(&self, event: PtyEvent) {
            let _ = self.0.send(event);
        }
    }

    fn key_event(key: &str, modifiers: Modifiers) -> KeyDownEvent {
        KeyDownEvent {
            keystroke: Keystroke {
                modifiers,
                key: key.to_string(),
                key_char: None,
            },
            is_held: false,
            prefer_character_input: false,
        }
    }

    #[test]
    fn key_bytes_translates_macos_editing_and_control_shortcuts() {
        let cmd = Modifiers {
            platform: true,
            ..Default::default()
        };
        let alt = Modifiers {
            alt: true,
            ..Default::default()
        };
        let ctrl = Modifiers {
            control: true,
            ..Default::default()
        };

        assert_eq!(key_bytes(&key_event("backspace", cmd)), Some(vec![0x15]));
        assert_eq!(key_bytes(&key_event("left", cmd)), Some(vec![0x01]));
        assert_eq!(key_bytes(&key_event("right", cmd)), Some(vec![0x05]));
        assert_eq!(key_bytes(&key_event("k", cmd)), None);

        assert_eq!(
            key_bytes(&key_event("backspace", alt)),
            Some(b"\x1b\x7f".to_vec())
        );
        assert_eq!(key_bytes(&key_event("left", alt)), Some(b"\x1bb".to_vec()));
        assert_eq!(key_bytes(&key_event("right", alt)), Some(b"\x1bf".to_vec()));

        assert_eq!(key_bytes(&key_event("c", ctrl)), Some(vec![0x03]));
        assert_eq!(
            key_bytes(&key_event("backspace", Modifiers::default())),
            Some(vec![0x7f])
        );
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn windows_conpty_shell_accepts_input_and_returns_output() {
        let (event_tx, event_rx) = std::sync::mpsc::channel();
        let listener = PtyTestListener(event_tx);
        let term = Arc::new(FairMutex::new(Term::new(
            Config::default(),
            &TermDims { cols: 96, rows: 26 },
            listener.clone(),
        )));
        let mut env: HashMap<String, String> = std::env::vars().collect();
        env.entry("TERM".into())
            .or_insert_with(|| "xterm-256color".into());
        env.entry("COLORTERM".into())
            .or_insert_with(|| "truecolor".into());
        let options = PtyOptions {
            shell: Some(PtyShell::new(
                "cmd.exe".into(),
                vec!["/D".into(), "/Q".into()],
            )),
            working_directory: Some(std::env::current_dir().unwrap()),
            drain_on_exit: true,
            env,
            escape_args: true,
        };
        let pty = tty::new(
            &options,
            WindowSize {
                num_lines: 26,
                num_cols: 96,
                cell_width: 0,
                cell_height: 0,
            },
            1,
        )
        .unwrap();
        let event_loop = EventLoop::new(term.clone(), listener, pty, true, false).unwrap();
        let sender = event_loop.channel();
        let _event_loop_thread = event_loop.spawn();
        let read_screen = || {
            let terminal = term.lock();
            let grid = terminal.grid();
            let mut output = String::new();
            for row in 0..grid.screen_lines() {
                for column in 0..grid.columns() {
                    output
                        .push(grid[Line(row as i32)][alacritty_terminal::index::Column(column)].c);
                }
                output.push('\n');
            }
            drop(terminal);
            output
        };
        while !read_screen().contains('>') {
            match event_rx.recv_timeout(std::time::Duration::from_secs(10)) {
                Ok(PtyEvent::ChildExit(code)) => panic!("cmd exited before input with {code}"),
                Ok(_) => {}
                Err(error) => panic!("ConPTY shell did not become ready: {error}"),
            }
        }
        sender
            .send(Msg::Input(b"echo TEKMOR_PTY_ROUNDTRIP\r".to_vec().into()))
            .unwrap();

        while !read_screen().contains("TEKMOR_PTY_ROUNDTRIP") {
            match event_rx.recv_timeout(std::time::Duration::from_secs(10)) {
                Ok(PtyEvent::ChildExit(code)) => panic!("cmd exited before echo with {code}"),
                Ok(_) => {}
                Err(error) => panic!("ConPTY shell did not echo input: {error}"),
            }
        }
        sender.send(Msg::Input(b"exit\r".to_vec().into())).unwrap();
        loop {
            match event_rx.recv_timeout(std::time::Duration::from_secs(10)) {
                Ok(PtyEvent::ChildExit(_)) => break,
                Ok(_) => {}
                Err(error) => panic!("ConPTY shell did not exit: {error}"),
            }
        }

        let output = read_screen();
        assert!(output.contains("TEKMOR_PTY_ROUNDTRIP"), "{output}");
    }
}
