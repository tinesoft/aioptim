//! The `aioptim` command line and terminal UI. Exit codes: 0 done, 1 something failed, 2 a wrong
//! argument.

use std::io::{self, BufRead, IsTerminal, Write};
use std::path::PathBuf;
use std::process::ExitCode;

use aioptim_core::{Aioptim, Env, Error, Filter, Finding, FixKind, HarnessId, Prices, Progress};
use chrono::{DateTime, Duration, Utc};
use clap::{Args, Parser, Subcommand};

pub mod app;
mod clipboard;
mod download;
mod style;
mod text;
pub mod theme;
mod tui;
mod ui;

use style::Style;

/// Find what to change in your projects to spend fewer tokens and less time on AI coding.
///
/// Without a command, it opens the terminal UI.
#[derive(Parser)]
#[command(
    name = "aioptim",
    version,
    about,
    args_conflicts_with_subcommands = true
)]
struct Cli {
    #[command(subcommand)]
    command: Option<Command>,
    #[command(flatten)]
    findings: FindingsArgs,
}

#[derive(Subcommand)]
enum Command {
    /// List what to change, by project, most valuable first (the default without a terminal)
    Findings(FindingsArgs),
    /// Show what the fix of a finding changes, then write it after a yes
    Fix {
        /// The id of the finding, as `aioptim findings` shows it
        finding: String,
    },
    /// Take back an applied fix after a yes, or list them and whether they worked
    Undo {
        /// The id of the applied fix; without it, all are listed
        fix: Option<String>,
    },
    /// List every harness, its sessions and what they let aioptim find
    Sources {
        /// One JSON object per line
        #[arg(long)]
        json: bool,
    },
    /// Show the date of the model prices, or update them
    Prices {
        #[command(subcommand)]
        action: Option<PricesAction>,
    },
}

#[derive(Subcommand)]
enum PricesAction {
    /// Download a newer price table from models.dev, after asking
    Update,
}

#[derive(Args)]
struct FindingsArgs {
    /// Only this project, such as `.`
    #[arg(long, value_name = "PATH")]
    project: Option<PathBuf>,
    /// Only these harnesses, such as `cla,cdx`
    #[arg(long, value_name = "CODES", value_delimiter = ',', value_parser = harness)]
    harness: Vec<HarnessId>,
    /// How far back to look: `7d`, `4w`, or `all` [default: 30d, or since_days in config.toml]
    #[arg(long, value_name = "TIME", value_parser = since)]
    since: Option<Since>,
    /// How many sessions must show a problem [default: 2, or min_sessions in config.toml]
    #[arg(long, value_name = "N", value_parser = clap::value_parser!(u32).range(1..))]
    min_sessions: Option<u32>,
    /// One JSON object per finding and line
    #[arg(long)]
    json: bool,
}

impl FindingsArgs {
    /// Whether anything was asked for.
    fn any(&self) -> bool {
        self.project.is_some()
            || !self.harness.is_empty()
            || self.since.is_some()
            || self.min_sessions.is_some()
            || self.json
    }
}

fn harness(code: &str) -> Result<HarnessId, String> {
    HarnessId::from_code(code).ok_or_else(|| {
        let known: Vec<_> = HarnessId::all().iter().map(|h| h.code).collect();
        format!("unknown harness; use one of {}", known.join(", "))
    })
}

#[derive(Debug, Clone, Copy)]
enum Since {
    All,
    Days(i64),
}

fn since(text: &str) -> Result<Since, String> {
    if text == "all" {
        return Ok(Since::All);
    }
    let wrong = || "use a number of days or weeks, such as 30d or 4w, or `all`".to_owned();
    let (number, days) = match text.strip_suffix('w') {
        Some(n) => (n, 7),
        None => (text.strip_suffix('d').ok_or_else(wrong)?, 1),
    };
    match number.parse::<i64>() {
        Ok(n) if (1..=36_500).contains(&n) => Ok(Since::Days(n * days)),
        _ => Err(wrong()),
    }
}

/// Runs the command line of this process.
pub fn run() -> ExitCode {
    let cli = Cli::parse();
    let env = Env::from_process();
    let terminal = io::stdin().is_terminal() && io::stdout().is_terminal();
    let command = match cli.command {
        None if terminal && !cli.findings.any() => None,
        None => Some(Command::Findings(cli.findings)),
        command => command,
    };
    let result = match command {
        None => tui::run(env),
        Some(command) => run_command(command, env),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        // The reader of a pipe went away, as `head` does.
        Err(e) if is_broken_pipe(e.as_ref()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("aioptim: {e}");
            ExitCode::FAILURE
        }
    }
}

