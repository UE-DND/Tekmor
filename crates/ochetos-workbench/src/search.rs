use crate::console_buffer::{ConsoleBuffer, ConsoleLine};
use regex::RegexBuilder;
use std::collections::VecDeque;
use std::ops::Range;

/// Options controlling how a search query matches text.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SearchOptions {
    pub case_sensitive: bool,
    pub whole_word: bool,
    pub regex: bool,
}

impl SearchOptions {
    /// Toggles case-sensitive matching and returns the updated options.
    #[must_use]
    pub const fn toggle_case_sensitive(mut self) -> Self {
        self.case_sensitive = !self.case_sensitive;
        self
    }

    /// Toggles whole-word boundary matching and returns the updated options.
    #[must_use]
    pub const fn toggle_whole_word(mut self) -> Self {
        self.whole_word = !self.whole_word;
        self
    }

    /// Toggles regular expression mode and returns the updated options.
    #[must_use]
    pub const fn toggle_regex(mut self) -> Self {
        self.regex = !self.regex;
        self
    }
}

#[derive(Clone, Debug)]
enum QueryMatcher {
    Literal { query: String, case_sensitive: bool },
    Regex(regex::Regex),
}

/// Pre-compiled literal or regular-expression search query.
#[derive(Clone, Debug)]
pub struct CompiledSearchQuery {
    matcher: QueryMatcher,
    whole_word: bool,
}

impl CompiledSearchQuery {
    /// Compiles `query` according to `options`.
    ///
    /// Returns `Ok(None)` when `query` is empty, or `Err(message)` when `options.regex` is enabled
    /// and `query` is not a valid regular expression.
    pub fn compile(query: &str, options: SearchOptions) -> Result<Option<Self>, String> {
        if query.is_empty() {
            return Ok(None);
        }
        let matcher = if options.regex {
            let compiled = RegexBuilder::new(query)
                .case_insensitive(!options.case_sensitive)
                .build()
                .map_err(|err| err.to_string())?;
            QueryMatcher::Regex(compiled)
        } else {
            QueryMatcher::Literal {
                query: query.to_string(),
                case_sensitive: options.case_sensitive,
            }
        };
        Ok(Some(Self {
            matcher,
            whole_word: options.whole_word,
        }))
    }

    /// Finds all non-overlapping matching byte ranges in `text`.
    #[must_use]
    pub fn find_ranges(&self, text: &str) -> Vec<Range<usize>> {
        if text.is_empty() {
            return Vec::new();
        }
        match &self.matcher {
            QueryMatcher::Literal {
                query,
                case_sensitive,
            } => find_literal_ranges(text, query, *case_sensitive, self.whole_word),
            QueryMatcher::Regex(regex) => find_regex_ranges(text, regex, self.whole_word),
        }
    }
}

/// Which field of a [`ConsoleLine`] matched a search query.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MatchField {
    Text,
    Timestamp,
}

/// One match within a console line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConsoleSearchMatch {
    pub line_id: usize,
    pub field: MatchField,
    pub range: Range<usize>,
}

/// Matches in the displayed console lines.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ConsoleSearchResults {
    pub query: String,
    pub options: SearchOptions,
    pub error: Option<String>,
    pub matches: Vec<ConsoleSearchMatch>,
}

impl ConsoleSearchResults {
    /// Computes all literal case-insensitive matches across `lines`.
    #[must_use]
    pub fn new(lines: &[ConsoleLine], query: &str, include_timestamps: bool) -> Self {
        Self::with_options(lines, query, SearchOptions::default(), include_timestamps)
    }

    /// Computes all matches across `lines` using `options`.
    #[must_use]
    pub fn with_options(
        lines: &[ConsoleLine],
        query: &str,
        options: SearchOptions,
        include_timestamps: bool,
    ) -> Self {
        let compiled = match CompiledSearchQuery::compile(query, options) {
            Ok(Some(compiled)) => compiled,
            Ok(None) => {
                return Self {
                    query: query.to_string(),
                    options,
                    error: None,
                    matches: Vec::new(),
                };
            }
            Err(err) => {
                return Self {
                    query: query.to_string(),
                    options,
                    error: Some(err),
                    matches: Vec::new(),
                };
            }
        };

        let mut results = Self {
            query: query.to_string(),
            options,
            ..Self::default()
        };
        for line in lines {
            results.search_line(&compiled, line, include_timestamps);
        }
        results
    }

