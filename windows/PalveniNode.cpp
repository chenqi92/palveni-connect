#ifndef UNICODE
#define UNICODE
#endif
#ifndef _UNICODE
#define _UNICODE
#endif
#ifndef WIN32_LEAN_AND_MEAN
#define WIN32_LEAN_AND_MEAN
#endif
#ifndef NOMINMAX
#define NOMINMAX
#endif

#include <windows.h>
#include <commctrl.h>
#include <dwmapi.h>
#include <shellapi.h>
#include <shlobj.h>

#include <atomic>
#include <cstdio>
#include <cstring>
#include <functional>
#include <map>
#include <mutex>
#include <string>
#include <thread>
#include <vector>

#include "json_mini.hpp"

#ifndef DWMWA_USE_IMMERSIVE_DARK_MODE
#define DWMWA_USE_IMMERSIVE_DARK_MODE 20
#endif

namespace {

constexpr UINT WM_TRAYICON = WM_APP + 10;
constexpr UINT WM_RPC_LINE = WM_APP + 11;
constexpr UINT_PTR TIMER_POLL = 1;

enum CtrlId : int {
    IDC_TABS = 100,

    // Overview
    IDC_OV_TITLE = 201,
    IDC_OV_STATE = 202,
    IDC_OV_TOGGLE = 203,
    IDC_OV_REFRESH = 204,
    IDC_OV_M1 = 205,
    IDC_OV_M2 = 206,
    IDC_OV_M3 = 207,
    IDC_OV_M4 = 208,
    IDC_OV_RELAYS = 209,
    IDC_OV_KEY_LABEL = 210,
    IDC_OV_KEY_EDIT = 211,
    IDC_OV_KEY_COPY = 212,

    // Services
    IDC_SV_ADD = 301,
    IDC_SV_EDIT = 302,
    IDC_SV_REMOVE = 303,
    IDC_SV_SCAN_LOCAL = 304,
    IDC_SV_HOST_EDIT = 305,
    IDC_SV_SCAN_HOST = 306,
    IDC_SV_LIST = 307,
    IDC_SV_FOUND_LABEL = 308,
    IDC_SV_FOUND_LIST = 309,
    IDC_SV_ADD_FOUND = 310,

    // Account
    IDC_AC_INFO = 401,
    IDC_AC_COPY_DEV = 402,
    IDC_AC_LEAVE = 403,
    IDC_AC_GET_CODE = 404,
    IDC_AC_CANCEL_CODE = 405,
    IDC_AC_SHORT_EDIT = 406,
    IDC_AC_COPY_SHORT = 407,
    IDC_AC_FULL_EDIT = 408,
    IDC_AC_COPY_FULL = 409,
    IDC_AC_TIMER_LBL = 410,
    IDC_AC_KEY_EDIT = 411,
    IDC_AC_JOIN_KEY = 412,
    IDC_AC_SHORT_LBL = 413,
    IDC_AC_FULL_LBL = 414,
    IDC_AC_KEY_LBL = 415,

    // Settings
    IDC_ST_NAME_LBL = 501,
    IDC_ST_NAME_EDIT = 502,
    IDC_ST_URL_LBL = 503,
    IDC_ST_URL_EDIT = 504,
    IDC_ST_FETCH_KEY = 505,
    IDC_ST_SKEY_LBL = 506,
    IDC_ST_SKEY_EDIT = 507,
    IDC_ST_PORT_LBL = 508,
    IDC_ST_PORT_EDIT = 509,
    IDC_ST_BIND_LBL = 510,
    IDC_ST_BIND_EDIT = 511,
    IDC_ST_APPLY = 512,
    IDC_ST_AUTOSTART_NODE = 513,
    IDC_ST_LOGIN_RUN = 514,
    IDC_ST_PREVENT_SLEEP = 515,
    IDC_ST_LANG_LBL = 516,
    IDC_ST_LANG_COMBO = 517,
    IDC_ST_LOCK_INFO = 518,
    IDC_ST_LOCK_SET = 519,
    IDC_ST_LOCK_RESET = 520,
    IDC_ST_AUTO_UPDATE = 521,
    IDC_ST_UPD_INFO = 522,
    IDC_ST_UPD_BTN = 523,

    // Logs
    IDC_LG_FILTER = 601,
    IDC_LG_AUTOSCROLL = 602,
    IDC_LG_COPY = 603,
    IDC_LG_OPEN_DIR = 604,
    IDC_LG_EDIT = 605,

    // Tray menu
    IDM_TRAY_OPEN = 901,
    IDM_TRAY_TOGGLE = 902,
    IDM_TRAY_REFRESH = 903,
    IDM_TRAY_LOGIN = 904,
    IDM_TRAY_SLEEP = 905,
    IDM_TRAY_QUIT = 906,
    IDM_TRAY_UPDATE = 907,
};

enum class BadgeState { Stopped, Connecting, WaitingJoin, Online, Suspended };

std::wstring u8_to_w(const std::string& s) {
    if (s.empty()) return L"";
    int len = MultiByteToWideChar(CP_UTF8, 0, s.data(), static_cast<int>(s.size()), nullptr, 0);
    if (len <= 0) return L"";
    std::wstring out(static_cast<size_t>(len), L'\0');
    MultiByteToWideChar(CP_UTF8, 0, s.data(), static_cast<int>(s.size()), out.data(), len);
    return out;
}

std::string w_to_u8(const std::wstring& w) {
    if (w.empty()) return "";
    int len = WideCharToMultiByte(CP_UTF8, 0, w.data(), static_cast<int>(w.size()), nullptr, 0, nullptr, nullptr);
    if (len <= 0) return "";
    std::string out(static_cast<size_t>(len), '\0');
    WideCharToMultiByte(CP_UTF8, 0, w.data(), static_cast<int>(w.size()), out.data(), len, nullptr, nullptr);
    return out;
}

std::wstring get_ctrl_text_w(HWND h) {
    if (!h) return L"";
    int len = GetWindowTextLengthW(h);
    if (len <= 0) return L"";
    std::wstring s(static_cast<size_t>(len) + 1, L'\0');
    int got = GetWindowTextW(h, s.data(), len + 1);
    s.resize(got > 0 ? static_cast<size_t>(got) : 0);
    return s;
}

std::string get_ctrl_text_u8(HWND h) {
    return w_to_u8(get_ctrl_text_w(h));
}

void set_ctrl_text_if_changed(HWND h, const std::wstring& text) {
    if (!h) return;
    if (get_ctrl_text_w(h) != text) {
        SetWindowTextW(h, text.c_str());
    }
}

std::string trim_ascii(const std::string& s) {
    size_t a = 0;
    while (a < s.size() && (s[a] == ' ' || s[a] == '\t' || s[a] == '\r' || s[a] == '\n')) ++a;
    size_t b = s.size();
    while (b > a && (s[b - 1] == ' ' || s[b - 1] == '\t' || s[b - 1] == '\r' || s[b - 1] == '\n')) --b;
    return s.substr(a, b - a);
}

UINT get_window_dpi(HWND hwnd) {
    using GetDpiForWindowFn = UINT(WINAPI*)(HWND);
    static GetDpiForWindowFn fn = reinterpret_cast<GetDpiForWindowFn>(
        GetProcAddress(GetModuleHandleW(L"user32.dll"), "GetDpiForWindow")
    );
    if (fn && hwnd) {
        UINT d = fn(hwnd);
        if (d > 0) return d;
    }
    HDC hdc = GetDC(nullptr);
    UINT dpi = hdc ? static_cast<UINT>(GetDeviceCaps(hdc, LOGPIXELSX)) : 96;
    if (hdc) ReleaseDC(nullptr, hdc);
    return dpi ? dpi : 96;
}

int scale_px(int px, UINT dpi) {
    return MulDiv(px, static_cast<int>(dpi), 96);
}

std::wstring exe_path_w() {
    wchar_t buf[MAX_PATH * 4] = {0};
    DWORD n = GetModuleFileNameW(nullptr, buf, MAX_PATH * 4);
    return std::wstring(buf, n);
}

std::wstring exe_dir_w() {
    std::wstring p = exe_path_w();
    size_t pos = p.find_last_of(L"\\/");
    return pos == std::wstring::npos ? L"." : p.substr(0, pos);
}

std::wstring app_base_dir_w() {
    PWSTR raw = nullptr;
    std::wstring base;
    if (SUCCEEDED(SHGetKnownFolderPath(FOLDERID_LocalAppData, 0, nullptr, &raw)) && raw) {
        base = raw;
        CoTaskMemFree(raw);
    } else {
        wchar_t env[MAX_PATH * 2] = {0};
        if (GetEnvironmentVariableW(L"LOCALAPPDATA", env, MAX_PATH * 2) > 0) {
            base = env;
        } else {
            base = exe_dir_w();
        }
    }
    std::wstring dir = base + L"\\Palveni Node";
    CreateDirectoryW(dir.c_str(), nullptr);
    return dir;
}

static const wchar_t* kRunRegPath = L"Software\\Microsoft\\Windows\\CurrentVersion\\Run";
static const wchar_t* kRunValueName = L"PalveniNode";
static const wchar_t* kUiRegPath = L"Software\\Palveni\\NodeDesktop";

bool is_login_autostart_enabled() {
    HKEY key = nullptr;
    if (RegOpenKeyExW(HKEY_CURRENT_USER, kRunRegPath, 0, KEY_READ, &key) != ERROR_SUCCESS) {
        return false;
    }
    DWORD type = 0, cb = 0;
    LONG rc = RegQueryValueExW(key, kRunValueName, nullptr, &type, nullptr, &cb);
    RegCloseKey(key);
    return rc == ERROR_SUCCESS && (type == REG_SZ || type == REG_EXPAND_SZ) && cb > 2;
}

void set_login_autostart(bool enabled) {
    HKEY key = nullptr;
    if (RegCreateKeyExW(HKEY_CURRENT_USER, kRunRegPath, 0, nullptr, 0, KEY_SET_VALUE, nullptr, &key, nullptr) != ERROR_SUCCESS) {
        return;
    }
    if (enabled) {
        std::wstring cmd = L"\"" + exe_path_w() + L"\" --minimized";
        RegSetValueExW(
            key,
            kRunValueName,
            0,
            REG_SZ,
            reinterpret_cast<const BYTE*>(cmd.c_str()),
            static_cast<DWORD>((cmd.size() + 1) * sizeof(wchar_t))
        );
    } else {
        RegDeleteValueW(key, kRunValueName);
    }
    RegCloseKey(key);
}

void save_ui_pref_dword(const wchar_t* name, DWORD val) {
    HKEY key = nullptr;
    if (RegCreateKeyExW(HKEY_CURRENT_USER, kUiRegPath, 0, nullptr, 0, KEY_SET_VALUE, nullptr, &key, nullptr) == ERROR_SUCCESS) {
        RegSetValueExW(key, name, 0, REG_DWORD, reinterpret_cast<const BYTE*>(&val), sizeof(DWORD));
        RegCloseKey(key);
    }
}

DWORD load_ui_pref_dword(const wchar_t* name, DWORD def_val) {
    HKEY key = nullptr;
    if (RegOpenKeyExW(HKEY_CURRENT_USER, kUiRegPath, 0, KEY_READ, &key) != ERROR_SUCCESS) {
        return def_val;
    }
    DWORD val = def_val, type = 0, cb = sizeof(DWORD);
    if (RegQueryValueExW(key, name, nullptr, &type, reinterpret_cast<BYTE*>(&val), &cb) != ERROR_SUCCESS || type != REG_DWORD) {
        val = def_val;
    }
    RegCloseKey(key);
    return val;
}

void copy_clipboard_w(HWND owner, const std::wstring& text) {
    if (!OpenClipboard(owner)) return;
    EmptyClipboard();
    size_t bytes = (text.size() + 1) * sizeof(wchar_t);
    HGLOBAL mem = GlobalAlloc(GMEM_MOVEABLE, bytes);
    if (mem) {
        void* dst = GlobalLock(mem);
        if (dst) {
            std::memcpy(dst, text.c_str(), bytes);
            GlobalUnlock(mem);
            SetClipboardData(CF_UNICODETEXT, mem);
        } else {
            GlobalFree(mem);
        }
    }
    CloseClipboard();
}

struct ServiceRow {
    std::string id;
    std::string name;
    std::string kind;
    std::string target;
    bool from_config = false;
};

struct ProbedRow {
    std::string name;
    std::string kind;
    std::string target;
};

// Child process pipe bridge to `palveni-node.exe desktop-stdio`
class EngineBridge {
public:
    ~EngineBridge() { stop(); }

    bool start(const std::wstring& node_exe, const std::wstring& data_dir, HWND notify_hwnd) {
        stop();
        notify_hwnd_ = notify_hwnd;

        SECURITY_ATTRIBUTES sa{};
        sa.nLength = sizeof(sa);
        sa.bInheritHandle = TRUE;

        HANDLE child_stdin_rd = nullptr, parent_stdin_wr = nullptr;
        HANDLE parent_stdout_rd = nullptr, child_stdout_wr = nullptr;

        if (!CreatePipe(&child_stdin_rd, &parent_stdin_wr, &sa, 0)) return false;
        SetHandleInformation(parent_stdin_wr, HANDLE_FLAG_INHERIT, 0);

        if (!CreatePipe(&parent_stdout_rd, &child_stdout_wr, &sa, 0)) {
            CloseHandle(child_stdin_rd);
            CloseHandle(parent_stdin_wr);
            return false;
        }
        SetHandleInformation(parent_stdout_rd, HANDLE_FLAG_INHERIT, 0);

        job_ = CreateJobObjectW(nullptr, nullptr);
        if (job_) {
            JOBOBJECT_EXTENDED_LIMIT_INFORMATION jeli{};
            jeli.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            SetInformationJobObject(job_, JobObjectExtendedLimitInformation, &jeli, sizeof(jeli));
        }

        STARTUPINFOW si{};
        si.cb = sizeof(si);
        si.dwFlags = STARTF_USESTDHANDLES | STARTF_USESHOWWINDOW;
        si.wShowWindow = SW_HIDE;
        si.hStdInput = child_stdin_rd;
        si.hStdOutput = child_stdout_wr;
        si.hStdError = GetStdHandle(STD_ERROR_HANDLE);

        std::wstring cmd = L"\"" + node_exe + L"\" desktop-stdio --data-dir \"" + data_dir + L"\"";
        std::vector<wchar_t> cmd_buf(cmd.begin(), cmd.end());
        cmd_buf.push_back(L'\0');

        PROCESS_INFORMATION pi{};
        BOOL ok = CreateProcessW(
            node_exe.c_str(),
            cmd_buf.data(),
            nullptr,
            nullptr,
            TRUE,
            CREATE_NO_WINDOW,
            nullptr,
            nullptr,
            &si,
            &pi
        );
        CloseHandle(child_stdin_rd);
        CloseHandle(child_stdout_wr);

        if (!ok) {
            CloseHandle(parent_stdin_wr);
            CloseHandle(parent_stdout_rd);
            if (job_) {
                CloseHandle(job_);
                job_ = nullptr;
            }
            return false;
        }

        if (job_) {
            AssignProcessToJobObject(job_, pi.hProcess);
        }
        CloseHandle(pi.hThread);
        proc_ = pi.hProcess;
        stdin_wr_ = parent_stdin_wr;
        stdout_rd_ = parent_stdout_rd;
        stopping_ = false;

        reader_ = std::thread([this]() { reader_loop(); });
        return true;
    }

