//! Terminal emulation for dashboard exec sessions: parsing command lines,
//! encoding keystrokes, and rendering the screen as HTML.
use piqueld_client::exec::{ExecCommand, ExecCommandError, TerminalSize};
use vt100::Color;

/// Lines of history kept above the screen.
const SCROLLBACK: usize = 5000;

/// A rejected command line.
#[derive(Clone, Copy, Debug, Eq, PartialEq, thiserror::Error)]
pub enum CommandLineError {
    /// A quote or escape is not closed.
    #[error("command has an unclosed quote or a trailing backslash")]
    Unbalanced,
    /// The line names no program.
    #[error(transparent)]
    Empty(#[from] ExecCommandError),
}

/// Splits a command line into a program and its arguments with POSIX shell
/// quoting rules, without running a shell: `psql -c 'select 1'`.
///
/// # Errors
/// Returns [`CommandLineError`] for unbalanced quoting or an empty line.
pub fn parse_command(line: &str) -> Result<ExecCommand, CommandLineError> {
    let words = shlex::split(line).ok_or(CommandLineError::Unbalanced)?;
    Ok(ExecCommand::parse(words)?)
}

/// A key press, as the browser reports it.
#[derive(Clone, Copy, Debug, Default)]
pub struct Key<'a> {
    /// `KeyboardEvent.key`: a printable character or a named key such as `ArrowUp`.
    pub key: &'a str,
    /// Control is held.
    pub ctrl: bool,
    /// Alt (Option) is held.
    pub alt: bool,
    /// Shift is held.
    pub shift: bool,
}

/// What `KeyboardEvent.key` names: a key the terminal encodes by name, or a
/// single character.
#[derive(Clone, Copy)]
pub enum KeyName {
    /// The up arrow.
    ArrowUp,
    /// The down arrow.
    ArrowDown,
    /// The right arrow.
    ArrowRight,
    /// The left arrow.
    ArrowLeft,
    /// Home.
    Home,
    /// End.
    End,
    /// Enter.
    Enter,
    /// Backspace.
    Backspace,
    /// Tab.
    Tab,
    /// Escape.
    Escape,
    /// Insert.
    Insert,
    /// Delete.
    Delete,
    /// Page Up.
    PageUp,
    /// Page Down.
    PageDown,
    /// F1.
    F1,
    /// F2.
    F2,
    /// F3.
    F3,
    /// F4.
    F4,
    /// F5.
    F5,
    /// F6.
    F6,
    /// F7.
    F7,
    /// F8.
    F8,
    /// F9.
    F9,
    /// F10.
    F10,
    /// F11.
    F11,
    /// F12.
    F12,
    /// A single character, such as `a` or `@`.
    Character(char),
    /// Any other key, which has no terminal encoding.
    Other,
}

impl KeyName {
    /// The key a `KeyboardEvent.key` value names.
    #[must_use]
    pub fn parse(key: &str) -> Self {
        match key {
            "ArrowUp" => Self::ArrowUp,
            "ArrowDown" => Self::ArrowDown,
            "ArrowRight" => Self::ArrowRight,
            "ArrowLeft" => Self::ArrowLeft,
            "Home" => Self::Home,
            "End" => Self::End,
            "Enter" => Self::Enter,
            "Backspace" => Self::Backspace,
            "Tab" => Self::Tab,
            "Escape" => Self::Escape,
            "Insert" => Self::Insert,
            "Delete" => Self::Delete,
            "PageUp" => Self::PageUp,
            "PageDown" => Self::PageDown,
            "F1" => Self::F1,
            "F2" => Self::F2,
            "F3" => Self::F3,
            "F4" => Self::F4,
            "F5" => Self::F5,
            "F6" => Self::F6,
            "F7" => Self::F7,
            "F8" => Self::F8,
            "F9" => Self::F9,
            "F10" => Self::F10,
            "F11" => Self::F11,
            "F12" => Self::F12,
            key => {
                let mut chars = key.chars();
                match (chars.next(), chars.next()) {
                    (Some(char), None) => Self::Character(char),
                    _ => Self::Other,
                }
            }
        }
    }
}

