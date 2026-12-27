//! The terminal kinds the Station and an Agent handler share: [`AgentTerminal`], the object
//! handle a handler starts its harness through, and [`TerminalRun`], one running program, with
//! the values they carry ([`Spec`], [`ExitInfo`]) and [`JsonLines`], which reads a harness's
//! output as the JSON values it wrote one per line.
//!
//! A [`TerminalRun`] is a guatiao kind: slot order is the ABI, so append, never reorder.

use crate::{Limit, OpaqueJson};
use guatiao::library::{Object, ProviderError};
use guatiao::{FromValue, Schema, ToValue, Value};

/// What to start. Crosses as a value: `{"argv": [..], "cwd": .., "env": {..},
/// "rows": .., "cols": ..}`.
#[derive(ToValue, FromValue, Schema, Debug, Clone, PartialEq)]
#[map(crate = ::guatiao)]
pub struct Spec {
    /// The program and its arguments, one element each; never re-split by a shell.
    pub argv: Vec<String>,
    /// Working directory; absent inherits the supervisor's.
    pub cwd: Option<String>,
    /// The whole environment; absent inherits the supervisor's.
    pub env: Option<std::collections::BTreeMap<String, String>>,
    #[map(default = 24)]
    pub rows: u16,
    #[map(default = 80)]
    pub cols: u16,
}

/// How a program ended, or that it has not. At most one of `code` and `signal` is set,
/// and neither while `running`.
#[derive(ToValue, FromValue, Schema, Debug, Clone, Copy, PartialEq, Eq, Default)]
#[map(crate = ::guatiao)]
pub struct ExitInfo {
    pub running: bool,
    pub code: Option<i64>,
    pub signal: Option<i64>,
}

/// An [`ExitInfo::code`] as a person reads it: the number, followed for a negative one by its
/// 32-bit value in hex, which is how Windows names an NTSTATUS (`-1073741510 (0xC000013A)`).
pub fn exit_code_text(code: i64) -> String {
    match i32::try_from(code) {
        Ok(signed) if signed < 0 => format!("{code} ({:#010X})", signed.cast_unsigned()),
        _ => code.to_string(),
    }
}

/// `read` answers this when nothing arrived within the timeout.
pub const READ_TIMED_OUT: i64 = -1;

/// The widest terminal every provider accepts: ConPTY takes its size as signed 16-bit
/// numbers. A handler whose harness writes one JSON value per line asks for it, so that few
/// lines wrap; [`JsonLines`] rejoins the ones that still do.
pub const STREAM_COLS: u16 = 32767;

/// `bytes` without terminal control sequences: CSI (`ESC [ ... final`), OSC (`ESC ] ...`,
/// ended by BEL, `ESC \` or a line break) and two-byte escapes. Other bytes, line breaks
/// included, are kept. A CSI with more than `csi_bytes` parameter and intermediate bytes is
/// not a sequence, and only its `ESC [` is dropped.
pub fn strip_controls(bytes: &[u8], csi_bytes: Limit) -> Vec<u8> {
    let mut visible = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        match control(&bytes[index..], csi_bytes) {
            Some((len, _)) => index += len,
            None => {
                visible.push(bytes[index]);
                index += 1;
            }
        }
    }
    visible
}

/// What a control sequence does, as far as reading lines goes.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Control {
    /// Select graphic rendition (`ESC [ ... m`): colours, nothing else.
    Sgr,
    /// A move to another row (CUP, HVP, CNL, CPL, VPA, IND, NEL, RI).
    RowMove,
    Other,
}

