use crate::console_buffer::ConsoleLine;
use std::ops::Range;

/// Which field of a [`ConsoleLine`] matched a search query.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MatchField {
    Text,
    Timestamp,
}

/// One literal case-insensitive match within a console line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConsoleSearchMatch {
    pub line_id: usize,
    pub field: MatchField,
    pub range: Range<usize>,
}

/// Literal, case-insensitive matches in the displayed console lines.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ConsoleSearchResults {
    pub query: String,
    pub matches: Vec<ConsoleSearchMatch>,
}

impl ConsoleSearchResults {
    /// Computes all literal case-insensitive matches across `lines`.
    #[must_use]
    pub fn new(lines: &[ConsoleLine], query: &str, include_timestamps: bool) -> Self {
        if query.is_empty() {
            return Self::default();
        }
        let mut matches = Vec::new();
        let mut push = |line_id: usize, field: MatchField, text: &str| {
            for range in find_case_insensitive_ranges(text, query) {
                matches.push(ConsoleSearchMatch {
                    line_id,
                    field,
                    range,
                });
            }
        };
        for line in lines {
            if include_timestamps && let Some(ref ts) = line.timestamp {
                push(line.id, MatchField::Timestamp, ts);
            }
            push(line.id, MatchField::Text, &line.text);
        }
        Self {
            query: query.to_string(),
            matches,
        }
    }

    /// Resolves the active match, retaining `selection` if still present or falling back to first.
    #[must_use]
    pub fn current_match<'a>(
        &'a self,
        selection: Option<&'a ConsoleSearchMatch>,
    ) -> Option<&'a ConsoleSearchMatch> {
        if let Some(sel) = selection
            && self.matches.contains(sel)
        {
            return Some(sel);
        }
        self.matches.first()
    }

    /// The current match's 1-based position, or zero when there are no matches.
    #[must_use]
    pub fn index_of(&self, selection: Option<&ConsoleSearchMatch>) -> usize {
        let Some(current) = self.current_match(selection) else {
            return 0;
        };
        self.matches
            .iter()
            .position(|m| m == current)
            .map_or_default(|idx| idx + 1)
    }

    /// Advances forward or backward through matches with cyclic wrap-around.
    #[must_use]
    pub fn next_match(
        &self,
        selection: Option<&ConsoleSearchMatch>,
        backwards: bool,
    ) -> Option<ConsoleSearchMatch> {
        if self.matches.is_empty() {
            return None;
        }
        let current_zero_based = self.index_of(selection).saturating_sub(1);
        let len = self.matches.len();
        let next = if backwards {
            (current_zero_based + len - 1) % len
        } else {
            (current_zero_based + 1) % len
        };
        self.matches.get(next).cloned()
    }
}

/// Finds non-overlapping case-insensitive literal byte ranges in `text`.
#[must_use]
pub fn find_case_insensitive_ranges(text: &str, query: &str) -> Vec<Range<usize>> {
    if query.is_empty() || text.is_empty() {
        return Vec::new();
    }
    if text.is_ascii() && query.is_ascii() {
        let text_bytes = text.as_bytes();
        let query_bytes = query.as_bytes();
        let mut ranges = Vec::new();
        let mut pos = 0;
        while pos + query_bytes.len() <= text_bytes.len() {
            if text_bytes[pos..pos + query_bytes.len()].eq_ignore_ascii_case(query_bytes) {
                ranges.push(pos..pos + query_bytes.len());
                pos += query_bytes.len();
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
    let lowered_query = query.to_lowercase();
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
            ranges.push(orig_start..orig_end);
        }
        search_from = end;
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
}
