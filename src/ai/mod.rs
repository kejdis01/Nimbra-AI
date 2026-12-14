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

pub use config::Config;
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

/// The request for `instruction` on `context`: the prompt with its fresh markers.
pub fn request(context: &Context, instruction: &str) -> Request {
    Request::new(prompt::build(&context.material(instruction)))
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
