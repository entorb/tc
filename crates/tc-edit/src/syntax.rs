//! Line-local syntax highlighting: comments, strings, numbers and keywords per file type,
//! CSV columns and log fields.
// shortcut: line-local, multi-line comments/strings and wrapped/h-scrolled row fragments lose state; upgrade with a per-line state cache if needed

use std::ops::Range;
use std::path::Path;

mod csv;
mod log;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Keyword,
    Str,
    Number,
    Comment,
    Bold,
    Italic,
    /// CSV cell of the 0-based column `idx` (mod 256); `header`: of the header line.
    Column {
        idx: u8,
        header: bool,
    },
    /// CSV separator.
    Sep,
    /// Log timestamp.
    Time,
    Level(Level),
    /// Log service, logger or thread name.
    Service,
}

/// Log severity.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Level {
    Fatal,
    Error,
    Warn,
    Info,
    Debug,
    Trace,
}

/// How a file is highlighted, chosen at open from its name and first lines.
#[derive(Clone, Copy)]
pub enum Syntax {
    Code(&'static Lang),
    /// `w3c`: IIS / W3C extended log, space separated with `#` header lines.
    Csv {
        sep: char,
        header: bool,
        w3c: bool,
    },
    Log,
}

/// State carried from line to line while highlighting.
#[derive(Default)]
pub struct LineState {
    /// Inside a markdown code fence.
    pub fence: bool,
    /// 0-based number of the line, `None` when unknown (viewer after a jump).
    pub line: Option<u64>,
}

/// Lines read from the file start for [`detect`].
pub const HEAD_LINES: usize = 20;

/// Highlighting for `path` (name, case ignored); `head` are the first lines, for CSV
/// separator and header and W3C logs. `None` for unknown or non-UTF-8 names.
pub fn detect(path: &Path, head: &[&str]) -> Option<Syntax> {
    let name = path.file_name()?.to_str()?.to_ascii_lowercase();
    let ext = name.rsplit_once('.').map_or("", |(_, e)| e);
    let csv = |fallback| {
        let sep = csv::sniff_sep(head, fallback);
        let header = csv::sniff_header(head, sep);
        Some(Syntax::Csv {
            sep,
            header,
            w3c: false,
        })
    };
    match ext {
        "csv" => return csv(','),
        "tsv" | "tab" => return csv('\t'),
        "psv" => return csv('|'),
        "jsonl" | "ndjson" => return Some(Syntax::Log),
        _ => {}
    }
    if !is_log(&name, ext) {
        return lang(path).map(Syntax::Code);
    }
    let w3c = head.first().is_some_and(|l| {
        ["#Software:", "#Version:", "#Fields:"]
            .iter()
            .any(|p| l.starts_with(p))
    });
    Some(if w3c {
        Syntax::Csv {
            sep: ' ',
            header: false,
            w3c: true,
        }
    } else {
        Syntax::Log
    })
}

/// `*.log`, rotated `*.log.1` / `*.log.2025-12-01`, `syslog`, `messages` (and rotated), `*.out`, `*.err`.
fn is_log(name: &str, ext: &str) -> bool {
    matches!(ext, "log" | "out" | "err")
        || name.contains(".log.")
        || ["syslog", "messages"]
            .iter()
            .any(|n| name == *n || name.strip_prefix(n).is_some_and(|r| r.starts_with('.')))
}

impl Syntax {
    pub fn markdown(&self) -> bool {
        matches!(self, Self::Code(l) if l.markdown)
    }

    /// CSV separator, `None` for other files.
    pub fn sep(&self) -> Option<char> {
        match self {
            Self::Csv { sep, .. } => Some(*sep),
            _ => None,
        }
    }

