"""Direct native COM probe; loads the actual release DLL without registering it.
python thumbnail/tests/probe.py <DLL> <path> [width] [optional-output-raw-BGRA]
"""
import ctypes as c
from ctypes import wintypes as w
import json
import pathlib
import sys
import time
import uuid

ptr = c.c_void_p
hr = c.c_long
GUID = c.c_ubyte * 16
def guid(text):
    return GUID.from_buffer_copy(uuid.UUID(text).bytes_le)
def checked(result):
    if result < 0:
        raise OSError(f"HRESULT 0x{result & 0xffffffff:08x}")
def method(obj, slot, result, *types):
    vtable = c.cast(obj, c.POINTER(c.POINTER(ptr))).contents
    return c.WINFUNCTYPE(result, ptr, *types)(vtable[slot])
def release(obj):
    if obj.value:
        method(obj, 2, w.ULONG)(obj)
class Bitmap(c.Structure):
    _fields_ = [('type',w.LONG),('width',w.LONG),('height',w.LONG),('stride',w.LONG),
                ('planes',w.WORD),('bpp',w.WORD),('pixels',ptr)]
def probe(dll_path, source, edge, output=None):
    dll = c.WinDLL(str(pathlib.Path(dll_path).resolve()))
    get = dll.DllGetClassObject
    get.argtypes = [c.POINTER(GUID), c.POINTER(GUID), c.POINTER(ptr)]
    ole = c.OleDLL('ole32')
    shell = c.WinDLL('shlwapi')
    open_stream = shell.SHCreateStreamOnFileEx
    open_stream.argtypes = [w.LPCWSTR,w.DWORD,w.DWORD,w.BOOL,ptr,c.POINTER(ptr)]
    gdi = c.WinDLL('gdi32')
    gdi.GetObjectW.argtypes=[ptr,c.c_int,ptr]
    gdi.DeleteObject.argtypes=[ptr]
    class_id=guid('b971c38a-ff20-46a7-93b4-a19cee440059')
    fc_id=guid('00000001-0000-0000-c000-000000000046')
    init_id=guid('b824b49d-22ac-4161-ac8a-9916e8fa3f7f')
    provider_id=guid('e357fccd-a995-4576-b01f-234630154e96')
    checked(ole.CoInitializeEx(None,0))  # the registered free-threaded COM server runs in the MTA
    factory,init,provider,stream,bitmap=(ptr() for _ in range(5))
    try:
        checked(get(c.byref(class_id), c.byref(fc_id), c.byref(factory)))
        checked(method(factory,3,hr,ptr,ptr,ptr)(factory,None,c.byref(init_id),c.byref(init)))
        checked(open_stream(str(pathlib.Path(source).resolve()), 0x40,0,False,None,c.byref(stream)))
        checked(method(init,3,hr,ptr,w.DWORD)(init,stream,0))
        checked(method(init,0,hr,ptr,ptr)(init,c.byref(provider_id),c.byref(provider)))
        mode = c.c_int()
        now = time.perf_counter()
        result = method(provider,3,hr,w.UINT,ptr,ptr)(provider,edge,c.byref(bitmap),c.byref(mode))
        elapsed = (time.perf_counter()-now)*1000
        data = dict(file=str(source),edge=edge,ms=round(elapsed,2),hr=f"{result & 0xffffffff:08x}")
        if result >= 0:
            info=Bitmap()
            assert gdi.GetObjectW(bitmap,c.sizeof(info),c.byref(info)) and info.bpp==32
            data.update(width=info.width,height=info.height,alpha=mode.value)
            if output:
                pathlib.Path(output).write_bytes(c.string_at(info.pixels,info.stride*info.height))
        return data
    finally:
        if bitmap: gdi.DeleteObject(bitmap)
        for obj in [provider, init, factory, stream]: release(obj)
        assert dll.DllCanUnloadNow()==0
        ole.CoUninitialize()
if __name__=="__main__":
    print(json.dumps(probe(sys.argv[1],sys.argv[2],int(sys.argv[3]) if len(sys.argv)>3 else 256,
                           sys.argv[4] if len(sys.argv)>4 else None)))
