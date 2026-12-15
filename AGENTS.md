# Nimbra-AI: guidance for coding agents

Nimbra-AI is **an extension of [Nimbra](https://github.com/nimbra-mail/desktop), not a different
email client.** Nimbra stays the foundation: its developers keep maintaining the mail engine,
security, performance, sync and core features. This fork adds one independent, modular layer:
a personal AI experience (the AI Composer first). Upstream does not take AI features into the
base app (`CONTRIBUTING.md`, "Out of scope"), so this layer lives here and stays separable.

**Before any architectural decision, ask: how will this affect our ability to take in future
Nimbra updates?** If a change makes the next upstream merge harder, find another way, or
write down why it is worth it.

## Principles

1. **Upstream first.** Stay compatible with future Nimbra releases. Never fork or reformat
   upstream code to suit our taste. A bug in Nimbra itself is fixed upstream (an issue or
   PR to `nimbra-mail/desktop`, or `nimbra-mail/core` for the engine), not patched here,
   unless we cannot wait, and then as a small patch marked for removal.
2. **Minimal footprint.** Change upstream files only where the AI layer must plug in, and
   keep each change small: a call into our module, not logic. Mark every such place with a
   `// nimbra-ai:` comment (`<!-- nimbra-ai: -->` in HTML, `# nimbra-ai:` in TOML) so a
   merge conflict is easy to find and understand. Prefer adding a file to editing one.
3. **Modular architecture.** AI code lives in its own modules (`src/ai/`) behind clear
   interfaces. Upstream code calls into `crate::ai`; `crate::ai` depends on upstream types
   only through a few narrow adapters, never the other way round.
4. **Provider independence.** Claude Code first, ChatGPT (Codex CLI) next, but nothing outside a provider's own file
   knows which provider runs. Providers implement one trait (`ai::Provider`); errors, settings
   and the UI speak in provider-neutral terms. Adding Codex or Gemini CLI means adding a
   provider file, not changing callers.
5. **Independent configuration.** AI settings, personal instructions and skills live in our
   own folder (`ai/` inside Nimbra's data folder) and our own files, never in Nimbra's
   settings (`crate::settings`, which belongs to nimbra-core) or its MCP/assistants files.
   Our translations are new `locales/<id>/ai.ftl` files, not edits to upstream `.ftl` files.
6. **Safe updates.** An official Nimbra update must never silently replace this build.
   Our builds never set `NIMBRA_UPDATE_FEED` to upstream's feed (without it, the updater does
   nothing: `src/update.rs`). If we ship an installer, it gets its own name and `AppId`, not
   Nimbra's (`windows/installer.iss`).
7. **Easy maintenance.** Syncing with upstream, testing and rebuilding should be one
   scripted step each. Our scripts, CI workflows and docs are new files (`scripts/ai/`,
   `.github/workflows/ai-*.yml`, `docs/ai-*.md`), not edits to upstream ones.
8. **Graceful degradation.** AI is off until the user turns it on. When it is off, missing,
   signed out or failing, Nimbra works exactly as upstream: no errors at startup, no
   blocked UI, no changed behaviour. An AI failure is shown in the AI panel only.

## Rules that follow from them

- **Never send mail from the AI layer**, and never give a provider inbox-wide access. It sees
  only what the user explicitly selected, on an explicit click. No MCP servers, no tools.
- **Never log email text, prompts, AI replies or account details.**
- **Never handle provider credentials.** The provider's own CLI signs in and keeps its tokens;
  we never read, copy or pass them (see `docs/ai-composer-step1-windows-cli.md`,
  "Is this allowed?").
- **Subprocesses without a shell.** Absolute path, constant arguments, user text on stdin only.
- **Platform:** the AI layer is Windows only for now (`#[cfg(target_os = "windows")]`); other
  builds stay identical to upstream.
- **Branches:** `main` mirrors upstream Nimbra and is not changed directly. AI work happens on
  feature branches and is merged only after review.
- Follow upstream's own conventions for everything else: `CONTRIBUTING.md`,
  `docs/development.md`, `docs/testing.md` (build, tests, translations in every language,
  conventional commit titles).

## Where things are

| Path | What |
| --- | --- |
| `docs/ai-composer-plan.md` | The AI Composer, phase 1: goal and acceptance criteria |
| `docs/ai-composer-step1-windows-cli.md` | Step 1: running the provider CLI on Windows; seams; policy check |
| `docs/ai-composer-step2-context.md` | Step 2: what one request may see |
| `docs/ai-composer-step3-composer.md` | Step 3: the AI button and panel in the composer |
| `docs/ai-composer-step4-review.md` | Step 4: Insert, Replace and Undo |
| `docs/ai-composer-step5-settings.md` | Step 5: Settings › Composing › AI, presets, instructions |
| `docs/ai-provider-chatgpt-codex.md` | The second provider: ChatGPT through the Codex CLI |
| `src/ai/` | The AI layer: provider runner (step 1), context (step 2), composer panel (steps 3–4, `compose.rs`, a child of `app`), settings (step 5, `settings.rs`, a child of `settings_window`) |
| `locales/<id>/ai.ftl` | The AI layer's strings, one new file per language |
| `scripts/ai/` | Our scripts: `sync-upstream.sh` |
| everything else | Upstream Nimbra: change only at a marked seam |

## Building and testing

As upstream (`docs/development.md`): Rust 1.100 or newer, `scripts/gpui-patch.sh sync` once
after cloning, then `cargo build` / `cargo test`. Run the full test suite, not only the AI
tests: the point is that upstream behaviour is unchanged.
