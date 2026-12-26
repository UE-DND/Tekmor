use crate::ansi::{AnsiStyle, AnsiStyleRun};
use std::collections::VecDeque;
use std::sync::{Mutex, PoisonError};

const CONSOLE_CAPACITY: usize = 512_000;
const MAX_ROWS: usize = 4000;
const EVICT_TO_ROWS: usize = 2500;
const MAX_LINE_BYTES: usize = 8192;
const TRANSCRIPT_TRIM_BYTES: usize = 160_000;
const GAP_MARKER: &str = "…";

fn utf8_tail(text: &str, limit: usize) -> &str {
    if text.len() <= limit {
        return text;
    }
    &text[text.ceil_char_boundary(text.len() - limit)..]
}

/// Coalesced output batch drained from a [`ConsoleInbox`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConsoleBatch {
    pub text: String,
    pub byte_count: usize,
    pub newline_count: usize,
    pub has_gap: bool,
}

#[derive(Default)]
struct InboxPending {
    text: String,
    byte_count: usize,
    newline_count: usize,
    scheduled: bool,
}

/// Thread-safe producer coalescer bounding pending memory before flushing on the UI thread.
pub struct ConsoleInbox {
    pending: Mutex<InboxPending>,
}

impl Default for ConsoleInbox {
    fn default() -> Self {
        Self::new()
    }
}

impl ConsoleInbox {
    /// Creates an empty inbox.
    #[must_use]
    pub fn new() -> Self {
        Self {
            pending: Mutex::new(InboxPending::default()),
        }
    }

    /// Appends text and returns `true` when the caller needs to schedule a UI drain.
    pub fn append(&self, text: &str) -> bool {
        if text.is_empty() {
            return false;
        }
        let count = text.len();
        let newline_count = text.bytes().filter(|&b| b == b'\n').count();
        let tail = utf8_tail(text, CONSOLE_CAPACITY);
        let mut guard = self.pending.lock().unwrap_or_else(PoisonError::into_inner);
        if count >= CONSOLE_CAPACITY {
            guard.text = tail.to_string();
        } else {
            guard.text.push_str(tail);
            if guard.text.len() > CONSOLE_CAPACITY {
                guard.text = utf8_tail(&guard.text, CONSOLE_CAPACITY).to_string();
            }
        }
        guard.byte_count += count;
        guard.newline_count += newline_count;
        !std::mem::replace(&mut guard.scheduled, true)
    }

    /// Drains all buffered text. A synchronous flush (`scheduled == false`) keeps any scheduled
    /// drain flag intact.
    pub fn drain(&self, scheduled: bool) -> ConsoleBatch {
        let pending = {
            let mut guard = self.pending.lock().unwrap_or_else(PoisonError::into_inner);
            let pending = std::mem::take(&mut *guard);
            guard.scheduled = !scheduled && pending.scheduled;
            pending
        };
        ConsoleBatch {
            has_gap: pending.byte_count > pending.text.len(),
            text: pending.text,
            byte_count: pending.byte_count,
            newline_count: pending.newline_count,
        }
    }
}

/// Interpretation mode for newline normalization and severity classification.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConsoleMode {
    Build,
    Serial,
}

/// Semantic kind of one rendered console row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LineKind {
    Normal,
    Info,
    Success,
    Warning,
    Error,
    Command,
    Tx,
}

/// One logical row stored in a [`ConsoleBuffer`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConsoleLine {
    pub id: usize,
    pub timestamp: Option<String>,
    pub text: String,
    pub kind: LineKind,
    pub style_runs: Vec<AnsiStyleRun>,
}

/// Approximate monospace cells, shared by width selection and row layout.
#[must_use]
pub fn display_columns(text: &str) -> usize {
    if text.is_ascii() {
        text.len()
    } else {
        text.chars()
            .map(|ch| if ch.is_ascii() { 1 } else { 2 })
            .sum()
    }
}

