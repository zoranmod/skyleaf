"""Exercise real windows on a non-input desktop, with a private job per pair."""
import time
import json
import sys
from statistics import median

import test_sheet as t
from test_sheet import B, C, P, D, R, I, bind, u, k

# IsWindowVisible includes the cloaked taskbar representative. Check both
# shell eligibility and the actual surface separately.
shown=t.visible
property_of=bind(u,'GetPropW',P,P,t.S)
def parked(h):
    return bool(property_of(h,'Skyleaf.Parked.1'))
def presented(h):
    return shown(h) and not parked(h)
t.visible=presented

jobs=[]
started={}
def launch(tag, kinds=('note','pdf','photo')):
    folder=t.root/tag
    cfg=folder/'Skyleaf'
    cfg.mkdir(parents=True)
    (cfg/'settings.txt').write_text('updates=0\nrecent=0\ntheme=light\nclean_images=0\nclean_pdfs=0\n',encoding='utf8')
    files=[]
    for kind in kinds:
        src=t.fixtures[kind]
        dest=folder/src.name
        t.shutil.copyfile(src,dest)
        files.append(str(dest))
    if tag=='media':
        t.shutil.copyfile(t.fixtures['photo'],folder/'summit.jpg')
    t.os.environ.update(APPDATA=str(folder),LOCALAPPDATA=str(folder))
    job=bind(k,'CreateJobObjectW',P,P,P)(None,None)
    assert job
    jobs.append(job)
    pi=t.PI()
    line=C.create_unicode_buffer(t.subprocess.list2cmdline([str(t.exe),*files]))
    start=started[job]=time.perf_counter()
    assert t.spawn(str(t.exe),line,None,None,True,4,None,str(folder),R(t.si),R(pi))
    t.children.append(pi)
    assert t.owned(pi)
    assert bind(k,'AssignProcessToJobObject',B,P,P)(job,pi.process)
    assert bind(k,'ResumeThread',D,P)(pi.thread)==1
    h=until(lambda: next((h for h,c in t.windows(pi).items() if c==('SkyleafNote' if 'note' in kinds else 'Zed::Window')),None))
    return job,pi,h,folder,(time.perf_counter()-start)*1000


def until(f,limit=8):
    end=time.monotonic()+limit
    while time.monotonic()<end:
        v=f()
        if v:return v
        time.sleep(.004)
    raise AssertionError('timed out')


def peer(job,pi,exclude=()):
    buf=(C.c_uint64*16)()
    assert bind(k,'QueryInformationJobObject',B,P,I,P,D,P)(job,3,R(buf),C.sizeof(buf),None)
    for pid in buf[1:]:
        if not pid or pid==pi.pid or pid in exclude:continue
        h=bind(k,'OpenProcess',P,D,B,D)(0x101001,False,pid)
        if not h:continue
        child=t.PI(h,None,pid,0)
        ok=B()
        if t.owned(child) and bind(k,'IsProcessInJob',B,P,P,P)(h,job,R(ok)) and ok.value:
            t.children.append(child)
            return child
        t.close(h)


def pair(tag, kinds=('note','pdf','photo')):
    job,np,n,folder,_=launch(tag,kinds)
    rp=until(lambda:peer(job,np))
    r=until(lambda:next((h for h,c in t.windows(rp).items() if c=='Zed::Window'),None))
    rp.tid=t.getpid(r,None)
    until(lambda:not t.visible(n))
    time.sleep(.3)
    return np,n,rp,r,folder


def focus(h):
    z=(P*14)()
    z[0]=72
    t.guard(h)
    assert bind(u,'GetGUIThreadInfo',B,D,P)(t.getpid(h,None),R(z))
    return z[2]


def chord(h,keycode,shift=False):
    t.guard(h)
    attach=bind(u,'AttachThreadInput',B,D,D,B)
    tid=t.getpid(h,None)
    my=k.GetCurrentThreadId()
    assert attach(my,tid,True)
    old=(C.c_ubyte*256)()
    assert bind(u,'GetKeyboardState',B,P)(old)
    v=(C.c_ubyte*256)()
    v[17]=v[162]=128
    if shift:v[16]=v[160]=128
    setkey=bind(u,'SetKeyboardState',B,P)
    try:
        assert setkey(v)
        t.key(h,keycode)
    finally:
        assert setkey(old)
        assert attach(my,tid,False)
    time.sleep(.25)


def press(pi,h,x,y=None):
    if y is None:y=t.px(h,21)
    a,b,_,_=t.client(h)
    t.hit(h,x,y,1,'tab')
    for child in t.windows(pi,h):
        i,j,w,d=t.rect(child)
        if i<=x+a<i+w and j<=y+b<j+d:
            inner=t.msg(child,0x84,0,t.point(a+x,b+y))&0xffffffff
            assert inner==0xffffffff,('child intercepts',child,inner)
    t.msg(h,0x201,1,t.point(x,y))
    t.msg(h,0x202,0,t.point(x,y))


def hover(pi,h):
    target=t.body(pi,h) if h in t.windows(pi) and t.windows(pi)[h]=='SkyleafNote' else h
    for i in range(10):
        t.msg(target,0x200,0,t.point(400+i,100+i))
        time.sleep(.021)


def close_pair(np,rp,h):
    t.guard(h)
    assert t.post(h,16,0,0)
    until(lambda:not t.owned(np) and not t.owned(rp))


def solo():
    job,np,n,folder,elapsed=launch('single',('note',))
    time.sleep(.55)
    assert peer(job,np) is None
    assert t.text(t.body(np,n)).strip()==t.fixtures['note'].read_text(encoding='utf-8-sig').strip()
    t.clean_close(np,n)
    job,np,n,folder,elapsed=launch('pdf-only',('pdf',))
    time.sleep(.55)
    assert peer(job,np) is None
    t.clean_close(np,n)
    t.pr('standalone text and PDF need no companion')


def sequence():
    np,n,rp,r,folder=pair('frames')
    # Stable geometry for a deterministic three-tab press, relative to DPI.
    t.sizeclient(r,t.px(r,800),t.px(r,414))
    time.sleep(.3)
    frame=t.client(r)
    p=lambda v:t.px(r,v)
    hover(rp,r)
    press(rp,r,p(128))
    until(lambda:t.visible(n) and not t.visible(r))
    time.sleep(.45)
    frames=[]
    for before,after,pi,offset,label,title in [
            (n,r,np,312,'to-pdf','guide.pdf'),
            (r,r,rp,496,'to-photo','photo.jpg'),
            (r,n,rp,128,'to-note','route.txt')]:
        hover(pi,before)
        assert t.client(before)==frame
        assert focus(before)==(t.body(np,n) if before==n else r)
        images=[('start',-1,t.capture(before,'client').convert('RGB'))]
        start=time.perf_counter()
        press(pi,before,p(offset))
        seen=set()
        while time.perf_counter()-start<.48:
            a,b=t.visible(n),t.visible(r)
            seen.add((a,b))
            h=after if t.visible(after) else before
            if t.visible(h):
                im=t.capture(h,'client')
                if im: images.append(('note' if h==n else 'reader',round((time.perf_counter()-start)*1000,1),im.convert('RGB')))
            time.sleep(.005)
        assert t.visible(after) and bool(t.visible(n))!=bool(t.visible(r))
        # First incoming frame already contains the blue underline.
        def underline(im,left,right):
            bar=im.crop((p(left),p(27),p(right),p(36)))
            return sum(count for count,(red,green,blue) in bar.getcolors(bar.width*bar.height) if blue-red>95)>p(20)
        if before!=after:
            initial=next(im for role,_,im in images if role==('note' if after==n else 'reader'))
            assert underline(initial,56,580),label
        else:
            # Capture release can deliver WM_MOUSELEAVE. A fade must not
            # strand the underline between the PDF and photo for its lifetime.
            assert any(underline(im,465,558) for _,ms,im in images if ms>80),label
        assert t.client(after)==frame and title in t.text(after), (label,t.client(after),t.text(after))
        assert focus(after)==(t.body(np,n) if after==n else r),(label,focus(after))
        t.pr(label,'visible samples',sorted(seen),len(images),'frames')
        frames.append((label,images))
    close_pair(np,rp,n)
    manifest={}
    for label,images in frames:
        manifest[label]=[]
        for i,(who,ms,im) in enumerate(images):
            assert im.size==frame[2:]
            filename=f'{label}-{i:02d}.png'
            im.save(folder/filename)
            manifest[label].append([filename,who,ms])
    (folder/'samples.json').write_text(json.dumps(manifest,indent=2),encoding='utf8')


