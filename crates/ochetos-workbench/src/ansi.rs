/// Standard 16-color ANSI foreground palette.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AnsiColor {
    Black,
    Red,
    Green,
    Yellow,
    Blue,
    Magenta,
    Cyan,
    White,
    BrightBlack,
    BrightRed,
    BrightGreen,
    BrightYellow,
    BrightBlue,
    BrightMagenta,
    BrightCyan,
    BrightWhite,
}

/// Text styling attributes decoded from ANSI SGR escape sequences.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct AnsiStyle {
    pub foreground: Option<AnsiColor>,
    pub bold: bool,
    pub dim: bool,
}

impl AnsiStyle {
    /// Unstyled default text appearance.
    pub const PLAIN: Self = Self {
        foreground: None,
        bold: false,
        dim: false,
    };

    /// Whether all styling attributes are at their default values.
    #[must_use]
    pub fn is_plain(self) -> bool {
        self == Self::PLAIN
    }
}

/// A contiguous UTF-8 byte span of a console line sharing one [`AnsiStyle`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AnsiStyleRun {
    pub utf8_length: usize,
    pub style: AnsiStyle,
}

/// A parsed chunk of plain text paired with its active [`AnsiStyle`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AnsiSegment {
    pub text: String,
    pub style: AnsiStyle,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
enum ParserState {
    #[default]
    Text,
    Escape,
    Csi(String),
    DiscardCsi,
    Osc {
        escape: bool,
    },
}

/// Incrementally strips CSI and OSC escape sequences and decodes ANSI SGR colors across streaming reads.
#[derive(Clone, Debug, Default)]
pub struct AnsiStreamParser {
    state: ParserState,
    current_style: AnsiStyle,
}

impl AnsiStreamParser {
    const MAX_CSI_LENGTH: usize = 64;

    const PALETTE: [AnsiColor; 16] = [
        AnsiColor::Black,
        AnsiColor::Red,
        AnsiColor::Green,
        AnsiColor::Yellow,
        AnsiColor::Blue,
        AnsiColor::Magenta,
        AnsiColor::Cyan,
        AnsiColor::White,
        AnsiColor::BrightBlack,
        AnsiColor::BrightRed,
        AnsiColor::BrightGreen,
        AnsiColor::BrightYellow,
        AnsiColor::BrightBlue,
        AnsiColor::BrightMagenta,
        AnsiColor::BrightCyan,
        AnsiColor::BrightWhite,
    ];

    /// Creates a fresh streaming ANSI parser.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Resets the parser's pending escape buffer and active style.
    pub fn reset(&mut self) {
        self.state = ParserState::Text;
        self.current_style = AnsiStyle::PLAIN;
    }

    /// Parses an incoming text chunk, buffering incomplete escape sequences for the next chunk.
    pub fn parse(&mut self, input: &str) -> Vec<AnsiSegment> {
        if input.is_empty() {
            return Vec::new();
        }
        if self.state == ParserState::Text && !input.contains('\x1b') {
            return vec![AnsiSegment {
                text: input.to_string(),
                style: self.current_style,
            }];
        }
        let mut segments: Vec<AnsiSegment> = Vec::new();
        let mut current_text = String::new();

        for ch in input.chars() {
            let code = ch as u32;
            let state = std::mem::replace(&mut self.state, ParserState::Text);
            match state {
                ParserState::Text => {
                    if code == 0x1B {
                        Self::flush_text(&mut segments, &mut current_text, self.current_style);
                        self.state = ParserState::Escape;
                    } else {
                        current_text.push(ch);
                    }
                }
                ParserState::Escape => {
                    if ch == '[' {
                        self.state = ParserState::Csi(String::new());
                    } else if ch == ']' {
                        self.state = ParserState::Osc { escape: false };
                    } else if code == 0x1B {
                        self.state = ParserState::Escape;
                    } else if !(0x20..=0x7E).contains(&code) {
                        current_text.push(ch);
                    }
                }
                ParserState::Osc { escape } => match ch {
                    '\x07' | '\u{9c}' => {}
                    '\\' if escape => {}
                    // Recover at a line boundary if a device never terminates its OSC.
                    '\r' | '\n' => current_text.push(ch),
                    _ => {
                        self.state = ParserState::Osc {
                            escape: ch == '\x1b',
                        }
                    }
                },
                ParserState::DiscardCsi => match code {
                    0x20..=0x3f => self.state = ParserState::DiscardCsi,
                    0x40..=0x7e => {}
                    0x1b => self.state = ParserState::Escape,
                    _ => current_text.push(ch),
                },
                ParserState::Csi(mut buffer) => {
                    if (0x40..=0x7E).contains(&code) {
                        if ch == 'm' {
                            self.apply_sgr(&buffer);
                        }
                    } else if (0x20..=0x3F).contains(&code) {
                        if buffer.len() < Self::MAX_CSI_LENGTH {
                            buffer.push(ch);
                            self.state = ParserState::Csi(buffer);
                        } else {
                            self.state = ParserState::DiscardCsi;
                        }
                    } else if code == 0x1B {
                        self.state = ParserState::Escape;
                    } else {
                        current_text.push(ch);
                    }
                }
            }
        }

        Self::flush_text(&mut segments, &mut current_text, self.current_style);
        segments
    }

