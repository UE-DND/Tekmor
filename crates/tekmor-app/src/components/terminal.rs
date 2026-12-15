use crate::components::console_find_bar::{ConsoleFindBar, FindSnapshot, FindTarget};
use crate::theme::type_scale;
use crate::theme::{FIND_CURRENT, FIND_HIGHLIGHT, hex, hexa, mono_font_family, palette};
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
use gpui_kit::component::scroll::{ScrollableElement as _, ScrollbarHandle};
use gpui_kit::component::separator::Separator;
use gpui_kit::component::{ActiveTheme, Sizable as _, WindowExt as _, h_flex, v_flex};
use gpui_kit::{
    App, Bounds, ClipboardItem, Context, Entity, FocusHandle, FontStyle, FontWeight,
    HighlightStyle, Hsla, IntoElement, KeyDownEvent, MouseButton, Pixels, Point, Render, Rgba,
    Size, StyledText, Window, canvas, combine_highlights, div, point, prelude::*, px, size,
};
use std::cell::RefCell;
use std::collections::HashMap;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use tekmor_core::l10n;
use tekmor_workbench::search::{SearchOptions, TextSearchMatch, TextSearchResults};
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

#[derive(Default)]
struct TerminalScrollState {
    bounds: Bounds<Pixels>,
    line_height: f32,
    term: Option<Arc<FairMutex<Term<TerminalListener>>>>,
}

#[derive(Clone, Default)]
struct TerminalScrollHandle {
    state: Rc<RefCell<TerminalScrollState>>,
}

impl TerminalScrollHandle {
    fn set_term(&self, term: Option<Arc<FairMutex<Term<TerminalListener>>>>) {
        self.state.borrow_mut().term = term;
    }

    fn set_line_height(&self, line_height: f32) {
        self.state.borrow_mut().line_height = line_height.max(1.0);
    }

    fn set_bounds(&self, bounds: Bounds<Pixels>) {
        self.state.borrow_mut().bounds = bounds;
    }
}

impl ScrollbarHandle for TerminalScrollHandle {
    fn viewport_bounds(&self) -> Bounds<Pixels> {
        self.state.borrow().bounds
    }

    fn offset(&self) -> Point<Pixels> {
        let state = self.state.borrow();
        let Some(ref term) = state.term else {
            return Point::default();
        };
        let scrolled_from_top = {
            let guard = term.lock();
            let lines = guard
                .grid()
                .history_size()
                .saturating_sub(guard.grid().display_offset());
            drop(guard);
            lines
        };
        point(px(0.), -px(scrolled_from_top as f32 * state.line_height))
    }

    fn set_offset(&self, offset: Point<Pixels>) {
        let state = self.state.borrow();
        let Some(ref term) = state.term else {
            return;
        };
        let line_height = state.line_height.max(1.0);
        let mut guard = term.lock();
        let grid = guard.grid();
        let history = grid.history_size();
        let scrolled_from_top = ((-f32::from(offset.y)).max(0.0) / line_height).round() as usize;
        let target_offset = history.saturating_sub(scrolled_from_top).min(history);
        let delta = target_offset as i32 - grid.display_offset() as i32;
        if delta != 0 {
            guard.scroll_display(Scroll::Delta(delta));
        }
    }

    fn content_size(&self) -> Size<Pixels> {
        let state = self.state.borrow();
        let history = state
            .term
            .as_ref()
            .map_or(0, |term| term.lock().grid().history_size());
        size(
            state.bounds.size.width,
            state.bounds.size.height + px(history as f32 * state.line_height),
        )
    }
}

pub struct ProjectTerminalView {
    project_id: Uuid,
    ws: Entity<Workspace>,
    handle: Option<Arc<TerminalSessionHandle>>,
    pty: Option<ActivePty>,
    find_bar: Entity<ConsoleFindBar>,
    search_open: bool,
    search_query: String,
    search_options: SearchOptions,
    search_results: TextSearchResults,
    selected_match: Option<TextSearchMatch>,
    error_message: Option<String>,
    scroll_handle: TerminalScrollHandle,
    focus_handle: FocusHandle,
}

