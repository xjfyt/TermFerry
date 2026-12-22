// TermFerry's synchronous, copy-only OLE drag source. The caller must own
// the UI thread and keep the Rust context alive until tf_drag_windows returns.
#define NOMINMAX
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <ole2.h>
#include <shlobj.h>

#include <algorithm>
#include <atomic>
#include <cstddef>
#include <cstring>
#include <new>
#include <string>
#include <string_view>
#include <utility>

#pragma comment(lib, "ole32.lib")
#pragma comment(lib, "shell32.lib")
#pragma comment(lib, "user32.lib")
#pragma comment(lib, "uuid.lib")

namespace {
using Prepare = int(__cdecl *)(void*);

bool drive_path(std::wstring_view path) {
    return path.size() >= 3 && path[1] == L':' && path[2] == L'\\' &&
           ((path[0] >= L'A' && path[0] <= L'Z') || (path[0] >= L'a' && path[0] <= L'z'));
}

// Snapshot names, not their contents. A drop target can retain the COM object
// after DoDragDrop returns, long after the caller has freed the UTF-8 strings.
bool snapshot(const char* const* paths, size_t count, std::wstring& names) {
    constexpr size_t max_chars = 8 * 1024 * 1024;
    if (!paths || count == 0 || count > 65536) return false;

    for (size_t i = 0; i < count; ++i) {
        if (!paths[i]) return false;
        const int n = MultiByteToWideChar(CP_UTF8, MB_ERR_INVALID_CHARS, paths[i], -1, nullptr, 0);
        // n includes the nul terminating this name. Bound the final HGLOBAL too.
        if (n < 2 || n > 32768 || names.size() + n >= max_chars) return false;
        const size_t start = names.size();
        names.resize(start + n);
        auto* dest = names.data() + start;
        if (MultiByteToWideChar(CP_UTF8, MB_ERR_INVALID_CHARS, paths[i], -1, dest, n) != n)
            return false;
        std::replace(dest, dest + n - 1, L'/', L'\\');

        // CF_HDROP requires absolute filesystem names. Accept drive and UNC
        // paths (including their verbatim forms), never device namespaces.
        std::wstring_view path(dest, static_cast<size_t>(n - 1));
        if (drive_path(path)) continue;
        if (path.substr(0, 4) == LR"(\\?\)") {
            path.remove_prefix(4);
            if (drive_path(path)) continue;
            if (path.substr(0, 4) != LR"(UNC\)") return false;
            path.remove_prefix(4);
        } else {
            if (path.substr(0, 2) != LR"(\\)") return false;
            path.remove_prefix(2);
        }
        const auto separator = path.find(L'\\');
        if (separator == path.npos || !separator || separator + 1 >= path.size() ||
            path.substr(0, separator) == L"." || path.substr(0, separator) == L".." ||
            path[separator + 1] == L'\\') return false;
    }
    names.push_back(L'\0'); // double-nul terminator of the UTF-16 list
    return true;
}

class FileDrag final : public IDataObject, public IDropSource {
    enum class State { Pending, Preparing, Ready, Failed, Detached };
    std::atomic<ULONG> refs_{1};
    const DWORD thread_ = GetCurrentThreadId();
    const CLIPFORMAT preference_ =
        static_cast<CLIPFORMAT>(RegisterClipboardFormatW(L"Preferred DropEffect"));
    const std::wstring names_;
    std::atomic<State> state_;
    void* context_;
    Prepare prepare_;

    HRESULT materialize() noexcept {
        // A successfully prepared snapshot no longer depends on Rust. Only the
        // initiating apartment may enter the synchronous Rust callback.
        if (state_.load() == State::Ready) return S_OK;
        if (GetCurrentThreadId() != thread_) return RPC_E_WRONG_THREAD;
        if (state_.load() == State::Preparing) return E_PENDING;
        if (state_.load() != State::Pending) return STG_E_READFAULT;

        state_.store(State::Preparing);
        const auto callback = std::exchange(prepare_, nullptr);
        auto* context = std::exchange(context_, nullptr);
        if (!callback || callback(context) != 1) {
            state_.store(State::Failed);
            return STG_E_READFAULT;
        }
        state_.store(State::Ready);
        return S_OK;
    }

public:
    FileDrag(std::wstring names, void* context, Prepare prepare)
        : names_(std::move(names)), state_(prepare ? State::Pending : State::Ready),
          context_(context), prepare_(prepare) {}

    int finish(HRESULT status, DWORD effect) noexcept {
        // Invalidate any unconsumed callback before returning control to Rust.
        const auto state = state_.load();
        context_ = nullptr;
        prepare_ = nullptr;
        const bool copied = (status == DRAGDROP_S_DROP || status == S_OK) &&
                            (effect & DROPEFFECT_COPY) != 0;
        if (!copied || state != State::Ready) state_.store(State::Detached);
        if (FAILED(status) || state == State::Failed) return -1;
        if (!copied) return 0;
        return state == State::Ready ? 1 : -1;
    }

    HRESULT STDMETHODCALLTYPE QueryInterface(REFIID iid, void** out) override {
        if (!out) return E_POINTER;
        *out = nullptr;
        if (iid == IID_IUnknown || iid == IID_IDataObject)
            *out = static_cast<IDataObject*>(this);
        else if (iid == IID_IDropSource)
            *out = static_cast<IDropSource*>(this);
        else
            return E_NOINTERFACE;
        AddRef();
        return S_OK;
    }

