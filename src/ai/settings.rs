//! Settings › Composing › AI (Nimbra-AI, step 5 of `docs/ai-composer-plan.md`): AI on or off,
//! which AI app writes, whether it is ready (checked on asking), the tone and language
//! presets, and the user's own instructions file.
//!
//! This file sits with the AI layer but is a child of `settings_window` (declared there, at a
//! marked seam), so it draws with that window's own rows, switches and choices. Everything it
//! changes is in the AI layer's own config (`ai/config.json`), never in Nimbra's settings. On
//! other systems it draws nothing.

use super::*;

impl SettingsWindow {
    /// The AI group, under Composing's others; `None` on other systems.
    pub(super) fn ai_section(&mut self, t: &Theme, cx: &mut Context<Self>) -> Option<AnyElement> {
        #[cfg(target_os = "windows")]
        return Some(windows::section(self, t, cx));
        #[cfg(not(target_os = "windows"))]
        {
            let _ = (t, cx);
            None
        }
    }
}

#[cfg(target_os = "windows")]
mod windows {
    use std::cell::RefCell;

    use super::*;
    use crate::ai;

    /// What the last check found, for the provider it checked.
    enum Status {
        Checking,
        Ready(ai::Ready),
        Failed(ai::AiError),
    }

    thread_local! {
        static STATUS: RefCell<Option<(&'static str, Status)>> = const { RefCell::new(None) };
    }

    fn save(change: impl FnOnce(&mut ai::Config)) {
        if let Err(error) = ai::update(change) {
            log::warn!("ai: could not save the settings: {}", error.kind());
        }
    }

    pub(super) fn section(
        window: &mut SettingsWindow,
        t: &Theme,
        cx: &mut Context<SettingsWindow>,
    ) -> AnyElement {
        let config = ai::config();
        let providers = ai::providers();
        let chosen = ai::chosen(&config).unwrap_or(providers[0]);
        let mut rows = vec![row(
            t,
            &t!("ai-settings-on"),
            &t!("ai-settings-on-detail"),
            switch(t, config.on)
                .id("ai-on")
                .on_click(cx.listener(|_, _, _, cx| {
                    save(|c| c.on = !c.on);
                    cx.notify();
                })),
        )];
        if config.on {
            let names: Vec<&str> = providers.iter().map(|p| p.name()).collect();
            let at = providers
                .iter()
                .position(|p| p.id() == chosen.id())
                .unwrap_or(0);
            rows.push(row(
                t,
                &t!("ai-settings-app"),
                &t!("ai-settings-app-detail", maker = chosen.maker()),
                window.choice_with(
                    t,
                    "ai-app",
                    &t!("ai-settings-app"),
                    &names,
                    at,
                    cx,
                    move |_, i, cx| {
                        let id = ai::providers()[i].id();
                        save(|c| c.provider = id.to_string());
                        cx.notify();
                    },
                ),
            ));
            rows.push(status_row(t, chosen, cx));
            let tones = [
                t!("ai-settings-tone-natural"),
                t!("ai-settings-tone-warm"),
                t!("ai-settings-tone-professional"),
                t!("ai-settings-tone-concise"),
            ];
            let tones: Vec<&str> = tones.iter().map(|s| s.as_ref()).collect();
            let tone_at = ai::Tone::ALL
                .iter()
                .position(|tone| *tone == config.tone)
                .unwrap_or(0);
            rows.push(row(
                t,
                &t!("ai-settings-tone"),
                "",
                window.choice_with(
                    t,
                    "ai-tone",
                    &t!("ai-settings-tone"),
                    &tones,
                    tone_at,
                    cx,
                    |_, i, cx| {
                        save(|c| c.tone = ai::Tone::ALL[i]);
                        cx.notify();
                    },
                ),
            ));
            let languages = [
                t!("ai-settings-language-same"),
                t!("ai-settings-language-english"),
                t!("ai-settings-language-albanian"),
            ];
            let languages: Vec<&str> = languages.iter().map(|s| s.as_ref()).collect();
            let language_at = ai::Language::ALL
                .iter()
                .position(|language| *language == config.language)
                .unwrap_or(0);
            rows.push(row(
                t,
                &t!("ai-settings-language"),
                "",
                window.choice_with(
                    t,
                    "ai-language",
                    &t!("ai-settings-language"),
                    &languages,
                    language_at,
                    cx,
                    |_, i, cx| {
                        save(|c| c.language = ai::Language::ALL[i]);
                        cx.notify();
                    },
                ),
            ));
            rows.push(row(
                t,
                &t!("ai-settings-instructions"),
                &t!("ai-settings-instructions-detail"),
                button(
                    t,
                    ButtonKind::Secondary,
                    &t!("ai-settings-instructions-open"),
                    None,
                )
                .id("ai-instructions")
                .press_soft()
                .on_click(|_, _, _| {
                    if let Err(error) = ai::open_instructions() {
                        log::warn!("ai: could not open the instructions: {}", error.kind());
                    }
                }),
            ));
        }
        group(t, Some(&t!("ai-settings-title")), rows)
    }

    /// Whether the chosen AI app is installed, recent enough and signed in, as last checked;
    /// checked only when the user asks.
    fn status_row(
        t: &Theme,
        provider: &'static dyn ai::Provider,
        cx: &mut Context<SettingsWindow>,
    ) -> AnyElement {
        let name = provider.name();
        let (text, checking) = STATUS.with(|status| match &*status.borrow() {
            Some((id, status)) if *id == provider.id() => match status {
                Status::Checking => (t!("ai-settings-checking", provider = name), true),
                Status::Ready(ready) => (
                    if ready.signed_in == Some(true) {
                        t!(
                            "ai-settings-ready-signed-in",
                            provider = name,
                            version = ready.version.as_str()
                        )
                    } else {
                        t!(
                            "ai-settings-ready",
                            provider = name,
                            version = ready.version.as_str()
                        )
                    },
                    false,
                ),
                Status::Failed(error) => (failure(error, name), false),
            },
            _ => (t!("ai-settings-unchecked"), false),
        });
        row(
            t,
            &t!("ai-settings-status"),
            &text,
            button(t, ButtonKind::Secondary, &t!("ai-settings-check"), None)
                .id("ai-check")
                .press_soft()
                .when(checking, |d| d.opacity(0.5))
                .on_click(cx.listener(move |_, _, _, cx| check(provider, cx))),
        )
    }

    fn check(provider: &'static dyn ai::Provider, cx: &mut Context<SettingsWindow>) {
        let busy = STATUS.with(|status| {
            matches!(&*status.borrow(), Some((id, Status::Checking)) if *id == provider.id())
        });
        if busy {
            return;
        }
        STATUS.with(|status| *status.borrow_mut() = Some((provider.id(), Status::Checking)));
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async { ai::check(&ai::Cancel::new()) })
                .await;
            let status = match result {
                Ok(ready) => Status::Ready(ready),
                Err(error) => Status::Failed(error),
            };
            STATUS.with(|cell| *cell.borrow_mut() = Some((provider.id(), status)));
            this.update(cx, |_, cx| cx.notify()).ok();
        })
        .detach();
    }

    fn failure(error: &ai::AiError, name: &str) -> SharedString {
        use ai::AiError::*;
        match error {
            NotFound => t!("ai-error-not-found", provider = name),
            NpmShim => t!("ai-error-npm-shim", provider = name),
            TooOld { .. } => t!("ai-error-too-old", provider = name),
            SignedOut => t!("ai-error-signed-out", provider = name),
            Limit => t!("ai-error-limit", provider = name),
            Offline => t!("ai-error-offline", provider = name),
            TimedOut => t!("ai-error-timed-out", provider = name),
            Cancelled | Failed { .. } => t!("ai-error-failed", provider = name),
        }
    }
}
