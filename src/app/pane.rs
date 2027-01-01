//! One pane: a document or a photo, its marks and scrollbar.

use super::*;

impl Reader {
    /// One document's area: its pages, scroll bar and size bar. The live pane also has the
    /// keyboard, the side panel, the password card and the pointer's notes; a press or wheel in
    /// the other pane makes it the live one first.
    pub(super) fn pane(&mut self, t: &Theme, pages: Vec<PaintPage>, bar: Option<Bar>, side: usize, live: bool, cx: &mut Context<Self>) -> AnyElement {
        let page_shadow = t.page_shadow;
        let clean = self.clean;
        let photo = self.t.photo.is_some();
        let photo_paint = if photo { self.photo_paint() } else { None };
        let photo_matte = with_alpha(t.bg, 1.0);
        // While the normal window shrinks, paint the continuous paper only inside its
        // animated bounds. Once settled, the pane itself supplies the paper background.
        let transition_paper = if !photo && clean && self.clean_anim.is_some() {
            self.t.layout.as_ref().map(|(_, l)| {
                let (vw, vh) = self.view_dev();
                let x = -(self.t.scroll.0.floor() as i32);
                let y = -(self.t.scroll.1.floor() as i32);
                let left = x.max(0);
                let right = (x + l.width).min(vw as i32);
                let top = (y - self.clean_padding.0).max(0);
                let bottom = (y + l.height + self.clean_padding.1).min(vh as i32);
                (left, top, right - left, bottom - top)
            })
        } else { None };
        let show_bar = self.bar_shown(side, live);
        // (night pages on a dark theme: an edge, so a dark page doesn't melt into the window)
        let page_edge = if self.settings.night && t.kind != theme::Kind::Light { t.stroke2 } else { t.page_edge };
        let scale = self.scale;
        let paper = self.paper_color();
        // text typed into a form field comes through an input handler, as for any text box
        let input = (live && self.t.form_focus.is_some()).then(|| (self.focus.clone(), cx.entity()));
        let pointer_reader = live.then(|| cx.entity().downgrade());
        let warm = if live { std::mem::take(&mut self.warm) } else { vec![] };
        let doc_view = canvas(
            |_, _, _| (),
            move |bounds: Bounds<Pixels>, (), window: &mut Window, app: &mut App| {
                if let Some(reader) = pointer_reader {
                    // Observe the whole window. The grip, page controls and thumb each have an
                    // occluding hitbox, and the pointer can leave the client during a thumb drag.
                    window.on_mouse_event(move |ev: &MouseMoveEvent, phase, w, cx| {
                        if phase == gpui::DispatchPhase::Capture {
                            let _ = reader.update(cx, |r, cx| {
                                if matches!(r.drag, Some(Drag::Thumb { .. })) || (photo && matches!(r.drag, Some(Drag::Pan { .. }))) {
                                    r.on_move(ev, w, cx);
                                    cx.stop_propagation();
                                } else if r.drag.is_none() {
                                    r.clean_pointer(ev.position.x.into(), ev.position.y.into(), cx);
                                }
                            });
                        }
                    });
                }
                if let Some((focus, entity)) = &input {
                    window.handle_input(focus, gpui::ElementInputHandler::new(bounds, entity.clone()), app);
                }
                let o = bounds.origin;
                let r = |x: f32, y: f32, w: f32, h: f32| {
                    Bounds::new(point(o.x + px(x / scale), o.y + px(y / scale)), size(px(w / scale), px(h / scale)))
                };
                // (handed to the GPU, not drawn: nothing shows through an empty mask)
                if !warm.is_empty() {
                    let (n, t0) = (warm.len(), Instant::now());
                    window.with_content_mask(Some(gpui::ContentMask { bounds: Bounds::default() }), |window| {
                        for image in warm {
                            let _ = window.paint_image(Bounds::new(o, size(px(1.), px(1.))), Corners::default(), image, 0, false);
                        }
                    });
                    trace::zoom(|| format!("tiles to the GPU ahead: {n} in {:.2} ms", t0.elapsed().as_secs_f64() * 1e3));
                }
                window.with_content_mask(Some(gpui::ContentMask { bounds }), |window| {
                    if let Some(photo) = photo_paint {
                        photo.draw(r, photo_matte, window);
                        return;
                    }
                    if let Some((x, y, w, h)) = transition_paper && w > 0 && h > 0 {
                        window.paint_quad(gpui::fill(r(x as f32, y as f32, w as f32, h as f32), paper));
                    }
                    let t0 = Instant::now();
                    for p in &pages {
                        let rect = r(p.x as f32, p.y as f32, p.w as f32, p.h as f32);
                        if !clean && page_shadow.a > 0.0 {
                            window.paint_shadows(
                                rect,
                                Corners::default(),
                                &[
                                    BoxShadow { color: with_alpha(page_shadow, page_shadow.a * 0.7), offset: point(px(0.), px(1.)), blur_radius: px(3.), spread_radius: px(0.) },
                                    BoxShadow { color: with_alpha(page_shadow, page_shadow.a * 0.5), offset: point(px(0.), px(4.)), blur_radius: px(14.), spread_radius: px(0.) },
                                ],
                            );
                        }
                        if !clean { window.paint_quad(gpui::fill(rect, paper)); }
                        for tl in p.under.iter().chain(p.tiles.iter()) {
                            let _ = window.paint_image(r(tl.x, tl.y, tl.w, tl.h), Corners::default(), tl.image.clone(), 0, false);
                        }
                        for &(x, y, w, h, kind) in &p.marks {
                            let b = r(x, y, w, h);
                            let q = match kind {
                                1 => gpui::fill(b, gpui::rgba(0xff8a0070)).border_widths(px(1.5)).border_color(gpui::rgba(0xe25c00ff)).corner_radii(px(2.5)),
                                2 => gpui::fill(b, gpui::rgba(0x0078d74a)),
                                _ => gpui::fill(b, gpui::rgba(0xffc40052)).corner_radii(px(2.5)),
                            };
                            window.paint_quad(q);
                        }
                        if !clean && page_edge.a > 0.0 {
                            window.paint_quad(gpui::outline(rect, page_edge, gpui::BorderStyle::Solid));
                        }
                    }
                    // (a long one: tiles went to the GPU as they were first drawn)
                    let took = t0.elapsed().as_secs_f64() * 1e3;
                    if took > 1.0 {
                        trace::zoom(|| format!("pages painted in {took:.2} ms"));
                    }
                });
            },
        )
        .size_full();

        let dragging_pan = matches!(self.drag, Some(Drag::Pan { .. }));
        let drop_bg = t.drop;
        // Without the gutter the thumb is over the document, including white paper in dark mode.
        // (the family's thumb: `border_strong`, `muted` under the pointer, section 6)
        let (thumb, thumb_hot) = if self.clean {
            let c = with_alpha(if paper.l > 0.5 { gpui::black() } else { gpui::white() }, 0.56);
            (c, with_alpha(c, 0.76))
        } else {
            (t.border_strong, t.text2)
        };
        let bar_hot = self.bar_hover == Some(side) || matches!(self.drag, Some(Drag::Thumb { .. }));
        // the bar's last moment after scrolling: it fades (one animation, started once)
        let bar_fade = if self.bar_near != Some(side) && !bar_hot {
            self.bar_until.map(|(_, until)| until.saturating_duration_since(Instant::now())).filter(|r| *r <= clean::BAR_FADE)
        } else {
            None
        };
        let has_doc = self.t.doc.is_some();
        let welcome = !has_doc && !photo && self.t.opening.is_none() && self.t.error.is_none() && self.t.password.is_none();
        let dock = live && clean && self.clean_dock && !self.clean_controls_blocked()
            && !self.menu_open() && self.drag.is_none() && !self.t.page_edit
            && self.clean_anim.is_none() && self.view.0 >= 258. && self.view.1 >= 144.
            && self.t.side.target == 0. && !self.t.find.open;
        let size_bar = (has_doc || photo) && (dock || !clean || (live && self.t.page_edit));
        let note_bottom = if size_bar { 64.0 } else { 20.0 };
        let turn_action = self.rotation_hint == Some(self.t.doc_id) && self.photo_save_ready();
        let saving_photo = live && photo && self.t.saving;
        let note = if saving_photo {
            Some(SharedString::from("Saving…"))
        } else {
            self.toast.clone().filter(|_| live && (self.rotation_hint.is_none() || turn_action))
        };
        let width = self.view.0;
        let single = self.split.is_none();

        div()
            .id(("pane", side))
            .relative()
            .when(photo, |d| d.bg(photo_matte))
            .when(clean && self.clean_anim.is_none() && has_doc, |d| d.bg(paper))
            .h_full()
            .when(single, |d| d.flex_1().w_full())
            .when(!single, |d| d.w(px(width)).flex_none())
            .overflow_hidden()
            // (focus lives here, not on the root: a focusable root would claim every click, title
            // bar included, and Windows could no longer move or maximize)
            .when(live, |d| {
                d.track_focus(&self.focus)
                    .key_context(if welcome { "Welcome" } else if photo { "Doc Photo" } else if self.t.form_focus.is_some() { "Form" } else { "Doc" })
                    .when(photo, |d| d.on_key_down(cx.listener(Self::on_photo_delete)))
                    .when(welcome, |d| d.on_key_down(cx.listener(Self::on_start_key)))
                    .when(!photo && !welcome, |d| d.on_key_down(cx.listener(Self::on_form_key)))
            })
            .drag_over::<ExternalPaths>(move |s, _, _, _| s.bg(drop_bg))
            .capture_any_mouse_down(cx.listener(move |this, _: &MouseDownEvent, _, cx| this.focus_pane(side, cx)))
            .on_scroll_wheel(cx.listener(move |this, ev: &ScrollWheelEvent, w, cx| {
                this.focus_pane(side, cx);
                this.on_wheel(ev, w, cx)
            }))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_doc_down))
            .on_mouse_down(MouseButton::Right, cx.listener(Self::on_doc_right))
            .when(live && !dragging_pan, |d| match (&self.drag, &self.hover) {
                (Some(Drag::Select), _) | (None, Hover::Text) => d.cursor(CursorStyle::IBeam),
                (None, Hover::Link(_)) => d.cursor(CursorStyle::PointingHand),
                (None, Hover::Field(k)) if forms_ui::is_text(*k) => d.cursor(CursorStyle::IBeam),
                (None, Hover::Field(k)) if *k != 0 => d.cursor(CursorStyle::PointingHand),
                (Some(Drag::Field { .. }), _) => d.cursor(CursorStyle::IBeam),
                _ => d,
            })
            .child(doc_view)
            .when(photo && live && self.drag.is_none() && self.menu.is_none() && !self.clean_controls_blocked(), |d| d.children(self.photo_arrows(t, cx)))
            .when_some(bar.filter(|_| has_doc && show_bar), |d, bar| {
                d.child(
                    div()
                        .id("scrollbar")
                        .occlude()
                        .group("sb")
                        .absolute()
                        .top_0()
                        .bottom_0()
                        .right_0()
                        .w(px(crate::theme::tokens::size::SCROLLBAR_WIDTH))
                        .on_hover(cx.listener(move |r, hover: &bool, _, cx| {
                            let now = if *hover { Some(side) } else { None };
                            if r.bar_hover != now && (*hover || r.bar_hover == Some(side)) {
                                r.bar_hover = now;
                                cx.notify();
                            }
                        }))
                        .on_mouse_down(MouseButton::Left, cx.listener(move |r, ev, w, cx| {
                            r.focus_pane(side, cx);
                            r.on_bar_down(ev, w, cx);
                        }))
                        // (the bar hides the window under it from the pointer: dragging the thumb
                        // straight down the bar is followed here)
                        .on_mouse_move(cx.listener(Self::on_move))
                        .on_mouse_up(MouseButton::Left, cx.listener(Self::on_up))
                        .child({
                            // 3 px, 6 under the pointer (a hover style can't change a size in
                            // GPUI: the pointer is followed instead)
                            let w = if bar_hot { 6.0 } else if self.clean { 4.0 } else { 3.0 };
                            let thumb_el = div()
                                .absolute()
                                .right(px(2.0))
                                .top(px(bar.top))
                                .h(px(bar.len))
                                .w(px(w))
                                .when(self.clean, |d| {
                                    let outline = if paper.l > 0.5 { gpui::white() } else { gpui::black() };
                                    d.border_1().border_color(with_alpha(outline, 0.56))
                                })
                                .rounded(px(crate::theme::tokens::radius::SCROLL_THUMB))
                                .bg(if bar_hot { thumb_hot } else { thumb });
                            match bar_fade {
                                Some(left) => {
                                    let from = (left.as_secs_f32() / clean::BAR_FADE.as_secs_f32()).clamp(0.0, 1.0);
                                    gpui::AnimationExt::with_animation(
                                            thumb_el,
                                            ("scroll-fade", self.bar_gen),
                                            gpui::Animation::new(left.max(Duration::from_millis(1))),
                                            move |d, p| d.opacity(from * (1.0 - p)),
                                        )
                                        .into_any_element()
                                }
                                None => thumb_el.into_any_element(),
                            }
                        }),
                )
            })
            .when(live && (has_doc || photo) && self.sidebar_pref().enabled && self.t.side.t > 0.0 && !self.flown_out() && !self.sidebar_docked(), |d| d.child(self.side_panel(t, cx)))
            .when(size_bar, |d| {
                // (the pane without the keyboard: a quieter size bar)
                d.child(
                    div()
                        .absolute()
                        .left_0()
                        .right_0()
                        .bottom(px(16.0))
                        .flex()
                        .justify_center()
                        .when(!live, |d| d.opacity(0.62))
                        .child(if dock {
                            self.clean_tools(t, cx).into_any_element()
                        } else if self.clean {
                            let pages = self.t.doc.as_ref().map_or(0, |doc| doc.pages.len());
                            self.page_editor(t, pages, cx).into_any_element()
                        } else {
                            self.size_bar(t, cx).into_any_element()
                        }),
                )
            })
            .when(welcome, |d| {
                d.child(self.empty_state(t, cx))
            })
            .children(self.photo_error(t, cx))
            .children(self.error_card(t, cx))
            .when(live, |d| d.children(self.password_card(t, cx)))
            .when_some(match &self.hover { Hover::Link(u) if live && self.drag.is_none() && self.toast.is_none() => u.clone(), _ => None }, |d, url| {
                d.child(
                    div()
                        .absolute()
                        .left(px(12.0))
                        .bottom(px(note_bottom))
                        .max_w(px((self.view.0 - 24.0).clamp(1.0, 520.0)))
                        .px(px(10.0))
                        .py(px(5.0))
                        .rounded(px(crate::theme::tokens::radius::CONTROL))
                        .bg(t.pill)
                        .border_1()
                        .border_color(t.stroke2)
                        .text_size(px(12.0))
                        .text_color(t.text2)
                        .truncate()
                        .child(url),
                )
            })
            .when_some(note, |d, text| {
                d.child(
                    div().absolute().left_0().right_0().bottom(px(note_bottom)).flex().justify_center().child(
                        div()
                            .id("toast")
                            .occlude()
                            .when(turn_action, |d| d.p(px(4.)))
                            .when(!turn_action, |d| d.px(px(12.)).py(px(8.)))
                            .rounded(px(crate::theme::tokens::radius::CARD))
                            .bg(t.pill)
                            .border_1()
                            .border_color(t.stroke2)
                            .text_size(px(13.0))
                            .text_color(t.text)
                            .shadow(vec![
                                BoxShadow { color: t.shadow2, offset: point(px(0.), px(8.)), blur_radius: px(24.), spread_radius: px(0.) },
                                BoxShadow { color: t.shadow1, offset: point(px(0.), px(1.)), blur_radius: px(3.), spread_radius: px(0.) },
                            ])
                            .when(turn_action, |d| d.child(self.rotation_button(text.clone(), t, cx)))
                            .when(!turn_action && (!self.toast_error || saving_photo), |d| {
                                d.max_w(px((self.view.0 - 16.).max(1.))).whitespace_normal().child(text.clone())
                            })
                            // (an error: wrapped, never cut; Copy puts it on the clipboard, a click
                            // anywhere else on it closes it)
                            .when(self.toast_error && !saving_photo, |d| {
                                let copy = text.clone();
                                d.max_w(px((self.view.0 - 24.0).clamp(1.0, 520.0)))
                                    .flex()
                                    .items_start()
                                    .gap(px(12.0))
                                    .cursor_pointer()
                                    .on_click(cx.listener(|r, _: &ClickEvent, _, cx| {
                                        r.toast = None;
                                        r.toast_error = false;
                                        cx.notify();
                                    }))
                                    .child(error_line(t, text.clone(), 13.0).flex_1().min_w_0())
                                    .child(
                                        div()
                                            .id("toast-copy")
                                            .flex_none()
                                            .text_color(t.accent_fg)
                                            .underline()
                                            .child("Copy")
                                            .on_click(cx.listener(move |r, _: &ClickEvent, _, cx| {
                                                cx.stop_propagation();
                                                if crate::clipboard::text(r.hwnd, &copy) {
                                                    r.show_toast("Copied".into(), cx);
                                                }
                                            })),
                                    )
                            }),
                    ),
                )
            })
            .into_any_element()
    }
}