def order():
    np,n,rp,r,folder=pair('order')
    t.sizeclient(r,t.px(r,800),t.px(r,414))
    hover(rp,r)
    x,y,x2=t.px(r,496),t.px(r,21),t.px(r,128)
    assert not t.windows(rp,r)
    t.hit(r,x,y,1,'photo drag')
    t.hit(r,x2,y,1,'text destination')
    t.msg(r,0x201,1,t.point(x,y))
    t.msg(r,0x200,1,t.point(x2,y))
    t.msg(r,0x202,0,t.point(x2,y))
    time.sleep(.3)
    assert len([w for w in t.windows(rp).values() if w=='Zed::Window'])==1
    chord(r,9)
    assert t.visible(n)
    chord(t.body(np,n),9)
    assert 'guide.pdf' in t.text(r)
    chord(r,9)
    assert 'photo.jpg' in t.text(r)
    hover(rp,r)
    press(rp,r,t.px(r,128))
    time.sleep(.3)
    assert t.visible(r) and 'photo.jpg' in t.text(r)
    chord(r,9)
    hover(np,n)
    press(np,n,t.px(n,614))
    time.sleep(.35)
    t.pr('new note',t.text(n))
    e=t.body(np,n)
    assert t.text(e)==''
    t.msg(e,258,ord('P'),1)
    t.msg(n,273,122)
    time.sleep(.25)
    t.pr('after close',t.text(n))
    assert t.text(t.body(np,n)).startswith('Weekend')
    t.msg(n,273,107)
    time.sleep(.25)
    t.pr('undo',t.text(n))
    assert t.text(t.body(np,n))=='P'
    close_pair(np,rp,n)


def placement():
    np,n,rp,r,folder=pair('max')
    old=t.client(r)
    style=bind(u,'GetWindowLongW',I,P,I)
    zoom=bind(u,'IsZoomed',B,P)
    chord(r,9)
    assert t.client(n)==old
    t.msg(n,273,105)
    assert style(n,-20)&8
    t.msg(n,0x112,0xf030)
    time.sleep(.45)
    large=t.client(n)
    assert zoom(n)
    chord(t.body(np,n),9)
    time.sleep(.42)
    assert zoom(r) and t.client(r)==large and style(r,-20)&8 and focus(r)==r
    chord(r,9,True)
    time.sleep(.42)
    assert zoom(n) and t.client(n)==large and style(n,-20)&8
    t.msg(n,0x112,0xf120)
    time.sleep(.35)
    assert not zoom(n) and t.client(n)==old
    chord(t.body(np,n),9)
    time.sleep(.3)
    assert not zoom(r) and t.client(r)==old and style(r,-20)&8
    t.pr('pin and restore',old,large)
    close_pair(np,rp,r)


def glass():
    np,n,rp,r,folder=pair('opacity')
    def alpha(h):
        t.guard(h)
        a=C.c_ubyte()
        flags=D()
        if not bind(u,'GetLayeredWindowAttributes',B,P,P,P,P)(h,None,R(a),R(flags)):
            return 255
        return a.value
    assert alpha(r)==255
    chord(r,9)
    chord(t.body(np,n),79,True)
    chord(t.body(np,n),9)
    assert alpha(r)==191,alpha(r)
    chord(r,79,True)
    assert alpha(r)==128,alpha(r)
    chord(r,9,True)
    chord(t.body(np,n),9)
    assert alpha(r)==128,alpha(r)
    t.pr('glass 75% and 50% survived round trip')
    close_pair(np,rp,r)


def close_votes(victim=None):
    import make_test_pdf
    t.fixtures['form']=t.root/'sample.pdf'
    original=make_test_pdf.form_pdf()
    t.fixtures['form'].write_bytes(original)
    np,n,rp,r,folder=pair('close'+str(victim),('note','form'))
    time.sleep(.35)
    _,_,w,d=t.client(r)
    scale=min(d/842,w/595)
    x,y=round(w/2+(81-297.5)*scale),round(d/2+(421-561)*scale)
    press(rp,r,x,y)
    until(lambda:t.text(r).startswith('*'))
    chord(r,9)
    assert t.visible(n) and not t.visible(r)
    e=t.body(np,n)
    t.msg(e,0xb1,0,0)
    t.msg(e,258,ord('X'),1)
    expected=t.text(e)
    assert expected.startswith('X')
    source=folder/'route.txt'
    source.write_text('Different',encoding='utf8')
    # The PDF vote must NOT destroy the document before a later note vote.
    assert t.post(n,16,0,0)
    until(lambda:t.visible(r))
    time.sleep(.55)
    t.key(r,78)  # Don't save
    box=until(lambda:next((h for h,c in t.windows(np).items() if c=='#32770'),None))
    assert any('Save changes to route.txt?' in t.text(q) for q in t.windows(np,box))
    if victim:
        process=np if victim=='notes' else rp
        assert t.owned(process) and t.kill(process.process,55)
        assert t.wait(process.process,3000)==0
        backup=next((folder/'Skyleaf'/'Drafts').glob('*.txt'))
        assert backup.read_text(encoding='utf-8-sig')==expected
        assert source.read_text(encoding='utf8')=='Different'
        assert (folder/'sample.pdf').read_bytes()==original
        if victim=='reader':
            assert t.post(box,273,2,0)
            until(lambda:t.visible(n) and box not in t.windows(np))
            assert t.text(e)==expected
            assert t.post(n,16,0,0)
            alt=until(lambda:next((h for h,c in t.windows(np).items() if c=='#32770'),None))
            assert t.post(alt,273,7,0)
            until(lambda:not t.owned(np))
        else:
            until(lambda:t.visible(r))
            assert t.text(r).startswith('*sample.pdf')
            time.sleep(.45)
            # Recovery uses SW_SHOWNOACTIVATE. Reactivate only the test UI
            # thread on its private desktop before using keyboard shortcuts.
            t.guard(r)
            attach=bind(u,'AttachThreadInput',B,D,D,B)
            my=k.GetCurrentThreadId()
            assert attach(my,rp.tid,True)
            try:
                bind(u,'SetActiveWindow',P,P)(r)
                bind(u,'SetFocus',P,P)(r)
            finally:
                assert attach(my,rp.tid,False)
            time.sleep(.25)
            assert focus(r)==r
            chord(r,83)
            until(lambda:not t.text(r).startswith('*'))
            t.clean_close(rp,r)
        t.pr('during close, killed',victim,'survivor and recovery copy intact')
        return
    assert t.post(box,273,2,0) # IDCANCEL
    time.sleep(.3)
    assert t.owned(rp) and t.text(e)==expected
    backup=next((folder/'Skyleaf'/'Drafts').glob('*.txt'))
    assert backup.read_text(encoding='utf-8-sig')==expected
    assert source.read_text(encoding='utf8')=='Different'
    chord(e,9)
    assert t.visible(r) and t.text(r).startswith('*sample.pdf')
    assert (folder/'sample.pdf').read_bytes()==original
    time.sleep(.4)
    saved=t.capture(r,'client').convert('L')
    assert saved.crop((x-3,y-3,x+4,y+4)).getextrema()[0]<150
    # Save the PDF for real. Refusing the note must not overwrite a conflict.
    chord(r,83)
    until(lambda:not t.text(r).startswith('*'))
    assert (folder/'sample.pdf').read_bytes()!=original
    assert t.post(r,16,0,0)
    box=until(lambda:next((h for h,c in t.windows(np).items() if c=='#32770'),None))
    assert t.post(box,273,7,0) # IDNO
    until(lambda:not t.owned(np) and not t.owned(rp))
    assert source.read_text(encoding='utf8')=='Different'
    assert backup.read_text(encoding='utf-8-sig')==expected
    t.pr('cancel kept both edits, PDF save and conflict copy verified')