fn run_command(command: Command, env: Env) -> Outcome {
    match command {
        Command::Findings(args) => findings(env, &args, Utc::now()),
        Command::Fix { finding } => asking("fix").and_then(|()| {
            fix(
                env,
                &finding,
                Utc::now(),
                &mut io::stdin().lock(),
                &mut io::stdout(),
            )
        }),
        Command::Undo { fix: None } => applied(env),
        Command::Undo { fix: Some(fix) } => asking("undo")
            .and_then(|()| undo(env, &fix, &mut io::stdin().lock(), &mut io::stdout())),
        Command::Sources { json } => sources(env, json),
        Command::Prices { action: None } => show_prices(&env),
        Command::Prices {
            action: Some(PricesAction::Update),
        } => asking("prices update").and_then(|()| {
            update_prices(
                &env,
                &mut io::stdin().lock(),
                &mut io::stderr(),
                &Utc::now().format("%Y-%m-%d").to_string(),
            )
        }),
    }
}

type Outcome = Result<(), Box<dyn std::error::Error>>;

/// Refuses a command that asks when nobody is there to answer: a script can't say yes for the
/// user.
fn asking(command: &str) -> Outcome {
    if io::stdin().is_terminal() {
        Ok(())
    } else {
        Err(format!("`{command}` asks before it changes anything, so it needs a terminal").into())
    }
}

/// Whether the answer is a yes. No answer is a no.
fn yes(input: &mut dyn BufRead, output: &mut dyn Write, question: &str) -> io::Result<bool> {
    write!(output, "{question} [y/N] ")?;
    output.flush()?;
    let mut answer = String::new();
    input.read_line(&mut answer)?;
    let answer = answer.trim().to_ascii_lowercase();
    Ok(matches!(answer.as_str(), "y" | "yes"))
}

