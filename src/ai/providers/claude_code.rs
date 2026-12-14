//! Claude Code: the user's own `claude`, signed in however they set it up (a Claude plan, their
//! own Anthropic key, Bedrock, Vertex…). Nimbra never sees or keeps a credential.
//!
//! Every run has the same arguments (`ARGS`); the prompt only ever goes to standard input.
//! They give Claude no tools, no MCP servers (so not Nimbra's own: no inbox access), none of
//! the user's settings, hooks, plugins, skills or commands, and save no session. See
//! `docs/ai-composer-step1-windows-cli.md`.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::Deserialize;

use crate::ai::config::ProviderConfig;
use crate::ai::locate::{Program, Search};
use crate::ai::process::{self, Cancel, RunError, Spec, TempDir};
use crate::ai::provider::{AiError, Provider, Ready, Reply, Request};

pub struct ClaudeCode;

/// The arguments of every request. No user text, ever: tests check it.
const ARGS: &[&str] = &[
    "-p",
    "--output-format",
    "json",
    "--input-format",
    "text",
    // No code-running tools or WebFetch; the user's settings files (hooks, plugins) unread.
    "--restricted",
    // No built-in tools at all: no file reads.
    "--tools",
    "",
    // No MCP servers, Nimbra's own included.
    "--strict-mcp-config",
    "--no-session-persistence",
    "--disable-slash-commands",
    // Never waits for an approval nobody can give.
    "--permission-mode",
    "dontAsk",
];

/// The oldest version Nimbra tries. Older ones that lack an option say so ("unknown
/// option"), which is reported as too old too.
const MIN_VERSION: (u32, u32, u32) = (2, 0, 0);

/// How long the version and sign-in checks may take.
const CHECK_TIMEOUT: Duration = Duration::from_secs(10);

/// Variables a Claude Code that started Nimbra may have left, which would make this run think
/// it is nested inside it.
const ENV_REMOVE: &[&str] = &["CLAUDECODE", "CLAUDE_CODE_ENTRYPOINT"];

impl Provider for ClaudeCode {
    fn id(&self) -> &'static str {
        "claude-code"
    }

    fn name(&self) -> &'static str {
        "Claude Code"
    }

    fn maker(&self) -> &'static str {
        "Anthropic"
    }

    fn check(&self, config: &ProviderConfig, cancel: &Cancel) -> Result<Ready, AiError> {
        let program = find(config)?;
        let version = small_run(&program, &["--version"], cancel)?;
        let version = String::from_utf8_lossy(&version.stdout).into_owned();
        let parsed = parse_version(&version);
        if let Some(found) = parsed
            && found < MIN_VERSION
        {
            return Err(AiError::TooOld {
                found: Some(format!("{}.{}.{}", found.0, found.1, found.2)),
            });
        }
        let version = parsed
            .map(|(a, b, c)| format!("{a}.{b}.{c}"))
            .unwrap_or_else(|| "unknown".into());

        let status = small_run(&program, &["auth", "status", "--json"], cancel)?;
        let signed_in = parse_signed_in(&String::from_utf8_lossy(&status.stdout));
        if signed_in == Some(false) {
            return Err(AiError::SignedOut);
        }
        Ok(Ready { version, signed_in })
    }

    fn run(
        &self,
        config: &ProviderConfig,
        request: &Request,
        cancel: &Cancel,
    ) -> Result<Reply, AiError> {
        let program = find(config)?;
        let dir = TempDir::new().map_err(|_| AiError::Failed { code: None })?;
        let spec = request_spec(&program, &request.prompt, dir.path(), request.timeout);
        let started = std::time::Instant::now();
        let output = process::run(&spec, cancel).map_err(run_error)?;
        let text = interpret(&output)?;
        Ok(Reply {
            text,
            elapsed: started.elapsed(),
        })
    }
}

/// Where `claude` is: the path set in Settings, else `PATH`, else where its installer puts it.
fn find(config: &ProviderConfig) -> Result<Program, AiError> {
    let known = std::env::var_os("USERPROFILE")
        .map(|home| vec![PathBuf::from(home).join(r".local\bin\claude.exe")])
        .unwrap_or_default();
    Search {
        name: "claude",
        configured: config.path.as_deref(),
        path: std::env::var_os("PATH"),
        known,
    }
    .find()
}

