//! AI Optimizer's core: it reads AI coding sessions, finds what wasted tokens or time, and says
//! what to change. It has no user interface and never uses the network.

mod adapters;
mod apply;
mod command;
mod config;
mod core;
mod db;
mod env;
mod error;
mod facts;
mod findings;
mod fix;
mod model;
mod prices;
pub mod redact;
mod rules;
mod setup;

pub use apply::{DiffLine, FileChange, FileDiff, LaterEdits, Preview, UndoPreview};
pub use config::Config;
pub use core::{Aioptim, Progress, ScanSummary, SourceReport};
pub use env::Env;
pub use error::{Error, Result};
pub use findings::{
    AppliedFix, Evidence, Filter, Finding, FixResult, Impact, ProjectReport, Report, Saving,
};
pub use fix::{Change, Edit, Fix, FixKind, LineChange};
pub use model::{HarnessId, HarnessInfo, Tier};
pub use prices::{Price, Prices};
pub use rules::{Group, RuleId};
