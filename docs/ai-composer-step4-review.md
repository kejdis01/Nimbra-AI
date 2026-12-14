# AI Composer, step 4: Insert, Replace and Undo

Step 4 of [the plan](ai-composer-plan.md): the AI's answer, shown in the panel (step 3), goes
into the draft only when the user picks it, and can always be taken back. Nothing is ever
sent.

Under the answer: **Copy**, **Insert** and **Replace**. Once one is picked, the panel says
what happened ("Added to your draft" or "Your draft was replaced") and offers **Undo**. A new
request starts over.

## Formatted messages (the editor)

- **Insert** types the answer in at the cursor (the place it was last in the message), as
  pasting without formatting does (`insertPlain`).
- **Replace** selects the message and types the answer in its place (`replacePlain`, new).
  Only the message: the signature and the quoted message are elements of their own on the
  page, and stay as they are.
- Both go through the browser's own typing (`execCommand('insertText')`), so each is one step
  of the editor's undo history: **Ctrl+Z** in the message takes it back, and the panel's
  **Undo** does the same (`undo`, new). Text typed after it is undone first, as usual.
- The page reports the change as any edit, so the draft is saved as usual.

## Plain-text messages (one field per line)

- **Insert** adds the answer after what is written, a blank line between.
- **Replace** puts the answer's lines in place of the message's (at most 400, as a draft
  loads).
- The fields have no shared undo history, so the panel keeps the lines as they were, and its
  **Undo** puts them back.

## Never touched

Recipients, subject, From, signature, quoted message, attachments, reply threading
(`Composer::reply`, `answers`), the draft's id and state: Insert and Replace change only the
message text, and the composer saves the draft as after any edit.

## Seams

- `src/editor.html`: `replacePlain` and `undo` in the page's command object, marked
  `nimbra-ai:`.
- `src/editor.rs`: `replace_plain` and `undo`, which call them, and their no-op twins on
  systems without a web view.
- `src/composer.rs`: `new_field` made `pub(super)`, so the plain-text Replace makes its line
  fields as the composer does.

## Tests

`plain_lines` (2 tests): Replace puts the answer's lines in place; Insert adds them after what
is written, a blank line between, and on its own when nothing is. The editor's typing and undo
are the browser's, checked by hand:

- [ ] Formatted reply: Insert at the cursor; Ctrl+Z takes it back.
- [ ] Formatted reply with a signature and a quote: Replace keeps both; Undo in the panel.
- [ ] Plain-text message: Insert, Replace, Undo.
- [ ] The draft is saved after each (the footer says Saved).
