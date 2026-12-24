//! The `aioptim` command line and terminal UI. Exit codes: 0 done, 1 something failed, 2 a wrong
//! argument.

use std::io::{self, BufRead, IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::atomic::AtomicBool;

use aioptim_core::{
    Aioptim, Env, Error, Filter, Finding, FixKind, HarnessId, Prices, Progress, ProjectReport,
};
use chrono::{DateTime, Duration, Utc};
use clap::{Args, Parser, Subcommand};

pub mod app;
mod clipboard;
mod download;
pub mod report;
pub mod runner;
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
    /// Have a model judge what the rules can't, after showing what is sent and what it costs
    Retro {
        /// The project's folder, such as `.`
        project: PathBuf,
        /// What runs it: `claude`, `codex` or `opencode` [default: asks when there are several]
        #[arg(long, value_name = "HARNESS", value_parser = runner)]
        with: Option<HarnessId>,
    },
    /// Write a report on a project in this folder, without session titles and excerpts
    Report {
        /// The project's folder, such as `.`
        #[arg(required_unless_present = "global", conflicts_with = "global")]
        project: Option<PathBuf>,
        /// About your global setup instead
        #[arg(long)]
        global: bool,
        #[arg(long, value_enum, default_value = "html")]
        format: report::Format,
        /// Add session titles and excerpts
        #[arg(long)]
        evidence: bool,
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

fn runner(name: &str) -> Result<HarnessId, String> {
    match name {
        "claude" | "cla" => Ok(HarnessId::Cla),
        "codex" | "cdx" => Ok(HarnessId::Cdx),
        "opencode" | "opc" => Ok(HarnessId::Opc),
        _ => Err("use claude, codex or opencode".to_owned()),
    }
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
        Command::Retro { project, with } => asking("retro").and_then(|()| {
            retro(
                env,
                &project,
                with,
                Utc::now(),
                &mut io::stdin().lock(),
                &mut io::stdout(),
            )
        }),
        Command::Report {
            project,
            format,
            evidence,
            ..
        } => write_report(env, project.as_deref(), format, evidence, Utc::now()),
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

fn absolute(env: &Env, path: &Path) -> io::Result<PathBuf> {
    let path = std::path::absolute(env.cwd().join(path))?;
    // `absolute` keeps a trailing `.`; components drop it.
    Ok(path.components().collect())
}

/// The sessions that `aioptim findings` looks at by itself, for one project.
fn of_project(core: &Aioptim, project: PathBuf, now: DateTime<Utc>) -> Filter {
    let config = core.config();
    Filter {
        since: config.since_days.map(|n| now - Duration::days(n.into())),
        project: Some(project),
        min_sessions: config.min_sessions,
        ..Filter::default()
    }
}

/// The project that `filter` names, among those it finds.
fn one_project(
    core: &Aioptim,
    filter: &Filter,
) -> Result<ProjectReport, Box<dyn std::error::Error>> {
    let mut found = core.findings(filter)?.projects;
    let wanted = filter.project.as_deref();
    let exact = found
        .iter()
        .position(|p| Some(Path::new(&p.path)) == wanted);
    match (exact, found.len()) {
        (Some(n), _) => Ok(found.swap_remove(n)),
        (None, 1) => Ok(found.remove(0)),
        (None, 0) => Err("no sessions found for this project".into()),
        _ => {
            let names: Vec<_> = found
                .iter()
                .map(|p| core.env().tilde(Path::new(&p.path)))
                .collect();
            Err(format!("there are several projects in it: {}", names.join(", ")).into())
        }
    }
}

fn findings(env: Env, args: &FindingsArgs, now: DateTime<Utc>) -> Outcome {
    let project = args.project.as_deref();
    let project = project.map(|p| absolute(&env, p)).transpose()?;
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

/// Diffs shown for one fix or undo. A file that changes more often is being written by something else.
const MAX_DIFFS: usize = 5;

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
    let mut changed = String::new();
    for _ in 0..MAX_DIFFS {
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
            Err(e @ Error::Changed(_)) => {
                writeln!(output, "{e}. This is the new diff.\n")?;
                changed = e.to_string();
            }
            Err(e) => return Err(e.into()),
        }
    }
    Err(format!("{changed}, {MAX_DIFFS} times in a row, so nothing was written").into())
}

/// Shows what undoing a fix changes, asks, and does it.
pub fn undo(env: Env, id: &str, input: &mut dyn BufRead, output: &mut dyn Write) -> Outcome {
    let style = Style::detect(&env);
    let core = Aioptim::open(env)?;
    let mut changed = String::new();
    for _ in 0..MAX_DIFFS {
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
            Err(e @ Error::Changed(_)) => {
                writeln!(output, "{e}. This is the new diff.\n")?;
                changed = e.to_string();
            }
            Err(e) => return Err(e.into()),
        }
    }
    Err(format!("{changed}, {MAX_DIFFS} times in a row, so nothing was undone").into())
}

/// Shows what a retro sends and what it costs, asks, and runs it. Nothing is sent without a yes.
pub fn retro(
    env: Env,
    project: &Path,
    with: Option<HarnessId>,
    now: DateTime<Utc>,
    input: &mut dyn BufRead,
    output: &mut dyn Write,
) -> Outcome {
    let style = Style::detect(&env);
    let project = absolute(&env, project)?;
    let core = scanned(env)?;
    let filter = of_project(&core, project, now);
    let project = one_project(&core, &filter)?;
    let Some(harness) = choose(&core, with, input, output)? else {
        return Ok(());
    };
    let request = core.prepare_retro(&project, &filter)?;
    let estimate = core.estimate_retro(&request, harness)?;
    text::retro(output, &request, &estimate, harness, core.env(), style)?;
    if !yes(input, output, "Send this and run it?")? {
        writeln!(output, "Nothing sent.")?;
        return Ok(());
    }
    writeln!(output, "Running in {}…", harness.info().name)?;
    let model = estimate.model.as_deref();
    let answer = runner::run(
        core.env(),
        harness,
        &request,
        model,
        &AtomicBool::new(false),
    )?;
    let done = core.finish_retro(&request, harness, &answer, now)?;
    text::retro_done(output, &done, core.env(), style)?;
    Ok(())
}

/// The harness that runs the retro. `None` when the user names none of them.
fn choose(
    core: &Aioptim,
    with: Option<HarnessId>,
    input: &mut dyn BufRead,
    output: &mut dyn Write,
) -> Result<Option<HarnessId>, Box<dyn std::error::Error>> {
    if let Some(harness) = with.or(core.config().retro_with) {
        return Ok(Some(harness));
    }
    let installed = runner::installed(core.env());
    match installed.as_slice() {
        [] => Err("a retro needs Claude Code, Codex CLI or opencode on the PATH".into()),
        [only] => Ok(Some(*only)),
        several => {
            let names: Vec<_> = several.iter().map(|h| h.info().name).collect();
            writeln!(output, "A retro can run with {}.", names.join(", "))?;
            for harness in several {
                let name = harness.info().name;
                if yes(input, output, &format!("Use {name}?"))? {
                    return Ok(Some(*harness));
                }
            }
            writeln!(output, "Nothing sent.")?;
            Ok(None)
        }
    }
}

/// Writes a report on a project, or on the user's global setup.
fn write_report(
    env: Env,
    project: Option<&Path>,
    format: report::Format,
    evidence: bool,
    now: DateTime<Utc>,
) -> Outcome {
    let path = project.map(|p| absolute(&env, p)).transpose()?;
    let core = scanned(env)?;
    let project = match path {
        Some(path) => one_project(&core, &of_project(&core, path, now))?,
        None => {
            let filter = Filter {
                project: None,
                ..of_project(&core, PathBuf::new(), now)
            };
            core.findings(&filter)?.global.ok_or("no sessions found")?
        }
    };
    let contents = report::Contents {
        project: &project,
        global: project.path.is_empty(),
        applied: &core.applied()?,
        since_days: core.config().since_days,
        now,
        evidence,
    };
    let path = report::write(core.env(), format, &contents)?;
    println!("Wrote {}", core.env().tilde(&path));
    Ok(())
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