    uint64_t send(jmini::Value req) {
        std::lock_guard<std::mutex> lk(write_mu_);
        if (!stdin_wr_) return 0;
        uint64_t id = ++next_id_;
        req["id"] = jmini::Value::make_int(static_cast<int64_t>(id));
        std::string line = jmini::dump(req) + "\n";
        DWORD written = 0;
        WriteFile(stdin_wr_, line.data(), static_cast<DWORD>(line.size()), &written, nullptr);
        return id;
    }

    bool pop_line(std::string& out) {
        std::lock_guard<std::mutex> lk(queue_mu_);
        if (lines_.empty()) return false;
        out = std::move(lines_.front());
        lines_.erase(lines_.begin());
        return true;
    }

    void stop() {
        stopping_ = true;
        if (stdin_wr_) {
            jmini::Value q = jmini::Value::make_object();
            q["id"] = jmini::Value::make_int(999999999);
            q["cmd"] = jmini::Value::make_string("quit");
            std::string line = jmini::dump(q) + "\n";
            DWORD written = 0;
            WriteFile(stdin_wr_, line.data(), static_cast<DWORD>(line.size()), &written, nullptr);
            CloseHandle(stdin_wr_);
            stdin_wr_ = nullptr;
        }
        if (proc_) {
            WaitForSingleObject(proc_, 2500);
        }
        if (stdout_rd_) {
            CloseHandle(stdout_rd_);
            stdout_rd_ = nullptr;
        }
        if (reader_.joinable()) {
            reader_.join();
        }
        if (proc_) {
            TerminateProcess(proc_, 0);
            CloseHandle(proc_);
            proc_ = nullptr;
        }
        if (job_) {
            CloseHandle(job_);
            job_ = nullptr;
        }
    }

private:
    void reader_loop() {
        std::string buf;
        char chunk[4096];
        while (!stopping_ && stdout_rd_) {
            DWORD got = 0;
            BOOL ok = ReadFile(stdout_rd_, chunk, sizeof(chunk), &got, nullptr);
            if (!ok || got == 0) break;
            buf.append(chunk, got);
            size_t nl = 0;
            while ((nl = buf.find('\n')) != std::string::npos) {
                std::string line = buf.substr(0, nl);
                if (!line.empty() && line.back() == '\r') line.pop_back();
                buf.erase(0, nl + 1);
                if (!line.empty()) {
                    {
                        std::lock_guard<std::mutex> lk(queue_mu_);
                        lines_.push_back(std::move(line));
                    }
                    if (notify_hwnd_) {
                        PostMessageW(notify_hwnd_, WM_RPC_LINE, 0, 0);
                    }
                }
            }
        }
    }

    HWND notify_hwnd_ = nullptr;
    HANDLE proc_ = nullptr;
    HANDLE job_ = nullptr;
    HANDLE stdin_wr_ = nullptr;
    HANDLE stdout_rd_ = nullptr;
    std::atomic<bool> stopping_{false};
    std::atomic<uint64_t> next_id_{0};
    std::mutex write_mu_;
    std::mutex queue_mu_;
    std::vector<std::string> lines_;
    std::thread reader_;
};

// Headless smoke test for CI verification (`PalveniNode.exe --smoke-test`)
int run_smoke_test() {
    wchar_t tmp[MAX_PATH] = {0};
    GetTempPathW(MAX_PATH, tmp);
    std::wstring test_dir = std::wstring(tmp) + L"palveni-win-smoke-" + std::to_wstring(GetCurrentProcessId());
    CreateDirectoryW(test_dir.c_str(), nullptr);

    std::wstring node_exe = exe_dir_w() + L"\\palveni-node.exe";
    EngineBridge bridge;
    if (!bridge.start(node_exe, test_dir, nullptr)) {
        return 2;
    }

    jmini::Value r1 = jmini::Value::make_object();
    r1["cmd"] = jmini::Value::make_string("status");
    bridge.send(r1);

    jmini::Value r2 = jmini::Value::make_object();
    r2["cmd"] = jmini::Value::make_string("add_service");
    r2["name"] = jmini::Value::make_string("SmokeHttp");
    r2["target"] = jmini::Value::make_string("127.0.0.1:18080");
    r2["kind"] = jmini::Value::make_string("http");
    bridge.send(r2);

    int ok_count = 0;
    DWORD deadline = GetTickCount() + 8000;
    while (GetTickCount() < deadline && ok_count < 2) {
        std::string line;
        if (bridge.pop_line(line)) {
            jmini::Value v;
            if (jmini::parse(line, v) && v.get("ok").boolean()) {
                ++ok_count;
            }
        } else {
            Sleep(30);
        }
    }
    bridge.stop();
    return ok_count == 2 ? 0 : 3;
}

HICON create_badged_tray_icon(HINSTANCE hinst, BadgeState state) {
    int cx = GetSystemMetrics(SM_CXSMICON);
    int cy = GetSystemMetrics(SM_CYSMICON);
    if (cx <= 0) cx = 16;
    if (cy <= 0) cy = 16;

    HICON base = static_cast<HICON>(LoadImageW(
        hinst, MAKEINTRESOURCEW(1), IMAGE_ICON, cx, cy, LR_DEFAULTCOLOR
    ));
    if (!base) {
        base = LoadIconW(nullptr, IDI_APPLICATION);
    }

    BITMAPV5HEADER bi{};
    bi.bV5Size = sizeof(bi);
    bi.bV5Width = cx;
    bi.bV5Height = -cy;
    bi.bV5Planes = 1;
    bi.bV5BitCount = 32;
    bi.bV5Compression = BI_BITFIELDS;
    bi.bV5RedMask = 0x00FF0000;
    bi.bV5GreenMask = 0x0000FF00;
    bi.bV5BlueMask = 0x000000FF;
    bi.bV5AlphaMask = 0xFF000000;

    void* bits = nullptr;
    HDC screen = GetDC(nullptr);
    HBITMAP color_bmp = CreateDIBSection(screen, reinterpret_cast<BITMAPINFO*>(&bi), DIB_RGB_COLORS, &bits, nullptr, 0);
    HDC mem = CreateCompatibleDC(screen);
    ReleaseDC(nullptr, screen);
    if (!color_bmp || !mem) {
        if (color_bmp) DeleteObject(color_bmp);
        if (mem) DeleteDC(mem);
        return base;
    }

    std::memset(bits, 0, static_cast<size_t>(cx * cy * 4));
    HGDIOBJ old = SelectObject(mem, color_bmp);
    DrawIconEx(mem, 0, 0, base, cx, cy, 0, nullptr, DI_NORMAL);
    SelectObject(mem, old);
    DeleteDC(mem);

    uint32_t dot_argb = 0xFF8E8E93u;
    switch (state) {
        case BadgeState::Online: dot_argb = 0xFF30D158u; break;
        case BadgeState::Connecting:
        case BadgeState::WaitingJoin: dot_argb = 0xFFFF9F0Au; break;
        case BadgeState::Suspended: dot_argb = 0xFFFF453Au; break;
        case BadgeState::Stopped: dot_argb = 0xFF8E8E93u; break;
    }

    int r = cx >= 24 ? 4 : 3;
    int cx_dot = cx - r - 1;
    int cy_dot = cy - r - 1;
    uint32_t* px = static_cast<uint32_t*>(bits);
    for (int y = 0; y < cy; ++y) {
        for (int x = 0; x < cx; ++x) {
            int dx = x - cx_dot;
            int dy = y - cy_dot;
            int d2 = dx * dx + dy * dy;
            if (d2 <= r * r) {
                px[y * cx + x] = dot_argb;
            } else if (d2 <= (r + 1) * (r + 1)) {
                px[y * cx + x] = 0xFF16161Cu;
            }
        }
    }

    HBITMAP mask_bmp = CreateBitmap(cx, cy, 1, 1, nullptr);
    ICONINFO ii{};
    ii.fIcon = TRUE;
    ii.hbmColor = color_bmp;
    ii.hbmMask = mask_bmp;
    HICON result = CreateIconIndirect(&ii);
    DeleteObject(color_bmp);
    DeleteObject(mask_bmp);
    if (base) DestroyIcon(base);
    return result;
}

// Modal dialog helper for Add/Edit Service and Set Lock Keys
struct ServiceModalData {
    bool is_edit = false;
    bool zh = true;
    bool accepted = false;
    std::string name;
    std::string target;
    std::string kind = "http";
};

LRESULT CALLBACK ServiceModalProc(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp) {
    auto* data = reinterpret_cast<ServiceModalData*>(GetWindowLongPtrW(hwnd, GWLP_USERDATA));
    switch (msg) {
        case WM_CREATE: {
            auto* cs = reinterpret_cast<CREATESTRUCTW*>(lp);
            data = static_cast<ServiceModalData*>(cs->lpCreateParams);
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, reinterpret_cast<LONG_PTR>(data));
            UINT dpi = get_window_dpi(hwnd);
            HFONT font = CreateFontW(
                -scale_px(13, dpi), 0, 0, 0, FW_NORMAL, FALSE, FALSE, FALSE,
                DEFAULT_CHARSET, OUT_DEFAULT_PRECIS, CLIP_DEFAULT_PRECIS,
                CLEARTYPE_QUALITY, DEFAULT_PITCH, L"Segoe UI"
            );
            SetPropW(hwnd, L"ModalFont", font);

            auto mk = [&](const wchar_t* cls, const wchar_t* txt, DWORD style, int x, int y, int w, int h, int id, DWORD ex = 0) {
                HWND c = CreateWindowExW(
                    ex, cls, txt, WS_CHILD | WS_VISIBLE | style,
                    scale_px(x, dpi), scale_px(y, dpi), scale_px(w, dpi), scale_px(h, dpi),
                    hwnd, reinterpret_cast<HMENU>(static_cast<INT_PTR>(id)), cs->hInstance, nullptr
                );
                SendMessageW(c, WM_SETFONT, reinterpret_cast<WPARAM>(font), TRUE);
                return c;
            };

            mk(L"STATIC", data->zh ? L"名称" : L"Name", 0, 18, 18, 80, 22, 10);
            HWND hName = mk(L"EDIT", u8_to_w(data->name).c_str(), WS_TABSTOP | ES_AUTOHSCROLL, 104, 15, 246, 26, 11, WS_EX_CLIENTEDGE);
            mk(L"STATIC", data->zh ? L"目标地址" : L"Target", 0, 18, 54, 80, 22, 12);
            HWND hTarget = mk(L"EDIT", u8_to_w(data->target).c_str(), WS_TABSTOP | ES_AUTOHSCROLL, 104, 51, 246, 26, 13, WS_EX_CLIENTEDGE);
            SendMessageW(hTarget, EM_SETCUEBANNER, TRUE, reinterpret_cast<LPARAM>(L"127.0.0.1:8096"));
            mk(L"STATIC", data->zh ? L"协议" : L"Protocol", 0, 18, 90, 80, 22, 14);
            HWND hKind = mk(L"COMBOBOX", L"", WS_TABSTOP | CBS_DROPDOWNLIST, 104, 87, 140, 200, 15);
            const char* kinds[] = {"http", "https", "smb", "webdav", "subsonic", "ssh", "tcp"};
            int sel = 0;
            for (int i = 0; i < 7; ++i) {
                std::wstring kw = u8_to_w(kinds[i]);
                SendMessageW(hKind, CB_ADDSTRING, 0, reinterpret_cast<LPARAM>(kw.c_str()));
                if (data->kind == kinds[i]) sel = i;
            }
            SendMessageW(hKind, CB_SETCURSEL, sel, 0);

            mk(L"BUTTON", data->zh ? L"取消" : L"Cancel", WS_TABSTOP | BS_PUSHBUTTON, 182, 132, 80, 30, IDCANCEL);
            mk(L"BUTTON", data->zh ? L"保存" : L"Save", WS_TABSTOP | BS_DEFPUSHBUTTON, 270, 132, 80, 30, IDOK);
            SetFocus(hName);
            return 0;
        }
        case WM_COMMAND: {
            int id = LOWORD(wp);
            if (id == IDOK && data) {
                std::string nm = trim_ascii(get_ctrl_text_u8(GetDlgItem(hwnd, 11)));
                std::string tg = trim_ascii(get_ctrl_text_u8(GetDlgItem(hwnd, 13)));
                std::string kd = trim_ascii(get_ctrl_text_u8(GetDlgItem(hwnd, 15)));
                if (nm.empty() || tg.empty()) {
                    MessageBeep(MB_ICONWARNING);
                    return 0;
                }
                data->name = nm;
                data->target = tg;
                data->kind = kd.empty() ? "tcp" : kd;
                data->accepted = true;
                DestroyWindow(hwnd);
                return 0;
            }
            if (id == IDCANCEL) {
                DestroyWindow(hwnd);
                return 0;
            }
            break;
        }
        case WM_CLOSE:
            DestroyWindow(hwnd);
            return 0;
        case WM_CTLCOLORSTATIC: {
            HDC hdc = reinterpret_cast<HDC>(wp);
            SetBkMode(hdc, TRANSPARENT);
            return reinterpret_cast<LRESULT>(GetSysColorBrush(COLOR_WINDOW));
        }
        case WM_DESTROY: {
            HFONT f = static_cast<HFONT>(RemovePropW(hwnd, L"ModalFont"));
            if (f) DeleteObject(f);
            return 0;
        }
    }
    return DefWindowProcW(hwnd, msg, wp, lp);
}

