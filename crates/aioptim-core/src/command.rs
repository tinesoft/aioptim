//! Shell commands, reduced to what identifies them, so the same command counts as one across
//! runs with different flags, folders and pipes.

use std::path::PathBuf;

use crate::model::LineRange;

/// Programs that say little about what the command line is for.
const PREPARE: &[&str] = &[
    "cd", "pushd", "popd", "export", "source", ".", "set", "echo", "mkdir", "true", "sleep",
    "test", "[", "[[", "unset", "trap", "date",
];
/// Words to skip before the program.
const WRAPPERS: &[&str] = &["time", "nohup", "command", "exec", "env"];
/// Programs whose first argument is data, not a subcommand.
const PLAIN: &[&str] = &[
    "cat", "ls", "grep", "rg", "find", "sed", "awk", "head", "tail", "curl", "wget", "rm", "cp",
    "mv", "touch", "chmod", "psql", "sqlite3", "jq", "tree", "wc", "diff", "which", "kill", "ps",
];
/// Interpreters: the script is what matters.
const INTERPRETERS: &[&str] = &[
    "bash", "sh", "zsh", "node", "python", "python3", "ruby", "deno", "bun", "tsx",
];
/// Runners whose subcommand names another command.
const NESTED: &[&str] = &[
    "run",
    "exec",
    "compose",
    "dlx",
    "x",
    "tool",
    "poetry",
    "manage.py",
];

/// Programs that only show, find or move text and files.
const LIGHT: &[&str] = &[
    "cat", "ls", "grep", "rg", "find", "sed", "awk", "head", "tail", "nl", "less", "tree", "wc",
    "diff", "sort", "uniq", "cut", "jq", "rm", "cp", "mv", "touch", "chmod", "printf", "which",
    "pwd", "dirname", "basename", "realpath", "readlink", "kill", "pgrep", "ps", "wait", "ln",
];
/// Formatters take a second; what follows them on the line takes the time.
const FORMATTERS: &[&str] = &["cargo fmt", "rustfmt", "gofmt", "prettier"];
/// Git subcommands that do more than show or stage: they run hooks or use the network.
const GIT_WORK: &[&str] = &["commit", "push", "pull", "fetch", "clone"];
/// Shell words in front of a command.
const KEYWORDS: &[&str] = &["do", "then", "else", "elif", "if", "!", "{"];
/// Shell words that start or end a block, and hold no command.
const BLOCKS: &[&str] = &[
    "for", "while", "until", "done", "fi", "case", "esac", "break", "}",
];

type Chars<'a> = std::iter::Peekable<std::str::Chars<'a>>;

/// How deep `$(…)` may nest before the rest is taken as text.
const MAX_DEPTH: usize = 8;

/// Splits a command line into the words of each simple command, quotes removed. Pipes,
/// redirections and comments end a command. What `$(…)` runs comes after the command it is in.
#[derive(Default)]
struct Lexer {
    all: Vec<Vec<String>>,
    current: Vec<String>,
    /// The commands in the `$(…)` of the current one.
    inner: Vec<Vec<String>>,
    word: String,
    started: bool,
    /// After a pipe or a redirection, until the next command.
    skip: bool,
    /// Heredocs whose text starts on the next line.
    heredocs: Vec<String>,
    /// Open `(`.
    groups: usize,
    depth: usize,
}

fn commands(line: &str) -> Vec<Vec<String>> {
    commands_at(line, 0)
}

fn commands_at(line: &str, depth: usize) -> Vec<Vec<String>> {
    let lexer = Lexer {
        depth,
        ..Lexer::default()
    };
    lexer.run(line)
}

