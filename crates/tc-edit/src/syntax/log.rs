//! Log lines: timestamp, level and service of common formats, line by line.
// shortcut: heuristics on the first words of a line (no format per file), a message word can pass for a service; upgrade with per-file format detection if it misleads

use std::ops::Range;

use super::{JSON, Kind, Level, code_tokens};

type Tokens = Vec<(Range<usize>, Kind)>;

/// Words looked at after the start of a line for time, level and service.
const HEAD_WORDS: usize = 6;
/// Bytes searched for a level word in a line without one in its head.
const LEVEL_SCAN: usize = 80;
const MONTHS: [&str; 12] = [
    "jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec",
];

pub fn tokens(line: &str) -> Tokens {
    if line.trim_start().starts_with('{') {
        return json(line);
    }
    if let Some(out) = access(line) {
        return out;
    }
    let mut out = head(line);
    if !out.iter().any(|(_, k)| matches!(k, Kind::Level(_))) {
        out.extend(level_anywhere(line, out.last().map_or(0, |(r, _)| r.end)));
    }
    out
}

/// Level word, case ignored: `ERROR`, `warning`, `crit`, ...
fn level_word(w: &str) -> Option<Level> {
    let w = w.to_ascii_lowercase();
    Some(match w.as_str() {
        "fatal" | "critical" | "crit" | "emerg" | "emergency" | "alert" | "panic" => Level::Fatal,
        "error" | "err" | "severe" => Level::Error,
        "warn" | "warning" => Level::Warn,
        "info" | "notice" | "information" => Level::Info,
        "debug" | "fine" => Level::Debug,
        "trace" | "finer" | "finest" | "verbose" => Level::Trace,
        _ => return None,
    })
}

/// One-letter level of logcat (`V D I W E F`) and glog (`I W E F`).
fn level_letter(c: u8) -> Option<Level> {
    Some(match c {
        b'F' | b'A' => Level::Fatal,
        b'E' => Level::Error,
        b'W' => Level::Warn,
        b'I' => Level::Info,
        b'D' => Level::Debug,
        b'V' => Level::Trace,
        _ => return None,
    })
}

fn digits(b: &[u8], from: usize, n: usize) -> bool {
    b.get(from..from + n)
        .is_some_and(|d| d.iter().all(u8::is_ascii_digit))
}

/// Length of `hh:mm:ss` plus a `.123` / `,123` fraction at `from`, if there.
fn hms(b: &[u8], from: usize) -> Option<usize> {
    let ok = digits(b, from, 2)
        && b.get(from + 2) == Some(&b':')
        && digits(b, from + 3, 2)
        && b.get(from + 5) == Some(&b':')
        && digits(b, from + 6, 2);
    if !ok {
        return None;
    }
    let mut n = 8;
    if matches!(b.get(from + n), Some(b'.' | b',')) && digits(b, from + n + 1, 1) {
        n += 1;
        while b.get(from + n).is_some_and(u8::is_ascii_digit) {
            n += 1;
        }
    }
    Some(n)
}

/// `YYYY-MM-DD[T ]hh:mm:ss[.f][Z|±hh[:]mm]`, also `/` in the date (nginx, Go).
fn iso(b: &[u8]) -> Option<usize> {
    let sep = *b.get(4)?;
    let ok = digits(b, 0, 4)
        && matches!(sep, b'-' | b'/')
        && digits(b, 5, 2)
        && b.get(7) == Some(&sep)
        && digits(b, 8, 2)
        && matches!(b.get(10), Some(b'T' | b' '));
    if !ok {
        return None;
    }
    let mut n = 11 + hms(b, 11)?;
    if b.get(n) == Some(&b'Z') {
        n += 1;
    } else if matches!(b.get(n), Some(b'+' | b'-')) && digits(b, n + 1, 2) {
        let colon = usize::from(b.get(n + 3) == Some(&b':'));
        if digits(b, n + 3 + colon, 2) {
            n += 5 + colon;
        }
    }
    Some(n)
}

/// Syslog `Mon dd hh:mm:ss` (day may be space-padded).
fn syslog(s: &str) -> Option<usize> {
    let month = s.get(..3)?;
    if !MONTHS.iter().any(|m| m.eq_ignore_ascii_case(month)) || s.as_bytes().get(3) != Some(&b' ') {
        return None;
    }
    let rest = s[4..].trim_start_matches(' ');
    let b = s.as_bytes();
    let day = s.len() - rest.len();
    let d = rest.bytes().take_while(u8::is_ascii_digit).count();
    if !(1..=2).contains(&d) || b.get(day + d) != Some(&b' ') {
        return None;
    }
    Some(day + d + 1 + hms(b, day + d + 1)?)
}

/// Logcat `MM-DD hh:mm:ss.mmm`.
fn month_day(b: &[u8]) -> Option<usize> {
    let ok =
        digits(b, 0, 2) && b.get(2) == Some(&b'-') && digits(b, 3, 2) && b.get(5) == Some(&b' ');
    ok.then(|| hms(b, 6).map(|n| 6 + n)).flatten()
}