bool show_service_modal(HWND owner, HINSTANCE hinst, ServiceModalData& data) {
    static bool registered = false;
    if (!registered) {
        WNDCLASSEXW wc{};
        wc.cbSize = sizeof(wc);
        wc.lpfnWndProc = ServiceModalProc;
        wc.hInstance = hinst;
        wc.hCursor = LoadCursorW(nullptr, IDC_ARROW);
        wc.hbrBackground = reinterpret_cast<HBRUSH>(COLOR_WINDOW + 1);
        wc.lpszClassName = L"PalveniServiceModal";
        RegisterClassExW(&wc);
        registered = true;
    }

    UINT dpi = get_window_dpi(owner);
    int w = scale_px(384, dpi);
    int h = scale_px(210, dpi);
    RECT rc{};
    GetWindowRect(owner, &rc);
    int x = rc.left + ((rc.right - rc.left) - w) / 2;
    int y = rc.top + ((rc.bottom - rc.top) - h) / 2;

    const wchar_t* title = data.is_edit
        ? (data.zh ? L"编辑服务" : L"Edit Service")
        : (data.zh ? L"添加服务" : L"Add Service");

    EnableWindow(owner, FALSE);
    HWND modal = CreateWindowExW(
        WS_EX_DLGMODALFRAME,
        L"PalveniServiceModal",
        title,
        WS_POPUP | WS_CAPTION | WS_SYSMENU | WS_VISIBLE,
        x, y, w, h,
        owner, nullptr, hinst, &data
    );
    MSG msg{};
    while (IsWindow(modal) && GetMessageW(&msg, nullptr, 0, 0)) {
        if (!IsDialogMessageW(modal, &msg)) {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    EnableWindow(owner, TRUE);
    SetForegroundWindow(owner);
    return data.accepted;
}

struct LockModalData {
    bool zh = true;
    bool accepted = false;
    std::string keys;
};

LRESULT CALLBACK LockModalProc(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp) {
    auto* data = reinterpret_cast<LockModalData*>(GetWindowLongPtrW(hwnd, GWLP_USERDATA));
    switch (msg) {
        case WM_CREATE: {
            auto* cs = reinterpret_cast<CREATESTRUCTW*>(lp);
            data = static_cast<LockModalData*>(cs->lpCreateParams);
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, reinterpret_cast<LONG_PTR>(data));
            UINT dpi = get_window_dpi(hwnd);
            HFONT font = CreateFontW(
                -scale_px(13, dpi), 0, 0, 0, FW_NORMAL, FALSE, FALSE, FALSE,
                DEFAULT_CHARSET, OUT_DEFAULT_PRECIS, CLIP_DEFAULT_PRECIS,
                CLEARTYPE_QUALITY, DEFAULT_PITCH, L"Segoe UI"
            );
            SetPropW(hwnd, L"ModalFont", font);
            auto mk = [&](const wchar_t* cls, const wchar_t* txt, DWORD style, int x, int y, int w, int h, int id, DWORD ex = 0) {
                HWND c = CreateWindowExW(
                    ex, cls, txt, WS_CHILD | WS_VISIBLE | style,
                    scale_px(x, dpi), scale_px(y, dpi), scale_px(w, dpi), scale_px(h, dpi),
                    hwnd, reinterpret_cast<HMENU>(static_cast<INT_PTR>(id)), cs->hInstance, nullptr
                );
                SendMessageW(c, WM_SETFONT, reinterpret_cast<WPARAM>(font), TRUE);
                return c;
            };
            mk(L"STATIC",
               data->zh ? L"锁公钥（64 位十六进制，多个以逗号或换行分隔）"
                        : L"Lock Public Keys (64-hex, comma or newline separated)",
               0, 18, 14, 384, 22, 20);
            HWND hEdit = mk(L"EDIT", L"", WS_TABSTOP | ES_MULTILINE | ES_AUTOVSCROLL | WS_VSCROLL,
                            18, 40, 384, 96, 21, WS_EX_CLIENTEDGE);
            mk(L"BUTTON", data->zh ? L"取消" : L"Cancel", WS_TABSTOP | BS_PUSHBUTTON, 234, 148, 80, 30, IDCANCEL);
            mk(L"BUTTON", data->zh ? L"保存" : L"Save", WS_TABSTOP | BS_DEFPUSHBUTTON, 322, 148, 80, 30, IDOK);
            SetFocus(hEdit);
            return 0;
        }
        case WM_COMMAND: {
            int id = LOWORD(wp);
            if (id == IDOK && data) {
                std::string k = trim_ascii(get_ctrl_text_u8(GetDlgItem(hwnd, 21)));
                if (k.empty()) {
                    MessageBeep(MB_ICONWARNING);
                    return 0;
                }
                data->keys = k;
                data->accepted = true;
                DestroyWindow(hwnd);
                return 0;
            }
            if (id == IDCANCEL) {
                DestroyWindow(hwnd);
                return 0;
            }
            break;
        }
        case WM_CLOSE:
            DestroyWindow(hwnd);
            return 0;
        case WM_CTLCOLORSTATIC: {
            HDC hdc = reinterpret_cast<HDC>(wp);
            SetBkMode(hdc, TRANSPARENT);
            return reinterpret_cast<LRESULT>(GetSysColorBrush(COLOR_WINDOW));
        }
        case WM_DESTROY: {
            HFONT f = static_cast<HFONT>(RemovePropW(hwnd, L"ModalFont"));
            if (f) DeleteObject(f);
            return 0;
        }
    }
    return DefWindowProcW(hwnd, msg, wp, lp);
}

bool show_lock_modal(HWND owner, HINSTANCE hinst, LockModalData& data) {
    static bool registered = false;
    if (!registered) {
        WNDCLASSEXW wc{};
        wc.cbSize = sizeof(wc);
        wc.lpfnWndProc = LockModalProc;
        wc.hInstance = hinst;
        wc.hCursor = LoadCursorW(nullptr, IDC_ARROW);
        wc.hbrBackground = reinterpret_cast<HBRUSH>(COLOR_WINDOW + 1);
        wc.lpszClassName = L"PalveniLockModal";
        RegisterClassExW(&wc);
        registered = true;
    }

    UINT dpi = get_window_dpi(owner);
    int w = scale_px(436, dpi);
    int h = scale_px(228, dpi);
    RECT rc{};
    GetWindowRect(owner, &rc);
    int x = rc.left + ((rc.right - rc.left) - w) / 2;
    int y = rc.top + ((rc.bottom - rc.top) - h) / 2;

    EnableWindow(owner, FALSE);
    HWND modal = CreateWindowExW(
        WS_EX_DLGMODALFRAME,
        L"PalveniLockModal",
        data.zh ? L"设置节点锁" : L"Node Lock",
        WS_POPUP | WS_CAPTION | WS_SYSMENU | WS_VISIBLE,
        x, y, w, h,
        owner, nullptr, hinst, &data
    );
    MSG msg{};
    while (IsWindow(modal) && GetMessageW(&msg, nullptr, 0, 0)) {
        if (!IsDialogMessageW(modal, &msg)) {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    EnableWindow(owner, TRUE);
    SetForegroundWindow(owner);
    return data.accepted;
}

class DesktopApp {
public:
    HINSTANCE hinst = nullptr;
    HWND hwnd = nullptr;
    UINT show_msg = 0;

    // Language: 0 = system, 1 = zh, 2 = en
    DWORD lang_pref = 0;
    bool prevent_sleep = true;
    bool settings_populated = false;
    bool quitting = false;

    HFONT font_regular = nullptr;
    HFONT font_title = nullptr;
    HFONT font_mono = nullptr;

    HWND hTabs = nullptr;
    std::vector<HWND> page_ctrls[5];

    // Overview handles
    HWND hOvTitle = nullptr, hOvState = nullptr, hOvToggle = nullptr, hOvRefresh = nullptr;
    HWND hOvM1 = nullptr, hOvM2 = nullptr, hOvM3 = nullptr, hOvM4 = nullptr;
    HWND hOvRelays = nullptr, hOvKeyLbl = nullptr, hOvKeyEdit = nullptr, hOvKeyCopy = nullptr;

    // Services handles
    HWND hSvAdd = nullptr, hSvEdit = nullptr, hSvRemove = nullptr, hSvScanLocal = nullptr;
    HWND hSvHostEdit = nullptr, hSvScanHost = nullptr, hSvList = nullptr;
    HWND hSvFoundLbl = nullptr, hSvFoundList = nullptr, hSvAddFound = nullptr;

    // Account handles
    HWND hAcInfo = nullptr, hAcCopyDev = nullptr, hAcLeave = nullptr;
    HWND hAcGetCode = nullptr, hAcCancelCode = nullptr;
    HWND hAcShortLbl = nullptr, hAcShortEdit = nullptr, hAcCopyShort = nullptr;
    HWND hAcFullLbl = nullptr, hAcFullEdit = nullptr, hAcCopyFull = nullptr, hAcTimerLbl = nullptr;
    HWND hAcKeyLbl = nullptr, hAcKeyEdit = nullptr, hAcJoinKey = nullptr;

    // Settings handles
    HWND hStNameLbl = nullptr, hStNameEdit = nullptr;
    HWND hStUrlLbl = nullptr, hStUrlEdit = nullptr, hStFetchKey = nullptr;
    HWND hStSKeyLbl = nullptr, hStSKeyEdit = nullptr;
    HWND hStPortLbl = nullptr, hStPortEdit = nullptr;
    HWND hStBindLbl = nullptr, hStBindEdit = nullptr, hStApply = nullptr;
    HWND hStAutoNode = nullptr, hStLoginRun = nullptr, hStPreventSleep = nullptr, hStAutoUpdate = nullptr;
    HWND hStLangLbl = nullptr, hStLangCombo = nullptr;
    HWND hStLockInfo = nullptr, hStLockSet = nullptr, hStLockReset = nullptr;
    HWND hStUpdInfo = nullptr, hStUpdBtn = nullptr;

    // Logs handles
    HWND hLgFilter = nullptr, hLgAutoScroll = nullptr, hLgCopy = nullptr, hLgOpenDir = nullptr, hLgEdit = nullptr;

    EngineBridge engine;
    std::wstring base_dir;
    std::wstring data_dir;
    std::map<uint64_t, std::string> pending_cmd;

    // Live state
    bool service_running = false;
    bool online = false;
    bool suspended = false;
    bool enrolled = false;
    bool locked = false;
    int tunnels = 0;
    std::string node_name = "Palveni Node";
    std::string version;
    std::string latest_version;
    std::string release_download_url;
    bool update_available = false;
    bool can_self_update = false;
    bool update_busy = false;
    bool relaunching = false;
    std::string node_key;
    std::string device_id;
    std::string owner_name;
    std::string account_url;
    std::string short_code;
    std::string full_code;
    BadgeState badge = BadgeState::Stopped;
    BadgeState tray_badge = BadgeState::Stopped;
    bool tray_added = false;
    HICON tray_icon = nullptr;

    std::vector<ServiceRow> services;
    std::vector<ProbedRow> probed;
    uint64_t last_log_seq = 0;
    std::vector<std::string> log_lines;

    bool is_zh() const {
        if (lang_pref == 1) return true;
        if (lang_pref == 2) return false;
        LANGID id = GetUserDefaultUILanguage();
        return PRIMARYLANGID(id) == LANG_CHINESE;
    }

    const wchar_t* tr(const wchar_t* zh_s, const wchar_t* en_s) const {
        return is_zh() ? zh_s : en_s;
    }

    std::wstring state_text() const {
        switch (badge) {
            case BadgeState::Online: return tr(L"在线", L"Online");
            case BadgeState::Connecting: return tr(L"连接中", L"Connecting");
            case BadgeState::WaitingJoin: return tr(L"待加入账号", L"Not Enrolled");
            case BadgeState::Suspended: return tr(L"已暂停", L"Suspended");
            case BadgeState::Stopped: return tr(L"已停止", L"Stopped");
        }
        return L"";
    }

    void init(HWND w) {
        hwnd = w;
        lang_pref = load_ui_pref_dword(L"Language", 0);
        prevent_sleep = load_ui_pref_dword(L"PreventSleep", 1) != 0;
        base_dir = app_base_dir_w();
        data_dir = base_dir + L"\\data";
        CreateDirectoryW(data_dir.c_str(), nullptr);

        rebuild_fonts();
        create_controls();
        layout_controls();
        switch_tab(0);
        add_or_update_tray(true);

        std::wstring node_exe = exe_dir_w() + L"\\palveni-node.exe";
        if (!engine.start(node_exe, data_dir, hwnd)) {
            MessageBoxW(
                hwnd,
                tr(L"无法启动后台核心组件 palveni-node.exe，请检查安装目录是否完整。",
                   L"Cannot start palveni-node.exe in the application directory."),
                L"Palveni Node",
                MB_ICONERROR | MB_OK
            );
        } else {
            poll_now();
            SetTimer(hwnd, TIMER_POLL, 1500, nullptr);
        }
    }

    void rebuild_fonts() {
        UINT dpi = get_window_dpi(hwnd);
        if (font_regular) DeleteObject(font_regular);
        if (font_title) DeleteObject(font_title);
        if (font_mono) DeleteObject(font_mono);
        font_regular = CreateFontW(
            -scale_px(13, dpi), 0, 0, 0, FW_NORMAL, FALSE, FALSE, FALSE,
            DEFAULT_CHARSET, OUT_DEFAULT_PRECIS, CLIP_DEFAULT_PRECIS,
            CLEARTYPE_QUALITY, DEFAULT_PITCH, L"Segoe UI"
        );
        font_title = CreateFontW(
            -scale_px(17, dpi), 0, 0, 0, FW_SEMIBOLD, FALSE, FALSE, FALSE,
            DEFAULT_CHARSET, OUT_DEFAULT_PRECIS, CLIP_DEFAULT_PRECIS,
            CLEARTYPE_QUALITY, DEFAULT_PITCH, L"Segoe UI"
        );
        font_mono = CreateFontW(
            -scale_px(12, dpi), 0, 0, 0, FW_NORMAL, FALSE, FALSE, FALSE,
            DEFAULT_CHARSET, OUT_DEFAULT_PRECIS, CLIP_DEFAULT_PRECIS,
            CLEARTYPE_QUALITY, FIXED_PITCH, L"Consolas"
        );
    }

    HWND make_ctrl(
        int page,
        const wchar_t* cls,
        const wchar_t* text,
        DWORD style,
        int id,
        DWORD ex_style = 0,
        HFONT custom_font = nullptr
    ) {
        HWND c = CreateWindowExW(
            ex_style, cls, text, WS_CHILD | style,
            0, 0, 10, 10, hwnd,
            reinterpret_cast<HMENU>(static_cast<INT_PTR>(id)),
            hinst, nullptr
        );
        SendMessageW(c, WM_SETFONT, reinterpret_cast<WPARAM>(custom_font ? custom_font : font_regular), TRUE);
        if (page >= 0 && page < 5) {
            page_ctrls[page].push_back(c);
        }
        return c;
    }

    void setup_listview_columns() {
        UINT dpi = get_window_dpi(hwnd);
        auto clear_cols = [](HWND lv) {
            while (ListView_DeleteColumn(lv, 0)) {}
        };
        auto add_col = [&](HWND lv, int idx, const wchar_t* text, int width) {
            LVCOLUMNW col{};
            col.mask = LVCF_TEXT | LVCF_WIDTH | LVCF_SUBITEM;
            col.pszText = const_cast<wchar_t*>(text);
            col.cx = scale_px(width, dpi);
            col.iSubItem = idx;
            ListView_InsertColumn(lv, idx, &col);
        };

        clear_cols(hOvRelays);
        add_col(hOvRelays, 0, tr(L"中继节点", L"Relay"), 420);
        add_col(hOvRelays, 1, tr(L"延迟", L"Latency"), 110);
        add_col(hOvRelays, 2, tr(L"角色", L"Role"), 100);

        clear_cols(hSvList);
        add_col(hSvList, 0, tr(L"名称", L"Name"), 180);
        add_col(hSvList, 1, L"ID", 110);
        add_col(hSvList, 2, tr(L"目标地址", L"Target"), 185);
        add_col(hSvList, 3, tr(L"协议", L"Protocol"), 85);
        add_col(hSvList, 4, tr(L"来源", L"Source"), 90);

        clear_cols(hSvFoundList);
        add_col(hSvFoundList, 0, tr(L"发现服务", L"Discovered"), 240);
        add_col(hSvFoundList, 1, tr(L"目标地址", L"Target"), 220);
        add_col(hSvFoundList, 2, tr(L"协议", L"Protocol"), 110);
    }

    void create_controls() {
        hTabs = CreateWindowExW(
            0, WC_TABCONTROLW, L"", WS_CHILD | WS_VISIBLE | WS_CLIPSIBLINGS,
            0, 0, 100, 100, hwnd, reinterpret_cast<HMENU>(static_cast<INT_PTR>(IDC_TABS)), hinst, nullptr
        );
        SendMessageW(hTabs, WM_SETFONT, reinterpret_cast<WPARAM>(font_regular), TRUE);

        // Page 0: Overview
        hOvTitle = make_ctrl(0, L"STATIC", L"Palveni Node", SS_LEFTNOWORDWRAP, IDC_OV_TITLE, 0, font_title);
        hOvState = make_ctrl(0, L"STATIC", L"", SS_LEFTNOWORDWRAP, IDC_OV_STATE);
        hOvRefresh = make_ctrl(0, L"BUTTON", L"", WS_TABSTOP | BS_PUSHBUTTON, IDC_OV_REFRESH);
        hOvToggle = make_ctrl(0, L"BUTTON", L"", WS_TABSTOP | BS_DEFPUSHBUTTON, IDC_OV_TOGGLE);
        hOvM1 = make_ctrl(0, L"STATIC", L"", SS_LEFT, IDC_OV_M1, WS_EX_STATICEDGE);
        hOvM2 = make_ctrl(0, L"STATIC", L"", SS_LEFT, IDC_OV_M2, WS_EX_STATICEDGE);
        hOvM3 = make_ctrl(0, L"STATIC", L"", SS_LEFT, IDC_OV_M3, WS_EX_STATICEDGE);
        hOvM4 = make_ctrl(0, L"STATIC", L"", SS_LEFT, IDC_OV_M4, WS_EX_STATICEDGE);
        hOvRelays = make_ctrl(0, WC_LISTVIEWW, L"", LVS_REPORT | LVS_SINGLESEL | LVS_NOSORTHEADER | WS_BORDER, IDC_OV_RELAYS);
        ListView_SetExtendedListViewStyle(hOvRelays, LVS_EX_FULLROWSELECT | LVS_EX_DOUBLEBUFFER);
        hOvKeyLbl = make_ctrl(0, L"STATIC", L"", SS_LEFTNOWORDWRAP, IDC_OV_KEY_LABEL);
        hOvKeyEdit = make_ctrl(0, L"EDIT", L"", ES_READONLY | ES_AUTOHSCROLL, IDC_OV_KEY_EDIT, WS_EX_CLIENTEDGE, font_mono);
        hOvKeyCopy = make_ctrl(0, L"BUTTON", L"", WS_TABSTOP | BS_PUSHBUTTON, IDC_OV_KEY_COPY);

        // Page 1: Services
        hSvAdd = make_ctrl(1, L"BUTTON", L"", WS_TABSTOP | BS_DEFPUSHBUTTON, IDC_SV_ADD);
        hSvEdit = make_ctrl(1, L"BUTTON", L"", WS_TABSTOP | BS_PUSHBUTTON, IDC_SV_EDIT);
        hSvRemove = make_ctrl(1, L"BUTTON", L"", WS_TABSTOP | BS_PUSHBUTTON, IDC_SV_REMOVE);
        hSvScanLocal = make_ctrl(1, L"BUTTON", L"", WS_TABSTOP | BS_PUSHBUTTON, IDC_SV_SCAN_LOCAL);
        hSvHostEdit = make_ctrl(1, L"EDIT", L"", WS_TABSTOP | ES_AUTOHSCROLL, IDC_SV_HOST_EDIT, WS_EX_CLIENTEDGE);
        SendMessageW(hSvHostEdit, EM_SETCUEBANNER, TRUE, reinterpret_cast<LPARAM>(L"192.168.0.2"));
        hSvScanHost = make_ctrl(1, L"BUTTON", L"", WS_TABSTOP | BS_PUSHBUTTON, IDC_SV_SCAN_HOST);
        hSvList = make_ctrl(1, WC_LISTVIEWW, L"", LVS_REPORT | LVS_SINGLESEL | LVS_SHOWSELALWAYS | LVS_NOSORTHEADER | WS_BORDER, IDC_SV_LIST);
        ListView_SetExtendedListViewStyle(hSvList, LVS_EX_FULLROWSELECT | LVS_EX_DOUBLEBUFFER);
        hSvFoundLbl = make_ctrl(1, L"STATIC", L"", SS_LEFTNOWORDWRAP, IDC_SV_FOUND_LABEL);
        hSvFoundList = make_ctrl(1, WC_LISTVIEWW, L"", LVS_REPORT | LVS_SINGLESEL | LVS_SHOWSELALWAYS | LVS_NOSORTHEADER | WS_BORDER, IDC_SV_FOUND_LIST);
        ListView_SetExtendedListViewStyle(hSvFoundList, LVS_EX_FULLROWSELECT | LVS_EX_DOUBLEBUFFER);
        hSvAddFound = make_ctrl(1, L"BUTTON", L"", WS_TABSTOP | BS_PUSHBUTTON, IDC_SV_ADD_FOUND);

        // Page 2: Account
        hAcInfo = make_ctrl(2, L"EDIT", L"", ES_MULTILINE | ES_READONLY, IDC_AC_INFO, WS_EX_CLIENTEDGE);
        hAcCopyDev = make_ctrl(2, L"BUTTON", L"", WS_TABSTOP | BS_PUSHBUTTON, IDC_AC_COPY_DEV);
        hAcLeave = make_ctrl(2, L"BUTTON", L"", WS_TABSTOP | BS_PUSHBUTTON, IDC_AC_LEAVE);
        hAcGetCode = make_ctrl(2, L"BUTTON", L"", WS_TABSTOP | BS_DEFPUSHBUTTON, IDC_AC_GET_CODE);
        hAcCancelCode = make_ctrl(2, L"BUTTON", L"", WS_TABSTOP | BS_PUSHBUTTON, IDC_AC_CANCEL_CODE);
        hAcTimerLbl = make_ctrl(2, L"STATIC", L"", SS_LEFTNOWORDWRAP, IDC_AC_TIMER_LBL, 0, font_mono);
        hAcShortLbl = make_ctrl(2, L"STATIC", L"", SS_LEFTNOWORDWRAP, IDC_AC_SHORT_LBL);
        hAcShortEdit = make_ctrl(2, L"EDIT", L"", ES_READONLY | ES_AUTOHSCROLL, IDC_AC_SHORT_EDIT, WS_EX_CLIENTEDGE, font_mono);
        hAcCopyShort = make_ctrl(2, L"BUTTON", L"", WS_TABSTOP | BS_PUSHBUTTON, IDC_AC_COPY_SHORT);
        hAcFullLbl = make_ctrl(2, L"STATIC", L"", SS_LEFTNOWORDWRAP, IDC_AC_FULL_LBL);
        hAcFullEdit = make_ctrl(2, L"EDIT", L"", ES_READONLY | ES_AUTOHSCROLL, IDC_AC_FULL_EDIT, WS_EX_CLIENTEDGE, font_mono);
        hAcCopyFull = make_ctrl(2, L"BUTTON", L"", WS_TABSTOP | BS_PUSHBUTTON, IDC_AC_COPY_FULL);
        hAcKeyLbl = make_ctrl(2, L"STATIC", L"", SS_LEFTNOWORDWRAP, IDC_AC_KEY_LBL);
        hAcKeyEdit = make_ctrl(2, L"EDIT", L"", WS_TABSTOP | ES_AUTOHSCROLL, IDC_AC_KEY_EDIT, WS_EX_CLIENTEDGE, font_mono);
        hAcJoinKey = make_ctrl(2, L"BUTTON", L"", WS_TABSTOP | BS_PUSHBUTTON, IDC_AC_JOIN_KEY);

        // Page 3: Settings
        hStNameLbl = make_ctrl(3, L"STATIC", L"", SS_LEFTNOWORDWRAP, IDC_ST_NAME_LBL);
        hStNameEdit = make_ctrl(3, L"EDIT", L"", WS_TABSTOP | ES_AUTOHSCROLL, IDC_ST_NAME_EDIT, WS_EX_CLIENTEDGE);
        hStUrlLbl = make_ctrl(3, L"STATIC", L"", SS_LEFTNOWORDWRAP, IDC_ST_URL_LBL);
        hStUrlEdit = make_ctrl(3, L"EDIT", L"", WS_TABSTOP | ES_AUTOHSCROLL, IDC_ST_URL_EDIT, WS_EX_CLIENTEDGE);
        hStFetchKey = make_ctrl(3, L"BUTTON", L"", WS_TABSTOP | BS_PUSHBUTTON, IDC_ST_FETCH_KEY);
        hStSKeyLbl = make_ctrl(3, L"STATIC", L"", SS_LEFTNOWORDWRAP, IDC_ST_SKEY_LBL);
        hStSKeyEdit = make_ctrl(3, L"EDIT", L"", WS_TABSTOP | ES_AUTOHSCROLL, IDC_ST_SKEY_EDIT, WS_EX_CLIENTEDGE, font_mono);
        hStPortLbl = make_ctrl(3, L"STATIC", L"", SS_LEFTNOWORDWRAP, IDC_ST_PORT_LBL);
        hStPortEdit = make_ctrl(3, L"EDIT", L"", WS_TABSTOP | ES_AUTOHSCROLL, IDC_ST_PORT_EDIT, WS_EX_CLIENTEDGE);
        hStBindLbl = make_ctrl(3, L"STATIC", L"", SS_LEFTNOWORDWRAP, IDC_ST_BIND_LBL);
        hStBindEdit = make_ctrl(3, L"EDIT", L"", WS_TABSTOP | ES_AUTOHSCROLL, IDC_ST_BIND_EDIT, WS_EX_CLIENTEDGE);
        hStApply = make_ctrl(3, L"BUTTON", L"", WS_TABSTOP | BS_DEFPUSHBUTTON, IDC_ST_APPLY);

        hStAutoNode = make_ctrl(3, L"BUTTON", L"", WS_TABSTOP | BS_AUTOCHECKBOX, IDC_ST_AUTOSTART_NODE);
        hStLoginRun = make_ctrl(3, L"BUTTON", L"", WS_TABSTOP | BS_AUTOCHECKBOX, IDC_ST_LOGIN_RUN);
        hStPreventSleep = make_ctrl(3, L"BUTTON", L"", WS_TABSTOP | BS_AUTOCHECKBOX, IDC_ST_PREVENT_SLEEP);
        hStAutoUpdate = make_ctrl(3, L"BUTTON", L"", WS_TABSTOP | BS_AUTOCHECKBOX, IDC_ST_AUTO_UPDATE);
        hStLangLbl = make_ctrl(3, L"STATIC", L"", SS_LEFTNOWORDWRAP, IDC_ST_LANG_LBL);
        hStLangCombo = make_ctrl(3, L"COMBOBOX", L"", WS_TABSTOP | CBS_DROPDOWNLIST, IDC_ST_LANG_COMBO);

        hStLockInfo = make_ctrl(3, L"STATIC", L"", SS_LEFTNOWORDWRAP, IDC_ST_LOCK_INFO);
        hStLockSet = make_ctrl(3, L"BUTTON", L"", WS_TABSTOP | BS_PUSHBUTTON, IDC_ST_LOCK_SET);
        hStLockReset = make_ctrl(3, L"BUTTON", L"", WS_TABSTOP | BS_PUSHBUTTON, IDC_ST_LOCK_RESET);

        hStUpdInfo = make_ctrl(3, L"STATIC", L"", SS_LEFTNOWORDWRAP, IDC_ST_UPD_INFO);
        hStUpdBtn = make_ctrl(3, L"BUTTON", L"", WS_TABSTOP | BS_PUSHBUTTON, IDC_ST_UPD_BTN);

        // Page 4: Logs
        hLgFilter = make_ctrl(4, L"EDIT", L"", WS_TABSTOP | ES_AUTOHSCROLL, IDC_LG_FILTER, WS_EX_CLIENTEDGE);
        hLgAutoScroll = make_ctrl(4, L"BUTTON", L"", WS_TABSTOP | BS_AUTOCHECKBOX, IDC_LG_AUTOSCROLL);
        SendMessageW(hLgAutoScroll, BM_SETCHECK, BST_CHECKED, 0);
        hLgCopy = make_ctrl(4, L"BUTTON", L"", WS_TABSTOP | BS_PUSHBUTTON, IDC_LG_COPY);
        hLgOpenDir = make_ctrl(4, L"BUTTON", L"", WS_TABSTOP | BS_PUSHBUTTON, IDC_LG_OPEN_DIR);
        hLgEdit = make_ctrl(
            4, L"EDIT", L"",
            ES_MULTILINE | ES_READONLY | ES_AUTOVSCROLL | WS_VSCROLL | WS_HSCROLL,
            IDC_LG_EDIT, WS_EX_CLIENTEDGE, font_mono
        );
        SendMessageW(hLgEdit, EM_SETLIMITTEXT, 0, 0);

        SendMessageW(hStLoginRun, BM_SETCHECK, is_login_autostart_enabled() ? BST_CHECKED : BST_UNCHECKED, 0);
        SendMessageW(hStPreventSleep, BM_SETCHECK, prevent_sleep ? BST_CHECKED : BST_UNCHECKED, 0);

        refresh_static_labels();
    }

    void refresh_static_labels() {
        int cur_tab = TabCtrl_GetCurSel(hTabs);
        if (cur_tab < 0) cur_tab = 0;
        TabCtrl_DeleteAllItems(hTabs);
        const wchar_t* tabs[5] = {
            tr(L"概览", L"Overview"),
            tr(L"服务", L"Services"),
            tr(L"账号", L"Account"),
            tr(L"设置", L"Settings"),
            tr(L"日志", L"Logs"),
        };
        for (int i = 0; i < 5; ++i) {
            TCITEMW item{};
            item.mask = TCIF_TEXT;
            item.pszText = const_cast<wchar_t*>(tabs[i]);
            TabCtrl_InsertItem(hTabs, i, &item);
        }
        TabCtrl_SetCurSel(hTabs, cur_tab);

        setup_listview_columns();

        SetWindowTextW(hOvRefresh, tr(L"刷新网络", L"Refresh"));
        SetWindowTextW(hOvToggle, service_running ? tr(L"停止", L"Stop") : tr(L"启动", L"Start"));
        SetWindowTextW(hOvKeyLbl, tr(L"节点公钥", L"Node Key"));
        SetWindowTextW(hOvKeyCopy, tr(L"复制", L"Copy"));

        SetWindowTextW(hSvAdd, tr(L"添加…", L"Add…"));
        SetWindowTextW(hSvEdit, tr(L"编辑…", L"Edit…"));
        SetWindowTextW(hSvRemove, tr(L"移除", L"Remove"));
        SetWindowTextW(hSvScanLocal, tr(L"扫描本机", L"Scan Local"));
        SetWindowTextW(hSvScanHost, tr(L"扫描局域网", L"Scan Host"));
        SetWindowTextW(hSvFoundLbl, tr(L"发现可添加的服务（双击或选中后点击添加）", L"Discovered Services"));
        SetWindowTextW(hSvAddFound, tr(L"添加选中", L"Add Selected"));

        SetWindowTextW(hAcCopyDev, tr(L"复制设备 ID", L"Copy Device ID"));
        SetWindowTextW(hAcLeave, tr(L"退出账号…", L"Leave Account…"));
        SetWindowTextW(hAcGetCode, tr(L"获取配对码", L"Get Pairing Code"));
        SetWindowTextW(hAcCancelCode, tr(L"取消", L"Cancel"));
        SetWindowTextW(hAcShortLbl, tr(L"局域网短码", L"LAN Code"));
        SetWindowTextW(hAcCopyShort, tr(L"复制", L"Copy"));
        SetWindowTextW(hAcFullLbl, tr(L"完整配对码", L"Full Code"));
        SetWindowTextW(hAcCopyFull, tr(L"复制", L"Copy"));
        SetWindowTextW(hAcKeyLbl, tr(L"一次性密钥", L"Enrollment Key"));
        SetWindowTextW(hAcJoinKey, tr(L"加入", L"Join"));
        SendMessageW(hAcKeyEdit, EM_SETCUEBANNER, TRUE, reinterpret_cast<LPARAM>(tr(L"粘贴一次性密钥", L"Paste enrollment key")));

        SetWindowTextW(hStNameLbl, tr(L"名称", L"Name"));
        SetWindowTextW(hStUrlLbl, tr(L"控制服务器", L"Control Server"));
        SetWindowTextW(hStFetchKey, tr(L"获取公钥", L"Fetch Key"));
        SetWindowTextW(hStSKeyLbl, tr(L"服务器公钥", L"Server Key"));
        SetWindowTextW(hStPortLbl, tr(L"UDP 端口", L"UDP Port"));
        SendMessageW(hStPortEdit, EM_SETCUEBANNER, TRUE, reinterpret_cast<LPARAM>(tr(L"自动 (0)", L"Auto (0)")));
        SetWindowTextW(hStBindLbl, tr(L"绑定 IP", L"Bind IPs"));
        SendMessageW(hStBindEdit, EM_SETCUEBANNER, TRUE, reinterpret_cast<LPARAM>(tr(L"自动", L"Auto")));
        SetWindowTextW(hStApply, tr(L"应用设置", L"Apply"));
        SetWindowTextW(hStAutoNode, tr(L"启动时自动运行节点", L"Auto-start Node"));
        SetWindowTextW(hStLoginRun, tr(L"登录 Windows 时自动启动", L"Start at Windows Login"));
        SetWindowTextW(hStPreventSleep, tr(L"运行时防止系统休眠", L"Prevent Idle Sleep"));
        SetWindowTextW(hStAutoUpdate, tr(L"空闲时自动更新", L"Auto-update When Idle"));
        SetWindowTextW(hStLangLbl, tr(L"语言", L"Language"));

        SendMessageW(hStLangCombo, CB_RESETCONTENT, 0, 0);
        SendMessageW(hStLangCombo, CB_ADDSTRING, 0, reinterpret_cast<LPARAM>(tr(L"跟随系统", L"System")));
        SendMessageW(hStLangCombo, CB_ADDSTRING, 0, reinterpret_cast<LPARAM>(L"简体中文"));
        SendMessageW(hStLangCombo, CB_ADDSTRING, 0, reinterpret_cast<LPARAM>(L"English"));
        SendMessageW(hStLangCombo, CB_SETCURSEL, static_cast<WPARAM>(lang_pref), 0);

        SetWindowTextW(hStLockSet, tr(L"设置锁公钥…", L"Set Lock Keys…"));
        SetWindowTextW(hStLockReset, tr(L"重置锁…", L"Reset Lock…"));
        refresh_update_controls();

        SendMessageW(hLgFilter, EM_SETCUEBANNER, TRUE, reinterpret_cast<LPARAM>(tr(L"筛选日志", L"Filter")));
        SetWindowTextW(hLgAutoScroll, tr(L"自动滚动", L"Auto-scroll"));
        SetWindowTextW(hLgCopy, tr(L"复制", L"Copy"));
        SetWindowTextW(hLgOpenDir, tr(L"数据目录", L"Data Folder"));
    }

    void layout_controls() {
        RECT rc{};
        GetClientRect(hwnd, &rc);
        UINT dpi = get_window_dpi(hwnd);
        int pad = scale_px(14, dpi);
        int cw = (rc.right - rc.left) - pad * 2;
        int ch = (rc.bottom - rc.top) - pad * 2;
        if (cw < 100 || ch < 100) return;

        MoveWindow(hTabs, pad, pad, cw, ch, TRUE);
        RECT page = {pad, pad, pad + cw, pad + ch};
        TabCtrl_AdjustRect(hTabs, FALSE, &page);

        int px = page.left + scale_px(14, dpi);
        int py = page.top + scale_px(14, dpi);
        int pw = (page.right - page.left) - scale_px(28, dpi);
        int ph = (page.bottom - page.top) - scale_px(28, dpi);

        // Overview layout
        int btn_w = scale_px(88, dpi);
        int btn_h = scale_px(30, dpi);
        MoveWindow(hOvTitle, px, py, pw - btn_w * 2 - scale_px(16, dpi), scale_px(26, dpi), TRUE);
        MoveWindow(hOvState, px, py + scale_px(28, dpi), pw - btn_w * 2 - scale_px(16, dpi), scale_px(22, dpi), TRUE);
        MoveWindow(hOvRefresh, px + pw - btn_w * 2 - scale_px(8, dpi), py + scale_px(10, dpi), btn_w, btn_h, TRUE);
        MoveWindow(hOvToggle, px + pw - btn_w, py + scale_px(10, dpi), btn_w, btn_h, TRUE);

        int tile_y = py + scale_px(64, dpi);
        int gap = scale_px(10, dpi);
        int tile_w = (pw - gap * 3) / 4;
        int tile_h = scale_px(54, dpi);
        MoveWindow(hOvM1, px, tile_y, tile_w, tile_h, TRUE);
        MoveWindow(hOvM2, px + (tile_w + gap), tile_y, tile_w, tile_h, TRUE);
        MoveWindow(hOvM3, px + (tile_w + gap) * 2, tile_y, tile_w, tile_h, TRUE);
        MoveWindow(hOvM4, px + (tile_w + gap) * 3, tile_y, pw - (tile_w + gap) * 3, tile_h, TRUE);

        int key_y = py + ph - scale_px(30, dpi);
        int relay_y = tile_y + tile_h + scale_px(14, dpi);
        int relay_h = key_y - relay_y - scale_px(14, dpi);
        if (relay_h < scale_px(80, dpi)) relay_h = scale_px(80, dpi);
        MoveWindow(hOvRelays, px, relay_y, pw, relay_h, TRUE);

        int kl_w = scale_px(76, dpi);
        int kc_w = scale_px(72, dpi);
        MoveWindow(hOvKeyLbl, px, key_y + scale_px(4, dpi), kl_w, scale_px(22, dpi), TRUE);
        MoveWindow(hOvKeyEdit, px + kl_w, key_y, pw - kl_w - kc_w - scale_px(8, dpi), scale_px(26, dpi), TRUE);
        MoveWindow(hOvKeyCopy, px + pw - kc_w, key_y - scale_px(1, dpi), kc_w, scale_px(28, dpi), TRUE);

        // Services layout
        int sb_w = scale_px(80, dpi);
        int x = px;
        MoveWindow(hSvAdd, x, py, sb_w, btn_h, TRUE); x += sb_w + scale_px(6, dpi);
        MoveWindow(hSvEdit, x, py, sb_w, btn_h, TRUE); x += sb_w + scale_px(6, dpi);
        MoveWindow(hSvRemove, x, py, sb_w, btn_h, TRUE); x += sb_w + scale_px(14, dpi);
        MoveWindow(hSvScanLocal, x, py, scale_px(88, dpi), btn_h, TRUE); x += scale_px(96, dpi);
        int host_scan_w = scale_px(94, dpi);
        int host_edit_w = px + pw - x - host_scan_w - scale_px(6, dpi);
        if (host_edit_w < scale_px(90, dpi)) host_edit_w = scale_px(90, dpi);
        MoveWindow(hSvHostEdit, x, py + scale_px(2, dpi), host_edit_w, scale_px(26, dpi), TRUE);
        MoveWindow(hSvScanHost, px + pw - host_scan_w, py, host_scan_w, btn_h, TRUE);

        int sv_top = py + btn_h + scale_px(10, dpi);
        int found_h = scale_px(110, dpi);
        int sv_main_h = ph - (btn_h + scale_px(10, dpi)) - found_h - scale_px(36, dpi);
        if (sv_main_h < scale_px(100, dpi)) sv_main_h = scale_px(100, dpi);
        MoveWindow(hSvList, px, sv_top, pw, sv_main_h, TRUE);
        int fl_y = sv_top + sv_main_h + scale_px(10, dpi);
        MoveWindow(hSvFoundLbl, px, fl_y + scale_px(4, dpi), pw - scale_px(100, dpi), scale_px(22, dpi), TRUE);
        MoveWindow(hSvAddFound, px + pw - scale_px(92, dpi), fl_y, scale_px(92, dpi), scale_px(26, dpi), TRUE);
        MoveWindow(hSvFoundList, px, fl_y + scale_px(28, dpi), pw, found_h, TRUE);

        // Account layout
        MoveWindow(hAcInfo, px, py, pw, scale_px(106, dpi), TRUE);
        MoveWindow(hAcCopyDev, px, py + scale_px(118, dpi), scale_px(120, dpi), btn_h, TRUE);
        MoveWindow(hAcLeave, px + scale_px(130, dpi), py + scale_px(118, dpi), scale_px(120, dpi), btn_h, TRUE);

        MoveWindow(hAcGetCode, px, py, scale_px(136, dpi), btn_h, TRUE);
        MoveWindow(hAcCancelCode, px + scale_px(146, dpi), py, scale_px(88, dpi), btn_h, TRUE);
        MoveWindow(hAcTimerLbl, px + scale_px(248, dpi), py + scale_px(6, dpi), scale_px(100, dpi), scale_px(22, dpi), TRUE);

        int cy_ac = py + scale_px(46, dpi);
        int lbl_w = scale_px(96, dpi);
        MoveWindow(hAcShortLbl, px, cy_ac + scale_px(4, dpi), lbl_w, scale_px(22, dpi), TRUE);
        MoveWindow(hAcShortEdit, px + lbl_w, cy_ac, scale_px(240, dpi), scale_px(28, dpi), TRUE);
        MoveWindow(hAcCopyShort, px + lbl_w + scale_px(248, dpi), cy_ac, scale_px(76, dpi), scale_px(28, dpi), TRUE);

        cy_ac += scale_px(40, dpi);
        MoveWindow(hAcFullLbl, px, cy_ac + scale_px(4, dpi), lbl_w, scale_px(22, dpi), TRUE);
        MoveWindow(hAcFullEdit, px + lbl_w, cy_ac, scale_px(320, dpi), scale_px(28, dpi), TRUE);
        MoveWindow(hAcCopyFull, px + lbl_w + scale_px(328, dpi), cy_ac, scale_px(76, dpi), scale_px(28, dpi), TRUE);

        cy_ac += scale_px(56, dpi);
        MoveWindow(hAcKeyLbl, px, cy_ac + scale_px(4, dpi), lbl_w, scale_px(22, dpi), TRUE);
        MoveWindow(hAcKeyEdit, px + lbl_w, cy_ac, pw - lbl_w - scale_px(92, dpi), scale_px(28, dpi), TRUE);
        MoveWindow(hAcJoinKey, px + pw - scale_px(84, dpi), cy_ac, scale_px(84, dpi), scale_px(28, dpi), TRUE);

        // Settings layout
        int sy = py;
        int sl_w = scale_px(102, dpi);
        int row_h = scale_px(34, dpi);
        MoveWindow(hStNameLbl, px, sy + scale_px(4, dpi), sl_w, scale_px(22, dpi), TRUE);
        MoveWindow(hStNameEdit, px + sl_w, sy, pw - sl_w, scale_px(26, dpi), TRUE);
        sy += row_h;

        int fk_w = scale_px(88, dpi);
        MoveWindow(hStUrlLbl, px, sy + scale_px(4, dpi), sl_w, scale_px(22, dpi), TRUE);
        MoveWindow(hStUrlEdit, px + sl_w, sy, pw - sl_w - fk_w - scale_px(8, dpi), scale_px(26, dpi), TRUE);
        MoveWindow(hStFetchKey, px + pw - fk_w, sy - scale_px(1, dpi), fk_w, scale_px(28, dpi), TRUE);
        sy += row_h;

        MoveWindow(hStSKeyLbl, px, sy + scale_px(4, dpi), sl_w, scale_px(22, dpi), TRUE);
        MoveWindow(hStSKeyEdit, px + sl_w, sy, pw - sl_w, scale_px(26, dpi), TRUE);
        sy += row_h;

        int half_w = (pw - sl_w - scale_px(90, dpi)) / 2;
        MoveWindow(hStPortLbl, px, sy + scale_px(4, dpi), sl_w, scale_px(22, dpi), TRUE);
        MoveWindow(hStPortEdit, px + sl_w, sy, scale_px(110, dpi), scale_px(26, dpi), TRUE);
        MoveWindow(hStBindLbl, px + sl_w + scale_px(126, dpi), sy + scale_px(4, dpi), scale_px(72, dpi), scale_px(22, dpi), TRUE);
        int bind_x = px + sl_w + scale_px(198, dpi);
        MoveWindow(hStBindEdit, bind_x, sy, px + pw - bind_x - scale_px(100, dpi), scale_px(26, dpi), TRUE);
        (void)half_w;
        MoveWindow(hStApply, px + pw - scale_px(92, dpi), sy - scale_px(1, dpi), scale_px(92, dpi), scale_px(28, dpi), TRUE);
        sy += row_h + scale_px(10, dpi);

        int chk_w = (pw - scale_px(16, dpi)) / 2;
        MoveWindow(hStAutoNode, px, sy, chk_w, scale_px(24, dpi), TRUE);
        MoveWindow(hStLoginRun, px + chk_w, sy, chk_w, scale_px(24, dpi), TRUE);
        sy += scale_px(28, dpi);
        MoveWindow(hStPreventSleep, px, sy, chk_w, scale_px(24, dpi), TRUE);
        MoveWindow(hStAutoUpdate, px + chk_w, sy, chk_w, scale_px(24, dpi), TRUE);
        sy += scale_px(32, dpi);
        MoveWindow(hStLangLbl, px, sy + scale_px(3, dpi), scale_px(64, dpi), scale_px(22, dpi), TRUE);
        MoveWindow(hStLangCombo, px + scale_px(68, dpi), sy, scale_px(148, dpi), scale_px(160, dpi), TRUE);
        sy += scale_px(38, dpi);

        MoveWindow(hStLockInfo, px, sy + scale_px(5, dpi), pw - scale_px(210, dpi), scale_px(22, dpi), TRUE);
        MoveWindow(hStLockSet, px + pw - scale_px(200, dpi), sy, scale_px(104, dpi), scale_px(28, dpi), TRUE);
        MoveWindow(hStLockReset, px + pw - scale_px(88, dpi), sy, scale_px(88, dpi), scale_px(28, dpi), TRUE);
        sy += scale_px(38, dpi);

        MoveWindow(hStUpdInfo, px, sy + scale_px(5, dpi), pw - scale_px(150, dpi), scale_px(22, dpi), TRUE);
        MoveWindow(hStUpdBtn, px + pw - scale_px(140, dpi), sy, scale_px(140, dpi), scale_px(28, dpi), TRUE);

        // Logs layout
        MoveWindow(hLgFilter, px, py + scale_px(1, dpi), scale_px(200, dpi), scale_px(26, dpi), TRUE);
        MoveWindow(hLgAutoScroll, px + scale_px(214, dpi), py + scale_px(2, dpi), scale_px(110, dpi), scale_px(24, dpi), TRUE);
        MoveWindow(hLgCopy, px + pw - scale_px(176, dpi), py, scale_px(80, dpi), scale_px(28, dpi), TRUE);
        MoveWindow(hLgOpenDir, px + pw - scale_px(88, dpi), py, scale_px(88, dpi), scale_px(28, dpi), TRUE);
        MoveWindow(hLgEdit, px, py + scale_px(36, dpi), pw, ph - scale_px(36, dpi), TRUE);
    }

    void switch_tab(int idx) {
        for (int p = 0; p < 5; ++p) {
            for (HWND c : page_ctrls[p]) {
                ShowWindow(c, p == idx ? SW_SHOW : SW_HIDE);
            }
        }
        if (idx == 2) {
            update_account_visibility();
        }
    }

    void update_account_visibility() {
        if (TabCtrl_GetCurSel(hTabs) != 2) return;
        int en_cmd = enrolled ? SW_SHOW : SW_HIDE;
        int un_cmd = enrolled ? SW_HIDE : SW_SHOW;
        ShowWindow(hAcInfo, en_cmd);
        ShowWindow(hAcCopyDev, en_cmd);
        ShowWindow(hAcLeave, en_cmd);

        ShowWindow(hAcGetCode, un_cmd);
        bool has_code = !enrolled && !full_code.empty();
        ShowWindow(hAcCancelCode, has_code ? SW_SHOW : SW_HIDE);
        ShowWindow(hAcTimerLbl, has_code ? SW_SHOW : SW_HIDE);
        ShowWindow(hAcShortLbl, un_cmd);
        ShowWindow(hAcShortEdit, un_cmd);
        ShowWindow(hAcCopyShort, un_cmd);
        ShowWindow(hAcFullLbl, un_cmd);
        ShowWindow(hAcFullEdit, un_cmd);
        ShowWindow(hAcCopyFull, un_cmd);
        ShowWindow(hAcKeyLbl, un_cmd);
        ShowWindow(hAcKeyEdit, un_cmd);
        ShowWindow(hAcJoinKey, un_cmd);
    }

    void poll_now() {
        jmini::Value req = jmini::Value::make_object();
        req["cmd"] = jmini::Value::make_string("status");
        pending_cmd[engine.send(req)] = "status";

        jmini::Value lreq = jmini::Value::make_object();
        lreq["cmd"] = jmini::Value::make_string("logs_since");
        lreq["after"] = jmini::Value::make_int(static_cast<int64_t>(last_log_seq));
        lreq["limit"] = jmini::Value::make_int(300);
        pending_cmd[engine.send(lreq)] = "logs_since";
    }

    void update_sleep_execution_state() {
        if (prevent_sleep && service_running) {
            SetThreadExecutionState(ES_CONTINUOUS | ES_SYSTEM_REQUIRED);
        } else {
            SetThreadExecutionState(ES_CONTINUOUS);
        }
    }

    void add_or_update_tray(bool force = false) {
        if (!force && tray_added && tray_badge == badge) return;
        HICON next_icon = create_badged_tray_icon(hinst, badge);
        NOTIFYICONDATAW nid{};
        nid.cbSize = sizeof(nid);
        nid.hWnd = hwnd;
        nid.uID = 1;
        nid.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
        nid.uCallbackMessage = WM_TRAYICON;
        nid.hIcon = next_icon;
        std::wstring tip = L"Palveni Node — " + state_text();
        size_t cap = (sizeof(nid.szTip) / sizeof(nid.szTip[0])) - 1;
        size_t n = tip.size() < cap ? tip.size() : cap;
        std::memcpy(nid.szTip, tip.data(), n * sizeof(wchar_t));
        nid.szTip[n] = L'\0';

        if (!tray_added) {
            Shell_NotifyIconW(NIM_ADD, &nid);
            tray_added = true;
        } else {
            Shell_NotifyIconW(NIM_MODIFY, &nid);
        }
        if (tray_icon) DestroyIcon(tray_icon);
        tray_icon = next_icon;
        tray_badge = badge;
    }

    void remove_tray() {
        if (!tray_added) return;
        NOTIFYICONDATAW nid{};
        nid.cbSize = sizeof(nid);
        nid.hWnd = hwnd;
        nid.uID = 1;
        Shell_NotifyIconW(NIM_DELETE, &nid);
        tray_added = false;
        if (tray_icon) {
            DestroyIcon(tray_icon);
            tray_icon = nullptr;
        }
    }

    void show_tray_menu() {
        HMENU menu = CreatePopupMenu();
        std::wstring hdr = state_text();
        if (badge == BadgeState::Online) {
            hdr += is_zh()
                ? (L" · " + std::to_wstring(tunnels) + L" 条隧道")
                : (L" · " + std::to_wstring(tunnels) + (tunnels == 1 ? L" tunnel" : L" tunnels"));
        }
        AppendMenuW(menu, MF_STRING | MF_DISABLED | MF_GRAYED, 0, hdr.c_str());
        AppendMenuW(menu, MF_SEPARATOR, 0, nullptr);
        AppendMenuW(menu, MF_STRING, IDM_TRAY_OPEN, tr(L"打开主窗口", L"Open Palveni Node"));
        AppendMenuW(menu, MF_SEPARATOR, 0, nullptr);
        AppendMenuW(
            menu,
            MF_STRING,
            IDM_TRAY_TOGGLE,
            service_running ? tr(L"停止节点", L"Stop Node") : tr(L"启动节点", L"Start Node")
        );
        if (service_running) {
            AppendMenuW(menu, MF_STRING, IDM_TRAY_REFRESH, tr(L"刷新网络", L"Refresh Network"));
        }
        AppendMenuW(menu, MF_SEPARATOR, 0, nullptr);
        AppendMenuW(
            menu,
            MF_STRING | (is_login_autostart_enabled() ? MF_CHECKED : MF_UNCHECKED),
            IDM_TRAY_LOGIN,
            tr(L"登录时自动启动", L"Start at Login")
        );
        AppendMenuW(
            menu,
            MF_STRING | (prevent_sleep ? MF_CHECKED : MF_UNCHECKED),
            IDM_TRAY_SLEEP,
            tr(L"防止系统休眠", L"Prevent Idle Sleep")
        );
        AppendMenuW(menu, MF_SEPARATOR, 0, nullptr);
        std::wstring upd_label;
        if (update_available && !latest_version.empty()) {
            upd_label = is_zh()
                ? (L"更新到 v" + u8_to_w(latest_version))
                : (L"Update to v" + u8_to_w(latest_version));
        } else {
            upd_label = tr(L"检查更新…", L"Check for Updates…");
        }
        AppendMenuW(menu, MF_STRING | (update_busy ? MF_DISABLED | MF_GRAYED : 0), IDM_TRAY_UPDATE, upd_label.c_str());
        AppendMenuW(menu, MF_SEPARATOR, 0, nullptr);
        AppendMenuW(menu, MF_STRING, IDM_TRAY_QUIT, tr(L"退出 Palveni Node", L"Quit Palveni Node"));

        POINT pt{};
        GetCursorPos(&pt);
        SetForegroundWindow(hwnd);
        TrackPopupMenu(menu, TPM_RIGHTBUTTON, pt.x, pt.y, 0, hwnd, nullptr);
        DestroyMenu(menu);
    }

    void process_rpc_lines() {
        std::string line;
        while (engine.pop_line(line)) {
            jmini::Value msg;
            if (!jmini::parse(line, msg)) continue;
            uint64_t id = static_cast<uint64_t>(msg.get("id").i64());
            std::string cmd;
            auto it = pending_cmd.find(id);
            if (it != pending_cmd.end()) {
                cmd = it->second;
                pending_cmd.erase(it);
            }
            if (!msg.get("ok").boolean()) {
                if (cmd == "check_update" || cmd == "apply_update") {
                    update_busy = false;
                    refresh_update_controls();
                }
                std::string err = msg.get("error").str("Request failed");
                if (cmd != "status" && cmd != "logs_since") {
                    MessageBoxW(hwnd, u8_to_w(err).c_str(), L"Palveni Node", MB_ICONWARNING | MB_OK);
                }
                continue;
            }
            const jmini::Value& res = msg.get("result");
            if (cmd == "status") {
                apply_status(res);
            } else if (cmd == "logs_since") {
                apply_logs(res);
            } else if (cmd == "probe_local" || cmd == "probe_host") {
                apply_probed(res);
            } else if (cmd == "fetch_server_key") {
                std::string sk = res.get("serverKey").str();
                if (!sk.empty()) {
                    SetWindowTextW(hStSKeyEdit, u8_to_w(sk).c_str());
                }
            } else if (cmd == "check_update") {
                update_busy = false;
                apply_update_view(res, true);
            } else if (cmd == "apply_update") {
                update_busy = false;
                apply_update_view(res, false);
                if (!res.get("pendingRestartVersion").str().empty()) {
                    relaunch_self();
                    return;
                }
            } else {
                poll_now();
            }
        }
    }

    void apply_status(const jmini::Value& s) {
        service_running = s.get("serviceRunning").boolean();
        online = s.get("online").boolean();
        suspended = s.get("suspended").boolean();
        tunnels = static_cast<int>(s.get("tunnels").i64());
        node_name = s.get("name").str("Palveni Node");
        version = s.get("version").str();
        node_key = s.get("nodeKey").str();

        const jmini::Value& acc = s.get("account");
        enrolled = acc.is_object();
        if (enrolled) {
            owner_name = acc.get("ownerName").str();
            device_id = acc.get("deviceId").str();
            account_url = acc.get("controlUrl").str();
        } else {
            owner_name.clear();
            device_id.clear();
            account_url.clear();
        }

        if (!service_running) badge = BadgeState::Stopped;
        else if (suspended) badge = BadgeState::Suspended;
        else if (!enrolled) badge = BadgeState::WaitingJoin;
        else if (online) badge = BadgeState::Online;
        else badge = BadgeState::Connecting;

        update_sleep_execution_state();
        add_or_update_tray(false);

        set_ctrl_text_if_changed(hOvTitle, u8_to_w(node_name));
        std::wstring st = state_text();
        if (enrolled && !owner_name.empty()) {
            st += L" · " + u8_to_w(owner_name);
        }
        if (!version.empty()) {
            st += L"   (v" + u8_to_w(version) + L")";
        }
        set_ctrl_text_if_changed(hOvState, st);
        set_ctrl_text_if_changed(hOvToggle, service_running ? tr(L"停止", L"Stop") : tr(L"启动", L"Start"));
        set_ctrl_text_if_changed(hOvKeyEdit, u8_to_w(node_key));

        int svc_cnt = static_cast<int>(s.get("services").i64());
        std::string home_relay = s.get("homeRelay").str("—");
        size_t pos = home_relay.find("://");
        if (pos != std::string::npos) home_relay = home_relay.substr(pos + 3);
        while (!home_relay.empty() && home_relay.back() == '/') home_relay.pop_back();

        const jmini::Value& net = s.get("network");
        std::string net_str;
        if (net.get("udpV4").boolean()) net_str += "IPv4";
        if (net.get("udpV6").boolean()) {
            if (!net_str.empty()) net_str += " · ";
            net_str += "IPv6";
        }
        if (net_str.empty()) net_str = "—";

        set_ctrl_text_if_changed(hOvM1, std::wstring(tr(L" 活跃隧道\r\n ", L" Tunnels\r\n ")) + std::to_wstring(tunnels));
        set_ctrl_text_if_changed(hOvM2, std::wstring(tr(L" 开放服务\r\n ", L" Services\r\n ")) + std::to_wstring(svc_cnt));
        set_ctrl_text_if_changed(hOvM3, std::wstring(tr(L" 主中继\r\n ", L" Relay\r\n ")) + u8_to_w(home_relay));
        set_ctrl_text_if_changed(hOvM4, std::wstring(tr(L" 网络\r\n ", L" Network\r\n ")) + u8_to_w(net_str));

        // Relays list
        const jmini::Value& relays = s.get("relays");
        if (relays.is_array()) {
            ListView_DeleteAllItems(hOvRelays);
            for (size_t i = 0; i < relays.arr_val.size(); ++i) {
                const auto& r = relays.arr_val[i];
                std::wstring u = u8_to_w(r.get("url").str());
                std::wstring ms = r.get("rttMs").is_null()
                    ? L"—"
                    : (std::to_wstring(r.get("rttMs").i64()) + L" ms");
                std::wstring role = r.get("home").boolean() ? L"★ Home" : L"";
                LVITEMW item{};
                item.mask = LVIF_TEXT;
                item.iItem = static_cast<int>(i);
                item.pszText = const_cast<wchar_t*>(u.c_str());
                ListView_InsertItem(hOvRelays, &item);
                ListView_SetItemText(hOvRelays, static_cast<int>(i), 1, const_cast<wchar_t*>(ms.c_str()));
                ListView_SetItemText(hOvRelays, static_cast<int>(i), 2, const_cast<wchar_t*>(role.c_str()));
            }
        }

        // Services list (update only when changed)
        const jmini::Value& items = s.get("serviceItems");
        if (items.is_array()) {
            std::vector<ServiceRow> next_svcs;
            for (const auto& sv : items.arr_val) {
                ServiceRow row;
                row.id = sv.get("id").str();
                row.name = sv.get("name").str();
                row.kind = sv.get("kind").str();
                row.target = sv.get("target").str();
                row.from_config = sv.get("source").str() == "config";
                next_svcs.push_back(std::move(row));
            }
            bool same = next_svcs.size() == services.size();
            for (size_t i = 0; same && i < next_svcs.size(); ++i) {
                if (next_svcs[i].id != services[i].id ||
                    next_svcs[i].name != services[i].name ||
                    next_svcs[i].target != services[i].target ||
                    next_svcs[i].kind != services[i].kind) {
                    same = false;
                }
            }
            if (!same) {
                services = std::move(next_svcs);
                ListView_DeleteAllItems(hSvList);
                for (size_t i = 0; i < services.size(); ++i) {
                    std::wstring nm = u8_to_w(services[i].name);
                    std::wstring idw = u8_to_w(services[i].id);
                    std::wstring tg = u8_to_w(services[i].target);
                    std::wstring kd = u8_to_w(services[i].kind);
                    std::wstring src = services[i].from_config ? L"node.toml" : tr(L"本地", L"Managed");
                    LVITEMW item{};
                    item.mask = LVIF_TEXT;
                    item.iItem = static_cast<int>(i);
                    item.pszText = const_cast<wchar_t*>(nm.c_str());
                    ListView_InsertItem(hSvList, &item);
                    ListView_SetItemText(hSvList, static_cast<int>(i), 1, const_cast<wchar_t*>(idw.c_str()));
                    ListView_SetItemText(hSvList, static_cast<int>(i), 2, const_cast<wchar_t*>(tg.c_str()));
                    ListView_SetItemText(hSvList, static_cast<int>(i), 3, const_cast<wchar_t*>(kd.c_str()));
                    ListView_SetItemText(hSvList, static_cast<int>(i), 4, const_cast<wchar_t*>(src.c_str()));
                }
            }
        }

        // Account section
        if (enrolled) {
            std::wstring info = std::wstring(tr(L"所属账号:  ", L"Owner:          ")) + u8_to_w(owner_name) +
                L"\r\n" + tr(L"设备 ID:   ", L"Device ID:      ") + u8_to_w(device_id) +
                L"\r\n" + tr(L"控制服务器: ", L"Control Server: ") + u8_to_w(account_url);
            set_ctrl_text_if_changed(hAcInfo, info);
            short_code.clear();
            full_code.clear();
        } else {
            const jmini::Value& en = s.get("enrolling");
            if (en.is_object()) {
                short_code = en.get("short").str();
                full_code = en.get("full").str();
                int64_t rem = en.get("expiresAt").i64() - s.get("now").i64();
                if (rem > 0) {
                    wchar_t tb[32];
                    std::swprintf(tb, 32, L"%02lld:%02lld", static_cast<long long>(rem / 60), static_cast<long long>(rem % 60));
                    set_ctrl_text_if_changed(hAcTimerLbl, tb);
                } else {
                    set_ctrl_text_if_changed(hAcTimerLbl, L"");
                }
            } else {
                short_code.clear();
                full_code.clear();
                set_ctrl_text_if_changed(hAcTimerLbl, L"");
            }
            set_ctrl_text_if_changed(hAcShortEdit, u8_to_w(short_code));
            set_ctrl_text_if_changed(hAcFullEdit, u8_to_w(full_code));
        }
        update_account_visibility();

        // Settings initial population + lock state
        const jmini::Value& cfg = s.get("settings");
        if (!settings_populated && cfg.is_object()) {
            settings_populated = true;
            SetWindowTextW(hStNameEdit, u8_to_w(cfg.get("name").str()).c_str());
            SetWindowTextW(hStUrlEdit, u8_to_w(cfg.get("controlUrl").str()).c_str());
            SetWindowTextW(hStSKeyEdit, u8_to_w(cfg.get("serverKey").str()).c_str());
            int64_t p = cfg.get("port").i64();
            SetWindowTextW(hStPortEdit, p > 0 ? std::to_wstring(p).c_str() : L"");
            std::string binds;
            const auto& ba = cfg.get("bindIps");
            if (ba.is_array()) {
                for (size_t i = 0; i < ba.arr_val.size(); ++i) {
                    if (i > 0) binds += ", ";
                    binds += ba.arr_val[i].str();
                }
            }
            SetWindowTextW(hStBindEdit, u8_to_w(binds).c_str());
            SendMessageW(
                hStAutoNode,
                BM_SETCHECK,
                cfg.get("autoStartNode").boolean(true) ? BST_CHECKED : BST_UNCHECKED,
                0
            );
            SendMessageW(
                hStAutoUpdate,
                BM_SETCHECK,
                cfg.get("autoUpdate").boolean(false) ? BST_CHECKED : BST_UNCHECKED,
                0
            );
        }

        const jmini::Value& upd = s.get("update");
        if (upd.is_object()) {
            apply_update_view(upd, false);
            bool auto_upd_on = upd.get("autoUpdate").boolean(false);
            std::string pending = upd.get("pendingRestartVersion").str();
            if (!relaunching && auto_upd_on && !pending.empty() && tunnels == 0) {
                relaunch_self();
                return;
            }
        }

        const jmini::Value& lk = s.get("lock");
        locked = lk.get("locked").boolean();
        int kcnt = lk.get("keys").is_array() ? static_cast<int>(lk.get("keys").arr_val.size()) : 0;
        std::wstring ltxt = std::wstring(tr(L"节点锁: ", L"Node Lock: ")) +
            (locked
                ? (std::wstring(tr(L"已锁定 (", L"Locked (")) + std::to_wstring(kcnt) + L")")
                : std::wstring(tr(L"未锁定", L"Unlocked")));
        set_ctrl_text_if_changed(hStLockInfo, ltxt);
        EnableWindow(hStLockReset, locked ? TRUE : FALSE);
    }

    void apply_probed(const jmini::Value& arr) {
        probed.clear();
        ListView_DeleteAllItems(hSvFoundList);
        if (!arr.is_array()) return;
        for (size_t i = 0; i < arr.arr_val.size(); ++i) {
            ProbedRow r;
            r.name = arr.arr_val[i].get("name").str();
            r.target = arr.arr_val[i].get("target").str();
            r.kind = arr.arr_val[i].get("kind").str();
            probed.push_back(r);
            std::wstring nm = u8_to_w(r.name);
            std::wstring tg = u8_to_w(r.target);
            std::wstring kd = u8_to_w(r.kind);
            LVITEMW item{};
            item.mask = LVIF_TEXT;
            item.iItem = static_cast<int>(i);
            item.pszText = const_cast<wchar_t*>(nm.c_str());
            ListView_InsertItem(hSvFoundList, &item);
            ListView_SetItemText(hSvFoundList, static_cast<int>(i), 1, const_cast<wchar_t*>(tg.c_str()));
            ListView_SetItemText(hSvFoundList, static_cast<int>(i), 2, const_cast<wchar_t*>(kd.c_str()));
        }
        if (probed.empty()) {
            MessageBoxW(
                hwnd,
                tr(L"未发现尚未添加的常见服务。", L"No new services found."),
                L"Palveni Node",
                MB_ICONINFORMATION | MB_OK
            );
        }
    }

    void apply_logs(const jmini::Value& arr) {
        if (!arr.is_array() || arr.arr_val.empty()) return;
        for (const auto& item : arr.arr_val) {
            uint64_t seq = static_cast<uint64_t>(item.get("seq").i64());
            if (seq > last_log_seq) last_log_seq = seq;
            log_lines.push_back(item.get("line").str());
        }
        if (log_lines.size() > 800) {
            log_lines.erase(log_lines.begin(), log_lines.begin() + static_cast<ptrdiff_t>(log_lines.size() - 800));
        }
        refresh_log_view();
    }

    void refresh_log_view() {
        std::string filter = trim_ascii(get_ctrl_text_u8(hLgFilter));
        std::string combined;
        for (const auto& l : log_lines) {
            if (!filter.empty() && l.find(filter) == std::string::npos) continue;
            combined += l;
            combined += "\r\n";
        }
        SetWindowTextW(hLgEdit, u8_to_w(combined).c_str());
        if (SendMessageW(hLgAutoScroll, BM_GETCHECK, 0, 0) == BST_CHECKED) {
            int len = GetWindowTextLengthW(hLgEdit);
            SendMessageW(hLgEdit, EM_SETSEL, len, len);
            SendMessageW(hLgEdit, EM_SCROLLCARET, 0, 0);
        }
    }

    void add_selected_probed() {
        int sel = ListView_GetNextItem(hSvFoundList, -1, LVNI_SELECTED);
        if (sel < 0 || static_cast<size_t>(sel) >= probed.size()) return;
        const auto row = probed[static_cast<size_t>(sel)];
        jmini::Value req = jmini::Value::make_object();
        req["cmd"] = jmini::Value::make_string("add_service");
        req["name"] = jmini::Value::make_string(row.name);
        req["target"] = jmini::Value::make_string(row.target);
        req["kind"] = jmini::Value::make_string(row.kind);
        pending_cmd[engine.send(req)] = "add_service";
        probed.erase(probed.begin() + sel);
        ListView_DeleteItem(hSvFoundList, sel);
    }

    void save_settings_rpc() {
        std::string url = trim_ascii(get_ctrl_text_u8(hStUrlEdit));
        std::string skey = trim_ascii(get_ctrl_text_u8(hStSKeyEdit));
        std::string name = trim_ascii(get_ctrl_text_u8(hStNameEdit));
        std::string port_s = trim_ascii(get_ctrl_text_u8(hStPortEdit));
        std::string bind_s = trim_ascii(get_ctrl_text_u8(hStBindEdit));

        long port = 0;
        if (!port_s.empty()) {
            char* endp = nullptr;
            port = std::strtol(port_s.c_str(), &endp, 10);
            if (*endp != '\0' || port < 0 || port > 65535) {
                MessageBoxW(hwnd, tr(L"端口需为 0–65535 的数字", L"Port must be 0–65535"), L"Palveni Node", MB_ICONWARNING | MB_OK);
                return;
            }
        }

        jmini::Value binds = jmini::Value::make_array();
        size_t start = 0;
        while (start < bind_s.size()) {
            size_t end = bind_s.find_first_of(", \t", start);
            std::string tok = bind_s.substr(start, end == std::string::npos ? std::string::npos : end - start);
            if (!tok.empty()) binds.arr_val.push_back(jmini::Value::make_string(tok));
            if (end == std::string::npos) break;
            start = end + 1;
        }

        bool auto_node = SendMessageW(hStAutoNode, BM_GETCHECK, 0, 0) == BST_CHECKED;
        bool auto_upd = SendMessageW(hStAutoUpdate, BM_GETCHECK, 0, 0) == BST_CHECKED;
        jmini::Value cfg = jmini::Value::make_object();
        cfg["controlUrl"] = jmini::Value::make_string(url);
        cfg["serverKey"] = skey.empty() ? jmini::Value::make_null() : jmini::Value::make_string(skey);
        cfg["name"] = name.empty() ? jmini::Value::make_null() : jmini::Value::make_string(name);
        cfg["port"] = jmini::Value::make_int(port);
        cfg["bindIps"] = std::move(binds);
        cfg["autoStartNode"] = jmini::Value::make_bool(auto_node);
        cfg["autoUpdate"] = jmini::Value::make_bool(auto_upd);

        jmini::Value req = jmini::Value::make_object();
        req["cmd"] = jmini::Value::make_string("reconfigure");
        req["settings"] = std::move(cfg);
        req["restart"] = jmini::Value::make_bool(service_running || auto_node);
        pending_cmd[engine.send(req)] = "reconfigure";
    }

    void on_command(int id, int code) {
        switch (id) {
            case IDC_OV_TOGGLE:
            case IDM_TRAY_TOGGLE: {
                jmini::Value req = jmini::Value::make_object();
                req["cmd"] = jmini::Value::make_string(service_running ? "stop" : "start");
                pending_cmd[engine.send(req)] = service_running ? "stop" : "start";
                break;
            }
            case IDC_OV_REFRESH:
            case IDM_TRAY_REFRESH: {
                jmini::Value req = jmini::Value::make_object();
                req["cmd"] = jmini::Value::make_string("notify_network_changed");
                pending_cmd[engine.send(req)] = "notify_network_changed";
                break;
            }
            case IDC_OV_KEY_COPY:
                copy_clipboard_w(hwnd, u8_to_w(node_key));
                break;
            case IDC_SV_ADD: {
                ServiceModalData d;
                d.is_edit = false;
                d.zh = is_zh();
                if (show_service_modal(hwnd, hinst, d)) {
                    jmini::Value req = jmini::Value::make_object();
                    req["cmd"] = jmini::Value::make_string("add_service");
                    req["name"] = jmini::Value::make_string(d.name);
                    req["target"] = jmini::Value::make_string(d.target);
                    req["kind"] = jmini::Value::make_string(d.kind);
                    pending_cmd[engine.send(req)] = "add_service";
                }
                break;
            }
            case IDC_SV_EDIT: {
                int sel = ListView_GetNextItem(hSvList, -1, LVNI_SELECTED);
                if (sel < 0 || static_cast<size_t>(sel) >= services.size()) break;
                const auto& sv = services[static_cast<size_t>(sel)];
                if (sv.from_config) break;
                ServiceModalData d;
                d.is_edit = true;
                d.zh = is_zh();
                d.name = sv.name;
                d.target = sv.target;
                d.kind = sv.kind;
                if (show_service_modal(hwnd, hinst, d)) {
                    jmini::Value req = jmini::Value::make_object();
                    req["cmd"] = jmini::Value::make_string("update_service");
                    req["id_or_name"] = jmini::Value::make_string(sv.id);
                    req["name"] = jmini::Value::make_string(d.name);
                    req["target"] = jmini::Value::make_string(d.target);
                    req["kind"] = jmini::Value::make_string(d.kind);
                    pending_cmd[engine.send(req)] = "update_service";
                }
                break;
            }
            case IDC_SV_REMOVE: {
                int sel = ListView_GetNextItem(hSvList, -1, LVNI_SELECTED);
                if (sel < 0 || static_cast<size_t>(sel) >= services.size()) break;
                const auto& sv = services[static_cast<size_t>(sel)];
                if (sv.from_config) break;
                jmini::Value req = jmini::Value::make_object();
                req["cmd"] = jmini::Value::make_string("remove_service");
                req["id_or_name"] = jmini::Value::make_string(sv.id);
                pending_cmd[engine.send(req)] = "remove_service";
                break;
            }
            case IDC_SV_SCAN_LOCAL: {
                jmini::Value req = jmini::Value::make_object();
                req["cmd"] = jmini::Value::make_string("probe_local");
                pending_cmd[engine.send(req)] = "probe_local";
                break;
            }
            case IDC_SV_SCAN_HOST: {
                std::string host = trim_ascii(get_ctrl_text_u8(hSvHostEdit));
                if (host.empty()) break;
                jmini::Value req = jmini::Value::make_object();
                req["cmd"] = jmini::Value::make_string("probe_host");
                req["host"] = jmini::Value::make_string(host);
                pending_cmd[engine.send(req)] = "probe_host";
                break;
            }
            case IDC_SV_ADD_FOUND:
                add_selected_probed();
                break;
            case IDC_AC_COPY_DEV:
                copy_clipboard_w(hwnd, u8_to_w(device_id));
                break;
            case IDC_AC_LEAVE: {
                if (MessageBoxW(
                        hwnd,
                        tr(L"退出账号？", L"Leave account?"),
                        L"Palveni Node",
                        MB_OKCANCEL | MB_ICONWARNING
                    ) == IDOK) {
                    jmini::Value req = jmini::Value::make_object();
                    req["cmd"] = jmini::Value::make_string("reset_account");
                    pending_cmd[engine.send(req)] = "reset_account";
                }
                break;
            }
            case IDC_AC_GET_CODE: {
                if (!service_running) {
                    jmini::Value sreq = jmini::Value::make_object();
                    sreq["cmd"] = jmini::Value::make_string("start");
                    engine.send(sreq);
                }
                jmini::Value req = jmini::Value::make_object();
                req["cmd"] = jmini::Value::make_string("start_enroll_code");
                pending_cmd[engine.send(req)] = "start_enroll_code";
                break;
            }
            case IDC_AC_CANCEL_CODE: {
                jmini::Value req = jmini::Value::make_object();
                req["cmd"] = jmini::Value::make_string("cancel_enroll_code");
                pending_cmd[engine.send(req)] = "cancel_enroll_code";
                break;
            }
            case IDC_AC_COPY_SHORT:
                copy_clipboard_w(hwnd, u8_to_w(short_code));
                break;
            case IDC_AC_COPY_FULL:
                copy_clipboard_w(hwnd, u8_to_w(full_code));
                break;
            case IDC_AC_JOIN_KEY: {
                std::string k = trim_ascii(get_ctrl_text_u8(hAcKeyEdit));
                if (k.empty()) break;
                jmini::Value req = jmini::Value::make_object();
                req["cmd"] = jmini::Value::make_string("join_with_key");
                req["key"] = jmini::Value::make_string(k);
                pending_cmd[engine.send(req)] = "join_with_key";
                SetWindowTextW(hAcKeyEdit, L"");
                break;
            }
            case IDC_ST_FETCH_KEY: {
                std::string u = trim_ascii(get_ctrl_text_u8(hStUrlEdit));
                if (u.empty()) break;
                jmini::Value req = jmini::Value::make_object();
                req["cmd"] = jmini::Value::make_string("fetch_server_key");
                req["control_url"] = jmini::Value::make_string(u);
                pending_cmd[engine.send(req)] = "fetch_server_key";
                break;
            }
            case IDC_ST_APPLY:
            case IDC_ST_AUTOSTART_NODE:
            case IDC_ST_AUTO_UPDATE:
                save_settings_rpc();
                break;
            case IDC_ST_UPD_BTN:
            case IDM_TRAY_UPDATE:
                trigger_check_or_update();
                break;
            case IDC_ST_LOGIN_RUN: {
                bool on = SendMessageW(hStLoginRun, BM_GETCHECK, 0, 0) == BST_CHECKED;
                set_login_autostart(on);
                break;
            }
            case IDM_TRAY_LOGIN: {
                bool next = !is_login_autostart_enabled();
                set_login_autostart(next);
                SendMessageW(hStLoginRun, BM_SETCHECK, next ? BST_CHECKED : BST_UNCHECKED, 0);
                break;
            }
            case IDC_ST_PREVENT_SLEEP: {
                prevent_sleep = SendMessageW(hStPreventSleep, BM_GETCHECK, 0, 0) == BST_CHECKED;
                save_ui_pref_dword(L"PreventSleep", prevent_sleep ? 1 : 0);
                update_sleep_execution_state();
                break;
            }
            case IDM_TRAY_SLEEP: {
                prevent_sleep = !prevent_sleep;
                save_ui_pref_dword(L"PreventSleep", prevent_sleep ? 1 : 0);
                SendMessageW(hStPreventSleep, BM_SETCHECK, prevent_sleep ? BST_CHECKED : BST_UNCHECKED, 0);
                update_sleep_execution_state();
                break;
            }
            case IDC_ST_LANG_COMBO: {
                if (code == CBN_SELCHANGE) {
                    int sel = static_cast<int>(SendMessageW(hStLangCombo, CB_GETCURSEL, 0, 0));
                    if (sel >= 0 && sel <= 2) {
                        lang_pref = static_cast<DWORD>(sel);
                        save_ui_pref_dword(L"Language", lang_pref);
                        refresh_static_labels();
                        poll_now();
                    }
                }
                break;
            }
            case IDC_ST_LOCK_SET: {
                LockModalData d;
                d.zh = is_zh();
                if (show_lock_modal(hwnd, hinst, d)) {
                    jmini::Value arr = jmini::Value::make_array();
                    arr.arr_val.push_back(jmini::Value::make_string(d.keys));
                    jmini::Value req = jmini::Value::make_object();
                    req["cmd"] = jmini::Value::make_string("set_lock_keys");
                    req["keys"] = std::move(arr);
                    pending_cmd[engine.send(req)] = "set_lock_keys";
                }
                break;
            }
            case IDC_ST_LOCK_RESET: {
                if (MessageBoxW(
                        hwnd,
                        tr(L"重置节点锁？", L"Reset node lock?"),
                        L"Palveni Node",
                        MB_OKCANCEL | MB_ICONWARNING
                    ) == IDOK) {
                    jmini::Value req = jmini::Value::make_object();
                    req["cmd"] = jmini::Value::make_string("reset_lock");
                    pending_cmd[engine.send(req)] = "reset_lock";
                }
                break;
            }
            case IDC_LG_FILTER:
                if (code == EN_CHANGE) refresh_log_view();
                break;
            case IDC_LG_COPY:
                copy_clipboard_w(hwnd, get_ctrl_text_w(hLgEdit));
                break;
            case IDC_LG_OPEN_DIR:
                ShellExecuteW(hwnd, L"open", data_dir.c_str(), nullptr, nullptr, SW_SHOWNORMAL);
                break;
            case IDM_TRAY_OPEN:
                restore_window();
                break;
            case IDM_TRAY_QUIT:
                quit_app();
                break;
        }
    }

    void restore_window() {
        ShowWindow(hwnd, SW_SHOWNORMAL);
        SetForegroundWindow(hwnd);
    }

    void refresh_update_controls() {
        if (!hStUpdInfo || !hStUpdBtn) return;
        std::wstring info = std::wstring(tr(L"版本: v", L"Version: v")) +
            u8_to_w(version.empty() ? "0.2.8" : version);
        if (update_available && !latest_version.empty()) {
            info += L"  ->  v" + u8_to_w(latest_version);
        }
        set_ctrl_text_if_changed(hStUpdInfo, info);

        std::wstring btn;
        if (update_busy) {
            btn = tr(L"正在处理…", L"Working…");
        } else if (update_available && !latest_version.empty()) {
            if (can_self_update) {
                btn = is_zh()
                    ? (L"更新到 v" + u8_to_w(latest_version))
                    : (L"Update to v" + u8_to_w(latest_version));
            } else {
                btn = is_zh()
                    ? (L"下载 v" + u8_to_w(latest_version))
                    : (L"Download v" + u8_to_w(latest_version));
            }
        } else {
            btn = tr(L"检查更新", L"Check Update");
        }
        set_ctrl_text_if_changed(hStUpdBtn, btn);
        EnableWindow(hStUpdBtn, update_busy ? FALSE : TRUE);
    }

    void apply_update_view(const jmini::Value& upd, bool notify_if_current) {
        update_available = upd.get("updateAvailable").boolean(false);
        can_self_update = upd.get("canSelfUpdate").boolean(false);
        latest_version = upd.get("latestVersion").str();
        release_download_url = upd.get("assetUrl").str();
        if (release_download_url.empty()) {
            release_download_url = upd.get("releaseUrl").str();
        }
        refresh_update_controls();
        if (notify_if_current && !update_available) {
            std::wstring msg = is_zh()
                ? (L"当前已是最新版本 (v" + u8_to_w(version) + L")。")
                : (L"Palveni Node is up to date (v" + u8_to_w(version) + L").");
            MessageBoxW(hwnd, msg.c_str(), L"Palveni Node", MB_ICONINFORMATION | MB_OK);
        }
    }

    void trigger_check_or_update() {
        if (update_busy) return;
        if (update_available && !latest_version.empty()) {
            if (can_self_update) {
                std::wstring ask = is_zh()
                    ? (L"下载并校验 SHA-256 后更新到 v" + u8_to_w(latest_version) + L" 并重启程序？")
                    : (L"Download, verify SHA-256, update to v" + u8_to_w(latest_version) + L" and restart?");
                if (MessageBoxW(hwnd, ask.c_str(), L"Palveni Node", MB_OKCANCEL | MB_ICONQUESTION) != IDOK) {
                    return;
                }
                update_busy = true;
                refresh_update_controls();
                jmini::Value req = jmini::Value::make_object();
                req["cmd"] = jmini::Value::make_string("apply_update");
                pending_cmd[engine.send(req)] = "apply_update";
            } else if (release_download_url.rfind("https://", 0) == 0) {
                ShellExecuteW(hwnd, L"open", u8_to_w(release_download_url).c_str(), nullptr, nullptr, SW_SHOWNORMAL);
            }
            return;
        }
        update_busy = true;
        refresh_update_controls();
        jmini::Value req = jmini::Value::make_object();
        req["cmd"] = jmini::Value::make_string("check_update");
        pending_cmd[engine.send(req)] = "check_update";
    }

    void relaunch_self() {
        if (relaunching) return;
        relaunching = true;
        bool was_visible = IsWindowVisible(hwnd) != FALSE;
        quitting = true;
        KillTimer(hwnd, TIMER_POLL);
        SetThreadExecutionState(ES_CONTINUOUS);
        remove_tray();
        engine.stop();

        std::wstring self_exe = exe_dir_w() + L"\\PalveniNode.exe";
        std::wstring cmd = L"\"" + self_exe + L"\" --relaunch";
        if (!was_visible) {
            cmd += L" --minimized";
        }
        std::vector<wchar_t> cmd_buf(cmd.begin(), cmd.end());
        cmd_buf.push_back(L'\0');
        STARTUPINFOW si{};
        si.cb = sizeof(si);
        PROCESS_INFORMATION pi{};
        if (CreateProcessW(
                self_exe.c_str(),
                cmd_buf.data(),
                nullptr,
                nullptr,
                FALSE,
                0,
                nullptr,
                nullptr,
                &si,
                &pi
            )) {
            CloseHandle(pi.hThread);
            CloseHandle(pi.hProcess);
        }
        DestroyWindow(hwnd);
    }

    void quit_app() {
        quitting = true;
        KillTimer(hwnd, TIMER_POLL);
        SetThreadExecutionState(ES_CONTINUOUS);
        remove_tray();
        engine.stop();
        DestroyWindow(hwnd);
    }

    ~DesktopApp() {
        remove_tray();
        engine.stop();
        if (font_regular) DeleteObject(font_regular);
        if (font_title) DeleteObject(font_title);
        if (font_mono) DeleteObject(font_mono);
    }
};

LRESULT CALLBACK MainWndProc(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp) {
    auto* app = reinterpret_cast<DesktopApp*>(GetWindowLongPtrW(hwnd, GWLP_USERDATA));
    if (app && msg == app->show_msg && app->show_msg != 0) {
        app->restore_window();
        return 0;
    }

    switch (msg) {
        case WM_CREATE: {
            auto* cs = reinterpret_cast<CREATESTRUCTW*>(lp);
            app = static_cast<DesktopApp*>(cs->lpCreateParams);
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, reinterpret_cast<LONG_PTR>(app));
            app->init(hwnd);
            return 0;
        }
        case WM_SIZE:
            if (app && wp != SIZE_MINIMIZED) {
                app->layout_controls();
            }
            return 0;
        case WM_GETMINMAXINFO: {
            UINT dpi = get_window_dpi(hwnd);
            auto* mmi = reinterpret_cast<MINMAXINFO*>(lp);
            mmi->ptMinTrackSize.x = scale_px(680, dpi);
            mmi->ptMinTrackSize.y = scale_px(480, dpi);
            return 0;
        }
        case WM_DPICHANGED: {
            if (app) {
                const RECT* suggested = reinterpret_cast<const RECT*>(lp);
                SetWindowPos(
                    hwnd, nullptr,
                    suggested->left, suggested->top,
                    suggested->right - suggested->left,
                    suggested->bottom - suggested->top,
                    SWP_NOZORDER | SWP_NOACTIVATE
                );
                app->rebuild_fonts();
                for (int p = 0; p < 5; ++p) {
                    for (HWND c : app->page_ctrls[p]) {
                        HFONT f = (c == app->hOvTitle) ? app->font_title
                                : (c == app->hOvKeyEdit || c == app->hAcShortEdit || c == app->hAcFullEdit ||
                                   c == app->hAcKeyEdit || c == app->hStSKeyEdit || c == app->hLgEdit ||
                                   c == app->hAcTimerLbl)
                                  ? app->font_mono
                                  : app->font_regular;
                        SendMessageW(c, WM_SETFONT, reinterpret_cast<WPARAM>(f), TRUE);
                    }
                }
                SendMessageW(app->hTabs, WM_SETFONT, reinterpret_cast<WPARAM>(app->font_regular), TRUE);
                app->setup_listview_columns();
                app->layout_controls();
            }
            return 0;
        }
        case WM_NOTIFY: {
            if (!app) break;
            auto* hdr = reinterpret_cast<NMHDR*>(lp);
            if (hdr->idFrom == IDC_TABS && hdr->code == TCN_SELCHANGE) {
                app->switch_tab(TabCtrl_GetCurSel(app->hTabs));
                return 0;
            }
            if (hdr->idFrom == IDC_SV_FOUND_LIST && hdr->code == NM_DBLCLK) {
                app->add_selected_probed();
                return 0;
            }
            if (hdr->idFrom == IDC_SV_LIST && hdr->code == NM_DBLCLK) {
                app->on_command(IDC_SV_EDIT, 0);
                return 0;
            }
            break;
        }
        case WM_COMMAND:
            if (app) {
                app->on_command(LOWORD(wp), HIWORD(wp));
            }
            return 0;
        case WM_TIMER:
            if (app && wp == TIMER_POLL) {
                app->poll_now();
            }
            return 0;
        case WM_RPC_LINE:
            if (app) {
                app->process_rpc_lines();
            }
            return 0;
        case WM_POWERBROADCAST:
            if (app && (wp == PBT_APMRESUMEAUTOMATIC || wp == PBT_APMRESUMESUSPEND)) {
                jmini::Value req = jmini::Value::make_object();
                req["cmd"] = jmini::Value::make_string("notify_network_changed");
                app->engine.send(req);
            }
            return TRUE;
        case WM_TRAYICON:
            if (app) {
                if (lp == WM_LBUTTONUP || lp == WM_LBUTTONDBLCLK) {
                    app->restore_window();
                } else if (lp == WM_RBUTTONUP || lp == WM_CONTEXTMENU) {
                    app->show_tray_menu();
                }
            }
            return 0;
        case WM_CTLCOLORSTATIC: {
            HDC hdc = reinterpret_cast<HDC>(wp);
            SetBkMode(hdc, TRANSPARENT);
            return reinterpret_cast<LRESULT>(GetSysColorBrush(COLOR_WINDOW));
        }
        case WM_CLOSE:
            if (app && !app->quitting) {
                ShowWindow(hwnd, SW_HIDE);
                return 0;
            }
            break;
        case WM_QUERYENDSESSION:
            return TRUE;
        case WM_ENDSESSION:
            if (app && wp) {
                app->quit_app();
            }
            return 0;
        case WM_DESTROY:
            PostQuitMessage(0);
            return 0;
    }
    return DefWindowProcW(hwnd, msg, wp, lp);
}

}  // namespace

int WINAPI wWinMain(HINSTANCE hInstance, HINSTANCE, PWSTR lpCmdLine, int) {
    std::wstring args = lpCmdLine ? lpCmdLine : L"";
    if (args.find(L"--smoke-test") != std::wstring::npos) {
        return run_smoke_test();
    }

    UINT show_msg = RegisterWindowMessageW(L"PalveniNodeDesktopShowWindow");
    bool is_relaunch = args.find(L"--relaunch") != std::wstring::npos;
    HANDLE mutex = nullptr;
    for (int attempt = 0; attempt < (is_relaunch ? 30 : 1); ++attempt) {
        mutex = CreateMutexW(nullptr, TRUE, L"Local\\PalveniNodeDesktopSingleton");
        if (!mutex || GetLastError() != ERROR_ALREADY_EXISTS) {
            break;
        }
        CloseHandle(mutex);
        mutex = nullptr;
        if (!is_relaunch) {
            SendNotifyMessageW(HWND_BROADCAST, show_msg, 0, 0);
            return 0;
        }
        Sleep(100);
    }
    if (!mutex) {
        return 0;
    }

    INITCOMMONCONTROLSEX icc{};
    icc.dwSize = sizeof(icc);
    icc.dwICC = ICC_WIN95_CLASSES | ICC_TAB_CLASSES | ICC_LISTVIEW_CLASSES | ICC_STANDARD_CLASSES;
    InitCommonControlsEx(&icc);
    CoInitializeEx(nullptr, COINIT_APARTMENTTHREADED);

    DesktopApp app;
    app.hinst = hInstance;
    app.show_msg = show_msg;

    WNDCLASSEXW wc{};
    wc.cbSize = sizeof(wc);
    wc.lpfnWndProc = MainWndProc;
    wc.hInstance = hInstance;
    wc.hIcon = LoadIconW(hInstance, MAKEINTRESOURCEW(1));
    wc.hIconSm = static_cast<HICON>(LoadImageW(
        hInstance, MAKEINTRESOURCEW(1), IMAGE_ICON,
        GetSystemMetrics(SM_CXSMICON), GetSystemMetrics(SM_CYSMICON), LR_DEFAULTCOLOR
    ));
    wc.hCursor = LoadCursorW(nullptr, IDC_ARROW);
    wc.hbrBackground = reinterpret_cast<HBRUSH>(COLOR_WINDOW + 1);
    wc.lpszClassName = L"PalveniNodeMainWindow";
    RegisterClassExW(&wc);

    UINT dpi = get_window_dpi(nullptr);
    int w = scale_px(760, dpi);
    int h = scale_px(530, dpi);
    int sx = (GetSystemMetrics(SM_CXSCREEN) - w) / 2;
    int sy = (GetSystemMetrics(SM_CYSCREEN) - h) / 2;

    HWND hwnd = CreateWindowExW(
        0,
        L"PalveniNodeMainWindow",
        L"Palveni Node",
        WS_OVERLAPPEDWINDOW,
        sx, sy, w, h,
        nullptr, nullptr, hInstance, &app
    );

    bool minimized = args.find(L"--minimized") != std::wstring::npos ||
                     args.find(L"--autostart") != std::wstring::npos;
    if (!minimized) {
        ShowWindow(hwnd, SW_SHOWNORMAL);
        UpdateWindow(hwnd);
    }

    MSG msg{};
    while (GetMessageW(&msg, nullptr, 0, 0)) {
        if (!IsDialogMessageW(hwnd, &msg)) {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }

    CoUninitialize();
    if (mutex) CloseHandle(mutex);
    return static_cast<int>(msg.wParam);
}
