use ochetos_workbench::ansi::AnsiStreamParser;
use ochetos_workbench::auto_follow::ScrollMetrics;
use ochetos_workbench::console_buffer::{ConsoleBatch, ConsoleBuffer, ConsoleMode, LineKind};
use ochetos_workbench::layout::ConsolePane;
use ochetos_workbench::search::{
    CompiledSearchQuery, ConsoleSearchMatch, ConsoleSearchResults, SearchOptions,
};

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
    matcher: Option<CompiledSearchQuery>,
    last_searched: Option<usize>,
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
            matcher: None,
            last_searched: None,
            search_results: ConsoleSearchResults::default(),
            selected_match: None,
            match_nav_seq: 0,
            show_timestamps: false,
        }
    }

    pub fn append_direct(&mut self, text: &str, kind: LineKind) {
        self.buffer
            .append_entry(text, kind, None, self.show_timestamps);
        self.refresh_search();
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
        self.refresh_search();
    }

    /// Keep partial escape sequences and unterminated rows local to their producer.
    pub(super) fn finish_stream(&mut self) {
        self.ansi.reset();
        self.buffer.finish_line();
    }

    pub fn clear(&mut self) {
        self.ansi.reset();
        self.buffer.clear();
        self.last_searched = None;
        self.selected_match = None;
        self.search_results.matches.clear();
        self.auto_follow = true;
    }

    pub fn open_find(&mut self, toggle: bool) -> bool {
        if toggle && self.find_open {
            self.close_find();
        } else {
            self.find_open = true;
            self.refresh_search();
            self.reveal_selection();
        }
        self.find_open
    }

    pub const fn close_find(&mut self) {
        self.find_open = false;
    }

    pub fn set_query(&mut self, query: String) {
        if self.search_results.query != query {
            self.search_results.query = query;
            self.compile_search();
        }
    }

    pub fn set_search_options(&mut self, options: SearchOptions) {
        if self.search_results.options != options {
            self.search_results.options = options;
            self.compile_search();
        }
    }

    fn compile_search(&mut self) {
        let results = &mut self.search_results;
        self.last_searched = None;
        results.matches.clear();
        results.error = None;
        self.matcher = match CompiledSearchQuery::compile(&results.query, results.options) {
            Ok(matcher) => matcher,
            Err(err) => {
                results.error = Some(err);
                None
            }
        };
        self.refresh_search();
        self.reveal_selection();
    }

    fn refresh_search(&mut self) {
        if !self.find_open {
            return;
        }
        if let Some(matcher) = &self.matcher {
            self.last_searched = self.search_results.refresh_buffer(
                &self.buffer,
                matcher,
                self.last_searched,
                self.show_timestamps,
            );
        }
        self.selected_match = self
            .search_results
            .current_match(self.selected_match.as_ref())
            .cloned();
    }

    const fn reveal_selection(&mut self) {
        if self.selected_match.is_some() {
            self.auto_follow = false;
            self.match_nav_seq = self.match_nav_seq.wrapping_add(1);
        }
    }

    pub fn step_match(&mut self, forward: bool) {
        self.selected_match = self
            .search_results
            .next_match(self.selected_match.as_ref(), !forward);
        self.reveal_selection();
    }

    pub fn update_auto_follow(&mut self, prev: ScrollMetrics, current: ScrollMetrics) {
        if let Some(next) = ochetos_workbench::auto_follow::ConsoleAutoFollow::next_follow_state(
            prev,
            current,
            self.auto_follow,
            self.find_open && !self.search_results.query.is_empty(),
        ) {
            self.auto_follow = next;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn search_moves_in_display_order_and_resets_when_cleared() {
        let mut tab = ConsoleTabState::new(ConsoleMode::Build);
        tab.append_stream("串口 A\n串口 B\n串口 C\n");
        tab.open_find(false);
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
    fn streamed_search_rechecks_partial_lines_and_reopens_after_eviction() {
        let mut tab = ConsoleTabState::new(ConsoleMode::Serial);
        tab.open_find(false);
        tab.set_search_options(SearchOptions {
            regex: true,
            ..SearchOptions::default()
        });
        tab.set_query("ok$".into());
        tab.append_stream("ok\nok");
        tab.step_match(true);
        tab.append_stream("ay\n");
        assert_eq!(tab.search_results.matches.len(), 1);
        assert_eq!(tab.selected_match.as_ref().unwrap().line_id, 1);
        tab.close_find();
        tab.append_stream(&"no\n".repeat(4200));
        tab.append_stream("new ok\nok\n");
        tab.open_find(false);
        let hits = &tab.search_results.matches;
        assert_eq!(hits.len(), 2);
        assert_eq!(hits[0].range, 4..6);
        assert_eq!(tab.selected_match.as_ref(), hits.first());
        assert_eq!(tab.search_results.for_line(hits[1].line_id), &hits[1..]);
        tab.set_query("…".into());
        assert_eq!(tab.search_results.matches, []);
    }

    #[test]
    fn same_line_match_navigation_and_options_update_seq_and_errors() {
        let mut tab = ConsoleTabState::new(ConsoleMode::Build);
        tab.append_stream("err Err\n");
        tab.open_find(false);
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
        assert!(
            tab.search_results
                .error
                .as_deref()
                .is_some_and(|e| e.contains("unclosed"))
        );
        assert_eq!(tab.search_results.matches, []);
    }
}