    /// CSV: the next separator of `, ; tab | space`, header guessed again from `head`.
    pub fn cycle_sep(&mut self, head: &[&str]) {
        if let Self::Csv { sep, header, .. } = self {
            let i = csv::SEPS.iter().position(|s| s == sep).map_or(0, |i| i + 1);
            *sep = csv::SEPS[i % csv::SEPS.len()];
            *header = csv::sniff_header(head, *sep);
        }
    }
}

/// Highlighted byte ranges of `line`, in order; `st` carries the markdown fence and line number.
pub fn tokens(syntax: &Syntax, line: &str, st: &mut LineState) -> Vec<(Range<usize>, Kind)> {
    match syntax {
        Syntax::Code(lang) => code_tokens(lang, line, &mut st.fence),
        Syntax::Csv { sep, header, w3c } => {
            csv::tokens(line, *sep, *header && st.line == Some(0), *w3c)
        }
        Syntax::Log => log::tokens(line),
    }
}

pub struct Lang {
    /// Markdown: `#` headings, `**bold**`, `*italic*`, ``` fences with `#` comments, no numbers.
    pub markdown: bool,
    /// Line comments only at the line start (after spaces), like `.properties`.
    comment_at_start: bool,
    /// Keywords match in any case (SQL); the list is lowercase then.
    ignore_case: bool,
    line: &'static [&'static str],
    block: Option<(&'static str, &'static str)>,
    quotes: &'static str,
    keywords: &'static [&'static str],
}

const C_LIKE: &[&str] = &[
    "auto",
    "break",
    "case",
    "char",
    "const",
    "continue",
    "default",
    "do",
    "double",
    "else",
    "enum",
    "extern",
    "float",
    "for",
    "goto",
    "if",
    "inline",
    "int",
    "long",
    "register",
    "return",
    "short",
    "signed",
    "sizeof",
    "static",
    "struct",
    "switch",
    "typedef",
    "union",
    "unsigned",
    "void",
    "volatile",
    "while",
    "bool",
    "true",
    "false",
    "class",
    "namespace",
    "template",
    "typename",
    "public",
    "private",
    "protected",
    "virtual",
    "new",
    "delete",
    "this",
    "nullptr",
    "using",
    "try",
    "catch",
    "throw",
    "operator",
    "friend",
    "constexpr",
    "override",
    "final",
];

const RUST: Lang = Lang {
    line: &["//"],
    markdown: false,
    comment_at_start: false,
    ignore_case: false,
    block: Some(("/*", "*/")),
    quotes: "\"",
    keywords: &[
        "as", "async", "await", "break", "const", "continue", "crate", "dyn", "else", "enum",
        "extern", "false", "fn", "for", "if", "impl", "in", "let", "loop", "match", "mod", "move",
        "mut", "pub", "ref", "return", "self", "Self", "static", "struct", "super", "trait",
        "true", "type", "unsafe", "use", "where", "while", "Some", "None", "Ok", "Err",
    ],
};

const C: Lang = Lang {
    line: &["//"],
    markdown: false,
    comment_at_start: false,
    ignore_case: false,
    block: Some(("/*", "*/")),
    quotes: "\"'",
    keywords: C_LIKE,
};

const JS: Lang = Lang {
    line: &["//"],
    markdown: false,
    comment_at_start: false,
    ignore_case: false,
    block: Some(("/*", "*/")),
    quotes: "\"'`",
    keywords: &[
        "async",
        "await",
        "break",
        "case",
        "catch",
        "class",
        "const",
        "continue",
        "default",
        "delete",
        "do",
        "else",
        "export",
        "extends",
        "false",
        "finally",
        "for",
        "from",
        "function",
        "if",
        "import",
        "in",
        "instanceof",
        "interface",
        "let",
        "new",
        "null",
        "of",
        "return",
        "static",
        "super",
        "switch",
        "this",
        "throw",
        "true",
        "try",
        "type",
        "typeof",
        "undefined",
        "var",
        "void",
        "while",
        "yield",
        "enum",
        "implements",
        "private",
        "public",
        "readonly",
    ],
};

const JAVA: Lang = Lang {
    line: &["//"],
    markdown: false,
    comment_at_start: false,
    ignore_case: false,
    block: Some(("/*", "*/")),
    quotes: "\"'",
    keywords: &[
        "abstract",
        "boolean",
        "break",
        "byte",
        "case",
        "catch",
        "char",
        "class",
        "const",
        "continue",
        "default",
        "do",
        "double",
        "else",
        "enum",
        "extends",
        "final",
        "finally",
        "float",
        "for",
        "if",
        "implements",
        "import",
        "instanceof",
        "int",
        "interface",
        "long",
        "new",
        "null",
        "package",
        "private",
        "protected",
        "public",
        "return",
        "short",
        "static",
        "super",
        "switch",
        "this",
        "throw",
        "throws",
        "true",
        "false",
        "try",
        "void",
        "while",
        "fun",
        "val",
        "var",
        "when",
        "object",
        "namespace",
        "using",
        "string",
        "bool",
    ],
};