/// Bounded display/transcript ring buffer for build logs and serial streams.
#[derive(Clone, Debug)]
pub struct ConsoleBuffer {
    mode: ConsoleMode,
    next_id: usize,
    continues_line: bool,
    previous_carriage_return: bool,
    history_bytes: usize,
    longest_row: Option<(usize, usize)>,
    evicted_history: bool,
    rows: VecDeque<ConsoleLine>,
    transcript: String,
}

impl ConsoleBuffer {
    /// Creates an empty console buffer in `mode`.
    #[must_use]
    pub const fn new(mode: ConsoleMode) -> Self {
        Self {
            mode,
            next_id: 1,
            continues_line: false,
            previous_carriage_return: false,
            history_bytes: 0,
            longest_row: None,
            evicted_history: false,
            rows: VecDeque::new(),
            transcript: String::new(),
        }
    }

    /// Full bounded export transcript.
    #[must_use]
    pub fn transcript(&self) -> &str {
        &self.transcript
    }

    /// Visible lines, prepending a synthetic ellipsis gap row if older lines were evicted.
    #[must_use]
    pub fn lines(&self) -> Vec<ConsoleLine> {
        if !self.evicted_history {
            return self.rows.iter().cloned().collect();
        }
        let mut result = Vec::with_capacity(self.rows.len() + 1);
        result.push(ConsoleLine {
            id: 0,
            timestamp: None,
            text: GAP_MARKER.to_string(),
            kind: LineKind::Normal,
            style_runs: Vec::new(),
        });
        result.extend(self.rows.iter().cloned());
        result
    }

    /// Number of visible lines (including synthetic gap marker if evicted).
    #[must_use]
    pub fn line_count(&self) -> usize {
        self.rows.len() + usize::from(self.evicted_history)
    }

    /// Candidate row for measuring horizontal scroll bounds. Row IDs are
    /// contiguous, even when the last line is extended by multiple chunks.
    #[must_use]
    pub fn longest_row_index(&self) -> Option<usize> {
        let (id, _) = self.longest_row?;
        Some(id - self.rows.front()?.id + usize::from(self.evicted_history))
    }

    /// Borrows the stored rows (without synthetic gap row) and whether eviction occurred.
    #[must_use]
    pub const fn raw_rows(&self) -> (&VecDeque<ConsoleLine>, bool) {
        (&self.rows, self.evicted_history)
    }

    /// Clears all lines and transcript state.
    pub fn clear(&mut self) {
        self.rows.clear();
        self.transcript.clear();
        self.history_bytes = 0;
        self.longest_row = None;
        self.evicted_history = false;
        self.continues_line = false;
        self.previous_carriage_return = false;
    }

    /// Seals a partial row before a new stream, without adding a blank row.
    pub fn finish_line(&mut self) {
        if self.continues_line {
            self.append_transcript("\n", false);
            self.continues_line = false;
        }
        self.previous_carriage_return = false;
    }

    /// Appends streaming text, preserving partial lines across chunks.
    pub fn append(
        &mut self,
        text: &str,
        timestamp: Option<&str>,
        show_timestamp: bool,
        has_gap: bool,
        style: AnsiStyle,
    ) {
        if text.is_empty() && !has_gap {
            return;
        }
        let mut raw = String::new();
        let mut clipped_raw = false;
        let stamp = timestamp
            .filter(|_| show_timestamp)
            .map_or_default(|ts| format!("{ts}  "));

        if has_gap {
            if self.continues_line {
                raw.push('\n');
            }
            self.continues_line = false;
            self.previous_carriage_return = false;
            self.append_part(GAP_MARKER, true, None, AnsiStyle::PLAIN);
            raw.push_str(GAP_MARKER);
            raw.push('\n');
        }

        let mut input = text;
        if self.mode == ConsoleMode::Build
            && self.previous_carriage_return
            && input.as_bytes().first() == Some(&b'\n')
        {
            input = &input[1..];
        }
        self.previous_carriage_return = text.as_bytes().last() == Some(&b'\r');

        let cr_replacement = if self.mode == ConsoleMode::Build {
            "\n"
        } else {
            ""
        };
        let normalized = input.replace("\r\n", "\n").replace('\r', cr_replacement);

        let mut remaining = normalized.as_str();
        while let Some(newline_idx) = remaining.find('\n') {
            if !self.continues_line {
                raw.push_str(&stamp);
            }
            let part = &remaining[..newline_idx];
            raw.push_str(part);
            raw.push('\n');
            self.append_part(part, true, timestamp, style);
            if raw.len() > CONSOLE_CAPACITY {
                raw = utf8_tail(&raw, CONSOLE_CAPACITY - 4096).to_string();
                clipped_raw = true;
            }
            remaining = &remaining[newline_idx + 1..];
        }
        if !remaining.is_empty() {
            if !self.continues_line {
                raw.push_str(&stamp);
            }
            raw.push_str(remaining);
            self.append_part(remaining, false, timestamp, style);
        }
        self.append_transcript(&raw, clipped_raw);
    }

