//! The AI layer's own settings, in a folder of its own (`ai/` in Nimbra's data folder), never
//! in Nimbra's settings: Nimbra's updates and its own settings never touch it. A missing,
//! unreadable or broken file means AI is off.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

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
    /// How the AI writes unless told otherwise (Settings › Composing › AI).
    pub tone: Tone,
    /// The language it writes in unless told otherwise.
    pub language: Language,
}

/// The tone preset.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Tone {
    /// No preference: as the draft and the conversation suggest.
    #[default]
    Natural,
    Warm,
    Professional,
    Concise,
}

impl Tone {
    pub const ALL: [Tone; 4] = [Tone::Natural, Tone::Warm, Tone::Professional, Tone::Concise];
}

/// The language preset.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Language {
    /// The draft's, or the conversation's.
    #[default]
    Same,
    English,
    Albanian,
}

impl Language {
    pub const ALL: [Language; 3] = [Language::Same, Language::English, Language::Albanian];
}

impl Default for Config {
    fn default() -> Self {
        Self {
            version: VERSION,
            on: false,
            provider: DEFAULT_PROVIDER.to_string(),
            providers: BTreeMap::new(),
            told: Vec::new(),
            tone: Tone::default(),
            language: Language::default(),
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

/// The user's own instructions for how the AI writes: a text file they edit themselves.
pub fn instructions_file() -> Option<PathBuf> {
    folder().map(|dir| dir.join("instructions.md"))
}

/// The most characters of the user's instructions sent with a request.
pub const INSTRUCTIONS_MOST: usize = 4_000;

/// The user's instructions, without the template's comment lines (`#`), within the limit;
/// `None` when there are none.
pub fn instructions() -> Option<String> {
    instructions_file()
        .and_then(|path| std::fs::read_to_string(path).ok())
        .and_then(|text| instructions_from(&text))
}

pub fn instructions_from(text: &str) -> Option<String> {
    let kept: Vec<&str> = text
        .lines()
        .filter(|line| !line.trim_start().starts_with('#'))
        .collect();
    let kept = kept.join("\n");
    let kept = kept.trim();
    if kept.is_empty() {
        return None;
    }
    Some(kept.chars().take(INSTRUCTIONS_MOST).collect())
}

/// What the instructions file starts as, the first time the user opens it.
pub const INSTRUCTIONS_TEMPLATE: &str = "\
# Your own rules for how the AI writes your emails, one per line, in any language.
# Lines starting with # are ignored. Save the file: the next request uses it.
# For example:
#   Sign off with \"Best,\" and my first name.
#   Keep emails short; no more than three paragraphs.
#   Write to colleagues informally, to clients formally.
";

/// The settings as last read or saved, so drawing never reads the disk.
static CACHE: Mutex<Option<Config>> = Mutex::new(None);

/// The settings, or the defaults (off) when there are none or they cannot be read. Read
/// from the file once, then kept: Settings saves through `save`.
pub fn load() -> Config {
    let mut cache = CACHE.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(config) = cache.as_ref() {
        return config.clone();
    }
    let config: Config = file().map(|path| load_from(&path)).unwrap_or_default();
    *cache = Some(config.clone());
    config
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
    save_to(&path, config)?;
    *CACHE.lock().unwrap_or_else(PoisonError::into_inner) = Some(config.clone());
    Ok(())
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
    fn presets_are_read_and_unknown_ones_fall_back() {
        let dir = temp("presets");
        let path = dir.join("config.json");
        std::fs::write(
            &path,
            br#"{ "on": true, "tone": "warm", "language": "albanian" }"#,
        )
        .unwrap();
        let config = load_from(&path);
        assert_eq!(
            (config.tone, config.language),
            (Tone::Warm, Language::Albanian)
        );
        std::fs::write(&path, br#"{ "on": true, "tone": "shouty" }"#).unwrap();
        assert_eq!(load_from(&path), Config::default());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn instructions_leave_out_comments_and_keep_to_the_limit() {
        assert_eq!(instructions_from(INSTRUCTIONS_TEMPLATE), None);
        assert_eq!(
            instructions_from("# mine\nSign off with Best.\n\n  # also\nBe brief.\n"),
            Some("Sign off with Best.\n\nBe brief.".into())
        );
        let long = "x".repeat(INSTRUCTIONS_MOST + 50);
        assert_eq!(
            instructions_from(&long).unwrap().chars().count(),
            INSTRUCTIONS_MOST
        );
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