/// The run that answers a request: the constant arguments, the prompt on stdin.
fn request_spec(program: &Program, prompt: &str, cwd: &Path, timeout: Duration) -> Spec {
    let (exe, mut args) = program.command();
    args.extend(ARGS.iter().map(OsString::from));
    Spec {
        program: exe,
        args,
        stdin: prompt.as_bytes().to_vec(),
        cwd: cwd.to_path_buf(),
        timeout,
        env_remove: ENV_REMOVE.to_vec(),
        stdout_cap: Spec::STDOUT_CAP,
        stderr_cap: Spec::STDERR_CAP,
    }
}

/// A quick run with fixed arguments (the version, the sign-in), in an empty folder.
fn small_run(
    program: &Program,
    fixed: &[&str],
    cancel: &Cancel,
) -> Result<process::Output, AiError> {
    let dir = TempDir::new().map_err(|_| AiError::Failed { code: None })?;
    let (exe, mut args) = program.command();
    args.extend(fixed.iter().map(OsString::from));
    let spec = Spec {
        program: exe,
        args,
        stdin: Vec::new(),
        cwd: dir.path().to_path_buf(),
        timeout: CHECK_TIMEOUT,
        env_remove: ENV_REMOVE.to_vec(),
        stdout_cap: Spec::STDERR_CAP,
        stderr_cap: Spec::STDERR_CAP,
    };
    let output = process::run(&spec, cancel).map_err(run_error)?;
    if output.code != Some(0) {
        let text = format!(
            "{}\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        // `auth status` exits non-zero when signed out, and says so in its JSON.
        if parse_signed_in(&String::from_utf8_lossy(&output.stdout)) == Some(false) {
            return Ok(output);
        }
        return Err(classify(&text).unwrap_or(AiError::Failed { code: output.code }));
    }
    Ok(output)
}

fn run_error(error: RunError) -> AiError {
    match error {
        RunError::Start(e) if e.kind() == std::io::ErrorKind::NotFound => AiError::NotFound,
        RunError::Start(_) => AiError::Failed { code: None },
        RunError::TimedOut => AiError::TimedOut,
        RunError::Cancelled => AiError::Cancelled,
    }
}

/// `2.1.346 (Claude Code)` → (2, 1, 346).
fn parse_version(text: &str) -> Option<(u32, u32, u32)> {
    let word = text.split_whitespace().next()?;
    let mut parts = word.trim_start_matches('v').split('.');
    let major = parts.next()?.parse().ok()?;
    let minor = parts.next()?.parse().ok()?;
    let patch: String = parts
        .next()?
        .chars()
        .take_while(char::is_ascii_digit)
        .collect();
    Some((major, minor, patch.parse().ok()?))
}

/// Only `loggedIn` is read from `claude auth status --json`: the address, organisation and
/// plan beside it are never kept.
fn parse_signed_in(text: &str) -> Option<bool> {
    #[derive(Deserialize)]
    struct Status {
        #[serde(rename = "loggedIn")]
        logged_in: Option<bool>,
    }
    serde_json::from_str::<Status>(text.trim()).ok()?.logged_in
}

/// The answer in `claude -p --output-format json`'s result, or why there is none.
fn interpret(output: &process::Output) -> Result<String, AiError> {
    #[derive(Deserialize)]
    struct Outcome {
        #[serde(rename = "type")]
        kind: Option<String>,
        subtype: Option<String>,
        #[serde(default)]
        is_error: bool,
        result: Option<String>,
        api_error_status: Option<serde_json::Value>,
    }

    let stdout = String::from_utf8_lossy(&output.stdout);
    let outcome = serde_json::from_str::<Outcome>(stdout.trim())
        .ok()
        .or_else(|| {
            stdout
                .lines()
                .rev()
                .find(|line| line.trim_start().starts_with('{'))
                .and_then(|line| serde_json::from_str(line.trim()).ok())
        });
    let failed = AiError::Failed { code: output.code };
    let Some(outcome) = outcome else {
        let text = format!("{stdout}\n{}", String::from_utf8_lossy(&output.stderr));
        return Err(classify(&text).unwrap_or(failed));
    };

    let text = outcome.result.as_deref().map(str::trim).unwrap_or_default();
    let success = output.code == Some(0)
        && !output.truncated
        && outcome.kind.as_deref() == Some("result")
        && outcome.subtype.as_deref() == Some("success")
        && !outcome.is_error;
    if success && !text.is_empty() {
        return Ok(text.to_string());
    }
    let status = outcome.api_error_status.as_ref().and_then(|status| {
        status
            .as_u64()
            .or_else(|| status.as_str().and_then(|s| s.parse().ok()))
    });
    match status {
        Some(401 | 403) => Err(AiError::SignedOut),
        Some(429) => Err(AiError::Limit),
        _ => Err(classify(text)
            .or_else(|| classify(&String::from_utf8_lossy(&output.stderr)))
            .unwrap_or(failed)),
    }
}

/// Sorts a failure by fixed phrases Claude Code is known to use. The text is only searched,
/// never shown or logged: it can echo the email.
fn classify(text: &str) -> Option<AiError> {
    let text = text.to_ascii_lowercase();
    let has = |phrases: &[&str]| phrases.iter().any(|p| text.contains(p));
    if has(&["unknown option", "unknown command", "unexpected argument"]) {
        Some(AiError::TooOld { found: None })
    } else if has(&[
        "not logged in",
        "please run /login",
        "invalid api key",
        "authentication_error",
        "oauth token has expired",
        "oauth token revoked",
    ]) {
        Some(AiError::SignedOut)
    } else if has(&[
        "usage limit",
        "rate limit",
        "rate_limit",
        "limit reached",
        "credit balance is too low",
        "overloaded",
    ]) {
        Some(AiError::Limit)
    } else if has(&[
        "enotfound",
        "econnrefused",
        "econnreset",
        "etimedout",
        "getaddrinfo",
        "unable to connect",
        "network error",
        "fetch failed",
    ]) {
        Some(AiError::Offline)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn output(code: i32, stdout: &str, stderr: &str) -> process::Output {
        process::Output {
            code: Some(code),
            stdout: stdout.as_bytes().to_vec(),
            stderr: stderr.as_bytes().to_vec(),
            truncated: false,
        }
    }

    #[test]
    fn the_arguments_never_hold_user_text() {
        let program = Program::Exe(PathBuf::from(r"C:\Tools\claude.exe"));
        let hostile = "\" --tools default --dangerously-skip-permissions & del /q * %PATH% ^\n";
        let spec = request_spec(
            &program,
            hostile,
            Path::new(r"C:\Temp\x"),
            Duration::from_secs(5),
        );
        let expected: Vec<OsString> = ARGS.iter().map(OsString::from).collect();
        assert_eq!(spec.args, expected);
        assert_eq!(spec.stdin, hostile.as_bytes());
        assert_eq!(spec.program, PathBuf::from(r"C:\Tools\claude.exe"));
    }

    #[test]
    fn an_npm_install_runs_its_script_with_node() {
        let program = Program::Node {
            node: PathBuf::from(r"C:\npm\node.exe"),
            script: PathBuf::from(r"C:\npm\node_modules\@anthropic-ai\claude-code\cli.js"),
        };
        let spec = request_spec(
            &program,
            "hi",
            Path::new(r"C:\Temp\x"),
            Duration::from_secs(5),
        );
        assert_eq!(spec.program, PathBuf::from(r"C:\npm\node.exe"));
        assert_eq!(
            spec.args[0],
            OsString::from(r"C:\npm\node_modules\@anthropic-ai\claude-code\cli.js")
        );
        assert_eq!(spec.args.len(), ARGS.len() + 1);
    }

    #[test]
    fn the_arguments_lock_it_down() {
        for needed in [
            "--restricted",
            "--strict-mcp-config",
            "--no-session-persistence",
            "--disable-slash-commands",
        ] {
            assert!(ARGS.contains(&needed), "{needed} is missing");
        }
        let tools = ARGS.iter().position(|a| *a == "--tools").unwrap();
        assert_eq!(ARGS[tools + 1], "");
        assert!(
            !ARGS
                .iter()
                .any(|a| a.contains("bypass") || a.contains("skip-permissions"))
        );
    }

    #[test]
    fn reads_versions() {
        assert_eq!(parse_version("2.1.346 (Claude Code)\n"), Some((2, 1, 346)));
        assert_eq!(parse_version("v2.0.0"), Some((2, 0, 0)));
        assert_eq!(parse_version("1.0.12-beta (Claude Code)"), Some((1, 0, 12)));
        assert_eq!(parse_version("Claude Code"), None);
        assert_eq!(parse_version(""), None);
        assert!(parse_version("1.9.9").unwrap() < MIN_VERSION);
    }

    #[test]
    fn reads_only_whether_it_is_signed_in() {
        let signed_in = r#"{ "loggedIn": true, "authMethod": "claude.ai", "email": "someone@example.com",
            "orgName": "Example", "subscriptionType": "pro" }"#;
        assert_eq!(parse_signed_in(signed_in), Some(true));
        assert_eq!(parse_signed_in(r#"{"loggedIn": false}"#), Some(false));
        assert_eq!(parse_signed_in(r#"{"authMethod": "none"}"#), None);
        assert_eq!(parse_signed_in("Logged in as someone"), None);
    }

    #[test]
    fn takes_the_answer_from_a_successful_result() {
        let json = r#"{"type":"result","subtype":"success","is_error":false,
            "result":"\n  Dear Ana,\nThank you.  \n","session_id":"x","total_cost_usd":0.01}"#;
        assert_eq!(
            interpret(&output(0, json, "")),
            Ok("Dear Ana,\nThank you.".into())
        );
    }

    #[test]
    fn a_failed_or_empty_result_is_never_an_answer() {
        let empty = r#"{"type":"result","subtype":"success","is_error":false,"result":"  "}"#;
        assert_eq!(
            interpret(&output(0, empty, "")),
            Err(AiError::Failed { code: Some(0) })
        );
        let error = r#"{"type":"result","subtype":"error_during_execution","is_error":true,"result":"Something broke"}"#;
        assert_eq!(
            interpret(&output(1, error, "")),
            Err(AiError::Failed { code: Some(1) })
        );
        let flagged = r#"{"type":"result","subtype":"success","is_error":true,"result":"Hi"}"#;
        assert!(interpret(&output(0, flagged, "")).is_err());
        let mut cut = output(
            0,
            r#"{"type":"result","subtype":"success","is_error":false,"result":"Hi"}"#,
            "",
        );
        cut.truncated = true;
        assert!(interpret(&cut).is_err());
        assert!(interpret(&output(0, r#"{"type":"result","subtype":"succ"#, "")).is_err());
        assert!(interpret(&output(0, "plain text", "")).is_err());
    }

    #[test]
    fn sorts_failures() {
        let api = |status: &str| {
            format!(
                r#"{{"type":"result","subtype":"success","is_error":true,"result":"x","api_error_status":{status}}}"#
            )
        };
        assert_eq!(
            interpret(&output(1, &api("401"), "")),
            Err(AiError::SignedOut)
        );
        assert_eq!(
            interpret(&output(1, &api("\"429\""), "")),
            Err(AiError::Limit)
        );
        let login = r#"{"type":"result","subtype":"success","is_error":true,"result":"Not logged in · Please run /login"}"#;
        assert_eq!(interpret(&output(1, login, "")), Err(AiError::SignedOut));
        assert_eq!(
            interpret(&output(1, "", "error: unknown option '--restricted'")),
            Err(AiError::TooOld { found: None })
        );
        assert_eq!(
            interpret(&output(1, "", "getaddrinfo ENOTFOUND api.anthropic.com")),
            Err(AiError::Offline)
        );
        let limit = r#"{"type":"result","subtype":"success","is_error":true,"result":"Claude usage limit reached. Your limit will reset at 5pm"}"#;
        assert_eq!(interpret(&output(1, limit, "")), Err(AiError::Limit));
        assert_eq!(
            interpret(&output(7, "", "boom")),
            Err(AiError::Failed { code: Some(7) })
        );
    }

    /// The real Claude Code, if installed and signed in: `cargo test ai_live -- --ignored`.
    /// Sends one line ("reply OK"), never an email.
    #[test]
    #[ignore]
    fn ai_live_claude_code() {
        let config = ProviderConfig::default();
        let ready = ClaudeCode
            .check(&config, &Cancel::new())
            .expect("Claude Code is ready");
        assert_ne!(ready.signed_in, Some(false));
        let reply = ClaudeCode
            .run(
                &config,
                &Request::new("Reply with exactly: OK".into()),
                &Cancel::new(),
            )
            .expect("an answer");
        assert!(reply.text.contains("OK"), "unexpected answer");
    }
}
