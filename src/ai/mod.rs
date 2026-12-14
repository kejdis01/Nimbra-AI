//! The AI layer (Nimbra-AI, see AGENTS.md): writing help in the composer from an AI the user
//! already has on this computer (Claude Code first), kept apart from the rest of Nimbra.
//!
//! This is the only interface upstream code uses: `enabled`, `check` and `run`. Everything
//! behind it (finding the provider's CLI, running it safely, reading its answer) is in this
//! folder, and nothing here runs until the user has turned AI on.
//!
//! Steps 1 and 2 of the plan (`docs/ai-composer-step1-windows-cli.md`): the composer does not
//! call it yet (step 3), hence `dead_code`.

#![allow(dead_code)]

mod config;
mod context;
mod locate;
mod process;
mod prompt;
mod provider;
mod providers;

use std::time::Instant;

pub use config::{Config, Language, Tone};
pub use context::{Context, Source};
pub use process::Cancel;
pub use provider::{AiError, Provider, Ready, Reply, Request};

/// Whether the user has turned AI on. Reads one small file: cheap, never fails (a missing or
/// broken file is "off").
pub fn enabled() -> bool {
    config::load().on
}

/// The provider chosen in the config, if it is one Nimbra knows.
pub fn chosen(config: &Config) -> Option<&'static dyn Provider> {
    providers::by_id(&config.provider)
}

/// The chosen provider, if AI is on and it is one Nimbra knows.
pub fn provider() -> Option<&'static dyn Provider> {
    let config = config::load();
    config.on.then(|| chosen(&config)).flatten()
}

/// Whether the user has seen the notice for `provider` (what is sent, and to whom).
pub fn told(provider: &dyn Provider) -> bool {
    config::load().told.iter().any(|id| id == provider.id())
}

/// Remembers that the user has seen the notice for `provider`.
pub fn tell(provider: &dyn Provider) {
    let mut config = config::load();
    if !config.told.iter().any(|id| id == provider.id()) {
        config.told.push(provider.id().to_string());
        if let Err(error) = config::save(&config) {
            log::warn!("ai: could not save the config: {}", error.kind());
        }
    }
}

/// The request for `instruction` on `context`, with the user's preferences: the prompt with
/// its fresh markers.
pub fn request(context: &Context, instruction: &str) -> Request {
    let style = style(&config::load(), config::instructions().as_deref());
    let mut material = context.material(instruction);
    material.style = style.as_deref();
    Request::new(prompt::build(&material))
}

/// The user's preferences as lines for the prompt: the presets, then their own instructions.
fn style(config: &Config, instructions: Option<&str>) -> Option<String> {
    use config::{Language, Tone};
    let mut lines: Vec<String> = Vec::new();
    match config.tone {
        Tone::Natural => {}
        Tone::Warm => lines.push("Tone: warm and friendly.".into()),
        Tone::Professional => lines.push("Tone: professional and polite.".into()),
        Tone::Concise => lines.push("Tone: concise and direct; as short as it can be.".into()),
    }
    match config.language {
        Language::Same => {}
        Language::English => lines.push("Write in English.".into()),
        Language::Albanian => lines.push("Write in Albanian.".into()),
    }
    if let Some(instructions) = instructions {
        lines.push(instructions.trim().to_string());
    }
    (!lines.is_empty()).then(|| lines.join("\n"))
}

/// Checks that the chosen provider is installed, recent enough and signed in. Blocks: call it
/// off the UI thread.
pub fn check(cancel: &Cancel) -> Result<Ready, AiError> {
    let config = config::load();
    let provider = chosen(&config).ok_or(AiError::NotFound)?;
    let result = provider.check(&config.provider_config(provider.id()), cancel);
    note(provider.id(), "check", &result.as_ref().map(|_| ()), None);
    result
}

/// Runs one request through the chosen provider. Blocks: call it off the UI thread.
pub fn run(request: &Request, cancel: &Cancel) -> Result<Reply, AiError> {
    let config = config::load();
    let provider = chosen(&config).ok_or(AiError::NotFound)?;
    let started = Instant::now();
    let result = provider.run(&config.provider_config(provider.id()), request, cancel);
    note(
        provider.id(),
        "run",
        &result.as_ref().map(|_| ()),
        Some(started.elapsed().as_millis()),
    );
    result
}

/// The only thing the AI layer logs: which provider, what, how it ended and how long it took.
/// Never a prompt, an answer, an email or an account.
fn note(provider: &str, what: &str, result: &Result<(), &AiError>, ms: Option<u128>) {
    let took = ms.map(|ms| format!(" in {ms} ms")).unwrap_or_default();
    match result {
        Ok(()) => log::info!("ai: {provider} {what} ok{took}"),
        Err(error) => log::info!("ai: {provider} {what} failed{took}: {}", error.kind()),
    }
}

/// Every provider Nimbra knows, for Settings.
pub fn providers() -> &'static [&'static dyn Provider] {
    providers::ALL
}

/// The settings as they are now (read once, then kept).
pub fn config() -> Config {
    config::load()
}

/// Changes the settings and saves them.
pub fn update(change: impl FnOnce(&mut Config)) -> std::io::Result<()> {
    let mut config = config::load();
    change(&mut config);
    config::save(&config)
}

/// Opens the user's instructions file in Notepad, made from the template first if there is
/// none. The file is the user's: Nimbra only reads it when a request is sent.
pub fn open_instructions() -> std::io::Result<()> {
    let path = config::instructions_file().ok_or_else(|| std::io::Error::other("no folder"))?;
    if !path.exists() {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        std::fs::write(&path, config::INSTRUCTIONS_TEMPLATE)?;
    }
    let windows = std::env::var_os("SystemRoot")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::path::PathBuf::from(r"C:\Windows"));
    std::process::Command::new(windows.join("System32").join("notepad.exe"))
        .arg(&path)
        .spawn()
        .map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_preferences_add_nothing() {
        assert_eq!(style(&Config::default(), None), None);
    }

    #[test]
    fn presets_then_the_users_own_instructions() {
        let config = Config {
            tone: Tone::Warm,
            language: Language::Albanian,
            ..Config::default()
        };
        assert_eq!(
            style(&config, Some("Sign off with Best.\n")).as_deref(),
            Some("Tone: warm and friendly.\nWrite in Albanian.\nSign off with Best.")
        );
    }
}
