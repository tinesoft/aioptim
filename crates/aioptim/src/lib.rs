//! The `aioptim` command line. Exit codes: 0 done, 1 something failed, 2 a wrong argument.

use std::io::{self, BufRead, IsTerminal, Write};
use std::path::PathBuf;
use std::process::ExitCode;

use aioptim_core::{Aioptim, Env, Filter, HarnessId, Prices, Progress};
use chrono::{DateTime, Duration, Utc};
use clap::{Args, Parser, Subcommand};

mod download;
mod style;
mod text;

use style::Style;

/// Find what to change in your projects to spend fewer tokens and less time on AI coding.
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
    /// List what to change, by project, most valuable first (the default)
    Findings(FindingsArgs),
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
    let command = cli.command.unwrap_or(Command::Findings(cli.findings));
    let env = Env::from_process();
    let result = match command {
        Command::Findings(args) => findings(env, &args, Utc::now()),
        Command::Sources { json } => sources(env, json),
        Command::Prices { action: None } => show_prices(&env),
        Command::Prices {
            action: Some(PricesAction::Update),
        } => {
            if io::stdin().is_terminal() {
                update_prices(
                    &env,
                    &mut io::stdin().lock(),
                    &mut io::stderr(),
                    &Utc::now().format("%Y-%m-%d").to_string(),
                )
            } else {
                Err("`prices update` asks before it downloads, so it needs a terminal".into())
            }
        }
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

type Outcome = Result<(), Box<dyn std::error::Error>>;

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
        for finding in report.projects.iter().flat_map(|p| &p.findings) {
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

/// Asks, downloads the price table and keeps it. Nothing is downloaded without a yes, and
/// nothing is kept when the download fails.
pub fn update_prices(
    env: &Env,
    input: &mut dyn BufRead,
    output: &mut dyn Write,
    today: &str,
) -> Outcome {
    let url = env.var("AIOPTIM_PRICES_URL").unwrap_or(PRICES_URL);
    writeln!(output, "Your prices are dated {}.", Prices::read(env).date)?;
    write!(output, "Download newer ones from {url}? [y/N] ")?;
    output.flush()?;
    let mut answer = String::new();
    input.read_line(&mut answer)?;
    if !matches!(answer.trim().to_ascii_lowercase().as_str(), "y" | "yes") {
        writeln!(output, "Nothing downloaded.")?;
        return Ok(());
    }
    let prices = Prices::from_models_dev(&download::fetch(url)?, today)?;
    prices.save(env)?;
    writeln!(output, "Saved {} model prices.", prices.models.len())?;
    Ok(())
}