/// Length of a timestamp starting `s`.
fn time_len(s: &str) -> Option<usize> {
    let b = s.as_bytes();
    iso(b).or_else(|| syslog(s)).or_else(|| month_day(b))
}

/// glog / klog `E1217 10:00:01.123456`: level letter glued to the date.
fn glog(line: &str) -> Option<Tokens> {
    let b = line.as_bytes();
    let level = level_letter(*b.first()?).filter(|_| digits(b, 1, 4) && b.get(5) == Some(&b' '))?;
    let n = hms(b, 6)?;
    Some(vec![(0..1, Kind::Level(level)), (1..6 + n, Kind::Time)])
}

/// A word without the brackets, colons and commas around it.
fn core(line: &str, w: Range<usize>) -> Range<usize> {
    let s = &line[w.clone()];
    let t = s.trim_start_matches(['[', '(']);
    let start = w.start + s.len() - t.len();
    let mut t = t.trim_end_matches([':', ',']);
    // `sshd[42]` keeps its bracket, `main]` loses it
    if !t.contains('[') {
        t = t.trim_end_matches(']');
    }
    if !t.contains('(') {
        t = t.trim_end_matches(')');
    }
    start..start + t.len()
}

/// Service candidate: bracketed (`[main]`, `crate]`) or ending in `:` (`sshd[42]:`, `Tag:`).
fn service_like(line: &str, w: &Range<usize>, c: &Range<usize>) -> bool {
    let s = &line[w.clone()];
    let inner = &line[c.clone()];
    (s.starts_with('[') || s.ends_with(']') || s.ends_with(':'))
        && !inner.is_empty()
        && !inner.bytes().all(|b| b.is_ascii_digit())
}

/// Time, level and service among the first words of `line` (generic, bracketed, logcat,
/// syslog, glog, nginx error formats).
fn head(line: &str) -> Tokens {
    let mut out = glog(line).unwrap_or_default();
    let (mut time, mut level, mut service) = (!out.is_empty(), !out.is_empty(), false);
    let mut i = out.last().map_or(0, |(r, _)| r.end);
    for _ in 0..HEAD_WORDS {
        i += line[i..].len() - line[i..].trim_start().len();
        if i >= line.len() || time && level && service {
            break;
        }
        let open = usize::from(line[i..].starts_with('['));
        if !time && let Some(n) = time_len(&line[i + open..]) {
            out.push((i + open..i + open + n, Kind::Time));
            time = true;
            i += open + n;
            i += usize::from(line[i..].starts_with(']'));
            continue;
        }
        let end = line[i..]
            .find(char::is_whitespace)
            .map_or(line.len(), |e| i + e);
        let w = i..end;
        let c = core(line, w.clone());
        i = end;
        let word = &line[c.clone()];
        let found = level_word(word).or_else(|| {
            (time && word.len() == 1)
                .then(|| level_letter(word.as_bytes()[0]))
                .flatten()
        });
        if !level && let Some(l) = found {
            out.push((c, Kind::Level(l)));
            level = true;
        } else if time && !service && found.is_none() && service_like(line, &w, &c) {
            out.push((c, Kind::Service));
            service = true;
        }
    }
    out
}

/// First level word after byte `from` within the first [`LEVEL_SCAN`] bytes.
fn level_anywhere(line: &str, from: usize) -> Option<(Range<usize>, Kind)> {
    let mut i = from;
    let stop = LEVEL_SCAN.min(line.len());
    while i < stop {
        let rest = &line[i..];
        let start = i + rest.find(char::is_alphabetic)?;
        let len = line[start..]
            .find(|c: char| !c.is_alphanumeric())
            .unwrap_or(line.len() - start);
        if start >= stop {
            return None;
        }
        if let Some(l) = level_word(&line[start..start + len]) {
            return Some((start..start + len, Kind::Level(l)));
        }
        i = start + len;
    }
    None
}

/// Apache/nginx access log: `IP - - [date] "GET / HTTP/1.1" 200 ...`, status colored by class.
fn access(line: &str) -> Option<Tokens> {
    // a time like `10:00:01` is no client address
    line[..line.find(' ')?].parse::<std::net::IpAddr>().ok()?;
    let ts = line.find(" [")? + 1;
    let te = ts + line[ts..].find(']')? + 1;
    let qs = te + line[te..].find('"')?;
    let qe = line[qs + 1..].find('"').map_or(line.len(), |e| qs + e + 2);
    let mut out = vec![(ts..te, Kind::Time), (qs..qe, Kind::Str)];
    let st = qe + line[qe..].len() - line[qe..].trim_start().len();
    let b = line.as_bytes();
    if digits(b, st, 3) && b.get(st + 3).is_none_or(|&c| c == b' ') {
        let level = match b[st] {
            b'5' => Level::Error,
            b'4' => Level::Warn,
            b'3' => Level::Debug,
            _ => Level::Info,
        };
        out.push((st..st + 3, Kind::Level(level)));
    }
    Some(out)
}

