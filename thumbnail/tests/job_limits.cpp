// Disposable stand-in for the decoder, used only next to a test copy of the
// production COM DLL. An actual Windows job must deny the excess allocation and
// terminate the sleeping process before the caller resumes.
#define UNICODE
#include <windows.h>
#include <cwchar>
#include <string>
int wmain(int argc,wchar_t** argv) {
    if (argc!=4) return 1;
    wchar_t mode[32]{};
    GetEnvironmentVariableW(L"SKYLEAF_TEST_JOB",mode,32);
    if (!wcscmp(mode,L"sleep")) { Sleep(30000); return 1; }
    if (wcscmp(mode,L"memory") && wcscmp(mode,L"dimensions")) return 1;
    bool limits=!wcscmp(mode,L"memory");
    if (limits) {
        void* excess=VirtualAlloc(nullptr,256ull*1024*1024,MEM_RESERVE|MEM_COMMIT,PAGE_READWRITE);
        if (excess) { VirtualFree(excess,0,MEM_RELEASE); return 1; }
    }
    std::wstring name=std::wstring(L"Local\\SkyleafThumb-")+argv[2];
    HANDLE map=OpenFileMappingW(FILE_MAP_WRITE,FALSE,name.c_str());
    if (!map) return 1;
    DWORD* words=(DWORD*)MapViewOfFile(map,FILE_MAP_WRITE,0,0,0);
    if (!words) return 1;
    words[1]=limits?1:0xffffffff; words[2]=1; words[3]=1;
    UnmapViewOfFile(words); CloseHandle(map);
    return 0;
}
