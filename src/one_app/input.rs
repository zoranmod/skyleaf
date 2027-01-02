//! Queue document actions for the host after native pointer dispatch returns.
use super::*;
use windows::core::HSTRING;

fn screen(h: HWND, mut p: POINT) -> POINT {
    unsafe {
        let _ = ClientToScreen(h, &mut p);
    }
    p
}
pub(crate) fn landing(h: HWND, point: (i32, i32)) -> Option<usize> {
    let owner = lookup(h)?;
    if !owner.active.get() {
        return None;
    }
    let p = POINT { x: point.0, y: point.1 };
    owner
        .slot(p)
        .or_else(|| inside(owner.bounds()?, p).then_some(usize::MAX))
}
impl State {
    pub(super) fn hit(&self, head: bool, r: RECT, p: POINT) -> Option<Target> {
        let (id, area) = self
            .targets(head, r.right, r.bottom)
            .into_iter()
            .find(|(_, a)| inside(*a, p))?;
        if id == Glass && (!self.glass_allowed.get() || self.glass_floor.get() == 100) {
            return None;
        }
        if let Tab(i) = id
            && inside(self.metrics().tab_close(area), p)
            && (matches!(self.hot.get(),Some(Tab(j)|CloseTab(j)) if i==j) || self.focus.get() == Some(id))
        {
            return Some(CloseTab(i));
        }
        Some(id)
    }
    pub(super) fn set_glass(&self, value: u8) {
        if self.value.replace(value) != value {
            self.send(Command::Glass(value));
            self.invalidate()
        }
    }
    fn slide(&self, r: RECT, x: i32) {
        let pad = self.metrics().slider_inset();
        let f = (x - r.left - pad) as f32 / (r.right - r.left - pad * 2).max(1) as f32;
        self.set_glass(MIN_GLASS + (18. * f.clamp(0., 1.)).round() as u8 * 5);
    }
    pub(super) fn cancel_press(&self) {
        if self.down.take().is_none() {
            return;
        }
        self.dragging.set(false);
        if let Some(value) = self.old_glass.take() {
            self.set_glass(value);
        }
        unsafe {
            let captured = GetCapture();
            if captured == self.owner {
                let _ = ReleaseCapture();
            }
        }
        self.invalidate()
    }
    fn popup(&self, menu: HMENU, p: POINT) -> usize {
        if menu.0.is_null() || self.popup.replace(true) {
            return 0;
        }
        let selected = unsafe {
            TrackPopupMenu(
                menu,
                TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_WORKAREA,
                p.x,
                p.y,
                None,
                self.owner,
                None,
            )
        }
        .0;
        self.popup.set(false);
        if self.shown.get() {
            self.timer(HIDE, HOLD_MS);
        }
        selected.max(0) as usize
    }
    fn system(&self) {
        let Some([r, _]) = self.screen_rows() else { return };
        unsafe {
            let m = GetSystemMenu(self.owner, false);
            let op = self.popup(m, POINT { x: r.left, y: r.bottom });
            if op > 0 {
                let _ = PostMessageW(Some(self.owner), WM_SYSCOMMAND, WPARAM(op), LPARAM(0));
            }
        }
    }
    fn tab_list(&self) {
        let Some([r, _]) = self.screen_rows() else { return };
        let Some((_, button)) = self
            .targets(true, r.right - r.left, r.bottom - r.top)
            .into_iter()
            .find(|(id, _)| *id == TabList)
        else {
            return;
        };
        unsafe {
            let Ok(m) = CreatePopupMenu() else { return };
            let tabs = self.tabs.borrow().clone();
            for (i, title) in tabs.iter().enumerate() {
                let title = HSTRING::from(title.replace('&', "&&"));
                let flags = if i == self.current.get() {
                    MF_STRING | MF_CHECKED
                } else {
                    MF_STRING
                };
                let _ = AppendMenuW(m, flags, i + 1, &title);
            }
            let op = self.popup(
                m,
                POINT {
                    x: r.left + button.left,
                    y: r.bottom,
                },
            );
            let _ = DestroyMenu(m);
            if op > 0 && op <= tabs.len() && *self.tabs.borrow() == tabs {
                self.send(Command::Tab(op - 1));
            }
        }
    }
    fn context(&self, p: POINT) {
        unsafe {
            let Ok(m) = CreatePopupMenu() else { return };
            let _ = AppendMenuW(m, MF_STRING, 1, w!("Show controls\tF6"));
            let _ = AppendMenuW(m, MF_STRING, 2, w!("More\tF10"));
            let op = self.popup(m, p);
            let _ = DestroyMenu(m);
            if op == 1 {
                self.show();
                self.focus.set(Some(More));
                self.invalidate();
            }
            if op == 2 {
                self.activate(More)
            }
        }
    }
    pub(super) fn activate(&self, id: Target) {
        match id {
            Position | Title => {}
            Leaf => self.system(),
            TabList => self.tab_list(),
            Min | Max | Close => unsafe {
                let op = match id {
                    Min => SC_MINIMIZE,
                    Close => SC_CLOSE,
                    _ if IsZoomed(self.owner).as_bool() => SC_RESTORE,
                    _ => SC_MAXIMIZE,
                };
                let _ = PostMessageW(Some(self.owner), WM_SYSCOMMAND, WPARAM(op as usize), LPARAM(0));
            },
            Glass => self.set_glass(next_glass(self.value.get())),
            New => self.send(Command::New),
            Pin => self.send(Command::Pin),
            More => self.send(Command::More),
            Tab(i) => self.send(Command::Tab(i)),
            CloseTab(i) => self.send(Command::CloseTab(i)),
            Page => self.send(Command::Page),
            Fit => self.send(Command::Fit),
            Actual => self.send(Command::Actual),
            ZoomOut => self.send(Command::ZoomOut),
            ZoomIn => self.send(Command::ZoomIn),
            PhotoPrev => self.send(Command::PhotoPrev),
            PhotoNext => self.send(Command::PhotoNext),
        }
    }
    pub(super) fn wheel_tab(&self, delta: i32) {
        let n = self.tabs.borrow().len();
        if n <= 1 {
            return;
        }
        let v = self.wheel.get() + delta;
        self.wheel.set(v % 120);
        if v.abs() >= 120 {
            let index = (self.current.get() as i32 - v / 120).rem_euclid(n as i32);
            self.activate(Tab(index as usize));
        }
    }
    fn destination(&self, p: POINT) -> Option<(isize, usize)> {
        // Capture keeps the mouse on the sender. Resolve the screen point
        // again in the target so a different DPI or overflow menu is respected.
        let window = unsafe { WindowFromPoint(p) };
        let owner = lookup(window).or_else(|| lookup(unsafe { GetAncestor(window, GA_ROOT) }))?;
        if !owner.active.get() {
            return None;
        }
        Some((owner.owner.0 as isize, owner.slot(p)?))
    }
    fn slot(&self, p: POINT) -> Option<usize> {
        let bounds = self.bounds()?;
        let band = inside(bounds, p) && p.y < bounds.top + self.px(12);
        let Some([strip, _]) = self.screen_rows().filter(|r| inside(r[0], p)) else {
            return band.then_some(usize::MAX);
        };
        let a = POINT {
            x: p.x - strip.left,
            y: p.y - strip.top,
        };
        let pos = self
            .targets(true, strip.right - strip.left, strip.bottom - strip.top)
            .into_iter()
            .find_map(|(id, r)| match id {
                Tab(i) if inside(r, a) => Some(i),
                Title if inside(r, a) => Some(0),
                _ => None,
            })
            .unwrap_or(usize::MAX);
        Some(pos)
    }
    fn drop_tab(&self, from: usize, p: POINT) {
        if from >= self.tabs.borrow().len() {
            return;
        }
        let (owner, to) = self.destination(p).unwrap_or_else(|| unsafe {
            let h = GetAncestor(WindowFromPoint(p), GA_ROOT);
            if !h.is_invalid() && h != self.owner && GetPropW(h, SHEET).0 == h.0 {
                (h.0 as isize, usize::MAX)
            } else {
                (0, usize::MAX)
            }
        });
        if owner == self.owner.0 as isize && to == from {
            return;
        }
        self.send(Command::MoveTab {
            from,
            owner,
            to,
            x: p.x,
            y: p.y,
        });
    }
    /// Dragging the single document title still moves a native window. Drop
    /// its caption deliberately on a compatible strip to join another group.
    pub(super) fn moved_title(&self) {
        let Some(origin) = self.moving_title.take() else { return };
        let mut p = POINT::default();
        if unsafe { GetCursorPos(&mut p) }.is_err() || !self.far(origin, p) {
            return;
        }
        // During the native move the title itself is topmost. Look just
        // underneath, stopping at the first visible window at this point.
        unsafe {
            let mut after = None;
            while let Ok(h) = FindWindowExW(None, after, None, None) {
                after = Some(h);
                if h == self.owner || !IsWindowVisible(h).as_bool() || IsIconic(h).as_bool() {
                    continue;
                }
                let mut r = RECT::default();
                if GetWindowRect(h, &mut r).is_err() || !inside(r, p) {
                    continue;
                }
                use windows::Win32::Graphics::Dwm::*;
                let mut cloaked = 0u32;
                let _ = DwmGetWindowAttribute(h, DWMWA_CLOAKED, (&raw mut cloaked).cast(), 4);
                if cloaked != 0 || crate::mixed::parked(h) {
                    continue;
                }
                if GetPropW(h, SHEET).0 == h.0 && p.y - r.top < self.px(72) {
                    self.send(Command::MoveTab {
                        from: 0,
                        owner: h.0 as isize,
                        to: landing(h, (p.x, p.y)).unwrap_or(usize::MAX),
                        x: p.x,
                        y: p.y,
                    });
                }
                return;
            }
        }
    }
    fn far(&self, a: POINT, b: POINT) -> bool {
        (a.x - b.x).abs().max((a.y - b.y).abs()) > self.px(8)
    }
    pub(super) fn pointer(&self, head: bool, msg: u32, p: POINT, r: RECT, client: POINT) {
        if !self.shown.get() || !self.active.get() {
            return;
        }
        let h = self.owner;
        let target = self.hit(head, r, p);
        let slider = || {
            if let Some((_, area)) = self
                .targets(false, r.right, r.bottom)
                .into_iter()
                .find(|(id, _)| *id == Glass)
            {
                self.slide(area, p.x);
            }
        };
        unsafe {
            match msg {
                WM_MOUSEMOVE | WM_NCMOUSEMOVE => {
                    self.highlight(target.filter(|id| !matches!(id, Title | Position)));
                    match self.down.get() {
                        Some(Glass) => slider(),
                        Some(Tab(_)) if self.dragging.get() || self.far(self.press.get(), p) => {
                            self.dragging.set(true);
                            if let Ok(cursor) = LoadCursorW(None, IDC_SIZEALL) {
                                SetCursor(Some(cursor));
                            }
                        }
                        _ => {}
                    }
                }
                WM_RBUTTONUP => self.context(screen(h, client)),
                WM_MBUTTONUP => {
                    if let Some(Tab(i) | CloseTab(i)) = target {
                        self.activate(CloseTab(i));
                    }
                }
                WM_LBUTTONDOWN | WM_NCLBUTTONDOWN | WM_LBUTTONDBLCLK => {
                    self.focus.set(None);
                    self.press.set(p);
                    self.down.set(target);
                    if target.is_some() {
                        SetCapture(h);
                        if target == Some(Glass) {
                            self.old_glass.set(Some(self.value.get()));
                            slider()
                        }
                    }
                    self.invalidate();
                }
                WM_LBUTTONUP | WM_NCLBUTTONUP => {
                    let was = self.down.take();
                    let torn = self.dragging.replace(false);
                    self.old_glass.take();
                    if GetCapture() == h {
                        let _ = ReleaseCapture();
                    }
                    if was == Some(Glass) {
                        slider()
                    } else if let Some(Tab(i)) = was
                        && (torn || self.far(self.press.get(), p))
                    {
                        self.drop_tab(i, screen(h, client))
                    } else if let Some(id) = was
                        && Some(id) == target
                    {
                        self.activate(id)
                    }
                    self.invalidate();
                    self.timer(HIDE, HOLD_MS);
                }
                _ => {}
            }
        }
    }
}
