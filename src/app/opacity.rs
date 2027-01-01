//! Temporary opacity control. Only the preview changes during a drag.
//! The reader's existing pointer watcher also dismisses this panel.
use super::*;

pub(super) struct Popup {
    until: Instant,
    hover: bool,
    pub(super) preview: Option<u8>,
}

impl Reader {
    pub(super) fn corner_opacity(&self) -> bool {
        self.pinned && self.corner_controls() && self.win.0 >= self.grip_button() * 4. + 32.
    }

    pub(super) fn pin_percent(&self) -> u8 {
        self.opacity.as_ref().and_then(|p| p.preview).unwrap_or(if self.settings.ghost {
            self.settings.pin_opacity
        } else {
            100
        })
    }

    pub(super) fn show_opacity(&mut self, cx: &mut Context<Self>) {
        if !self.pinned || self.clean_controls_blocked() {
            return;
        }
        self.opacity = Some(Popup { until: Instant::now() + Duration::from_millis(2600), hover: false, preview: None });
        self.watch_pointer(cx);
        cx.notify();
    }

    pub(super) fn close_opacity(&mut self, cx: &mut Context<Self>) {
        if let Some(p) = self.opacity.take() {
            if p.preview.is_some() {
                self.sync_pin_fade(cx);
            }
            cx.notify();
        }
    }

    // True while dragging: the preview owns the window alpha until release.
    pub(super) fn opacity_tick(&mut self, inside: bool, cx: &mut Context<Self>) -> bool {
        let Some(p) = self.opacity.as_ref() else { return false };
        if self.clean_controls_blocked() || self.menu_open() {
            self.close_opacity(cx);
        } else if p.preview.is_some() {
            // GPUI captures the native mouse on press. If Windows takes it
            // away mid-drag, no MouseUp is guaranteed. Cancel the preview.
            if unsafe { windows::Win32::UI::Input::KeyboardAndMouse::GetCapture() }.0 as isize == self.hwnd {
                return true;
            }
            self.close_opacity(cx);
        } else if (!inside || !p.hover) && Instant::now() >= p.until {
            self.close_opacity(cx);
        }
        false
    }

    fn preview_opacity(&mut self, fraction: f32, cx: &mut Context<Self>) {
        let Some(p) = self.opacity.as_mut() else { return };
        let value = crate::settings::opacity_at(fraction);
        if p.preview == Some(value) {
            return;
        }
        p.preview = Some(value);
        self.set_alpha(((u16::from(value) * 255 + 50) / 100) as u8);
        cx.notify();
    }

    fn commit_opacity(&mut self, cx: &mut Context<Self>) {
        let Some(p) = self.opacity.as_mut() else { return };
        let Some(value) = p.preview.take() else { return };
        p.until = Instant::now() + Duration::from_millis(850);
        self.settings.pin_opacity = value;
        self.settings.ghost = value < 100;
        self.sync_pin_fade(cx);
        if !self.save_settings(cx) {
            self.show_error("Couldn’t save pinned opacity.".into(), cx);
        }
        cx.notify();
    }

    pub(super) fn opacity_pill(&self, t: &Theme, cx: &mut Context<Self>) -> impl IntoElement {
        let (ww, wh) = (self.win.0, self.win.1 + self.top_h());
        let width = (ww - 16.).clamp(1., 224.);
        let (x, y) = if self.corner_controls() {
            (ww - width - 8., self.grip_button() + 22.)
        } else if self.clean {
            ((ww - width) / 2., self.grip_bottom() + 6.)
        } else {
            let fit = self.title_fit();
            let theme = if fit.theme { fit.button + 2. } else { 0. };
            (ww - 3. * fit.caption - 6. - theme - width, self.top_h() + 6.)
        };
        let left = x.max(8.);
        let y = if self.t.find.open { y + if self.grip_button_rows() > 0 { 86. } else { 52. } } else { y };
        let top = y.min((wh - 44.).max(0.));
        let bd = self.panel_glass("opacity", (left, top, width, 40.), t);
        let percent = self.pin_percent();
        let start = if width >= 144. { 38. } else { 14. };
        let run = (width - start - 58.).max(1.);
        let offset = run * (f32::from(percent) - 50.) / 50.;
        let fraction = move |x: Pixels| (f32::from(x) - left - start) / run;
        let reader = cx.entity().downgrade();
        // Keep receiving moves across the grip, toolbar and HWND edge.
        let capture = canvas(
            |_, _, _| (),
            move |_, (), window, _| {
                let moves = reader.clone();
                window.on_mouse_event(move |ev: &MouseMoveEvent, phase, _, cx| {
                    if phase != gpui::DispatchPhase::Capture {
                        return;
                    }
                    let _ = moves.update(cx, |r, cx| {
                        if r.opacity.as_ref().is_some_and(|p| p.preview.is_some()) {
                            if ev.pressed_button == Some(MouseButton::Left) {
                                r.preview_opacity(fraction(ev.position.x), cx);
                            } else {
                                r.commit_opacity(cx);
                            }
                            cx.stop_propagation();
                        }
                    });
                });
                window.on_mouse_event(move |ev: &gpui::MouseUpEvent, phase, _, cx| {
                    if ev.button != MouseButton::Left || phase != gpui::DispatchPhase::Capture {
                        return;
                    }
                    let _ = reader.update(cx, |r, cx| {
                        if r.opacity.as_ref().is_some_and(|p| p.preview.is_some()) {
                            r.preview_opacity(fraction(ev.position.x), cx);
                            r.commit_opacity(cx);
                            cx.stop_propagation();
                        }
                    });
                });
            },
        )
        .absolute()
        .inset_0();
        let rail = |width| div().absolute().left(px(start - 1.)).top(px(17.)).h(px(4.)).w(px(width)).rounded_full();
        super::glass_box(bd.as_ref(), t, theme::tokens::radius::WINDOW, self.scale)
            .absolute()
            .left(px(left))
            .top(px(top))
            .w(px(width))
            .h(px(40.))
            .id("pinned-opacity")
            .occlude()
            .cursor_pointer()
            .on_hover(cx.listener(|r, on: &bool, _, _| {
                if let Some(p) = &mut r.opacity {
                    p.hover = *on;
                }
            }))
            .on_mouse_down_out(cx.listener(|r, _, _, cx| r.close_opacity(cx)))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |r, ev: &MouseDownEvent, w, cx| {
                    w.prevent_default();
                    cx.stop_propagation();
                    r.preview_opacity(fraction(ev.position.x), cx);
                }),
            )
            .child(capture)
            .when(width >= 144., |d| {
                d.child(div().absolute().left(px(10.)).top(px(11.)).child(icon("fade", 16., t.text2)))
            })
            .child(rail(run).bg(t.control_track()))
            .child(rail(offset).bg(t.lit))
            .child(
                div()
                    .absolute()
                    .left(px(start + offset - 8.))
                    .top(px(12.))
                    .size(px(14.))
                    .rounded_full()
                    .bg(gpui::white())
                    .border_1()
                    .border_color(t.border_strong),
            )
            .child(
                div()
                    .absolute()
                    .right(px(10.))
                    .top_0()
                    .bottom_0()
                    .flex()
                    .items_center()
                    .font_family(NUM_FONT)
                    .text_size(px(12.5))
                    .text_color(t.text)
                    .child(format!("{percent}%")),
            )
    }
}
