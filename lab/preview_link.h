#pragma once
#include <windows.h>
#include <string>

// One UI subscriber per capture session. Pixels never enter this mapping.
// Publish a new texture name last, after its dimensions and mutex are ready.
struct alignas(8) PreviewLink {
    volatile LONG64 token, heartbeat;
    volatile LONG rate;
    LONG width, height;
    LONG desktop; // Uses the whole screen instead of the clip framing.
};
struct PreviewMap {
    HANDLE file{};
    PreviewLink* link{};
    std::wstring name;
    PreviewMap() = default;
    PreviewMap(const PreviewMap&) = delete;
    ~PreviewMap() {
        if (link) UnmapViewOfFile(link);
        if (file) CloseHandle(file);
    }
    bool connect(const std::wstring& prefix, bool create) {
        name = prefix + L"-preview";
        if (create) {
            file = CreateFileMappingW(INVALID_HANDLE_VALUE,nullptr,PAGE_READWRITE,0,sizeof(PreviewLink),name.c_str());
            if (!file || GetLastError()==ERROR_ALREADY_EXISTS) return false;
        } else {
            file = OpenFileMappingW(FILE_MAP_READ|FILE_MAP_WRITE,FALSE,name.c_str());
            if (!file) return false;
        }
        link = static_cast<PreviewLink*>(MapViewOfFile(file,FILE_MAP_READ|FILE_MAP_WRITE,0,0,sizeof(PreviewLink)));
        return link != nullptr;
    }
    std::wstring texture(LONG64 id) const { return name + L"-" + std::to_wstring(id); }
};