/// The length of the control sequence `bytes` starts with, and what it does; `None` when it
/// starts with none. A CSI ends at its final byte, or before the first byte no CSI can hold;
/// an OSC ends at BEL, `ESC \` or before a line break; either runs at most to the end.
fn control(bytes: &[u8], csi_bytes: Limit) -> Option<(usize, Control)> {
    if bytes.first() != Some(&0x1b) {
        return None;
    }
    match bytes.get(1).copied() {
        None => Some((1, Control::Other)),
        Some(b'[') => {
            for (at, byte) in bytes.iter().enumerate().skip(2) {
                if !csi_bytes.allows(at - 2) {
                    return Some((2, Control::Other));
                }
                match byte {
                    0x40..=0x7e => {
                        let kind = match byte {
                            b'm' => Control::Sgr,
                            b'H' | b'f' | b'E' | b'F' | b'd' => Control::RowMove,
                            _ => Control::Other,
                        };
                        return Some((at + 1, kind));
                    }
                    0x20..=0x3f => {}
                    _ => return Some((at, Control::Other)),
                }
            }
            Some((bytes.len(), Control::Other))
        }
        Some(b']') => {
            let mut index = 2;
            while index < bytes.len() {
                match bytes[index] {
                    0x07 => return Some((index + 1, Control::Other)),
                    b'\r' | b'\n' => return Some((index, Control::Other)),
                    0x1b if bytes.get(index + 1) == Some(&b'\\') => {
                        return Some((index + 2, Control::Other));
                    }
                    _ => index += 1,
                }
            }
            Some((bytes.len(), Control::Other))
        }
        Some(byte) => Some((
            2,
            if matches!(byte, b'D' | b'E' | b'M') {
                Control::RowMove
            } else {
                Control::Other
            },
        )),
    }
}

/// One line of a harness's output, as [`JsonLines`] splits it.
#[derive(Debug, Clone, PartialEq)]
pub enum StreamLine {
    /// A JSON object or array, with its text (terminal controls removed).
    Json {
        value: OpaqueJson,
        text: Vec<u8>,
        /// Whether the text was rebuilt rather than read as written: joined from a line the
        /// terminal broke, or with a control other than SGR removed from inside it. A caller
        /// that acts on the exact text (an approval) can refuse such a line.
        rebuilt: bool,
    },
    /// Anything else, trimmed and with terminal controls removed; never empty.
    Text(String),
}

/// Splits a terminal's output into the JSON values a harness wrote one per line.
///
/// A pseudo-terminal is not a pipe: ConPTY on Windows renders the console it hosts, so its
/// output carries mode and title sequences before and between lines, may move the cursor to
/// the next row instead of writing a line break, and breaks a line longer than the terminal
/// is wide (`\r\n`, then a cursor move). Lines are therefore cut at line breaks and at cursor
/// moves to another row, stripped of controls, and a line that is the start of a JSON value
/// but not the whole of it is joined with the lines that follow until it parses, up to
/// [`TerminalOutputLimits::json_line_bytes`] bytes; past it, what was held is handed over as
/// text. JSON text cannot hold a raw line break or `ESC`, so neither join nor strip changes a
/// value the harness wrote; such a line is still marked [`StreamLine::Json::rebuilt`].
#[derive(Debug)]
pub struct JsonLines {
    limits: TerminalOutputLimits,
    /// Output not yet ended by a line break.
    buffer: Vec<u8>,
    /// The start of a JSON value whose rest has not arrived.
    held: Option<Held>,
    ready: std::collections::VecDeque<StreamLine>,
}

/// A JSON value's start, and how far its brackets are open.
#[derive(Debug, Default)]
struct Held {
    text: Vec<u8>,
    depth: Depth,
}

/// Bracket depth of JSON text read so far, outside strings.
#[derive(Debug, Default, Clone, Copy)]
struct Depth {
    open: usize,
    in_string: bool,
    escaped: bool,
}

impl Depth {
    /// Reads `bytes`; whether the outermost bracket closed in them.
    fn closes(&mut self, bytes: &[u8]) -> bool {
        let mut closed = false;
        for &byte in bytes {
            if self.in_string {
                match (self.escaped, byte) {
                    (true, _) => self.escaped = false,
                    (false, b'\\') => self.escaped = true,
                    (false, b'"') => self.in_string = false,
                    _ => {}
                }
                continue;
            }
            match byte {
                b'"' => self.in_string = true,
                b'{' | b'[' => self.open += 1,
                b'}' | b']' => {
                    self.open = self.open.saturating_sub(1);
                    closed |= self.open == 0;
                }
                _ => {}
            }
        }
        closed
    }
}

