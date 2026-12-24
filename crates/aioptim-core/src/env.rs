//! The injected environment. Nothing else in the core reads the real process environment.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// Home, data and current directories plus environment variables, as seen by aioptim.
#[derive(Debug, Clone)]
pub struct Env {
    home: PathBuf,
    data_dir: PathBuf,
    cwd: PathBuf,
    vars: BTreeMap<String, String>,
}

impl Env {
    /// `data_dir` is the platform data dir; aioptim uses its `aioptim` folder unless
    /// `AIOPTIM_HOME` is set in `vars`.
    pub fn new(
        home: PathBuf,
        data_dir: PathBuf,
        vars: impl IntoIterator<Item = (String, String)>,
    ) -> Self {
        Env {
            cwd: home.clone(),
            home,
            data_dir,
            vars: vars.into_iter().collect(),
        }
    }

    /// The current directory, which relative paths resolve against. The home until set.
    pub fn with_cwd(mut self, cwd: PathBuf) -> Self {
        self.cwd = cwd;
        self
    }

    /// The real environment of this process. Only the binary calls this.
    pub fn from_process() -> Self {
        let home = dirs::home_dir().unwrap_or_else(|| PathBuf::from("."));
        let data_dir = dirs::data_dir().unwrap_or_else(|| home.join(".local/share"));
        // Not `vars()`: it panics on a variable that isn't valid Unicode.
        let vars = std::env::vars_os()
            .filter_map(|(k, v)| Some((k.into_string().ok()?, v.into_string().ok()?)));
        let env = Env::new(home, data_dir, vars);
        match std::env::current_dir() {
            Ok(cwd) => env.with_cwd(cwd),
            Err(_) => env,
        }
    }

    pub fn home(&self) -> &Path {
        &self.home
    }

    pub fn cwd(&self) -> &Path {
        &self.cwd
    }

    /// A variable, ignoring empty values.
    pub fn var(&self, name: &str) -> Option<&str> {
        self.vars
            .get(name)
            .map(String::as_str)
            .filter(|v| !v.is_empty())
    }

    fn aioptim_home(&self) -> Option<PathBuf> {
        self.var("AIOPTIM_HOME").map(PathBuf::from)
    }

    /// Where the database and downloaded prices live: `AIOPTIM_HOME`, else the `aioptim` folder
    /// of the platform data dir.
    pub fn data_dir(&self) -> PathBuf {
        self.aioptim_home()
            .unwrap_or_else(|| self.data_dir.join("aioptim"))
    }

    /// Where `config.toml` lives: `AIOPTIM_HOME`, else `~/.aioptim`.
    pub fn config_dir(&self) -> PathBuf {
        self.aioptim_home()
            .unwrap_or_else(|| self.home.join(".aioptim"))
    }

    /// `path` with the home folder shortened to `~`, for display.
    pub fn tilde(&self, path: &Path) -> String {
        match path.strip_prefix(&self.home) {
            Ok(rest) if rest.as_os_str().is_empty() => "~".to_owned(),
            Ok(rest) => format!("~/{}", rest.display()),
            Err(_) => path.display().to_string(),
        }
    }
}
