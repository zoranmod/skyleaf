"""Regression test for native movement and in-window controls.

From the checkout on Windows with Pillow, after cargo build --release:
    python -B tools/test_sheet.py

Opens Settings and copies of three repository fixtures on a non-input desktop. No desktop
switch, owner-file enumeration, application setting or real keyboard input.
"""
from ctypes import wintypes as W
import ctypes as C
import os
from pathlib import Path
import secrets
import shutil
import subprocess
import sys
import threading
import time
from PIL import Image

if not __debug__ or os.name != 'nt':
    raise SystemExit('Use standard CPython on Windows, without -O.')
sys.stdout.reconfigure(encoding='utf-8')

repo = Path(__file__).resolve().parents[1]
qa = repo / 'target'
exe = qa / 'release' / 'skyleaf.exe'
assert exe.resolve(strict=True) == exe
assert (exe.parent / 'pdfium.dll').is_file(), 'Place the project PDFium DLL beside the test build.'
examples = repo / 'tools/test-sheet'
fixtures = {
    'pdf': examples / 'guide.pdf',
    'photo': examples / 'photo.jpg',
    'note': examples / 'route.txt',
}
nonce=secrets.token_hex(8)
root=qa/('synthetic-'+nonce)
root.mkdir()
print(root.name,flush=True)
profile = root / 'profile'
(profile / 'Skyleaf').mkdir(parents=True)
(profile / 'Skyleaf/settings.txt').write_text('theme=light\nupdates=0\nrecent=0\n', encoding='utf-8')
tmp = root / 'temp'
tmp.mkdir()
os.environ.update(APPDATA=str(profile), LOCALAPPDATA=str(profile), TEMP=str(tmp),
                  TMP=str(tmp), SKYLEAF_NEW_WINDOW='1', SKYLEAF_IPC='NoteQA' + nonce)
for key in ('SKYLEAF_BENCH', 'SKYLEAF_UPDATE_FEED', 'SKYLEAF_TEST_TRAY'):
    os.environ.pop(key, None)
os.environ.update(SKYLEAF_NO_TRAY="1")
u, k, g = (C.WinDLL(d, use_last_error=True) for d in ('user32', 'kernel32', 'gdi32'))
P, S, D, I, B, R, WP, LP = C.c_void_p, W.LPCWSTR, W.DWORD, C.c_int, W.BOOL, C.byref, C.c_size_t, C.c_ssize_t

def bind(lib, name, result, *args):
    f = getattr(lib, name)
    f.argtypes, f.restype = args, result
    return f

class SI(C.Structure):
    _fields_ = [('size', D), ('reserved', S), ('desktop', S), ('title', S),
                ('fields', D * 8), ('show', W.WORD), ('cb', W.WORD),
                ('reserved2', P), ('stdin', P), ('stdout', P), ('stderr', P)]

class PI(C.Structure):
    _fields_ = [('process', P), ('thread', P), ('pid', D), ('tid', D)]

assert C.sizeof(SI) == 104
cbtype = C.WINFUNCTYPE(B, P, LP)
enum = bind(u, 'EnumDesktopWindows', B, P, cbtype, LP)
enum_child = bind(u, 'EnumChildWindows', B, P, cbtype, LP)
getclass = bind(u, 'GetClassNameW', I, P, W.LPWSTR, I)
getpid = bind(u, 'GetWindowThreadProcessId', D, P, P)
visible = bind(u, 'IsWindowVisible', B, P)
send = bind(u, 'SendMessageTimeoutW', LP, P, I, WP, LP, I, I, P)
post = bind(u, 'PostMessageW', B, P, I, WP, LP)
bounds = bind(u, 'GetWindowRect', B, P, P)
spawn = bind(k, 'CreateProcessW', B, S, W.LPWSTR, P, P, B, D, P, S, P, P)
wait = bind(k, 'WaitForSingleObject', D, P, D)
close = bind(k, 'CloseHandle', B, P)
query = bind(k, 'QueryFullProcessImageNameW', B, P, D, W.LPWSTR, P)
kill = bind(k, 'TerminateProcess', B, P, I)
switch_thread = bind(u, 'SetThreadDesktop', B, P)
bind(u, 'SetProcessDpiAwarenessContext', B, P)(P(-4))
orig = bind(u, 'GetThreadDesktop', P, D)(k.GetCurrentThreadId())
name = 'SkyleafNoteTest' + nonce
desk = bind(u, 'CreateDesktopW', P, S, S, P, D, D, P)(name, None, None, 0, 0xF01FF, None)
assert orig and desk and desk != orig and switch_thread(desk), C.get_last_error()
si = SI()
si.size, si.desktop = C.sizeof(si), name
import msvcrt
out=(root/'out').open('wb')
os.set_handle_inheritable(msvcrt.get_osfhandle(out.fileno()),True)
si.fields[7]=0x100
si.stderr=si.stdout=msvcrt.get_osfhandle(out.fileno())
children = []