def crashes():
    style=bind(u,'GetWindowLongW',I,P,I)
    def independent(h):
        return style(h,-20)&0x40000 and not style(h,-20)&128 and not parked(h)
    np,n,rp,r,folder=pair('reader-loss')
    assert t.owned(rp) and t.kill(rp.process,42)
    until(lambda:t.visible(n) and independent(n))
    e=t.body(np,n)
    t.msg(e,0xb1,0,0)
    t.msg(e,258,ord('Q'),1)
    assert t.text(e).startswith('Q')
    path=folder/'route.txt'
    time.sleep(3.6)
    until(lambda:path.read_text(encoding='utf-8-sig').startswith('Q'))
    t.clean_close(np,n)
    t.pr('reader killed, text still editable, autosave passed')

    np,n,rp,r,folder=pair('note-loss')
    chord(r,9)
    assert t.visible(n) and not t.visible(r)
    e=t.body(np,n)
    t.msg(e,0xb1,0,0)
    t.msg(e,258,ord('K'),1)
    path=folder/'route.txt'
    time.sleep(3.6)
    until(lambda:path.read_text(encoding='utf-8-sig').startswith('K'))
    assert t.owned(np) and t.kill(np.process,43)
    until(lambda:t.visible(r) and independent(r))
    time.sleep(.25)
    assert 'photo.jpg' in t.text(r)
    chord(r,9)
    assert 'guide.pdf' in t.text(r),t.text(r)
    t.clean_close(rp,r)
    t.pr('notes killed, reader now independent')


def stalled():
    np,n,rp,r,folder=pair('stall')
    # Only our suspended-at-launch, job-confined child. Check the thread
    # owner by handle, avoiding thread ID reuse. Never touch a live viewer.
    t.guard(r)
    thread=bind(k,'OpenThread',P,D,B,D)(0x802,False,rp.tid)
    assert thread
    try:
        assert bind(k,'GetProcessIdOfThread',D,P)(thread)==rp.pid
        assert t.owned(rp)
        assert bind(k,'SuspendThread',D,P)(thread)==0
        try:
            until(lambda:t.visible(n),10)
            e=t.body(np,n)
            t.msg(e,0xb1,0,0)
            t.msg(e,258,ord('J'),1)
            assert t.text(e).startswith('J')
            assert t.owned(rp)
        finally:
            assert bind(k,'ResumeThread',D,P)(thread)==1
    finally:
        t.close(thread)
    time.sleep(.65)
    assert t.visible(n) and t.visible(r)
    chord(r,9)
    assert 'guide.pdf' in t.text(r)
    t.clean_close(rp,r)
    t.clean_close(np,n)
    assert (folder/'route.txt').read_text(encoding='utf-8-sig').startswith('J')
    t.pr('after timeout notes stayed editable, reader resumed separately')


def overlap():
    np,n,rp,r,folder=pair('overlap')
    style=bind(u,'GetWindowLongW',I,P,I)
    for i in range(8):
        to_note=i%2==0
        pi,old,new,x=(rp,r,n,128) if to_note else (np,n,r,312)
        hover(pi,old)
        press(pi,old,t.px(old,x))
        start=time.perf_counter()
        both=None
        neither=False
        while time.perf_counter()-start<1:
            a,b=t.visible(old),t.visible(new)
            if a and b and t.visible(old):
                if both is None:
                    both=time.perf_counter()
                    styles=[style(h,-20) for h in [old,new]]
            elif not a and not b:
                neither=True
            if b and not a:
                break
        else:raise AssertionError('handoff')
        assert shown(n) and style(n,-20)&0x40000 and not style(n,-20)&128
        assert style(r,-20)&128 and not style(r,-20)&0x40000
        t.pr(i,round((time.perf_counter()-start)*1000,2),'both',None if both is None else (round((time.perf_counter()-both)*1000,3),styles),'neither',neither)
        time.sleep(.22)
        assert focus(new)==(t.body(np,n) if to_note else r)
    close_pair(np,rp,r)


