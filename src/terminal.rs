//! What the terminal says its colors are, so that the pane can mix shades
//! of them. A terminal that doesn't say is drawn on with its named colors
//! only.

use std::io::{self, IsTerminal, Write};
use std::time::{Duration, Instant};

/// A color as its red, green and blue parts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rgb(pub u8, pub u8, pub u8);

/// The colors of the terminal's theme.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Colors {
    pub background: Rgb,
    pub foreground: Rgb,
    pub red: Rgb,
    pub green: Rgb,
    pub yellow: Rgb,
    pub magenta: Rgb,
    pub cyan: Rgb,
}

/// Asks for the background, the foreground, and the first six colors after
/// black. What the terminal is, asked last, is a question every terminal
/// answers, so its answer says the others have been answered or won't be.
const QUESTIONS: &str =
    "\x1b]11;?\x07\x1b]10;?\x07\x1b]4;1;?\x07\x1b]4;2;?\x07\x1b]4;3;?\x07\x1b]4;5;?\x07\x1b]4;6;?\x07\x1b[c";

/// How long the terminal has to answer. Only a terminal that answers
/// nothing at all is waited on for this long.
const PATIENCE: Duration = Duration::from_secs(1);

/// The terminal's colors, if it shows 24-bit color and says what its own
/// are. This reads the answers from the keyboard's stream, so it is called
/// in raw mode and before anything else reads keys.
pub fn colors() -> Option<Colors> {
    let full_color = std::env::var("COLORTERM").is_ok_and(|value| value == "truecolor" || value == "24bit");
    if !full_color || !io::stdin().is_terminal() || !io::stdout().is_terminal() {
        return None;
    }
    let mut out = io::stdout().lock();
    out.write_all(QUESTIONS.as_bytes()).ok()?;
    out.flush().ok()?;
    parse(&answers(PATIENCE))
}

/// What the terminal writes back, up to the end of its last answer or
/// until `patience` runs out.
fn answers(patience: Duration) -> String {
    let until = Instant::now() + patience;
    let mut answers = Vec::new();
    let mut chunk = [0u8; 256];
    while !answered_last(&answers) {
        let left = until.saturating_duration_since(Instant::now());
        if left.is_zero() {
            break;
        }
        let mut stdin = libc::pollfd { fd: libc::STDIN_FILENO, events: libc::POLLIN, revents: 0 };
        // SAFETY: `stdin` is one valid pollfd, and `chunk` is writable for
        // the length given.
        let read = unsafe {
            if libc::poll(&mut stdin, 1, left.as_millis() as libc::c_int) <= 0 {
                break;
            }
            libc::read(libc::STDIN_FILENO, chunk.as_mut_ptr().cast(), chunk.len())
        };
        if read <= 0 {
            break;
        }
        answers.extend_from_slice(&chunk[..read as usize]);
    }
    String::from_utf8_lossy(&answers).into_owned()
}

/// Whether the answer to what the terminal is has arrived whole: it starts
/// with `ESC [ ?` and ends with a `c`.
fn answered_last(answers: &[u8]) -> bool {
    let start = answers.windows(3).rposition(|window| window == b"\x1b[?");
    start.is_some_and(|start| answers[start..].contains(&b'c'))
}

/// The colors in the terminal's answers. The background and foreground
/// are needed; any other color the terminal left out is a usual one.
fn parse(answers: &str) -> Option<Colors> {
    let (mut background, mut foreground) = (None, None);
    let mut palette = [None; 8];
    for answer in answers.split("\x1b]").skip(1) {
        // An answer ends with a bell or with an escape.
        let answer = answer.split(['\x07', '\x1b']).next().unwrap_or_default();
        let Some((what, color)) = answer.rsplit_once(';') else {
            continue;
        };
        let color = rgb(color);
        match what {
            "11" => background = color,
            "10" => foreground = color,
            _ => {
                let index = what.strip_prefix("4;").and_then(|index| index.parse::<usize>().ok());
                if let Some(slot) = index.and_then(|index| palette.get_mut(index)) {
                    *slot = color;
                }
            }
        }
    }
    Some(Colors {
        background: background?,
        foreground: foreground?,
        red: palette[1].unwrap_or(Rgb(204, 102, 102)),
        green: palette[2].unwrap_or(Rgb(152, 187, 108)),
        yellow: palette[3].unwrap_or(Rgb(229, 192, 123)),
        magenta: palette[5].unwrap_or(Rgb(187, 154, 247)),
        cyan: palette[6].unwrap_or(Rgb(125, 207, 255)),
    })
}

/// A color written as `rgb:RRRR/GGGG/BBBB`, with one to four hex digits
/// for each part.
fn rgb(text: &str) -> Option<Rgb> {
    let mut parts = text.strip_prefix("rgb:")?.split('/').map(|part| {
        let most = match part.len() {
            digits @ 1..=4 => (1u32 << (4 * digits)) - 1,
            _ => return None,
        };
        let value = u32::from_str_radix(part, 16).ok()?;
        Some((value * 255 / most) as u8)
    });
    let color = Rgb(parts.next()??, parts.next()??, parts.next()??);
    parts.next().is_none().then_some(color)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_colors_a_terminal_answers_with() {
        let answers = "\x1b]11;rgb:1313/1313/2020\x07\x1b]10;rgb:d9d9/d4d4/c8c8\x07\x1b]4;2;rgb:9c9c/b5b5/6b6b\x07\x1b[?62;22c";
        let colors = parse(answers).unwrap();
        assert_eq!(colors.background, Rgb(0x13, 0x13, 0x20));
        assert_eq!(colors.foreground, Rgb(0xd9, 0xd4, 0xc8));
        assert_eq!(colors.green, Rgb(0x9c, 0xb5, 0x6b));
        // A color that wasn't answered for is a usual one.
        assert_eq!(colors.red, Rgb(204, 102, 102));
    }

    #[test]
    fn reads_answers_that_end_with_an_escape_and_have_fewer_digits() {
        let colors = parse("\x1b]11;rgb:ff/ff/ff\x1b\\\x1b]10;rgb:0/8/f\x1b\\\x1b[?1;2c").unwrap();
        assert_eq!(colors.background, Rgb(255, 255, 255));
        assert_eq!(colors.foreground, Rgb(0, 136, 255));
    }

    #[test]
    fn has_no_colors_without_both_the_background_and_the_foreground() {
        assert_eq!(parse("\x1b[?62;22c"), None);
        assert_eq!(parse("\x1b]4;2;rgb:9c9c/b5b5/6b6b\x07\x1b[?62;22c"), None);
        assert_eq!(parse("\x1b]11;rgb:1313/1313/2020\x07\x1b[?62;22c"), None);
        assert_eq!(parse("\x1b]11;rgb:1313/1313\x07\x1b]10;rgb:d9d9/d4d4/c8c8\x07"), None);
        assert_eq!(parse("\x1b]11;#131320\x07\x1b]10;rgb:d9d9/d4d4/c8c8\x07"), None);
    }

    #[test]
    fn knows_when_the_last_answer_has_arrived() {
        assert!(!answered_last(b""));
        assert!(!answered_last(b"\x1b]11;rgb:1313/1313/2020\x07"));
        // The `c` of `rgb:cccc` isn't the end of anything.
        assert!(!answered_last(b"\x1b]11;rgb:cccc/cccc/cccc\x07\x1b[?62;2"));
        assert!(answered_last(b"\x1b]11;rgb:1313/1313/2020\x07\x1b[?62;22c"));
        assert!(answered_last(b"\x1b[?62;22c"));
    }
}
