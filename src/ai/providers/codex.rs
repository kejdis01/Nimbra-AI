//! ChatGPT, through OpenAI's Codex CLI: the user's own `codex`, signed in with their ChatGPT
//! account or their own OpenAI key. Nimbra never sees or keeps a credential, and never reads
//! Codex's own files (`~/.codex/auth.json`).
//!
//! Every run has the same arguments (`ARGS`), except the empty folder Nimbra made for it and
//! the features it turns off; the prompt only ever goes to standard input. Codex has no single
//! "no tools" switch, so the run ignores the user's Codex config and rules (no MCP servers, no
//! hooks, no profiles), uses the read-only sandbox, turns web search off and turns off every
//! tool feature in `DISABLE` that this Codex has. A name Codex does not know fails the whole
//! run ("Unknown feature flag"), so they are checked against `codex features list` first.
//! See `docs/ai-provider-chatgpt-codex.md`.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::Deserialize;

use crate::ai::config::ProviderConfig;
use crate::ai::locate::{Program, Search};
use crate::ai::process::{self, Cancel, RunError, Spec, TempDir};
use crate::ai::provider::{AiError, Provider, Ready, Reply, Request};

pub struct Codex;

/// The arguments of every request, before the folder, the features turned off and `-` (the
/// prompt on stdin). No user text, ever: tests check it.
const ARGS: &[&str] = &[
    "exec",
    // Not ~/.codex/config.toml: no MCP servers (Nimbra's own included), profiles, hooks or
    // model set there.
    "--ignore-user-config",
    // Not the user's execpolicy rules.
    "--ignore-rules",
    // Nothing written, no network from commands.
    "--sandbox",
    "read-only",
    // It runs in an empty folder of Nimbra's.
    "--skip-git-repo-check",
    // No session saved.
    "--ephemeral",
    "--color",
    "never",
    "--json",
    "-c",
    "web_search=\"disabled\"",
];

/// The tool features turned off, where this Codex has them: running commands and code,
/// browsers, the computer, apps and plugins, hooks, pictures, helper agents.
const DISABLE: &[&str] = &[
    "shell_tool",
    "shell_snapshot",
    "unified_exec",
    "unified_exec_tty",
    "code_mode_host",
    "apps",
    "plugins",
    "remote_plugin",
    "hooks",
    "skill_mcp_dependency_install",
    "browser_use",
    "browser_use_external",
    "browser_use_full_cdp_access",
    "computer_use",
    "in_app_browser",
    "in_app_local_automation",
    "image_generation",
    "view_image",
    "multi_agent",
    "goals",
    "tool_suggest",
    "sleep_tool",
];

/// The oldest version Nimbra tries: the one these arguments were checked with.
const MIN_VERSION: (u32, u32, u32) = (0, 177, 0);

/// How long the version, sign-in and features checks may take.
const CHECK_TIMEOUT: Duration = Duration::from_secs(15);

/// Where the answer is written, in the run's own folder.
const ANSWER: &str = "answer.txt";

impl Provider for Codex {
    fn id(&self) -> &'static str {
        "codex"
    }

    fn name(&self) -> &'static str {
        "ChatGPT (Codex)"
    }

    fn maker(&self) -> &'static str {
        "OpenAI"
    }

    fn check(&self, config: &ProviderConfig, cancel: &Cancel) -> Result<Ready, AiError> {
        let program = find(config)?;
        let version = small_run(&program, &["--version"], cancel)?;
        let parsed = parse_version(&String::from_utf8_lossy(&version.stdout));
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
        // Exits 0 only when signed in; its text (the account kind) is not kept.
        small_run(&program, &["login", "status"], cancel).map_err(|error| match error {
            AiError::Failed { .. } => AiError::SignedOut,
            other => other,
        })?;
        Ok(Ready {
            version,
            signed_in: Some(true),
        })
    }

    fn run(
        &self,
        config: &ProviderConfig,
        request: &Request,
        cancel: &Cancel,
    ) -> Result<Reply, AiError> {
        let program = find(config)?;
        let features = small_run(&program, &["features", "list"], cancel)?;
        let disable = to_disable(&String::from_utf8_lossy(&features.stdout));
        let dir = TempDir::new().map_err(|_| AiError::Failed { code: None })?;
        let spec = request_spec(
            &program,
            &request.prompt,
            dir.path(),
            &disable,
            request.timeout,
        );
        let started = std::time::Instant::now();
        let output = process::run(&spec, cancel).map_err(run_error)?;
        let file = std::fs::read_to_string(dir.path().join(ANSWER)).ok();
        let text = interpret(&output, file.as_deref())?;
        Ok(Reply {
            text,
            elapsed: started.elapsed(),
        })
    }
}

