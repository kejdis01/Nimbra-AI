# AI Composer, step 5: Settings, presets and the user's instructions

Step 5 of [the plan](ai-composer-plan.md): AI is turned on, chosen and shaped in Settings,
and everything it keeps stays in the AI layer's own folder (`%APPDATA%\Nimbra\ai\`).

## Settings › Composing › AI

A group of its own at the bottom of Settings › Composing, rather than a tab: a tab would
change six places in `settings_window.rs` (the tab list, its labels, icons and pages), this
changes two.

| Row | What it does |
| --- | --- |
| **Write with AI** | On or off (`on`). Off: no AI button, no panel, nothing runs. Takes effect at once. |
| **AI app** | Which AI writes (`provider`), from the providers Nimbra knows: Claude Code now, ChatGPT (Codex) when its provider lands. Says who receives what is sent. |
| **Status** | Whether the app is installed, recent enough and signed in, with its version: checked only when the user presses **Check** (it runs the app). |
| **Tone** | Natural, Warm, Professional or Concise (`tone`). |
| **Language** | Same as the email, English or Albanian (`language`). |
| **Your instructions** | **Open** opens `instructions.md` in Notepad, made from a short template the first time. |

The rows after the switch show only while AI is on.

## The user's instructions

`%APPDATA%\Nimbra\ai\instructions.md`: plain text, the user's own rules, one per line, in any
language ("Sign off with Best, and my first name."). Lines starting with `#` are left out (the
template's explanation). Read when a request is sent, so a saved change applies to the next
one; at most 4,000 characters.

## In the prompt

The presets and the instructions go before the material, as the user's own words (not between
the markers that hold email text), headed "How I like my emails written (follow this unless my
instruction below says otherwise)". An instruction typed in the panel wins: Translate into
German still translates into German with Language set to Albanian.

## The config

`config.json` gains `tone` and `language`. It is now read once and kept in memory, and saved
by Settings, so the composer can ask whether AI is on at every frame without reading the disk.
A hand edit to the file takes effect at the next start.

Skills (`ai/skills/`), named in the plan, are left for later: the instructions file covers
personal style, and skills need their own design.

## Seams

`src/settings_window.rs`: `#[path = "ai/settings.rs"] mod ai_settings;` and one line in
`composing()` that adds the group, both marked `nimbra-ai:`. `src/ai/settings.rs` is a child
of `settings_window`, so it draws with that window's own rows, switch and choices; it reads
and writes only the AI config.

## Tests

- `config`: presets are read, and an unknown one falls back to the defaults; the
  instructions leave out comment lines and keep to the limit.
- `ai::style`: no preferences add nothing; presets, then the user's instructions.
- `prompt`: the preferences come before the material, outside the markers.
- Live (`ai_live`, ignored): unchanged, passing.

Checked by hand:

- [ ] The switch turns the AI button on and off in an open composer.
- [ ] Check shows the version and "signed in"; with Claude Code signed out, the message.
- [ ] Tone and Language change the answers.
- [ ] Open makes and opens `instructions.md`; a saved rule is followed.
