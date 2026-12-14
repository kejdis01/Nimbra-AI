# Nimbra-AI: the AI button in the composer and its panel (src/ai/compose.rs).
# { $provider } is the AI app on this computer ("Claude Code"); { $maker } is the company
# that runs it ("Anthropic"). Both are names: never translate them.

# The AI button's tooltip.
ai-button-tip = Write with { $provider }
# The panel's title.
ai-title = { $provider }
# The panel's buttons.
ai-write = Write
ai-improve = Improve
ai-shorten = Shorten
ai-translate = Translate
ai-ask = Ask
ai-close = Close AI
# The instruction field's placeholder.
ai-instruction-hint = What should it write? For Translate: the language
# While the AI writes.
ai-working = { $provider } is writing…
ai-stop = Stop
# Under the answer.
ai-copy = Copy
ai-copied = Copied
ai-insert = Insert
ai-insert-tip = Add it to your draft
ai-replace = Replace
ai-replace-tip = Put it in place of what you wrote. Your signature and the quoted message stay.
ai-inserted = Added to your draft. Undo takes it back.
ai-replaced = Your draft was replaced. Undo takes it back.
ai-undo = Undo
ai-cut = The conversation is long: only its latest messages were sent.
# Shown once, before the first request.
ai-notice = When you use AI, the subject, your draft and the conversation it answers are sent to { $maker } through { $provider }. Nothing is sent until you click.
ai-notice-ok = Got it
# Improve, Shorten or Translate with nothing written.
ai-need-draft = Write something first, or use Write.
# What went wrong.
ai-error-not-found = { $provider } isn't installed on this computer.
ai-error-npm-shim = { $provider } couldn't be started from its npm install. Install it with its own installer.
ai-error-too-old = This version of { $provider } is too old. Update it and try again.
ai-error-signed-out = { $provider } isn't signed in. Open it once and sign in.
ai-error-limit = You've reached your { $provider } usage limit. Try again later.
ai-error-offline = { $provider } couldn't connect. Check your internet connection.
ai-error-timed-out = { $provider } took too long to answer. Try again.
ai-error-failed = { $provider } couldn't answer. Try again.

# Settings › Composing › AI (src/ai/settings.rs). { $version } is the AI app's version.
ai-settings-title = AI
ai-settings-on = Write with AI
ai-settings-on-detail = Adds an AI button to the composer. It uses an AI app on this computer and sends nothing until you click.
ai-settings-app = AI app
ai-settings-app-detail = The app writes with your own account. What you pick in the composer is sent to { $maker }.
ai-settings-status = Status
ai-settings-unchecked = Not checked yet.
ai-settings-checking = Checking { $provider }…
ai-settings-ready = { $provider } { $version } is ready.
ai-settings-ready-signed-in = { $provider } { $version } is ready and signed in.
ai-settings-check = Check
ai-settings-tone = Tone
ai-settings-tone-natural = Natural
ai-settings-tone-warm = Warm
ai-settings-tone-professional = Professional
ai-settings-tone-concise = Concise
ai-settings-language = Language
ai-settings-language-same = Same as the email
ai-settings-language-english = English
ai-settings-language-albanian = Albanian
ai-settings-instructions = Your instructions
ai-settings-instructions-detail = Your own rules for how it writes, in a text file. Saved changes apply to the next request.
ai-settings-instructions-open = Open
