//! Console buffering, ANSI parsing, build diagnostics, search, and workbench layout.

#![forbid(unsafe_code)]

pub mod ansi;
pub mod auto_follow;
pub mod console_buffer;
pub mod diagnostic;
pub mod layout;
pub mod search;

pub use ansi::{AnsiColor, AnsiSegment, AnsiStreamParser, AnsiStyle, AnsiStyleRun};
pub use auto_follow::{ConsoleAutoFollow, ScrollMetrics};
pub use console_buffer::{
    ConsoleBatch, ConsoleBuffer, ConsoleInbox, ConsoleLine, ConsoleMode, LineKind,
};
pub use diagnostic::BuildDiagnosticLocation;
pub use layout::{Axis, ConsolePane, Destination, Edge, Group, Node, Split, WorkbenchLayout};
pub use search::{
    CompiledSearchQuery, ConsoleSearchMatch, ConsoleSearchResults, MatchField, SearchHistory,
    SearchHistoryCursor, SearchOptions, TextSearchMatch, TextSearchResults,
};