impl Lexer {
    fn run(mut self, line: &str) -> Vec<Vec<String>> {
        let mut chars = line.chars().peekable();
        while let Some(c) = chars.next() {
            match c {
                '\\' => match chars.next() {
                    Some('\n') | None => {}
                    Some(n) => self.push(n),
                },
                '\'' => {
                    self.started = true;
                    self.word.extend(chars.by_ref().take_while(|q| *q != '\''));
                }
                '"' => self.quoted(&mut chars),
                '$' if chars.peek() == Some(&'(') => self.substitution(&mut chars),
                '(' if !self.started => {
                    self.groups += 1;
                    self.end_command();
                }
                ')' if self.groups > 0 => {
                    self.groups -= 1;
                    self.end_command();
                }
                '&' if chars.peek() == Some(&'>') => {
                    self.end_word();
                    self.skip = true;
                }
                // `2>&1` is a redirection, not the end of a command.
                '&' if self.skip && chars.peek().is_some_and(char::is_ascii_digit) => {}
                '<' if chars.peek() == Some(&'<') => {
                    self.end_word();
                    self.skip = true;
                    self.heredocs.extend(heredoc(&mut chars));
                }
                '\n' => {
                    self.end_command();
                    for end in std::mem::take(&mut self.heredocs) {
                        skip_text(&mut chars, &end);
                    }
                }
                '&' | ';' => self.end_command(),
                '|' => {
                    if chars.next_if_eq(&'|').is_some() {
                        self.end_command();
                    } else {
                        self.end_word();
                        self.skip = true;
                    }
                }
                '>' | '<' => {
                    if self.word.bytes().all(|b| b.is_ascii_digit()) {
                        self.word.clear(); // the `2` of `2>`
                    }
                    self.end_word();
                    self.skip = true;
                }
                '#' if !self.started => while chars.next_if(|n| *n != '\n').is_some() {},
                c if c.is_whitespace() => self.end_word(),
                c => self.push(c),
            }
        }
        self.end_command();
        self.all
    }

    fn push(&mut self, c: char) {
        self.word.push(c);
        self.started = true;
    }

    fn end_word(&mut self) {
        let word = std::mem::take(&mut self.word);
        if !self.skip && !word.is_empty() {
            self.current.push(word);
        }
        self.started = false;
    }

    fn end_command(&mut self) {
        self.end_word();
        self.skip = false;
        let current = std::mem::take(&mut self.current);
        if !current.is_empty() {
            self.all.push(current);
        }
        self.all.append(&mut self.inner);
    }

    fn quoted(&mut self, chars: &mut Chars) {
        self.started = true;
        while let Some(q) = chars.next() {
            match q {
                '"' => break,
                '\\' => self.word.extend(chars.next()),
                '$' if chars.peek() == Some(&'(') => self.substitution(chars),
                q => self.word.push(q),
            }
        }
    }

    /// `$(…)`, after its `$`. In the word it is only `$()`.
    fn substitution(&mut self, chars: &mut Chars) {
        self.push('$');
        if self.depth >= MAX_DEPTH {
            return;
        }
        let mut ahead = chars.clone();
        ahead.next();
        let Some(inside) = until_closed(&mut ahead) else {
            // Without a closing bracket it is text, and so is every later one.
            self.depth = MAX_DEPTH;
            return;
        };
        *chars = ahead;
        self.word.push_str("()");
        if !self.skip && !inside.starts_with('(') {
            self.inner.extend(commands_at(&inside, self.depth + 1));
        }
    }
}

/// The text up to the `)` that closes a `$(`, which it consumes.
fn until_closed(chars: &mut Chars) -> Option<String> {
    let mut out = String::new();
    let mut open = 0;
    let mut quote = None;
    let mut heredocs: Vec<String> = vec![];
    while let Some(c) = chars.next() {
        match (quote, c) {
            (Some('\''), '\'') | (Some('"'), '"') => quote = None,
            (Some('\''), _) => {}
            (_, '\\') => {
                out.push(c);
                out.extend(chars.next());
                continue;
            }
            (Some(_), _) => {}
            (None, '\'' | '"') => quote = Some(c),
            (None, '(') => open += 1,
            (None, ')') if open == 0 => return Some(out),
            (None, ')') => open -= 1,
            (None, '<') if chars.peek() == Some(&'<') => {
                // The text is dropped here, so nothing in it is taken for a command.
                heredocs.extend(heredoc(chars));
                out.push_str("< heredoc");
                continue;
            }
            (None, '\n') => {
                for end in heredocs.drain(..) {
                    skip_text(chars, &end);
                }
            }
            _ => {}
        }
        out.push(c);
    }
    None
}

/// The word that ends a heredoc, from the second `<` on; `None` for `<<<`, which is a string.
fn heredoc(chars: &mut Chars) -> Option<String> {
    chars.next();
    if chars.next_if_eq(&'<').is_some() {
        return None;
    }
    while chars.next_if(|n| matches!(n, '-' | ' ')).is_some() {}
    let mut end = String::new();
    while let Some(n) =
        chars.next_if(|n| !n.is_whitespace() && !matches!(n, ';' | '&' | '|' | '>' | '<' | ')'))
    {
        if !matches!(n, '\'' | '"' | '\\') {
            end.push(n);
        }
    }
    Some(end).filter(|e| !e.is_empty())
}

