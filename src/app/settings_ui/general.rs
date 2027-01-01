//! Windows actions stay out of the render loop. A reminder is identified by
//! the saved file's stable id, even if another note changes the list meanwhile.
use super::*;

#[derive(Default)]
pub(super) struct General {
    pub opening: bool,
    pub defaults_error: Option<String>,
    pub reminders: Option<Vec<(String, String)>>,
    pub busy: bool,
    pub reminders_error: Option<String>,
}

impl General {
    pub(super) fn entries(&self) -> &[(String, String)] {
        self.reminders.as_deref().unwrap_or_default()
    }

    // Keep focus on the same file across a refresh. Never put the destructive
    // action for a different file under a second press of Enter.
    fn replace(&mut self, next: Vec<(String, String)>, focused: &mut Option<Item>) {
        if let Some(Item::Reminder(i)) = *focused {
            let index = self.entries().get(i).and_then(|(id, _)| next.iter().position(|(k, _)| k == id));
            *focused = Some(index.map_or(Item::Reminders, Item::Reminder));
        }
        self.reminders = Some(next);
    }
}

impl SettingsWindow {
    pub(super) fn open_defaults(&mut self, cx: &mut Context<Self>) {
        if self.general.opening {
            return;
        }
        self.general.opening = true;
        self.general.defaults_error = None;
        cx.spawn(async move |this, cx| {
            let result = cx.background_executor().spawn(async { crate::defaults::open() }).await;
            let _ = this.update(cx, |s, cx| {
                s.general.opening = false;
                s.general.defaults_error = result.err();
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn toggle_reminders(&mut self, cx: &mut Context<Self>) {
        if self.general.busy {
            return;
        }
        self.general.reminders_error = None;
        if self.general.reminders.take().is_none() {
            self.general.reminders = Some(Vec::new());
            self.refresh_reminders(None, true, cx);
        }
    }

    /// Re-read on expansion, when returning from a note, and after disabling a file.
    pub(super) fn refresh_reminders(&mut self, remove: Option<usize>, reveal: bool, cx: &mut Context<Self>) {
        if self.general.reminders.is_none() || self.general.busy || self.tab != 0 {
            return;
        }
        let remove = match remove {
            Some(index) => {
                let Some((id, _)) = self.general.entries().get(index) else { return };
                Some(id.clone())
            }
            None => None,
        };
        self.general.busy = true;
        self.general.reminders_error = None;
        cx.spawn(async move |this, cx| {
            let (next, error) = cx
                .background_executor()
                .spawn(async move {
                    let error = remove.and_then(|id| crate::notes::remove_reminder(&id).err());
                    (crate::notes::reminders(), error)
                })
                .await;
            let _ = this.update(cx, |s, cx| {
                s.general.busy = false;
                s.general.reminders_error = error;
                let prior = s.focused;
                s.general.replace(next, &mut s.focused);
                if s.tab == 0 {
                    if s.general.reminders_error.is_some() || prior != s.focused {
                        if let Some(item) = s.focused.and_then(|f| card_index(0, f)) {
                            s.body.scroll_to_item(item);
                        }
                    } else if reveal && s.focused == Some(Item::Reminders) && !s.general.entries().is_empty() {
                        s.body.scroll_to_item(cards(0).len());
                    }
                    cx.notify();
                }
            });
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reminder_focus_follows_identity_or_returns_to_disclosure() {
        let mut panel = General::default();
        let mut focus = Some(Item::Reminders);
        let a = ("a".into(), "A.txt".into());
        let b = ("b".into(), "B.txt".into());
        panel.replace(vec![a.clone(), b.clone()], &mut focus);
        focus = Some(Item::Reminder(1));
        panel.replace(vec![b, a.clone()], &mut focus);
        assert_eq!(focus, Some(Item::Reminder(0)));
        panel.replace(vec![a], &mut focus);
        assert_eq!(focus, Some(Item::Reminders));
    }
}