def pid(h):
    value = D()
    getpid(h, R(value))
    return value.value

def owned(pi):
    if wait(pi.process, 0) != 258:
        return False
    buf = C.create_unicode_buffer(32768)
    n = D(len(buf))
    return query(pi.process, 0, buf, R(n)) and Path(buf.value) == exe

def guard(h):
    n = pid(h)
    assert any(pi.pid == n and owned(pi) for pi in children), 'PID or process path mismatch'

def windows(pi, parent=None):
    found = {}
    @cbtype
    def callback(h, _):
        if pid(h) == pi.pid and visible(h):
            buf = C.create_unicode_buffer(256)
            getclass(h, buf, len(buf))
            found[h] = buf.value
        return True
    if parent:
        guard(parent)
        enum_child(parent, callback, 0)
    else:
        enum(desk, callback, 0)
    return found

def msg(h, num, w=0, l=0):
    guard(h)
    result = WP()
    assert send(h, num, w, l, 0x22, 3000, R(result)), (hex(num), C.get_last_error())
    return result.value

def text(h):
    buf = C.create_unicode_buffer(16384)
    msg(h, 13, len(buf), C.addressof(buf))
    return buf.value.replace('\r\n', '\n').replace('\r', '\n')

def pr(*args):
    print(*args, flush=True)


def clean_close(pi, h):
    guard(h)
    assert post(h, 16, 0, 0)
    if wait(pi.process,5000)!=0:
        pr('slow exit',windows(pi));assert wait(pi.process,7000)==0

def watchdog():
    # The only handles eligible for termination were returned by our own CreateProcessW.
    for pi in list(children):
        if owned(pi):
            kill(pi.process, 1)

timer = threading.Timer(275, watchdog)
timer.daemon = True
timer.start()

def body(pi,h):
    return next(x for x,c in windows(pi,h).items() if c.upper()=='RICHEDIT50W')
def rect(h):
    guard(h);r=W.RECT();assert bounds(h,R(r));return r.left,r.top,r.right-r.left,r.bottom-r.top
def key(h,k):
    guard(h);assert post(h,0x100,k,1);assert post(h,0x101,k,0xc0000001);time.sleep(.12)
def capture(h, label):
    guard(h)

    r = W.RECT()
    assert bind(u, 'GetClientRect',B,P,P)(h, R(r))
    width, height = r.right - r.left, r.bottom - r.top
    assert 20 < width < 8000 and 15 < height < 6000
    dc = bind(u, 'GetWindowDC', P, P)(h)
    mem = bind(g, 'CreateCompatibleDC', P, P)(dc)
    assert dc and mem
    head = (I * 10)(40, width, -height, 0x200001, 0, 0, 0, 0, 0, 0)
    ptr = P()
    bitmap = bind(g, 'CreateDIBSection', P, P, P, D, P, P, D)(dc, R(head), 0, R(ptr), None, 0)
    assert bitmap and ptr
    select = bind(g, 'SelectObject', P, P, P)
    old = select(mem, bitmap)
    try:
        for flags in ((1,3) if label=='note' else (3,1)):
            if not bind(u, 'PrintWindow', B, P, P, D)(h, mem, flags):
                continue
            g.GdiFlush()
            im = Image.frombytes('RGBA', (width, height), C.string_at(ptr, width*height*4), 'raw', 'BGRA')
            if any(a != b for a, b in im.getextrema()):
                return im
        print('WARNING: PrintWindow unavailable for', label, flush=True)
    finally:
        select(mem, old)
        bind(g, 'DeleteObject', B, P)(bitmap)
        bind(g, 'DeleteDC', B, P)(mem)
        bind(u, 'ReleaseDC', I, P, P)(h, dc)



