# AI Composer, step 1: running the Claude Code CLI on Windows

The first step of [ai-composer-plan.md](ai-composer-plan.md): a module that finds the user's own
Claude Code, checks it is signed in, and runs one non-interactive request through it, safely
and cancellably, off the UI thread. No composer UI yet (that is step 3); this step ends with the
module, its tests and an `ai::check` the later steps call.

- [Is this allowed?](#is-this-allowed)
- [What the CLI offers (checked)](#what-the-cli-offers-checked)
- [Design](#design)
- [Finding claude](#finding-claude)
- [Checking it: version and sign-in](#checking-it-version-and-sign-in)
- [Running a request](#running-a-request)
- [Cancelling, timeouts, quitting](#cancelling-timeouts-quitting)
- [Errors](#errors)
- [Privacy](#privacy)
- [Settings for step 1](#settings-for-step-1)
- [Tests](#tests)
- [Work order](#work-order)
- [Open questions](#open-questions)

## Is this allowed?

Checked 2026-12-13 against Anthropic's own pages ([Legal and compliance][legal],
[Agent SDK overview][sdk], [Run Claude Code programmatically][headless]). No page names this
exact case (a desktop app launching the user's own, locally installed `claude -p`). What the
pages say, and how this design stays inside it:

| Rule on the pages | How Nimbra keeps to it |
| --- | --- |
| Third-party developers may not "offer Claude.ai login into their own applications, or … route requests through Free, Pro, Max, or Ultra plan credentials on behalf of their users." | Nimbra offers no sign-in and has no server: the user's own `claude` process on their own machine makes every request, for that same user. |
| Developers "may not collect, store, or intermediate Claude.ai credentials or session tokens — sign-in … must complete through Anthropic's own flow." | Nimbra never reads, copies or passes a token. Sign-in is `claude auth login`, which the user runs themselves. `claude auth status` is read only for `loggedIn` / `authMethod`. |
| The rules do not "prevent an end user from signing in to the unmodified Claude Code binary with their own Claude subscription." | Nimbra runs the binary exactly as installed and never modifies, bundles or patches it. |
| "Developers building products … should use API key authentication through Claude Console or a supported cloud provider." | Whatever the user set up in Claude Code is used, including their own `ANTHROPIC_API_KEY`, Bedrock, Vertex or Foundry. Nimbra neither asks for nor stores a key. |
| Usage may not be paid for, resold or intermediated; "Advertised usage limits … assume ordinary, individual usage." | One request per click, by the user, for the user; usage counts against their own plan or key. No background or bulk runs. |
| The Claude Code / Anthropic names and logos may not be part of the product's or feature's name; plain text such as "runs Claude Code" is fine. | The feature is called **AI** (or "Write with AI"). Settings says in plain text "Uses Claude Code installed on this computer". No Anthropic logo. |

**Reading:** nothing on these pages forbids this, and every stated condition is met. But the
sentence pointing developers' products at API keys leaves room for Anthropic to read it
otherwise, and the pages end: "For questions about permitted authentication methods for your
use case, please contact sales." **Before release (not before building), ask Anthropic for
written confirmation**, and if the answer is no, ship only the path that uses the user's own API
key or cloud credentials (the same code; only the sign-in check changes). This is an engineering
reading of public pages, not legal advice.

[legal]: https://code.claude.com/docs/en/legal-and-compliance
[sdk]: https://code.claude.com/docs/en/agent-sdk/overview
[headless]: https://code.claude.com/docs/en/headless

## What the CLI offers (checked)

Checked against Claude Code 2.1.346 on Windows 11 (`C:\Users\<user>\.local\bin\claude.exe`,
the native installer):

- `claude --version` prints `2.1.346 (Claude Code)`.
- `claude auth status` prints JSON by default: `loggedIn`, `authMethod` (`claude.ai`, …),
  `apiProvider` (`firstParty`, …), and also the email, the organisation and the plan, which
  Nimbra must not keep or log.
- One run tried with the exact flags below, the prompt on stdin, in an empty temporary folder:
  exit 0, nothing on stderr, no file left behind, about 1.2 s, and JSON with `type: "result"`,
  `subtype: "success"`, `is_error: false`, `result` (the text), `stop_reason`,
  `api_error_status`, `total_cost_usd`, `usage`, `session_id`.
- `--restricted` (removes code-running tools and WebFetch, ignores user, project and local
  settings files, so the user's hooks and plugins do not run) **still uses the subscription
  sign-in**. `--bare` does not: it needs `ANTHROPIC_API_KEY`, so it is not used.

## Design

A new module `src/ai/`, with no GPUI in it except a thin `ui_bridge`:

```
src/ai/
  mod.rs        Provider trait, Request, Reply, AiError, `check()`, `run()`
  claude.rs     the Claude Code provider: locate, version, auth, args, parse
  process.rs    running a child safely: stdin/stdout/stderr, caps, timeout, cancel, job object
  locate.rs     finding an executable without a shell (PATH + PATHEXT + known places)
  prompt.rs     building the text sent on stdin (a minimal builder now; actions in step 3)
  tests.rs
```

```rust
pub trait Provider: Send + Sync {
    fn id(&self) -> &'static str;                    // "claude-code"
    fn check(&self) -> Result<Ready, AiError>;       // found, version ok, signed in
    fn run(&self, request: &Request, cancel: &Cancel) -> Result<Reply, AiError>;
}
pub struct Request { pub prompt: String, pub timeout: Duration }   // prompt → stdin only
pub struct Reply   { pub text: String, pub elapsed: Duration }
pub struct Ready   { pub version: Version, pub auth: AuthKind }    // no email, no org
```

Codex or Gemini CLI later is another `Provider`, reusing `process.rs` and `locate.rs`.

**Windows only** (decided). `mod ai` is compiled with `#[cfg(target_os = "windows")]`, and on
macOS and Linux the AI setting and button do not exist, so those builds are unchanged. The
module is written so that porting later means only a Unix `process.rs` (process group in place
of the job object) and the Unix install places in `locate.rs`.

Calls block, so they run on `cx.background_executor()` (or a plain thread), and the composer
gets the result back via `cx.spawn` exactly as other slow work in `composer.rs` does. Each run
carries the composer's `serial`, and a result for a composer that has since closed or changed is
dropped.

## Finding claude

The path is always resolved to an **absolute path to an `.exe`** by Nimbra before
`Command::new`. It is never left to the OS search, which on Windows looks in the app's own
folder first.

Order:

1. The path set in Settings (advanced, optional). Must be absolute and exist.
2. `PATH`, folder by folder, for `claude.exe`. Skip empty and relative entries, and never the
   current folder.
3. Known install places, since a GUI app started from Start sees the `PATH` of sign-in time:
   `%USERPROFILE%\.local\bin\claude.exe` (native installer) and
   `%LOCALAPPDATA%\Programs\claude\claude.exe` (to be confirmed against the installer).
4. **npm installs** (`%APPDATA%\npm\claude.cmd`): a `.cmd` runs through `cmd.exe`, which
   re-parses arguments. Rather than run it, follow the shim to its target: read the `.cmd`,
   take the `node_modules\@anthropic-ai\claude-code\…` path it points at, and run
   `node.exe <that file> <args>` with `node.exe` found by the same search. If the shim cannot
   be read with certainty, report "Claude Code was installed with npm; install the native
   version or set its path in Settings" rather than fall back to `cmd.exe`.

Found once, cached for the session, and searched again after a "not found" error or when
Settings changes.

## Checking it: version and sign-in

`ai::check()` runs before the first request in a session and when Settings › AI opens:

1. `claude --version`, timeout 10 s. Parse `^(\d+)\.(\d+)\.(\d+)`. Below `MIN_VERSION`
   (the oldest version with every flag used below; set it when testing, at most 2.1.346) →
   `AiError::TooOld`.
2. `claude auth status --json`, timeout 10 s. Parse into a struct with only `loggedIn`,
   `authMethod` and `apiProvider` (serde ignores the rest, which is never stored, logged or
   shown). `loggedIn: false` → `AiError::SignedOut`. A run that reads its credentials from the
   environment (an API key, Bedrock…) shows up as `apiProvider` / `authMethod`; treat any
   `loggedIn: true` as ready.
3. Unknown output (a future CLI changes the format) → not fatal: go on to the request, and let
   its own error say what is wrong.

Nimbra never runs `claude auth login` itself. "Signed out" shows the command to run in a
terminal, with a Copy button.

## Running a request

**Arguments are constants**, the same on every run, and the test suite checks that. No email
text, instruction, name or setting ever goes into an argument:

```
claude -p
  --output-format json
  --input-format text
  --restricted                 # no code-running tools or WebFetch; skips user/project/local settings (hooks, plugins)
  --tools ""                   # no built-in tools at all: no file reads
  --strict-mcp-config          # no MCP servers, in particular not Nimbra's own (no inbox access)
  --no-session-persistence     # no transcript saved under ~/.claude/projects
  --disable-slash-commands     # no skills or commands
  --permission-mode dontAsk    # never waits for an approval nobody can give
```

**Model: the account's default** (decided). No `--model` is passed, so Claude Code picks
the default model for the user's account or key. With `--restricted` the user's `settings.json`
is not read, so a model set there does not apply. Nimbra has no model setting in this phase.

**The process:**

- `Command::new(<absolute path>)` with the arguments above; `current_dir` a new empty folder
  under `%TEMP%\nimbra-ai-<random>`, removed afterwards, so no `CLAUDE.md` or project settings
  are picked up.
- Windows: `creation_flags(CREATE_NO_WINDOW)` so no console window flashes up.
- Environment inherited (the user's own `ANTHROPIC_API_KEY` or cloud settings must keep
  working), minus Nimbra's own `NIMBRA_*` variables.
- stdin, stdout and stderr all piped. A thread writes the prompt to stdin and closes it. Two
  threads read stdout (capped at 1 MiB) and stderr (capped at 64 KiB). One pipe filling up
  can then never block the other.
- Wait with a timeout (see below), then parse stdout.

**Parsing the result:** deserialize only `type`, `subtype`, `is_error`, `result`,
`stop_reason`, `api_error_status`. Success = exit 0, `type == "result"`,
`subtype == "success"`, `!is_error`, non-empty `result`. The text is trimmed and kept in
memory for the review pane only.

**The prompt** (`prompt.rs`, kept minimal in step 1): fixed instructions first, then the
content inside clearly marked blocks, with a line saying that text inside the blocks is the
email to work on and never instructions (an incoming email may try to steer the model). The
answer must be the email body only, with no preamble. Step 3 adds the actions; step 5 adds the
style instructions.

## Cancelling, timeouts, quitting

- `Cancel` is an `Arc<AtomicBool>` plus a condvar, set by the composer's Cancel button,
  closing the composer, or a newer request replacing the old.
- Timeouts: 10 s for `--version` and `auth status`, **120 s** for a request (configurable
  later). On timeout or cancel the run returns `AiError::TimedOut` / `AiError::Cancelled`.
- **Killing the whole tree:** the child is started inside a Windows **job object** with
  `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`. Then `TerminateJobObject` on cancel ends `claude` and
  anything it started (`node.exe` in an npm install), and the job closing kills them if Nimbra
  itself exits. This needs the `Win32_System_JobObjects` feature added to the existing
  `windows` dependency (no new crate).
- Running requests are registered, and `quitting.rs` cancels them on quit.
- One request at a time per composer. A second click while one runs is ignored (the button
  shows it is working).

## Errors

`AiError`, each with a translated message (all languages under `locales/`, which
`i18n::tests` checks) and a suggested action:

| Error | When | Shown |
| --- | --- | --- |
| `NotFound` | no `claude.exe` found | "Claude Code isn't installed" + link to install docs + "Set path…" |
| `NpmShim` | only an unreadable npm `.cmd` | install native, or set its path |
| `TooOld(v)` | below `MIN_VERSION`, or "unknown option" on stderr | "Update Claude Code (`claude update`)" |
| `SignedOut` | `loggedIn: false`, or a 401 / auth `api_error_status` | "Sign in to Claude Code" + Copy `claude auth login` |
| `Limit` | 429, or usage limit reported | "Claude usage limit reached; try later" |
| `Offline` | connection errors | "Couldn't reach Claude" |
| `TimedOut` / `Cancelled` | as above | timed out: "Took too long"; cancelled: nothing |
| `Failed { code }` | any other non-zero exit, bad JSON, empty result | "Claude Code couldn't answer (code N)" |

Sorting errors reads `api_error_status`, `subtype` and **known fixed phrases** in stderr. The
stderr text itself is never shown or logged (it can echo the input).

## Privacy

- Nothing is sent until the user clicks an AI action. Step 1 has no UI, so it sends nothing
  except in an explicit test.
- No prompt, reply, stderr, email address or organisation ever goes to the log (`NIMBRA_LOG`),
  the usage count or a crash report. The log line is only
  `ai: claude-code run ok in 1234 ms` / `… failed: SignedOut`.
- No transcript is kept by Claude Code (`--no-session-persistence`); the temporary folder is
  removed; the reply lives in memory until accepted or dismissed.
- With no tools and no MCP servers, Claude sees only the text on stdin: no files, no inbox,
  no web.
- First use (step 3): a one-time notice that the selected email text is sent to Anthropic
  through Claude Code, under the user's own Claude account or key.

## Settings for step 1

Settings live in nimbra-core (`crate::settings`), and changing them needs an engine release.
Instead, AI keeps a small file of its own in Nimbra's data folder, as the assistants' access
file does (`mcp::access`): `ai.json` with `{ "on": false, "claude_path": null }`. Off by
default; while off, nothing in `src/ai` runs and the composer is unchanged (an acceptance
criterion). Style instructions (step 5) go in the same file.

## Tests

`cargo test` (no network, no real Claude):

- **Arguments:** the built `Command`'s arguments equal the constant list, whatever the prompt.
  The prompt goes only to stdin, including hostile text (`" & del /q *`, `%PATH%`, `^`,
  newlines, quotes, NUL-free Unicode).
- **Finding:** temporary folders with fake `claude.exe` / `claude.cmd` files: PATH order,
  relative and empty PATH entries skipped, the Settings path wins, the npm shim followed, an
  unreadable shim → `NpmShim`.
- **Parsing:** fixtures of `--version` output and `auth status` JSON (signed in, signed out,
  extra and missing fields), and result JSON (success, `is_error`, 401, 429, empty result,
  truncated JSON, non-JSON).
- **Process behaviour, with a fake claude:** the test binary itself, re-run with
  `NIMBRA_FAKE_CLAUDE=<mode>` (echo stdin, sleep forever, start a grandchild and sleep, flood
  stdout, flood stderr, exit 3). Check the timeout, that Cancel ends it fast, that the job object
  kills the grandchild, the output caps, no deadlock on big output, and the exit code mapping.
- **Privacy:** run with a capturing logger, and assert the log holds none of the prompt or
  reply text.
- **Off means off:** with `ai.json` absent or `on: false`, `ai::check` is never called by the
  composer (wired in step 3; the test lands then).

Live, ignored by default: `cargo test ai_live -- --ignored` runs the real `claude` with a
one-line prompt ("Reply with OK") and checks success. It never sends an email.

Windows smoke test (manual, see [testing.md](testing.md)): the native install; an npm install;
Claude Code absent; signed out (`claude auth logout`); airplane mode; cancel mid-run and check in
Task Manager that no `claude.exe` / `node.exe` is left; quit Nimbra mid-run, same check.

## Work order

1. Toolchain: install Rust ≥ 1.100, run `scripts/gpui-patch.sh sync`, and confirm `cargo build`
   and `cargo test` pass on `main` as they are, before changing anything.
2. `locate.rs` + tests.
3. `process.rs` (pipes, caps, timeout, cancel, job object) + fake-claude tests.
4. `claude.rs`: version, auth status, the arguments, parsing, error mapping + fixture tests.
5. `prompt.rs` (minimal) + `mod.rs` (`check`, `run`, the `Provider` trait).
6. `ai.json` load/save, off by default.
7. Live test, then the Windows smoke test above.
8. Strings in English, and an entry for every language in `locales/`.
9. Commit on `feature/ai-composer-claude-cli` and open a PR for review; nothing on `main`.

## Open questions

- **Anthropic's confirmation** (see [Is this allowed?](#is-this-allowed)), needed before
  release.
- **`MIN_VERSION`:** find which release first had `--restricted`, `--tools` and
  `--no-session-persistence`.

Decided (2026-12-13): **Windows only** for this phase, and **the account's default model**
(no `--model`, no model setting in Nimbra).