fn is_broken_pipe(e: &(dyn std::error::Error + 'static)) -> bool {
    e.downcast_ref::<io::Error>()
        .is_some_and(|e| e.kind() == io::ErrorKind::BrokenPipe)
}

/// Opens the core and reads what changed, with a progress line on a terminal.
fn scanned(env: Env) -> Result<Aioptim, Box<dyn std::error::Error>> {
    let mut core = Aioptim::open(env)?;
    for problem in &core.config().problems {
        eprintln!("aioptim: {problem}");
    }
    let live = io::stderr().is_terminal();
    core.scan(&mut |p: Progress| {
        if live && p.total > 0 {
            eprint!("\rReading sessions {}/{}", p.done, p.total);
            if p.done == p.total {
                eprint!("\r\x1b[K");
            }
        }
    })?;
    Ok(core)
}

fn findings(env: Env, args: &FindingsArgs, now: DateTime<Utc>) -> Outcome {
    let project = match &args.project {
        Some(p) => {
            let p = std::path::absolute(env.cwd().join(p))?;
            // `absolute` keeps a trailing `.`; components drop it.
            Some(p.components().collect::<PathBuf>())
        }
        None => None,
    };
    let core = scanned(env)?;
    let config = core.config();
    let days = match args.since {
        Some(Since::All) => None,
        Some(Since::Days(n)) => Some(n),
        None => config.since_days.map(i64::from),
    };
    let filter = Filter {
        since: days.map(|n| now - Duration::days(n)),
        project,
        harnesses: args.harness.clone(),
        min_sessions: args.min_sessions.unwrap_or(config.min_sessions),
    };
    let report = core.findings(&filter)?;
    let mut out = io::stdout().lock();
    if args.json {
        for finding in report.findings() {
            writeln!(out, "{}", serde_json::to_string(finding)?)?;
        }
        return Ok(());
    }
    text::report(
        &mut out,
        &report,
        core.env(),
        days,
        Style::detect(core.env()),
    )?;
    Ok(())
}

/// The finding with this id: among those `aioptim findings` lists by itself, else with older
/// sessions or less evidence, as its flags allow.
fn find(
    core: &Aioptim,
    id: &str,
    now: DateTime<Utc>,
) -> Result<Finding, Box<dyn std::error::Error>> {
    let config = core.config();
    let since = config.since_days.map(|n| now - Duration::days(n.into()));
    for (since, min_sessions) in [
        (since, config.min_sessions),
        (None, config.min_sessions),
        (None, 1),
    ] {
        let report = core.findings(&Filter {
            since,
            min_sessions,
            ..Filter::default()
        })?;
        let found = report.findings().find(|f| f.id == id).cloned();
        if let Some(found) = found {
            return Ok(found);
        }
    }
    Err(format!("no finding is called {id}; list them with: aioptim findings").into())
}

/// Shows what a fix changes, asks, and writes it. When a file changes meanwhile, it shows the new
/// diff and asks again.
pub fn fix(
    env: Env,
    id: &str,
    now: DateTime<Utc>,
    input: &mut dyn BufRead,
    output: &mut dyn Write,
) -> Outcome {
    let style = Style::detect(&env);
    let core = scanned(env)?;
    loop {
        let finding = find(&core, id, now)?;
        if let (true, Some(brief)) = (finding.is_open(), &finding.fix.brief) {
            text::brief(output, brief, style)?;
            return Ok(());
        }
        text::fix(output, &finding, style)?;
        if finding.is_open() && finding.fix.kind == FixKind::Habit {
            if yes(input, output, "Mark it as done?")? {
                let done = core.mark_done(&finding, now)?;
                writeln!(
                    output,
                    "Marked. See whether it helps with: aioptim undo\nForget it with: aioptim undo {}",
                    done.id
                )?;
            }
            return Ok(());
        }
        let written = core.preview(&finding).and_then(|preview| {
            text::files(output, &preview.files, style)?;
            text::cost(output, &preview, style)?;
            if !yes(input, output, "Write this?")? {
                writeln!(output, "Nothing written.")?;
                return Ok(None);
            }
            core.apply(&preview, now).map(Some)
        });
        match written {
            Ok(Some(done)) => {
                writeln!(
                    output,
                    "Written. Take it back with: aioptim undo {}",
                    done.id
                )?;
                return Ok(());
            }
            Ok(None) => return Ok(()),
            Err(e @ Error::Changed(_)) => writeln!(output, "{e}. This is the new diff.\n")?,
            Err(e) => return Err(e.into()),
        }
    }
}

/// Shows what undoing a fix changes, asks, and does it.
pub fn undo(env: Env, id: &str, input: &mut dyn BufRead, output: &mut dyn Write) -> Outcome {
    let style = Style::detect(&env);
    let core = Aioptim::open(env)?;
    loop {
        let preview = core.preview_undo(id)?;
        text::undo(output, &preview, style)?;
        if !yes(input, output, "Undo it?")? {
            writeln!(output, "Nothing changed.")?;
            return Ok(());
        }
        match core.undo(&preview) {
            Ok(()) => {
                writeln!(output, "Undone.")?;
                return Ok(());
            }
            Err(e @ Error::Changed(_)) => writeln!(output, "{e}. This is the new diff.\n")?,
            Err(e) => return Err(e.into()),
        }
    }
}

fn applied(env: Env) -> Outcome {
    let core = scanned(env)?;
    let fixes = core.applied()?;
    let mut out = io::stdout().lock();
    text::applied(&mut out, &fixes, core.env(), Style::detect(core.env()))?;
    Ok(())
}

fn sources(env: Env, json: bool) -> Outcome {
    let core = scanned(env)?;
    let sources = core.sources()?;
    let mut out = io::stdout().lock();
    if json {
        for s in &sources {
            writeln!(out, "{}", serde_json::to_string(s)?)?;
        }
        return Ok(());
    }
    text::sources(&mut out, &sources, core.env(), Style::detect(core.env()))?;
    Ok(())
}

fn show_prices(env: &Env) -> Outcome {
    let prices = Prices::read(env);
    writeln!(
        io::stdout(),
        "{} model prices from {}, dated {}\nUpdate them with: aioptim prices update",
        prices.models.len(),
        prices.source,
        prices.date
    )?;
    Ok(())
}

const PRICES_URL: &str = "https://models.dev/api.json";

fn prices_url(env: &Env) -> &str {
    env.var("AIOPTIM_PRICES_URL").unwrap_or(PRICES_URL)
}

/// Downloads the price table and keeps it. Ask first.
fn download_prices(env: &Env, today: &str) -> Result<Prices, Box<dyn std::error::Error>> {
    let prices = Prices::from_models_dev(&download::fetch(prices_url(env))?, today)?;
    prices.save(env)?;
    Ok(prices)
}

/// Asks, downloads the price table and keeps it. Nothing is downloaded without a yes, and
/// nothing is kept when the download fails.
pub fn update_prices(
    env: &Env,
    input: &mut dyn BufRead,
    output: &mut dyn Write,
    today: &str,
) -> Outcome {
    let url = prices_url(env);
    writeln!(output, "Your prices are dated {}.", Prices::read(env).date)?;
    if !yes(input, output, &format!("Download newer ones from {url}?"))? {
        writeln!(output, "Nothing downloaded.")?;
        return Ok(());
    }
    let prices = download_prices(env, today)?;
    writeln!(output, "Saved {} model prices.", prices.models.len())?;
    Ok(())
}