/// Where `codex` is: the path set in the config, else `PATH`, else where its installer puts it.
fn find(config: &ProviderConfig) -> Result<Program, AiError> {
    let known = std::env::var_os("LOCALAPPDATA")
        .map(|dir| vec![PathBuf::from(dir).join(r"Programs\OpenAI\Codex\bin\codex.exe")])
        .unwrap_or_default();
    Search {
        name: "codex",
        configured: config.path.as_deref(),
        path: std::env::var_os("PATH"),
        known,
    }
    .find()
}

/// The features of `DISABLE` this Codex lists (and has not removed), from `codex features
/// list`: one per line, its name first, its stage and whether it is on after.
fn to_disable(listing: &str) -> Vec<&'static str> {
    let present: Vec<&str> = listing
        .lines()
        .filter(|line| !line.contains("removed"))
        .filter_map(|line| line.split_whitespace().next())
        .collect();
    DISABLE
        .iter()
        .copied()
        .filter(|name| present.contains(name))
        .collect()
}

/// The run that answers a request: the constant arguments, Nimbra's own folder, the features
/// turned off, and the prompt on stdin.
fn request_spec(
    program: &Program,
    prompt: &str,
    dir: &Path,
    disable: &[&'static str],
    timeout: Duration,
) -> Spec {
    let (exe, mut args) = program.command();
    args.extend(ARGS.iter().map(OsString::from));
    args.push("-C".into());
    args.push(dir.as_os_str().to_owned());
    args.push("-o".into());
    args.push(dir.join(ANSWER).into_os_string());
    for name in disable {
        args.push("--disable".into());
        args.push(OsString::from(name));
    }
    args.push("-".into());
    Spec {
        program: exe,
        args,
        stdin: prompt.as_bytes().to_vec(),
        cwd: dir.to_path_buf(),
        timeout,
        env_remove: Vec::new(),
        stdout_cap: Spec::STDOUT_CAP,
        stderr_cap: Spec::STDERR_CAP,
    }
}

/// A quick run with fixed arguments (the version, the sign-in, the features), in an empty
/// folder. A non-zero exit is `Failed` unless its text says why.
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
        env_remove: Vec::new(),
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

/// `codex-cli 0.177.4` → (0, 177, 4).
fn parse_version(text: &str) -> Option<(u32, u32, u32)> {
    let word = text.split_whitespace().find(|word| {
        word.trim_start_matches('v')
            .starts_with(|c: char| c.is_ascii_digit())
    })?;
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

/// The answer from a `codex exec --json` run: the last agent message of a turn that completed,
/// else the file `-o` wrote; or why there is none.
fn interpret(output: &process::Output, file: Option<&str>) -> Result<String, AiError> {
    #[derive(Deserialize)]
    struct Event {
        #[serde(rename = "type")]
        kind: String,
        item: Option<Item>,
        message: Option<String>,
        error: Option<Failure>,
    }
    #[derive(Deserialize)]
    struct Item {
        #[serde(rename = "type")]
        kind: String,
        text: Option<String>,
    }
    #[derive(Deserialize)]
    struct Failure {
        message: Option<String>,
    }

    let stdout = String::from_utf8_lossy(&output.stdout);
    let mut answer: Option<String> = None;
    let mut completed = false;
    let mut failures = String::new();
    for line in stdout.lines() {
        let Ok(event) = serde_json::from_str::<Event>(line.trim()) else {
            continue;
        };
        match event.kind.as_str() {
            "item.completed" => {
                if let Some(item) = event.item
                    && item.kind == "agent_message"
                    && let Some(text) = item.text
                {
                    answer = Some(text);
                }
            }
            "turn.completed" => completed = true,
            "turn.failed" | "error" => {
                failures.push_str(event.message.as_deref().unwrap_or_default());
                failures.push('\n');
                if let Some(message) = event.error.and_then(|e| e.message) {
                    failures.push_str(&message);
                    failures.push('\n');
                }
            }
            _ => {}
        }
    }
    let failed = AiError::Failed { code: output.code };
    let text = answer
        .as_deref()
        .or(file)
        .map(str::trim)
        .unwrap_or_default();
    // An error event on the way (a reconnection) does not spoil a turn that completed.
    if output.code == Some(0) && !output.truncated && completed && !text.is_empty() {
        return Ok(text.to_string());
    }
    Err(classify(&failures)
        .or_else(|| classify(&String::from_utf8_lossy(&output.stderr)))
        .unwrap_or(failed))
}

/// Sorts a failure by fixed phrases Codex is known to use. The text is only searched, never
/// shown or logged: it can echo the email.
fn classify(text: &str) -> Option<AiError> {
    let text = text.to_ascii_lowercase();
    let has = |phrases: &[&str]| phrases.iter().any(|p| text.contains(p));
    if has(&[
        "unexpected argument",
        "unknown feature flag",
        "unknown configuration field",
        "unrecognized subcommand",
    ]) {
        Some(AiError::TooOld { found: None })
    } else if has(&[
        "not logged in",
        "codex login",
        "401 unauthorized",
        "invalid api key",
        "incorrect api key",
        "refresh token",
        "token has expired",
        "sign in again",
    ]) {
        Some(AiError::SignedOut)
    } else if has(&[
        "usage limit",
        "rate limit",
        "too many requests",
        "429",
        "quota",
    ]) {
        Some(AiError::Limit)
    } else if has(&[
        "error sending request",
        "stream disconnected",
        "connection refused",
        "connection reset",
        "dns error",
        "failed to lookup address",
        "network is unreachable",
        "timed out",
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

    const OK_RUN: &str = r#"{"type":"thread.started","thread_id":"t"}
{"type":"item.completed","item":{"id":"item_0","type":"error","message":"Code Mode is unavailable because code-mode host is disabled."}}
{"type":"turn.started"}
{"type":"item.completed","item":{"id":"item_1","type":"agent_message","text":"\n Dear Ana,\nYes, Friday.  \n"}}
{"type":"turn.completed","usage":{"input_tokens":1,"output_tokens":1}}
"#;

    #[test]
    fn the_arguments_never_hold_user_text() {
        let program = Program::Exe(PathBuf::from(r"C:\Tools\codex.exe"));
        let hostile = "\" --sandbox danger-full-access & del /q * %PATH% ^\n-c web_search=live";
        let dir = Path::new(r"C:\Temp\nimbra-ai-1");
        let spec = request_spec(
            &program,
            hostile,
            dir,
            &["shell_tool", "apps"],
            Duration::from_secs(5),
        );
        let mut expected: Vec<OsString> = ARGS.iter().map(OsString::from).collect();
        expected.extend(
            [
                "-C",
                r"C:\Temp\nimbra-ai-1",
                "-o",
                r"C:\Temp\nimbra-ai-1\answer.txt",
                "--disable",
                "shell_tool",
                "--disable",
                "apps",
                "-",
            ]
            .map(OsString::from),
        );
        assert_eq!(spec.args, expected);
        assert_eq!(spec.stdin, hostile.as_bytes());
        assert_eq!(spec.cwd, dir);
    }

    #[test]
    fn the_arguments_lock_it_down() {
        for needed in [
            "--ignore-user-config",
            "--ignore-rules",
            "--ephemeral",
            "--skip-git-repo-check",
        ] {
            assert!(ARGS.contains(&needed), "{needed} is missing");
        }
        let sandbox = ARGS.iter().position(|a| *a == "--sandbox").unwrap();
        assert_eq!(ARGS[sandbox + 1], "read-only");
        assert!(ARGS.contains(&"web_search=\"disabled\""));
        assert!(
            !ARGS
                .iter()
                .any(|a| a.contains("danger") || a.contains("bypass") || a.contains("full-auto"))
        );
        for tool in [
            "shell_tool",
            "unified_exec",
            "code_mode_host",
            "apps",
            "browser_use",
        ] {
            assert!(DISABLE.contains(&tool), "{tool} is not turned off");
        }
    }

    #[test]
    fn turns_off_only_what_this_codex_has() {
        let listing = "\
apps                                     stable             true
shell_tool                               stable             true
browser_use                              stable             true
sleep_tool                               removed            false
some_new_feature                         stable             true
";
        assert_eq!(
            to_disable(listing),
            vec!["shell_tool", "apps", "browser_use"]
        );
        assert!(to_disable("").is_empty());
    }

    #[test]
    fn reads_versions() {
        assert_eq!(parse_version("codex-cli 0.177.4\n"), Some((0, 177, 4)));
        assert_eq!(parse_version("codex-cli 1.2.3-beta.1"), Some((1, 2, 3)));
        assert_eq!(parse_version("codex-cli"), None);
        assert!(parse_version("codex-cli 0.120.0").unwrap() < MIN_VERSION);
    }

    #[test]
    fn takes_the_last_answer_of_a_completed_turn() {
        assert_eq!(
            interpret(&output(0, OK_RUN, ""), None),
            Ok("Dear Ana,\nYes, Friday.".into())
        );
        // Without the message in the stream, the file -o wrote.
        let bare = "{\"type\":\"turn.completed\"}\n";
        assert_eq!(
            interpret(&output(0, bare, ""), Some("From the file.\n")),
            Ok("From the file.".into())
        );
    }

    #[test]
    fn an_unfinished_or_empty_run_is_never_an_answer() {
        let unfinished = OK_RUN.replace("turn.completed", "turn.started");
        assert!(interpret(&output(0, &unfinished, ""), None).is_err());
        let empty = OK_RUN.replace("Dear Ana,\\nYes, Friday.", " ");
        assert!(interpret(&output(0, &empty, ""), None).is_err());
        assert!(interpret(&output(1, OK_RUN, ""), None).is_err());
        let mut cut = output(0, OK_RUN, "");
        cut.truncated = true;
        assert!(interpret(&cut, None).is_err());
        assert_eq!(
            interpret(&output(0, "not json", ""), None),
            Err(AiError::Failed { code: Some(0) })
        );
    }

    #[test]
    fn sorts_failures() {
        let event = |kind: &str, message: &str| {
            format!(r#"{{"type":"{kind}","error":{{"message":"{message}"}}}}"#)
        };
        assert_eq!(
            interpret(
                &output(1, &event("turn.failed", "You've hit your usage limit."), ""),
                None
            ),
            Err(AiError::Limit)
        );
        assert_eq!(
            interpret(
                &output(1, r#"{"type":"error","message":"401 Unauthorized"}"#, ""),
                None
            ),
            Err(AiError::SignedOut)
        );
        assert_eq!(
            interpret(
                &output(
                    1,
                    &event("turn.failed", "stream disconnected before completion"),
                    ""
                ),
                None
            ),
            Err(AiError::Offline)
        );
        assert_eq!(
            interpret(
                &output(1, "", "Error: Unknown feature flag: shell_tool"),
                None
            ),
            Err(AiError::TooOld { found: None })
        );
        assert_eq!(
            interpret(&output(1, "", "Not logged in. Run codex login."), None),
            Err(AiError::SignedOut)
        );
        assert_eq!(
            interpret(&output(9, "", "boom"), None),
            Err(AiError::Failed { code: Some(9) })
        );
    }

    /// The real Codex, if installed and signed in: `cargo test ai_live -- --ignored`. Sends one
    /// line, never an email, and fails if a tool that reaches outside is offered.
    #[test]
    #[ignore]
    fn ai_live_codex() {
        let config = ProviderConfig::default();
        let ready = Codex
            .check(&config, &Cancel::new())
            .expect("Codex is ready");
        assert_eq!(ready.signed_in, Some(true));
        let reply = Codex
            .run(
                &config,
                &Request::new(
                    "First line: reply exactly OK. Second line: the names of every tool or \
                     function you can call right now, comma separated."
                        .into(),
                ),
                &Cancel::new(),
            )
            .expect("an answer");
        assert!(reply.text.starts_with("OK"), "unexpected answer");
        let tools = reply.text.to_ascii_lowercase();
        for outside in ["web", "browser", "computer", "image_gen", "shell"] {
            assert!(!tools.contains(outside), "{outside} is offered");
        }
    }
}