    ULONG STDMETHODCALLTYPE AddRef() override { return ++refs_; }

    ULONG STDMETHODCALLTYPE Release() override {
        const ULONG remaining = --refs_;
        if (!remaining) delete this;
        return remaining;
    }

    HRESULT STDMETHODCALLTYPE QueryContinueDrag(BOOL escape, DWORD keys) override {
        if (escape || (keys & (MK_RBUTTON | MK_MBUTTON)) || state_.load() == State::Failed)
            return DRAGDROP_S_CANCEL;
        return (keys & MK_LBUTTON) ? S_OK : DRAGDROP_S_DROP;
    }

    HRESULT STDMETHODCALLTYPE GiveFeedback(DWORD) override {
        return DRAGDROP_S_USEDEFAULTCURSORS;
    }

    HRESULT STDMETHODCALLTYPE QueryGetData(FORMATETC* fmt) override {
        if (!fmt) return E_POINTER;
        if (fmt->cfFormat != CF_HDROP && (!preference_ || fmt->cfFormat != preference_))
            return DV_E_FORMATETC;
        if (fmt->dwAspect != DVASPECT_CONTENT) return DV_E_DVASPECT;
        if (fmt->lindex != -1) return DV_E_LINDEX;
        if (fmt->ptd) return DV_E_DVTARGETDEVICE;
        if (!(fmt->tymed & TYMED_HGLOBAL)) return DV_E_TYMED;
        return S_OK;
    }

    HRESULT STDMETHODCALLTYPE GetData(FORMATETC* fmt, STGMEDIUM* medium) override {
        if (!medium) return E_POINTER;
        *medium = {};
        const HRESULT supported = QueryGetData(fmt);
        if (FAILED(supported)) return supported;
        const bool files = fmt->cfFormat == CF_HDROP;
        if (files) {
            const HRESULT ready = materialize();
            if (FAILED(ready)) return ready;
        }
        // Each successful GetData transfers a fresh movable allocation. The
        // receiver owns it through ReleaseStgMedium, even on repeated calls.
        const SIZE_T bytes = names_.size() * sizeof(wchar_t);
        const HGLOBAL block = GlobalAlloc(GHND, files ? sizeof(DROPFILES) + bytes : sizeof(DWORD));
        if (!block) return STG_E_MEDIUMFULL;
        void* memory = GlobalLock(block);
        if (!memory) {
            GlobalFree(block);
            return STG_E_MEDIUMFULL;
        }
        if (files) {
            auto* header = static_cast<DROPFILES*>(memory);
            header->pFiles = sizeof(DROPFILES);
            header->fWide = TRUE;
            std::memcpy(header + 1, names_.data(), bytes);
        } else {
            *static_cast<DWORD*>(memory) = DROPEFFECT_COPY;
        }
        GlobalUnlock(block);
        medium->tymed = TYMED_HGLOBAL;
        medium->hGlobal = block;
        medium->pUnkForRelease = nullptr;
        return S_OK;
    }

    HRESULT STDMETHODCALLTYPE EnumFormatEtc(DWORD direction, IEnumFORMATETC** out) override {
        if (!out) return E_POINTER;
        *out = nullptr;
        if (direction != DATADIR_GET) return E_NOTIMPL;
        FORMATETC formats[] = {
            {CF_HDROP, nullptr, DVASPECT_CONTENT, -1, TYMED_HGLOBAL},
            {preference_, nullptr, DVASPECT_CONTENT, -1, TYMED_HGLOBAL},
        };
        return SHCreateStdEnumFmtEtc(preference_ ? 2 : 1, formats, out);
    }

    HRESULT STDMETHODCALLTYPE GetDataHere(FORMATETC*, STGMEDIUM*) override { return E_NOTIMPL; }
    HRESULT STDMETHODCALLTYPE GetCanonicalFormatEtc(FORMATETC*, FORMATETC* out) override {
        if (out) out->ptd = nullptr;
        return E_NOTIMPL;
    }
    HRESULT STDMETHODCALLTYPE SetData(FORMATETC*, STGMEDIUM*, BOOL) override { return E_NOTIMPL; }
    HRESULT STDMETHODCALLTYPE DAdvise(FORMATETC*, DWORD, IAdviseSink*, DWORD*) override {
        return OLE_E_ADVISENOTSUPPORTED;
    }
    HRESULT STDMETHODCALLTYPE DUnadvise(DWORD) override { return OLE_E_ADVISENOTSUPPORTED; }
    HRESULT STDMETHODCALLTYPE EnumDAdvise(IEnumSTATDATA** out) override {
        if (out) *out = nullptr;
        return OLE_E_ADVISENOTSUPPORTED;
    }
};
} // namespace

extern "C" int tf_drag_windows(const char* const* paths, size_t count, void* context,
                                int (*prepare)(void*)) noexcept {
    std::wstring names;
    try {
        if (!snapshot(paths, count, names)) return -1;
    } catch (...) {
        return -1;
    }
    // Both S_OK and S_FALSE require balancing. An MTA cannot run OLE drag/drop.
    if (FAILED(OleInitialize(nullptr))) return -1;
    int result = -1;
    auto* drag = new (std::nothrow) FileDrag(std::move(names), context, prepare);
    if (drag) {
        DWORD effect = DROPEFFECT_NONE;
        const HRESULT status = DoDragDrop(drag, drag, DROPEFFECT_COPY, &effect);
        result = drag->finish(status, effect);
        drag->Release();
    }
    OleUninitialize();
    return result;
}
