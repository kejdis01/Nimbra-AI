//! The AI panel in the composer (Nimbra-AI, step 3 of `docs/ai-composer-plan.md`): the AI
//! button beside the paperclip, and over the footer a panel with Write, Improve, Shorten,
//! Translate and the user's own instruction, what the AI is doing, and its answer.
//!
//! This file sits with the AI layer but is a child of `app` (declared there, at a marked
//! seam): only code inside `app` can read the composer and the conversation it answers. It
//! keeps its own state here, not in `Composer`, so upstream's struct is unchanged. The
//! composer calls it at two marked places: `ai_button` and `ai_panel`, which draw nothing
//! while AI is off, and nothing at all on other systems.
//!
//! Nothing is sent until a click, and then only what `ai::context` allows. The answer is
//! shown here, and changes the draft only when the user picks Insert or Replace (step 4):
//! in the formatted editor as typing does, so Ctrl+Z (or the panel's Undo) takes it back;
//! in the plain fields, Undo puts back the lines as they were. Recipients, subject,
//! signature, quoted message, attachments and reply threading are never touched.

use super::*;

impl Nimbra {
    /// The footer's AI button, beside the paperclip. `None` while AI is off.
    pub(super) fn ai_button(&self, t: &Theme, cx: &mut Context<Self>) -> Option<AnyElement> {
        #[cfg(target_os = "windows")]
        return windows::ai_button(self, t, cx);
        #[cfg(not(target_os = "windows"))]
        {
            let _ = (t, cx);
            None
        }
    }

    /// The AI panel over the footer, while it is open: laid out in the composer's `column`,
    /// with its icons' padding.
    pub(super) fn ai_panel(
        &self,
        t: &Theme,
        column: &dyn Fn(Div) -> Div,
        icons: f32,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        #[cfg(target_os = "windows")]
        return windows::panel(self, t, column, icons, cx);
        #[cfg(not(target_os = "windows"))]
        {
            let _ = (t, column, icons, cx);
            None
        }
    }
}

#[cfg(target_os = "windows")]
mod windows {
    use std::cell::{Cell, RefCell};

    use super::*;
    use crate::ai;

    /// What the user asked for.
    #[derive(Clone, Copy, PartialEq, Debug)]
    pub(super) enum Action {
        Write,
        Improve,
        Shorten,
        Translate,
        /// Only what the user typed.
        Ask,
    }

    /// The open panel. One composer is open at a time; `serial` says which.
    struct Panel {
        serial: u64,
        provider: &'static dyn ai::Provider,
        input: Entity<TextInput>,
        /// The notice (what is sent, and to whom) still has to be read.
        notice: bool,
        /// The request under way: its number and how to stop it.
        busy: Option<(u64, ai::Cancel)>,
        answer: Option<String>,
        error: Option<SharedString>,
        /// Part of the conversation was left out to keep within the limits.
        cut: bool,
        copied: bool,
        /// The answer went into the draft: how, and what Undo needs.
        applied: Option<Applied>,
        _input_events: gpui::Subscription,
    }

    /// What Insert or Replace did.
    struct Applied {
        replaced: bool,
        /// The plain fields' lines before, for Undo; `None` in the formatted editor, whose own
        /// undo takes it back.
        lines: Option<Vec<String>>,
    }

    thread_local! {
        static PANEL: RefCell<Option<Panel>> = const { RefCell::new(None) };
        /// Numbers each request, so a late answer is not taken for the next one's.
        static RUNS: Cell<u64> = const { Cell::new(0) };
    }

