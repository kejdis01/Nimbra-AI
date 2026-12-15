//! What every AI provider offers, in terms that name none of them: a check that it is ready,
//! one request in, one answer out, and the ways it can fail.

use std::time::Duration;

use super::config::ProviderConfig;
use super::process::Cancel;

/// One AI the user has on this computer (Claude Code; later Codex, Gemini CLI…).
pub trait Provider: Send + Sync {
    /// Its id in the config file ("claude-code").
    fn id(&self) -> &'static str;
    /// Its name as Settings shows it ("Claude Code").
    fn name(&self) -> &'static str;
    /// Who runs the model, which what the user picks is sent to ("Anthropic").
    fn maker(&self) -> &'static str;
    /// Found, recent enough and signed in.
    fn check(&self, config: &ProviderConfig, cancel: &Cancel) -> Result<Ready, AiError>;
    /// One request, answered.
    fn run(
        &self,
        config: &ProviderConfig,
        request: &Request,
        cancel: &Cancel,
    ) -> Result<Reply, AiError>;
}

/// What is asked. The prompt only ever reaches the provider on its standard input.
pub struct Request {
    pub prompt: String,
    pub timeout: Duration,
}

impl Request {
    /// How long a request may take unless said otherwise.
    pub const TIMEOUT: Duration = Duration::from_secs(120);

    pub fn new(prompt: String) -> Self {
        Self {
            prompt,
            timeout: Self::TIMEOUT,
        }
    }
}

/// The answer: text for the user to review before it changes anything.
#[derive(Debug)]
pub struct Reply {
    pub text: String,
    pub elapsed: Duration,
}

/// A provider that is ready. Holds nothing about the account (no address, no organisation).
#[derive(Debug, Clone, PartialEq)]
pub struct Ready {
    /// Its version, as it reports it ("2.1.346").
    pub version: String,
    /// Signed in, as far as it says; `None` when it would not say (a run will tell).
    pub signed_in: Option<bool>,
}

/// Why a provider could not answer, the same for every provider. Holds no text from the
/// provider itself: its output can echo the email.
#[derive(Debug, Clone, PartialEq)]
pub enum AiError {
    /// Not installed, or not where Settings says.
    NotFound,
    /// Installed with npm in a way that could not be followed to the real program.
    NpmShim,
    /// Older than Nimbra needs, or it did not know an option Nimbra uses.
    TooOld {
        found: Option<String>,
    },
    /// Not signed in, or the sign-in or key was refused.
    SignedOut,
    /// A usage or rate limit was reached.
    Limit,
    /// The provider could not be reached.
    Offline,
    TimedOut,
    Cancelled,
    /// Anything else: the exit code, if it exited.
    Failed {
        code: Option<i32>,
    },
}

impl AiError {
    /// A short name for the log.
    pub fn kind(&self) -> &'static str {
        match self {
            Self::NotFound => "not found",
            Self::NpmShim => "npm shim",
            Self::TooOld { .. } => "too old",
            Self::SignedOut => "signed out",
            Self::Limit => "limit",
            Self::Offline => "offline",
            Self::TimedOut => "timed out",
            Self::Cancelled => "cancelled",
            Self::Failed { .. } => "failed",
        }
    }
}
