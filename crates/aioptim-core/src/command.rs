//! Shell commands, reduced to what identifies them, so the same command counts as one across
//! runs with different flags, folders and pipes.

/// Programs that say little about what the command line is for.
const PREPARE: &[&str] = &[
    "cd", "pushd", "popd", "export", "source", ".", "set", "echo", "mkdir", "true", "sleep",
    "test", "[",
];
/// Words to skip before the program.
const WRAPPERS: &[&str] = &["sudo", "time", "nohup", "command", "exec", "env"];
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
    "pwd", "kill", "pgrep", "ps", "wait",
];
/// Formatters take a second; what follows them on the line takes the time.
const FORMATTERS: &[&str] = &["cargo fmt", "rustfmt", "gofmt", "prettier"];
/// Git subcommands that do more than show or stage: they run hooks or use the network.
const GIT_WORK: &[&str] = &["commit", "push", "pull", "fetch", "clone"];
/// Shell words in front of a command.
const KEYWORDS: &[&str] = &["do", "then", "else", "elif", "if", "!", "{", "("];
/// Shell words that start or end a block, and hold no command.
const BLOCKS: &[&str] = &["for", "done", "fi", "case", "esac", "}", ")"];
/// A shorter `sleep` only gives another program time to start.
const WAIT_SECS: f64 = 10.0;

/// The words of each simple command in a command line, quotes removed. Pipes, redirections and
/// comments end a command.
fn commands(line: &str) -> Vec<Vec<String>> {
    let mut all: Vec<Vec<String>> = vec![vec![]];
    let mut word = String::new();
    let mut started = false;
    let mut skip = false; // after a pipe or a redirection, until the next command
    let mut heredocs: Vec<String> = vec![]; // whose text starts on the next line
    let mut chars = line.chars().peekable();
    macro_rules! end_word {
        () => {
            if started && !skip && !word.is_empty() {
                all.last_mut()
                    .expect("never empty")
                    .push(std::mem::take(&mut word));
            }
            word.clear();
            #[allow(unused_assignments)]
            {
                started = false;
            }
        };
    }
    while let Some(c) = chars.next() {
        match c {
            '\\' => match chars.next() {
                Some('\n') | None => {}
                Some(n) => {
                    word.push(n);
                    started = true;
                }
            },
            '\'' | '"' => {
                started = true;
                while let Some(q) = chars.next() {
                    if q == c {
                        break;
                    }
                    if q == '\\' && c == '"' {
                        word.extend(chars.next());
                    } else {
                        word.push(q);
                    }
                }
            }
            '&' if chars.peek() == Some(&'>') => {
                end_word!();
                skip = true;
            }
            '<' if chars.peek() == Some(&'<') => {
                end_word!();
                skip = true;
                chars.next();
                if chars.peek() == Some(&'<') {
                    chars.next(); // `<<<` is only a string
                    continue;
                }
                while chars.peek().is_some_and(|n| matches!(n, '-' | ' ')) {
                    chars.next();
                }
                let mut end = String::new();
                while let Some(&n) = chars.peek() {
                    if n.is_whitespace() || matches!(n, ';' | '&' | '|' | '>' | '<' | ')') {
                        break;
                    }
                    if !matches!(n, '\'' | '"' | '\\') {
                        end.push(n);
                    }
                    chars.next();
                }
                if !end.is_empty() {
                    heredocs.push(end);
                }
            }
            '\n' if !heredocs.is_empty() => {
                end_word!();
                for end in heredocs.drain(..) {
                    while chars.peek().is_some() {
                        let text: String = chars.by_ref().take_while(|n| *n != '\n').collect();
                        if text.trim_start_matches('\t') == end {
                            break;
                        }
                    }
                }
                skip = false;
                all.push(vec![]);
            }
            '&' | ';' | '\n' => {
                // `2>&1` is a redirection, not the end of a command.
                if c == '&' && skip && chars.peek().is_some_and(char::is_ascii_digit) {
                    continue;
                }
                end_word!();
                while chars.peek() == Some(&c) {
                    chars.next();
                }
                skip = false;
                all.push(vec![]);
            }
            '|' => {
                end_word!();
                if chars.peek() == Some(&'|') {
                    chars.next();
                    skip = false;
                    all.push(vec![]);
                } else {
                    skip = true;
                }
            }
            '>' | '<' => {
                if !word.is_empty() && word.bytes().all(|b| b.is_ascii_digit()) {
                    word.clear();
                    started = false;
                }
                end_word!();
                skip = true;
            }
            '#' if !started => {
                while chars.peek().is_some_and(|n| *n != '\n') {
                    chars.next();
                }
            }
            c if c.is_whitespace() => {
                end_word!();
            }
            c => {
                word.push(c);
                started = true;
            }
        }
    }
    end_word!();
    all.retain(|w| !w.is_empty());
    all
}