/// A piece of a line: its visible bytes, and the offsets in them where a control other than
/// SGR or a row move was removed.
struct Piece<'a> {
    bytes: &'a [u8],
    removed: &'a [usize],
}

impl JsonLines {
    /// An empty splitter, holding lines and control sequences within `limits`.
    pub fn new(limits: &TerminalOutputLimits) -> Self {
        Self {
            limits: limits.clone(),
            buffer: Vec::new(),
            held: None,
            ready: std::collections::VecDeque::new(),
        }
    }

    /// Adds output as read from the terminal.
    pub fn push(&mut self, bytes: &[u8]) {
        self.buffer.extend_from_slice(bytes);
        let Some(end) = self.buffer.iter().rposition(|byte| *byte == b'\n') else {
            return;
        };
        let rest = self.buffer.split_off(end + 1);
        let complete = std::mem::replace(&mut self.buffer, rest);
        self.cut(&complete);
    }

    /// The next whole line, if one has arrived.
    pub fn next_line(&mut self) -> Option<StreamLine> {
        self.ready.pop_front()
    }

    /// Everything still held, once no more output can arrive: the unended last line, and a
    /// JSON value that never completed, as text.
    pub fn finish(&mut self) -> Option<StreamLine> {
        if !self.buffer.is_empty() {
            let rest = std::mem::take(&mut self.buffer);
            self.cut(&rest);
        }
        if let Some(held) = self.held.take() {
            self.push_text(&held.text);
        }
        self.ready.pop_front()
    }

    /// Cuts `bytes` at line breaks and row moves and takes each piece.
    fn cut(&mut self, bytes: &[u8]) {
        let mut line = Vec::new();
        let mut removed = Vec::new();
        let mut index = 0;
        while index < bytes.len() {
            if let Some((len, kind)) = control(&bytes[index..], self.limits.csi_bytes) {
                match kind {
                    Control::RowMove => self.take_piece(&mut line, &mut removed),
                    Control::Other => removed.push(line.len()),
                    Control::Sgr => {}
                }
                index += len;
                continue;
            }
            match bytes[index] {
                b'\n' => self.take_piece(&mut line, &mut removed),
                // JSON text holds no raw CR either; ConPTY ends a broken line with CRLF.
                b'\r' => {}
                byte => line.push(byte),
            }
            index += 1;
        }
        self.take_piece(&mut line, &mut removed);
    }

    fn take_piece(&mut self, line: &mut Vec<u8>, removed: &mut Vec<usize>) {
        self.take(Piece {
            bytes: line,
            removed,
        });
        line.clear();
        removed.clear();
    }

    /// Takes one piece of a line. A piece that continues a held value is joined untrimmed,
    /// since a break inside a string may fall among its spaces, and the held value is parsed
    /// again only when the piece closes its outermost bracket.
    fn take(&mut self, piece: Piece<'_>) {
        if let Some(mut held) = self.held.take() {
            let closes = held.depth.closes(piece.bytes);
            held.text.extend_from_slice(piece.bytes);
            let parsed = if closes {
                parse(&held.text)
            } else {
                Parsed::Incomplete
            };
            match parsed {
                Parsed::Value(value) => {
                    let mut text = held.text;
                    text.truncate(text.trim_ascii_end().len());
                    self.ready.push_back(StreamLine::Json {
                        value,
                        text,
                        rebuilt: true,
                    });
                    return;
                }
                // A whole value of its own means the held start was never finished.
                Parsed::Incomplete
                    if self.limits.json_line_bytes.allows(held.text.len())
                        && !is_whole_value(piece.bytes.trim_ascii()) =>
                {
                    self.held = Some(held);
                    return;
                }
                _ => {
                    let start = held.text.len() - piece.bytes.len();
                    self.push_text(&held.text[..start]);
                }
            }
        }
        // The end stays: a value broken at the terminal's width may end in spaces of a string.
        let skipped = piece.bytes.len() - piece.bytes.trim_ascii_start().len();
        let line = &piece.bytes[skipped..];
        if line.is_empty() {
            return;
        }
        if !matches!(line[0], b'{' | b'[') {
            self.push_text(line);
            return;
        }
        match parse(line) {
            Parsed::Value(value) => {
                let end = skipped + line.trim_ascii_end().len();
                let rebuilt = piece.removed.iter().any(|&at| at > skipped && at < end);
                self.ready.push_back(StreamLine::Json {
                    value,
                    text: line.trim_ascii_end().to_vec(),
                    rebuilt,
                });
            }
            Parsed::Incomplete => {
                let mut depth = Depth::default();
                depth.closes(line);
                self.held = Some(Held {
                    text: line.to_vec(),
                    depth,
                });
            }
            Parsed::Invalid => self.push_text(line),
        }
    }

