//! The native error dialog has the exact OS reason. The persistent notice
//! can report only what we know after dismissal, including whether the
//! separate recovery note contains the latest edit.
use super::*;

pub(super) struct Warning {
    pub(super) height: i32,
    compact: bool,
    card: RECT,
    title: RECT,
    icon: RECT,
    status: RECT,
    body: RECT,
    retry: RECT,
    copy: RECT,
}

impl Warning {
    fn new(r: RECT, px: impl Fn(i32) -> i32) -> Self {
        let compact = r.right < px(420) || r.bottom < px(240);
        let height = px(if compact { 108 } else { 164 });
        let inset = px(if compact { 6 } else { 12 });
        let left = inset.max((r.right - px(510)) / 2);
        let card = RECT {
            left,
            top: r.bottom - height,
            right: r.right - left,
            bottom: r.bottom - inset,
        };
        let pad = px(if compact { 8 } else { 16 });
        let (x, end) = (card.left + pad, card.right - pad);
        let top = card.top + px(if compact { 5 } else { 44 });
        let title = RECT {
            left: x,
            right: end,
            top: card.top + px(8),
            bottom: top - px(4),
        };
        let icon = RECT {
            left: x,
            right: x + px(20),
            top,
            bottom: top + px(22),
        };
        let status = RECT {
            left: x + px(26),
            right: end,
            ..icon
        };
        let bottom = card.bottom - px(if compact { 7 } else { 12 });
        let copy = RECT {
            left: end - px(if compact { 116 } else { 128 }),
            right: end,
            top: bottom - px(if compact { 28 } else { 32 }),
            bottom,
        };
        let retry = RECT {
            left: copy.left - px(94),
            right: copy.left - px(8),
            ..copy
        };
        let body = RECT {
            left: status.left,
            right: end,
            top: status.bottom,
            bottom: copy.top - px(2),
        };
        Self {
            height,
            compact,
            card,
            title,
            icon,
            status,
            body,
            retry,
            copy,
        }
    }

    pub(super) fn actions(&self) -> [Button; 2] {
        [
            Button {
                id: SAVE,
                rect: self.retry,
            },
            Button {
                id: SAVE_AS,
                rect: self.copy,
            },
        ]
    }

    fn message(&self, safe: bool) -> &'static str {
        match (safe, self.compact) {
            (true, true) => "Your edits are in a separate note.",
            (true, false) => "Your edits are in a separate note. Save a copy to choose a new location.",
            (false, true) => "Try again or save a copy elsewhere.",
            (false, false) => "Skyleaf will keep trying. You can also save a copy in a different folder.",
        }
    }
}

fn paragraph(dc: HDC, mut rect: RECT, words: &str, font: HFONT, color: u32, flags: DRAW_TEXT_FORMAT) -> i32 {
    let mut units: Vec<_> = words.encode_utf16().collect();
    unsafe {
        let old = SelectObject(dc, font.into());
        SetTextColor(dc, rgb(color));
        let height = DrawTextW(dc, &mut units, &mut rect, DT_WORDBREAK | DT_NOPREFIX | flags);
        SelectObject(dc, old);
        height
    }
}

impl Note {
    pub(super) fn warning(&self, r: RECT) -> Warning {
        Warning::new(r, |v| self.px(v))
    }

    pub(super) fn draw_warning(&self, dc: HDC, r: RECT) {
        let p = self.palette();
        let card = self.warning(r);
        let safe = self.recovery.borrow().is_some() && !self.exposed.get();
        let px = |v| self.px(v);
        let heading = Font::new(px(14), 600);
        let body = Font::new(px(if card.compact { 12 } else { 13 }), 400);
        let action = Font::new(px(13), 600);
        veil(dc, card.card, px(8), p.surface, 0.92);
        outline(dc, card.card, px(8), px(1), p.border_strong, 0.72);
        if !card.compact {
            let title = Font::new(px(18), 600);
            label(dc, card.title, &self.name(), title.0, p.text, DT_LEFT);
        }
        glyph::plain(dc, card.icon, "warn", p.err_text, px(20));
        label(dc, card.status, "Not saved yet", heading.0, p.err_text, DT_LEFT);
        paragraph(dc, card.body, card.message(safe), body.0, p.text, DT_LEFT);
        let radius = px(6);
        let hovered = self.hover.get();
        if hovered == SAVE {
            highlight(dc, card.retry, radius, false, self.appearance.get());
        } else {
            outline(dc, card.retry, radius, px(1), p.border_strong, 1.);
        }
        label(dc, card.retry, "Try again", action.0, p.text, DT_CENTER);
        veil(dc, card.copy, radius, p.fill, 1.);
        if hovered == SAVE_AS {
            ring(dc, card.copy, radius, px(2), p.lit);
        }
        label(dc, card.copy, "Save a copy…", action.0, p.fill_text, DT_CENTER);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn warning_actions_and_wrapped_text_fit_above_the_resize_border() {
        let surface = Dib::new(8, 8).unwrap();
        for dpi in [96, 120, 144, 168, 192] {
            let px = |v| (dpi * v + 48) / 96;
            for (w, h) in [(260, 150), (420, 240), (536, 382), (1080, 800)] {
                let r = RECT {
                    right: px(w),
                    bottom: px(h),
                    ..RECT::default()
                };
                let card = Warning::new(r, px);
                let [retry, copy] = card.actions();
                assert_eq!([retry.id, copy.id], [SAVE, SAVE_AS]);
                assert!(retry.rect.left > card.card.left && retry.rect.right < copy.rect.left);
                assert!(copy.rect.right < card.card.right && copy.rect.bottom <= r.bottom - px(5));
                assert!(card.card.top > px(READING_MARGIN));
                let font = Font::new(px(if card.compact { 12 } else { 13 }), 400);
                for safe in [true, false] {
                    let measured = paragraph(surface.dc, card.body, card.message(safe), font.0, 0, DT_CALCRECT);
                    assert!(measured > 0 && measured <= card.body.bottom - card.body.top);
                }
            }
        }
    }
}
