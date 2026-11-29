use serde::{Deserialize, Serialize};

/// Where an rsync stands, from its `--info=progress2` output.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Progress {
    pub percent: u8,
    pub bytes: u64,
    pub bytes_per_sec: u64,
    /// None until rsync has a speed to base an estimate on.
    pub eta_secs: Option<u64>,
}

/// Parses one progress2 line, e.g. `  4,000,000B  66%  2.08MB/s  0:00:01 (xfr#2, to-chk=1/4)`.
/// Older rsync prints the bytes without the `B`.
pub(super) fn parse(line: &str) -> Option<Progress> {
    let mut fields = line.split_whitespace();
    let bytes = fields.next()?.replace(',', "");
    let bytes = bytes.strip_suffix('B').unwrap_or(&bytes).parse().ok()?;
    let percent = fields.next()?.strip_suffix('%')?.parse().ok()?;
    let bytes_per_sec = rate(fields.next()?)?;
    let eta = eta(fields.next()?)?;
    Some(Progress {
        percent,
        bytes,
        bytes_per_sec,
        eta_secs: eta.filter(|_| bytes_per_sec > 0),
    })
}

// `2.08MB/s`, `512.00kB/s`, `0B/s`. rsync counts in powers of 1024.
fn rate(text: &str) -> Option<u64> {
    let text = text.strip_suffix("/s")?;
    let (number, unit) = text.split_at(text.find(|c: char| c.is_ascii_alphabetic())?);
    let scale: f64 = match unit {
        "B" => 1.0,
        "kB" => 1024.0,
        "MB" => 1024.0 * 1024.0,
        "GB" => 1024.0 * 1024.0 * 1024.0,
        _ => return None,
    };
    let number: f64 = number.parse().ok()?;
    Some((number * scale).round() as u64)
}

// `H:MM:SS`. rsync prints `??:??:??` when it cannot tell.
fn eta(text: &str) -> Option<Option<u64>> {
    let mut parts = text.split(':');
    let (h, m, s) = (parts.next()?, parts.next()?, parts.next()?);
    if parts.next().is_some() {
        return None;
    }
    let (Ok(h), Ok(m), Ok(s)) = (h.parse::<u64>(), m.parse::<u64>(), s.parse::<u64>()) else {
        return Some(None);
    };
    Some(Some(h * 3600 + m * 60 + s))
}

/// Cuts a byte stream into segments at `\r` or `\n`, keeping an unfinished tail.
/// progress2 redraws one line with `\r`, so a plain line reader would see nothing.
#[derive(Default)]
pub(super) struct Segments {
    tail: Vec<u8>,
}

impl Segments {
    pub(super) fn feed(&mut self, chunk: &[u8]) -> Vec<String> {
        let mut segments = Vec::new();
        for &byte in chunk {
            if byte == b'\r' || byte == b'\n' {
                if !self.tail.is_empty() {
                    segments.push(String::from_utf8_lossy(&self.tail).into_owned());
                    self.tail.clear();
                }
                continue;
            }
            self.tail.push(byte);
        }
        segments
    }

    pub(super) fn finish(self) -> Option<String> {
        if self.tail.is_empty() {
            return None;
        }
        Some(String::from_utf8_lossy(&self.tail).into_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(percent: u8, bytes: u64, rate: u64, eta: Option<u64>) -> Progress {
        Progress {
            percent,
            bytes,
            bytes_per_sec: rate,
            eta_secs: eta,
        }
    }

    #[test]
    fn parses_a_line_from_rsync_3_5() {
        let line = "      4,000,000B  66%   2.08MB/s    0:00:01 (xfr#2, to-chk=1/4)";
        assert_eq!(
            parse(line),
            Some(p(
                66,
                4_000_000,
                (2.08 * 1024.0 * 1024.0_f64).round() as u64,
                Some(1)
            ))
        );
    }

    #[test]
    fn bytes_without_the_b_suffix_still_parse() {
        let line = "  4,000,000  66%   2.00MB/s    0:00:01";
        assert_eq!(parse(line).map(|p| p.bytes), Some(4_000_000));
    }

    #[test]
    fn parses_lines_without_the_transfer_counter() {
        let line = "         32,768B   0%    1.00kB/s    0:00:09  ";
        assert_eq!(parse(line), Some(p(0, 32_768, 1024, Some(9))));
    }

    #[test]
    fn long_etas_add_up() {
        let line = "  1,000B  1%  1.00MB/s  12:34:56";
        assert_eq!(
            parse(line).and_then(|p| p.eta_secs),
            Some(12 * 3600 + 34 * 60 + 56)
        );
    }

    #[test]
    fn every_rate_unit_is_understood() {
        let rate =
            |unit: &str| parse(&format!("1B 1% 1.00{unit}/s 0:00:01")).map(|p| p.bytes_per_sec);
        assert_eq!(rate("B"), Some(1));
        assert_eq!(rate("kB"), Some(1024));
        assert_eq!(rate("MB"), Some(1024 * 1024));
        assert_eq!(rate("GB"), Some(1024 * 1024 * 1024));
    }

    #[test]
    fn no_speed_means_no_estimate() {
        let line = "              0B   0%       0B/s    0:00:00 (xfr#0, to-chk=0/4)";
        assert_eq!(parse(line), Some(p(0, 0, 0, None)));
    }

    #[test]
    fn unknown_eta_is_none() {
        let line = "  1,000B  1%  1.00MB/s  ??:??:??";
        assert_eq!(parse(line).map(|p| p.eta_secs), Some(None));
    }

    #[test]
    fn anything_else_is_not_progress() {
        for line in [
            "",
            "sending incremental file list",
            "rsync: [sender] link_stat failed",
            "  1,000B  abc%  1.00MB/s  0:00:01",
            "  1,000B  1%  fast  0:00:01",
            "  1,000B  1%  1.00MB/s",
            "  1,000B  1%  1.00TB/s  0:00:01",
            "  1,000B  1%  1.00MB/s  1:2",
        ] {
            assert_eq!(parse(line), None, "{line:?}");
        }
    }

    #[test]
    fn segments_split_on_carriage_returns_and_newlines() {
        let mut segments = Segments::default();
        assert_eq!(segments.feed(b"a\rb\nc\r\n"), ["a", "b", "c"]);
        assert_eq!(segments.finish(), None);
    }

    #[test]
    fn segments_keep_an_unfinished_tail_between_chunks() {
        let mut segments = Segments::default();
        assert_eq!(segments.feed(b"  4,000"), Vec::<String>::new());
        assert_eq!(segments.feed(b",000B  66%\r  5"), ["  4,000,000B  66%"]);
        assert_eq!(segments.finish(), Some("  5".to_string()));
    }

    #[test]
    fn blank_segments_are_dropped() {
        let mut segments = Segments::default();
        assert_eq!(segments.feed(b"\r\r\n\n"), Vec::<String>::new());
    }
}
