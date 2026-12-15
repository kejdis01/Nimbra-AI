# Nimbra AI Composer — Phase 1

## Goal
Write, revise, and personalize emails **inside Nimbra**, invoking the locally installed **official Claude Code CLI** without managing API keys in Nimbra. Preserve all existing email and MCP functionality.

## Architecture
Nimbra-AI is an extension of Nimbra, not a different email client: the AI Composer is an independent layer in `src/ai/`, plugged into upstream files only at a few marked seams, with its own configuration, and off unless turned on. See [AGENTS.md](../AGENTS.md) for the principles and [ai-composer-step1-windows-cli.md](ai-composer-step1-windows-cli.md) for the seams.

## Implementation plan
1. **CLI integration (Windows first):** Detect the installed `claude` executable and check `claude --version` / authentication status. Execute non-interactive `claude -p` through Rust `std::process::Command` (or an async child process), passing the prompt via standard input. Do not shell-interpolate email contents. Capture structured output, stderr, exit status, and provide cancellation and appropriate timeouts.
2. **Secure context:** Pass only the currently opened email thread and current draft when the user explicitly clicks an AI action. Do not expose unrelated inbox messages, credentials, or attachments without affirmative selection. Do not log email text or AI responses. Be clear that selected content goes to Anthropic via Claude Code. Details: [ai-composer-step2-context.md](ai-composer-step2-context.md).
3. **Composer integration:** Add a compact **AI** action adjacent to the existing compose toolbar. The button and its panel are drawn by `src/ai/ui/`; `src/composer.rs` only calls them at a marked seam, and draws nothing extra while AI is off. Start with **Generate**, **Improve**, **Shorten**, and **Translate**; offer a freeform instruction input. Keep the email editor responsive during generation. Details: [ai-composer-step3-composer.md](ai-composer-step3-composer.md).
4. **Review before application:** Present a preview/diff with **Insert / Replace / Cancel**. Never send an email automatically. Preserve recipients, subject, reply threading, signatures, attachments, draft state, and undo semantics. Details: [ai-composer-step4-review.md](ai-composer-step4-review.md).
5. **Writing style:** Add configurable personal instructions and skills, stored in the AI layer's own folder (`ai/` in Nimbra's data folder), never in Nimbra's settings, plus presets such as warm/professional, concise, and English/Albanian. Keep the provider interface extensible for Gemini CLI and others later. Details: [ai-composer-step5-settings.md](ai-composer-step5-settings.md).
7. **ChatGPT as a second provider:** the user's own **Codex CLI**, signed in with their ChatGPT account (or their own OpenAI key), on the same interface and process runner; the user picks Claude or ChatGPT in Settings. Plan: [ai-provider-chatgpt-codex.md](ai-provider-chatgpt-codex.md).
6. **Testing:** Unit-test prompting, non-shell subprocess arguments, errors, cancellation, and privacy behavior. Build and smoke-test on Windows. Follow `docs/development.md`.

## Acceptance criteria
- From a reply or new email in Nimbra, click AI, provide instructions, and see Claude-generated email text **inside Nimbra**, without switching apps.
- Explicitly accept/reject output before it changes the draft.
- No API key is requested by Nimbra; the official Claude Code and Codex CLIs handle their own authentication.
- The same works with ChatGPT through Codex, chosen in Settings.
- No sending or inbox-wide access from the AI composer, and existing MCP settings remain unchanged.
- Clear error if Claude CLI is absent, unauthenticated, or unavailable.
- Existing composer works unchanged when AI is disabled.
- Upstream files change only at the seams listed in the step 1 plan, and a new Nimbra release merges with conflicts, if any, only there.

## Constraints / unknowns
- Check current Anthropic rules for using Claude Code CLI with the user's subscription in a third-party application; do not reuse or extract OAuth tokens. If this use is disallowed, stop and document supported alternatives.
- No runtime compile or Windows verification has yet been performed.
- This is a **feature branch**; do not modify `main` before review.