impl ProjectTerminalView {
    pub fn new(
        project_id: Uuid,
        ws: Entity<Workspace>,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> Self {
        let focus_handle = cx.focus_handle().tab_stop(true);
        let term_weak = cx.weak_entity();
        let ws_find = ws.clone();
        let return_focus = focus_handle.clone();
        let find_bar = cx.new(|cx| {
            ConsoleFindBar::new(
                FindTarget::Terminal(term_weak),
                ws_find,
                return_focus,
                window,
                cx,
            )
        });
        Self {
            project_id,
            ws,
            handle: None,
            pty: None,
            find_bar,
            search_open: false,
            search_query: String::new(),
            search_options: SearchOptions::default(),
            search_results: TextSearchResults::default(),
            selected_match: None,
            error_message: None,
            scroll_handle: TerminalScrollHandle::default(),
            focus_handle,
        }
    }

    pub const fn is_search_open(&self) -> bool {
        self.search_open
    }

    pub fn search_query(&self) -> &str {
        &self.search_query
    }

    pub fn search_snapshot(&self) -> FindSnapshot {
        FindSnapshot {
            query: self.search_query.clone(),
            options: self.search_options,
            error: self.search_results.error.clone(),
            total: self.search_results.matches.len(),
            active_idx: self.search_results.index_of(self.selected_match.as_ref()),
        }
    }

    pub fn set_search_query(&mut self, query: String, cx: &mut Context<'_, Self>) {
        if self.search_query == query {
            return;
        }
        self.search_query = query;
        self.refresh_search(true);
        cx.notify();
    }

    pub fn set_search_options(&mut self, options: SearchOptions, cx: &mut Context<'_, Self>) {
        if self.search_options == options {
            return;
        }
        self.search_options = options;
        self.refresh_search(true);
        cx.notify();
    }

    pub fn step_match(&mut self, forward: bool, cx: &mut Context<'_, Self>) {
        self.selected_match = self
            .search_results
            .next_match(self.selected_match.as_ref(), !forward);
        self.scroll_to_selected_match();
        cx.notify();
    }

    pub fn close_find(&mut self, cx: &mut Context<'_, Self>) {
        self.search_open = false;
        cx.notify();
    }

    fn refresh_search(&mut self, scroll_into_view: bool) {
        let Some(ref pty) = self.pty else {
            self.search_results = TextSearchResults::default();
            self.selected_match = None;
            return;
        };
        let rows = extract_grid_rows(&pty.term.lock());
        let next = TextSearchResults::new(&rows, &self.search_query, self.search_options);
        self.selected_match = next.current_match(self.selected_match.as_ref()).cloned();
        self.search_results = next;
        if scroll_into_view {
            self.scroll_to_selected_match();
        }
    }

    fn scroll_to_selected_match(&self) {
        let (Some(pty), Some(sel)) = (&self.pty, &self.selected_match) else {
            return;
        };
        let mut guard = pty.term.lock();
        let grid = guard.grid();
        let history_size = grid.history_size();
        let screen_lines = grid.screen_lines();
        let display_offset = grid.display_offset();
        let visible_start = history_size.saturating_sub(display_offset);
        let visible_end = visible_start + screen_lines;
        if sel.row < visible_start || sel.row >= visible_end {
            let target_top = sel.row.saturating_sub(screen_lines / 2).min(history_size);
            let target_offset = history_size - target_top;
            let delta = target_offset as i32 - display_offset as i32;
            if delta != 0 {
                guard.scroll_display(Scroll::Delta(delta));
            }
        }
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
                            .overflow_y_scrollbar()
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
            self.refresh_search(true);
            self.find_bar
                .update(cx, |bar, cx| bar.focus_and_select(window, cx));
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
        let dir = p.entry.path.clone();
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
        self.scroll_handle.set_term(None);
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
            env.entry("TERM".into())
                .or_insert_with(|| "xterm-256color".into());
            env.entry("COLORTERM".into())
                .or_insert_with(|| "truecolor".into());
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
                    if view.search_open && !view.search_query.is_empty() {
                        view.refresh_search(false);
                    }
                    cx.notify();
                });
                if ok.is_err() || finished {
                    break;
                }
            }
        })
        .detach();

        self.scroll_handle.set_term(Some(term.clone()));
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
        let next_cols = ((avail_w - 22.0) / cell_w).floor().max(24.0) as usize;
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

