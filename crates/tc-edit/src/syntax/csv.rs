//! CSV/TSV: separator and header guess, column tokens.
// shortcut: quotes are line-local, a quoted field spanning lines loses its columns; upgrade with carried state

use std::ops::Range;

use super::Kind;

/// Separators tried when guessing, and the order a click cycles them.
pub const SEPS: [char; 5] = [',', ';', '\t', '|', ' '];

/// Field ranges of `line`; a `sep` inside `"..."` does not split (`""` toggles twice).
fn fields(line: &str, sep: char) -> Vec<Range<usize>> {
    let (mut out, mut start, mut quoted) = (Vec::new(), 0, false);
    for (i, c) in line.char_indices() {
        if c == '"' {
            quoted = !quoted;
        } else if c == sep && !quoted {
            out.push(start..i);
            start = i + c.len_utf8();
        }
    }
    out.push(start..line.len());
    out
}

/// The separator splitting the most `head` lines into as many fields as the first line;
/// `fallback` wins ties and an undecided head. Space is never guessed (W3C sets it).
pub fn sniff_sep(head: &[&str], fallback: char) -> char {
    let lines: Vec<&str> = head.iter().copied().filter(|l| !l.is_empty()).collect();
    let Some(first) = lines.first() else {
        return fallback;
    };
    SEPS[..4]
        .iter()
        .map(|&sep| {
            let n = fields(first, sep).len();
            let score = if n > 1 {
                lines.iter().filter(|l| fields(l, sep).len() == n).count()
            } else {
                0
            };
            ((score, sep == fallback, n), sep)
        })
        .max_by_key(|&(key, _)| key)
        .filter(|&((score, _, _), _)| score > 0)
        .map_or(fallback, |(_, sep)| sep)
}

fn numeric(cell: &str) -> bool {
    let s = cell.trim().trim_matches('"');
    s.parse::<f64>().is_ok() && s.bytes().any(|b| b.is_ascii_digit())
}

/// The first line is a header: none of its cells is a number, some cell of the second line is.
pub fn sniff_header(head: &[&str], sep: char) -> bool {
    let cells = |l: &str| {
        fields(l, sep)
            .into_iter()
            .map(|r| l[r].to_owned())
            .collect::<Vec<_>>()
    };
    match head {
        [a, b, ..] => !cells(a).iter().any(|c| numeric(c)) && cells(b).iter().any(|c| numeric(c)),
        _ => false,
    }
}

/// Column and separator tokens; `header` makes the columns bold, `hash_comments` (W3C) mutes `#` lines.
pub fn tokens(
    line: &str,
    sep: char,
    header: bool,
    hash_comments: bool,
) -> Vec<(Range<usize>, Kind)> {
    if hash_comments && line.starts_with('#') {
        return vec![(0..line.len(), Kind::Comment)];
    }
    let mut out = Vec::new();
    let mut prev_end = None;
    for (i, r) in fields(line, sep).into_iter().enumerate() {
        if let Some(end) = prev_end {
            out.push((end..r.start, Kind::Sep));
        }
        prev_end = Some(r.end);
        if !r.is_empty() {
            // 256 is a multiple of any palette size up to 8: colors keep cycling
            let idx = (i % 256) as u8;
            out.push((r, Kind::Column { idx, header }));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::{Kind, sniff_header, sniff_sep, tokens};

    #[test]
    fn guesses_the_separator() {
        assert_eq!(sniff_sep(&["a;b;c", "1;2,5;3", "4;5;6"], ','), ';');
        assert_eq!(sniff_sep(&["a\tb", "1\t2"], ','), '\t');
        assert_eq!(sniff_sep(&["a|b|c", "x|y|z"], ','), '|');
        assert_eq!(sniff_sep(&["\"x,y\";b", "\"1,2\";3"], ','), ';');
        assert_eq!(sniff_sep(&["a,b", "c,d"], ','), ',');
        assert_eq!(sniff_sep(&["plain"], '\t'), '\t');
        assert_eq!(sniff_sep(&[], '|'), '|');
        // one line: the fallback wins a tie
        assert_eq!(sniff_sep(&["a,b;c"], ';'), ';');
    }

    #[test]
    fn header_needs_numbers_below_text() {
        assert!(sniff_header(&["name,age", "bob,42"], ','));
        assert!(!sniff_header(&["1,2", "3,4"], ','));
        assert!(!sniff_header(&["a,b", "c,d"], ','));
        assert!(!sniff_header(&["a,b"], ','));
    }

    #[test]
    fn columns_skip_quoted_separators() {
        let line = r#"a,"b,""c""",,d"#;
        let got: Vec<_> = tokens(line, ',', false, false)
            .into_iter()
            .map(|(r, k)| (&line[r], k))
            .collect();
        let col = |idx| Kind::Column { idx, header: false };
        assert_eq!(
            got,
            [
                ("a", col(0)),
                (",", Kind::Sep),
                (r#""b,""c""""#, col(1)),
                (",", Kind::Sep),
                (",", Kind::Sep),
                ("d", col(3)),
            ]
        );
        assert_eq!(
            tokens("#Fields: a b", ' ', false, true),
            [(0..12, Kind::Comment)]
        );
    }
}