/// Skips the lines of a heredoc, up to the one that ends it.
fn skip_text(chars: &mut Chars, end: &str) {
    while chars.peek().is_some() {
        let line: String = chars.by_ref().take_while(|n| *n != '\n').collect();
        if line.trim_start_matches('\t') == end {
            break;
        }
    }
}

fn is_assignment(word: &str) -> bool {
    word.split_once('=').is_some_and(|(name, _)| {
        !name.is_empty() && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
    })
}

/// Drops leading options, and the values of those in `with_value`.
fn skip_options<'a>(mut words: &'a [String], with_value: &[&str]) -> &'a [String] {
    while let Some(w) = words.first().filter(|w| w.starts_with('-')) {
        let n = if with_value.contains(&w.as_str()) {
            2
        } else {
            1
        };
        words = &words[n.min(words.len())..];
    }
    words
}

/// A command without the shell words, `sudo`, `timeout 60` or variables in front, and without
/// the options between `git` and its subcommand.
fn strip_wrappers(words: &[String]) -> Vec<String> {
    let mut rest = words;
    loop {
        match rest.first().map(String::as_str) {
            Some("sudo") => rest = skip_options(&rest[1..], &["-u", "-g"]),
            Some("timeout") => {
                rest = skip_options(&rest[1..], &["-s", "-k"]);
                if rest
                    .first()
                    .is_some_and(|w| w.as_bytes()[0].is_ascii_digit())
                {
                    rest = &rest[1..];
                }
            }
            Some(w) if is_assignment(w) || WRAPPERS.contains(&w) || KEYWORDS.contains(&w) => {
                rest = &rest[1..];
            }
            Some("git") => {
                let mut out = vec!["git".to_owned()];
                out.extend_from_slice(skip_options(&rest[1..], &["-C", "-c"]));
                return out;
            }
            _ => return rest.to_vec(),
        }
    }
}

/// The words of the command that does the work: not the `cd` or `export` before it.
fn main_command(line: &str) -> Vec<String> {
    let mut fallback = vec![];
    for words in commands(line) {
        let rest = strip_wrappers(&words);
        let Some(program) = rest.first() else {
            continue;
        };
        if PREPARE.contains(&program.as_str()) {
            if fallback.is_empty() {
                fallback = rest;
            }
            continue;
        }
        return rest;
    }
    fallback
}

/// What the command is, without its arguments: `cargo test`, `npm run lint`, `./scripts/e2e.sh`.
pub(crate) fn key(line: &str) -> String {
    name(&main_command(line))
}

/// What a command in a line does.
enum Work {
    /// It prepares, or shows and moves files.
    Light,
    /// A script typed in the line, such as `python3 - <<EOF`: rarely the slow part.
    Inline(String),
    /// Anything else, named as `key` does.
    Real(String),
}

fn work(words: &[String]) -> Work {
    let rest = strip_wrappers(words);
    let Some(program) = rest.first().and_then(|w| w.rsplit('/').next()) else {
        return Work::Light;
    };
    let light = PREPARE.contains(&program)
        || LIGHT.contains(&program)
        || BLOCKS.contains(&program)
        || program == "git" && !rest.get(1).is_some_and(|w| GIT_WORK.contains(&w.as_str()));
    let name = name(&rest);
    if light || name.is_empty() || FORMATTERS.contains(&name.as_str()) {
        return Work::Light;
    }
    if INTERPRETERS.contains(&program) {
        let option = rest.get(1).map_or("-", String::as_str);
        if matches!(program, "bash" | "sh" | "zsh") && option.starts_with('-') {
            if let (true, Some(script)) = (option.ends_with('c'), rest.get(2)) {
                return match worker(script) {
                    Some(name) => Work::Real(name),
                    None => Work::Light,
                };
            }
        }
        if matches!(option, "-" | "-c" | "-e") {
            return Work::Inline(name);
        }
    }
    Work::Real(name)
}

/// The first command in the line that does more than prepare, or show and move files. `None`
/// when there is none: `cat a; sed -n 1,5p b`.
pub(crate) fn worker(line: &str) -> Option<String> {
    commands(line).iter().find_map(|words| match work(words) {
        Work::Real(name) => Some(name),
        Work::Light | Work::Inline(_) => None,
    })
}

