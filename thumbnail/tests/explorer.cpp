// Native Explorer folder view, restricted to the supplied fixture directory on a
// new, invisible desktop. Explorer never navigates or changes a user's open window.
// Build in a VS developer prompt: cl /EHsc /std:c++17 explorer.cpp /link
// ole32.lib shell32.lib shlwapi.lib user32.lib gdi32.lib uuid.lib
// explorer.exe <absolute-fixture-directory> <capture.bmp> <absolute-pdf-in-folder>
#define UNICODE
#define _UNICODE
#include <windows.h>
#include <shlobj.h>
#include <shlwapi.h>
#include <thumbcache.h>
#include <wrl/client.h>
#include <cstdio>
#include <vector>
using Microsoft::WRL::ComPtr;
static bool capture(HWND window, const wchar_t* filename) {
    RECT r{}; GetClientRect(window,&r);
    const int w=r.right, h=r.bottom;
    BITMAPINFO bmi{};
    auto& hdr=bmi.bmiHeader;
    hdr.biSize=sizeof(hdr); hdr.biWidth=w; hdr.biHeight=-h; hdr.biPlanes=1; hdr.biBitCount=32;
    HDC dc=CreateCompatibleDC(nullptr);
    void* pixels=nullptr;
    HBITMAP bmp=CreateDIBSection(dc,&bmi,DIB_RGB_COLORS,&pixels,nullptr,0);
    HGDIOBJ old=SelectObject(dc,bmp);
    BOOL ok=PrintWindow(window,dc,3);
    if (ok && pixels) {
        BITMAPFILEHEADER file{};
        file.bfType=0x4d42; file.bfOffBits=sizeof(file)+sizeof(hdr); file.bfSize=file.bfOffBits+w*h*4;
        FILE* f=nullptr;
        if (!_wfopen_s(&f,filename,L"wb")) {
            fwrite(&file,sizeof(file),1,f); fwrite(&hdr,sizeof(hdr),1,f); fwrite(pixels,4,w*h,f); fclose(f);
        } else { ok=FALSE; }
    } else { ok=FALSE; }
    SelectObject(dc,old); DeleteObject(bmp); DeleteDC(dc);
    return !!ok;
}
static void pump(DWORD ms) {
    ULONGLONG end=GetTickCount64()+ms;
    do {
        MSG msg{};
        while (PeekMessageW(&msg,nullptr,0,0,PM_REMOVE)) { TranslateMessage(&msg); DispatchMessageW(&msg); }
        MsgWaitForMultipleObjectsEx(0,nullptr,20,QS_ALLINPUT,MWMO_INPUTAVAILABLE);
    } while (GetTickCount64()<end);
}
static int view(const wchar_t* path,const wchar_t* output,const wchar_t* pdf) {
    HWND host=CreateWindowExW(WS_EX_NOACTIVATE|WS_EX_TOOLWINDOW,L"STATIC",L"Skyleaf isolated Explorer QA",WS_POPUP|WS_CLIPCHILDREN,
                              24,24,920,610,nullptr,nullptr,GetModuleHandleW(nullptr),nullptr);
    if (!host) return 4;
    RECT bounds{}; GetClientRect(host,&bounds);
    ComPtr<IExplorerBrowser> browser;
    HRESULT hr=CoCreateInstance(CLSID_ExplorerBrowser,nullptr,CLSCTX_INPROC_SERVER,IID_PPV_ARGS(&browser));
    if (FAILED(hr)) return 5;
    browser->SetOptions((EXPLORER_BROWSER_OPTIONS)(EBO_NOPERSISTVIEWSTATE|EBO_NOBORDER|EBO_NOTRAVELLOG));
    FOLDERSETTINGS settings{FVM_ICON,FWF_NOCLIENTEDGE};
    hr=browser->Initialize(host,&bounds,&settings);
    if (FAILED(hr)) return 6;
    ComPtr<IShellItem> dir;
    hr=SHCreateItemFromParsingName(path,nullptr,IID_PPV_ARGS(&dir));
    if (SUCCEEDED(hr)) hr=browser->BrowseToObject(dir.Get(),SBSP_ABSOLUTE);
    if (FAILED(hr)) return 7;
    ShowWindow(host,SW_SHOWNOACTIVATE);
    ComPtr<IFolderView2> folder;
    for (int i=0;i<50 && !folder;i++) { pump(70); browser->GetCurrentView(IID_PPV_ARGS(&folder)); }
    if (!folder || FAILED(folder->SetViewModeAndIconSize(FVM_ICON,256))) return 8;
    pump(2500);
    FOLDERVIEWMODE mode{}; int edge=0,count=0;
    folder->GetViewModeAndIconSize(&mode,&edge); folder->ItemCount(SVGIO_ALLVIEW,&count);
    bool captured=capture(host,output);
    ComPtr<IShellItem> document;
    ComPtr<IThumbnailCache> cache;
    ComPtr<ISharedBitmap> thumb;
    SIZE bitmap{};
    WTS_CACHEFLAGS flags{};
    WTS_THUMBNAILID id{};
    hr=SHCreateItemFromParsingName(pdf,nullptr,IID_PPV_ARGS(&document));
    if (SUCCEEDED(hr)) hr=CoCreateInstance(CLSID_LocalThumbnailCache,nullptr,CLSCTX_INPROC_SERVER,IID_PPV_ARGS(&cache));
    if (SUCCEEDED(hr)) hr=cache->GetThumbnail(document.Get(),256,(WTS_FLAGS)(WTS_FORCEEXTRACTION|WTS_EXTRACTDONOTCACHE),&thumb,&flags,&id);
    if (SUCCEEDED(hr)) hr=thumb->GetSize(&bitmap);
    wchar_t provider[128]={}; DWORD n=128;
    HRESULT association=AssocQueryStringW(ASSOCF_NONE,ASSOCSTR_SHELLEXTENSION,L".pdf",L"{e357fccd-a995-4576-b01f-234630154e96}",provider,&n);
    wprintf(L"icon_px=%d items=%d capture=%d cache_hr=%08lx bitmap=%ldx%ld assoc_hr=%08lx provider=%ls\n",edge,count,captured,(unsigned long)hr,bitmap.cx,bitmap.cy,(unsigned long)association,provider);
    browser->Destroy(); DestroyWindow(host);
    return captured && edge==256 && count>0 && SUCCEEDED(hr) && bitmap.cx>0 && bitmap.cy>0
        && !_wcsicmp(provider,L"{b971c38a-ff20-46a7-93b4-a19cee440059}") ? 0 : 9;
}
int wmain(int argc,wchar_t** argv) {
    if (argc!=4) return 2;
    wchar_t name[80]; swprintf_s(name,L"SkyleafThumbnailQA-%lu",GetCurrentProcessId());
    HDESK original=GetThreadDesktop(GetCurrentThreadId());
    SetProcessDPIAware();
    HDESK isolated=CreateDesktopW(name,nullptr,nullptr,0,GENERIC_ALL,nullptr);
    if (!isolated || !SetThreadDesktop(isolated)) return 3;
    if (FAILED(OleInitialize(nullptr))) return 3;
    SetErrorMode(SEM_FAILCRITICALERRORS|SEM_NOGPFAULTERRORBOX);
    int result=view(argv[1],argv[2],argv[3]);
    OleUninitialize(); SetThreadDesktop(original); CloseDesktop(isolated);
    return result;
}
