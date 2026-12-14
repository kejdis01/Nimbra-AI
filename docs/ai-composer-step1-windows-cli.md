# AI Composer, step 1: running the Claude Code CLI on Windows

The first step of [ai-composer-plan.md](ai-composer-plan.md): a module that finds the user's own
Claude Code, checks it is signed in, and runs one non-interactive request through it, safely
and cancellably, off the UI thread. No composer UI yet (that is step 3); this step ends with the
module, its tests and an `ai::check` the later steps call.

This plan follows the principles in [AGENTS.md](../AGENTS.md): the AI layer is an extension on
top of upstream Nimbra, kept separate so upstream updates keep merging cleanly.

- [Is this allowed?](#is-this-allowed)
- [Keeping upstream updates easy](#keeping-upstream-updates-easy)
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

## Keeping upstream updates easy

**Seams: the only upstream files this phase changes.** Each is a few lines that call into
`crate::ai`, marked `// nimbra-ai:`. Everything else is new files.

| Upstream file | Change | Step |
| --- | --- | --- |
| `src/main.rs` | `#[cfg(target_os = "windows")] mod ai;` | 1 |
| `Cargo.toml` | the `Win32_System_JobObjects` feature on the existing `windows` dependency | 1 |
| `src/mcp/mod.rs` | `mod text` made `pub(crate)`, so the AI layer reads message bodies as the MCP server does ([step 2](ai-composer-step2-context.md)) | 2 |
| `src/app.rs` | declares `src/ai/compose.rs` as a child of `app` (`#[path]`), because only code inside `app` can read the composer and the open conversation ([step 3](ai-composer-step3-composer.md)) | 3 |
| `src/composer.rs` | two calls: the AI button beside the paperclip (`ai_button`) and the panel over the footer (`ai_panel`), both drawn by `src/ai/compose.rs` | 3 |
| `src/editor.rs`, `src/editor.html` | two page commands, `replacePlain` (the answer in place of the message, as one undo step) and `undo`, with their calls ([step 4](ai-composer-step4-review.md)) | 4 |
| `src/composer.rs` | `new_field` made `pub(super)`, for the plain-text Replace | 4 |
| `src/settings_window.rs` | declares `src/ai/settings.rs` as its child, and one call that adds the **AI** group under Composing ([step 5](ai-composer-step5-settings.md)) | 5 |
| `src/composer.rs` | look: the message is written on white, with the light theme's colours, in the dark theme too | look |
| `src/webview/windows.rs` | look: an email Nimbra does not darken is shown as on a light system (`prefers-color-scheme: light`), so with **Darken emails** off it reads on white in the dark theme | look |
| `src/app.rs` | look: the folders sidebar is drawn with the dark theme in the light theme too (Windows) | look |

Step 1 itself touches only the first two. (`src/quitting.rs` was planned too, and is not needed: it handles macOS's quit, and on Windows the job object already ends a run when Nimbra exits.) If a later step needs a seam not listed here, add
it to this table with a reason.

**New files only:** `src/ai/**`, `locales/<id>/ai.ftl` (`build.rs` already embeds every `.ftl`
it finds, so no upstream file changes to add them), `scripts/ai/**`,
`.github/workflows/ai-*.yml`, `docs/ai-*.md`.

**Taking in a new Nimbra release:** a script, `scripts/ai/sync-upstream.sh`, that adds the
`upstream` remote (`https://github.com/nimbra-mail/desktop`) if missing, fetches it,
fast-forwards `main` to it, merges `main` into the AI branch, runs `scripts/gpui-patch.sh
sync`, `cargo build` and `cargo test`, and on a conflict lists the conflicting files,
flagging any that are not a known seam. Nothing is pushed automatically.

**Upstream updates never replace this build:** the updater only runs in a build that has
`NIMBRA_UPDATE_FEED` set at build time (`src/update.rs`), and ours never sets it to upstream's
feed. An installer of our own (a later phase) gets its own name and `AppId`, from a script of
our own, not by editing `windows/installer.iss`.

**When AI is off or missing, Nimbra is upstream Nimbra:** nothing in `src/ai` runs at
startup. The composer asks `ai::enabled()` (reads our config file, cheap and infallible) and
draws nothing extra when it is false.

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

A new module `src/ai/`. Its core has no GPUI and no upstream types; only `ui/` (later steps)
knows GPUI, and only `context.rs` (step 2) reads Nimbra's mail types:

```
src/ai/
  mod.rs          the public interface upstream code calls: enabled(), check(), run()
  provider.rs     the Provider trait, Request, Reply, Ready, AiError (provider-neutral)
  providers/
    mod.rs        the registry: id → provider ("claude-code" now; "codex" next, "gemini" later)
    claude_code.rs  everything Claude-specific: where it installs, version, auth status, args, parsing
  process.rs      running a CLI safely: stdin/stdout/stderr, caps, timeout, cancel, job object
  locate.rs       finding an executable without a shell (PATH + known places)
  prompt.rs       building the text sent on stdin (minimal now; actions in step 3)
  config.rs       our own config file (see Settings below)
  tests.rs
```

```rust
pub trait Provider: Send + Sync {
    fn id(&self) -> &'static str;                         // "claude-code"
    fn name(&self) -> &'static str;                       // "Claude Code", shown in Settings
    fn check(&self, config: &ProviderConfig) -> Result<Ready, AiError>;
    fn run(&self, config: &ProviderConfig, request: &Request, cancel: &Cancel)
        -> Result<Reply, AiError>;
    fn help(&self, error: &AiError) -> Help;              // install link, sign-in command…
}
pub struct Request { pub prompt: String, pub timeout: Duration }   // prompt → stdin only
pub struct Reply   { pub text: String, pub elapsed: Duration }
pub struct Ready   { pub version: String, pub signed_in: bool }    // no email, no org
```

`AiError` is provider-neutral (`NotFound`, `TooOld`, `SignedOut`, `Limit`, `Offline`,
`TimedOut`, `Cancelled`, `Failed`), and each provider supplies its own `Help` text. ChatGPT
through the Codex CLI is planned next, in
[ai-provider-chatgpt-codex.md](ai-provider-chatgpt-codex.md). Codex or
Gemini CLI later is a new file in `providers/` reusing `process.rs` and `locate.rs`; nothing
else changes.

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
- Nimbra exiting closes the job's handle, which ends the run: no quit hook is needed.
- One request at a time per composer. A second click while one runs is ignored (the button
  shows it is working).

## Errors

`AiError`, each with a translated message (a new `locales/<id>/ai.ftl` in every language, which
`i18n::tests` checks) and a suggested action. Below is what the Claude Code provider reports;
the kinds are the same for every provider:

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

Nimbra's settings belong to nimbra-core (`crate::settings`), and the AI layer never touches
them. It keeps a folder of its own, `ai/` inside Nimbra's data folder (found with the existing
`crate::folders::data_file`, no change to it). Nimbra's updates and its own settings never
write there:

```
<Nimbra data>/ai/
  config.json       { "version": 1, "on": false, "provider": "claude-code",
                      "providers": { "claude-code": { "path": null } } }
  instructions.md   personal writing instructions (step 5)
  skills/           reusable writing skills and presets (step 5)
```

`config.json` has a `version` so later changes can migrate it, and an unknown or broken file
means "off", never a crash. Off by default; while off, nothing in `src/ai` runs and the
composer is unchanged (an acceptance criterion).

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
- **Off means off:** with `ai/config.json` absent, broken or `on: false`, `ai::check` is never called by the
  composer (wired in step 3; the test lands then).

Live, ignored by default: `cargo test ai_live -- --ignored` runs the real `claude` with a
one-line prompt ("Reply with OK") and checks success. It never sends an email.

Windows smoke test (manual, see [testing.md](testing.md)): the native install; an npm install;
Claude Code absent; signed out (`claude auth logout`); airplane mode; cancel mid-run and check in
Task Manager that no `claude.exe` / `node.exe` is left; quit Nimbra mid-run, same check.

## Work order

1. Toolchain: install Rust ≥ 1.100, run `scripts/gpui-patch.sh sync`, and confirm `cargo build`
   and `cargo test` pass on `main` as they are, before changing anything.
2. `scripts/ai/sync-upstream.sh` and the `upstream` remote, so the starting point is current
   Nimbra and every later step starts the same way.
3. The seams of step 1 (`main.rs`, `Cargo.toml`), marked `nimbra-ai:`.
4. `provider.rs` (the trait and neutral types) and `config.rs` (our folder, off by default).
5. `locate.rs` + tests.
6. `process.rs` (pipes, caps, timeout, cancel, job object) + fake-claude tests.
7. `providers/claude_code.rs`: version, auth status, the arguments, parsing, error mapping +
   fixture tests.
8. `prompt.rs` (minimal) + `mod.rs` (`enabled`, `check`, `run`).
9. Live test, then the Windows smoke test above. Also build with AI off and run the full
   `cargo test`: upstream behaviour must be unchanged.
10. ~~`locales/<id>/ai.ftl`~~ moved to step 3: step 1 shows nothing, so it has no text to translate yet; the messages come with the first screen that shows them.
11. Commit on `feature/ai-composer-claude-cli` and open a PR for review; nothing on `main`.

## Open questions

- **Anthropic's confirmation** (see [Is this allowed?](#is-this-allowed)), needed before
  release.
- **`MIN_VERSION`:** find which release first had `--restricted`, `--tools` and
  `--no-session-persistence`.

Decided (2026-12-13): **Windows only** for this phase, and **the account's default model**
(no `--model`, no model setting in Nimbra).
