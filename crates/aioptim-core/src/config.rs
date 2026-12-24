//! `config.toml`: every setting is optional, and one bad value never hides the others.

use std::collections::BTreeMap;
use std::fs;

use toml::Value;
use toml_edit::{value, Array, DocumentMut};

use crate::model::HarnessId;
use crate::prices::Price;
use crate::{Env, Error, Result};

/// A setting with a fixed list of values, spelled as `config.toml` has them.
macro_rules! choices {
    ($(#[$doc:meta])* $name:ident { $($(#[$default:meta])? $value:ident $text:literal,)* }) => {
        $(#[$doc])*
        #[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
        pub enum $name { $($(#[$default])? $value,)* }

        impl $name {
            pub const ALL: &[$name] = &[$($name::$value,)*];

            pub fn name(self) -> &'static str {
                match self { $($name::$value => $text,)* }
            }

            fn from_name(name: &str) -> Option<$name> {
                $name::ALL.iter().copied().find(|v| v.name() == name)
            }
        }
    };
}

choices! {
    ThemeMode { #[default] Dark "dark", Light "light", }
}
choices! {
    Accent { #[default] Amber "amber", Teal "teal", Indigo "indigo", }
}
choices! {
    /// The first screen of the terminal UI.
    OpenOn { #[default] Fixes "fixes", Spend "spend", Sessions "sessions", }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Config {
    /// `since_days`: how far back findings look; `None` (written `0`) means everything.
    pub since_days: Option<u32>,
    /// `min_sessions`: how many sessions must show a problem.
    pub min_sessions: u32,
    /// `subscriptions`: harness codes paid by subscription, which show no dollars, or `"all"`.
    pub subscriptions: Vec<HarnessId>,
    /// `[prices."<model>"]`: dollars per million tokens, over the price table.
    pub prices: BTreeMap<String, Price>,
    /// `ignored`: the ids of findings not to show again.
    pub ignored: Vec<String>,
    pub theme: ThemeMode,
    pub accent: Accent,
    pub open_on: OpenOn,
    /// `retro_with`: the code of the harness that runs a retro; `None` asks each time.
    pub retro_with: Option<HarnessId>,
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
            ignored: vec![],
            theme: ThemeMode::default(),
            accent: Accent::default(),
            open_on: OpenOn::default(),
            retro_with: None,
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
        let subscriptions = table.get("subscriptions");
        match subscriptions.map(Value::as_array) {
            None => {}
            Some(None) if subscriptions.and_then(Value::as_str) == Some(ALL) => {
                config.subscriptions = everything();
            }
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
        match table.get("ignored").map(Value::as_array) {
            None => {}
            Some(Some(ids)) if ids.iter().all(Value::is_str) => {
                let ids = ids.iter().filter_map(Value::as_str);
                config.ignored = ids.map(str::to_owned).collect();
            }
            Some(_) => bad("ignored", "a list of finding ids"),
        }
        let choice = |key: &str| table.get(key).map(|v| v.as_str().unwrap_or(""));
        if let Some(name) = choice("theme") {
            match ThemeMode::from_name(name) {
                Some(v) => config.theme = v,
                None => bad("theme", "\"dark\" or \"light\""),
            }
        }
        if let Some(name) = choice("accent") {
            match Accent::from_name(name) {
                Some(v) => config.accent = v,
                None => bad("accent", "\"amber\", \"teal\" or \"indigo\""),
            }
        }
        if let Some(name) = choice("open_on") {
            match OpenOn::from_name(name) {
                Some(v) => config.open_on = v,
                None => bad("open_on", "\"fixes\", \"spend\" or \"sessions\""),
            }
        }
        if let Some(value) = table.get("retro_with") {
            let runners = [HarnessId::Cla, HarnessId::Cdx, HarnessId::Opc];
            let harness = value.as_str().and_then(HarnessId::from_code);
            match harness.filter(|h| runners.contains(h)) {
                Some(h) => config.retro_with = Some(h),
                None => bad("retro_with", "\"cla\", \"cdx\" or \"opc\""),
            }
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

    /// Whether every harness is paid by subscription.
    pub fn all_subscriptions(&self) -> bool {
        everything().iter().all(|h| self.subscriptions.contains(h))
    }

    /// Writes the settings that differ from the file's. Its comments, its prices and the rest of
    /// it stay as they are; a file that isn't valid TOML isn't touched.
    pub fn save(&self, env: &Env) -> Result<()> {
        let path = env.config_dir().join("config.toml");
        let text = match fs::read_to_string(&path) {
            Ok(text) => text,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
            Err(e) => return Err(e.into()),
        };
        let mut doc: DocumentMut = text
            .parse()
            .map_err(|_| Error::Config("it isn't valid TOML, so it was left as it is".into()))?;
        let old = Config::read(env);
        let mut set = |key: &str, new: toml_edit::Item| {
            // Keep the comment after the old value.
            match (doc.get_mut(key).and_then(|i| i.as_value_mut()), new) {
                (Some(old), toml_edit::Item::Value(mut new)) => {
                    *new.decor_mut() = old.decor().clone();
                    *old = new;
                }
                (_, new) => doc[key] = new,
            }
        };
        if self.since_days != old.since_days {
            set("since_days", value(self.since_days.map_or(0, i64::from)));
        }
        if self.min_sessions != old.min_sessions {
            set("min_sessions", value(i64::from(self.min_sessions)));
        }
        if self.subscriptions != old.subscriptions {
            let codes = self.subscriptions.iter().map(|h| h.code());
            let codes = if self.all_subscriptions() {
                value(ALL)
            } else {
                value(codes.collect::<Array>())
            };
            set("subscriptions", codes);
        }
        if self.ignored != old.ignored {
            let ids = self.ignored.iter().map(String::as_str);
            set("ignored", value(ids.collect::<Array>()));
        }
        if self.theme != old.theme {
            set("theme", value(self.theme.name()));
        }
        if self.accent != old.accent {
            set("accent", value(self.accent.name()));
        }
        if self.open_on != old.open_on {
            set("open_on", value(self.open_on.name()));
        }
        if let Some(harness) = self
            .retro_with
            .filter(|_| self.retro_with != old.retro_with)
        {
            set("retro_with", value(harness.code()));
        }
        if self.retro_with.is_none() && old.retro_with.is_some() {
            doc.remove("retro_with");
        }
        let new = doc.to_string();
        if new == text {
            return Ok(());
        }
        fs::create_dir_all(env.config_dir())?;
        // A config kept in a dotfiles repo is a link: replace the file it leads to.
        let path = fs::canonicalize(&path).unwrap_or(path);
        let temp = path.with_extension("toml.tmp");
        fs::write(&temp, new)?;
        fs::rename(&temp, &path)?;
        Ok(())
    }
}

const ALL: &str = "all";

fn everything() -> Vec<HarnessId> {
    HarnessId::all().iter().map(|h| h.id).collect()
}
