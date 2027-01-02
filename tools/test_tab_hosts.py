"""Compare reparenting a real GPUI reader with alternating two warm top-level windows.
Run with python -B tools/test_tab_hosts.py on Windows. Only synthetic test windows.
"""
from PIL import ImageChops, ImageStat
import test_sheet as t


def compare(child):
    u, P, I, B = t.u, t.P, t.I, t.B
    get = t.bind(u, "GetWindowLongW", I, P, I)
    put = t.bind(u, "SetWindowLongW", I, P, I, I)
    show = t.bind(u, "ShowWindow", B, P, I)
    set_pos = t.bind(u, "SetWindowPos", B, P, P, I, I, I, I, I)
    parent = t.bind(u, "SetParent", P, P, P)
    foreground = t.bind(u, "SetForegroundWindow", B, P)
    np, note = t.launch("note", "light", str(child))
    rp, reader = t.launch("pdf", "light", str(child))
    t.time.sleep(.65)
    for h in (note, reader):
        t.sizeclient(h, 900, 680)
        t.guard(h)
    edit = t.body(np, note)
    ns, rs = get(note, -16), get(reader, -16)
    t.time.sleep(.3)
    nref, rref = (t.capture(h, 'client').convert('RGB') for h in (note,reader))
    show(reader, 0)
    foreground(note)
    if child:
        put(note, -16, ns | 0x02000000)  # clip children
        put(reader, -16, 0x42000000)  # WS_CHILD | WS_CLIPCHILDREN
        parent(reader,note)
        assert t.bind(u, 'GetParent', P, P)(reader) == note
        assert set_pos(reader,None,0,0,900,680,0x30)
        # GPUI still reserves its own invisible frame after reparenting.
        x,y,w,h = t.client(reader)
        assert set_pos(reader,None,410-x,220-y,1800-w,1360-h,0x30)
        assert t.client(note)==t.client(reader)
    t.time.sleep(.24)
    print("child" if child else "alternate",flush=True)
    for i in range(12):
        pdf = i%2==0
        h, old, ref = (reader,note,rref) if pdf else (note,reader,nref)
        t.guard(h)
        t.guard(old)
        start=t.time.perf_counter()
        if child:
            show(reader,5 if pdf else 0)
            foreground(h)
        else:
            show(h,5)
            foreground(h)
            show(old,0)
        t.msg(h,0)
        took=t.time.perf_counter()-start
        err=255
        blank=0
        while t.time.perf_counter()-start < .55:
            img=t.capture(h,"client")
            at=t.time.perf_counter()-start
            if img and img.size==ref.size:
                diff=ImageChops.difference(ref,img.convert('RGB'))
                err=max(ImageStat.Stat(diff.crop((30,90,870,580))).mean)
                if err<1:break
            blank+=1
        z=(P*14)()
        z[0]=72
        ok=t.bind(u,'GetGUIThreadInfo',B,t.D,P)(t.getpid(h,None),t.R(z))
        buttons=sum(bool(t.visible(v)) and not (get(v,-16)&0x40000000 or get(v,-20)&0x80) for v in (note,reader))
        t.pr("pdf" if pdf else "note",round(took*1000,2),round(at*1000,2),round(err,2),blank,buttons,ok and z[2] == (reader if pdf else edit),t.client(h))
        t.time.sleep(.1)
    if child:
        parent(reader,None)
        put(reader,-16,rs)
        put(note,-16,ns)
    t.clean_close(rp,reader)
    t.clean_close(np,note)


try:
    compare(False)
    compare(True)
finally:
    t.finish()