impl Key<'_> {
    /// This key as typed with `AltGr` held (`alt_graph`), which reports
    /// Control and Alt on some systems, or Option on macOS (`mac`), which
    /// types characters such as `@` on many layouts: their characters are
    /// plain text. Named keys, such as Option+arrows, keep the modifier.
    #[must_use]
    pub fn on_layout(self, alt_graph: bool, mac: bool) -> Self {
        let text = alt_graph || (mac && self.key.chars().count() == 1);
        Self {
            ctrl: self.ctrl && !alt_graph,
            alt: self.alt && !text,
            ..self
        }
    }

    /// The bytes a terminal sends for this key, or `None` for keys left to the
    /// browser: Ctrl+Shift+V, which pastes, Ctrl+Shift+C, which terminals use
    /// to copy and which must not interrupt the command as Ctrl+C would, and
    /// keys with no terminal encoding. `application_cursor` selects the cursor key mode
    /// full-screen programs request.
    #[must_use]
    pub fn encode(&self, application_cursor: bool) -> Option<Vec<u8>> {
        let name = KeyName::parse(self.key);
        if self.ctrl && self.shift && matches!(name, KeyName::Character('C' | 'c' | 'V' | 'v')) {
            return None;
        }
        let modifiers = 1 + u8::from(self.shift) + 2 * u8::from(self.alt) + 4 * u8::from(self.ctrl);
        let cursor = |code: char| {
            if modifiers > 1 {
                format!("\x1b[1;{modifiers}{code}").into_bytes()
            } else if application_cursor {
                format!("\x1bO{code}").into_bytes()
            } else {
                format!("\x1b[{code}").into_bytes()
            }
        };
        let tilde = |code: u8| format!("\x1b[{code}~").into_bytes();
        let bytes = match name {
            KeyName::ArrowUp => return Some(cursor('A')),
            KeyName::ArrowDown => return Some(cursor('B')),
            KeyName::ArrowRight => return Some(cursor('C')),
            KeyName::ArrowLeft => return Some(cursor('D')),
            KeyName::Home => return Some(cursor('H')),
            KeyName::End => return Some(cursor('F')),
            KeyName::Enter => b"\r".to_vec(),
            KeyName::Backspace => vec![0x7f],
            KeyName::Tab if self.shift => b"\x1b[Z".to_vec(),
            KeyName::Tab => b"\t".to_vec(),
            KeyName::Escape => vec![0x1b],
            KeyName::Insert => tilde(2),
            KeyName::Delete => tilde(3),
            KeyName::PageUp => tilde(5),
            KeyName::PageDown => tilde(6),
            KeyName::F1 => b"\x1bOP".to_vec(),
            KeyName::F2 => b"\x1bOQ".to_vec(),
            KeyName::F3 => b"\x1bOR".to_vec(),
            KeyName::F4 => b"\x1bOS".to_vec(),
            KeyName::F5 => tilde(15),
            KeyName::F6 => tilde(17),
            KeyName::F7 => tilde(18),
            KeyName::F8 => tilde(19),
            KeyName::F9 => tilde(20),
            KeyName::F10 => tilde(21),
            KeyName::F11 => tilde(23),
            KeyName::F12 => tilde(24),
            KeyName::Character(char) => {
                if self.ctrl {
                    vec![control(char)?]
                } else {
                    char.to_string().into_bytes()
                }
            }
            KeyName::Other => return None,
        };
        Some(if self.alt {
            [&[0x1b], &bytes[..]].concat()
        } else {
            bytes
        })
    }
}

/// The control character Ctrl+`char` sends.
fn control(char: char) -> Option<u8> {
    Some(match char {
        'a'..='z' | 'A'..='Z' => char.to_ascii_uppercase() as u8 & 0x1f,
        '@' | ' ' | '2' => 0,
        '[' | '3' => 0x1b,
        '\\' | '4' => 0x1c,
        ']' | '5' => 0x1d,
        '^' | '6' => 0x1e,
        '_' | '-' | '7' => 0x1f,
        '?' | '8' => 0x7f,
        _ => return None,
    })
}