/// JSON line: JSON colors; the string value of a level key by level, of a time key as time.
fn json(line: &str) -> Tokens {
    let mut out = code_tokens(&JSON, line, &mut false);
    for k in 1..out.len() {
        let (key, val) = (out[k - 1].0.clone(), out[k].0.clone());
        let between = &line[key.end..val.start];
        if out[k - 1].1 != Kind::Str || out[k].1 != Kind::Str || between.trim() != ":" {
            continue;
        }
        let name = line[key].trim_matches('"').to_ascii_lowercase();
        let text = line[val].trim_matches('"');
        if matches!(name.as_str(), "level" | "lvl" | "severity" | "loglevel")
            && let Some(l) = level_word(text)
        {
            out[k].1 = Kind::Level(l);
        } else if matches!(
            name.as_str(),
            "time" | "timestamp" | "ts" | "@timestamp" | "date"
        ) {
            out[k].1 = Kind::Time;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::{Kind, Level, tokens};

    fn kinds(line: &str) -> Vec<(&str, Kind)> {
        tokens(line)
            .into_iter()
            .map(|(r, k)| (&line[r], k))
            .collect()
    }

    const T: Kind = Kind::Time;
    const S: Kind = Kind::Service;
    fn l(l: Level) -> Kind {
        Kind::Level(l)
    }

    #[test]
    fn generic_and_bracketed() {
        assert_eq!(
            kinds("2025-12-17 10:00:01,123 ERROR [main] c.f.Bar - boom"),
            [
                ("2025-12-17 10:00:01,123", T),
                ("ERROR", l(Level::Error)),
                ("main", S)
            ]
        );
        assert_eq!(
            kinds("2025-12-17T10:00:01.5Z  INFO my_crate::db: ready"),
            [
                ("2025-12-17T10:00:01.5Z", T),
                ("INFO", l(Level::Info)),
                ("my_crate::db", S)
            ]
        );
        assert_eq!(
            kinds("[2025-12-17T10:00:01+01:00] [WARN] [svc] slow"),
            [
                ("2025-12-17T10:00:01+01:00", T),
                ("WARN", l(Level::Warn)),
                ("svc", S)
            ]
        );
        assert_eq!(
            kinds("[2025-12-17T10:00:01Z DEBUG app] x"),
            [
                ("2025-12-17T10:00:01Z", T),
                ("DEBUG", l(Level::Debug)),
                ("app", S)
            ]
        );
        assert_eq!(
            kinds("2025/12/17 10:00:01 [error] 123#0: *4 open() failed"),
            [
                ("2025/12/17 10:00:01", T),
                ("error", l(Level::Error)),
                ("123#0", S)
            ]
        );
    }

    #[test]
    fn syslog_logcat_glog() {
        assert_eq!(
            kinds("Dec  7 10:00:01 host sshd[42]: error: bad key"),
            [
                ("Dec  7 10:00:01", T),
                ("sshd[42]", S),
                ("error", l(Level::Error))
            ]
        );
        assert_eq!(
            kinds("12-17 10:00:01.123  1234  5678 E Tag: msg"),
            [
                ("12-17 10:00:01.123", T),
                ("E", l(Level::Error)),
                ("Tag", S)
            ]
        );
        assert_eq!(
            kinds("W1217 10:00:01.123456  1234 file.go:12] msg"),
            [
                ("W", l(Level::Warn)),
                ("1217 10:00:01.123456", T),
                ("file.go:12", S)
            ]
        );
    }

    #[test]
    fn access_log_status_by_class() {
        let line = r#"10.0.0.1 - - [17/Dec/2025:10:00:01 +0000] "GET / HTTP/1.1" 404 12 "-" "ua""#;
        assert_eq!(
            kinds(line),
            [
                ("[17/Dec/2025:10:00:01 +0000]", T),
                (r#""GET / HTTP/1.1""#, Kind::Str),
                ("404", l(Level::Warn))
            ]
        );
        let ipv6 = r#"::1 - - [17/Dec/2025:10:00:01 +0000] "GET / HTTP/1.1" 500 1"#;
        assert!(kinds(ipv6).contains(&("500", l(Level::Error))));
        // a time first is no client address: no request string, no status
        assert_eq!(kinds(r#"10:00:01 [main] said "hi" 200"#), []);
    }

    #[test]
    fn json_level_and_time() {
        let got = kinds(r#"{"ts":"2025-12-17","level":"error","n":1}"#);
        assert!(got.contains(&(r#""2025-12-17""#, T)));
        assert!(got.contains(&(r#""error""#, l(Level::Error))));
        assert!(got.contains(&("1", Kind::Number)));
    }

    #[test]
    fn plain_text() {
        assert_eq!(kinds("hello world"), []);
        assert_eq!(kinds("Error: disk full"), [("Error", l(Level::Error))]);
        // a time alone makes no service of a bare word
        assert_eq!(
            kinds("2025-12-17 10:00:01 started"),
            [("2025-12-17 10:00:01", T)]
        );
    }
}
