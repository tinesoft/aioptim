//! Where the tokens went, by day, project and harness.

use std::collections::BTreeMap;

use chrono::{Local, NaiveDate};
use serde::Serialize;

use super::{add, by_project, dollars, of_harnesses, Filter};
use crate::config::Config;
use crate::db::Db;
use crate::model::HarnessId;
use crate::prices::Prices;
use crate::Result;

/// Tokens are weighted by price. `None` means that the sessions record none.
#[derive(Debug, Clone, Serialize)]
pub struct Spend {
    /// Local days with tokens, oldest first.
    pub days: Vec<(NaiveDate, u64)>,
    pub tokens: Option<u64>,
    /// The one with the most tokens first.
    pub projects: Vec<ProjectSpend>,
    pub harnesses: Vec<HarnessSpend>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ProjectSpend {
    /// Empty when the sessions record no project.
    pub path: String,
    pub tokens: Option<u64>,
}

#[derive(Debug, Clone, Serialize)]
pub struct HarnessSpend {
    pub harness: HarnessId,
    pub tokens: Option<u64>,
    /// At API prices; `None` when unknown or paid by subscription.
    pub usd: Option<f64>,
}

pub(crate) fn spend(db: &Db, config: &Config, prices: &Prices, filter: &Filter) -> Result<Spend> {
    let rows = db.sessions(filter.since)?;
    let rows = of_harnesses(&rows, filter);
    let mut daily = db.daily()?;
    let first = filter.since.map(|t| t.with_timezone(&Local).date_naive());
    let mut days: BTreeMap<NaiveDate, f64> = BTreeMap::new();
    let mut projects: Vec<(String, Option<f64>)> = vec![];
    let mut harnesses: BTreeMap<HarnessId, (Option<f64>, Option<f64>)> = BTreeMap::new();
    for (path, rows) in by_project(&rows, filter) {
        let mut total = None;
        for row in rows {
            let harness = harnesses.entry(row.harness).or_default();
            let used = daily.remove(&row.id).unwrap_or_else(|| {
                let day = row.updated.with_timezone(&Local).date_naive();
                let usage = row.usage.iter();
                usage.map(|(m, _, u)| (day, m.clone(), *u)).collect()
            });
            for (day, model, usage) in used {
                if first.is_some_and(|first| day < first) {
                    continue; // the session began before the window
                }
                let weighted = prices.weights(&model).weigh(&usage);
                *days.entry(day).or_default() += weighted;
                add(&mut total, Some(weighted));
                add(&mut harness.0, Some(weighted));
                add(
                    &mut harness.1,
                    dollars(row, &model, weighted, config, prices),
                );
            }
        }
        projects.push((path.to_owned(), total));
    }
    // Unknown last.
    let most = |a: Option<f64>, b: Option<f64>| b.unwrap_or(-1.0).total_cmp(&a.unwrap_or(-1.0));
    projects.sort_by(|a, b| most(a.1, b.1).then_with(|| a.0.cmp(&b.0)));
    let mut harnesses: Vec<_> = harnesses.into_iter().collect();
    harnesses.sort_by(|a, b| most(a.1 .0, b.1 .0).then_with(|| a.0.cmp(&b.0)));
    let whole = |t: Option<f64>| t.map(|t| t as u64);
    Ok(Spend {
        tokens: (!days.is_empty()).then(|| days.values().sum::<f64>() as u64),
        days: days.into_iter().map(|(d, t)| (d, t as u64)).collect(),
        projects: projects
            .into_iter()
            .map(|(path, t)| ProjectSpend {
                path,
                tokens: whole(t),
            })
            .collect(),
        harnesses: harnesses
            .into_iter()
            .map(|(harness, (t, usd))| HarnessSpend {
                harness,
                tokens: whole(t),
                usd,
            })
            .collect(),
    })
}