    fn search_line(
        &mut self,
        compiled: &CompiledSearchQuery,
        line: &ConsoleLine,
        timestamps: bool,
    ) {
        let mut push =
            |field: MatchField, text: &str| {
                self.matches
                    .extend(compiled.find_ranges(text).into_iter().map(|range| {
                        ConsoleSearchMatch {
                            line_id: line.id,
                            field,
                            range,
                        }
                    }));
            };
        if timestamps && let Some(ts) = &line.timestamp {
            push(MatchField::Timestamp, ts);
        }
        push(MatchField::Text, &line.text);
    }

    /// Updates matches after appending to a ring buffer. Pass the returned last row ID
    /// back on the next append, or use `None` after changing the query or options.
    pub fn refresh_buffer(
        &mut self,
        buffer: &ConsoleBuffer,
        compiled: &CompiledSearchQuery,
        previous_last: Option<usize>,
        timestamps: bool,
    ) -> Option<usize> {
        let (rows, _) = buffer.raw_rows();
        let Some(first) = rows.front() else {
            self.matches.clear();
            return None;
        };
        // Only the last row can still be extended or clipped by the next chunk.
        let start = previous_last.unwrap_or(first.id).max(first.id);
        self.matches
            .truncate(self.matches.partition_point(|m| m.line_id < start));
        let expired = self.matches.partition_point(|m| m.line_id < first.id);
        self.matches.drain(..expired);
        for row in rows.iter().skip(start - first.id) {
            self.search_line(compiled, row, timestamps);
        }
        rows.back().map(|row| row.id)
    }

    /// Borrows the contiguous matches for a single console row, in display order.
    #[must_use]
    pub fn for_line(&self, id: usize) -> &[ConsoleSearchMatch] {
        let tail = &self.matches[self.matches.partition_point(|m| m.line_id < id)..];
        &tail[..tail.partition_point(|m| m.line_id == id)]
    }

    /// Resolves the active match, retaining `selection` if still present or falling back to first.
    #[must_use]
    pub fn current_match<'a>(
        &'a self,
        selection: Option<&'a ConsoleSearchMatch>,
    ) -> Option<&'a ConsoleSearchMatch> {
        resolve_current_match(&self.matches, selection)
    }

    /// The current match's 1-based position, or zero when there are no matches.
    #[must_use]
    pub fn index_of(&self, selection: Option<&ConsoleSearchMatch>) -> usize {
        resolve_match_index(&self.matches, selection)
    }

    /// Advances forward or backward through matches with cyclic wrap-around.
    #[must_use]
    pub fn next_match(
        &self,
        selection: Option<&ConsoleSearchMatch>,
        backwards: bool,
    ) -> Option<ConsoleSearchMatch> {
        step_match_in(&self.matches, selection, backwards)
    }
}

/// One match within a plain row-indexed text buffer (such as a terminal grid).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TextSearchMatch {
    pub row: usize,
    pub range: Range<usize>,
}

/// Matches across an indexed slice of text rows.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TextSearchResults {
    pub query: String,
    pub options: SearchOptions,
    pub error: Option<String>,
    pub matches: Vec<TextSearchMatch>,
}

impl TextSearchResults {
    /// Borrows just the matches on one terminal row.
    #[must_use]
    pub fn for_row(&self, row: usize) -> &[TextSearchMatch] {
        let tail = &self.matches[self.matches.partition_point(|m| m.row < row)..];
        &tail[..tail.partition_point(|m| m.row == row)]
    }