/// Answers the status queries programs send to their terminal, such as the
/// cursor position line editors request, which `vt100` leaves to callbacks.
#[derive(Default)]
struct Replies(Vec<u8>);

impl vt100::Callbacks for Replies {
    fn unhandled_csi(
        &mut self,
        screen: &mut vt100::Screen,
        i1: Option<u8>,
        _: Option<u8>,
        params: &[&[u16]],
        c: char,
    ) {
        let param = params.first().and_then(|param| param.first()).copied();
        match (i1, c, param) {
            (None, 'n', Some(5)) => self.0.extend_from_slice(b"\x1b[0n"),
            (None, 'n', Some(6)) => {
                let (row, col) = screen.cursor_position();
                let col = col.min(screen.size().1.saturating_sub(1));
                self.0
                    .extend_from_slice(format!("\x1b[{};{}R", row + 1, col + 1).as_bytes());
            }
            (None, 'c', None | Some(0)) => self.0.extend_from_slice(b"\x1b[?1;2c"),
            _ => {}
        }
    }
}

/// The screen of one exec session.
pub struct Terminal {
    /// The terminal emulator that holds the screen.
    parser: vt100::Parser<Replies>,
    /// Output comes from a pseudo-terminal, which already ends lines with CRLF.
    tty: bool,
}

impl Terminal {
    /// An empty screen of `size`.
    #[must_use]
    pub fn new(size: TerminalSize, tty: bool) -> Self {
        Self {
            parser: vt100::Parser::new_with_callbacks(
                size.height,
                size.width,
                SCROLLBACK,
                Replies::default(),
            ),
            tty,
        }
    }

    /// Writes command output and returns the terminal's replies to queries
    /// in it, which belong on the command's input. Without a pseudo-terminal,
    /// nothing translates line feeds, so each also returns the cursor to the
    /// line's start.
    #[must_use]
    pub fn write(&mut self, data: &[u8]) -> Vec<u8> {
        if self.tty {
            self.parser.process(data);
        } else {
            for line in data.split_inclusive(|&byte| byte == b'\n') {
                self.parser.process(line);
                if line.ends_with(b"\n") {
                    self.parser.process(b"\r");
                }
            }
        }
        std::mem::take(&mut self.parser.callbacks_mut().0)
    }

    /// Current screen size.
    #[must_use]
    pub fn size(&self) -> TerminalSize {
        let (height, width) = self.parser.screen().size();
        TerminalSize { width, height }
    }

    /// Changes the screen size. Returns whether it changed.
    pub fn resize(&mut self, size: TerminalSize) -> bool {
        let changed = self.size() != size;
        if changed {
            self.parser.screen_mut().set_size(size.height, size.width);
        }
        changed
    }