def launch(kind, theme, prefix=""):
    folder = root / (prefix + kind + '-' + theme)
    cfg = folder / 'Skyleaf'
    cfg.mkdir(parents=True)
    src = None if kind == "settings" else folder / fixtures[kind].name
    if kind == "note":
        # Keep the insertion point above the viewport. F6 transfers keyboard
        # focus, so a blinking caret would otherwise differ legitimately.
        text_sample = fixtures[kind].read_text("utf-8-sig")
        src.write_bytes(((text_sample + "\n\n") * 8).encode("utf8"))
    elif src:
        shutil.copyfile(fixtures[kind], src)
    (cfg/'settings.txt').write_text(f'updates=0\nrecent=0\ntheme={theme}\ndefault_zoom=width\n',encoding='utf8')
    os.environ.update(APPDATA=str(folder),LOCALAPPDATA=str(folder))
    pi=PI()
    line=C.create_unicode_buffer(subprocess.list2cmdline([str(exe),str(src) if src else "--settings"]))
    t=time.perf_counter()
    assert spawn(str(exe),line,None,None,True,0,None,str(folder),R(si),R(pi))
    children.append(pi)
    h=None
    while time.perf_counter()-t<12 and owned(pi):
        h=next((x for x,c in windows(pi).items() if 'Skyleaf' in text(x) and rect(x)[2]>220 and c!='#32770' and 'Rail' not in c),None)
        if h:break
        time.sleep(.002)
    if h is None:raise RuntimeError(('no window',windows(pi)))
    return pi,h

def move(h,x,y,w,hgt):
    guard(h);assert bind(u,'SetWindowPos',B,P,P,I,I,I,I,I)(h,None,x,y,w,hgt,0x14)
def client(h):
    guard(h);p=W.POINT();r=W.RECT()
    assert bind(u,'ClientToScreen',B,P,P)(h,R(p)) and bind(u,'GetClientRect',B,P,P)(h,R(r))
    return p.x,p.y,r.right,r.bottom
def sizeclient(h,width=900,height=650,x=410,y=220):
    a,b,c,d=rect(h);i,j,w,t=client(h)
    move(h,x+a-i,y+b-j,width+c-w,height+d-t)
    time.sleep(.53)
def rows(pi):
    return sorted([x for x,c in windows(pi).items() if c=='SkyleafRail'],key=lambda x:rect(x)[1])

def compare(before, after, kind):
    from PIL import ImageChops
    # Two GPU draws can round an interpolated JPEG sample one colour
    # level apart. Never translate or rescale either image.
    assert before.size == after.size
    diff = ImageChops.difference(before.convert("RGB"), after.convert("RGB"))
    peak = max(top for _, top in diff.getextrema())
    assert peak <= int(kind == "photo"), (kind, diff.getbbox(), peak)
    return peak


def px(h, n):
    return (bind(u, "GetDpiForWindow", D, P)(h) * n + 48) // 96


def point(x, y):
    return (x & 65535) | ((y & 65535) << 16)


def hit(h, x, y, expected, label):
    left, top, width, height = client(h)
    assert 0 <= x < width and 0 <= y < height
    got = msg(h, 0x84, 0, point(left + x, top + y))  # WM_NCHITTEST uses screen coordinates
    assert got == expected, (label, rect(h), (x, y), 'got', got, 'expected', expected)
    if expected != 1:
        # Windows asks the innermost child first. Unless each of them steps aside
        # (HTTRANSPARENT), a real press never reaches the frame and nothing moves.
        pi = next(x for x in children if x.pid == pid(h))
        for child in windows(pi, h):
            a, b, c, d = rect(child)
            if a <= left + x < a + c and b <= top + y < b + d:
                inner = msg(child, 0x84, 0, point(left + x, top + y)) & 0xffffffff
                assert inner == 0xffffffff, (label, 'a child keeps the press', hex(child), inner)


