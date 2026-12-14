use std::path::{Path, PathBuf};

/// A source file and line/column reference extracted from a compiler, linker, or `CMake` log line.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct BuildDiagnosticLocation {
    pub path: String,
    pub line: usize,
    pub column: Option<usize>,
}

impl BuildDiagnosticLocation {
    const LINKER_MARKERS: [&'static str; 4] = [
        "undefined reference",
        "multiple definition",
        "error:",
        "warning:",
    ];

    const DIAGNOSTIC_PREFIXES: [&'static str; 6] = [
        "error:",
        "fatal error:",
        "warning:",
        "note:",
        "undefined reference",
        "multiple definition",
    ];

    /// Parses a source location from a build log line emitted by GCC, Clang, GNU ld, or `CMake`.
    #[must_use]
    pub fn parse(log_line: &str) -> Option<Self> {
        let trimmed = log_line.trim();
        if trimmed.is_empty() {
            return None;
        }
        Self::parse_cmake(trimmed).or_else(|| Self::parse_compiler_or_linker(trimmed))
    }

    /// Resolves the parsed path against `project_root` for opening an accessible regular file.
    #[must_use]
    pub fn resolve_path(&self, project_root: Option<&Path>) -> Option<PathBuf> {
        let parsed = Path::new(&self.path);
        let candidate = if parsed.is_absolute() || Self::has_windows_drive_prefix(&self.path) {
            parsed.to_path_buf()
        } else {
            project_root?.join(parsed)
        };
        let canonical = std::fs::canonicalize(&candidate).ok()?;
        canonical.is_file().then_some(canonical)
    }

    fn parse_cmake(line: &str) -> Option<Self> {
        [
            "CMake Error at ",
            "CMake Warning at ",
            "CMake Deprecation Warning at ",
        ]
        .into_iter()
        .find_map(|p| line.strip_prefix(p).and_then(Self::extract_path_and_line))
    }

    fn parse_compiler_or_linker(line: &str) -> Option<Self> {
        ["In file included from ", "from "]
            .into_iter()
            .find_map(|p| {
                line.strip_prefix(p)
                    .and_then(|r| Self::extract_path_line_column(r, false))
            })
            .or_else(|| Self::extract_path_line_column(line, true))
    }

    fn extract_path_and_line(substring: &str) -> Option<Self> {
        let head = substring.find(" (").map_or_else(
            || substring.strip_suffix(':').unwrap_or(substring),
            |idx| &substring[..idx],
        );
        let colon = head.rfind(':')?;
        let raw_path = head[..colon].trim();
        let raw_line = &head[colon + 1..];
        let line: usize = raw_line.parse().ok()?;
        if !Self::is_plausible_path(raw_path) || line == 0 {
            return None;
        }
        Some(Self {
            path: raw_path.to_string(),
            line,
            column: None,
        })
    }

    fn extract_path_line_column(substring: &str, require_diagnostic_tail: bool) -> Option<Self> {
        // Skip Windows drive colon (e.g. `C:\...`) when scanning for `:line`.
        let mut search_start = if Self::has_windows_drive_prefix(substring.trim_start()) {
            let leading = substring.len() - substring.trim_start().len();
            leading + 2
        } else {
            0
        };

        while let Some(rel_colon) = substring[search_start..].find(':') {
            let colon = search_start + rel_colon;
            let after_colon = colon + 1;
            let line_digits_end = Self::digits_end(substring, after_colon);
            if line_digits_end > after_colon
                && let Ok(line) = substring[after_colon..line_digits_end].parse::<usize>()
                && line > 0
            {
                let raw_path = substring[..colon].trim();
                if !Self::is_plausible_path(raw_path) {
                    search_start = after_colon;
                    continue;
                }

                let mut column = None;
                let mut tail_start = line_digits_end;
                if substring[tail_start..].starts_with(':') {
                    let after_second = tail_start + 1;
                    let col_digits_end = Self::digits_end(substring, after_second);
                    if col_digits_end > after_second
                        && Self::is_column_terminator(
                            &substring[col_digits_end..],
                            require_diagnostic_tail,
                        )
                        && let Ok(col) = substring[after_second..col_digits_end].parse::<usize>()
                        && col > 0
                    {
                        column = Some(col);
                        tail_start = col_digits_end;
                    }
                }

                let tail = &substring[tail_start..];
                let valid_tail = if require_diagnostic_tail {
                    Self::is_diagnostic_tail(tail)
                } else {
                    tail.is_empty() || tail.starts_with(':') || tail.starts_with(',')
                };
                if valid_tail {
                    return Some(Self {
                        path: raw_path.to_string(),
                        line,
                        column,
                    });
                }
            }
            search_start = after_colon;
        }
        None
    }