    /// Computes all matches across `rows` using `options`.
    #[must_use]
    pub fn new(rows: &[String], query: &str, options: SearchOptions) -> Self {
        let compiled = match CompiledSearchQuery::compile(query, options) {
            Ok(Some(compiled)) => compiled,
            Ok(None) => {
                return Self {
                    query: query.to_string(),
                    options,
                    error: None,
                    matches: Vec::new(),
                };
            }
            Err(err) => {
                return Self {
                    query: query.to_string(),
                    options,
                    error: Some(err),
                    matches: Vec::new(),
                };
            }
        };

        let mut matches = Vec::new();
        for (row, line) in rows.iter().enumerate() {
            for range in compiled.find_ranges(line) {
                matches.push(TextSearchMatch { row, range });
            }
        }
        Self {
            query: query.to_string(),
            options,
            error: None,
            matches,
        }
    }

    /// Resolves the active match, retaining `selection` if still present or falling back to first.
    #[must_use]
    pub fn current_match<'a>(
        &'a self,
        selection: Option<&'a TextSearchMatch>,
    ) -> Option<&'a TextSearchMatch> {
        resolve_current_match(&self.matches, selection)
    }

    /// The current match's 1-based position, or zero when there are no matches.
    #[must_use]
    pub fn index_of(&self, selection: Option<&TextSearchMatch>) -> usize {
        resolve_match_index(&self.matches, selection)
    }

    /// Advances forward or backward through matches with cyclic wrap-around.
    #[must_use]
    pub fn next_match(
        &self,
        selection: Option<&TextSearchMatch>,
        backwards: bool,
    ) -> Option<TextSearchMatch> {
        step_match_in(&self.matches, selection, backwards)
    }
}

fn resolve_current_match<'a, T: PartialEq>(
    matches: &'a [T],
    selection: Option<&'a T>,
) -> Option<&'a T> {
    if let Some(sel) = selection
        && matches.contains(sel)
    {
        return Some(sel);
    }
    matches.first()
}

fn resolve_match_index<T: PartialEq>(matches: &[T], selection: Option<&T>) -> usize {
    selection
        .and_then(|sel| matches.iter().position(|m| m == sel))
        .map_or_else(|| usize::from(!matches.is_empty()), |idx| idx + 1)
}

fn step_match_in<T: Clone + PartialEq>(
    matches: &[T],
    selection: Option<&T>,
    backwards: bool,
) -> Option<T> {
    if matches.is_empty() {
        return None;
    }
    let current_zero_based = resolve_match_index(matches, selection).saturating_sub(1);
    let len = matches.len();
    let next = if backwards {
        (current_zero_based + len - 1) % len
    } else {
        (current_zero_based + 1) % len
    };
    matches.get(next).cloned()
}

/// Cursor tracking the active position and unsubmitted draft while navigating [`SearchHistory`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SearchHistoryCursor {
    selection: Option<usize>,
    draft: Option<String>,
}

impl SearchHistoryCursor {
    /// Resets the cursor selection and clears any saved draft.
    pub fn reset(&mut self) {
        self.selection = None;
        self.draft = None;
    }

    /// Takes the unsubmitted draft text if one was saved when entering history.
    pub const fn take_draft(&mut self) -> Option<String> {
        self.draft.take()
    }
}

/// Bounded query history with incremental-typing collapse and draft preservation.
#[derive(Clone, Debug)]
pub struct SearchHistory {
    entries: VecDeque<String>,
    max_len: usize,
}

impl Default for SearchHistory {
    fn default() -> Self {
        Self::new(50)
    }
}

impl SearchHistory {
    /// Creates an empty search history bounded to `max_len` entries.
    #[must_use]
    pub const fn new(max_len: usize) -> Self {
        Self {
            entries: VecDeque::new(),
            max_len,
        }
    }

    /// Records a non-empty `query`, collapsing incremental extensions of the latest entry.
    pub fn add(&mut self, cursor: &mut SearchHistoryCursor, query: String) {
        if query.is_empty() || self.max_len == 0 {
            return;
        }
        cursor.draft = None;
        if let Some(last) = self.entries.back_mut() {
            if *last == query {
                cursor.selection = Some(self.entries.len() - 1);
                return;
            }
            if query.starts_with(last.as_str()) {
                *last = query;
                cursor.selection = Some(self.entries.len() - 1);
                return;
            }
        }
        if self.entries.len() >= self.max_len {
            self.entries.pop_front();
        }
        self.entries.push_back(query);
        cursor.selection = Some(self.entries.len() - 1);
    }

