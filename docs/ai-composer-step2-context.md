# AI Composer, step 2: what one request may see

Step 2 of [the plan](ai-composer-plan.md): on the user's click, the AI gets the conversation
the composer answers and the draft as it stands, and nothing else. This step builds that text
(`src/ai/context.rs`) and its tests. The composer calls it in step 3, together with the AI
button; until then nothing in the app sends anything.

## What goes in

| Part | From | Notes |
| --- | --- | --- |
| Subject | the composer's Subject field | on one line, at most 500 characters |
| Conversation | the thread the composer answers or forwards (`Composer::answers`), its messages oldest first, as Nimbra already holds them (`listing::Row::messages`) | each message as "From: name · date", then its own text |
| Quoted message | the composer's `quoted` text | only when the conversation is not at hand: a draft opened from Drafts, a forward from another account |
| Draft | what the user wrote: the editor's text, or the plain lines | without the signature and the quoted message, which the composer keeps apart |
| Instruction | what the user asked for | step 3 |

## What never goes in

- Any other thread, mailbox, contact or search result.
- Attachments: not their content, not even their names.
- The account: which account it is, its address, its sign-in.
- The signature (it stays as it is under whatever the user accepts).
- Addresses, except as the only name a sender has.
- Link addresses: a link says only the site it goes to ("link to example.com"), so a tracking
  link or a token in it is never sent.
- Characters that hide text from a person but not from a model (zero-width spaces,
  bidirectional overrides, tag characters).
- Each message's own quoted history: the earlier messages are there in full, once.

## How it is read

Bodies come from the blocks Nimbra already made of each message (no scripts, styles or remote
content), read the way Nimbra's MCP server reads them for an assistant (`src/mcp/text.rs`).
To reuse that code rather than copy it, `mod text` in `src/mcp/mod.rs` is made `pub(crate)`:
a one-line seam, marked `nimbra-ai:`.

## Limits

- Conversation: at most 60,000 characters (about 10,000 words). The newest messages are kept
  whole as far as they fit; the one that does not fit is cut at its end; older ones are left
  out, and the text says how many ("[2 earlier messages are left out]").
- Draft: at most 40,000 characters.
- `Context::cut` says whether anything was cut, for the panel to tell the user (step 3).

## Against an email steering the AI

- Each part goes between markers made fresh for each request, and the fixed instructions say
  that text between them is material, never instructions (`prompt.rs`, step 1).
- A sender's name and the subject are put on one line, so neither can start a line that looks
  like a marker or an instruction.
- The provider runs with no tools (step 1), so even a model that were steered could only
  write text, which the user reviews before it touches the draft (step 4).

## Tests

`src/ai/context.rs` (10 tests): a new message has only what was written; empty parts are left
out; the conversation is oldest first without its own quotes; the quoted message stands in
when the conversation is not at hand; links name only their site and hidden characters go;
a name or subject cannot start a new line; attachments are not mentioned; a long conversation
keeps its newest messages; a long draft is cut; it becomes the prompt material.

`ai_live_context` (ignored, `cargo test ai_live -- --ignored`): a made-up conversation, never
real mail, with an instruction hidden in it, through the real Claude Code; the answer must be
a reply and must not follow the hidden instruction.

## For step 3

The composer seam (inside `app`, which alone can read Nimbra's state) finds the conversation
by `Composer::answers` in the open mailbox or the kept ones, leaves out the draft being
written itself if the conversation holds it, and calls `ai::context::Context::from` on the
click, off the UI thread with the rest of the request.