    fn digits_end(text: &str, start: usize) -> usize {
        start
            + text.as_bytes()[start..]
                .iter()
                .take_while(|b| b.is_ascii_digit())
                .count()
    }

    fn is_column_terminator(tail: &str, require_diagnostic_tail: bool) -> bool {
        tail.starts_with(':')
            || (!require_diagnostic_tail && (tail.is_empty() || tail.starts_with(',')))
    }

    fn is_diagnostic_tail(tail: &str) -> bool {
        let Some(after_colon) = tail.strip_prefix(':') else {
            return false;
        };
        if after_colon.starts_with('(') {
            let lower = after_colon.to_ascii_lowercase();
            return Self::LINKER_MARKERS.iter().any(|m| lower.contains(m));
        }
        let message = after_colon.trim().to_ascii_lowercase();
        Self::DIAGNOSTIC_PREFIXES
            .iter()
            .any(|p| message.starts_with(p))
    }

    const fn has_windows_drive_prefix(path: &str) -> bool {
        let bytes = path.as_bytes();
        bytes.len() >= 3
            && bytes[0].is_ascii_alphabetic()
            && bytes[1] == b':'
            && (bytes[2] == b'/' || bytes[2] == b'\\')
    }

    fn is_plausible_path(path: &str) -> bool {
        if path.is_empty() || path.contains("://") || path.starts_with('[') {
            return false;
        }
        let Some(last) = path.rsplit(['/', '\\']).next() else {
            return false;
        };
        if last.is_empty() {
            return false;
        }
        path.contains('/') || path.contains('\\') || last.contains('.')
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_gcc_clang_ld_and_cmake_diagnostics() {
        assert_eq!(
            BuildDiagnosticLocation::parse("Core/Src/main.c:42:13: error: 'x' undeclared"),
            Some(BuildDiagnosticLocation {
                path: "Core/Src/main.c".into(),
                line: 42,
                column: Some(13),
            })
        );
        assert_eq!(
            BuildDiagnosticLocation::parse(
                "/tmp/proj/Core/Src/main.c:54:(.text.main+0x12): undefined reference to `foo'"
            ),
            Some(BuildDiagnosticLocation {
                path: "/tmp/proj/Core/Src/main.c".into(),
                line: 54,
                column: None,
            })
        );
        assert_eq!(
            BuildDiagnosticLocation::parse(
                "Core/Src/main.c:54: undefined reference to `HAL_GPIO_TogglePin'"
            ),
            Some(BuildDiagnosticLocation {
                path: "Core/Src/main.c".into(),
                line: 54,
                column: None,
            })
        );
        assert_eq!(
            BuildDiagnosticLocation::parse("CMake Error at CMakeLists.txt:15 (add_executable):"),
            Some(BuildDiagnosticLocation {
                path: "CMakeLists.txt".into(),
                line: 15,
                column: None,
            })
        );
        assert_eq!(
            BuildDiagnosticLocation::parse("In file included from Core/Inc/main.h:12,"),
            Some(BuildDiagnosticLocation {
                path: "Core/Inc/main.h".into(),
                line: 12,
                column: None,
            })
        );
    }

    #[test]
    fn parses_windows_drive_paths_without_splitting_drive_colon() {
        let parsed = BuildDiagnosticLocation::parse(
            r"C:\Users\dev\STM32\Core\Src\main.c:105:9: warning: unused variable",
        )
        .expect("should parse Windows drive diagnostic");
        assert_eq!(parsed.path, r"C:\Users\dev\STM32\Core\Src\main.c");
        assert_eq!(parsed.line, 105);
        assert_eq!(parsed.column, Some(9));

        let cmake = BuildDiagnosticLocation::parse(
            r"CMake Warning at D:\Workspace\cmake\toolchain.cmake:8:",
        )
        .expect("should parse Windows CMake path");
        assert_eq!(cmake.path, r"D:\Workspace\cmake\toolchain.cmake");
        assert_eq!(cmake.line, 8);
    }

    #[test]
    fn rejects_urls_and_progress_prefixes() {
        assert_eq!(
            BuildDiagnosticLocation::parse("https://example.com:443: error: bad"),
            None
        );
        assert_eq!(
            BuildDiagnosticLocation::parse("12:34:56 warning: not a file"),
            None
        );
        assert_eq!(
            BuildDiagnosticLocation::parse("collect2: error: ld returned 1 exit status"),
            None
        );
        assert_eq!(
            BuildDiagnosticLocation::parse("[50%] Building C object main.c.obj"),
            None
        );
    }
}