const GO: Lang = Lang {
    line: &["//"],
    markdown: false,
    comment_at_start: false,
    ignore_case: false,
    block: Some(("/*", "*/")),
    quotes: "\"'`",
    keywords: &[
        "break",
        "case",
        "chan",
        "const",
        "continue",
        "default",
        "defer",
        "else",
        "fallthrough",
        "for",
        "func",
        "go",
        "goto",
        "if",
        "import",
        "interface",
        "map",
        "package",
        "range",
        "return",
        "select",
        "struct",
        "switch",
        "type",
        "var",
        "true",
        "false",
        "nil",
    ],
};

const PYTHON: Lang = Lang {
    line: &["#"],
    markdown: false,
    comment_at_start: false,
    ignore_case: false,
    block: None,
    quotes: "\"'",
    keywords: &[
        "False", "None", "True", "and", "as", "assert", "async", "await", "break", "class",
        "continue", "def", "del", "elif", "else", "except", "finally", "for", "from", "global",
        "if", "import", "in", "is", "lambda", "nonlocal", "not", "or", "pass", "raise", "return",
        "try", "while", "with", "yield", "self", "match", "case",
    ],
};

const SHELL: Lang = Lang {
    line: &["#"],
    markdown: false,
    comment_at_start: false,
    ignore_case: false,
    block: None,
    quotes: "\"'",
    keywords: &[
        "if", "then", "else", "elif", "fi", "case", "esac", "for", "while", "until", "do", "done",
        "in", "function", "return", "local", "export", "readonly", "set", "unset", "echo", "exit",
    ],
};

const RUBY: Lang = Lang {
    line: &["#"],
    markdown: false,
    comment_at_start: false,
    ignore_case: false,
    block: None,
    quotes: "\"'",
    keywords: &[
        "begin", "class", "def", "do", "else", "elsif", "end", "ensure", "false", "for", "if",
        "in", "module", "next", "nil", "require", "rescue", "return", "self", "true", "unless",
        "until", "when", "while", "yield",
    ],
};

const LUA: Lang = Lang {
    line: &["--"],
    markdown: false,
    comment_at_start: false,
    ignore_case: false,
    block: None,
    quotes: "\"'",
    keywords: &[
        "and", "break", "do", "else", "elseif", "end", "false", "for", "function", "if", "in",
        "local", "nil", "not", "or", "repeat", "return", "then", "true", "until", "while",
    ],
};

const PHP: Lang = Lang {
    line: &["//", "#"],
    markdown: false,
    comment_at_start: false,
    ignore_case: false,
    block: Some(("/*", "*/")),
    quotes: "\"'",
    keywords: &[
        "abstract",
        "array",
        "as",
        "break",
        "case",
        "catch",
        "class",
        "const",
        "continue",
        "default",
        "do",
        "echo",
        "else",
        "elseif",
        "extends",
        "false",
        "for",
        "foreach",
        "function",
        "if",
        "implements",
        "include",
        "namespace",
        "new",
        "null",
        "private",
        "protected",
        "public",
        "require",
        "return",
        "static",
        "switch",
        "this",
        "throw",
        "true",
        "try",
        "use",
        "while",
    ],
};

const SQL: Lang = Lang {
    line: &["--"],
    markdown: false,
    comment_at_start: false,
    ignore_case: true,
    block: Some(("/*", "*/")),
    quotes: "'\"",
    keywords: &[
        "select",
        "from",
        "where",
        "and",
        "or",
        "not",
        "insert",
        "into",
        "values",
        "update",
        "set",
        "delete",
        "create",
        "table",
        "drop",
        "alter",
        "index",
        "join",
        "left",
        "right",
        "inner",
        "outer",
        "on",
        "group",
        "by",
        "order",
        "having",
        "limit",
        "as",
        "null",
        "is",
        "in",
        "primary",
        "key",
        "distinct",
        "union",
        "all",
        "case",
        "when",
        "then",
        "else",
        "end",
        "exists",
        "between",
        "like",
        "with",
        "returning",
        "default",
        "unique",
        "foreign",
        "references",
        "constraint",
        "view",
        "begin",
        "commit",
        "rollback",
        "true",
        "false",
        "asc",
        "desc",
        "count",
        "sum",
        "avg",
        "min",
        "max",
        "offset",
        "cross",
        "full",
        "natural",
        "using",
    ],
};

