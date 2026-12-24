//! `config.toml`: every setting is optional, and one bad value never hides the others.

use std::collections::BTreeMap;
use std::fs;

use toml::Value;

use crate::model::HarnessId;
use crate::prices::Price;
use crate::Env;

#[derive(Debug, Clone, PartialEq)]
pub struct Config {
    /// `since_days`: how far back findings look; `None` (written `0`) means everything.
    pub since_days: Option<u32>,
    /// `min_sessions`: how many sessions must show a problem.
    pub min_sessions: u32,
    /// `subscriptions`: harness codes paid by subscription, which show no dollars.
    pub subscriptions: Vec<HarnessId>,
    /// `[prices."<model>"]`: dollars per million tokens, over the price table.
    pub prices: BTreeMap<String, Price>,
    /// What couldn't be read, to show the user.
    pub problems: Vec<String>,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            since_days: Some(30),
            min_sessions: 2,
            subscriptions: vec![],
            prices: BTreeMap::new(),
            problems: vec![],
        }
    }
}

impl Config {
    pub fn read(env: &Env) -> Config {
        let mut config = Config::default();
        let path = env.config_dir().join("config.toml");
        let Ok(text) = fs::read_to_string(&path) else {
            return config;
        };
        let table = match text.parse::<toml::Table>() {
            Ok(t) => t,
            Err(e) => {
                config
                    .problems
                    .push(format!("config.toml: {}", e.message()));
                return config;
            }
        };
        let mut bad = |key: &str, want: &str| {
            config
                .problems
                .push(format!("config.toml: {key} must be {want}"))
        };
        match table.get("since_days").map(Value::as_integer) {
            None => {}
            Some(Some(n)) if (0..=36_500).contains(&n) => {
                config.since_days = (n > 0).then_some(n as u32);
            }
            Some(_) => bad("since_days", "a number of days, or 0 for everything"),
        }
        match table.get("min_sessions").map(Value::as_integer) {
            None => {}
            Some(Some(n)) if (1..=1000).contains(&n) => config.min_sessions = n as u32,
            Some(_) => bad("min_sessions", "a number from 1"),
        }
        match table.get("subscriptions").map(Value::as_array) {
            None => {}
            Some(Some(codes)) => {
                for code in codes {
                    match code.as_str().and_then(HarnessId::from_code) {
                        Some(h) => config.subscriptions.push(h),
                        None => bad("subscriptions", "a list of harness codes, such as \"cla\""),
                    }
                }
            }
            Some(None) => bad("subscriptions", "a list of harness codes, such as \"cla\""),
        }
        if let Some(prices) = table.get("prices").and_then(Value::as_table) {
            for (model, value) in prices {
                match value.clone().try_into::<Price>() {
                    Ok(price) if price.is_valid() => {
                        config.prices.insert(model.clone(), price);
                    }
                    _ => bad(
                        &format!("prices.\"{model}\""),
                        "a table with input and output",
                    ),
                }
            }
        }
        config
    }
}
