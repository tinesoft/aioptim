//! Model prices. A table ships with each release; `aioptim prices update` replaces it with a
//! newer one, and `config.toml` overrides single models.

use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::model::Usage;
use crate::{Env, Error, Result};

/// Dollars per million tokens.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Price {
    pub input: f64,
    pub output: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache_read: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache_write: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache_write_1h: Option<f64>,
}

impl Price {
    pub(crate) fn is_valid(&self) -> bool {
        let all = [
            Some(self.input),
            Some(self.output),
            self.cache_read,
            self.cache_write,
            self.cache_write_1h,
        ];
        self.input > 0.0 && all.into_iter().flatten().all(|p| p.is_finite() && p >= 0.0)
    }
}

/// What each kind of token costs, next to one fresh input token of the same model.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Weights {
    pub output: f64,
    pub read: f64,
    pub write: f64,
    pub write_1h: f64,
}

impl Weights {
    /// For a model without a known price: the ratios most providers are close to.
    const UNKNOWN: Weights = Weights {
        output: 5.0,
        read: 0.1,
        write: 1.0,
        write_1h: 1.0,
    };

    fn of(price: Option<&Price>) -> Weights {
        let Some(p) = price else {
            return Weights::UNKNOWN;
        };
        let write = p.cache_write.unwrap_or(p.input);
        Weights {
            output: p.output / p.input,
            read: p.cache_read.unwrap_or(p.input) / p.input,
            write: write / p.input,
            write_1h: p.cache_write_1h.unwrap_or(write) / p.input,
        }
    }

    pub fn weigh(&self, u: &Usage) -> f64 {
        u.input as f64
            + u.output as f64 * self.output
            + u.cache_read as f64 * self.read
            + u.cache_write as f64 * self.write
            + u.cache_write_1h as f64 * self.write_1h
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Prices {
    pub source: String,
    pub date: String,
    pub models: BTreeMap<String, Price>,
}

const BUNDLED: &str = include_str!("../prices.json");
const FILE: &str = "prices.json";

/// The providers that make the models. Resellers list the same models at other prices.
const PROVIDERS: [&str; 9] = [
    "anthropic",
    "openai",
    "google",
    "xai",
    "mistral",
    "deepseek",
    "moonshotai",
    "alibaba",
    "zai",
];

impl Prices {
    /// The table that ships with this release.
    pub fn bundled() -> Prices {
        serde_json::from_str(BUNDLED).expect("the bundled price table is valid")
    }

    /// The newer of the downloaded and the bundled table.
    pub fn read(env: &Env) -> Prices {
        let bundled = Prices::bundled();
        fs::read_to_string(Prices::path(env))
            .ok()
            .and_then(|t| serde_json::from_str::<Prices>(&t).ok())
            .filter(|p| p.date > bundled.date)
            .unwrap_or(bundled)
    }

    /// Where a downloaded table is kept.
    pub fn path(env: &Env) -> PathBuf {
        env.data_dir().join(FILE)
    }

    /// Reads models.dev's `api.json`.
    pub fn from_models_dev(json: &str, date: &str) -> Result<Prices> {
        let api: Value = serde_json::from_str(json).map_err(|e| Error::Prices(e.to_string()))?;
        let mut models = BTreeMap::new();
        for provider in PROVIDERS {
            let list = api
                .get(provider)
                .and_then(|p| p.get("models"))
                .and_then(Value::as_object);
            for (id, model) in list.into_iter().flatten() {
                let Some(cost) = model.get("cost") else {
                    continue;
                };
                let Ok(mut price) = serde_json::from_value::<Price>(cost.clone()) else {
                    continue;
                };
                // The API gives one cache-write price. Anthropic's one-hour cache costs twice
                // the input price.
                if provider == "anthropic" && price.cache_write_1h.is_none() {
                    price.cache_write_1h = Some(price.input * 2.0);
                }
                if price.is_valid() {
                    models.entry(id.clone()).or_insert(price);
                }
            }
        }
        if models.is_empty() {
            return Err(Error::Prices("no model prices found".to_owned()));
        }
        Ok(Prices {
            source: "https://models.dev".to_owned(),
            date: date.to_owned(),
            models,
        })
    }

    /// Keeps this table for the next runs.
    pub fn save(&self, env: &Env) -> Result<()> {
        let path = Prices::path(env);
        fs::create_dir_all(env.data_dir())?;
        let temp = path.with_extension("json.tmp");
        let text = serde_json::to_string_pretty(self).map_err(|e| Error::Prices(e.to_string()))?;
        fs::write(&temp, text)?;
        fs::rename(&temp, &path)?;
        Ok(())
    }

    /// The price of a model, however the harness spells it: `anthropic/claude-x`,
    /// `claude-x[1m]`, `claude-x-20260101`.
    pub fn get(&self, model: &str) -> Option<&Price> {
        let name = model.rsplit('/').next().unwrap_or(model);
        let name = name.split('[').next().unwrap_or(name);
        if let Some(p) = self.models.get(name) {
            return Some(p);
        }
        let (base, date) = name.rsplit_once('-')?;
        (date.len() == 8 && date.bytes().all(|b| b.is_ascii_digit()))
            .then(|| self.models.get(base))
            .flatten()
    }

    /// The next cheaper model of the same maker, at half the price or less, for a model that is
    /// costly. The newest one, when several cost the same.
    pub(crate) fn cheaper(&self, model: &str) -> Option<(&str, &Price)> {
        /// Dollars per million input tokens.
        const COSTLY: f64 = 2.5;
        let price = self.get(model).filter(|p| p.input >= COSTLY)?;
        let maker = |name: &str| name.split(['-', '.']).next().unwrap_or("").to_owned();
        let own = maker(model.rsplit('/').next().unwrap_or(model));
        self.models
            .iter()
            .filter(|(name, p)| {
                let dated = name
                    .rsplit_once('-')
                    .is_some_and(|(_, d)| d.len() == 8 && d.bytes().all(|b| b.is_ascii_digit()));
                maker(name) == own && !dated && p.input <= price.input / 2.0
            })
            .max_by(|(a, p), (b, q)| p.input.total_cmp(&q.input).then_with(|| a.cmp(b)))
            .map(|(name, p)| (name.as_str(), p))
    }

    pub(crate) fn weights(&self, model: &str) -> Weights {
        Weights::of(self.get(model))
    }

    pub(crate) fn override_with(&mut self, prices: &BTreeMap<String, Price>) {
        self.models
            .extend(prices.iter().map(|(k, v)| (k.clone(), *v)));
    }
}
