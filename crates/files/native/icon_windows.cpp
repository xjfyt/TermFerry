#define NOMINMAX
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <objbase.h>
#include <shellapi.h>
#include <cstring>

static size_t render_icon(HICON icon, unsigned char *out, size_t capacity) {
    constexpr int edge = 32;
    BITMAPFILEHEADER file = {};
    BITMAPV5HEADER info = {};
    info.bV5Size = sizeof(info);
    info.bV5Width = edge;
    info.bV5Height = -edge;
    info.bV5Planes = 1;
    info.bV5BitCount = 32;
    info.bV5Compression = BI_BITFIELDS;
    info.bV5SizeImage = edge * edge * 4;
    info.bV5RedMask = 0xff0000;
    info.bV5GreenMask = 0xff00;
    info.bV5BlueMask = 0xff;
    info.bV5AlphaMask = 0xff000000;
    info.bV5CSType = LCS_sRGB;
    file.bfType = 0x4d42;
    file.bfOffBits = sizeof(file) + sizeof(info);
    file.bfSize = file.bfOffBits + info.bV5SizeImage;
    if (file.bfSize > capacity) return 0;
    HDC dc = CreateCompatibleDC(nullptr);
    if (!dc) return 0;
    void *pixels = nullptr;
    HBITMAP bitmap = CreateDIBSection(dc, reinterpret_cast<BITMAPINFO*>(&info),
                                    DIB_RGB_COLORS, &pixels, nullptr, 0);
    size_t used = 0;
    if (bitmap) {
        HGDIOBJ old = SelectObject(dc, bitmap);
        std::memset(pixels, 0, info.bV5SizeImage);
        if (old && DrawIconEx(dc, 0, 0, icon, edge, edge, 0, nullptr, DI_NORMAL)) {
            GdiFlush();
            std::memcpy(out, &file, sizeof(file));
            std::memcpy(out + sizeof(file), &info, sizeof(info));
            std::memcpy(out + file.bfOffBits, pixels, info.bV5SizeImage);
            used = file.bfSize;
        }
        if (old) SelectObject(dc, old);
        DeleteObject(bitmap);
    }
    DeleteDC(dc);
    return used;
}

extern "C" size_t tf_extension_icon(const char *ext, unsigned char *out, size_t capacity) {
    wchar_t sample[32] = L"file.";
    if (!MultiByteToWideChar(CP_UTF8, MB_ERR_INVALID_CHARS, ext, -1, sample + 5, 27)) return 0;
    HRESULT hr = CoInitializeEx(nullptr, COINIT_MULTITHREADED);
    if (FAILED(hr) && hr != RPC_E_CHANGED_MODE) return 0;
    SHFILEINFOW item = {};
    size_t used = 0;
    if (SHGetFileInfoW(sample, FILE_ATTRIBUTE_NORMAL, &item, sizeof(item),
                        SHGFI_USEFILEATTRIBUTES | SHGFI_ICON | SHGFI_LARGEICON)) {
        used = render_icon(item.hIcon, out, capacity);
        DestroyIcon(item.hIcon);
    }
    if (SUCCEEDED(hr)) CoUninitialize();
    return used;
}