/// The command that most likely printed the output, and whether it is the only one that could
/// have. `None` when the line only shows files or diffs.
pub(crate) fn printer(line: &str) -> Option<(String, bool)> {
    let mut inline = None;
    let mut others = 0;
    let mut real = None;
    for words in commands(line) {
        let quiet = strip_wrappers(&words)
            .first()
            .is_none_or(|w| PREPARE.contains(&w.as_str()) || BLOCKS.contains(&w.as_str()));
        if quiet {
            continue;
        }
        others += 1;
        match work(&words) {
            Work::Real(name) => real = real.or(Some(name)),
            Work::Inline(name) => inline = inline.or(Some(name)),
            Work::Light => {}
        }
    }
    real.or(inline).map(|name| (name, others == 1))
}

/// The file a line shows, and which lines of it, when that is all the line does: `cat a.rs`,
/// `sed -n '10,40p' a.rs`, `nl -ba a.rs | sed -n '10,40p'`. For harnesses without a read tool.
pub(crate) fn file_read(line: &str) -> Option<(PathBuf, LineRange)> {
    let (line, piped) = match line.rsplit_once('|') {
        Some((head, tail)) => match commands(tail).as_slice() {
            [words] => (
                head,
                Some(shown(words).filter(|(file, _)| file.is_none())?.1),
            ),
            _ => return None,
        },
        None => (line, None),
    };
    if line.contains(['|', '>', '<', '`']) {
        return None;
    }
    let mut folder = PathBuf::new();
    let mut found = None;
    for words in commands(line) {
        match words.as_slice() {
            [cd, to] if cd == "cd" && found.is_none() => folder.push(to),
            _ if found.is_some() => return None,
            _ => found = Some(shown(&words)?),
        }
    }
    let (file, range) = found?;
    let file = file.filter(|f| !f.contains(['*', '?', '$', '{']))?;
    let range = match (range, piped) {
        (range, None) => range,
        (LineRange::Whole, Some(piped)) => piped,
        _ => return None,
    };
    Some((folder.join(file), range))
}

/// The only file a `cat`, `nl`, `head` or `sed -n` shows, if it names one, and its lines.
fn shown(words: &[String]) -> Option<(Option<String>, LineRange)> {
    let (program, args) = words.split_first()?;
    let mut range = LineRange::Whole;
    let mut files = vec![];
    match program.as_str() {
        "cat" | "nl" => files.extend(args.iter().filter(|a| !a.starts_with('-'))),
        "head" => {
            let mut count = 10;
            let mut args = args.iter();
            while let Some(arg) = args.next() {
                match arg.strip_prefix('-') {
                    Some("n") => count = args.next()?.parse().ok()?,
                    Some(n) => count = n.trim_start_matches('n').parse().ok()?,
                    None => files.push(arg),
                }
            }
            range = LineRange::Lines(1, count);
        }
        "sed" => {
            let [flag, script, rest @ ..] = args else {
                return None;
            };
            let lines = script.strip_suffix('p').filter(|_| flag == "-n")?;
            let (from, to) = lines.split_once(',').unwrap_or((lines, lines));
            let to = if to == "$" {
                u64::MAX
            } else {
                to.parse().ok()?
            };
            range = LineRange::Lines(from.parse().ok()?, to);
            files.extend(rest);
        }
        _ => return None,
    }
    match files.as_slice() {
        [] => Some((None, range)),
        [file] => Some((Some((*file).clone()), range)),
        _ => None,
    }
}

/// The time the line sleeps on purpose. `None` when it waits for something else to finish, so
/// its time says nothing about the commands in it: a loop around `sleep`, or a CI run watched.
pub(crate) fn sleep_ms(line: &str) -> Option<u64> {
    let all: Vec<Vec<String>> = commands(line);
    let starts = |w: &str| all.iter().any(|c| c[0] == w);
    let mut total = 0.0;
    for words in all.iter().map(|c| strip_wrappers(c)) {
        match words.first().map(String::as_str) {
            Some("gh") if words.iter().any(|w| w == "watch" || w == "--watch") => return None,
            Some("sleep") => total += words[1..].iter().filter_map(|w| seconds(w)).sum::<f64>(),
            _ => {}
        }
    }
    // `break` is only there to stop waiting.
    let polls = starts("while")
        || starts("until")
        || starts("for") && {
            all.iter()
                .any(|c| strip_wrappers(c).first().is_some_and(|w| w == "break"))
        };
    (total == 0.0 || !polls).then_some((total * 1000.0) as u64)
}

/// `90`, `1.5m`, `2h`.
fn seconds(word: &str) -> Option<f64> {
    let (number, unit) = match word.char_indices().last()? {
        (i, 's') => (&word[..i], 1.0),
        (i, 'm') => (&word[..i], 60.0),
        (i, 'h') => (&word[..i], 3600.0),
        _ => (word, 1.0),
    };
    let n: f64 = number.parse().ok()?;
    (n.is_finite() && n >= 0.0).then_some(n * unit)
}