const CONF: Lang = Lang {
    line: &["#", ";"],
    markdown: false,
    comment_at_start: false,
    ignore_case: false,
    block: None,
    quotes: "\"'",
    keywords: &["true", "false", "yes", "no", "on", "off", "null"],
};

const PROPERTIES: Lang = Lang {
    line: &["#", "!"],
    markdown: false,
    comment_at_start: true,
    ignore_case: false,
    block: None,
    quotes: "",
    keywords: &["true", "false"],
};

const JSON: Lang = Lang {
    line: &[],
    markdown: false,
    comment_at_start: false,
    ignore_case: false,
    block: None,
    quotes: "\"",
    keywords: &["true", "false", "null"],
};

const MARKUP: Lang = Lang {
    line: &[],
    markdown: false,
    comment_at_start: false,
    ignore_case: false,
    block: Some(("<!--", "-->")),
    quotes: "\"'",
    keywords: &[],
};

const MARKDOWN: Lang = Lang {
    line: &[],
    markdown: true,
    comment_at_start: false,
    ignore_case: false,
    block: Some(("<!--", "-->")),
    quotes: "`",
    keywords: &[],
};

/// Language by file extension (case-insensitive), `None` for unknown or non-UTF-8.
pub fn lang(path: &Path) -> Option<&'static Lang> {
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    Some(match ext.as_str() {
        "rs" => &RUST,
        "c" | "h" | "cpp" | "hpp" | "cc" | "cxx" | "hh" => &C,
        "js" | "mjs" | "cjs" | "jsx" | "ts" | "tsx" => &JS,
        "java" | "kt" | "kts" | "cs" => &JAVA,
        "go" => &GO,
        "py" | "pyw" => &PYTHON,
        "sh" | "bash" | "zsh" => &SHELL,
        "rb" => &RUBY,
        "lua" => &LUA,
        "php" => &PHP,
        "sql" => &SQL,
        "toml" | "ini" | "cfg" | "conf" | "yaml" | "yml" => &CONF,
        "properties" => &PROPERTIES,
        "json" => &JSON,
        "html" | "htm" | "xml" | "svg" => &MARKUP,
        "md" | "markdown" => &MARKDOWN,
        _ => return None,
    })
}

/// Markdown: `line` opens or closes a code fence.
pub fn is_fence(line: &str) -> bool {
    is_fence_chars(line.chars())
}

/// [`is_fence`] for text that is no `str`, without copying it.
pub(crate) fn is_fence_chars(line: impl Iterator<Item = char>) -> bool {
    line.skip_while(|c| c.is_whitespace())
        .take(3)
        .eq("```".chars())
}

/// Markdown block a line belongs to, for [`md_blank_lines`].
#[derive(Clone, Copy, PartialEq)]
enum MdBlock {
    Blank,
    Heading,
    List,
    /// Lines of the n-th code fence, both fence lines included.
    Code(usize),
    Text,
}

fn md_list_item(line: &str) -> bool {
    let t = line.trim_start();
    let digits = t.len() - t.trim_start_matches(|c: char| c.is_ascii_digit()).len();
    ["- ", "* ", "+ "].iter().any(|p| t.starts_with(p))
        || (digits > 0 && (t[digits..].starts_with(". ") || t[digits..].starts_with(") ")))
}

/// Lines (0-based) a blank line belongs before, so headings, lists and ``` blocks are
/// surrounded by blank lines. Insert-only: nothing inside a code block changes, no blank is doubled.
pub fn md_blank_lines(lines: &[&str]) -> Vec<usize> {
    let (mut fences, mut open) = (0, false);
    let mut prev = MdBlock::Blank;
    let mut out = Vec::new();
    for (i, raw) in lines.iter().enumerate() {
        let line = raw.trim_end();
        let block = if is_fence(line) {
            if !open {
                fences += 1;
            }
            open = !open;
            MdBlock::Code(fences)
        } else if open {
            MdBlock::Code(fences)
        } else if line.is_empty() {
            MdBlock::Blank
        } else if line.starts_with('#')
            && matches!(
                line.trim_start_matches('#').chars().next(),
                None | Some(' ')
            )
        {
            MdBlock::Heading
        } else if md_list_item(line) || (prev == MdBlock::List && line.starts_with(' ')) {
            MdBlock::List
        } else {
            MdBlock::Text
        };
        let apart = block != prev || block == MdBlock::Heading;
        let framed = [prev, block]
            .iter()
            .any(|b| !matches!(b, MdBlock::Text | MdBlock::Blank));
        if i > 0 && apart && framed && prev != MdBlock::Blank && block != MdBlock::Blank {
            out.push(i);
        }
        prev = block;
    }
    out
}

