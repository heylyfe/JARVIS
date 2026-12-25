// ==WindhawkMod==
// @id              taskbar-clock-calendar
// @name            Calendar from the taskbar clock
// @description     A click on the taskbar clock opens the LyfeOS Calendar with what is on that day
// @version         1.0
// @author          LyfeOS
// @include         explorer.exe
// @architecture    x86-64
// @compilerOptions -lole32 -loleaut32 -lruntimeobject
// ==/WindhawkMod==

// ==WindhawkModReadme==
/*
# Calendar from the taskbar clock

A click on the clock opens the LyfeOS Calendar instead of Windows' own.
Windows 11, 64-bit. Turn it on or off in LyfeOS Settings, "Desktop and taskbar":
off is off at once, also while this mod stays installed.

The bell beside the clock and Windows+N still open the notifications.

If Calendar is not installed or does not start, the clock does what Windows
made it do.
*/
// ==/WindhawkModReadme==

#include <windhawk_utils.h>

#include <algorithm>
#include <atomic>
#include <exception>
#include <string>
#include <vector>

#undef GetCurrentTime

#include <winrt/Windows.Foundation.h>
#include <winrt/Windows.UI.Xaml.Input.h>
#include <winrt/Windows.UI.Xaml.h>

using winrt::Windows::UI::Xaml::FrameworkElement;
using winrt::Windows::UI::Xaml::Input::TappedRoutedEventArgs;

// LyfeOS Settings writes this number (apps/settings/app/src/clock.rs).
constexpr WCHAR kFolder[] = L"Software\\LyfeOS\\Calendar";
constexpr WCHAR kSwitch[] = L"OpenFromClock";
// Setup keeps this program in the same place when Calendar updates.
constexpr WCHAR kCalendar[] =
    L"%LOCALAPPDATA%\\Programs\\LyfeOS\\calendar\\launch.exe";

struct Clock {
    winrt::weak_ref<FrameworkElement> element;
    winrt::event_token tapped;
};

// Only the taskbar's own thread uses this. Never freed, because Explorer may
// already have closed XAML when it would be.
std::vector<Clock>& g_clocks = *new std::vector<Clock>;
std::atomic<bool> g_unloading;
std::atomic<bool> g_hooked;

bool OpenCalendar() {
    DWORD on = 0;
    DWORD size = sizeof(on);
    if (RegGetValueW(HKEY_CURRENT_USER, kFolder, kSwitch, RRF_RT_REG_DWORD,
                     nullptr, &on, &size) != ERROR_SUCCESS ||
        !on) {
        return false;
    }

    WCHAR program[MAX_PATH];
    DWORD length = ExpandEnvironmentStringsW(kCalendar, program, MAX_PATH);
    if (!length || length > MAX_PATH) {
        return false;
    }

    // Explorer was just clicked, so it may hand the front to Calendar.
    AllowSetForegroundWindow(ASFW_ANY);
    std::wstring line = L"\"" + std::wstring(program) + L"\" flyout";
    STARTUPINFOW startup{};
    startup.cb = sizeof(startup);
    PROCESS_INFORMATION process;
    if (!CreateProcessW(program, line.data(), nullptr, nullptr, FALSE, 0,
                        nullptr, nullptr, &startup, &process)) {
        Wh_Log(L"Calendar did not start: %u", GetLastError());
        return false;
    }
    CloseHandle(process.hThread);
    CloseHandle(process.hProcess);
    return true;
}

// Windows opens its own calendar when this event reaches the button around
// the clock, so a handled one stops there.
void OnTapped(winrt::Windows::Foundation::IInspectable const&,
              TappedRoutedEventArgs const& args) {
    if (!g_unloading && OpenCalendar()) {
        args.Handled(true);
    }
}

void Adopt(void* object) {
    if (g_unloading) {
        return;
    }
    try {
        FrameworkElement element{nullptr};
        if (FAILED(static_cast<IUnknown*>(object)->QueryInterface(
                winrt::guid_of<FrameworkElement>(), winrt::put_abi(element))) ||
            winrt::get_class_name(element) != L"SystemTray.DateTimeIconContent") {
            return;
        }
        // A monitor that went away took its clock with it.
        std::erase_if(g_clocks, [](Clock const& c) { return !c.element.get(); });
        for (Clock const& clock : g_clocks) {
            if (clock.element.get() == element) {
                return;
            }
        }
        auto token = element.Tapped(OnTapped);
        g_clocks.push_back({winrt::make_weak(element), token});
        Wh_Log(L"Found a clock");
    } catch (...) {
        Wh_Log(L"Error %08X", winrt::to_hresult().value);
    }
}

