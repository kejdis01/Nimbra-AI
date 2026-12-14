# AI Composer, step 3: the AI button and panel

Step 3 of [the plan](ai-composer-plan.md): the first step that shows anything. While AI is
on, the composer has an **AI** button (✦) beside the paperclip. It opens a panel over the
footer:

- **Write**: writes the reply to the conversation, or the email from what is in the field,
  starting from the draft if there is one and keeping what is written.
- **Improve**, **Shorten**: work on the draft (they need one).
- **Translate**: translates the draft into the language typed in the field (English if
  empty).
- **The field and Ask** (or Enter): only what the user typed. Text in the field is also added
  to Write, Improve and Shorten ("Also: …").
- While the AI writes: "Claude Code is writing…" and **Stop**. The composer keeps working.
- The answer, scrollable, with **Copy**. It never changes the draft by itself: Insert and
  Replace come in step 4.
- Errors (not installed, signed out, usage limit, offline, timed out…) in the panel only.
- **A notice before the first request**, once per provider: what is sent (subject, draft and
  the conversation it answers) and to whom ("Anthropic through Claude Code"). The buttons do
  nothing until it is read. Remembered in the AI layer's own config (`told`).

## Code

- `src/ai/compose.rs`: the button, the panel, its state and the request. A child of `app`
  (declared there), the only place that can read the composer and the conversation. Its
  state is its own (a thread-local), not a field of `Composer`, so upstream's struct is
  unchanged. On other systems its two functions draw nothing.
- The conversation is the one Nimbra already has in memory (open mailbox or kept ones), found
  by `Composer::answers`; nothing is fetched for the AI.
- The request runs off the UI thread (`background_executor`); a late answer, a stopped request
  or a closed composer's answer is dropped.
- `ai::request` builds the prompt from `ai::Context` (step 2); `ai::provider`, `ai::told`,
  `ai::tell` read and write the AI config.

Seams: `src/app.rs` (3 lines) and `src/composer.rs` (4 lines), marked `nimbra-ai:`.

## Translations

`locales/<id>/ai.ftl` in all 25 languages, new files only. `{ $provider }` and `{ $maker }`
are names and stay as they are. Nimbra's own tests check every language against English.

## Turning it on (until Settings › AI, step 5)

Settings › AI comes in step 5. Until then, AI is turned on by the AI layer's own file,
`%APPDATA%\Nimbra\ai\config.json`:

```json
{ "on": true }
```

Nimbra reads it when the composer first draws, so restart Nimbra after changing it.

## Tests

`instruction` (5 tests): what each action asks for, that Improve, Shorten and Translate need a
draft, that nothing is sent without something to go on, that Ask is only what was typed.
The panel itself is checked by hand (see below); the request path has its own tests in steps
1 and 2.

## Checked by hand (Windows)

- [ ] AI off (no file): no button, composer exactly as before.
- [ ] AI on: button beside the paperclip; panel opens and closes; notice shown once.
- [ ] Reply: Write gives a reply; Improve, Shorten, Translate on a draft; Ask.
- [ ] Stop during a request; close the composer during a request.
- [ ] Claude Code signed out / not installed / offline: the right message.
- [ ] Plain-text and formatted messages.