/// Lines (0-based) to delete so no two blank lines follow each other; code blocks are untouched.
pub fn md_extra_blanks(lines: &[&str]) -> Vec<usize> {
    let mut open = false;
    let mut prev_blank = false;
    let mut out = Vec::new();
    for (i, raw) in lines.iter().enumerate() {
        let line = raw.trim_end();
        if is_fence(line) {
            open = !open;
        }
        let blank = !open && line.is_empty();
        if blank && prev_blank {
            out.push(i);
        }
        prev_blank = blank;
    }
    out
}

/// Highlighted byte ranges of a code `line`, in order. `fence` is the markdown code-fence
/// state, carried from line to line by the caller.
fn code_tokens(lang: &Lang, line: &str, fence: &mut bool) -> Vec<(Range<usize>, Kind)> {
    if lang.markdown
        && let Some(out) = markdown_line(line, fence)
    {
        return out;
    }
    let mut out = Vec::new();
    let mut it = line.char_indices().peekable();
    let mut prev_word = false;
    while let Some((i, c)) = it.next() {
        let rest = &line[i..];
        let at_start = !lang.comment_at_start || line[..i].trim().is_empty();
        if at_start && lang.line.iter().any(|p| rest.starts_with(p)) {
            out.push((i..line.len(), Kind::Comment));
            break;
        }
        if let Some((open, close)) = lang.block.filter(|(o, _)| rest.starts_with(o)) {
            let end = rest[open.len()..]
                .find(close)
                .map_or(line.len(), |e| i + open.len() + e + close.len());
            out.push((i..end, Kind::Comment));
            while it.next_if(|&(j, _)| j < end).is_some() {}
            prev_word = false;
            continue;
        }
        if lang.quotes.contains(c) {
            let end = quote_end(&mut it, c, line.len());
            out.push((i..end, Kind::Str));
            prev_word = false;
            continue;
        }
        if lang.markdown && emphasis_token(&mut it, rest, i, c, prev_word, &mut out) {
            prev_word = false;
            continue;
        }
        if c.is_alphanumeric() || c == '_' {
            let end = word_end(&mut it, i, c);
            if !prev_word {
                word_token(lang, &line[i..end], c, i..end, &mut out);
            }
            prev_word = true;
            continue;
        }
        prev_word = false;
    }
    out
}

/// Push a bold/italic token starting at byte `i` and consume it; false if none starts here.
fn emphasis_token(
    it: &mut std::iter::Peekable<std::str::CharIndices>,
    rest: &str,
    i: usize,
    c: char,
    prev_word: bool,
    out: &mut Vec<(Range<usize>, Kind)>,
) -> bool {
    if !(c == '*' || c == '_' && !prev_word) {
        return false;
    }
    let Some(end) = emphasis(rest) else {
        return false;
    };
    let kind = if rest[1..].starts_with(c) {
        Kind::Bold
    } else {
        Kind::Italic
    };
    out.push((i..i + end, kind));
    while it.next_if(|&(j, _)| j < i + end).is_some() {}
    true
}

/// Number or keyword token for the word `w` (first char `c`), if it is one.
fn word_token(lang: &Lang, w: &str, c: char, r: Range<usize>, out: &mut Vec<(Range<usize>, Kind)>) {
    if c.is_ascii_digit() {
        if !lang.markdown {
            out.push((r, Kind::Number));
        }
    } else if lang.keywords.iter().any(|k| {
        if lang.ignore_case {
            k.eq_ignore_ascii_case(w)
        } else {
            *k == w
        }
    }) {
        out.push((r, Kind::Keyword));
    }
}

/// Markdown line classified as a whole (fence, fenced text, heading); `None` means inline scan.
fn markdown_line(line: &str, fence: &mut bool) -> Option<Vec<(Range<usize>, Kind)>> {
    if is_fence(line) {
        *fence = !*fence;
        return Some(vec![(0..line.len(), Kind::Str)]);
    }
    if *fence {
        return Some(
            line.find('#')
                .map(|i| (i..line.len(), Kind::Comment))
                .into_iter()
                .collect(),
        );
    }
    line.trim_start()
        .starts_with('#')
        .then(|| vec![(0..line.len(), Kind::Keyword)])
}