    /// The provider while AI is on (Settings › Composing › AI); the config is kept in memory,
    /// so this is cheap to ask on every frame.
    fn provider() -> Option<&'static dyn ai::Provider> {
        ai::provider()
    }

    fn with_panel<R>(serial: u64, f: impl FnOnce(&mut Panel) -> R) -> Option<R> {
        PANEL.with(|panel| {
            panel
                .borrow_mut()
                .as_mut()
                .filter(|p| p.serial == serial)
                .map(f)
        })
    }

    fn close() {
        if let Some(panel) = PANEL.with(|panel| panel.borrow_mut().take())
            && let Some((_, cancel)) = panel.busy
        {
            cancel.cancel();
        }
    }

    pub(super) fn ai_button(
        nimbra: &Nimbra,
        t: &Theme,
        cx: &mut Context<Nimbra>,
    ) -> Option<AnyElement> {
        let provider = provider()?;
        let serial = nimbra.compose.as_ref()?.serial;
        let open = with_panel(serial, |_| ()).is_some();
        Some(
            icon_button(t, "sparkles")
                .id("ai")
                .press(t)
                .when(open, |d| d.bg(t.selected))
                .tooltip(tip(
                    t.dark,
                    t!("ai-button-tip", provider = provider.name()),
                    "",
                ))
                .on_click(
                    cx.listener(move |this, _, window, cx| this.ai_toggle(serial, window, cx)),
                )
                .into_any_element(),
        )
    }

    impl Nimbra {
        /// Opens the panel for the composer `serial`, or closes it.
        fn ai_toggle(&mut self, serial: u64, window: &mut Window, cx: &mut Context<Self>) {
            if with_panel(serial, |_| ()).is_some() {
                close();
                cx.notify();
                return;
            }
            close();
            let Some(provider) = provider() else {
                return;
            };
            let t = self.theme();
            let input = cx.new(|cx| {
                TextInput::translated(cx, || t!("ai-instruction-hint"), t.faint, t.violet)
            });
            let events = cx.subscribe(&input, move |this, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Enter) {
                    this.ai_start(serial, Action::Ask, cx);
                }
            });
            window.focus(&input.focus_handle(cx), cx);
            let notice = !ai::told(provider);
            PANEL.with(|panel| {
                *panel.borrow_mut() = Some(Panel {
                    serial,
                    provider,
                    input,
                    notice,
                    busy: None,
                    answer: None,
                    error: None,
                    cut: false,
                    copied: false,
                    applied: None,
                    _input_events: events,
                })
            });
            cx.notify();
        }

        /// The notice was read: remembered, and the buttons work.
        fn ai_notice_read(&mut self, serial: u64, cx: &mut Context<Self>) {
            if let Some(provider) = with_panel(serial, |panel| {
                panel.notice = false;
                panel.provider
            }) {
                ai::tell(provider);
            }
            cx.notify();
        }

        /// Sends what `action` needs to the AI, off the UI thread.
        fn ai_start(&mut self, serial: u64, action: Action, cx: &mut Context<Self>) {
            let Some(composer) = self.compose.as_ref().filter(|c| c.serial == serial) else {
                return;
            };
            let Some((notice, busy, extra)) = with_panel(serial, |panel| {
                (
                    panel.notice,
                    panel.busy.is_some(),
                    panel.input.read(cx).text().trim().to_string(),
                )
            }) else {
                return;
            };
            if notice || busy {
                return;
            }
            let written = if composer.rich {
                composer.text.clone()
            } else {
                composer
                    .lines
                    .iter()
                    .map(|line| line.read(cx).text())
                    .collect::<Vec<_>>()
                    .join("\n")
            };
            let subject = composer.subject.read(cx).text();
            let messages = composer
                .answers
                .as_ref()
                .and_then(|(account, thread)| self.ai_conversation(account, thread))
                .unwrap_or_default();
            let context = ai::Context::from(&ai::Source {
                subject: &subject,
                written: &written,
                messages: &messages,
                quoted: composer.quoted.as_deref(),
            });
            let has_draft = context.draft.is_some();
            let instruction = match instruction(action, &extra, has_draft, context.thread.is_some())
            {
                Ok(Some(instruction)) => instruction,
                Ok(None) => return,
                Err(()) => {
                    with_panel(serial, |panel| {
                        panel.error = Some(t!("ai-need-draft"));
                        panel.answer = None;
                    });
                    cx.notify();
                    return;
                }
            };
            let request = ai::request(&context, &instruction);
            let run = RUNS.with(|runs| {
                runs.set(runs.get() + 1);
                runs.get()
            });
            let cancel = ai::Cancel::new();
            with_panel(serial, |panel| {
                panel.busy = Some((run, cancel.clone()));
                panel.answer = None;
                panel.error = None;
                panel.copied = false;
                panel.applied = None;
                panel.cut = context.cut;
            });
            cx.notify();
            cx.spawn(async move |this, cx| {
                let result = cx
                    .background_executor()
                    .spawn(async move { ai::run(&request, &cancel) })
                    .await;
                this.update(cx, |_, cx| {
                    with_panel(serial, |panel| {
                        if panel.busy.as_ref().map(|(n, _)| *n) != Some(run) {
                            return;
                        }
                        panel.busy = None;
                        match result {
                            Ok(reply) => panel.answer = Some(reply.text),
                            Err(error) => panel.error = message(&error, panel.provider),
                        }
                    });
                    cx.notify();
                })
                .ok();
            })
            .detach();
            // While it runs, a composer that is sent, discarded or closed stops it: the AI
            // app and all it started end (the job object), and the panel goes with it.
            cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor().timer(WATCH_EVERY).await;
                    let watch = this.update(cx, |this, _| {
                        let open = this.compose.as_ref().is_some_and(|c| c.serial == serial);
                        let running = with_panel(serial, |panel| {
                            panel.busy.as_ref().map(|(n, _)| *n) == Some(run)
                        })
                        .unwrap_or(false);
                        watching(open, running)
                    });
                    match watch {
                        Ok(Watch::Keep) => {}
                        Ok(Watch::Done) => break,
                        // The composer is gone, or the app is.
                        Ok(Watch::Stop) | Err(_) => {
                            if with_panel(serial, |_| ()).is_some() {
                                close();
                            }
                            break;
                        }
                    }
                }
            })
            .detach();
        }

        fn ai_stop(&mut self, serial: u64, cx: &mut Context<Self>) {
            with_panel(serial, |panel| {
                if let Some((_, cancel)) = panel.busy.take() {
                    cancel.cancel();
                }
            });
            cx.notify();
        }

        fn ai_copy(&mut self, serial: u64, cx: &mut Context<Self>) {
            if let Some(Some(answer)) = with_panel(serial, |panel| {
                panel.copied = true;
                panel.answer.clone()
            }) {
                cx.write_to_clipboard(gpui::ClipboardItem::new_string(answer));
            }
            cx.notify();
        }

        /// Puts the answer into the draft: at the cursor (`replace` false) or in place of
        /// what is written.
        fn ai_apply(&mut self, serial: u64, replace: bool, cx: &mut Context<Self>) {
            let Some(Some(answer)) = with_panel(serial, |panel| panel.answer.clone()) else {
                return;
            };
            let Some(composer) = self.compose.as_ref().filter(|c| c.serial == serial) else {
                return;
            };
            let editor = self
                .editor
                .clone()
                .filter(|_| composer.rich && !self.editor_failed);
            let lines = if let Some(editor) = editor {
                if replace {
                    editor.replace_plain(&answer);
                } else {
                    editor.insert_plain(&answer);
                }
                None
            } else {
                let before: Vec<String> = composer
                    .lines
                    .iter()
                    .map(|line| line.read(cx).text())
                    .collect();
                self.ai_set_lines(plain_lines(&before, &answer, replace), cx);
                Some(before)
            };
            with_panel(serial, |panel| {
                panel.applied = Some(Applied {
                    replaced: replace,
                    lines,
                })
            });
            cx.notify();
        }

        /// Takes back what Insert or Replace did.
        fn ai_undo(&mut self, serial: u64, cx: &mut Context<Self>) {
            let Some(Some(applied)) = with_panel(serial, |panel| panel.applied.take()) else {
                return;
            };
            match applied.lines {
                Some(lines) => self.ai_set_lines(lines, cx),
                None => {
                    if let Some(editor) = &self.editor {
                        editor.undo();
                    }
                }
            }
            cx.notify();
        }

        /// The plain fields hold `texts`, one per line (at most 400, as a draft loads).
        fn ai_set_lines(&mut self, texts: Vec<String>, cx: &mut Context<Self>) {
            let mut texts: Vec<String> = texts.into_iter().take(400).collect();
            if texts.is_empty() {
                texts.push(String::new());
            }
            let have = self.compose.as_ref().map_or(0, |c| c.lines.len());
            let more: Vec<_> = (have..texts.len())
                .map(|n| self.new_field(Field::Line(n), "", cx))
                .collect();
            let Some(composer) = &mut self.compose else {
                return;
            };
            for (line, subscription) in more {
                composer.lines.push(line);
                composer._subscriptions.push(subscription);
            }
            composer.lines.truncate(texts.len());
            for (line, text) in composer.lines.clone().iter().zip(texts) {
                line.update(cx, |input, cx| input.set(text, 0, cx));
            }
            self.field_changed(Field::Line(0), cx);
        }

        /// The messages of the conversation `thread` in `account`, oldest first, if Nimbra
        /// has them loaded (in the open mailbox, or one kept in memory). Nothing is fetched.
        fn ai_conversation(
            &self,
            account: &str,
            thread: &str,
        ) -> Option<Vec<nimbra_core::listing::Earlier>> {
            let shown = self.row_of(thread, account).map(|row| &self.mails[row]);
            let kept = || {
                self.cache.values().flatten().find(|m| {
                    m.id.as_deref() == Some(thread)
                        && m.account.as_deref().unwrap_or(&self.account_id) == account
                })
            };
            let mail = shown.or_else(kept)?;
            mail.loaded.then(|| mail.messages())
        }
    }

    /// What to ask the AI for `action`. `Ok(None)`: nothing to ask (an empty instruction);
    /// `Err`: the action needs a draft and there is none.
    pub(super) fn instruction(
        action: Action,
        extra: &str,
        has_draft: bool,
        has_thread: bool,
    ) -> Result<Option<String>, ()> {
        let and = |text: String| {
            if extra.is_empty() || action == Action::Translate {
                text
            } else {
                format!("{text} Also: {extra}")
            }
        };
        let needs_draft = matches!(
            action,
            Action::Improve | Action::Shorten | Action::Translate
        );
        if needs_draft && !has_draft {
            return Err(());
        }
        Ok(Some(match action {
            Action::Write => and(match (has_thread, has_draft) {
                (true, true) => "Write my reply to the conversation, starting from my draft \
                                 and keeping what I wrote."
                    .into(),
                (true, false) => "Write my reply to the conversation.".into(),
                (false, true) => "Write the email, starting from my draft and keeping what I \
                                  wrote."
                    .into(),
                (false, false) if extra.is_empty() => return Ok(None),
                (false, false) => "Write the email.".into(),
            }),
            Action::Improve => and(
                "Improve my draft: clearer, more natural and well organized, with the same \
                 meaning, tone and language. Answer with the whole improved email."
                    .into(),
            ),
            Action::Shorten => and(
                "Make my draft shorter and more direct, keeping everything that matters. \
                 Answer with the whole shortened email."
                    .into(),
            ),
            Action::Translate => {
                let into = if extra.is_empty() { "English" } else { extra };
                format!(
                    "Translate my draft into {into}. Keep its meaning, tone and layout. Answer \
                     with the whole translated email."
                )
            }
            Action::Ask if extra.is_empty() => return Ok(None),
            Action::Ask => extra.to_string(),
        }))
    }

    /// The plain fields' lines once `answer` is in: in place of `before`, or after what is
    /// written there, a blank line between.
    pub(super) fn plain_lines(before: &[String], answer: &str, replace: bool) -> Vec<String> {
        let answer = answer.trim_end().lines().map(str::to_string);
        if replace {
            return answer.collect();
        }
        let mut lines: Vec<String> = before.to_vec();
        while lines.last().is_some_and(|line| line.trim().is_empty()) {
            lines.pop();
        }
        if !lines.is_empty() {
            lines.push(String::new());
        }
        lines.extend(answer);
        lines
    }

    /// How often a running request looks whether its composer is still open.
    const WATCH_EVERY: std::time::Duration = std::time::Duration::from_millis(250);

    /// What the watch over a running request does next.
    #[derive(Debug, PartialEq)]
    pub(super) enum Watch {
        /// The composer is open and the request runs: look again.
        Keep,
        /// The request ended (answered, failed, stopped or replaced): nothing to watch.
        Done,
        /// The composer is gone while the request runs: stop it.
        Stop,
    }

    pub(super) fn watching(composer_open: bool, running: bool) -> Watch {
        match (composer_open, running) {
            (_, false) => Watch::Done,
            (true, true) => Watch::Keep,
            (false, true) => Watch::Stop,
        }
    }

    /// What to tell the user about `error`; `None` when they stopped it themselves.
    fn message(error: &ai::AiError, provider: &dyn ai::Provider) -> Option<SharedString> {
        use ai::AiError::*;
        let p = provider.name();
        Some(match error {
            NotFound => t!("ai-error-not-found", provider = p),
            NpmShim => t!("ai-error-npm-shim", provider = p),
            TooOld { .. } => t!("ai-error-too-old", provider = p),
            SignedOut => t!("ai-error-signed-out", provider = p),
            Limit => t!("ai-error-limit", provider = p),
            Offline => t!("ai-error-offline", provider = p),
            TimedOut => t!("ai-error-timed-out", provider = p),
            Cancelled => return None,
            Failed { .. } => t!("ai-error-failed", provider = p),
        })
    }

    pub(super) fn panel(
        nimbra: &Nimbra,
        t: &Theme,
        column: &dyn Fn(Div) -> Div,
        icons: f32,
        cx: &mut Context<Nimbra>,
    ) -> Option<AnyElement> {
        let serial = nimbra.compose.as_ref()?.serial;
        // Turned off in Settings while it was open.
        provider()?;
        let (provider, input, notice, busy, answer, error, cut, copied, applied) =
            with_panel(serial, |p| {
                (
                    p.provider,
                    p.input.clone(),
                    p.notice,
                    p.busy.is_some(),
                    p.answer.clone(),
                    p.error.clone(),
                    p.cut,
                    p.copied,
                    p.applied.as_ref().map(|a| a.replaced),
                )
            })?;
        let name = provider.name();
        let action = |label: SharedString, id: &'static str, action: Action| {
            button(t, ButtonKind::Secondary, &label, None)
                .id(id)
                .press_soft()
                .when(notice || busy, |d| d.opacity(0.5))
                .on_click(cx.listener(move |this, _, _, cx| this.ai_start(serial, action, cx)))
        };
        let header = div()
            .flex()
            .items_center()
            .flex_wrap()
            .gap(dp(8.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(dp(6.))
                    .text_color(t.text3)
                    .child(icon("sparkles", 14., t.violet))
                    .child(t!("ai-title", provider = name)),
            )
            .child(action(t!("ai-write"), "ai-write", Action::Write))
            .child(action(t!("ai-improve"), "ai-improve", Action::Improve))
            .child(action(t!("ai-shorten"), "ai-shorten", Action::Shorten))
            .child(action(
                t!("ai-translate"),
                "ai-translate",
                Action::Translate,
            ))
            .child(div().flex_1())
            .child(
                icon_button(t, "x")
                    .id("ai-close")
                    .press(t)
                    .tooltip(tip(t.dark, t!("ai-close"), ""))
                    .on_click(
                        cx.listener(move |this, _, window, cx| this.ai_toggle(serial, window, cx)),
                    ),
            );
        let field = div()
            .flex()
            .items_center()
            .gap(dp(8.))
            .child(
                div()
                    .flex_1()
                    .min_w(dp(0.))
                    .px(dp(10.))
                    .py(dp(6.))
                    .rounded(dp(8.))
                    .border_1()
                    .border_color(t.border)
                    .child(input),
            )
            .child(action(t!("ai-ask"), "ai-ask", Action::Ask));
        let content = div()
            .flex()
            .flex_col()
            .gap(dp(10.))
            .child(header)
            .when(notice, |d| {
                d.child(crate::ui::warning_callout(
                    t,
                    &t!("ai-notice", provider = name, maker = provider.maker()),
                    Some(
                        button(t, ButtonKind::Primary, &t!("ai-notice-ok"), None)
                            .id("ai-notice-ok")
                            .press_soft()
                            .on_click(
                                cx.listener(move |this, _, _, cx| this.ai_notice_read(serial, cx)),
                            )
                            .into_any_element(),
                    ),
                ))
            })
            .child(field)
            .when(busy, |d| {
                d.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(dp(8.))
                        .child(
                            div()
                                .flex_1()
                                .text_color(t.text3)
                                .child(t!("ai-working", provider = name)),
                        )
                        .child(
                            button(t, ButtonKind::Ghost, &t!("ai-stop"), None)
                                .id("ai-stop")
                                .press_soft()
                                .on_click(
                                    cx.listener(move |this, _, _, cx| this.ai_stop(serial, cx)),
                                ),
                        ),
                )
            })
            .when_some(error, |d, error| {
                d.child(crate::ui::error_callout(t, &error, None))
            })
            .when_some(answer, |d, answer| {
                d.child(
                    div()
                        .id("ai-answer")
                        .max_h(dp(220.))
                        .overflow_y_scroll()
                        .p(dp(10.))
                        .rounded(dp(8.))
                        .bg(t.raised)
                        .border_1()
                        .border_color(t.border)
                        .text_color(t.text)
                        .child(answer),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(dp(8.))
                        .child(div().flex_1().text_color(t.text3).child(match applied {
                            Some(true) => t!("ai-replaced"),
                            Some(false) => t!("ai-inserted"),
                            None if cut => t!("ai-cut"),
                            None => SharedString::default(),
                        }))
                        .child(
                            button(
                                t,
                                ButtonKind::Secondary,
                                &if copied {
                                    t!("ai-copied")
                                } else {
                                    t!("ai-copy")
                                },
                                None,
                            )
                            .id("ai-copy")
                            .press_soft()
                            .on_click(cx.listener(move |this, _, _, cx| this.ai_copy(serial, cx))),
                        )
                        .when(applied.is_some(), |d| {
                            d.child(
                                button(t, ButtonKind::Secondary, &t!("ai-undo"), None)
                                    .id("ai-undo")
                                    .press_soft()
                                    .on_click(
                                        cx.listener(move |this, _, _, cx| this.ai_undo(serial, cx)),
                                    ),
                            )
                        })
                        .when(applied.is_none(), |d| {
                            d.child(
                                button(t, ButtonKind::Secondary, &t!("ai-insert"), None)
                                    .id("ai-insert")
                                    .press_soft()
                                    .tooltip(tip(t.dark, t!("ai-insert-tip"), ""))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.ai_apply(serial, false, cx)
                                    })),
                            )
                            .child(
                                button(t, ButtonKind::Primary, &t!("ai-replace"), None)
                                    .id("ai-replace")
                                    .press_soft()
                                    .tooltip(tip(t.dark, t!("ai-replace-tip"), ""))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.ai_apply(serial, true, cx)
                                    })),
                            )
                        }),
                )
            });
        Some(
            div()
                .flex()
                .justify_center()
                .border_t_1()
                .border_color(t.border)
                .child(column(div()).px(dp(icons)).py(dp(12.)).child(content))
                .into_any_element(),
        )
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn improving_shortening_or_translating_needs_a_draft() {
            for action in [Action::Improve, Action::Shorten, Action::Translate] {
                assert_eq!(instruction(action, "", false, true), Err(()));
            }
        }

        #[test]
        fn nothing_is_asked_without_something_to_go_on() {
            assert_eq!(instruction(Action::Ask, "", true, true), Ok(None));
            assert_eq!(instruction(Action::Write, "", false, false), Ok(None));
        }

        #[test]
        fn write_answers_the_conversation_and_keeps_the_draft() {
            let reply = instruction(Action::Write, "", false, true)
                .unwrap()
                .unwrap();
            assert!(reply.contains("reply to the conversation"));
            let kept = instruction(Action::Write, "say yes", true, false)
                .unwrap()
                .unwrap();
            assert!(kept.contains("starting from my draft") && kept.ends_with("Also: say yes"));
        }

        #[test]
        fn translate_takes_the_language_from_the_field() {
            let albanian = instruction(Action::Translate, "Albanian", true, false)
                .unwrap()
                .unwrap();
            assert!(albanian.starts_with("Translate my draft into Albanian."));
            let english = instruction(Action::Translate, "", true, false)
                .unwrap()
                .unwrap();
            assert!(english.starts_with("Translate my draft into English."));
        }

        fn strings(lines: &[&str]) -> Vec<String> {
            lines.iter().map(|l| l.to_string()).collect()
        }

        #[test]
        fn replace_puts_the_answer_in_place_of_the_lines() {
            assert_eq!(
                plain_lines(&strings(&["Hi", "old"]), "Dear Ana,\n\nYes.\n", true),
                strings(&["Dear Ana,", "", "Yes."])
            );
        }

        #[test]
        fn insert_adds_it_after_what_is_written_with_a_blank_line() {
            assert_eq!(
                plain_lines(&strings(&["Hi Ana,", "", ""]), "Yes, Friday.", false),
                strings(&["Hi Ana,", "", "Yes, Friday."])
            );
            assert_eq!(
                plain_lines(&strings(&[""]), "Yes, Friday.", false),
                strings(&["Yes, Friday."])
            );
        }

        #[test]
        fn a_closed_composer_stops_its_request() {
            assert_eq!(watching(false, true), Watch::Stop);
            assert_eq!(watching(true, true), Watch::Keep);
            assert_eq!(watching(true, false), Watch::Done);
            assert_eq!(watching(false, false), Watch::Done);
        }

        #[test]
        fn ask_is_only_what_was_typed() {
            assert_eq!(
                instruction(Action::Ask, "Make it sound like me", false, false),
                Ok(Some("Make it sound like me".into()))
            );
        }
    }
}