    fn push_text(&mut self, bytes: &[u8]) {
        let text = String::from_utf8_lossy(bytes).trim().to_owned();
        if !text.is_empty() {
            self.ready.push_back(StreamLine::Text(text));
        }
    }
}

enum Parsed {
    Value(OpaqueJson),
    Incomplete,
    Invalid,
}

fn is_whole_value(line: &[u8]) -> bool {
    matches!(line.first(), Some(b'{' | b'['))
        && serde_json::from_slice::<serde::de::IgnoredAny>(line).is_ok()
}

fn parse(bytes: &[u8]) -> Parsed {
    match serde_json::from_slice(bytes) {
        Ok(value) => Parsed::Value(value),
        Err(error) if error.is_eof() => Parsed::Incomplete,
        Err(_) => Parsed::Invalid,
    }
}

/// The object handle AgentHandlers use to ask AI6's selected terminal provider to spawn.
#[guatiao::kind(object, name = "ai6_agent_terminal")]
pub trait AgentTerminal: Send + Sync {
    /// Starts a terminal process through AI6's selected Terminal provider.
    fn spawn(&self, spec: &Value) -> Result<Object<dyn TerminalRun>, ProviderError>;
    /// Starts a command the handler runs for itself, through the same provider: its output goes
    /// to the handler alone, never to the Run's viewers, its watchdog or operator input. For
    /// a probe, whose output can hold what no viewer may read.
    fn spawn_private(&self, spec: &Value) -> Result<Object<dyn TerminalRun>, ProviderError>;
}

/// One running program on one terminal. Every slot takes `&self`, so a caller may
/// write, resize or kill from one thread while another blocks in `read`.
#[guatiao::kind(object, name = "ai6_terminal_run")]
pub trait TerminalRun: Send + Sync {
    /// The program's process id, on the machine of whoever asks; `0` when it has none there.
    fn pid(&self) -> i64;
    /// Copies output into `dst`: the byte count, `0` once no more can ever arrive, or
    /// [`READ_TIMED_OUT`] after `timeout_ms` milliseconds with nothing. A provider whose
    /// output can stay open after its program has exited (ConPTY) answers `0` once the program
    /// has exited and its output is drained.
    fn read(&self, dst: &mut [u8], timeout_ms: i64) -> Result<i64, ProviderError>;
    /// Input, as typed at the terminal; all of it, or an error.
    fn write(&self, data: &[u8]) -> Result<(), ProviderError>;
    fn resize(&self, rows: i64, cols: i64) -> Result<(), ProviderError>;
    /// Ends the program and every process it started. Idempotent.
    fn kill(&self) -> Result<(), ProviderError>;
    /// Waits up to `timeout_ms` (0 polls) and answers an [`ExitInfo`] as a value.
    fn exit_status(&self, timeout_ms: i64) -> Result<Value, ProviderError>;
}

const MIB: u64 = 1024 * 1024;

/// `[terminal_output]`.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq, ToValue, FromValue, Schema, coqui_builder::Describe)]
#[map(deny_unknown_fields)]
pub struct TerminalOutputLimits {
    /// Bytes of one line of a JSON harness's output held while the rest arrives.
    #[schema(title = "Longest line of JSON output", format = "bytes")]
    #[map(default = TerminalOutputLimits::default().json_line_bytes)]
    pub json_line_bytes: Limit,
    /// Bytes of one terminal control sequence before it is read as text.
    #[schema(title = "Longest terminal control sequence", format = "bytes")]
    #[map(default = TerminalOutputLimits::default().csi_bytes)]
    pub csi_bytes: Limit,
}

