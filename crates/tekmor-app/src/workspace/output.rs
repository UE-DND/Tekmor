use std::path::PathBuf;
use tekmor_workbench::ansi::AnsiStreamParser;
use tekmor_workbench::auto_follow::ScrollMetrics;
use tekmor_workbench::console_buffer::{ConsoleBuffer, ConsoleInbox, ConsoleMode, LineKind};
use tekmor_workbench::diagnostic::BuildDiagnosticLocation;
use tekmor_workbench::layout::ConsolePane;
use tekmor_workbench::search::{ConsoleSearchMatch, ConsoleSearchResults};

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
    inbox: ConsoleInbox,
    ansi: AnsiStreamParser,
    pub auto_follow: bool,
    pub find_open: bool,
    pub search_query: String,
    pub search_results: ConsoleSearchResults,
    pub selected_match: Option<ConsoleSearchMatch>,
    pub show_timestamps: bool,
}

impl ConsoleTabState {
    pub fn new(mode: ConsoleMode) -> Self {
        Self {
            buffer: ConsoleBuffer::new(mode),
            inbox: ConsoleInbox::new(),
            ansi: AnsiStreamParser::new(),
            auto_follow: true,
            find_open: false,
            search_query: String::new(),
            search_results: ConsoleSearchResults::default(),
            selected_match: None,
            show_timestamps: false,
        }
    }

    pub fn append_direct(&mut self, text: &str, kind: LineKind) {
        self.buffer
            .append_entry(text, kind, None, self.show_timestamps);
        self.refresh_derived();
    }

    pub fn append_stream(&mut self, text: &str) {
        self.inbox.append(text);
        let batch = self.inbox.drain(true);
        if batch.text.is_empty() && !batch.has_gap {
            return;
        }
        let segments = self.ansi.parse(&batch.text);
        if segments.is_empty() {
            self.buffer.append(
                "",
                None,
                self.show_timestamps,
                batch.has_gap,
                tekmor_workbench::AnsiStyle::default(),
            );
        } else {
            for (idx, seg) in segments.into_iter().enumerate() {
                self.buffer.append(
                    &seg.text,
                    None,
                    self.show_timestamps,
                    idx == 0 && batch.has_gap,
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

    pub fn set_query(&mut self, query: String) {
        self.search_query = query;
        if !self.search_query.is_empty() {
            self.auto_follow = false;
        }
        self.refresh_search();
    }

    pub fn refresh_search(&mut self) {
        let lines = self.buffer.lines();
        let next = ConsoleSearchResults::new(&lines, &self.search_query, self.show_timestamps);
        self.selected_match = next.current_match(self.selected_match.as_ref()).cloned();
        self.search_results = next;
    }

    pub fn step_match(&mut self, forward: bool) {
        self.selected_match = self
            .search_results
            .next_match(self.selected_match.as_ref(), !forward);
        if self.selected_match.is_some() {
            self.auto_follow = false;
        }
    }

    pub fn update_auto_follow(&mut self, prev: ScrollMetrics, current: ScrollMetrics) {
        if let Some(next) = tekmor_workbench::auto_follow::ConsoleAutoFollow::next_follow_state(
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

pub struct WorkspaceOutput {
    pub build: ConsoleTabState,
    pub serial: ConsoleTabState,
}

impl WorkspaceOutput {
    pub fn new() -> Self {
        Self {
            build: ConsoleTabState::new(ConsoleMode::Build),
            serial: ConsoleTabState::new(ConsoleMode::Serial),
        }
    }

    pub const fn tab(&self, kind: ConsoleKind) -> Option<&ConsoleTabState> {
        match kind {
            ConsoleKind::Build => Some(&self.build),
            ConsoleKind::Serial => Some(&self.serial),
            ConsoleKind::ToolLog => None,
        }
    }

    pub const fn tab_mut(&mut self, kind: ConsoleKind) -> Option<&mut ConsoleTabState> {
        match kind {
            ConsoleKind::Build => Some(&mut self.build),
            ConsoleKind::Serial => Some(&mut self.serial),
            ConsoleKind::ToolLog => None,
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
}
