"""Regression test for showing and dismissing the outside rows.

From the checkout on Windows with Pillow, after cargo build --release:
    python -B tools/test_sheet.py

Opens only the three repository fixtures on a non-input desktop. No desktop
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



def launch(kind,theme):
    folder = root / (kind + '-' + theme)
    cfg = folder / 'Skyleaf'
    cfg.mkdir(parents=True)
    src = folder / fixtures[kind].name
    if kind == "note":
        # Keep the insertion point above the viewport. F6 transfers keyboard
        # focus, so a blinking caret would otherwise differ legitimately.
        text_sample = fixtures[kind].read_text("utf-8-sig")
        src.write_bytes(((text_sample + "\n\n") * 8).encode("utf8"))
    else:
        shutil.copyfile(fixtures[kind], src)
    (cfg/'settings.txt').write_text(f'updates=0\nrecent=0\ntheme={theme}\ndefault_zoom=width\n',encoding='utf8')
    os.environ.update(APPDATA=str(folder),LOCALAPPDATA=str(folder))
    pi=PI()
    line=C.create_unicode_buffer(subprocess.list2cmdline([str(exe),str(src)]))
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
    # level apart. Never translate, crop, mask or rescale either image.
    assert before.size == after.size
    diff = ImageChops.difference(before.convert("RGB"), after.convert("RGB"))
    peak = max(top for _, top in diff.getextrema())
    assert peak <= int(kind == "photo"), (kind, diff.getbbox(), peak)
    return peak


def check(kind, theme):
    pi, h = launch(kind, theme)
    time.sleep(.7)
    sizeclient(h, 900, 624 if kind == 'photo' else 650)
    target = body(pi,h) if kind == 'note' else h
    if kind == "note":
        msg(target, 0xB6, 0, 16)  # EM_LINESCROLL, keep the caret on line 1
        time.sleep(1.6)
        first_line = msg(target, 0xCE)  # EM_GETFIRSTVISIBLELINE
        assert first_line > 0
    else:
        time.sleep(1)
    assert not rows(pi)
    frame = client(h)
    before = capture(h, kind)
    for code, count in ((117, 2), (27, 0)):  # F6, Esc
        key(target, code)
        time.sleep(.52)
        assert frame == client(h)
        if kind == "note":
            assert msg(target, 0xCE) == first_line
        tools = rows(pi)
        assert len(tools) == count, 'Needs a work area with room outside a 900 by 650 client.'
        if code == 117:
            expected_rows = [rect(row) for row in tools]
        x, y, w, d = frame
        for u1 in tools:
            l, t, width, height = rect(u1)
            assert l + width <= x or l >= x + w or t + height <= y or t >= y + d
        peak = compare(before, capture(h, kind), kind)
        print(theme, kind, code, frame, 'max RGB delta', peak, flush=True)
    if kind == 'note':
        # Ctrl+Shift+T routes to PIN. Both directions must show the same
        # controls as F6 without resizing the sheet or stealing edit focus.
        style = bind(u, 'GetWindowLongW', I, P, I)
        for pinned in (True, False):
            msg(h, 0x111, 105)  # WM_COMMAND, notes::PIN
            time.sleep(.24)
            assert bool(style(h, -20) & 8) == pinned  # WS_EX_TOPMOST
            assert [rect(row) for row in rows(pi)] == expected_rows
            assert client(h) == frame
            # Passive feedback should time out without a second keystroke.
            time.sleep(1.45)
            assert not rows(pi)

        # Transfer keyboard focus from the toolbar to Find. One Escape
        # must close the field even if the toolbar is still fading out.
        key(target, 117)
        assert rows(pi)
        msg(h, 0x111, 114)  # WM_COMMAND, notes::FIND
        query_field = bind(u, 'GetDlgItem', P, P, I)(h, 201)
        assert query_field and visible(query_field)
        key(query_field, 27)
        time.sleep(.3)
        assert not visible(query_field) and not rows(pi)
    clean_close(pi,h)


try:
    for theme in ('light', 'dark', 'oled'):
        for kind in fixtures:
            check(kind, theme)
finally:
    timer.cancel()
    timer.join()
    watchdog()
    for pi in children:
        wait(pi.process, 2000)
        close(pi.thread)
        close(pi.process)
    assert switch_thread(orig)
    assert bind(u, 'CloseDesktop', B, P)(desk)