    /// Appends a standalone complete entry (such as a local TX echo or connection notice) on its
    /// own line without merging into any preceding unterminated stream fragment.
    pub fn append_entry(
        &mut self,
        text: &str,
        kind: LineKind,
        timestamp: Option<&str>,
        show_timestamp: bool,
    ) {
        self.finish_line();
        let mut raw = String::new();
        let stamp = timestamp
            .filter(|_| show_timestamp)
            .map_or_default(|ts| format!("{ts}  "));
        let prefix = if kind == LineKind::Tx { "TX  " } else { "" };
        let normalized = text.replace("\r\n", "\n").replace('\r', "\n");
        for part in normalized.trim_suffix('\n').split('\n') {
            raw.push_str(&stamp);
            raw.push_str(prefix);
            raw.push_str(part);
            raw.push('\n');
            self.commit_row(
                None,
                timestamp.map(str::to_string),
                Self::clamp_row_text(part),
                kind,
                Vec::new(),
                false,
            );
        }
        self.append_transcript(&raw, false);
    }

    fn append_transcript(&mut self, raw: &str, clipped: bool) {
        let marker = format!("{GAP_MARKER}\n");
        if clipped {
            let tail = utf8_tail(raw, CONSOLE_CAPACITY - marker.len());
            self.transcript = format!("{marker}{tail}");
        } else {
            self.transcript.push_str(raw);
            if self.transcript.len() > CONSOLE_CAPACITY {
                let tail = utf8_tail(&self.transcript, TRANSCRIPT_TRIM_BYTES - marker.len());
                self.transcript = format!("{marker}{tail}");
            }
        }
    }

    fn append_part(
        &mut self,
        part: &str,
        ends_line: bool,
        timestamp: Option<&str>,
        style: AnsiStyle,
    ) {
        let previous = if self.continues_line {
            self.rows.pop_back()
        } else {
            None
        };
        let (existing_id, row_timestamp, mut text, mut style_runs) = match previous {
            Some(prev) => {
                self.history_bytes -= prev.text.len();
                (Some(prev.id), prev.timestamp, prev.text, prev.style_runs)
            }
            None => (
                None,
                timestamp.map(str::to_string),
                String::new(),
                Vec::new(),
            ),
        };
        let prev_len = text.len();
        text.push_str(part);
        let part_len = part.len();
        if text.len() > MAX_LINE_BYTES {
            text = Self::clamp_row_text(&text);
            style_runs.clear();
        } else if part_len > 0 && (!style_runs.is_empty() || !style.is_plain()) {
            if style_runs.is_empty() && prev_len > 0 {
                style_runs.push(AnsiStyleRun {
                    utf8_length: prev_len,
                    style: AnsiStyle::PLAIN,
                });
            }
            if let Some(last) = style_runs.last_mut()
                && last.style == style
            {
                last.utf8_length += part_len;
            } else {
                style_runs.push(AnsiStyleRun {
                    utf8_length: part_len,
                    style,
                });
            }
        }

        let kind = match self.mode {
            ConsoleMode::Build => Self::classify(&text),
            ConsoleMode::Serial => LineKind::Normal,
        };
        self.commit_row(
            existing_id,
            row_timestamp,
            text,
            kind,
            style_runs,
            !ends_line,
        );
    }