    /// Moves backward to an older query, saving `current_query` as a draft if modified.
    pub fn previous(
        &mut self,
        cursor: &mut SearchHistoryCursor,
        current_query: &str,
    ) -> Option<&str> {
        let matches_selected = cursor
            .selection
            .and_then(|idx| self.entries.get(idx))
            .is_some_and(|entry| entry == current_query);
        if !matches_selected {
            cursor.draft = Some(current_query.to_string());
        }

        let prev_idx = match cursor.selection {
            Some(idx) if matches_selected => idx.checked_sub(1)?,
            Some(_) | None => self.entries.len().checked_sub(1)?,
        };
        let prev = self.entries.get(prev_idx)?;
        cursor.selection = Some(prev_idx);
        Some(prev.as_str())
    }

    /// Moves forward toward newer queries, returning the saved draft after the newest entry.
    pub fn next(&mut self, cursor: &mut SearchHistoryCursor) -> Option<String> {
        let selected = cursor.selection?;
        let next_idx = selected + 1;
        if let Some(next_entry) = self.entries.get(next_idx) {
            cursor.selection = Some(next_idx);
            return Some(next_entry.clone());
        }
        cursor.selection = None;
        cursor.take_draft()
    }

    /// Number of stored history entries.
    #[must_use]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Returns `true` when no queries are recorded.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

/// Finds non-overlapping case-insensitive literal byte ranges in `text`.
#[must_use]
pub fn find_case_insensitive_ranges(text: &str, query: &str) -> Vec<Range<usize>> {
    find_literal_ranges(text, query, false, false)
}

fn is_word_char(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_'
}

fn matches_whole_word(text: &str, range: &Range<usize>) -> bool {
    let Some(first) = text[range.clone()].chars().next() else {
        return false;
    };
    let Some(last) = text[range.clone()].chars().next_back() else {
        return false;
    };
    if is_word_char(first)
        && text[..range.start]
            .chars()
            .next_back()
            .is_some_and(is_word_char)
    {
        return false;
    }
    if is_word_char(last) && text[range.end..].chars().next().is_some_and(is_word_char) {
        return false;
    }
    true
}

fn next_char_boundary(text: &str, pos: usize) -> usize {
    text[pos..]
        .chars()
        .next()
        .map_or(text.len() + 1, |ch| pos + ch.len_utf8())
}

fn find_literal_ranges(
    text: &str,
    query: &str,
    case_sensitive: bool,
    whole_word: bool,
) -> Vec<Range<usize>> {
    if query.is_empty() || text.is_empty() {
        return Vec::new();
    }

    if case_sensitive {
        let mut ranges = Vec::new();
        let mut search_from = 0;
        while let Some(rel) = text[search_from..].find(query) {
            let start = search_from + rel;
            let end = start + query.len();
            let range = start..end;
            if !whole_word || matches_whole_word(text, &range) {
                ranges.push(range);
                search_from = end;
            } else {
                search_from = next_char_boundary(text, start);
            }
        }
        return ranges;
    }

    if text.is_ascii() && query.is_ascii() {
        let text_bytes = text.as_bytes();
        let query_bytes = query.as_bytes();
        let mut ranges = Vec::new();
        let mut pos = 0;
        while pos + query_bytes.len() <= text_bytes.len() {
            if text_bytes[pos..pos + query_bytes.len()].eq_ignore_ascii_case(query_bytes) {
                let range = pos..pos + query_bytes.len();
                if !whole_word || matches_whole_word(text, &range) {
                    ranges.push(range);
                    pos += query_bytes.len();
                } else {
                    pos += 1;
                }
            } else {
                pos += 1;
            }
        }
        return ranges;
    }

    // Unicode-safe fallback: build lowered char stream with original byte bounds per char.
    let mut lowered = String::with_capacity(text.len());
    let mut byte_bounds: Vec<(usize, usize)> = Vec::with_capacity(text.len());
    for (orig_start, ch) in text.char_indices() {
        let orig_end = orig_start + ch.len_utf8();
        for lc in ch.to_lowercase() {
            lowered.push(lc);
            byte_bounds.resize(lowered.len(), (orig_start, orig_end));
        }
    }
    // Use the same per-character mapping on both sides (not contextual final sigma).
    let lowered_query: String = query.chars().flat_map(char::to_lowercase).collect();
    let mut ranges = Vec::new();
    let mut search_from = 0;
    while let Some(rel) = lowered[search_from..].find(&lowered_query) {
        let start = search_from + rel;
        let end = start + lowered_query.len();
        if let (Some(&(orig_start, _)), Some(&(_, orig_end))) =
            (byte_bounds.get(start), byte_bounds.get(end - 1))
            && text.is_char_boundary(orig_start)
            && text.is_char_boundary(orig_end)
        {
            let range = orig_start..orig_end;
            if !whole_word || matches_whole_word(text, &range) {
                ranges.push(range);
                search_from = end;
                continue;
            }
        }
        search_from = next_char_boundary(&lowered, start);
    }
    ranges
}

fn find_regex_ranges(text: &str, regex: &regex::Regex, whole_word: bool) -> Vec<Range<usize>> {
    let mut ranges = Vec::new();
    let mut pos = 0;
    while pos <= text.len() {
        let Some(matched) = regex.find_at(text, pos) else {
            break;
        };
        let range = matched.range();
        if range.is_empty() {
            pos = next_char_boundary(text, range.start);
            continue;
        }
        if !whole_word || matches_whole_word(text, &range) {
            pos = range.end;
            ranges.push(range);
        } else {
            pos = next_char_boundary(text, range.start);
        }
    }
    ranges
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::console_buffer::LineKind;

    #[test]
    fn cycles_forward_backward_and_retains_selection() {
        let lines = vec![
            ConsoleLine {
                id: 1,
                timestamp: Some("12:00:01".into()),
                text: "Error in foo; error in bar".into(),
                kind: LineKind::Error,
                style_runs: vec![],
            },
            ConsoleLine {
                id: 2,
                timestamp: Some("12:00:02".into()),
                text: "ERROR again".into(),
                kind: LineKind::Error,
                style_runs: vec![],
            },
        ];
        let results = ConsoleSearchResults::new(&lines, "error", true);
        assert_eq!(results.matches.len(), 3);
        assert_eq!(results.index_of(None), 1);
        let second = results.next_match(None, false).unwrap();
        assert_eq!(results.index_of(Some(&second)), 2);
        let wrapped = results.next_match(None, true).unwrap();
        assert_eq!(results.index_of(Some(&wrapped)), 3);
    }

    #[test]
    fn unicode_case_insensitive_returns_valid_byte_slices() {
        let text = "İndex 测试 ERROR";
        let ranges = find_case_insensitive_ranges(text, "error");
        assert_eq!(ranges.len(), 1);
        assert_eq!(&text[ranges[0].clone()], "ERROR");
    }

    #[test]
    fn case_sensitive_and_whole_word_filter_matches_accurately() {
        let lines = vec![ConsoleLine {
            id: 1,
            timestamp: None,
            text: "err error err_code [ERR] err".into(),
            kind: LineKind::Normal,
            style_runs: vec![],
        }];

        let case_only = ConsoleSearchResults::with_options(
            &lines,
            "err",
            SearchOptions {
                case_sensitive: true,
                whole_word: false,
                regex: false,
            },
            false,
        );
        assert_eq!(case_only.matches.len(), 4);

        let whole_word_ci = ConsoleSearchResults::with_options(
            &lines,
            "err",
            SearchOptions {
                case_sensitive: false,
                whole_word: true,
                regex: false,
            },
            false,
        );
        assert_eq!(whole_word_ci.matches.len(), 3);
        assert_eq!(
            whole_word_ci
                .matches
                .iter()
                .map(|m| &lines[0].text[m.range.clone()])
                .collect::<Vec<_>>(),
            vec!["err", "ERR", "err"]
        );

        let both = ConsoleSearchResults::with_options(
            &lines,
            "err",
            SearchOptions {
                case_sensitive: true,
                whole_word: true,
                regex: false,
            },
            false,
        );
        assert_eq!(both.matches.len(), 2);
        assert_eq!(both.matches[0].range, 0..3);
        assert_eq!(both.matches[1].range, 25..28);
    }

    #[test]
    fn regex_mode_matches_patterns_handles_zero_width_and_reports_errors() {
        let lines = vec![ConsoleLine {
            id: 1,
            timestamp: None,
            text: "uart0 baud=115200 uart12".into(),
            kind: LineKind::Normal,
            style_runs: vec![],
        }];

        let valid = ConsoleSearchResults::with_options(
            &lines,
            r"uart\d+",
            SearchOptions {
                case_sensitive: false,
                whole_word: true,
                regex: true,
            },
            false,
        );
        assert!(valid.error.is_none());
        assert_eq!(valid.matches.len(), 2);
        assert_eq!(&lines[0].text[valid.matches[0].range.clone()], "uart0");
        assert_eq!(&lines[0].text[valid.matches[1].range.clone()], "uart12");

        let zero_width = ConsoleSearchResults::with_options(
            &lines,
            "z*",
            SearchOptions {
                case_sensitive: false,
                whole_word: false,
                regex: true,
            },
            false,
        );
        assert!(zero_width.error.is_none());
        assert_eq!(zero_width.matches, []);

        let invalid = ConsoleSearchResults::with_options(
            &lines,
            "[unclosed",
            SearchOptions {
                case_sensitive: false,
                whole_word: false,
                regex: true,
            },
            false,
        );
        assert!(invalid.error.is_some());
        assert_eq!(invalid.matches, []);
    }

    #[test]
    fn search_history_collapses_prefix_typing_and_restores_draft() {
        let mut history = SearchHistory::new(4);
        let mut cursor = SearchHistoryCursor::default();

        history.add(&mut cursor, "e".into());
        history.add(&mut cursor, "err".into());
        history.add(&mut cursor, "error".into());
        assert_eq!(history.len(), 1);

        history.add(&mut cursor, "uart".into());
        assert_eq!(history.len(), 2);

        cursor.reset();
        assert_eq!(history.previous(&mut cursor, "draft"), Some("uart"));
        assert_eq!(history.previous(&mut cursor, "uart"), Some("error"));
        assert_eq!(history.previous(&mut cursor, "error"), None);
        assert_eq!(history.next(&mut cursor).as_deref(), Some("uart"));
        assert_eq!(history.next(&mut cursor).as_deref(), Some("draft"));
        assert_eq!(history.next(&mut cursor), None);
    }

    #[test]
    fn history_keeps_a_distinct_query_containing_the_previous_term() {
        let mut history = SearchHistory::new(4);
        let mut cursor = SearchHistoryCursor::default();
        history.add(&mut cursor, "error".into());
        history.add(&mut cursor, "fatal error".into());
        assert_eq!(history.previous(&mut cursor, "fatal error"), Some("error"));
    }

    #[test]
    fn unicode_literal_matches_itself_and_keeps_original_byte_offsets() {
        let text = "中文 ΟΣ";
        let hits = find_case_insensitive_ranges(text, "ΟΣ");
        assert_eq!(hits.len(), 1);
        assert_eq!(&text[hits[0].clone()], "ΟΣ");
    }

    #[test]
    fn text_search_results_navigates_rows() {
        let rows = vec!["first line".to_string(), "second line LINE".to_string()];
        let results = TextSearchResults::new(&rows, "line", SearchOptions::default());
        assert_eq!(results.matches.len(), 3);
        assert_eq!(results.index_of(None), 1);
        let second = results.next_match(None, false).unwrap();
        assert_eq!(second.row, 1);
        assert_eq!(results.index_of(Some(&second)), 2);
        let third = results.next_match(Some(&second), false).unwrap();
        assert_eq!(third.row, 1);
        assert_eq!(results.index_of(Some(&third)), 3);
    }
}
