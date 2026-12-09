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
#include <objbase.h>
#include <shellapi.h>
#include <shlguid.h>
#include <shlobj.h>
#include <shobjidl.h>

#include <cstdint>
#include <cstdio>
#include <cstring>
#include <string>
#include <vector>

#include "inflate_mini.hpp"

#ifndef PALVENI_VERSION_STR
#define PALVENI_VERSION_STR "0.2.8"
#endif

namespace {

static const char kTrailerMagic[16] = {
    'P', 'A', 'L', 'V', 'E', 'N', 'I', '_',
    'S', 'E', 'T', 'U', 'P', '_', 'V', '1'
};

enum CtrlId : int {
    IDC_DIR_EDIT = 101,
    IDC_BROWSE = 102,
    IDC_CHK_SHORTCUTS = 103,
    IDC_CHK_LOGIN = 104,
    IDC_CHK_LAUNCH = 105,
    IDC_PROGRESS = 106,
    IDC_STATUS = 107,
    IDC_INSTALL = 108,
    IDC_CANCEL = 109,
};

bool is_zh_ui() {
    LANGID id = GetUserDefaultUILanguage();
    return PRIMARYLANGID(id) == LANG_CHINESE;
}

const wchar_t* tr(const wchar_t* zh_s, const wchar_t* en_s) {
    return is_zh_ui() ? zh_s : en_s;
}

std::wstring u8_to_w(const std::string& s) {
    if (s.empty()) return L"";
    int n = MultiByteToWideChar(CP_UTF8, 0, s.data(), static_cast<int>(s.size()), nullptr, 0);
    if (n <= 0) return L"";
    std::wstring w(static_cast<size_t>(n), L'\0');
    MultiByteToWideChar(CP_UTF8, 0, s.data(), static_cast<int>(s.size()), w.data(), n);
    return w;
}

UINT get_dpi(HWND hwnd) {
    using Fn = UINT(WINAPI*)(HWND);
    static Fn fn = reinterpret_cast<Fn>(GetProcAddress(GetModuleHandleW(L"user32.dll"), "GetDpiForWindow"));
    if (fn && hwnd) {
        UINT d = fn(hwnd);
        if (d > 0) return d;
    }
    HDC hdc = GetDC(nullptr);
    UINT dpi = hdc ? static_cast<UINT>(GetDeviceCaps(hdc, LOGPIXELSX)) : 96;
    if (hdc) ReleaseDC(nullptr, hdc);
    return dpi ? dpi : 96;
}

int sc(int px, UINT dpi) {
    return MulDiv(px, static_cast<int>(dpi), 96);
}

std::wstring self_exe_w() {
    wchar_t buf[MAX_PATH * 4] = {0};
    DWORD n = GetModuleFileNameW(nullptr, buf, MAX_PATH * 4);
    return std::wstring(buf, n);
}

std::wstring parent_dir_w(const std::wstring& p) {
    size_t pos = p.find_last_of(L"\\/");
    return pos == std::wstring::npos ? L"." : p.substr(0, pos);
}

std::wstring known_folder_w(REFKNOWNFOLDERID rfid) {
    PWSTR raw = nullptr;
    std::wstring res;
    if (SUCCEEDED(SHGetKnownFolderPath(rfid, 0, nullptr, &raw)) && raw) {
        res = raw;
        CoTaskMemFree(raw);
    }
    return res;
}

std::wstring default_install_dir_w() {
    std::wstring local = known_folder_w(FOLDERID_LocalAppData);
    if (local.empty()) {
        wchar_t env[MAX_PATH * 2] = {0};
        if (GetEnvironmentVariableW(L"LOCALAPPDATA", env, MAX_PATH * 2) > 0) local = env;
    }
    return local + L"\\Programs\\Palveni Node";
}

void ensure_dir_tree(const std::wstring& dir) {
    if (dir.empty()) return;
    for (size_t i = 0; i < dir.size(); ++i) {
        if ((dir[i] == L'\\' || dir[i] == L'/') && i > 2) {
            std::wstring sub = dir.substr(0, i);
            CreateDirectoryW(sub.c_str(), nullptr);
        }
    }
    CreateDirectoryW(dir.c_str(), nullptr);
}

bool is_safe_rel_name(const std::string& name) {
    if (name.empty() || name.size() > 128) return false;
    if (name[0] == '/' || name[0] == '\\') return false;
    if (name.find("..") != std::string::npos) return false;
    if (name.find(':') != std::string::npos) return false;
    return true;
}

uint16_t rd_u16(const uint8_t* p) {
    return static_cast<uint16_t>(p[0] | (p[1] << 8));
}

uint32_t rd_u32(const uint8_t* p) {
    return static_cast<uint32_t>(p[0]) |
           (static_cast<uint32_t>(p[1]) << 8) |
           (static_cast<uint32_t>(p[2]) << 16) |
           (static_cast<uint32_t>(p[3]) << 24);
}

uint64_t rd_u64(const uint8_t* p) {
    return static_cast<uint64_t>(rd_u32(p)) |
           (static_cast<uint64_t>(rd_u32(p + 4)) << 32);
}

struct PackedEntry {
    std::string name;
    uint32_t raw_size = 0;
    uint32_t comp_size = 0;
    uint32_t crc32 = 0;
    const uint8_t* comp_ptr = nullptr;
};

bool read_self_file(std::vector<uint8_t>& out) {
    HANDLE f = CreateFileW(self_exe_w().c_str(), GENERIC_READ, FILE_SHARE_READ, nullptr, OPEN_EXISTING, 0, nullptr);
    if (f == INVALID_HANDLE_VALUE) return false;
    LARGE_INTEGER sz{};
    if (!GetFileSizeEx(f, &sz) || sz.QuadPart < 32 || sz.QuadPart > (256LL << 20)) {
        CloseHandle(f);
        return false;
    }
    out.resize(static_cast<size_t>(sz.QuadPart));
    size_t done = 0;
    while (done < out.size()) {
        DWORD chunk = static_cast<DWORD>(
            (out.size() - done) > (1u << 20) ? (1u << 20) : (out.size() - done)
        );
        DWORD got = 0;
        if (!ReadFile(f, out.data() + done, chunk, &got, nullptr) || got == 0) {
            CloseHandle(f);
            return false;
        }
        done += got;
    }
    CloseHandle(f);
    return true;
}

bool parse_payload(
    const std::vector<uint8_t>& exe_bytes,
    uint64_t& stub_size_out,
    std::vector<PackedEntry>& entries_out
) {
    if (exe_bytes.size() < 32) return false;
    const uint8_t* trailer = exe_bytes.data() + exe_bytes.size() - 32;
    if (std::memcmp(trailer, kTrailerMagic, 16) != 0) return false;

    uint64_t offset = rd_u64(trailer + 16);
    uint64_t size = rd_u64(trailer + 24);
    if (offset + size + 32 != exe_bytes.size() || size < 4) return false;
    stub_size_out = offset;

    const uint8_t* p = exe_bytes.data() + offset;
    const uint8_t* end = p + size;
    uint32_t count = rd_u32(p);
    p += 4;
    if (count == 0 || count > 64) return false;

    entries_out.clear();
    for (uint32_t i = 0; i < count; ++i) {
        if (end - p < 2) return false;
        uint16_t nlen = rd_u16(p);
        p += 2;
        if (end - p < static_cast<ptrdiff_t>(nlen) + 12) return false;
        std::string name(reinterpret_cast<const char*>(p), nlen);
        p += nlen;
        if (!is_safe_rel_name(name)) return false;

        PackedEntry e;
        e.name = std::move(name);
        e.raw_size = rd_u32(p);
        e.comp_size = rd_u32(p + 4);
        e.crc32 = rd_u32(p + 8);
        p += 12;
        if (static_cast<uint64_t>(end - p) < e.comp_size) return false;
        e.comp_ptr = p;
        p += e.comp_size;
        entries_out.push_back(std::move(e));
    }
    return p == end;
}

bool write_file_bytes(const std::wstring& path, const uint8_t* data, size_t len) {
    HANDLE f = CreateFileW(path.c_str(), GENERIC_WRITE, 0, nullptr, CREATE_ALWAYS, FILE_ATTRIBUTE_NORMAL, nullptr);
    if (f == INVALID_HANDLE_VALUE) return false;
    size_t done = 0;
    while (done < len) {
        DWORD chunk = static_cast<DWORD>((len - done) > (1u << 20) ? (1u << 20) : (len - done));
        DWORD wr = 0;
        if (!WriteFile(f, data + done, chunk, &wr, nullptr) || wr == 0) {
            CloseHandle(f);
            return false;
        }
        done += wr;
    }
    CloseHandle(f);
    return true;
}

void stop_running_instances() {
    HWND existing = FindWindowW(L"PalveniNodeMainWindow", nullptr);
    if (existing) {
        DWORD_PTR res = 0;
        SendMessageTimeoutW(existing, WM_COMMAND, 906, 0, SMTO_ABORTIFHUNG, 3000, &res);
        Sleep(400);
    }
}

bool create_shortcut(const std::wstring& lnk_path, const std::wstring& target_exe, const std::wstring& work_dir) {
    IShellLinkW* psl = nullptr;
    HRESULT hr = CoCreateInstance(CLSID_ShellLink, nullptr, CLSCTX_INPROC_SERVER, IID_IShellLinkW, reinterpret_cast<void**>(&psl));
    if (FAILED(hr) || !psl) return false;

    psl->SetPath(target_exe.c_str());
    psl->SetWorkingDirectory(work_dir.c_str());
    psl->SetIconLocation(target_exe.c_str(), 0);

    IPersistFile* ppf = nullptr;
    hr = psl->QueryInterface(IID_IPersistFile, reinterpret_cast<void**>(&ppf));
    bool ok = false;
    if (SUCCEEDED(hr) && ppf) {
        ok = SUCCEEDED(ppf->Save(lnk_path.c_str(), TRUE));
        ppf->Release();
    }
    psl->Release();
    return ok;
}

static const wchar_t* kRunReg = L"Software\\Microsoft\\Windows\\CurrentVersion\\Run";
static const wchar_t* kUninstallReg = L"Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\PalveniNode";

void register_uninstall(const std::wstring& install_dir, DWORD est_kb) {
    HKEY key = nullptr;
    if (RegCreateKeyExW(HKEY_CURRENT_USER, kUninstallReg, 0, nullptr, 0, KEY_SET_VALUE, nullptr, &key, nullptr) != ERROR_SUCCESS) {
        return;
    }
    auto set_sz = [&](const wchar_t* name, const std::wstring& val) {
        RegSetValueExW(
            key, name, 0, REG_SZ,
            reinterpret_cast<const BYTE*>(val.c_str()),
            static_cast<DWORD>((val.size() + 1) * sizeof(wchar_t))
        );
    };
    auto set_dw = [&](const wchar_t* name, DWORD val) {
        RegSetValueExW(key, name, 0, REG_DWORD, reinterpret_cast<const BYTE*>(&val), sizeof(DWORD));
    };

    std::wstring app_exe = install_dir + L"\\PalveniNode.exe";
    std::wstring uninst = L"\"" + install_dir + L"\\uninstall.exe\" --uninstall";
    set_sz(L"DisplayName", L"Palveni Node");
    set_sz(L"DisplayVersion", u8_to_w(PALVENI_VERSION_STR));
    set_sz(L"Publisher", L"Palveni");
    set_sz(L"DisplayIcon", app_exe);
    set_sz(L"InstallLocation", install_dir);
    set_sz(L"UninstallString", uninst);
    set_dw(L"NoModify", 1);
    set_dw(L"NoRepair", 1);
    set_dw(L"EstimatedSize", est_kb);
    RegCloseKey(key);
}

bool perform_install(
    const std::wstring& install_dir,
    bool make_shortcuts,
    bool login_autostart,
    HWND progress_hwnd,
    std::wstring& err_out
) {
    std::vector<uint8_t> exe_bytes;
    uint64_t stub_size = 0;
    std::vector<PackedEntry> entries;
    if (!read_self_file(exe_bytes) || !parse_payload(exe_bytes, stub_size, entries)) {
        err_out = tr(L"安装包数据校验失败。", L"Installer payload verification failed.");
        return false;
    }

    stop_running_instances();
    ensure_dir_tree(install_dir);

    if (progress_hwnd) {
        SendMessageW(progress_hwnd, PBM_SETRANGE32, 0, static_cast<LPARAM>(entries.size() + 2));
        SendMessageW(progress_hwnd, PBM_SETPOS, 0, 0);
    }

    uint64_t total_raw = stub_size;
    std::vector<uint8_t> raw_buf;
    for (size_t i = 0; i < entries.size(); ++i) {
        const auto& e = entries[i];
        if (!puff::inflate_raw(e.comp_ptr, e.comp_size, e.raw_size, raw_buf) ||
            puff::crc32_compute(raw_buf.data(), raw_buf.size()) != e.crc32) {
            err_out = tr(L"解压文件校验失败: ", L"Corrupt file in archive: ") + u8_to_w(e.name);
            return false;
        }
        std::wstring dst = install_dir + L"\\" + u8_to_w(e.name);
        ensure_dir_tree(parent_dir_w(dst));
        if (!write_file_bytes(dst, raw_buf.data(), raw_buf.size())) {
            err_out = tr(L"无法写入文件（可能正在运行）: ", L"Cannot write file: ") + dst;
            return false;
        }
        total_raw += raw_buf.size();
        if (progress_hwnd) {
            SendMessageW(progress_hwnd, PBM_SETPOS, static_cast<WPARAM>(i + 1), 0);
        }
    }

    // Write clean stub-only uninstaller (~150 KB, without payload duplication)
    write_file_bytes(install_dir + L"\\uninstall.exe", exe_bytes.data(), static_cast<size_t>(stub_size));

    std::wstring gui_exe = install_dir + L"\\PalveniNode.exe";
    if (make_shortcuts) {
        std::wstring progs = known_folder_w(FOLDERID_Programs);
        if (!progs.empty()) {
            create_shortcut(progs + L"\\Palveni Node.lnk", gui_exe, install_dir);
        }
        std::wstring desk = known_folder_w(FOLDERID_Desktop);
        if (!desk.empty()) {
            create_shortcut(desk + L"\\Palveni Node.lnk", gui_exe, install_dir);
        }
    }

    HKEY rkey = nullptr;
    if (RegCreateKeyExW(HKEY_CURRENT_USER, kRunReg, 0, nullptr, 0, KEY_SET_VALUE, nullptr, &rkey, nullptr) == ERROR_SUCCESS) {
        if (login_autostart) {
            std::wstring cmd = L"\"" + gui_exe + L"\" --minimized";
            RegSetValueExW(
                rkey, L"PalveniNode", 0, REG_SZ,
                reinterpret_cast<const BYTE*>(cmd.c_str()),
                static_cast<DWORD>((cmd.size() + 1) * sizeof(wchar_t))
            );
        } else {
            RegDeleteValueW(rkey, L"PalveniNode");
        }
        RegCloseKey(rkey);
    }

    register_uninstall(install_dir, static_cast<DWORD>(total_raw / 1024));
    if (progress_hwnd) {
        SendMessageW(progress_hwnd, PBM_SETPOS, static_cast<WPARAM>(entries.size() + 2), 0);
    }
    return true;
}

int run_verify_payload() {
    std::vector<uint8_t> exe_bytes;
    uint64_t stub_size = 0;
    std::vector<PackedEntry> entries;
    if (!read_self_file(exe_bytes) || !parse_payload(exe_bytes, stub_size, entries)) {
        return 2;
    }
    std::vector<uint8_t> raw;
    for (const auto& e : entries) {
        if (!puff::inflate_raw(e.comp_ptr, e.comp_size, e.raw_size, raw)) return 3;
        if (puff::crc32_compute(raw.data(), raw.size()) != e.crc32) return 4;
    }
    return 0;
}

int run_uninstall(bool silent) {
    if (!silent) {
        int ans = MessageBoxW(
            nullptr,
            tr(L"确定卸载 Palveni Node？", L"Uninstall Palveni Node?"),
            L"Palveni Node",
            MB_OKCANCEL | MB_ICONQUESTION
        );
        if (ans != IDOK) return 0;
    }

    stop_running_instances();
    std::wstring self = self_exe_w();
    std::wstring dir = parent_dir_w(self);

    const wchar_t* files[] = {
        L"PalveniNode.exe",
        L"palveni-node.exe",
        L"paln.exe",
        L"README.txt",
    };
    for (const wchar_t* f : files) {
        DeleteFileW((dir + L"\\" + f).c_str());
    }

    std::wstring progs = known_folder_w(FOLDERID_Programs);
    if (!progs.empty()) DeleteFileW((progs + L"\\Palveni Node.lnk").c_str());
    std::wstring desk = known_folder_w(FOLDERID_Desktop);
    if (!desk.empty()) DeleteFileW((desk + L"\\Palveni Node.lnk").c_str());

    HKEY rkey = nullptr;
    if (RegOpenKeyExW(HKEY_CURRENT_USER, kRunReg, 0, KEY_SET_VALUE, &rkey) == ERROR_SUCCESS) {
        RegDeleteValueW(rkey, L"PalveniNode");
        RegCloseKey(rkey);
    }
    RegDeleteKeyW(HKEY_CURRENT_USER, kUninstallReg);

    wchar_t comspec[MAX_PATH] = L"C:\\Windows\\System32\\cmd.exe";
    GetEnvironmentVariableW(L"COMSPEC", comspec, MAX_PATH);
    std::wstring cmd = L"\"" + std::wstring(comspec) + L"\" /c ping 127.0.0.1 -n 2 >nul & del /f /q \"" +
                       self + L"\" & rmdir \"" + dir + L"\"";
    std::vector<wchar_t> buf(cmd.begin(), cmd.end());
    buf.push_back(L'\0');
    STARTUPINFOW si{};
    si.cb = sizeof(si);
    PROCESS_INFORMATION pi{};
    if (CreateProcessW(nullptr, buf.data(), nullptr, nullptr, FALSE, CREATE_NO_WINDOW, nullptr, L"C:\\", &si, &pi)) {
        CloseHandle(pi.hThread);
        CloseHandle(pi.hProcess);
    }

    if (!silent) {
        MessageBoxW(nullptr, tr(L"已卸载 Palveni Node。", L"Palveni Node has been uninstalled."), L"Palveni Node", MB_OK | MB_ICONINFORMATION);
    }
    return 0;
}

struct SetupUi {
    HINSTANCE hinst = nullptr;
    HFONT font_reg = nullptr;
    HFONT font_hdr = nullptr;
    HWND hDir = nullptr;
    HWND hShortcuts = nullptr;
    HWND hLogin = nullptr;
    HWND hLaunch = nullptr;
    HWND hProgress = nullptr;
    HWND hInstall = nullptr;
};

LRESULT CALLBACK SetupWndProc(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp) {
    auto* ui = reinterpret_cast<SetupUi*>(GetWindowLongPtrW(hwnd, GWLP_USERDATA));
    switch (msg) {
        case WM_CREATE: {
            auto* cs = reinterpret_cast<CREATESTRUCTW*>(lp);
            ui = static_cast<SetupUi*>(cs->lpCreateParams);
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, reinterpret_cast<LONG_PTR>(ui));
            UINT dpi = get_dpi(hwnd);
            ui->font_reg = CreateFontW(
                -sc(13, dpi), 0, 0, 0, FW_NORMAL, FALSE, FALSE, FALSE,
                DEFAULT_CHARSET, OUT_DEFAULT_PRECIS, CLIP_DEFAULT_PRECIS,
                CLEARTYPE_QUALITY, DEFAULT_PITCH, L"Segoe UI"
            );
            ui->font_hdr = CreateFontW(
                -sc(18, dpi), 0, 0, 0, FW_SEMIBOLD, FALSE, FALSE, FALSE,
                DEFAULT_CHARSET, OUT_DEFAULT_PRECIS, CLIP_DEFAULT_PRECIS,
                CLEARTYPE_QUALITY, DEFAULT_PITCH, L"Segoe UI"
            );

            auto mk = [&](const wchar_t* cls, const wchar_t* txt, DWORD style, int x, int y, int w, int h, int id, DWORD ex = 0, HFONT f = nullptr) {
                HWND c = CreateWindowExW(
                    ex, cls, txt, WS_CHILD | WS_VISIBLE | style,
                    sc(x, dpi), sc(y, dpi), sc(w, dpi), sc(h, dpi),
                    hwnd, reinterpret_cast<HMENU>(static_cast<INT_PTR>(id)), ui->hinst, nullptr
                );
                SendMessageW(c, WM_SETFONT, reinterpret_cast<WPARAM>(f ? f : ui->font_reg), TRUE);
                return c;
            };

            std::wstring hdr = L"Palveni Node v" + u8_to_w(PALVENI_VERSION_STR);
            mk(L"STATIC", hdr.c_str(), 0, 22, 18, 410, 28, 10, 0, ui->font_hdr);

            mk(L"STATIC", tr(L"安装位置", L"Install Location"), 0, 22, 58, 120, 20, 11);
            ui->hDir = mk(L"EDIT", default_install_dir_w().c_str(), WS_TABSTOP | ES_AUTOHSCROLL, 22, 80, 336, 26, IDC_DIR_EDIT, WS_EX_CLIENTEDGE);
            mk(L"BUTTON", tr(L"浏览…", L"Browse…"), WS_TABSTOP | BS_PUSHBUTTON, 366, 79, 76, 28, IDC_BROWSE);

            ui->hShortcuts = mk(L"BUTTON", tr(L"创建开始菜单与桌面快捷方式", L"Create Start Menu and Desktop shortcuts"),
                                WS_TABSTOP | BS_AUTOCHECKBOX, 22, 120, 400, 24, IDC_CHK_SHORTCUTS);
            ui->hLogin = mk(L"BUTTON", tr(L"登录 Windows 时自动后台启动", L"Start automatically at Windows login"),
                            WS_TABSTOP | BS_AUTOCHECKBOX, 22, 148, 400, 24, IDC_CHK_LOGIN);
            ui->hLaunch = mk(L"BUTTON", tr(L"安装完成后启动 Palveni Node", L"Launch Palveni Node when finished"),
                             WS_TABSTOP | BS_AUTOCHECKBOX, 22, 176, 400, 24, IDC_CHK_LAUNCH);
            SendMessageW(ui->hShortcuts, BM_SETCHECK, BST_CHECKED, 0);
            SendMessageW(ui->hLogin, BM_SETCHECK, BST_CHECKED, 0);
            SendMessageW(ui->hLaunch, BM_SETCHECK, BST_CHECKED, 0);

            ui->hProgress = mk(PROGRESS_CLASSW, L"", 0, 22, 214, 420, 16, IDC_PROGRESS);
            mk(L"BUTTON", tr(L"取消", L"Cancel"), WS_TABSTOP | BS_PUSHBUTTON, 266, 244, 84, 30, IDC_CANCEL);
            ui->hInstall = mk(L"BUTTON", tr(L"安装", L"Install"), WS_TABSTOP | BS_DEFPUSHBUTTON, 358, 244, 84, 30, IDC_INSTALL);
            return 0;
        }
        case WM_COMMAND: {
            if (!ui) break;
            int id = LOWORD(wp);
            if (id == IDC_BROWSE) {
                BROWSEINFOW bi{};
                bi.hwndOwner = hwnd;
                bi.lpszTitle = tr(L"选择安装文件夹", L"Select destination folder");
                bi.ulFlags = BIF_RETURNONLYFSDIRS | BIF_NEWDIALOGSTYLE;
                PIDLIST_ABSOLUTE pidl = SHBrowseForFolderW(&bi);
                if (pidl) {
                    wchar_t path[MAX_PATH * 2] = {0};
                    if (SHGetPathFromIDListW(pidl, path)) {
                        std::wstring chosen = std::wstring(path) + L"\\Palveni Node";
                        SetWindowTextW(ui->hDir, chosen.c_str());
                    }
                    CoTaskMemFree(pidl);
                }
                return 0;
            }
            if (id == IDC_INSTALL) {
                int len = GetWindowTextLengthW(ui->hDir);
                std::wstring dir(static_cast<size_t>(len) + 1, L'\0');
                GetWindowTextW(ui->hDir, dir.data(), len + 1);
                dir.resize(static_cast<size_t>(len));
                if (dir.empty()) return 0;

                EnableWindow(ui->hInstall, FALSE);
                bool sc_on = SendMessageW(ui->hShortcuts, BM_GETCHECK, 0, 0) == BST_CHECKED;
                bool lg_on = SendMessageW(ui->hLogin, BM_GETCHECK, 0, 0) == BST_CHECKED;
                bool run_on = SendMessageW(ui->hLaunch, BM_GETCHECK, 0, 0) == BST_CHECKED;

                std::wstring err;
                if (!perform_install(dir, sc_on, lg_on, ui->hProgress, err)) {
                    MessageBoxW(hwnd, err.c_str(), L"Palveni Node", MB_ICONERROR | MB_OK);
                    EnableWindow(ui->hInstall, TRUE);
                    return 0;
                }
                if (run_on) {
                    std::wstring app_exe = dir + L"\\PalveniNode.exe";
                    ShellExecuteW(hwnd, L"open", app_exe.c_str(), nullptr, dir.c_str(), SW_SHOWNORMAL);
                }
                DestroyWindow(hwnd);
                return 0;
            }
            if (id == IDC_CANCEL) {
                DestroyWindow(hwnd);
                return 0;
            }
            break;
        }
        case WM_CTLCOLORSTATIC: {
            HDC hdc = reinterpret_cast<HDC>(wp);
            SetBkMode(hdc, TRANSPARENT);
            return reinterpret_cast<LRESULT>(GetSysColorBrush(COLOR_WINDOW));
        }
        case WM_CLOSE:
            DestroyWindow(hwnd);
            return 0;
        case WM_DESTROY:
            if (ui) {
                if (ui->font_reg) DeleteObject(ui->font_reg);
                if (ui->font_hdr) DeleteObject(ui->font_hdr);
            }
            PostQuitMessage(0);
            return 0;
    }
    return DefWindowProcW(hwnd, msg, wp, lp);
}

}  // namespace