    fn clamp_row_text(text: &str) -> String {
        if text.len() > MAX_LINE_BYTES {
            let tail = utf8_tail(text, MAX_LINE_BYTES - GAP_MARKER.len());
            format!("{GAP_MARKER}{tail}")
        } else {
            text.to_string()
        }
    }

    fn commit_row(
        &mut self,
        existing_id: Option<usize>,
        timestamp: Option<String>,
        text: String,
        kind: LineKind,
        style_runs: Vec<AnsiStyleRun>,
        continues: bool,
    ) {
        let id = existing_id.unwrap_or_else(|| {
            let id = self.next_id;
            self.next_id += 1;
            id
        });
        let width = display_columns(&text);
        match self.longest_row {
            Some((current, old_width)) if current == id && width < old_width => {
                // A clipped UTF-8 continuation can get narrower even while bytes grow.
                self.longest_row = None;
            }
            Some((_, old_width)) if width <= old_width => {}
            _ => self.longest_row = Some((id, width)),
        }
        self.history_bytes += text.len();
        self.rows.push_back(ConsoleLine {
            id,
            timestamp,
            text,
            kind,
            style_runs,
        });
        self.continues_line = continues;
        self.evict_if_needed();
    }

    fn evict_if_needed(&mut self) {
        let byte_limit = CONSOLE_CAPACITY - GAP_MARKER.len();
        if self.rows.len() >= MAX_ROWS || self.history_bytes > byte_limit {
            while self.rows.len() > EVICT_TO_ROWS
                || self.history_bytes > byte_limit - MAX_LINE_BYTES
            {
                let Some(front) = self.rows.pop_front() else {
                    break;
                };
                self.history_bytes -= front.text.len();
            }
            self.evicted_history = true;
        }
        if self
            .longest_row
            .is_none_or(|(id, _)| self.rows.front().is_none_or(|r| r.id > id))
        {
            self.longest_row = self
                .rows
                .iter()
                .map(|r| (r.id, display_columns(&r.text)))
                .max_by_key(|&(_, width)| width);
        }
    }