def media():
    from PIL import ImageStat,ImageChops
    np,n,rp,r,folder=pair('media')
    def snapshot():
        time.sleep(.6)
        return t.capture(r,'client').convert('RGB')
    def change(i,j):
        return round(max(ImageStat.Stat(ImageChops.difference(i,j).crop((60,90,i.width-60,i.height-90))).mean),2)
    assert 'photo.jpg' in t.text(r)
    time.sleep(.4)
    t.key(r,39)
    until(lambda:'summit.jpg' in t.text(r),3)
    t.key(r,37)
    until(lambda:'photo.jpg' in t.text(r),3)
    t.pr('folder next and previous')
    a=snapshot()
    chord(r,48)
    b=snapshot()
    t.pr('photo actual change',change(a,b))
    assert change(a,b)>4
    chord(r,9,True)
    assert 'guide.pdf' in t.text(r)
    a=snapshot()
    chord(r,48)
    b=snapshot()
    assert change(a,b)>4
    x,y,w,d=t.client(r)
    t.msg(r,0x200,0,t.point(w//2,d//2))
    t.msg(r,0x20a,(-360&0xffff)<<16,t.point(x+w//2,y+d//2))
    c=snapshot()
    chord(r,82)
    rotated=snapshot()
    t.pr('PDF zoom, wheel and rotation differences',change(a,b),change(b,c),change(c,rotated))
    assert min(change(a,b),change(b,c),change(c,rotated))>3
    chord(r,9,True)
    assert t.visible(n)
    chord(t.body(np,n),9)
    back=snapshot()
    t.pr('after change of kind',change(rotated,back))
    assert change(rotated,back)<1
    assert 'guide.pdf' in t.text(r)
    close_pair(np,rp,r)


def measure():
    builds=['pair5','candidate']
    candidate=t.exe
    base=t.repo/'target/lab/pair5/skyleaf.exe'
    assert base.resolve(strict=True)==base
    samples={n:[] for n in builds}
    drawn={n:[] for n in builds}
    for i in range(25):
        for name in builds[::1 if i%2==0 else -1]:
            t.exe=base if name=='pair5' else candidate
            job,np,n,folder,elapsed=launch(f'{name}-{i}',('note',))
            assert t.text(t.body(np,n)).strip()==t.fixtures['note'].read_text(encoding='utf-8-sig').strip()
            def has_ink():
                im=t.capture(n,'client')
                if im is None:return False
                w,d=im.size
                band=im.crop((10,10,w-10,min(d,200))).convert('L').histogram()
                return sum(band[:130])>90 and sum(band[215:])>1000
            until(has_ink)
            drawn[name].append(round(1000*(time.perf_counter()-started[job]),2))
            time.sleep(.14)
            assert peer(job,np) is None
            t.clean_close(np,n)
            samples[name].append(round(elapsed,2))
    for name,runs in samples.items():t.pr(name,median(runs[1:]),median(drawn[name][1:]),runs)
    t.exe=candidate


def run_copy(job,folder,args):
    t.os.environ.update(APPDATA=str(folder),LOCALAPPDATA=str(folder))
    pi=t.PI()
    line=C.create_unicode_buffer(t.subprocess.list2cmdline([str(t.exe),*map(str,args)]))
    assert t.spawn(str(t.exe),line,None,None,True,4,None,str(folder),R(t.si),R(pi))
    t.children.append(pi)
    assert t.owned(pi)
    assert bind(k,'AssignProcessToJobObject',B,P,P)(job,pi.process)
    assert bind(k,'ResumeThread',D,P)(pi.thread)==1
    return pi


def visible_note(pi):
    return next((h for h,c in t.windows(pi).items() if c=='SkyleafNote'),None)


def ipc():
    job,np,n,folder,_=launch('ipc',('note',))
    config=folder/'Skyleaf/settings.txt'
    config.write_text('updates=0\nrecent=0\nnew_windows=0\nimage_windows=0\n')
    time.sleep(.4)
    def forward(paths):
        p=run_copy(job,folder,paths)
        assert t.wait(p.process,4000)==0, ('not forwarded',t.windows(p))
    forward([t.fixtures['pdf']])
    rp=until(lambda:peer(job,np))
    r=until(lambda:next((h for h,c in t.windows(rp).items() if c=='Zed::Window'),None))
    until(lambda:not t.visible(n))
    t.pr('PDF joined',t.text(r))
    time.sleep(.6)
    path=folder/'Second note.txt'
    path.write_text('Test two')
    forward([t.fixtures['photo'],path])
    m=until(lambda:visible_note(np))
    assert t.text(t.body(np,m))=='Test two'
    chord(t.body(np,m),9,True)
    t.pr('new tab left',t.text(r))
    assert 'photo.jpg' in t.text(r)
    config.write_text('updates=0\nrecent=0\nnew_windows=1\nimage_windows=1\n')
    a=run_copy(job,folder,[t.fixtures['pdf']])
    ah=until(lambda:next((h for h,c in t.windows(a).items() if c=='Zed::Window'),None))
    assert t.visible(r)
    t.clean_close(a,ah)
    close_pair(np,rp,r)
    t.pr('separate windows and both forwarding directions')


def rejoin():
    job,rp,r,folder,ms=launch('plus',('photo',))
    time.sleep(.45)
    assert not peer(job,rp)
    t.sizeclient(r,t.px(r,800),t.px(r,414))
    hover(rp,r)
    press(rp,r,t.px(r,134))
    np=until(lambda:peer(job,rp))
    n=until(lambda:visible_note(np))
    e=t.body(np,n)
    t.msg(e,258,ord('A'),1)
    chord(e,9)
    assert t.visible(r)
    chord(r,87)
    until(lambda:t.visible(n))
    assert t.text(e)=='A'
    drop_files(n,[t.fixtures['pdf']])
    until(lambda:t.visible(r) and 'guide.pdf' in t.text(r))
    until(lambda:not t.visible(n))
    chord(r,9)
    assert t.visible(n) and t.text(e)=='A'
    t.pr('last page closed, new PDF joined and text survived')
    chord(e,78)
    m=until(lambda:visible_note(np))
    assert t.text(t.body(np,m))==''
    close_pair(np,rp,m)
    t.pr('close succeeded')


def groups():
    job,np,n,folder,_=launch('groups',('note',))
    config=folder/'Skyleaf/settings.txt'
    config.write_text('updates=0\nrecent=0\nnew_windows=0\nimage_windows=0\nnotes_login=1\n')
    time.sleep(.6)
    def new_group(char):
        prev=set(t.windows(np))
        chord(t.body(np,n),78)
        e=t.body(np,n)
        t.msg(e,258,ord(char),1)
        chord(e,78,True)
        extra=next(h for h,c in t.windows(np).items() if c=='SkyleafNote' and h not in prev)
        assert t.visible(n) and t.visible(extra)
        return extra
    m=new_group('B')
    third=new_group('C')
    def join(hwnd,kind,exclude=()):
        time.sleep(.65)
        t.msg(hwnd,6,1)
        time.sleep(.1)
        p=run_copy(job,folder,[t.fixtures[kind]])
        assert t.wait(p.process,4000)==0
        t.pr('joining',kind)
        rp=until(lambda:peer(job,np,exclude))
        r=until(lambda:next((h for h,c in t.windows(rp).items() if c=='Zed::Window'),None))
        until(lambda:not t.visible(hwnd))
        return rp,r
    a,ar=join(n,'pdf')
    b,br=join(m,'photo',(a.pid,))
    assert t.visible(third) and t.visible(ar) and t.visible(br)
    chord(ar,9)
    assert t.visible(n) and not t.visible(m) and t.visible(br)
    chord(br,9)
    assert t.text(t.body(np,m))=='B'
    assert t.text(t.body(np,third))=='C'
    chord(t.body(np,n),9)
    assert t.visible(ar) and not t.visible(n) and t.visible(m)
    t.pr('independent groups, last active across kinds')
    assert t.owned(np) and t.kill(np.process,24)
    until(lambda:t.visible(ar) and t.visible(br))
    t.clean_close(a,ar)
    t.clean_close(b,br)
    for i,flags in enumerate((['--reminders'],['--notes-again','0'])):
        if i:
            flags+=list((folder/'Skyleaf/Drafts').glob('*.txt'))+[folder/'route.txt']
        child=run_copy(job,folder,flags)
        def editors():
            return [h for h,c in t.windows(child).items() if c=='SkyleafNote']
        until(lambda:len(editors())==3)
        time.sleep(.25)
        assert sorted(t.text(t.body(child,h))[:1] for h in editors())==['B','C','W']
        for h in editors():
            assert t.post(h,16,0,0)
        assert t.wait(child.process,5000)==0
    t.pr('all three groups restored once by sign-in and update entry')


def rapid():
    np,n,rp,r,folder=pair('rapid')
    # Deliver a burst to the real focused control, including both key edges.
    def burst(h):
        for _ in range(10):
            assert t.post(h,0x100,9,1) and t.post(h,0x101,9,0xc0000001)
        time.sleep(.13)
    key=t.key
    try:
        t.key=lambda hwnd,_:burst(hwnd)
        chord(r,9)
    finally:
        t.key=key
    time.sleep(.72)
    t.pr('after burst',t.visible(n),t.visible(r))
    assert t.visible(n) and not t.visible(r)
    chord(t.body(np,n),9)
    hover(rp,r)
    press(rp,r,t.px(r,128))
    until(lambda:t.visible(n))
    e=t.body(np,n)
    assert focus(n)==e
    assert t.post(e,0x102,ord('Q'),1)
    until(lambda:'Q' in t.text(e))
    t.pr('first letter arrived')
    close_pair(np,rp,n)


def dialogs():
    np,n,rp,r,folder=pair('settings')
    t.viewer_settings(rp,r)
    chord(r,9,True)
    assert 'guide.pdf' in t.text(r)
    before=t.capture(r,'client').convert('L')
    chord(r,80)
    time.sleep(.8)
    preview=t.capture(r,'client').convert('L')
    assert before.tobytes()!=preview.tobytes()
    t.key(r,27)
    time.sleep(.6)
    chord(r,9,True)
    assert t.visible(n)
    e=t.body(np,n)
    chord(e,79)
    box=until(lambda:next((h for h,c in t.windows(np).items() if c=='#32770'),None))
    assert t.post(box,16,0,0)
    until(lambda:box not in t.windows(np))
    chord(e,9)
    assert t.visible(r)
    t.pr('viewer Settings, PDF preview and picker cancelled')
    close_pair(np,rp,r)


def password():
    import make_test_pdf
    t.fixtures['locked']=t.root/'locked.pdf'
    t.fixtures['locked'].write_bytes(make_test_pdf.locked_pdf())
    np,n,rp,r,folder=pair('password',('note','locked'))
    time.sleep(.55)
    t.pr('password',t.text(r))
    for c in 'skyleaf':
        t.msg(r,0x102,ord(c),1)
    t.key(r,13)
    time.sleep(.85)
    t.pr('unlocked',t.text(r))
    assert 'locked.pdf' in t.text(r)
    chord(r,9)
    assert t.visible(n)
    close_pair(np,rp,n)


def tray():
    t.os.environ['SKYLEAF_TEST_TRAY']='1'
    try:
        np,n,rp,r,folder=pair('clock')
    finally:
        t.os.environ.pop('SKYLEAF_TEST_TRAY',None)
    t.msg(r,0x112,0xf020)
    iconic=bind(u,'IsIconic',B,P)
    until(lambda:iconic(r))
    t.msg(r,0x112,0xf120)
    until(lambda:not iconic(r))
    chord(r,9)
    assert t.visible(n)
    tray_windows=[]
    @t.cbtype
    def callback(h,_):
        if t.pid(h)==np.pid:
            buf=C.create_unicode_buffer(256)
            t.getclass(h,buf,256)
            if buf.value=='SkyleafNotesTray':
                tray_windows.append(h)
        return True
    t.enum(t.desk,callback,0)
    assert len(tray_windows)==1
    t.msg(n,273,137)
    assert not t.visible(n) and not t.visible(r)
    t.msg(tray_windows[0],0x8007,1,0x202)
    until(lambda:t.visible(n))
    chord(t.body(np,n),9)
    assert t.visible(r) and not t.visible(n)
    t.msg(tray_windows[0],0x8007,1,0x202)
    until(lambda:t.visible(n) and not t.visible(r))
    t.pr('minimize, restore, tray hide, tray while parked')
    close_pair(np,rp,n)


def undo():
    np,n,rp,r,folder=pair('index')
    chord(r,78)
    assert t.visible(n)
    t.msg(t.body(np,n),258,ord('K'),1)
    chord(t.body(np,n),9)
    assert t.text(t.body(np,n)).startswith('Weekend')
    chord(t.body(np,n),87)
    assert t.text(t.body(np,n))=='K'
    t.msg(n,273,107)
    time.sleep(.18)
    assert t.text(t.body(np,n)).startswith('Weekend')
    chord(t.body(np,n),9)
    t.pr('undo old slot',t.text(r),t.visible(r))
    assert t.visible(r) and 'guide.pdf' in t.text(r)
    close_pair(np,rp,r)




def suspend_while(pi,hwnd,operation):
    t.guard(hwnd)
    assert t.pid(hwnd)==pi.pid
    thread=bind(k,'OpenThread',P,D,B,D)(0x802,False,t.getpid(hwnd,None))
    assert thread
    try:
        assert bind(k,'GetProcessIdOfThread',D,P)(thread)==pi.pid and t.owned(pi)
        assert bind(k,'SuspendThread',D,P)(thread)==0
        try:
            operation()
        finally:
            if t.owned(pi):
                bind(k,'ResumeThread',D,P)(thread)
    finally:
        t.close(thread)


def dying():
    for kill_notes in (False, True):
        np,n,rp,r,folder=pair('interrupted-'+str(kill_notes))
        if kill_notes:
            hover(rp,r)
            def interrupt_note():
                press(rp,r,t.px(r,128))
                time.sleep(.1)
                assert t.visible(r) and not t.visible(n)
                assert t.owned(np) and t.kill(np.process,61)
                assert t.wait(np.process,3000)==0
            suspend_while(np,n,interrupt_note)
            time.sleep(.5)
            assert t.visible(r) and 'photo.jpg' in t.text(r)
            t.clean_close(rp,r)
        else:
            chord(r,9)
            e=t.body(np,n)
            t.msg(e,258,ord('M'),1)
            hover(np,n)
            def interrupt_reader():
                press(np,n,t.px(n,312))
                time.sleep(.1)
                assert t.visible(n) and not t.visible(r)
                assert t.owned(rp) and t.kill(rp.process,62)
                assert t.wait(rp.process,3000)==0
            suspend_while(rp,r,interrupt_reader)
            time.sleep(.5)
            assert t.visible(n) and 'M' in t.text(e)
            t.clean_close(np,n)
            assert 'M' in (folder/'route.txt').read_text(encoding='utf-8-sig')
    t.pr('each receiving host killed before its first frame')

def kill_vote():
    close_votes("notes")
    close_votes("reader")


def drop_files(h,paths):
    import struct
    t.guard(h)
    body=struct.pack('<IiiII',20,65,55,0,1)+('\0'.join(map(str,paths))+'\0\0').encode('utf-16-le')
    alloc=bind(k,'GlobalAlloc',P,I,t.WP)(0x42,len(body))
    assert alloc
    raw=bind(k,'GlobalLock',P,P)(alloc)
    assert raw
    C.memmove(raw,body,len(body))
    bind(k,'GlobalUnlock',I,P)(alloc)
    assert t.post(h,0x233,alloc,0)


def drop():
    job,np,n,folder,_=launch('drop',('note',))
    time.sleep(.4)
    second=folder/'Spare.txt'
    second.write_text('Clouds')
    drop_files(n,[t.fixtures['pdf'],second,t.fixtures['photo']])
    time.sleep(.8)
    rp=until(lambda:peer(job,np),2)
    r=until(lambda:next((h for h,c in t.windows(rp).items() if c=='Zed::Window'),None))
    until(lambda:not t.visible(n))
    chord(r,9,True)
    assert t.visible(n) and t.text(t.body(np,n))=='Clouds'
    chord(t.body(np,n),9,True)
    assert t.visible(r) and 'guide.pdf' in t.text(r)
    close_pair(np,rp,r)
    t.pr('native drop order retained')


def last_text():
    np,n,rp,r,folder=pair('last-note',('note','photo'))
    chord(r,9)
    assert t.visible(n)
    chord(t.body(np,n),87)
    until(lambda:t.visible(r) and not t.visible(n),8)
    chord(r,78)
    m=until(lambda:visible_note(np))
    e=t.body(np,m)
    assert t.text(e)==''
    t.msg(e,258,ord('Q'),1)
    chord(e,9)
    assert t.visible(r)
    chord(r,9)
    assert t.visible(m) and t.text(t.body(np,m))=='Q'
    close_pair(np,rp,m)
    t.pr('last text expired and another was added')


def drag(pi,h,index,target=None,to=0):
    hover(pi,h)
    x=t.px(h,128+184*index)
    y=t.px(h,21)
    a,b,_,_=t.client(h)
    if target:
        i,j,_,_=t.client(target)
        end=t.point(i+t.px(target,128+184*to)-a,j+t.px(target,21)-b)
    else:
        end=t.point(-65,140)
    t.hit(h,x,y,1,'drag tab')
    t.msg(h,0x201,1,t.point(x,y))
    t.msg(h,0x200,1,t.point(x-16,y+3))
    t.msg(h,0x200,1,end)
    t.msg(h,0x202,0,end)

def readwin(pi):
    return next((h for h,c in t.windows(pi).items() if c=='Zed::Window'),None)

def two_notes(tag):
    job,np,n,folder,_=launch(tag,('note',))
    time.sleep(.3)
    t.sizeclient(n,t.px(n,800),t.px(n,450),50,160)
    p2=run_copy(job,folder,['--new-note'])
    h2=until(lambda:visible_note(p2))
    time.sleep(.3)
    t.sizeclient(h2,t.px(h2,800),t.px(h2,450),1500,160)
    chord(t.body(np,n),78)
    e=t.body(np,n)
    for c in 'Tab transfer':
        t.msg(e,258,ord(c),1)
    t.msg(e,177,3,7)
    assert t.text(e)=='Tab transfer'
    return job,np,n,p2,h2,folder,e

def drag_draft():
    job,np,n,p2,h2,folder,e=two_notes('notemove')
    drag(np,n,1,h2)
    time.sleep(1.0)
    t.pr('two independent editors, saved draft and selection')
    assert t.text(t.body(p2,h2))=='Tab transfer'
    assert t.text(t.body(np,n)).startswith('Weekend')
    assert t.msg(t.body(p2,h2),176)&0xffffffff==3+(7<<16)
    t.clean_close(np,n)
    t.clean_close(p2,h2)

def detached():
    np,n,rp,r,folder=pair('tear')
    job=jobs[-1]
    t.sizeclient(r,t.px(r,800),t.px(r,450),1500,160)
    drag(rp,r,0)
    p2=until(lambda:peer(job,np,[rp.pid]))
    h2=until(lambda:visible_note(p2))
    until(lambda:'route.txt' in t.text(h2))
    assert t.text(t.body(p2,h2)).startswith('Weekend')
    time.sleep(.45)
    t.pr('detached',t.text(h2),t.text(r))
    assert t.visible(r) and not t.visible(n)
    chord(r,9)
    assert t.visible(r) and 'guide.pdf' in t.text(r)
    t.clean_close(p2,h2)
    close_pair(np,rp,r)


def across():
    np,n,rp,r,folder=pair('across')
    job=jobs[-1]
    t.sizeclient(r,t.px(r,800),t.px(r,450),50,160)
    p2=run_copy(job,folder,['--new-note'])
    h2=until(lambda:visible_note(p2))
    time.sleep(.4)
    t.sizeclient(h2,t.px(h2,800),t.px(h2,450),1500,160)
    t.msg(t.body(p2,h2),258,ord('Y'),1)
    drag(rp,r,1,h2,2)
    q=until(lambda:peer(job,np,[rp.pid,p2.pid]))
    hq=until(lambda:readwin(q))
    time.sleep(.7)
    t.pr('pdf in text',t.text(hq),t.text(r))
    assert 'guide.pdf' in t.text(hq)
    chord(hq,9)
    assert t.visible(h2) and t.text(t.body(p2,h2))=='Y'
    chord(t.body(p2,h2),9)
    assert t.visible(hq)
    drag(rp,r,0,hq,1)
    until(lambda:t.visible(h2))
    time.sleep(.6)
    assert t.text(t.body(p2,h2)).startswith('Weekend')
    t.pr('text onto paired reader',t.text(h2),t.text(r))
    chord(t.body(p2,h2),9)
    assert t.visible(hq)
    drag(q,hq,1,r)
    until(lambda:t.visible(n))
    time.sleep(.5)
    assert t.text(t.body(np,n)).startswith('Weekend')
    t.pr('text back to reader')
    close_pair(np,rp,n)
    close_pair(p2,q,hq)


def interrupt_moves():
    style=bind(u,'GetWindowLongW',I,P,I)
    for kill_source in [False,True]:
        job,np,n,p2,h2,folder,e=two_notes('abort'+str(kill_source))
        def interrupt():
            drag(np,n,1,h2)
            until(lambda:style(e,-16)&0x800,1)
            t.pr('read-only while pending')
            pi=np if kill_source else p2
            assert t.owned(pi) and t.kill(pi.process,66)
            assert t.wait(pi.process,3000)==0
        suspend_while(p2,h2,interrupt)
        time.sleep(.5)
        drafts=[p for p in (folder/'Skyleaf').rglob('*.txt') if 'Tab transfer' in p.read_text(encoding='utf8',errors='replace')]
        assert len(drafts)==1,drafts
        if kill_source:
            assert t.text(t.body(p2,h2))==''
            t.clean_close(p2,h2)
        else:
            until(lambda:not style(e,-16)&0x800,10)
            assert t.text(e)=='Tab transfer'
            t.msg(e,177,12,12)
            t.msg(e,258,ord('!'),1)
            assert t.text(e)=='Tab transfer!'
            t.clean_close(np,n)
            assert 'Tab transfer!' in drafts[0].read_text(encoding='utf8')
        t.pr('killed source' if kill_source else 'killed destination','draft retained')


def drag_media():
    np,n,rp,r,folder=pair('drag-media')
    t.sizeclient(r,t.px(r,800),t.px(r,450),1500,160)
    chord(r,9,True)
    assert 'guide.pdf' in t.text(r)
    chord(r,48)
    chord(r,82)
    time.sleep(.75)
    a,b,w,d=t.client(r)
    t.msg(r,0x20a,(-360&0xffff)<<16,t.point(a+w//2,b+d//2))
    time.sleep(1.0)
    def snapshot(h):
        time.sleep(.8)
        return t.capture(h,'client').convert('RGB').crop((w//3,d//3,2*w//3,2*d//3))
    before=snapshot(r)
    drag(rp,r,1)
    q=until(lambda:next((h for h,c in t.windows(rp).items() if c=='Zed::Window' and h!=r),None))
    time.sleep(.8)
    t.pr('desktop',t.text(r),t.text(q))
    assert 'guide.pdf' in t.text(q) and 'photo.jpg' in t.text(r)
    t.sizeclient(q,w,d,40,160)
    after=snapshot(q)
    from PIL import ImageStat,ImageChops
    diff=max(ImageStat.Stat(ImageChops.difference(before,after)).mean)
    t.pr('PDF with page scroll, actual zoom, rotation, mean difference',diff)
    assert diff<1
    drag(rp,r,1,q)
    until(lambda:t.visible(n))
    time.sleep(.7)
    t.pr('photo to pdf',t.text(q),t.text(n))
    assert 'photo.jpg' in t.text(q)
    chord(q,9)
    assert 'guide.pdf' in t.text(q)
    t.post(q,16,0,0)
    time.sleep(.5)
    close_pair(np,rp,n)

def shell_button():
    np,n,rp,r,folder=pair('shell')
    iconic=bind(u,'IsIconic',B,P)
    assert parked(n) and shown(n) and t.text(n)==t.text(r)
    t.msg(n,0x112,0xf020)
    until(lambda:iconic(r))
    t.msg(n,0x112,0xf120)
    until(lambda:not iconic(r))
    t.msg(n,6,1,r)
    until(lambda:iconic(r))
    t.msg(n,6,1,0)
    until(lambda:not iconic(r))
    time.sleep(.4)
    assert t.text(n)==t.text(r) and t.visible(r)
    close_pair(np,rp,n)
    t.pr('taskbar shell minimize, restore, activation and close')


def refused():
    import make_test_pdf
    t.fixtures['dirty']=t.root/'dirty.pdf'
    t.fixtures['dirty'].write_bytes(make_test_pdf.form_pdf())
    np,n,rp,r,folder=pair('refuse-move',('note','dirty'))
    job=jobs[-1]
    time.sleep(.5)
    _,_,w,d=t.client(r)
    scale=min(d/842,w/595)
    press(rp,r,round(w/2+(81-297.5)*scale),round(d/2+(421-561)*scale))
    until(lambda:t.text(r).startswith('*'))
    drag(rp,r,1)
    time.sleep(.7)
    assert t.text(r).startswith('*') and list(t.windows(rp).values()).count('Zed::Window')==1
    chord(r,9)
    e=t.body(np,n)
    t.msg(e,177,0,0)
    t.msg(e,258,ord('Z'),1)
    file=folder/'route.txt'
    file.write_text('External revision',encoding='utf8')
    drag(np,n,0)
    time.sleep(.6)
    assert t.visible(n) and t.text(e).startswith('ZWeekend')
    assert file.read_text()=='External revision'
    assert peer(job,np,[rp.pid]) is None
    t.pr('PDF edits and conflicting text retained')
    # Test-only job, with deliberately unsaved edits, no modal interaction.
    for pi in (np,rp):
        if t.owned(pi):assert t.kill(pi.process,60)

def note_reader():
    job,np,n,p2,h2,folder,e=two_notes('fresh-reader')
    t.clean_close(p2,h2)
    pdf=folder/'file with spaces.pdf'
    t.shutil.copyfile(t.fixtures['pdf'],pdf)
    rp=run_copy(job,folder,[pdf])
    r=until(lambda:readwin(rp))
    time.sleep(.4)
    t.sizeclient(r,t.px(r,800),t.px(r,450),1500,160)
    drag(np,n,1,r,2)
    q=until(lambda:peer(job,np,[rp.pid,p2.pid]))
    hq=until(lambda:visible_note(q))
    time.sleep(.6)
    assert t.text(t.body(q,hq))=='Tab transfer' and t.text(t.body(np,n)).startswith('Weekend')
    assert shown(r) and parked(r)
    assert t.text(hq)==t.text(r)
    chord(t.body(q,hq),9)
    assert t.visible(r) and not t.visible(hq) and 'file with spaces.pdf' in t.text(r)
    t.pr('text to single reader, owner still reader')
    t.clean_close(np,n)
    close_pair(q,rp,r)


def long_move():
    job,np,n,folder,_=launch('long-move',('note',))
    more=folder/'memo.txt'
    more.write_text(''.join(f'Line {i} abc\n' for i in range(140)),encoding='utf8')
    time.sleep(.35)
    t.sizeclient(n,t.px(n,800),t.px(n,420),50,100)
    chord(t.body(np,n),78)
    e=t.body(np,n)
    lines=''.join(f'Long {i} abc\r' for i in range(120))
    value=C.create_unicode_buffer(lines)
    t.msg(e,0xC,0,C.addressof(value))
    t.msg(e,177,500,510)
    t.msg(e,182,0,36-t.msg(e,206))
    line=t.msg(e,206)
    assert line>10
    p2=run_copy(job,folder,[more])
    h2=until(lambda:visible_note(p2))
    time.sleep(.35)
    t.sizeclient(h2,t.px(h2,800),t.px(h2,420),1500,100)
    drag(np,n,1,h2)
    time.sleep(.8)
    target=t.body(p2,h2)
    t.pr('long transfer, first line',line,t.msg(target,206))
    assert t.text(target).startswith('Long 0') and t.msg(target,206)==line
    assert t.msg(target,176)==500+(510<<16)
    t.clean_close(np,n)
    t.clean_close(p2,h2)


def preserved_date():
    job,np,n,p2,h2,folder,e=two_notes('same-metadata')
    source=folder/'route.txt'
    info=source.stat()
    original=source.read_bytes()
    assert b'Weekend' in original
    changed=original.replace(b'Weekend',b'Tuesday')
    source.write_bytes(changed)
    t.os.utime(source,ns=(info.st_atime_ns,info.st_mtime_ns))
    drag(np,n,0,h2)
    time.sleep(.75)
    assert t.text(t.body(p2,h2))==''
    assert source.read_bytes()==changed
    chord(e,9)
    assert t.text(t.body(np,n)).startswith('Weekend')
    t.clean_close(np,n)
    t.clean_close(p2,h2)
    t.pr('same timestamp and size, changed text refused')


def same_thread():
    job,np,n,folder,_=launch('same-thread',('note',))
    time.sleep(.35)
    t.sizeclient(n,t.px(n,800),t.px(n,450),30,150)
    chord(t.body(np,n),78)
    t.msg(t.body(np,n),258,ord('B'),1)
    chord(t.body(np,n),78,True)
    h=until(lambda:next((k for k,v in t.windows(np).items() if k!=n and v=='SkyleafNote'),None))
    t.sizeclient(h,t.px(h,800),t.px(h,450),1500,150)
    chord(t.body(np,n),78)
    t.msg(t.body(np,n),258,ord('C'),1)
    drag(np,n,1,h,2)
    until(lambda:t.text(t.body(np,h))=='C')
    time.sleep(.25)
    assert t.text(t.body(np,n)).startswith('Weekend')
    chord(t.body(np,h),9)
    assert t.text(t.body(np,h))=='B'
    t.post(h,16,0,0)
    time.sleep(.4)
    t.clean_close(np,n)
    t.pr('same UI thread, different windows')

def active_last():
    np,n,rp,r,folder=pair('active-last',('note','pdf'))
    job=jobs[-1]
    t.sizeclient(r,t.px(r,800),t.px(r,450),1500,150)
    chord(r,9)
    until(lambda:t.visible(n))
    drag(np,n,0)
    p2=until(lambda:peer(job,np,[rp.pid]))
    h2=until(lambda:visible_note(p2))
    until(lambda:'route.txt' in t.text(h2))
    until(lambda:t.visible(r) and not t.visible(n))
    time.sleep(.4)
    assert 'guide.pdf' in t.text(r) and not t.visible(n)
    chord(r,78)
    until(lambda:t.visible(n))
    assert not t.text(t.body(np,n))
    time.sleep(.2)
    t.clean_close(p2,h2)
    close_pair(np,rp,n)
    t.pr('active last text moved, remaining PDF can still add text')


def repeated():
    job,np,n,p2,h2,folder,e=two_notes('repeat')
    other=t.body(p2,h2)
    t.msg(other,258,ord('B'),1)
    left=(np,n)
    right=(p2,h2)
    expected='Tab transfer'
    for i in range(8):
        a,h=left
        b,g=right
        e=t.body(a,h)
        assert t.text(e)==expected
        t.msg(e,177,len(expected),len(expected))
        t.msg(e,258,ord('0')+i,1)
        expected+=str(i)
        drag(a,h,1,g,2)
        until(lambda:expected in t.text(g))
        time.sleep(.25)
        assert t.text(t.body(b,g))==expected
        assert t.text(t.body(a,h))!=expected
        left,right=right,left
    t.clean_close(np,n)
    t.clean_close(p2,h2)
    assert len([p for p in (folder/'Skyleaf').rglob('*.txt') if expected in p.read_text(encoding='utf8',errors='replace')])==1
    t.pr('eight alternating moves, edits and single saved copy verified')


def signal_host(pi,offset):
    h=None
    find=bind(u,'FindWindowExW',P,P,P,P,P)
    while True:
        h=find(P(-3),h,None,None)
        assert h
        if t.pid(h)==pi.pid:
            buf=C.create_unicode_buffer(128)
            t.getclass(h,buf,128)
            if buf.value.startswith('Skyleaf.Theme.'):
                t.guard(h)
                assert t.post(h,0x8000+offset,0,0)
                return


def update():
    np,n,rp,r,folder=pair('update')
    job=jobs[-1]
    cfg=folder/'Skyleaf/settings.txt'
    cfg.write_text('updates=0\nrecent=0\ntheme=dark\n')
    signal_host(np,57)
    signal_host(rp,57)
    time.sleep(.3)
    chord(r,9)
    im=t.capture(n,'client').convert('L')
    assert im.getpixel((12,im.height//2))<100
    chord(t.body(np,n),78)
    e=t.body(np,n)
    t.msg(e,258,ord('Z'),1)
    chord(e,9,True)
    assert t.visible(r)
    signal_host(np,58)
    assert t.wait(np.process,5000)==0
    new=until(lambda:peer(job,np,(rp.pid,)))
    m=until(lambda:visible_note(new))
    time.sleep(.35)
    assert len([c for c in t.windows(new).values() if c=='SkyleafNote'])==1
    assert t.text(t.body(new,m))=='Z'
    chord(t.body(new,m),9)
    assert t.text(t.body(new,m)).startswith('Weekend')
    chord(t.body(new,m),9)
    assert t.text(t.body(new,m))=='Z'
    t.clean_close(new,m)
    t.clean_close(rp,r)
    t.pr('dark theme, parked update, both text tabs once')


def metrics():
    psapi=C.WinDLL('psapi')
    query=bind(psapi,'GetProcessMemoryInfo',B,P,P,D)
    times=bind(k,'GetProcessTimes',B,P,P,P,P,P)
    def stat(pi):
        assert t.owned(pi)
        h=bind(k,'OpenProcess',P,D,B,D)(0x1010,False,pi.pid)
        assert h
        try:
            data=(C.c_uint64*10)()
            data[0]=C.sizeof(data)
            assert query(h,R(data),C.sizeof(data))
            born,ended,syscpu,user=(C.c_uint64() for _ in range(4))
            assert times(h,R(born),R(ended),R(syscpu),R(user))
            return data[2],data[9],(syscpu.value+user.value)/1e7
        finally:
            t.close(h)
    current=t.exe
    base=t.repo/'target/lab/pair5/skyleaf.exe'
    for kind in ['note','pdf','both']:
        candidates=[current]
        if kind=='note' and base.is_file() and base.resolve()==base:
            candidates.insert(0,base)
        for build in candidates:
            t.exe=build
            samples=[]
            painted=[]
            for i in range(7):
                tag=f'perf-{build.parent.name}-{kind}-{i}'
                job,p,h,folder,ms=launch(tag,('note','pdf') if kind=='both' else (kind,))
                procs=[p]
                if kind=='both':
                    b=until(lambda:peer(job,p))
                    procs.append(b)
                    h=until(lambda:next((x for x,c in t.windows(b).items() if c=='Zed::Window'),None))
                    until(lambda:visible_note(p) is None)
                    ms=(time.perf_counter()-started[job])*1000
                if kind=='note':
                    assert t.text(t.body(p,h)).startswith('Weekend')
                samples.append(round(ms,2))
                def content():
                    im=t.capture(h,'client')
                    if im is None:return False
                    w,d=im.size
                    if kind=='note':
                        band=im.crop((10,10,w-10,min(d,200))).convert('L').histogram()
                        return sum(band[:130])>90 and sum(band[215:])>1000
                    # The blue ridge and orange cliff in our PDF occupy
                    # much of the centre, even when the rails are hidden.
                    area=im.crop((w//3,d//4,2*w//3,d//2)).convert('RGB')
                    return sum(1 for y in range(0,area.height,8) for x in range(0,area.width,8)
                               if abs(area.getpixel((x,y))[0]-area.getpixel((x,y))[2])>28)>70
                until(content)
                painted.append(round(1000*(time.perf_counter()-started[job]),2))
                time.sleep(.35)
                if kind!='both':
                    assert peer(job,p) is None
                if i==6:
                    time.sleep(4)
                    def total():
                        return [sum(vals) for vals in zip(*(stat(pi) for pi in procs))]
                    ws,private,previous=total()
                    start=time.perf_counter()
                    time.sleep(10)
                    pct=100*(total()[2]-previous)/(time.perf_counter()-start)
                    t.pr(kind,build.parent.name,'median ms',median(samples[1:]),'content ms',median(painted[1:]),'WS MiB',round(ws/2**20,1),
                         'private MiB',round(private/2**20,1),'CPU one core %',round(pct,2),samples,painted)
                if kind=='both':
                    close_pair(p,b,h)
                else:
                    t.clean_close(p,h)
    t.exe=current

try:
    if sys.argv[1:]==["--timing"]:
        measure()
    elif sys.argv[1:]==["--metrics"]:
        metrics()
    elif sys.argv[1:]==["--ipc"]:
        # Requires cargo build --release --features test-harness. In a
        # shipping build SKYLEAF_NEW_WINDOW deliberately disables forwarding.
        ipc()
        groups()
        tray()
    elif sys.argv[1:]:
        raise SystemExit("Use --metrics, --timing, --ipc or no options")
    else:
        solo()
        sequence()
        order()
        placement()
        glass()
        media()
        close_votes()
        crashes()
        stalled()
        overlap()
        rejoin()
        undo()
        last_text()
        shell_button()
        active_last()
        same_thread()
        detached()
        drag_draft()
        long_move()
        across()
        note_reader()
        drag_media()
        refused()
        preserved_date()
        interrupt_moves()
        repeated()
        rapid()
        password()
        dialogs()
        drop()
        update()
        dying()
        kill_vote()
finally:
    for job in jobs:
        bind(k,'TerminateJobObject',B,P,I)(job,1)
        t.close(job)
    t.finish()