/// Consume a string body after its opening quote `q`; returns the end byte (line end if unclosed).
fn quote_end(it: &mut impl Iterator<Item = (usize, char)>, q: char, len: usize) -> usize {
    let mut escaped = false;
    for (j, d) in it {
        if escaped {
            escaped = false;
        } else if d == '\\' {
            escaped = true;
        } else if d == q {
            return j + d.len_utf8();
        }
    }
    len
}

/// Consume the rest of a word/number starting with `c` at byte `i`; returns its end byte.
fn word_end(it: &mut std::iter::Peekable<std::str::CharIndices>, i: usize, c: char) -> usize {
    let mut end = i + c.len_utf8();
    while let Some((j, d)) =
        it.next_if(|&(_, d)| d.is_alphanumeric() || d == '_' || d == '.' && c.is_ascii_digit())
    {
        end = j + d.len_utf8();
    }
    end
}

/// Byte length of `**x**`/`*x*` (or `_`) at the start of `rest`, if closed on this line.
fn emphasis(rest: &str) -> Option<usize> {
    let c = rest.chars().next()?;
    let n = if rest[1..].starts_with(c) { 2 } else { 1 };
    let (mark, body) = rest.split_at(n);
    if body.starts_with(char::is_whitespace) {
        return None;
    }
    let e = body.find(mark).filter(|&e| e > 0)?;
    (!body[..e].ends_with(char::is_whitespace)).then_some(n + e + n)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds<'a>(path: &str, line: &'a str) -> Vec<(&'a str, Kind)> {
        let lang = lang(Path::new(path)).unwrap();
        code_tokens(lang, line, &mut false)
            .into_iter()
            .map(|(r, k)| (&line[r], k))
            .collect()
    }

    #[test]
    fn rust_line() {
        assert_eq!(
            kinds("a.RS", r#"let x = "a\"//b" + 42; // done"#),
            [
                ("let", Kind::Keyword),
                (r#""a\"//b""#, Kind::Str),
                ("42", Kind::Number),
                ("// done", Kind::Comment),
            ]
        );
    }

    #[test]
    fn block_comment_numbers_and_words() {
        assert_eq!(
            kinds("a.c", "int /* x */ v2 = 1.5; /* open"),
            [
                ("int", Kind::Keyword),
                ("/* x */", Kind::Comment),
                ("1.5", Kind::Number),
                ("/* open", Kind::Comment),
            ]
        );
        assert_eq!(kinds("a.py", "'unclosed"), [("'unclosed", Kind::Str)]);
    }

    #[test]
    fn markdown_heading_and_code() {
        assert_eq!(kinds("a.md", "## Title"), [("## Title", Kind::Keyword)]);
        assert_eq!(kinds("a.md", "run `ls` 42"), [("`ls`", Kind::Str)]);
        assert_eq!(
            kinds("a.md", "**b** *i* _u_ a * b snake_case_x"),
            [
                ("**b**", Kind::Bold),
                ("*i*", Kind::Italic),
                ("_u_", Kind::Italic)
            ]
        );
    }

    #[test]
    fn markdown_blank_lines_around_blocks() {
        let md = [
            "# Title",         // 0
            "text",            // 1: blank before
            "- a",             // 2: blank before
            "  more",          // 3: list continuation
            "- b",             // 4
            "after",           // 5: blank before
            "```sh",           // 6: blank before
            "# not a heading", // 7: code, untouched
            "- not a list",    // 8
            "```",             // 9
            "```",             // 10: next fence, blank before
            "```",             // 11
            "## Next",         // 12: blank before
            "#hashtag",        // 13: not a heading, blank before (after heading)
            "",                // 14
            "1. one",          // 15
        ];
        assert_eq!(md_blank_lines(&md), [1, 2, 5, 6, 10, 12, 13]);
        assert!(md_blank_lines(&["# A", "", "b"]).is_empty());
        assert_eq!(
            md_extra_blanks(&["a", "", " ", "b", "```", "", "", "```"]),
            [2]
        );
    }

    #[test]
    fn properties_comments_only_at_line_start() {
        assert_eq!(
            kinds("a.properties", "  ! note"),
            [("! note", Kind::Comment)]
        );
        assert_eq!(kinds("a.properties", "# x"), [("# x", Kind::Comment)]);
        assert_eq!(
            kinds("a.properties", "msg=Hi! #1 on=true"),
            [("1", Kind::Number), ("true", Kind::Keyword)]
        );
    }

    #[test]
    fn markdown_fence_state() {
        let md = lang(Path::new("a.md")).unwrap();
        let mut fence = false;
        let rows = ["```sh", "ls # list", "# not a heading", "```", "# Heading"];
        let got: Vec<_> = rows
            .iter()
            .map(|r| code_tokens(md, r, &mut fence))
            .collect();
        assert_eq!(got[0], [(0..5, Kind::Str)]);
        assert_eq!(got[1], [(3..9, Kind::Comment)]);
        assert_eq!(got[2], [(0..15, Kind::Comment)]);
        assert_eq!(got[3], [(0..3, Kind::Str)]);
        assert_eq!(got[4], [(0..9, Kind::Keyword)]);
        assert!(!fence);
    }

    #[test]
    fn sql_keywords_ignore_case() {
        assert_eq!(
            kinds("q.sql", "Select x FROM t where s = 'select' -- end"),
            [
                ("Select", Kind::Keyword),
                ("FROM", Kind::Keyword),
                ("where", Kind::Keyword),
                ("'select'", Kind::Str),
                ("-- end", Kind::Comment),
            ]
        );
        assert_eq!(kinds("a.rs", "Let"), []);
    }

    #[test]
    fn detect_by_name() {
        let d = |name: &str, head: &[&str]| detect(Path::new(name), head);
        assert!(matches!(
            d("a.CSV", &["a;b", "1;2"]),
            Some(Syntax::Csv {
                sep: ';',
                header: true,
                ..
            })
        ));
        assert!(matches!(
            d("a.tsv", &[]),
            Some(Syntax::Csv {
                sep: '\t',
                header: false,
                ..
            })
        ));
        assert!(matches!(
            d("a.psv", &[]),
            Some(Syntax::Csv { sep: '|', .. })
        ));
        for log in [
            "app.log",
            "app.log.1",
            "x.log.2025-12-01",
            "syslog",
            "messages.2",
            "nohup.out",
            "e.err",
            "a.jsonl",
            "b.ndjson",
        ] {
            assert!(matches!(d(log, &[]), Some(Syntax::Log)), "{log}");
        }
        assert!(matches!(
            d("u_ex.log", &["#Software: Microsoft IIS"]),
            Some(Syntax::Csv {
                sep: ' ',
                w3c: true,
                ..
            })
        ));
        assert!(matches!(d("a.rs", &[]), Some(Syntax::Code(_))));
        assert!(d("syslogd.conf.bak", &[]).is_none());
        assert!(d("catalog", &[]).is_none());
    }

    #[test]
    fn csv_header_only_on_line_zero_and_cycle() {
        let mut syn = detect(Path::new("a.csv"), &["a,b", "1,2"]).unwrap();
        let first = LineState {
            fence: false,
            line: Some(0),
        };
        let header = |st: &mut LineState| tokens(&syn, "a,b", st)[0].1;
        assert_eq!(
            header(&mut LineState {
                line: Some(0),
                ..first
            }),
            Kind::Column {
                idx: 0,
                header: true
            }
        );
        assert_eq!(
            header(&mut LineState {
                line: Some(1),
                ..first
            }),
            Kind::Column {
                idx: 0,
                header: false
            }
        );
        assert_eq!(
            header(&mut LineState::default()),
            Kind::Column {
                idx: 0,
                header: false
            }
        );
        syn.cycle_sep(&["a,b", "1,2"]);
        assert_eq!(syn.sep(), Some(';'));
        assert!(matches!(syn, Syntax::Csv { header: false, .. }));
        for _ in 0..4 {
            syn.cycle_sep(&[]);
        }
        assert_eq!(syn.sep(), Some(','));
    }

    #[test]
    fn unknown_or_non_utf8_has_no_lang() {
        assert!(lang(Path::new("a.unknown")).is_none());
        assert!(lang(Path::new("Makefile")).is_none());
        #[cfg(unix)]
        {
            use std::os::unix::ffi::OsStrExt;
            let name = std::ffi::OsStr::from_bytes(b"a.\xffrs");
            assert!(lang(Path::new(name)).is_none());
        }
    }
}