    /// The size fitting whole cells of `cell` pixels (width, height) in a
    /// viewport of `viewport` pixels; `None` while the viewport is hidden, as
    /// hidden elements measure as empty. `cell` must be measured inside the
    /// viewport, so it is never empty while the viewport is shown.
    #[must_use]
    pub fn fitting(viewport: (i32, i32), cell: (f64, f64)) -> Option<TerminalSize> {
        let cells = |length: i32, cell: f64| {
            #[expect(
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                reason = "clamped to u16, and only whole cells fit"
            )]
            let count = (f64::from(length) / cell)
                .floor()
                .clamp(0.0, f64::from(u16::MAX)) as u16;
            count
        };
        let size = TerminalSize {
            width: cells(viewport.0, cell.0),
            height: cells(viewport.1, cell.1),
        };
        (size.width > 0 && size.height > 0).then_some(size)
    }

    /// Lines of history a vertical wheel movement of `delta` pixels scrolls
    /// through, for lines `line_height` pixels high: wheel deltas scroll down,
    /// history is up, and every movement moves a line or more.
    #[must_use]
    pub fn wheel_lines(delta: f64, line_height: f64) -> isize {
        if delta == 0.0 {
            return 0;
        }
        let lines = -delta / line_height.max(1.0);
        let lines = if lines.abs() < 1.0 {
            lines.signum()
        } else {
            lines.round()
        };
        #[expect(
            clippy::cast_possible_truncation,
            reason = "wheel steps are a few lines"
        )]
        let lines = lines as isize;
        lines
    }

    /// Scrolls the view `lines` lines back into history (negative: forward).
    /// Returns whether the view moved.
    pub fn scroll(&mut self, lines: isize) -> bool {
        let screen = self.parser.screen_mut();
        let before = screen.scrollback();
        screen.set_scrollback(before.saturating_add_signed(lines));
        screen.scrollback() != before
    }

    /// Returns to the live screen and encodes `key`; see [`Key::encode`].
    pub fn key(&mut self, key: &Key<'_>) -> Option<Vec<u8>> {
        let bytes = key.encode(self.parser.screen().application_cursor())?;
        self.parser.screen_mut().set_scrollback(0);
        Some(bytes)
    }

    /// Returns to the live screen and encodes pasted text, bracketed when the
    /// program asked for it so it is not run as typed commands. Bracketed text
    /// loses its escape characters, so it cannot end the bracket early.
    pub fn paste(&mut self, text: &str) -> Vec<u8> {
        let screen = self.parser.screen_mut();
        screen.set_scrollback(0);
        let text = text.replace("\r\n", "\r").replace('\n', "\r");
        if screen.bracketed_paste() {
            let text = text.replace('\x1b', "");
            format!("\x1b[200~{text}\x1b[201~").into_bytes()
        } else {
            text.into_bytes()
        }
    }

    /// The visible screen as HTML: one line per row, with `span`s classed for
    /// colored or emphasized text and the cursor (see `.exec-screen` in
    /// `components.css`).
    #[must_use]
    pub fn html(&self) -> String {
        let screen = self.parser.screen();
        let (rows, cols) = screen.size();
        let cursor =
            (!screen.hide_cursor() && screen.scrollback() == 0).then(|| screen.cursor_position());
        let mut html = String::new();
        for row in 0..rows {
            let mut run = (String::new(), String::new());
            for col in 0..cols {
                let Some(cell) = screen.cell(row, col) else {
                    continue;
                };
                if cell.is_wide_continuation() {
                    continue;
                }
                let classes = classes(cell, cursor == Some((row, col)));
                if classes != run.0 {
                    push_run(&mut html, &run);
                    run = (classes, String::new());
                }
                match cell.contents() {
                    "" => run.1.push(' '),
                    text => escape(&mut run.1, text),
                }
            }
            push_run(&mut html, &run);
            html.push('\n');
        }
        html
    }
}