    fn classify(line: &str) -> LineKind {
        let lower = line.to_ascii_lowercase();
        if line.starts_with("[错误]")
            || line.starts_with("[Error]")
            || lower.contains("error:")
            || lower.contains("fatal error")
            || lower.contains("undefined reference")
            || lower.contains("multiple definition")
            || lower.contains("cmake error")
            || lower.contains("cmake deprecation error")
            || lower
                .match_indices("failed")
                .any(|(i, _)| lower[..i].split_whitespace().next_back() != Some("0"))
        {
            return LineKind::Error;
        }
        if lower.contains("warning:")
            || lower.contains("cmake warning")
            || lower.contains("cmake deprecation warning")
        {
            return LineKind::Warning;
        }
        if line.contains("OCHETOS_UART_VERIFIED")
            || line.contains("OCHETOS_SWD_VERIFIED")
            || line.contains("OCHETOS_SWD_RESET")
            || line.starts_with("已安装 ")
            || line.starts_with("Installed ")
            || lower.contains("[100%]")
            || lower.contains("verified ok")
        {
            return LineKind::Success;
        }
        if line.starts_with("-- ")
            || line.starts_with("Scanning ")
            || line.starts_with("Building ")
            || line.starts_with("Linking ")
            || line.starts_with('[')
        {
            return LineKind::Info;
        }
        if line.starts_with("$ ") || line.starts_with("> ") {
            return LineKind::Command;
        }
        LineKind::Normal
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn widest_row_uses_display_width_and_entries_keep_intentional_blank_lines() {
        let mut buffer = ConsoleBuffer::new(ConsoleMode::Build);
        buffer.append_entry("构建完毕\r\n1234567890\n\n", LineKind::Info, None, false);
        assert_eq!(buffer.longest_row_index(), Some(1));
        assert_eq!(buffer.line_count(), 3);
        assert_eq!(buffer.transcript(), "构建完毕\n1234567890\n\n");
        buffer.append(
            "x".repeat(MAX_LINE_BYTES - 1).as_str(),
            None,
            false,
            false,
            AnsiStyle::PLAIN,
        );
        buffer.append("\n", None, false, false, AnsiStyle::PLAIN);
        buffer.append(
            &"y".repeat(MAX_LINE_BYTES),
            None,
            false,
            false,
            AnsiStyle::PLAIN,
        );
        assert_eq!(buffer.longest_row_index(), Some(4));
        buffer.append("中文", None, false, false, AnsiStyle::PLAIN);
        assert_eq!(buffer.longest_row_index(), Some(3));
    }

    #[test]
    fn longest_row_tracks_streamed_content_and_eviction() {
        let mut buffer = ConsoleBuffer::new(ConsoleMode::Serial);
        buffer.append("longest\ntwo", None, false, false, AnsiStyle::PLAIN);
        assert_eq!(buffer.longest_row_index(), Some(0));
        buffer.append(" more words\n", None, false, false, AnsiStyle::PLAIN);
        assert_eq!(buffer.longest_row_index(), Some(1));
        for _ in 0..MAX_ROWS {
            buffer.append_entry("row", LineKind::Normal, None, false);
        }
        buffer.append_entry("new widest", LineKind::Normal, None, false);
        assert_eq!(buffer.longest_row_index(), Some(buffer.line_count() - 1));
        buffer.clear();
        assert_eq!(buffer.longest_row_index(), None);
    }

    #[test]
    fn evicts_at_row_cap_with_gap_marker_and_clamps_long_lines() {
        let mut buffer = ConsoleBuffer::new(ConsoleMode::Build);
        for i in 0..4050 {
            buffer.append(&format!("line {i}\n"), None, false, false, AnsiStyle::PLAIN);
        }
        let lines = buffer.lines();
        assert_eq!(lines[0].id, 0);
        assert_eq!(lines[0].text, "…");
        assert!(lines.len() <= 2552);

        let long_line = "x".repeat(9000);
        buffer.append(
            &format!("{long_line}\n"),
            None,
            false,
            false,
            AnsiStyle::PLAIN,
        );
        let last = buffer.lines().pop().unwrap();
        assert_eq!(last.text.len(), MAX_LINE_BYTES);
        assert!(last.text.starts_with('…'));
    }

    #[test]
    fn inbox_tracks_gaps_and_preserves_scheduled_flag_on_sync_drain() {
        let inbox = ConsoleInbox::new();
        assert!(inbox.append("hello\n"));
        assert!(!inbox.append("world\n"));
        let sync_batch = inbox.drain(false);
        assert_eq!(sync_batch.text, "hello\nworld\n");
        assert!(!sync_batch.has_gap);

        let big = "a".repeat(600_000);
        assert!(!inbox.append(&big));
        let overflow_batch = inbox.drain(true);
        assert!(overflow_batch.has_gap);
        assert_eq!(overflow_batch.byte_count, 600_000);
        assert_eq!(overflow_batch.text.len(), CONSOLE_CAPACITY);
    }

    #[test]
    fn distinguishes_zero_failures_from_double_digit_counts_and_linker_errors() {
        assert_eq!(ConsoleBuffer::classify("Tests: 0 failed"), LineKind::Normal);
        assert_eq!(ConsoleBuffer::classify("Tests: 10 failed"), LineKind::Error);
        assert_eq!(
            ConsoleBuffer::classify("ld: multiple definition of main"),
            LineKind::Error
        );
        assert_eq!(
            ConsoleBuffer::classify("CMake Deprecation Warning at CMakeLists.txt:1:"),
            LineKind::Warning
        );
    }

    #[test]
    fn build_mode_normalizes_crlf_across_chunks_and_classifies() {
        let mut buffer = ConsoleBuffer::new(ConsoleMode::Build);
        buffer.append(
            "main.c:10: error: oops\r",
            None,
            false,
            false,
            AnsiStyle::PLAIN,
        );
        buffer.append(
            "\n[100%] Built target app\n",
            None,
            false,
            false,
            AnsiStyle::PLAIN,
        );
        let lines = buffer.lines();
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0].kind, LineKind::Error);
        assert_eq!(lines[1].kind, LineKind::Success);
    }
}