fn is_assignment(word: &str) -> bool {
    word.split_once('=').is_some_and(|(name, _)| {
        !name.is_empty() && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
    })
}

/// A command without `sudo`, `timeout 60` or variables in front.
fn unwrap(words: &[String]) -> &[String] {
    let mut rest = words;
    loop {
        match rest.first().map(String::as_str) {
            // `D=$(cat path)`: the value goes on until the bracket closes.
            Some(w) if is_assignment(w) && w.contains("$(") && !w.ends_with(')') => {
                let end = rest.iter().position(|w| w.ends_with(')'));
                rest = &rest[end.map_or(rest.len(), |i| i + 1)..];
            }
            Some(w) if is_assignment(w) || WRAPPERS.contains(&w) => rest = &rest[1..],
            Some("timeout") => {
                rest = &rest[1..];
                while rest
                    .first()
                    .is_some_and(|w| w.starts_with('-') || w.as_bytes()[0].is_ascii_digit())
                {
                    rest = &rest[1..];
                }
            }
            _ => return rest,
        }
    }
}

/// The words of the command that does the work: not the `cd` or `export` before it, and
/// without `sudo`, `timeout 60` or variables in front.
fn main_command(line: &str) -> Vec<String> {
    let mut fallback = vec![];
    for words in commands(line) {
        let rest = unwrap(&words);
        let Some(program) = rest.first() else {
            continue;
        };
        if PREPARE.contains(&program.as_str()) {
            if fallback.is_empty() {
                fallback = rest.to_vec();
            }
            continue;
        }
        return rest.to_vec();
    }
    fallback
}

/// What the command is, without its arguments: `cargo test`, `npm run lint`, `./scripts/e2e.sh`.
pub(crate) fn key(line: &str) -> String {
    name(&main_command(line))
}

/// The first command in the line that does more than prepare, or show and move files, named as
/// `key` does. `None` when there is none: `cat a; sed -n 1,5p b`.
pub(crate) fn worker(line: &str) -> Option<String> {
    commands(line).iter().find_map(|words| {
        let mut rest = words.as_slice();
        while rest.first().is_some_and(|w| KEYWORDS.contains(&w.as_str())) {
            rest = &rest[1..];
        }
        let rest = unwrap(rest);
        let program = rest.first()?.rsplit('/').next()?;
        let second = rest.get(1).map(String::as_str);
        let inline = INTERPRETERS.contains(&program)
            && second.is_none_or(|w| matches!(w, "-" | "-c" | "-e"));
        let light = PREPARE.contains(&program)
            || LIGHT.contains(&program)
            || BLOCKS.contains(&program)
            || matches!(program, "while" | "until")
            || inline
            || program == "git" && !rest[1..].iter().any(|w| GIT_WORK.contains(&w.as_str()));
        (!light)
            .then(|| name(rest))
            .filter(|n| !n.is_empty() && !FORMATTERS.contains(&n.as_str()))
    })
}

/// Whether the line waits for something else to finish: a loop around `sleep`, a long `sleep`,
/// or a CI run being watched. Its time says nothing about the commands in it.
pub(crate) fn waits(line: &str) -> bool {
    let all = commands(line);
    let has = |words: &[String], w: &str| words.iter().any(|x| x == w);
    let loops = all
        .iter()
        .any(|c| matches!(c[0].as_str(), "while" | "until" | "for"));
    all.iter().any(|c| {
        let long = |w: &String| {
            w.trim_end_matches('s')
                .parse()
                .is_ok_and(|n: f64| n >= WAIT_SECS)
        };
        has(c, "sleep") && (loops || c.last().is_some_and(long))
            || c[0] == "gh" && (has(c, "watch") || has(c, "--watch"))
    })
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