fn name(words: &[String]) -> String {
    let Some(first) = words.first() else {
        return String::new();
    };
    let program = if first.starts_with("./") {
        first.as_str()
    } else {
        first.rsplit(['/', '\\']).next().unwrap_or(first)
    };
    let mut args = words[1..].iter().filter(|w| !w.starts_with('-'));
    let mut out = program.to_owned();
    if PLAIN.contains(&program) {
        return out;
    }
    if program == "npx" || program == "bunx" {
        return args.next().cloned().unwrap_or(out);
    }
    if INTERPRETERS.contains(&program) {
        if words.get(1).is_some_and(|w| w == "-m") {
            return words[..words.len().min(3)].join(" ");
        }
        if words.get(1).is_some_and(|w| w == "-c" || w == "-e") {
            return out;
        }
    }
    for _ in 0..3 {
        let Some(arg) = args.next() else { break };
        let is_script = INTERPRETERS.contains(&program);
        let is_name = arg.len() <= 40
            && arg
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-_:.@".contains(&b))
            && arg.as_bytes()[0].is_ascii_alphabetic();
        if !(is_name || is_script) {
            break;
        }
        out.push(' ');
        out.push_str(arg);
        if !NESTED.contains(&arg.as_str()) {
            break;
        }
    }
    out
}

/// Programs that can't change anything, whatever their options.
const READ_ONLY: &[&str] = &[
    "cat", "ls", "grep", "rg", "head", "tail", "nl", "tree", "wc", "diff", "cut", "jq", "which",
    "pwd", "dirname", "basename", "realpath", "readlink", "ps", "pgrep", "cd", "echo", "true",
    "test", "[", "[[", "date", "printf",
];
/// Read-only too, unless an option makes them write.
const READ_ONLY_MOSTLY: &[&str] = &["find", "sed", "awk", "sort", "uniq"];
const GIT_READ_ONLY: &[&str] = &[
    "status",
    "log",
    "diff",
    "show",
    "blame",
    "ls-files",
    "rev-parse",
    "grep",
    "describe",
];
/// Programs that look for something, rather than show what they are told to.
const SEARCHES: &[&str] = &["grep", "rg", "find", "ls", "tree"];

/// What a line that only looks at files does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Look {
    Search,
    Show,
}

/// A shell line, taken apart once for all the rules.
#[derive(Debug, Default)]
pub(crate) struct Line {
    /// Each command as `key` names it, in order.
    pub names: Vec<String>,
    /// The files and folders it names, from where the line starts.
    pub paths: Vec<String>,
    /// `None` when it does more than look.
    pub look: Option<Look>,
    /// No option can make any of its commands write, so a permission for all of them is safe.
    pub harmless: bool,
    /// Files it puts back as Git has them.
    pub restored: Vec<String>,
}

impl Line {
    pub fn read(text: &str) -> Line {
        let mut out = Line {
            harmless: true,
            ..Line::default()
        };
        let mut only_looks = !writes(text);
        let mut search = false;
        let mut shows = false;
        let mut dir = String::new();
        for words in commands(text) {
            let words = strip_wrappers(&words);
            let Some(program) = words.first().and_then(|w| w.rsplit('/').next()) else {
                continue;
            };
            let args = &words[1..];
            if program == "cd" {
                match args.first() {
                    Some(to) if to.starts_with('/') => dir = to.clone(),
                    Some(to) => dir = join(&dir, to),
                    None => {}
                }
                continue;
            }
            let git = (program == "git").then(|| args.first().map_or("", String::as_str));
            let strict =
                READ_ONLY.contains(&program) || git.is_some_and(|sub| GIT_READ_ONLY.contains(&sub));
            let mostly = READ_ONLY_MOSTLY.contains(&program)
                && !args.iter().any(|a| {
                    a.starts_with("-i")
                        || a.starts_with("-o")
                        || matches!(a.as_str(), "-delete" | "-exec" | "-execdir" | "--in-place")
                });
            out.harmless &= strict;
            if !BLOCKS.contains(&program) {
                only_looks &= strict || mostly;
            }
            if SEARCHES.contains(&program) || git == Some("grep") {
                search = true;
            } else if !PREPARE.contains(&program) {
                shows = true;
            }
            if matches!(git, Some("checkout" | "restore")) {
                out.restored.extend(restored(args, &dir));
            }
            out.names.push(name(&words));
            out.paths
                .extend(args.iter().filter_map(|w| path(w)).map(|p| join(&dir, p)));
        }
        out.look = match (only_looks, search, shows) {
            (true, true, _) => Some(Look::Search),
            (true, false, true) => Some(Look::Show),
            _ => None,
        };
        out.harmless &= only_looks;
        out
    }
}