def probe(pi, h, kind, shown):
    guard(h)
    assert not rows(pi), 'The controls must never own another window.'
    _, _, w, d = client(h)
    p = lambda n: px(h, n)
    def at(x, y, code, label):
        hit(h, x, y, code, (kind, shown, label))
    # Test the client edge, not the invisible DWM surround.
    for x, y, code in [(1, d//2, 10), (w-2, d//2, 11), (w//2, 1, 12),
                       (1, 1, 13), (w-2, 1, 14), (w//2, d-2, 15),
                       (1, d-2, 16), (w-2, d-2, 17)]:
        at(x, y, code, 'resize')
    if kind == 'settings':
        # A second GPUI root is a regression, even if it sits behind Settings.
        assert [a for a in windows(pi) if rect(a)[2] > 220] == [h], windows(pi)
        at(p(33), p(36), 2, 'logo')
        at(w//2, p(18), 2, 'header')
        at(p(9), d//2, 2, 'empty margin')
        at(w//2, d-p(10), 2, 'empty foot')
        at(w-p(25), p(24), 1, 'close')
        return
    at(w//3, p(21), 2, 'title')
    at(w-p(145), p(21), 2, 'gap before More')
    at(w-p(124), p(21), 1 if shown else 2, 'More')
    at(w-p(59), p(21), 9 if shown else 2, 'Maximize')
    at(w-p(25), p(21), 1 if shown else 2, 'Close')
    at(w//2, d//2, 1, 'text or picture')
    at(p(12), d//2, 2 if kind == 'note' else 1, 'left margin')
    if kind == 'note':
        at(w-p(13), p(38), 2, 'right margin')
        at(w-p(10), d//2, 1, 'scroll track')
        at(w//2-p(72), d-p(21), 1, 'pin or text')
        at(p(29), p(48), 1, 'first visible text')
        left, top, width, height = client(h)
        x, y, editor_w, editor_h = rect(body(pi,h))
        assert (x-left, y-top) == (p(14), p(14))
        assert (width-editor_w, height-editor_h) == (2*p(14), 2*p(14))


def snap_step(h, x, y, w, d, edge=0):
    # Proposed and returned positions are the visible client. Windows uses
    # outer rectangles, including GPUI's invisible, asymmetric DWM borders.
    a, b, c, e = rect(h)
    left, top, width, height = client(h)
    dx, dy = a-left, b-top
    r = W.RECT(x+dx, y+dy, x+dx+w+c-width, y+dy+d+e-height)
    msg(h, 0x214 if edge else 0x216, edge, C.addressof(r))
    move(h, r.left, r.top, r.right-r.left, r.bottom-r.top)
    return client(h)


def snap_work(h):
    guard(h)
    class Monitor(C.Structure):
        _fields_ = [('cb', D), ('screen', W.RECT), ('work', W.RECT), ('flags', D)]
    info = Monitor(C.sizeof(Monitor))
    monitor = bind(u, 'MonitorFromWindow', P, P, D)(h, 2)
    assert bind(u, 'GetMonitorInfoW', B, P, P)(monitor, R(info))
    return info.work


def snap_corners(h, kind):
    area = snap_work(h)
    x, y, w, d = client(h)
    inset = px(h, 6)
    msg(h, 0x231)
    try:
        for left, dx in ((area.left, inset), (area.right-w, -inset)):
            for top, dy in ((area.top, inset), (area.bottom-d, -inset)):
                got = snap_step(h, left+dx, top+dy, w, d)
                assert got == (left, top, w, d), (kind, 'work corner', got, left, top)
    finally:
        msg(h, 0x232)
        sizeclient(h, w, d, x, y)
    pr(kind, 'all four work corners')


def snap_pair(record=None):
    fixed, a = launch('note', 'light', 'snap-')
    moving, b = launch('note', 'dark', 'snap-')
    time.sleep(.7)
    area = snap_work(a)
    p = lambda n: px(a, n)
    w, d = max(p(305), min(p(390), (area.right-area.left)//2-p(85))), p(310)
    x = max(area.left+p(22), (area.left+area.right)//2-w)
    y = area.top+p(36)
    sizeclient(a, w, d, x, y)
    sizeclient(b, w, d-p(64), x+w+p(64), y)
    for gesture, edge in [('move', 0), ('height', 6)]:
        msg(b, 0x231)
        try:
            for n in (64, 52, 42, 34, 26, 21, 17, 15, 13, 12, 10, 7, 4, 0, -5):
                gap = p(n)
                expected = 0 if abs(gap) <= p(12) else gap
                if edge:
                    got = snap_step(b, x+w, y, w, d-gap, edge)
                    want = (x+w, y, w, d-expected)
                else:
                    got = snap_step(b, x+w+gap, y, w, d-p(64))
                    want = (x+w+expected, y, w, d-p(64))
                assert got == want, (gesture, gap, got, want)
                assert client(a) == (x, y, w, d)
                if record:
                    record(a, b, gesture, gap)
        finally:
            msg(b, 0x232)
    msg(b, 0x231)
    try:
        assert snap_step(b, x+w+p(13), y, w, d) == (x+w+p(13), y, w, d)
    finally:
        msg(b, 0x232)
    sizeclient(b, w-p(25), d, x, y+d)
    msg(b, 0x231)
    try:
        assert snap_step(b, x, y+d, w-p(8), d, 2) == (x, y+d, w, d)
    finally:
        msg(b, 0x232)
        clean_close(moving, b)
        clean_close(fixed, a)
    pr('two notes: exact side, bottom, release and stacked width')


def drag(h, kind, resizing=False):
    # Ask Windows which gesture would actually start here before replaying it.
    # Use the same WM_(ENTER/EXIT)SIZEMOVE and in/out RECT as the native loop.
    # Don't start a modal loop or move the real system cursor.
    _, _, w, d = client(h)
    if resizing:
        hit(h, w-2, d-2, 17, 'bottom right grip')
    else:
        hit(h, w//3, px(h, 21), 2, 'caption before move')
    x, y, width, height = rect(h)
    msg(h, 0x231)
    try:
        for step in (1, 2, 3):
            dx, dy = step*9, step*7
            if resizing:
                r = W.RECT(x, y, x+width+dx, y+height+dy)
                msg(h, 0x214, 8, C.addressof(r))  # WM_SIZING, WMSZ_BOTTOMRIGHT
            else:
                r = W.RECT(x+dx, y+dy, x+width+dx, y+height+dy)
                msg(h, 0x216, 0, C.addressof(r))  # WM_MOVING
            move(h, r.left, r.top, r.right-r.left, r.bottom-r.top)
    finally:
        msg(h, 0x232)
    time.sleep(.33)
    changed = rect(h)
    if resizing:
        assert changed[2:] != (width, height), (kind, 'no resize', changed)
    else:
        assert changed[:2] != (x, y) and changed[2:] == (width,height), (kind, 'no move', changed)


def reveal(pi, h, kind, caption):
    frame = client(h)
    x, y, w, d = frame
    target = body(pi,h) if kind == 'note' else h
    _, _, a, b = client(target)
    # TrackMouseEvent may post LEAVE immediately on a non-input desktop.
    # Replay motion over the entire fade, never moving the physical cursor.
    for i in range(9):
        if caption:
            msg(h, 0xa0, 2, point(x+w//3+i, y+px(h, 21)))  # WM_NCMOUSEMOVE
        else:
            msg(target, 0x200, 0, point(a//2+i, b//2))
        time.sleep(.022)
    assert frame == client(h)
    probe(pi, h, kind, True)


def note_input(pi, h, target, theme):
    # Exercise real RichEdit typing and wheel forwarding in the synthetic copy.
    msg(target, 0xb1, 0, 0)  # EM_SETSEL
    msg(target, 0xb7)  # EM_SCROLLCARET
    before = text(target)
    for c in 'Test ':
        guard(target)
        assert post(target, 0x102, ord(c), 1)
    time.sleep(.35)
    assert text(target) == 'Test ' + before
    probe(pi, h, 'note', False)
    first = msg(target, 0xce)
    x, y, w, d = client(h)
    msg(target, 0x20a, (-120 & 65535) << 16, point(x+w//2,y+d//2))
    time.sleep(.2)
    assert msg(target, 0xce) > first, 'wheel did not scroll the note'
    msg(h, 0x111, 103)  # SAVE, never open a prompt on shutdown
    path = root / ('note-' + theme) / fixtures['note'].name
    assert path.read_text('utf-8-sig').startswith('Test ')


def tab_safety():
    # This used to display text while dropping RichEdit's change notifications.
    # Assert the bytes on disk, as well as the live editor and its Undo stack.
    pi, h = launch('note', 'light', 'tabs-')
    profile = root / 'tabs-note-light'
    original = profile / fixtures['note'].name
    initial = original.read_bytes()
    source = body(pi, h)
    time.sleep(.4)
    sizeclient(h, 1020, 685)
    p = lambda n: px(h, n)
    frame = client(h)
    left, top, width, height = frame
    msg(source, 0x20a, 120 << 16)
    assert rect(source)[1] >= top + p(40)
    msg(source, 0x20a, (-120 & 65535) << 16)
    msg(source, 0x115, 7)  # SB_BOTTOM
    msg(source, 0x20a, (-120 & 65535) << 16)
    r = rect(source)
    assert r[1]+r[3] <= top+height-p(40)
    msg(source, 0x20a, 120 << 16)
    msg(source, 0xb1, 7, 18)
    msg(source, 0x115, 7)
    first, selection = msg(source, 0xce), msg(source, 0xb0)

    def press(x):
        hit(h, x, p(21), 1, 'title action')
        where = point(x, p(21))
        msg(h, 0x201, 1, where)
        msg(h, 0x202, 0, where)
        time.sleep(.32)
        assert client(h) == frame

    key(source, 117)
    time.sleep(.2)
    candidates = [i for i in range(p(49), width-p(155), 5)
                  if msg(h, 0x84, 0, point(left+i, top+p(21))) == 1]
    assert candidates, 'missing title +'
    press(candidates[len(candidates)//2])
    other = body(pi, h)
    assert other != source and not text(other)
    words = 'Field notes – Čaplja'
    for letter in words:
        msg(other, 0x102, ord(letter), 1)
    assert text(other) == words
    drafts = profile / 'Skyleaf' / 'Drafts'
    deadline = time.monotonic()+4
    while time.monotonic() < deadline:
        if any(f.read_text('utf-8-sig') == words for f in drafts.glob('*.txt')):
            break
        time.sleep(.05)
    else:
        raise AssertionError('second editor did not autosave')
    # F6 can toggle the row if already keyboard-focused. The typing above hides it.
    key(other, 117)
    time.sleep(.2)
    press(p(140))
    assert body(pi, h) == source and msg(source, 0xb0) == selection and msg(source, 0xce) == first
    press(p(324))
    assert body(pi, h) == other and text(other) == words
    assert msg(other, 0xc6), 'native Undo history disappeared'
    msg(h, 0x111, 122)  # Close tab
    time.sleep(.25)
    assert body(pi, h) == source
    msg(h, 0x111, 107)  # Undo closed tab
    time.sleep(.35)
    assert text(body(pi, h)) == words
    assert original.read_bytes() == initial and client(h) == frame
    clean_close(pi, h)
    pr('one HWND, edge scroll, title +, selection, native Undo, autosave and Undo closed tab')


def double_click(h):
    zoomed = bind(u, 'IsZoomed', B, P)
    before = client(h)
    for expected in (True, False):
        x, y, width, _ = client(h)
        where = point(x + width//3, y + px(h, 21))
        part = msg(h, 0x84, 0, where)
        assert part == 2, ('caption', part)
        msg(h, 0xa3, part, where)  # WM_NCLBUTTONDBLCLK with the actual hit
        until = time.monotonic() + 3
        while bool(zoomed(h)) != expected and time.monotonic() < until:
            time.sleep(.05)
        assert bool(zoomed(h)) == expected
        time.sleep(.42)
    assert client(h) == before, ('restore', before, client(h))


def viewer_settings(pi, h):
    for code in (121, 35, 13):  # F10, End, Enter
        key(h, code)
    time.sleep(.6)
    other = [x for x, c in windows(pi).items() if x != h and c == 'Zed::Window']
    assert len(other) == 1 and text(other[0]) == 'Skyleaf Settings', other
    panel = other[0]
    hit(panel, px(panel, 33), px(panel, 36), 2, 'settings leaf')
    key(panel, 27)
    time.sleep(.35)
    assert panel not in windows(pi) and h in windows(pi)


def toggle_pin(pi, h, kind):
    style = bind(u, 'GetWindowLongW', I, P, I)
    for pinned in (True, False):
        reveal(pi, h, kind, False)
        _, _, w, d = client(h)
        x, y = w // 2 - px(h, 72), d - px(h, 21)
        hit(h, x, y, 1, 'pin')
        msg(h, 0x201, 1, point(x, y))
        msg(h, 0x202, 0, point(x, y))
        time.sleep(.28)
        assert bool(style(h, -20) & 8) == pinned, (kind, pinned)
        probe(pi, h, kind, True)


def check(kind, theme):
    pi, h = launch(kind, theme)
    time.sleep(.7)
    sizeclient(h, 900, 624 if kind == 'photo' else 650, 110, 100)
    double_click(h)
    if theme == "light":
        snap_corners(h, kind)
    if kind == 'settings':
        probe(pi, h, kind, True)
        for resizing in (False, True, False):
            drag(h, kind, resizing)
            probe(pi, h, kind, True)
        clean_close(pi,h)
        pr(theme, kind, 'one window, caption, close, resize, process exit')
        return
    target = body(pi,h) if kind == 'note' else h
    if kind == 'note':
        msg(target, 0xb6, 0, 16)
        time.sleep(1.6)
        first = msg(target, 0xce)
        assert first > 0
    else:
        time.sleep(1)
    probe(pi, h, kind, False)
    frame = client(h)
    before = capture(h, kind)
    reveal(pi, h, kind, False)
    shown = capture(h, kind)
    assert before and shown, 'PrintWindow failed'
    # Both rows must appear; unchanged centre and a fully restored sheet on exit.
    w, d = before.size
    top, foot = px(h,40), d-px(h,40)
    for box in [(0,0,w,top), (0,foot,w,d)]:
        assert before.crop(box).convert('RGB') != shown.crop(box).convert('RGB'), (kind,box)
    middle = (0, top, w, foot)
    compare(before.crop(middle), shown.crop(middle), kind)
    msg(target, 0x2a3)  # WM_MOUSELEAVE
    time.sleep(.5)
    probe(pi, h, kind, False)
    compare(before, capture(h, kind), kind)
    for code, active in ((117, True), (27, False)):  # F6, Esc
        key(target, code)
        time.sleep(.3)
        probe(pi, h, kind, active)
        assert frame == client(h)
        if kind == 'note':
            assert first == msg(target, 0xce)
    for resizing in (False, True, False):
        if resizing:
            reveal(pi, h, kind, True)
        drag(h, kind, resizing)
        probe(pi, h, kind, False)
    toggle_pin(pi, h, kind)
    if kind == 'note':
        time.sleep(3.85)
        probe(pi, h, kind, False)
        key(target, 117)
        msg(h, 0x111, 114)
        parent = bind(u, 'GetParent', P, P)(target)
        query_field = bind(u, 'GetDlgItem', P, P, I)(parent, 201)
        assert query_field and visible(query_field)
        key(query_field, 27)
        time.sleep(.3)
        assert not visible(query_field)
        reveal(pi, h, kind, False)
        note_input(pi, h, target, theme)
    else:
        x, y, w, d = client(h)
        msg(h, 0x20a, (-120 & 65535) << 16, point(x+w//2,y+d//2))
        time.sleep(.35)
        hit(h, w//3, px(h, 21), 2, 'caption after scrolling')
        viewer_settings(pi, h)
    clean_close(pi,h)
    pr(theme, kind, 'rest, hover, keyboard, move, resize, move, scroll, close')


def finish():
    timer.cancel()
    timer.join()
    watchdog()
    for pi in children:
        wait(pi.process, 2000)
        close(pi.thread)
        close(pi.process)
    assert switch_thread(orig)
    assert bind(u, 'CloseDesktop', B, P)(desk)


if __name__ == "__main__":
    try:
        tab_safety()
        snap_pair()
        for theme in ('light', 'dark', 'oled'):
            for kind in (*fixtures, 'settings'):
                check(kind, theme)
    finally:
        finish()