fn extract_grid_rows(term: &Term<TerminalListener>) -> Vec<String> {
    let grid = term.grid();
    let history_size = grid.history_size();
    let screen_lines = grid.screen_lines();
    let cols = grid.columns();
    let mut rows = Vec::with_capacity(history_size + screen_lines);
    for idx in -(history_size as i32)..(screen_lines as i32) {
        let row = &grid[Line(idx)];
        let mut line = String::with_capacity(cols);
        for c in 0..cols {
            let cell = &row[alacritty_terminal::index::Column(c)];
            if !cell.flags.contains(CellFlags::WIDE_CHAR_SPACER) {
                line.push(if cell.c == '\0' { ' ' } else { cell.c });
            }
        }
        rows.push(line);
    }
    rows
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

fn map_term_color(
    color: TermColor,
    term: &Term<TerminalListener>,
    default_color: Hsla,
    cx: &App,
) -> Hsla {
    let theme = cx.theme();
    match color {
        TermColor::Spec(rgb) => Rgba {
            r: f32::from(rgb.r) / 255.0,
            g: f32::from(rgb.g) / 255.0,
            b: f32::from(rgb.b) / 255.0,
            a: 1.0,
        }
        .into(),
        TermColor::Named(NamedColor::Foreground | NamedColor::BrightForeground) => theme.foreground,
        TermColor::Named(NamedColor::Background) => theme.background,
        TermColor::Named(NamedColor::Cursor) => theme.caret,
        TermColor::Named(named) => term.colors()[named as usize].map_or_else(
            || fallback_named_color(named, default_color, cx),
            |rgb| hsla_from_rgb(rgb.r, rgb.g, rgb.b),
        ),
        TermColor::Indexed(index) => term.colors()[usize::from(index)].map_or_else(
            || fallback_indexed_color(index, default_color, cx),
            |rgb| hsla_from_rgb(rgb.r, rgb.g, rgb.b),
        ),
    }
}

const fn is_exact_term_color(color: TermColor) -> bool {
    matches!(color, TermColor::Spec(_) | TermColor::Indexed(16..=u8::MAX))
}

fn fallback_named_color(named: NamedColor, default_color: Hsla, cx: &App) -> Hsla {
    match named {
        NamedColor::Black => fallback_indexed_color(0, default_color, cx),
        NamedColor::Red => fallback_indexed_color(1, default_color, cx),
        NamedColor::Green => fallback_indexed_color(2, default_color, cx),
        NamedColor::Yellow => fallback_indexed_color(3, default_color, cx),
        NamedColor::Blue => fallback_indexed_color(4, default_color, cx),
        NamedColor::Magenta => fallback_indexed_color(5, default_color, cx),
        NamedColor::Cyan => fallback_indexed_color(6, default_color, cx),
        NamedColor::White => fallback_indexed_color(7, default_color, cx),
        NamedColor::BrightBlack => fallback_indexed_color(8, default_color, cx),
        NamedColor::BrightRed => fallback_indexed_color(9, default_color, cx),
        NamedColor::BrightGreen => fallback_indexed_color(10, default_color, cx),
        NamedColor::BrightYellow => fallback_indexed_color(11, default_color, cx),
        NamedColor::BrightBlue => fallback_indexed_color(12, default_color, cx),
        NamedColor::BrightMagenta => fallback_indexed_color(13, default_color, cx),
        NamedColor::BrightCyan => fallback_indexed_color(14, default_color, cx),
        NamedColor::BrightWhite => fallback_indexed_color(15, default_color, cx),
        NamedColor::DimBlack => fallback_indexed_color(0, default_color, cx).opacity(0.65),
        NamedColor::DimRed => fallback_indexed_color(1, default_color, cx).opacity(0.65),
        NamedColor::DimGreen => fallback_indexed_color(2, default_color, cx).opacity(0.65),
        NamedColor::DimYellow => fallback_indexed_color(3, default_color, cx).opacity(0.65),
        NamedColor::DimBlue => fallback_indexed_color(4, default_color, cx).opacity(0.65),
        NamedColor::DimMagenta => fallback_indexed_color(5, default_color, cx).opacity(0.65),
        NamedColor::DimCyan => fallback_indexed_color(6, default_color, cx).opacity(0.65),
        NamedColor::DimWhite => fallback_indexed_color(7, default_color, cx).opacity(0.65),
        NamedColor::DimForeground => cx.theme().muted_foreground,
        NamedColor::Foreground | NamedColor::BrightForeground => cx.theme().foreground,
        NamedColor::Background => cx.theme().background,
        NamedColor::Cursor => cx.theme().caret,
    }
}

fn fallback_indexed_color(index: u8, default_color: Hsla, cx: &App) -> Hsla {
    let theme = cx.theme();
    match index {
        0 => hsla_from_rgb(0x18, 0x18, 0x1B),
        1 => theme.danger,
        2 => theme.success,
        3 => theme.warning,
        4 => theme.info,
        5 => theme.magenta,
        6 => theme.cyan,
        7 => theme.foreground,
        8 => theme.muted_foreground,
        9..=14 => {
            let base = fallback_indexed_color(index - 8, default_color, cx);
            Hsla {
                l: (base.l + 0.18).min(1.0),
                ..base
            }
        }
        15 => hsla_from_rgb(0xFF, 0xFF, 0xFF),
        16..=255 => xterm_color(index).map_or(default_color, |[red, green, blue]| {
            hsla_from_rgb(red, green, blue)
        }),
    }
}

fn xterm_color(index: u8) -> Option<[u8; 3]> {
    match index {
        16..=231 => {
            let value = index - 16;
            let channel = |part: u8| if part == 0 { 0 } else { 55 + 40 * part };
            Some([
                channel(value / 36),
                channel((value % 36) / 6),
                channel(value % 6),
            ])
        }
        232..=255 => {
            let gray = 8 + 10 * (index - 232);
            Some([gray, gray, gray])
        }
        _ => None,
    }
}

fn hsla_from_rgb(red: u8, green: u8, blue: u8) -> Hsla {
    Rgba {
        r: f32::from(red) / 255.0,
        g: f32::from(green) / 255.0,
        b: f32::from(blue) / 255.0,
        a: 1.0,
    }
    .into()
}

fn rgb_key(color: Hsla) -> [u8; 4] {
    let rgb = color.to_rgb();
    [
        (rgb.r * 255.0).round() as u8,
        (rgb.g * 255.0).round() as u8,
        (rgb.b * 255.0).round() as u8,
        (rgb.a * 255.0).round() as u8,
    ]
}

fn ensure_minimum_contrast(foreground: Hsla, background: Hsla, minimum: f32) -> Hsla {
    if apca_contrast(foreground, background).abs() >= minimum {
        return foreground;
    }
    let adjusted = adjust_lightness_for_contrast(foreground, background, minimum);
    if apca_contrast(adjusted, background).abs() >= minimum {
        return adjusted;
    }
    for saturation in [0.8, 0.6, 0.4, 0.2, 0.0] {
        let candidate = Hsla {
            s: foreground.s * saturation,
            ..foreground
        };
        let adjusted = adjust_lightness_for_contrast(candidate, background, minimum);
        if apca_contrast(adjusted, background).abs() >= minimum {
            return adjusted;
        }
    }
    let black = Hsla {
        h: 0.0,
        s: 0.0,
        l: 0.0,
        a: foreground.a,
    };
    let white = Hsla {
        h: 0.0,
        s: 0.0,
        l: 1.0,
        a: foreground.a,
    };
    if apca_contrast(white, background).abs() > apca_contrast(black, background).abs() {
        white
    } else {
        black
    }
}

fn adjust_lightness_for_contrast(foreground: Hsla, background: Hsla, minimum: f32) -> Hsla {
    let darker = relative_luminance(background) > 0.5;
    let mut low = if darker { 0.0 } else { foreground.l };
    let mut high = if darker { foreground.l } else { 1.0 };
    let mut best = foreground;
    for _ in 0..20 {
        let lightness = f32::midpoint(low, high);
        let candidate = Hsla {
            l: lightness,
            ..foreground
        };
        if apca_contrast(candidate, background).abs() >= minimum {
            best = candidate;
            if darker {
                low = lightness;
            } else {
                high = lightness;
            }
        } else if darker {
            high = lightness;
        } else {
            low = lightness;
        }
    }
    best
}

fn apca_contrast(foreground: Hsla, background: Hsla) -> f32 {
    let foreground_y = clamp_black(relative_luminance(foreground));
    let background_y = clamp_black(relative_luminance(background));
    if (background_y - foreground_y).abs() < 0.0005 {
        return 0.0;
    }
    if background_y > foreground_y {
        let contrast = (background_y.powf(0.56) - foreground_y.powf(0.57)) * 1.14;
        if contrast < 0.1 {
            0.0
        } else {
            (contrast - 0.027) * 100.0
        }
    } else {
        let contrast = (background_y.powf(0.65) - foreground_y.powf(0.62)) * 1.14;
        if contrast > -0.1 {
            0.0
        } else {
            (contrast + 0.027) * 100.0
        }
    }
}

fn clamp_black(luminance: f32) -> f32 {
    const THRESHOLD: f32 = 0.022;
    if luminance > THRESHOLD {
        luminance
    } else {
        luminance + (THRESHOLD - luminance).powf(1.414)
    }
}

fn relative_luminance(color: Hsla) -> f32 {
    let rgb = color.to_rgb();
    let red = rgb.r.powf(2.4);
    let green = rgb.g.powf(2.4);
    let blue = rgb.b.powf(2.4);
    0.072_175f32.mul_add(blue, 0.212_672_9f32.mul_add(red, 0.715_152_2 * green))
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
        let minimum_contrast = self.ws.read(cx).store.data().terminal_minimum_contrast;
        let line_height = (font_size * 1.4).ceil();
        self.scroll_handle.set_line_height(line_height);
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
            let mut adjusted_colors = HashMap::new();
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
                let mut fg_hsla = map_term_color(cell.fg, &guard, cx.theme().foreground, cx);
                let mut bg_hsla = match cell.bg {
                    TermColor::Named(NamedColor::Background) => None,
                    other => Some(map_term_color(other, &guard, cx.theme().background, cx)),
                };
                if cell.flags.contains(CellFlags::INVERSE) || is_cursor {
                    let prev_fg = fg_hsla;
                    fg_hsla = bg_hsla.unwrap_or(cx.theme().background);
                    bg_hsla = Some(prev_fg);
                }
                if minimum_contrast > 0.0 && !is_exact_term_color(cell.fg) {
                    let background = bg_hsla.unwrap_or(cx.theme().background);
                    let key = (rgb_key(fg_hsla), rgb_key(background));
                    fg_hsla = *adjusted_colors.entry(key).or_insert_with(|| {
                        ensure_minimum_contrast(fg_hsla, background, minimum_contrast)
                    });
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

            let history_size = guard.grid().history_size();
            let display_offset = guard.grid().display_offset();
            drop(guard);
            let top_visible_row = history_size.saturating_sub(display_offset);
            let show_matches = self.search_open && !self.search_results.matches.is_empty();
            texts
                .into_iter()
                .zip(row_highlights)
                .enumerate()
                .map(|(r, (line, mut hl))| {
                    hl.retain(|(rng, _)| rng.end <= line.len());
                    if show_matches {
                        let abs_row = top_visible_row + r;
                        for m in &self.search_results.matches {
                            if m.row != abs_row {
                                continue;
                            }
                            let end = m.range.end.min(line.len());
                            if end > m.range.start {
                                let is_curr = self.selected_match.as_ref() == Some(m);
                                hl.push((
                                    m.range.start..end,
                                    HighlightStyle {
                                        background_color: Some(hexa(if is_curr {
                                            FIND_CURRENT
                                        } else {
                                            FIND_HIGHLIGHT
                                        })),
                                        ..Default::default()
                                    },
                                ));
                            }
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
            .when(self.search_open, |d| d.child(self.find_bar.clone()))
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
                                    view.scroll_handle.set_bounds(bounds);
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
                    )
                    .vertical_scrollbar(&self.scroll_handle),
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

    #[test]
    fn indexed_colors_cover_xterm_cube_and_grayscale_endpoints() {
        assert_eq!(xterm_color(16), Some([0, 0, 0]));
        assert_eq!(xterm_color(17), Some([0, 0, 95]));
        assert_eq!(xterm_color(231), Some([255, 255, 255]));
        assert_eq!(xterm_color(232), Some([8, 8, 8]));
        assert_eq!(xterm_color(255), Some([238, 238, 238]));
        assert_eq!(xterm_color(15), None);
    }

    #[test]
    fn apca_adjustment_meets_threshold_and_zero_preserves_color() {
        let foreground = hsla_from_rgb(0x9D, 0x9D, 0xA2);
        let background = hsla_from_rgb(0x23, 0x23, 0x23);
        assert_eq!(
            ensure_minimum_contrast(foreground, background, 0.0),
            foreground
        );

        let adjusted = ensure_minimum_contrast(foreground, background, 45.0);
        assert!(apca_contrast(adjusted, background).abs() >= 45.0);
    }

    #[test]
    fn exact_colors_are_exempt_from_contrast_adjustment() {
        assert!(is_exact_term_color(TermColor::Spec(
            alacritty_terminal::vte::ansi::Rgb { r: 1, g: 2, b: 3 }
        )));
        assert!(!is_exact_term_color(TermColor::Indexed(15)));
        assert!(is_exact_term_color(TermColor::Indexed(16)));
        assert!(is_exact_term_color(TermColor::Indexed(255)));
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