/// Appends one run of text, in a span when it is styled.
fn push_run(html: &mut String, (classes, text): &(String, String)) {
    if classes.is_empty() {
        html.push_str(text);
    } else {
        html.extend([r#"<span class=""#, classes, r#"">"#, text, "</span>"]);
    }
}

/// Escapes text for HTML element content.
fn escape(html: &mut String, text: &str) {
    for char in text.chars() {
        match char {
            '&' => html.push_str("&amp;"),
            '<' => html.push_str("&lt;"),
            '>' => html.push_str("&gt;"),
            char => html.push(char),
        }
    }
}

/// CSS classes for a cell; empty for default text. Inverse video and the
/// cursor swap the foreground and background. The dashboard's content security
/// policy forbids inline styles, so the stylesheet defines every class.
fn classes(cell: &vt100::Cell, cursor: bool) -> String {
    let (mut fg, mut bg) = (
        Paint::of(cell.fgcolor(), Paint::Foreground),
        Paint::of(cell.bgcolor(), Paint::Background),
    );
    if cell.inverse() != cursor {
        std::mem::swap(&mut fg, &mut bg);
    }
    let mut classes = Vec::new();
    if fg != Paint::Foreground {
        classes.push(format!("tf-{}", fg.name()));
    }
    if bg != Paint::Background {
        classes.push(format!("tb-{}", bg.name()));
    }
    for (set, class) in [
        (cell.bold(), "t-bold"),
        (cell.dim(), "t-dim"),
        (cell.italic(), "t-italic"),
        (cell.underline(), "t-underline"),
    ] {
        if set {
            classes.push(class.to_owned());
        }
    }
    classes.join(" ")
}

/// A color the stylesheet defines: the terminal's default foreground or
/// background, or one of the 16 named colors, which follow the theme.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Paint {
    /// The terminal's default foreground.
    Foreground,
    /// The terminal's default background.
    Background,
    /// One of the 16 named colors, by its index.
    Named(u8),
}

/// xterm's 16 named colors, for matching other colors to the nearest one.
const NAMED: [[u8; 3]; 16] = [
    [0, 0, 0],
    [205, 0, 0],
    [0, 205, 0],
    [205, 205, 0],
    [0, 0, 238],
    [205, 0, 205],
    [0, 205, 205],
    [229, 229, 229],
    [127, 127, 127],
    [255, 0, 0],
    [0, 255, 0],
    [255, 255, 0],
    [92, 92, 255],
    [255, 0, 255],
    [0, 255, 255],
    [255, 255, 255],
];

impl Paint {
    /// Resolves a cell color, with `default` for [`Color::Default`]. The rest
    /// of the 256-color palette and RGB colors show as the nearest named color.
    fn of(color: Color, default: Self) -> Self {
        match color {
            Color::Default => default,
            Color::Idx(index @ 0..16) => Self::Named(index),
            Color::Idx(index) => Self::nearest(Self::indexed(index)),
            Color::Rgb(red, green, blue) => Self::nearest([red, green, blue]),
        }
    }

    /// RGB of an entry of xterm's 256-color palette past the named colors:
    /// a 6×6×6 cube, then a gray ramp.
    fn indexed(index: u8) -> [u8; 3] {
        let level = |value: u8| if value == 0 { 0 } else { 55 + 40 * value };
        match index {
            16..232 => {
                let index = index - 16;
                [level(index / 36), level(index / 6 % 6), level(index % 6)]
            }
            _ => [8 + 10 * index.saturating_sub(232); 3],
        }
    }

    /// The named color closest to `rgb`.
    fn nearest(rgb: [u8; 3]) -> Self {
        let distance = |named: &[u8; 3]| -> u32 {
            named
                .iter()
                .zip(rgb)
                .map(|(&a, b)| u32::from(a.abs_diff(b)).pow(2))
                .sum()
        };
        let index = (0..16u8)
            .min_by_key(|&index| distance(&NAMED[usize::from(index)]))
            .unwrap_or(0);
        Self::Named(index)
    }

    /// Class name suffix: `fg`, `bg`, or the color's number.
    fn name(self) -> String {
        match self {
            Self::Foreground => "fg".into(),
            Self::Background => "bg".into(),
            Self::Named(index) => index.to_string(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIZE: TerminalSize = TerminalSize {
        width: 10,
        height: 2,
    };

    #[test]
    fn command_lines_split_like_a_shell() {
        let command = parse_command(r#"psql -c 'select 1' "a b"\ c"#).expect("the command parses");
        assert_eq!(command.as_slice(), ["psql", "-c", "select 1", "a b c"]);
        assert_eq!(parse_command("sh -c 'x"), Err(CommandLineError::Unbalanced));
        assert!(matches!(
            parse_command("  "),
            Err(CommandLineError::Empty(_))
        ));
    }

    #[test]
    fn keys_encode_like_xterm() {
        let key = |key, ctrl, alt| Key {
            key,
            ctrl,
            alt,
            ..Key::default()
        };
        assert_eq!(key("c", true, false).encode(false), Some(vec![3]));
        assert_eq!(key("x", false, true).encode(false), Some(b"\x1bx".to_vec()));
        assert_eq!(key("é", false, false).encode(false), Some("é".into()));
        assert_eq!(
            key("ArrowUp", false, false).encode(false),
            Some(b"\x1b[A".to_vec())
        );
        assert_eq!(
            key("ArrowUp", false, false).encode(true),
            Some(b"\x1bOA".to_vec())
        );
        assert_eq!(
            key("ArrowLeft", true, false).encode(true),
            Some(b"\x1b[1;5D".to_vec())
        );
        assert_eq!(key("Shift", false, false).encode(false), None);
        let copy = Key {
            shift: true,
            ..key("C", true, false)
        };
        assert_eq!(copy.encode(false), None);
    }

    #[test]
    fn characters_typed_with_altgr_or_option_are_plain_text() {
        let key = |key, ctrl, alt| Key {
            key,
            ctrl,
            alt,
            ..Key::default()
        };
        assert_eq!(
            key("@", true, true).on_layout(true, false).encode(false),
            Some(b"@".to_vec())
        );
        assert_eq!(
            key("@", false, true).on_layout(false, true).encode(false),
            Some(b"@".to_vec())
        );
        assert_eq!(
            key("ArrowLeft", false, true)
                .on_layout(false, true)
                .encode(false),
            Some(b"\x1b[1;3D".to_vec())
        );
        assert_eq!(
            key("b", false, true).on_layout(false, false).encode(false),
            Some(b"\x1bb".to_vec())
        );
    }

    #[test]
    fn the_screen_fits_whole_cells_and_ignores_hidden_viewports() {
        assert_eq!(
            Terminal::fitting((805, 399), (10.0, 20.0)),
            Some(TerminalSize {
                width: 80,
                height: 19
            })
        );
        assert_eq!(Terminal::fitting((0, 0), (0.0, 0.0)), None);
        assert_eq!(Terminal::fitting((805, 0), (10.0, 20.0)), None);
    }

    #[test]
    fn every_wheel_movement_scrolls_at_least_a_line_towards_history_when_up() {
        assert_eq!(Terminal::wheel_lines(-3.0, 16.0), 1);
        assert_eq!(Terminal::wheel_lines(3.0, 16.0), -1);
        assert_eq!(Terminal::wheel_lines(-100.0, 16.0), 6);
        assert_eq!(Terminal::wheel_lines(0.0, 16.0), 0);
    }

    #[test]
    fn output_renders_as_escaped_styled_html() {
        let mut terminal = Terminal::new(SIZE, true);
        drop(terminal.write(b"\x1b[31m<a>\x1b[0m&\x1b[?25l"));
        assert_eq!(
            terminal.html(),
            "<span class=\"tf-1\">&lt;a&gt;</span>&amp;      \n          \n"
        );
    }

    #[test]
    fn colors_beyond_the_named_ones_show_as_the_nearest() {
        let mut terminal = Terminal::new(SIZE, true);
        drop(terminal.write(b"\x1b[38;5;196ma\x1b[38;2;0;250;10mb\x1b[0m"));
        assert_eq!(
            terminal
                .html()
                .lines()
                .next()
                .expect("the iterator has an item"),
            r#"<span class="tf-9">a</span><span class="tf-10">b</span><span class="tf-bg tb-fg"> </span>       "#
        );
    }

    #[test]
    fn output_without_a_terminal_returns_to_the_line_start() {
        let mut terminal = Terminal::new(SIZE, false);
        drop(terminal.write(b"ab\ncd"));
        assert!(terminal.html().starts_with("ab        \ncd"));
    }

    #[test]
    fn queries_are_answered_even_when_split_across_output() {
        let mut terminal = Terminal::new(SIZE, true);
        assert_eq!(terminal.write(b"ab\x1b["), b"");
        assert_eq!(terminal.write(b"6n"), b"\x1b[1;3R");
        assert_eq!(terminal.write(b"\x1b[c"), b"\x1b[?1;2c");
        assert_eq!(terminal.write(b"\r1234567890\x1b[6n"), b"\x1b[1;10R");
    }

    #[test]
    fn pastes_are_bracketed_on_request() {
        let mut terminal = Terminal::new(SIZE, true);
        assert_eq!(terminal.paste("a\nb"), b"a\rb");
        drop(terminal.write(b"\x1b[?2004h"));
        assert_eq!(terminal.paste("a"), b"\x1b[200~a\x1b[201~");
        assert_eq!(
            terminal.paste("a\x1b[201~\nrm"),
            b"\x1b[200~a[201~\rrm\x1b[201~"
        );
    }
}