// A new clock: at sign-in, or on a new monitor.
using OnApplyTemplate_t = HRESULT(WINAPI*)(void*);
OnApplyTemplate_t OnApplyTemplate_Original;
HRESULT WINAPI OnApplyTemplate_Hook(void* self) {
    HRESULT result = OnApplyTemplate_Original(self);
    Adopt(self);
    return result;
}

// A clock that was there before this mod: Windows asks its icons for this now
// and then.
using GetViewModel_t = HRESULT(WINAPI*)(void*, void**);
GetViewModel_t GetViewModel_Original;
HRESULT WINAPI GetViewModel_Hook(void* self, void** model) {
    HRESULT result = GetViewModel_Original(self, model);
    Adopt(self);
    return result;
}

bool HookClock(HMODULE module) {
    // SystemTray.dll, Taskbar.View.dll, ExplorerExtensions.dll
    WindhawkUtils::SYMBOL_HOOK hooks[] = {
        {
            {LR"(public: virtual int __cdecl winrt::impl::produce<struct winrt::SystemTray::implementation::DateTimeIconContent,struct winrt::Windows::UI::Xaml::IFrameworkElementOverrides>::OnApplyTemplate(void))"},
            &OnApplyTemplate_Original,
            OnApplyTemplate_Hook,
        },
        {
            {LR"(public: virtual int __cdecl winrt::impl::produce<struct winrt::SystemTray::implementation::BadgeIconContent,struct winrt::SystemTray::IBadgeIconContent>::get_ViewModel(void * *))"},
            &GetViewModel_Original,
            GetViewModel_Hook,
            true,
        },
    };
    return WindhawkUtils::HookSymbols(module, hooks, ARRAYSIZE(hooks));
}

// Which file has the clock depends on the Windows version. The newest first:
// where SystemTray.dll exists, the others do not have it.
HMODULE ClockModule() {
    for (PCWSTR name :
         {L"SystemTray.dll", L"Taskbar.View.dll", L"ExplorerExtensions.dll"}) {
        if (HMODULE module = GetModuleHandleW(name)) {
            return module;
        }
    }
    return nullptr;
}

using LoadLibraryExW_t = decltype(&LoadLibraryExW);
LoadLibraryExW_t LoadLibraryExW_Original;
HMODULE WINAPI LoadLibraryExW_Hook(LPCWSTR name, HANDLE file, DWORD flags) {
    HMODULE module = LoadLibraryExW_Original(name, file, flags);
    if (module && !g_hooked && module == ClockModule() && HookClock(module) &&
        !g_hooked.exchange(true)) {
        Wh_ApplyHookOperations();
    }
    return module;
}

BOOL Wh_ModInit() {
    HMODULE module = ClockModule();
    if (module && HookClock(module)) {
        g_hooked = true;
        return TRUE;
    }
    // Early at sign-in, before the taskbar: wait for it.
    auto load = reinterpret_cast<LoadLibraryExW_t>(GetProcAddress(
        GetModuleHandleW(L"kernelbase.dll"), "LoadLibraryExW"));
    return WindhawkUtils::SetFunctionHook(load, LoadLibraryExW_Hook,
                                          &LoadLibraryExW_Original);
}

void LetGo() {
    for (Clock const& clock : g_clocks) {
        try {
            if (auto element = clock.element.get()) {
                element.Tapped(clock.tapped);
            }
        } catch (...) {
            Wh_Log(L"Error %08X", winrt::to_hresult().value);
        }
    }
    g_clocks.clear();
}

// XAML only listens to its own thread, so let that thread call LetGo.
void Wh_ModBeforeUninit() {
    g_unloading = true;
    DWORD process = 0;
    HWND taskbar = FindWindowW(L"Shell_TrayWnd", nullptr);
    DWORD thread = GetWindowThreadProcessId(taskbar, &process);
    if (!thread || process != GetCurrentProcessId()) {
        return;
    }
    static const UINT message =
        RegisterWindowMessageW(L"LetGo_" WH_MOD_ID);
    HHOOK hook = SetWindowsHookExW(
        WH_CALLWNDPROC,
        [](int code, WPARAM wParam, LPARAM lParam) -> LRESULT {
            if (code == HC_ACTION &&
                reinterpret_cast<CWPSTRUCT*>(lParam)->message == message) {
                LetGo();
            }
            return CallNextHookEx(nullptr, code, wParam, lParam);
        },
        nullptr, thread);
    if (hook) {
        SendMessageW(taskbar, message, 0, 0);
        UnhookWindowsHookEx(hook);
    }
}
