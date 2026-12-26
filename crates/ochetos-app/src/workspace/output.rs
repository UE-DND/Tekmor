use ochetos_workbench::ansi::AnsiStreamParser;
use ochetos_workbench::auto_follow::ScrollMetrics;
use ochetos_workbench::console_buffer::{ConsoleBatch, ConsoleBuffer, ConsoleMode, LineKind};
use ochetos_workbench::diagnostic::BuildDiagnosticLocation;
use ochetos_workbench::layout::ConsolePane;
use ochetos_workbench::search::{ConsoleSearchMatch, ConsoleSearchResults, SearchOptions};
use std::path::PathBuf;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ConsoleKind {
    Build,
    Serial,
    ToolLog,
}

impl ConsoleKind {
    pub const fn from_pane(pane: ConsolePane) -> Option<Self> {
        match pane {
            ConsolePane::BuildLog => Some(Self::Build),
            ConsolePane::Serial => Some(Self::Serial),
            ConsolePane::Terminal => None,
        }
    }
}

pub struct ConsoleTabState {
    pub buffer: ConsoleBuffer,
    ansi: AnsiStreamParser,
    pub auto_follow: bool,
    pub find_open: bool,
    pub search_query: String,
    pub search_options: SearchOptions,
    pub search_error: Option<String>,
    pub search_results: ConsoleSearchResults,
    pub selected_match: Option<ConsoleSearchMatch>,
    pub match_nav_seq: u64,
    pub show_timestamps: bool,
}

impl ConsoleTabState {
    pub fn new(mode: ConsoleMode) -> Self {
        Self {
            buffer: ConsoleBuffer::new(mode),
            ansi: AnsiStreamParser::new(),
            auto_follow: true,
            find_open: false,
            search_query: String::new(),
            search_options: SearchOptions::default(),
            search_error: None,
            search_results: ConsoleSearchResults::default(),
            selected_match: None,
            match_nav_seq: 0,
            show_timestamps: false,
        }
    }

    pub fn append_direct(&mut self, text: &str, kind: LineKind) {
        self.buffer
            .append_entry(text, kind, None, self.show_timestamps);
        self.refresh_derived();
    }

    pub fn append_stream(&mut self, text: &str) {
        self.append_text(text, false);
    }

    /// Resume parsing after a bounded producer batch, discarding incomplete escapes across gaps.
    pub(super) fn append_batch(&mut self, batch: &ConsoleBatch) {
        if batch.has_gap {
            self.ansi.reset();
        }
        self.append_text(&batch.text, batch.has_gap);
    }

    fn append_text(&mut self, text: &str, gap: bool) {
        if text.is_empty() && !gap {
            return;
        }
        let segments = self.ansi.parse(text);
        if segments.is_empty() {
            self.buffer.append(
                "",
                None,
                self.show_timestamps,
                gap,
                ochetos_workbench::AnsiStyle::default(),
            );
        } else {
            for (idx, seg) in segments.into_iter().enumerate() {
                self.buffer.append(
                    &seg.text,
                    None,
                    self.show_timestamps,
                    idx == 0 && gap,
                    seg.style,
                );
            }
        }
        self.refresh_derived();
    }

    pub fn clear(&mut self) {
        self.ansi.reset();
        self.buffer.clear();
        self.refresh_search();
        self.auto_follow = true;
    }

    pub const fn open_find(&mut self, toggle: bool) -> bool {
        self.find_open = !toggle || !self.find_open;
        if self.find_open && self.selected_match.is_some() {
            self.match_nav_seq = self.match_nav_seq.wrapping_add(1);
        }
        self.find_open
    }

    pub const fn close_find(&mut self) {
        self.find_open = false;
    }

    pub fn set_query(&mut self, query: String) {
        if self.search_query == query {
            return;
        }
        self.search_query = query;
        if !self.search_query.is_empty() {
            self.auto_follow = false;
        }
        self.refresh_search();
        if self.selected_match.is_some() {
            self.match_nav_seq = self.match_nav_seq.wrapping_add(1);
        }
    }

    pub fn set_search_options(&mut self, options: SearchOptions) {
        if self.search_options == options {
            return;
        }
        self.search_options = options;
        self.refresh_search();
        if self.selected_match.is_some() {
            self.match_nav_seq = self.match_nav_seq.wrapping_add(1);
        }
    }

    pub fn refresh_search(&mut self) {
        let lines = self.buffer.lines();
        let next = ConsoleSearchResults::with_options(
            &lines,
            &self.search_query,
            self.search_options,
            self.show_timestamps,
        );
        self.search_error.clone_from(&next.error);
        self.selected_match = next.current_match(self.selected_match.as_ref()).cloned();
        self.search_results = next;
    }

    pub fn step_match(&mut self, forward: bool) {
        self.selected_match = self
            .search_results
            .next_match(self.selected_match.as_ref(), !forward);
        if self.selected_match.is_some() {
            self.auto_follow = false;
            self.match_nav_seq = self.match_nav_seq.wrapping_add(1);
        }
    }

    pub fn update_auto_follow(&mut self, prev: ScrollMetrics, current: ScrollMetrics) {
        if let Some(next) = ochetos_workbench::auto_follow::ConsoleAutoFollow::next_follow_state(
            prev,
            current,
            self.auto_follow,
            self.find_open,
        ) {
            self.auto_follow = next;
        }
    }

    fn refresh_derived(&mut self) {
        if !self.search_query.is_empty() {
            self.refresh_search();
        }
    }

    pub fn diagnostic_for_line(
        &self,
        row_index: usize,
        project_root: Option<&PathBuf>,
    ) -> Option<PathBuf> {
        let (rows, gap) = self.buffer.raw_rows();
        let line = rows.get(row_index.checked_sub(usize::from(gap))?)?;
        BuildDiagnosticLocation::parse(&line.text)?.resolve_path(project_root.map(PathBuf::as_path))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn search_moves_in_display_order_and_resets_when_cleared() {
        let mut tab = ConsoleTabState::new(ConsoleMode::Build);
        tab.append_stream("串口 A\n串口 B\n串口 C\n");
        tab.set_query("串口".into());
        let index =
            |tab: &ConsoleTabState| tab.search_results.index_of(tab.selected_match.as_ref());
        assert_eq!(tab.search_results.matches.len(), 3);
        assert_eq!(index(&tab), 1);
        tab.step_match(true);
        assert_eq!(index(&tab), 2);
        tab.step_match(false);
        tab.step_match(false);
        assert_eq!(index(&tab), 3);
        assert!(!tab.auto_follow);
        tab.clear();
        assert_eq!(index(&tab), 0);
        assert!(tab.auto_follow);
    }

    #[test]
    fn same_line_match_navigation_and_options_update_seq_and_errors() {
        let mut tab = ConsoleTabState::new(ConsoleMode::Build);
        tab.append_stream("err Err\n");
        tab.set_query("err".into());
        let seq1 = tab.match_nav_seq;
        assert_eq!(tab.search_results.matches.len(), 2);

        tab.step_match(true);
        assert!(tab.match_nav_seq > seq1);

        tab.set_search_options(SearchOptions {
            case_sensitive: true,
            whole_word: false,
            regex: false,
        });
        assert_eq!(tab.search_results.matches.len(), 1);

        tab.set_search_options(SearchOptions {
            case_sensitive: false,
            whole_word: false,
            regex: true,
        });
        tab.set_query("[unclosed".into());
        assert!(tab.search_error.is_some());
        assert_eq!(tab.search_results.matches, []);
    }
}