/// Whether what the lexer leaves out may write: a redirection to a file, or a pipe into a
/// program that does more than show.
fn writes(line: &str) -> bool {
    let plain = line
        .replace("2>&1", "")
        .replace(">/dev/null", "")
        .replace("> /dev/null", "")
        .replace("->", "")
        .replace("=>", "");
    let piped = plain.split('|').skip(1).any(|rest| {
        let program = rest.split_whitespace().next().unwrap_or("");
        // Inside a quoted pattern, such as `a\|b`, anything may follow.
        matches!(
            program,
            "xargs" | "sh" | "bash" | "zsh" | "tee" | "python" | "python3" | "node" | "patch"
        )
    });
    plain.contains('>') || plain.contains('`') || piped
}

fn join(dir: &str, path: &str) -> String {
    let path = path.trim_start_matches("./");
    if dir.is_empty() || path.starts_with('/') {
        path.to_owned()
    } else {
        format!("{}/{path}", dir.trim_end_matches('/'))
    }
}

/// `word` when it is a path rather than an option, a pattern or an address.
fn path(word: &str) -> Option<&str> {
    let word = word.trim_end_matches('/');
    let plain = !word.is_empty()
        && word.len() <= 200
        && word
            .chars()
            .all(|c| c.is_alphanumeric() || "/._-@+".contains(c));
    let named = word.contains('/') && !word.contains("//")
        || word
            .rsplit_once('.')
            .is_some_and(|(stem, ext)| !stem.is_empty() && (1..=8).contains(&ext.len()));
    (plain && named && !word.starts_with('-') && !word.starts_with("..")).then_some(word)
}

/// The files of `git checkout -- a` and `git restore a`.
fn restored(args: &[String], dir: &str) -> Vec<String> {
    let files = match args.first().map(String::as_str) {
        Some("checkout") => match args.iter().position(|a| a == "--") {
            Some(at) => &args[at + 1..],
            None => return vec![],
        },
        _ if args.iter().any(|a| a == "--staged" || a == "-S") => return vec![],
        _ => &args[1..],
    };
    files
        .iter()
        .filter_map(|w| path(w))
        .map(|p| join(dir, p))
        .collect()
}

/// Words that name a lint, format or type check: quick enough to run on every commit.
const CHECKS: &[&str] = &[
    "clippy",
    "eslint",
    "prettier",
    "tsc",
    "ruff",
    "mypy",
    "pyright",
    "biome",
    "stylelint",
    "golangci-lint",
    "rubocop",
    "shellcheck",
    "lint",
    "typecheck",
    "type-check",
    "check-types",
];

/// Whether a command, as `Line::names` has it, is a lint, format or type check.
pub(crate) fn is_check(name: &str) -> bool {
    name == "cargo fmt"
        || name.split(' ').any(|w| {
            let first = w.split(':').next().unwrap_or(w);
            CHECKS.contains(&w)
                || CHECKS.contains(&first) && !w.ends_with("fix")
                || matches!(
                    w,
                    "format:check" | "fmt:check" | "check:format" | "check:types"
                )
        })
}

/// Whether a command, as `Line::names` has it, runs tests.
pub(crate) fn is_test(name: &str) -> bool {
    name.split([' ', ':']).any(|w| {
        matches!(
            w,
            "test"
                | "tests"
                | "nextest"
                | "pytest"
                | "jest"
                | "vitest"
                | "mocha"
                | "playwright"
                | "rspec"
                | "phpunit"
                | "ctest"
        )
    })
}

/// The script files a line runs: `./scripts/a.sh`, and what it gives an interpreter.
pub(crate) fn scripts(line: &str) -> Vec<String> {
    commands(line)
        .iter()
        .filter_map(|words| {
            let words = strip_wrappers(words);
            let program = words.first()?;
            let script = if INTERPRETERS.contains(&program.as_str()) {
                words.get(1)?
            } else {
                program
            };
            path(script)
                .filter(|p| !p.starts_with('/'))
                .map(|p| p.trim_start_matches("./").to_owned())
        })
        .collect()
}