int WINAPI wWinMain(HINSTANCE hInstance, HINSTANCE, PWSTR lpCmdLine, int) {
    std::wstring args = lpCmdLine ? lpCmdLine : L"";
    if (args.find(L"--verify-payload") != std::wstring::npos) {
        return run_verify_payload();
    }

    CoInitializeEx(nullptr, COINIT_APARTMENTTHREADED);
    bool silent = args.find(L"/S") != std::wstring::npos || args.find(L"--silent") != std::wstring::npos;

    if (args.find(L"--uninstall") != std::wstring::npos) {
        int rc = run_uninstall(silent);
        CoUninitialize();
        return rc;
    }

    if (silent) {
        std::wstring dir = default_install_dir_w();
        size_t dpos = args.find(L"/D=");
        if (dpos != std::wstring::npos) {
            dir = args.substr(dpos + 3);
            if (!dir.empty() && dir.front() == L'"' && dir.back() == L'"' && dir.size() >= 2) {
                dir = dir.substr(1, dir.size() - 2);
            }
        }
        std::wstring err;
        bool ok = perform_install(dir, true, true, nullptr, err);
        CoUninitialize();
        return ok ? 0 : 1;
    }

    INITCOMMONCONTROLSEX icc{};
    icc.dwSize = sizeof(icc);
    icc.dwICC = ICC_WIN95_CLASSES | ICC_PROGRESS_CLASS | ICC_STANDARD_CLASSES;
    InitCommonControlsEx(&icc);

    SetupUi ui;
    ui.hinst = hInstance;

    WNDCLASSEXW wc{};
    wc.cbSize = sizeof(wc);
    wc.lpfnWndProc = SetupWndProc;
    wc.hInstance = hInstance;
    wc.hIcon = LoadIconW(hInstance, MAKEINTRESOURCEW(1));
    wc.hCursor = LoadCursorW(nullptr, IDC_ARROW);
    wc.hbrBackground = reinterpret_cast<HBRUSH>(COLOR_WINDOW + 1);
    wc.lpszClassName = L"PalveniNodeSetupWnd";
    RegisterClassExW(&wc);

    UINT dpi = get_dpi(nullptr);
    int w = sc(474, dpi);
    int h = sc(326, dpi);
    int sx = (GetSystemMetrics(SM_CXSCREEN) - w) / 2;
    int sy = (GetSystemMetrics(SM_CYSCREEN) - h) / 2;

    HWND hwnd = CreateWindowExW(
        0,
        L"PalveniNodeSetupWnd",
        tr(L"安装 Palveni Node", L"Palveni Node Setup"),
        WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX | WS_VISIBLE,
        sx, sy, w, h,
        nullptr, nullptr, hInstance, &ui
    );
    UpdateWindow(hwnd);

    MSG msg{};
    while (GetMessageW(&msg, nullptr, 0, 0)) {
        if (!IsDialogMessageW(hwnd, &msg)) {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    CoUninitialize();
    return 0;
}
