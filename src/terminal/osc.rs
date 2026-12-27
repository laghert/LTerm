//! Skaner znaczników OSC 133 w surowym strumieniu PTY. Bajtów nie zmienia: emulator
//! dostaje wszystko, a tu tylko zbieramy wyjście między startem i końcem polecenia.

/// Więcej wyjścia jednego polecenia nie trzymamy; zostaje końcówka.
const MAX_OUTPUT: usize = 256 * 1024;
const MARK: &[u8] = b"\x1b]133;";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ShellEvent {
    /// Powłoka czeka na polecenie.
    Prompt,
    /// Polecenie ruszyło.
    Start,
    /// Polecenie się skończyło.
    End { exit: i32, output: Vec<u8>, truncated: bool },
}

#[derive(Default)]
pub struct Scanner {
    /// Ile bajtów `MARK` już pasuje.
    matched: usize,
    /// Treść znacznika po `MARK`, gdy go czytamy.
    body: Option<Vec<u8>>,
    capture: Option<Vec<u8>>,
    truncated: bool,
}

impl Scanner {
    pub fn feed(&mut self, bytes: &[u8], out: &mut Vec<ShellEvent>) {
        for &b in bytes {
            if let Some(body) = self.body.as_mut() {
                // BEL albo ESC (początek ST) kończy znacznik.
                if b == 0x07 || b == 0x1b {
                    let body = self.body.take().unwrap_or_default();
                    self.finish(&body, out);
                } else if body.len() < 64 {
                    body.push(b);
                } else {
                    self.body = None;
                }
                continue;
            }
            if b == MARK[self.matched] {
                self.matched += 1;
                if self.matched == MARK.len() {
                    self.matched = 0;
                    self.body = Some(Vec::new());
                }
                continue;
            }
            // Niedopasowany początek znacznika to zwykłe wyjście.
            let pending = std::mem::take(&mut self.matched);
            self.push(&MARK[..pending]);
            if b == MARK[0] {
                self.matched = 1;
            } else {
                self.push(&[b]);
            }
        }
    }

    fn push(&mut self, bytes: &[u8]) {
        let Some(buf) = self.capture.as_mut() else { return };
        buf.extend_from_slice(bytes);
        if buf.len() > MAX_OUTPUT * 2 {
            let cut = buf.len() - MAX_OUTPUT;
            buf.drain(..cut);
            self.truncated = true;
        }
    }

    fn finish(&mut self, body: &[u8], out: &mut Vec<ShellEvent>) {
        match body.first() {
            Some(b'A') => out.push(ShellEvent::Prompt),
            Some(b'C') => {
                self.capture = Some(Vec::new());
                self.truncated = false;
                out.push(ShellEvent::Start);
            }
            Some(b'D') => {
                if let Some(output) = self.capture.take() {
                    let exit = std::str::from_utf8(body)
                        .ok()
                        .and_then(|s| s.split(';').nth(1))
                        .and_then(|s| s.trim().parse().ok())
                        .unwrap_or(0);
                    out.push(ShellEvent::End { exit, output, truncated: self.truncated });
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(chunks: &[&[u8]]) -> Vec<ShellEvent> {
        let mut s = Scanner::default();
        let mut out = Vec::new();
        for c in chunks {
            s.feed(c, &mut out);
        }
        out
    }

    #[test]
    fn captures_output_between_marks_even_when_split() {
        let ev = run(&[b"echo hi\r\n\x1b]13", b"3;C\x07hi \x1b[31mred\x1b[0m\r\n\x1b]1", b"33;D;2\x07\x1b]133;A\x07"]);
        assert_eq!(
            ev,
            vec![
                ShellEvent::Start,
                ShellEvent::End { exit: 2, output: b"hi \x1b[31mred\x1b[0m\r\n".to_vec(), truncated: false },
                ShellEvent::Prompt,
            ]
        );
    }

    #[test]
    fn end_without_start_is_ignored() {
        assert_eq!(run(&[b"\x1b]133;D;0\x07"]), vec![]);
    }
}
