# AI Composer: ChatGPT through the Codex CLI

The second provider for the AI Composer, beside Claude Code: **ChatGPT**, through OpenAI's
official **Codex CLI** installed on the user's computer and signed in with the user's own
ChatGPT account (or their own OpenAI API key). It is one more file in `src/ai/providers/`,
on the same interface, process runner and finder as Claude Code
([ai-composer-step1-windows-cli.md](ai-composer-step1-windows-cli.md)). Nothing else in
Nimbra changes, and no new seam in upstream files is needed ([AGENTS.md](../AGENTS.md)).

**Status: built** in `src/ai/providers/codex.rs`, listed in Settings › Composing › AI as
**ChatGPT (Codex)**. See [What was built](#what-was-built) for where it differs from the plan
below.

- [Is this allowed?](#is-this-allowed)
- [What the CLI offers (checked)](#what-the-cli-offers-checked)
- [Running a request](#running-a-request)
- [Locking it down](#locking-it-down)
- [Errors](#errors)
- [Tests](#tests)
- [Work order](#work-order)
- [Open questions](#open-questions)

## Is this allowed?

Checked 2026-12-14 against OpenAI's own pages: [non-interactive mode][noninteractive],
[authentication][auth], [CLI reference][reference], [Terms of Use][terms],
[Service Terms][service] (updated 2026-11-13), [Sign in with ChatGPT Terms][siwc] (effective
2026-11-04) and [ChatGPT plan usage for open-source apps][siwc-oss]. As with Anthropic, none
of them names this exact case (a desktop app launching the user's own `codex exec`).

| What the pages say | How Nimbra keeps to it |
| --- | --- |
| "You may not share your account credentials or make your account available to anyone else." (Terms of Use) | The user's own Codex, on their own computer, for that user only. Nimbra never reads `~/.codex/auth.json` or the credential store ("treat `~/.codex/auth.json` like a password"). |
| No circumventing "any rate limits or restrictions" (Terms of Use) | One request per click. No background, bulk or parallel runs, and no retrying around a limit. |
| `codex exec` is the documented way to run Codex non-interactively. | Nimbra uses exactly that, as installed, unmodified. |
| API keys are "the recommended default for automation"; ChatGPT sign-in for automation is described as an advanced option, not for public or open-source CI. | That guidance is about CI runners and unattended jobs. Nimbra runs on the user's own machine, only on the user's click. A user who prefers an API key signs Codex in with one; Nimbra doesn't care which. |
| Third-party apps that want to use people's ChatGPT plans have an official route: **Sign in with ChatGPT** with "ChatGPT plan usage" (OAuth client registration, the Codex app-server, its own terms: no pooling or reselling usage, "Connected application only", requests only "from the user's local runtime"). | Nimbra does not use that route in this phase (it would mean registering Nimbra-AI with OpenAI). The design already meets those terms' spirit: local runtime, the user's own requests, no general-purpose access. |

**Reading:** not forbidden, and in line with every stated rule; but OpenAI, like Anthropic,
does not address it directly, and it does have a formal route for apps. **Before release, ask
OpenAI** whether launching the user's own `codex exec` is fine, or whether Nimbra-AI should
register for Sign in with ChatGPT. Not legal advice.

**Naming:** Settings may say in plain text "ChatGPT, through the Codex app installed on this
computer". No OpenAI or ChatGPT logo, and the feature's name stays **AI**.

[noninteractive]: https://learn.chatgpt.com/docs/non-interactive-mode
[auth]: https://learn.chatgpt.com/docs/auth
[reference]: https://learn.chatgpt.com/docs/developer-commands?surface=cli
[terms]: https://openai.com/policies/terms-of-use
[service]: https://openai.com/policies/service-terms
[siwc]: https://openai.com/policies/sign-in-with-chatgpt-terms/
[siwc-oss]: https://developers.openai.com/siwc/token-sharing-open-source

## What the CLI offers (checked)

Checked against Codex CLI 0.177.4 on Windows 11, installed at
`%LOCALAPPDATA%\Programs\OpenAI\Codex\bin\codex.exe` (a native `.exe`; npm installs give a
`.cmd` and are handled as in the Claude Code plan):

- `codex --version` prints `codex-cli 0.177.4`.
- `codex login status` prints `Logged in using ChatGPT` (or the API key mode) and exits 0
  when signed in. Nimbra reads only the exit code and whether the text names ChatGPT or an
  API key.
- `codex exec -` reads the prompt from stdin. `--json` prints JSONL events on stdout
  (`thread.started`, `turn.started`, `item.completed` with `item.type == "agent_message"`,
  `turn.completed`); `-o <file>` writes the final message to a file.
- Two trial runs, with no email content ("reply OK"), in an empty temporary folder: exit 0,
  the answer in `-o` and in the JSONL, nothing left behind.

## Running a request

Constant arguments, as for Claude Code: no email text, instruction or setting ever goes into
an argument.

```
codex exec
  --ignore-user-config          # not ~/.codex/config.toml: no MCP servers, profiles, hooks or model set there
  --ignore-rules                # not the user's execpolicy .rules
  --sandbox read-only
  --skip-git-repo-check         # runs in an empty temporary folder
  --ephemeral                   # no session saved to disk
  --color never
  --json
  -C <the temporary folder>
  -o <the temporary folder>\answer.txt
  -c web_search="disabled"
  --disable shell_tool --disable unified_exec --disable code_mode_host
  --disable apps --disable plugins --disable remote_plugin --disable hooks
  --disable browser_use --disable browser_use_external --disable computer_use --disable in_app_browser
  --disable image_generation --disable view_image
  --disable multi_agent --disable goals --disable tool_suggest --disable sleep_tool
  -                             # the prompt on stdin
```

The temporary folder is a path Nimbra makes itself (`%TEMP%\nimbra-ai-<random>`), not user
text. **Model:** the account's default; no `-m`, matching the Claude Code decision. The
approval policy is left at its default: in `codex exec` any request for approval is refused
at once, which is what Nimbra wants.

**The answer:** read `answer.txt`; check it against the last `agent_message` in the JSONL,
and that the run ended with `turn.completed` and exit 0. stderr is read and capped (64 KiB)
but never shown or logged.

## Locking it down

Codex is a coding agent with many built-in tools, and unlike Claude Code it has **no single
"no tools" switch.** What the trials showed:

- With only the sandbox and the user config off, the model still had web browsing
  (`web__run`), file edits (`apply_patch`), code execution, MCP resources and helper agents.
- With the full list above, those are gone; code execution, if the model tries it, fails
  ("code-mode host is disabled"). What remains are agent-coordination tools (`spawn_agent`,
  `wait`, …), which can do nothing outside the read-only sandbox without the other tools.

So:

1. **The sandbox is the backstop.** `read-only` means nothing can be written and no network
   is reachable from commands. But it can still *read* files, so the tool list above matters:
   an email may contain instructions meant to make the model read local files into its answer.
2. **The answer is always reviewed** (Insert / Replace / Cancel) before it touches the draft,
   and is never sent automatically. That stays the last line of defence for both providers.
3. **Feature names change between Codex releases** (many are marked "under development").
   The provider keeps the list per tested version: `MIN_VERSION`, and the list known good for
   it. On a newer, untested version it still runs, with the same list; a `--disable` of a name
   that no longer exists must not fail the run (to verify), and the live test below re-checks
   the tool list on each new version.
4. Prefer, later, a narrower official interface if OpenAI offers one (the Codex app-server or
   SDK with tools off), behind the same provider file.

## Errors

The same provider-neutral `AiError` kinds as Claude Code, with ChatGPT's own help text:

| Error | When | Help |
| --- | --- | --- |
| `NotFound` | no `codex.exe` | "The Codex app isn't installed" + install link + "Set path…" |
| `TooOld` | below `MIN_VERSION`, or an unknown-argument error | "Update Codex" |
| `SignedOut` | `codex login status` non-zero | "Sign in to Codex" + Copy `codex login` |
| `Limit` | plan or rate limit in the JSONL error event | "ChatGPT usage limit reached; try later" |
| `Offline`, `TimedOut`, `Cancelled`, `Failed` | as for Claude Code | as for Claude Code |

## Tests

As for Claude Code, plus:

- The arguments are the constant list whatever the prompt; the temporary folder is the only
  non-constant value and never contains user text.
- JSONL fixtures: success, an error event, a limit, a cut-off stream, no `agent_message`.
- `login status` fixtures: ChatGPT, API key, signed out (non-zero exit).
- Live, ignored by default: `cargo test ai_live_codex -- --ignored` runs the real `codex` with
  "reply OK, then list your tools", and fails if any tool beyond the known agent-coordination
  ones is listed.

## Work order

After Claude Code's step 1 lands (they share `process.rs`, `locate.rs`, `config.rs`):

1. `providers/codex.rs`: where it installs, version, `login status`, the arguments, JSONL
   parsing, error mapping + fixture tests.
2. The registry gets `"codex"`; `config.json` gets `"providers": { "codex": { "path": null } }`.
   Settings (step 5) shows a choice: **Claude** or **ChatGPT**.
3. Live test, Windows smoke test (installed / missing / signed out / cancel mid-run / no
   process left in Task Manager).
4. `ai.ftl` strings for the ChatGPT help texts, in every language.

## What was built

- **Arguments:** as planned, plus `--disable` for `shell_snapshot`, `unified_exec_tty`,
  `skill_mcp_dependency_install`, `browser_use_full_cdp_access` and
  `in_app_local_automation`, which Codex 0.177.4 has on.
- **Unknown feature names fail the run.** `--disable no_such_feature` stops Codex at once
  ("Unknown feature flag"), and so does `-c features.no_such_feature=false` ("unknown
  configuration field"). So before each request the provider runs `codex features list` (a
  quick local command) and turns off only the names of its list that this Codex has and has
  not removed. A newer Codex that drops a name keeps working; one that adds a new tool is
  caught by the live test below.
- **What the model still names** with everything off (asked to list its tools): `exec` and
  `apply_patch`, MCP resource readers with no servers, a clock, and helper-agent tools. Code
  execution fails ("code-mode host is disabled"), and the read-only sandbox stops writes.
  No web, browser, computer, shell or image tool is offered.
- **The answer:** the last `agent_message` of a run that ended with `turn.completed` and exit
  0, else the file `-o` wrote. An `error` event along the way (a reconnection) does not spoil
  a completed turn; a run that did not complete is sorted by its `error` and `turn.failed`
  messages.
- **Signed in:** `codex login status` exits 0; its text (ChatGPT or an API key) is not kept.
- **`MIN_VERSION`:** 0.177.0, the version this was checked with.
- **Name:** "ChatGPT (Codex)", made by "OpenAI": the notice before the first request, the
  panel and Settings use them.
- **Tests:** constant arguments with hostile text, the lock-down list, features filtering,
  versions, answers and failures from JSONL fixtures; live (`ai_live_codex`, ignored): the
  real Codex answers and offers none of the outside tools; `ai_live_context` now runs the
  made-up email with a hidden instruction through both providers. All pass on Codex
  0.177.4.

## Open questions

- **OpenAI's confirmation** before release (above), or Sign in with ChatGPT instead.
- ~~`MIN_VERSION`, and whether `--disable <unknown name>` fails a run~~: 0.177.0; it does,
  so names are checked first (above).
- **Default provider** when both are installed and signed in: the first one the user picks in
  Settings (no default guessed).