impl Default for TerminalOutputLimits {
    fn default() -> Self {
        Self {
            json_line_bytes: Limit::at(64 * MIB),
            csi_bytes: Limit::at(64),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_negative_exit_code_is_also_shown_as_windows_names_it() {
        assert_eq!(exit_code_text(3), "3");
        assert_eq!(exit_code_text(-1), "-1 (0xFFFFFFFF)");
        assert_eq!(exit_code_text(-1_073_741_510), "-1073741510 (0xC000013A)");
        assert_eq!(exit_code_text(i64::MIN), i64::MIN.to_string());
    }

    // A changed required signature affects every built terminal provider.
    #[test]
    fn floor_hashes_are_pinned() {
        assert_eq!(TerminalRunVtable::FLOOR_HASH, 3148381037);
    }

    fn lines_of(chunks: &[&[u8]]) -> Vec<StreamLine> {
        let mut lines = JsonLines::new(&TerminalOutputLimits::default());
        let mut out = Vec::new();
        for chunk in chunks {
            lines.push(chunk);
            out.extend(std::iter::from_fn(|| lines.next_line()));
        }
        out.extend(std::iter::from_fn(|| lines.finish()));
        out
    }

    fn json(text: &str) -> StreamLine {
        StreamLine::Json {
            value: serde_json::from_str(text).unwrap(),
            text: text.as_bytes().to_vec(),
            rebuilt: false,
        }
    }

    fn rebuilt(text: &str) -> StreamLine {
        StreamLine::Json {
            value: serde_json::from_str(text).unwrap(),
            text: text.as_bytes().to_vec(),
            rebuilt: true,
        }
    }

    // ConPTY's start-up sequences (Windows 11), as they precede a harness's first line.
    const CONPTY_START: &[u8] =
        b"\x1b[?9001h\x1b[?1004h\x1b[m\x1b]0;C:\\tools\\codex.exe\x07\x1b[?25h\x1b[?25l\r\n";

    #[test]
    fn json_lines_ignore_the_controls_conpty_writes_before_and_between_lines() {
        let mut stream = CONPTY_START.to_vec();
        stream.extend_from_slice(b"{\"id\":1}\r\n\x1b[?25h{\"id\":2}\x1b[m\r\n");
        assert_eq!(
            lines_of(&[&stream]),
            [json("{\"id\":1}"), json("{\"id\":2}")]
        );
    }

    #[test]
    fn json_lines_cut_at_a_cursor_move_to_another_row() {
        assert_eq!(
            lines_of(&[b"{\"a\":1}\x1b[8;1H{\"b\":2}\x1b[11;1H\r\n"]),
            [json("{\"a\":1}"), json("{\"b\":2}")]
        );
    }

    /// ConPTY breaks a line longer than the terminal is wide as CRLF, a move back to the last
    /// column of the row above and that column's character (Windows 11, 32767 columns).
    #[test]
    fn json_lines_rejoin_a_line_the_terminal_broke() {
        let text = format!("{{\"text\":\"{}  {}\"}}", "x".repeat(40), "y".repeat(40));
        let (head, tail) = text.split_at(30);
        let (last, tail) = tail.split_at(1);
        let broken = format!("{head}\r\n\x1b[23;32767H{last}{tail}\r\n");
        assert_eq!(lines_of(&[broken.as_bytes()]), [rebuilt(&text)]);

        let at_spaces = text.find("  ").unwrap() + 1;
        let (head, tail) = text.split_at(at_spaces);
        let broken = format!("{head}\r\n{tail}\r\n");
        assert_eq!(
            lines_of(&[broken.as_bytes()]),
            [rebuilt(&text)],
            "spaces at the break are kept"
        );
    }

    #[test]
    fn a_control_inside_a_line_marks_it_rebuilt_unless_it_is_only_colour() {
        assert_eq!(
            lines_of(&[b"\x1b[?25l{\"a\":\x1b[?25h1}\x1b[?25l\r\n"]),
            [rebuilt("{\"a\":1}")]
        );
        assert_eq!(
            lines_of(&[b"\x1b[?25l{\"a\":\x1b[31m1\x1b[0m}\x1b[?25h\r\n"]),
            [json("{\"a\":1}")],
            "colour, and controls before and after the value, change nothing"
        );
    }

    #[test]
    fn an_unended_osc_or_csi_stops_at_the_line_break() {
        assert_eq!(
            lines_of(&[b"\x1b]0;title with no end\r\n{\"a\":1}\r\n"]),
            [json("{\"a\":1}")]
        );
        assert_eq!(
            lines_of(&[b"\x1b[\r\n{\"a\":1}\r\n"]),
            [json("{\"a\":1}")],
            "a CSI cut short does not swallow the next line's brace"
        );
        let run = format!("\x1b[{}m", "0;".repeat(40));
        assert_eq!(
            strip_controls(run.as_bytes(), Limit::at(64)),
            format!("{}m", "0;".repeat(40)).as_bytes(),
            "past 64 bytes it is not a sequence: only its ESC [ goes"
        );
    }

    #[test]
    fn a_held_value_is_parsed_again_only_when_its_brackets_close() {
        let mut depth = Depth::default();
        assert!(!depth.closes(br#"{"a":"}]\"{","b":["#));
        assert!(!depth.closes(b"1,2"));
        assert!(!depth.closes(b"]"));
        assert!(
            depth.closes(b"}"),
            "strings and escaped quotes do not count"
        );

        // A long line broken many times still arrives whole, one parse at the end.
        let text = format!("{{\"t\":\"{}\"}}", "x".repeat(2_000_000));
        let broken = text
            .as_bytes()
            .chunks(32_767)
            .map(|piece| [piece, b"\r\n".as_slice()].concat())
            .collect::<Vec<_>>()
            .concat();
        assert_eq!(lines_of(&[&broken]), [rebuilt(&text)]);
    }

    #[test]
    fn json_lines_arrive_whole_whatever_the_chunks() {
        let mut stream = CONPTY_START.to_vec();
        stream.extend_from_slice(b"{\"type\":\"system\",\"run_id\":\"s-1\"}\r\n");
        stream.extend_from_slice(
            "{\"type\":\"result\",\"result\":\"d\u{e9}j\u{e0}\"}\r\n".as_bytes(),
        );
        let chunks = stream.chunks(1).collect::<Vec<_>>();
        assert_eq!(
            lines_of(&chunks),
            [
                json("{\"type\":\"system\",\"run_id\":\"s-1\"}"),
                json("{\"type\":\"result\",\"result\":\"d\u{e9}j\u{e0}\"}"),
            ]
        );
    }

    #[test]
    fn json_lines_hand_over_other_output_as_text() {
        assert_eq!(
            lines_of(&[b"\x1b[31mwarning: slow\x1b[0m\r\n42\r\n{not json}\r\n{\"ok\":true}\r\n"]),
            [
                StreamLine::Text("warning: slow".to_owned()),
                StreamLine::Text("42".to_owned()),
                StreamLine::Text("{not json}".to_owned()),
                json("{\"ok\":true}"),
            ]
        );
    }

    #[test]
    fn an_unfinished_value_gives_way_to_a_whole_one_and_ends_as_text() {
        assert_eq!(
            lines_of(&[b"{\"cut\":\"off\r\n{\"next\":1}\r\n{\"tail\":"]),
            [
                StreamLine::Text("{\"cut\":\"off".to_owned()),
                json("{\"next\":1}"),
                StreamLine::Text("{\"tail\":".to_owned()),
            ]
        );
    }

    #[test]
    fn strip_controls_keeps_text_and_line_breaks() {
        assert_eq!(
            strip_controls(
                b"\x1b[31mred\x1b[0m\r\n\x1b]0;title\x07ok\x1b]2;t\x1b\\!\x1b=",
                Limit::at(64)
            ),
            b"red\r\nok!"
        );
    }
}
