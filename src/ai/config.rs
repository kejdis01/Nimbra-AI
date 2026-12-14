//! The AI layer's own settings, in a folder of its own (`ai/` in Nimbra's data folder), never
//! in Nimbra's settings: Nimbra's updates and its own settings never touch it. A missing,
//! unreadable or broken file means AI is off.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// The file's format; a newer one is read for what this version knows.
const VERSION: u32 = 1;

/// The provider until the user picks another.
const DEFAULT_PROVIDER: &str = "claude-code";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub version: u32,
    /// Turned on by the user. Off until then.
    pub on: bool,
    /// The provider's id ("claude-code").
    pub provider: String,
    /// Each provider's own settings, by id.
    pub providers: BTreeMap<String, ProviderConfig>,
    /// The providers whose notice the user has seen ("what you pick is sent to …"), by id:
    /// shown once for each, before its first request.
    pub told: Vec<String>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            version: VERSION,
            on: false,
            provider: DEFAULT_PROVIDER.to_string(),
            providers: BTreeMap::new(),
            told: Vec::new(),
        }
    }
}

impl Config {
    /// One provider's settings, or its defaults.
    pub fn provider_config(&self, id: &str) -> ProviderConfig {
        self.providers.get(id).cloned().unwrap_or_default()
    }
}

/// One provider's settings.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ProviderConfig {
    /// Where its program is, when the user set it; otherwise it is looked for.
    pub path: Option<PathBuf>,
}

/// The AI layer's folder.
pub fn folder() -> Option<PathBuf> {
    crate::folders::data_file("ai")
}

fn file() -> Option<PathBuf> {
    folder().map(|dir| dir.join("config.json"))
}

/// The settings, or the defaults (off) when there are none or they cannot be read.
pub fn load() -> Config {
    file().map(|path| load_from(&path)).unwrap_or_default()
}

pub fn load_from(path: &Path) -> Config {
    std::fs::read(path)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

/// Saves the settings: written beside the file, then moved over it, so a crash never leaves
/// half a file.
pub fn save(config: &Config) -> std::io::Result<()> {
    let path = file().ok_or_else(|| std::io::Error::other("no data folder"))?;
    save_to(&path, config)
}

pub fn save_to(path: &Path, config: &Config) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let json = serde_json::to_vec_pretty(config).map_err(std::io::Error::other)?;
    let partial = path.with_extension("json.partial");
    std::fs::write(&partial, json)?;
    std::fs::rename(&partial, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("nimbra-ai-config-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn no_file_or_a_broken_one_is_off() {
        let dir = temp("broken");
        assert!(!load_from(&dir.join("config.json")).on);
        std::fs::write(dir.join("config.json"), b"{ not json").unwrap();
        assert_eq!(load_from(&dir.join("config.json")), Config::default());
        std::fs::write(dir.join("config.json"), b"[1, 2]").unwrap();
        assert!(!load_from(&dir.join("config.json")).on);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn saves_and_reads_back() {
        let dir = temp("round");
        let path = dir.join("ai").join("config.json");
        let mut config = Config {
            on: true,
            ..Config::default()
        };
        config.providers.insert(
            "claude-code".into(),
            ProviderConfig {
                path: Some(PathBuf::from(r"C:\Tools\claude.exe")),
            },
        );
        save_to(&path, &config).unwrap();
        assert_eq!(load_from(&path), config);
        assert!(!path.with_extension("json.partial").exists());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_newer_file_is_read_for_what_is_known() {
        let dir = temp("newer");
        let path = dir.join("config.json");
        std::fs::write(
            &path,
            br#"{ "version": 7, "on": true, "provider": "codex", "future": { "x": 1 } }"#,
        )
        .unwrap();
        let config = load_from(&path);
        assert!(config.on);
        assert_eq!(config.provider, "codex");
        assert_eq!(config.provider_config("codex"), ProviderConfig::default());
        let _ = std::fs::remove_dir_all(dir);
    }
}