    fn flush_text(segments: &mut Vec<AnsiSegment>, current_text: &mut String, style: AnsiStyle) {
        if current_text.is_empty() {
            return;
        }
        if let Some(last) = segments.last_mut()
            && last.style == style
        {
            last.text.push_str(current_text);
        } else {
            segments.push(AnsiSegment {
                text: std::mem::take(current_text),
                style,
            });
        }
        current_text.clear();
    }

    fn apply_sgr(&mut self, raw: &str) {
        if raw.is_empty() {
            self.current_style = AnsiStyle::PLAIN;
            return;
        }
        let codes: Vec<i32> = raw
            .split(';')
            .map(|part| {
                if part.is_empty() {
                    0
                } else {
                    part.parse::<i32>().unwrap_or(-1)
                }
            })
            .collect();

        let mut i = 0;
        while i < codes.len() {
            let code = codes[i];
            match code {
                0 => self.current_style = AnsiStyle::PLAIN,
                1 => self.current_style.bold = true,
                2 => self.current_style.dim = true,
                22 => {
                    self.current_style.bold = false;
                    self.current_style.dim = false;
                }
                30..=37 => self.current_style.foreground = Self::palette_color(code - 30),
                39 => self.current_style.foreground = None,
                90..=97 => self.current_style.foreground = Self::palette_color(code - 90 + 8),
                38 | 48 => {
                    let is_fg = code == 38;
                    if i + 1 < codes.len() {
                        let mode = codes[i + 1];
                        if mode == 5 && i + 2 < codes.len() {
                            if is_fg && let Some(c) = Self::palette_color(codes[i + 2]) {
                                self.current_style.foreground = Some(c);
                            }
                            i += 2;
                        } else if mode == 2 && i + 4 < codes.len() {
                            i += 4;
                        }
                    }
                }
                _ => {}
            }
            i += 1;
        }
    }

    fn palette_color(index: i32) -> Option<AnsiColor> {
        usize::try_from(index)
            .ok()
            .and_then(|i| Self::PALETTE.get(i).copied())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_hyperlinks_keep_the_label_and_malformed_sequences_recover() {
        let mut parser = AnsiStreamParser::new();
        assert_eq!(parser.parse("\x1b]8;;file:///tmp/main.c\x1b"), []);
        let parts = parser.parse("\\main.c\x1b]8;;\x07:7: error: bad");
        assert_eq!(parts.len(), 1);
        assert_eq!(parts[0].text, "main.c:7: error: bad");
        let malformed = format!("\x1b[{}mready\x1b]dangling\nnext", "3".repeat(256));
        assert_eq!(parser.parse(&malformed)[0].text, "ready\nnext");
    }

    #[test]
    fn parses_split_escape_and_merges_adjacent_plain_segments() {
        let mut parser = AnsiStreamParser::new();
        assert_eq!(
            parser.parse("ok \x1b[3"),
            vec![AnsiSegment {
                text: "ok ".into(),
                style: AnsiStyle::PLAIN,
            }]
        );
        assert_eq!(
            parser.parse("1;1merror\x1b[0m done"),
            vec![
                AnsiSegment {
                    text: "error".into(),
                    style: AnsiStyle {
                        foreground: Some(AnsiColor::Red),
                        bold: true,
                        dim: false,
                    },
                },
                AnsiSegment {
                    text: " done".into(),
                    style: AnsiStyle::PLAIN,
                },
            ]
        );
    }

    #[test]
    fn supports_256_color_and_bright_sgr_and_strips_non_sgr_csi() {
        let mut parser = AnsiStreamParser::new();
        let segments = parser.parse("\x1b[2K\x1b[38;5;10mhi\x1b[22m\x1b[39m!");
        assert_eq!(
            segments,
            vec![
                AnsiSegment {
                    text: "hi".into(),
                    style: AnsiStyle {
                        foreground: Some(AnsiColor::BrightGreen),
                        bold: false,
                        dim: false,
                    },
                },
                AnsiSegment {
                    text: "!".into(),
                    style: AnsiStyle::PLAIN,
                },
            ]
        );
    }
}
