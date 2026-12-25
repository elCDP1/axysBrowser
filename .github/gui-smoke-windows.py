"""Drives the packaged Windows browser through window, navigation and tab operations.

Uses native keyboard input (keybd_event for shortcuts and SendInput with
KEYEVENTF_UNICODE for URL text) so GTK's event controllers, the address bar,
the tab bar and Servo's input handling are exercised end to end. Every page
sets a title and calls back to the local HTTP server when it loads, so the
checks use facts observable from outside the browser.

Usage: gui-smoke-windows.py EXE BASE_URL BROWSER_LOG SERVER_LOG
"""

import ctypes
import ctypes.wintypes as win
import os
import sys
import time

exe, base_url, browser_log_path, server_log_path = sys.argv[1:5]

user32 = ctypes.WinDLL("user32", use_last_error=True)
kernel32 = ctypes.WinDLL("kernel32", use_last_error=True)

CREATE_ALWAYS = 2
FILE_ATTRIBUTE_NORMAL = 0x80
STARTF_USESTDHANDLES = 0x00000100
SW_SHOW = 5
SW_RESTORE = 9
VK_CONTROL = 0x11
VK_SHIFT = 0x10
VK_RETURN = 0x0D
VK_TAB = 0x09
KEYEVENTF_KEYUP = 0x0002
KEYEVENTF_UNICODE = 0x0004
INPUT_KEYBOARD = 1
WM_CLOSE = 0x0010


class STARTUPINFOW(ctypes.Structure):
    _fields_ = [
        ("cb", win.DWORD),
        ("lpReserved", win.LPWSTR),
        ("lpDesktop", win.LPWSTR),
        ("lpTitle", win.LPWSTR),
        ("dwX", win.DWORD),
        ("dwY", win.DWORD),
        ("dwXSize", win.DWORD),
        ("dwYSize", win.DWORD),
        ("dwXCountChars", win.DWORD),
        ("dwYCountChars", win.DWORD),
        ("dwFillAttribute", win.DWORD),
        ("dwFlags", win.DWORD),
        ("wShowWindow", win.WORD),
        ("cbReserved2", win.WORD),
        ("lpReserved2", ctypes.c_void_p),
        ("hStdInput", win.HANDLE),
        ("hStdOutput", win.HANDLE),
        ("hStdError", win.HANDLE),
    ]


class PROCESS_INFORMATION(ctypes.Structure):
    _fields_ = [
        ("hProcess", win.HANDLE),
        ("hThread", win.HANDLE),
        ("dwProcessId", win.DWORD),
        ("dwThreadId", win.DWORD),
    ]


class RECT(ctypes.Structure):
    _fields_ = [
        ("left", win.LONG),
        ("top", win.LONG),
        ("right", win.LONG),
        ("bottom", win.LONG),
    ]


class KEYBDINPUT(ctypes.Structure):
    _fields_ = [
        ("wVk", win.WORD),
        ("wScan", win.WORD),
        ("dwFlags", win.DWORD),
        ("time", win.DWORD),
        ("dwExtraInfo", ctypes.c_size_t),
    ]


class MOUSEINPUT(ctypes.Structure):
    _fields_ = [
        ("dx", win.LONG),
        ("dy", win.LONG),
        ("mouseData", win.DWORD),
        ("dwFlags", win.DWORD),
        ("time", win.DWORD),
        ("dwExtraInfo", ctypes.c_size_t),
    ]


class INPUTUNION(ctypes.Union):
    _fields_ = [("ki", KEYBDINPUT), ("mi", MOUSEINPUT)]


class INPUT(ctypes.Structure):
    _fields_ = [("type", win.DWORD), ("union", INPUTUNION)]


WNDENUMPROC = ctypes.WINFUNCTYPE(win.BOOL, win.HWND, win.LPARAM)

user32.ShowWindow.restype = win.BOOL
user32.ShowWindow.argtypes = [win.HWND, ctypes.c_int]
user32.SetForegroundWindow.restype = win.BOOL
user32.SetForegroundWindow.argtypes = [win.HWND]
user32.BringWindowToTop.restype = win.BOOL
user32.BringWindowToTop.argtypes = [win.HWND]
user32.SetFocus.restype = win.HWND
user32.SetFocus.argtypes = [win.HWND]
user32.SetActiveWindow.restype = win.HWND
user32.SetActiveWindow.argtypes = [win.HWND]
user32.GetWindowThreadProcessId.restype = win.DWORD
user32.GetWindowThreadProcessId.argtypes = [win.HWND, ctypes.POINTER(win.DWORD)]
user32.AttachThreadInput.restype = win.BOOL
user32.AttachThreadInput.argtypes = [win.DWORD, win.DWORD, win.BOOL]
user32.IsWindowVisible.restype = win.BOOL
user32.IsWindowVisible.argtypes = [win.HWND]
user32.GetWindowRect.restype = win.BOOL
user32.GetWindowRect.argtypes = [win.HWND, ctypes.POINTER(RECT)]
user32.GetWindowTextW.restype = ctypes.c_int
user32.GetWindowTextW.argtypes = [win.HWND, win.LPWSTR, ctypes.c_int]
user32.GetClassNameW.restype = ctypes.c_int
user32.GetClassNameW.argtypes = [win.HWND, win.LPWSTR, ctypes.c_int]
user32.GetForegroundWindow.restype = win.HWND
user32.GetForegroundWindow.argtypes = []
user32.EnumWindows.restype = win.BOOL
user32.EnumWindows.argtypes = [WNDENUMPROC, win.LPARAM]
user32.keybd_event.restype = None
user32.keybd_event.argtypes = [win.BYTE, win.BYTE, win.DWORD, ctypes.c_size_t]
user32.SendInput.restype = win.UINT
user32.SendInput.argtypes = [win.UINT, ctypes.POINTER(INPUT), ctypes.c_int]
user32.PostMessageW.restype = win.BOOL
user32.PostMessageW.argtypes = [win.HWND, win.UINT, win.WPARAM, win.LPARAM]

kernel32.GetCurrentThreadId.restype = win.DWORD
kernel32.GetCurrentThreadId.argtypes = []
kernel32.CreateProcessW.restype = win.BOOL
kernel32.CreateProcessW.argtypes = [
    win.LPCWSTR,
    win.LPWSTR,
    ctypes.c_void_p,
    ctypes.c_void_p,
    win.BOOL,
    win.DWORD,
    ctypes.c_void_p,
    win.LPCWSTR,
    ctypes.POINTER(STARTUPINFOW),
    ctypes.POINTER(PROCESS_INFORMATION),
]
kernel32.CreateFileW.restype = win.HANDLE
kernel32.CreateFileW.argtypes = [
    win.LPCWSTR,
    win.DWORD,
    win.DWORD,
    ctypes.c_void_p,
    win.DWORD,
    win.DWORD,
    win.HANDLE,
]
kernel32.GetStdHandle.restype = win.HANDLE
kernel32.GetStdHandle.argtypes = [win.DWORD]
kernel32.CloseHandle.argtypes = [win.HANDLE]
kernel32.TerminateProcess.restype = win.BOOL
kernel32.TerminateProcess.argtypes = [win.HANDLE, win.UINT]
kernel32.WaitForSingleObject.restype = win.DWORD
kernel32.WaitForSingleObject.argtypes = [win.HANDLE, win.DWORD]
kernel32.GetExitCodeProcess.restype = win.BOOL
kernel32.GetExitCodeProcess.argtypes = [win.HANDLE, ctypes.POINTER(win.DWORD)]


def fail(message):
    print(message)
    for path, label in ((server_log_path, "server log"), (browser_log_path, "browser log")):
        try:
            with open(path, "r", errors="replace") as handle:
                lines = handle.read().splitlines()
                print(f"--- {label}:")
                print("\n".join(lines[-40:]))
        except OSError as error:
            print(f"--- {label} unreadable: {error}")
    sys.exit(1)


def read_server_log():
    try:
        with open(server_log_path, "r", errors="replace") as handle:
            return handle.read()
    except OSError:
        return ""


def count(pattern):
    return read_server_log().count(pattern)


def wait_until(condition, timeout, description):
    deadline = time.time() + timeout
    while time.time() < deadline:
        if condition():
            return
        time.sleep(0.15)
    fail(description)


def list_windows(pid):
    found = []

    def visit(hwnd, _lparam):
        owner = win.DWORD()
        user32.GetWindowThreadProcessId(hwnd, ctypes.byref(owner))
        if owner.value != pid:
            return True
        if not user32.IsWindowVisible(hwnd):
            return True
        rect = RECT()
        user32.GetWindowRect(hwnd, ctypes.byref(rect))
        if rect.right - rect.left < 20 or rect.bottom - rect.top < 20:
            return True
        title = ctypes.create_unicode_buffer(512)
        cls = ctypes.create_unicode_buffer(256)
        user32.GetWindowTextW(hwnd, title, 512)
        user32.GetClassNameW(hwnd, cls, 256)
        found.append((hwnd, cls.value, title.value, rect))
        return True

    user32.EnumWindows(WNDENUMPROC(visit), 0)
    return found


def find_main_window(pid, timeout=60.0):
    deadline = time.time() + timeout
    while time.time() < deadline:
        for hwnd, cls, title, rect in list_windows(pid):
            if rect.right - rect.left >= 400 and rect.bottom - rect.top >= 300:
                return hwnd, cls, title
        time.sleep(0.25)
    fail("NO BROWSER WINDOW FOUND")


def window_title(hwnd):
    title = ctypes.create_unicode_buffer(512)
    user32.GetWindowTextW(hwnd, title, 512)
    return title.value


def wait_title(hwnd, needle, timeout=20.0):
    deadline = time.time() + timeout
    last = ""
    while time.time() < deadline:
        last = window_title(hwnd)
        if needle in last:
            return last
        time.sleep(0.15)
    fail(f"WINDOW TITLE NEVER CONTAINED {needle!r} (last title {last!r})")


def focus(hwnd):
    user32.ShowWindow(hwnd, SW_RESTORE)
    user32.ShowWindow(hwnd, SW_SHOW)

    foreground = user32.GetForegroundWindow()
    current_thread = kernel32.GetCurrentThreadId()
    target_thread = user32.GetWindowThreadProcessId(hwnd, None)
    foreground_thread = user32.GetWindowThreadProcessId(foreground, None) if foreground else 0

    attached = []
    for other in {target_thread, foreground_thread}:
        if other and other != current_thread and user32.AttachThreadInput(current_thread, other, True):
            attached.append(other)

    user32.BringWindowToTop(hwnd)
    user32.SetForegroundWindow(hwnd)
    user32.SetActiveWindow(hwnd)
    user32.SetFocus(hwnd)

    for other in attached:
        user32.AttachThreadInput(current_thread, other, False)

    time.sleep(0.3)


def key_down(vk):
    user32.keybd_event(vk, 0, 0, 0)


def key_up(vk):
    user32.keybd_event(vk, 0, KEYEVENTF_KEYUP, 0)


def hotkey(vk, ctrl=False, shift=False):
    if ctrl:
        key_down(VK_CONTROL)
    if shift:
        key_down(VK_SHIFT)
    key_down(vk)
    time.sleep(0.05)
    key_up(vk)
    if shift:
        key_up(VK_SHIFT)
    if ctrl:
        key_up(VK_CONTROL)


def press_enter():
    key_down(VK_RETURN)
    time.sleep(0.05)
    key_up(VK_RETURN)


def type_unicode(text):
    for char in text:
        for flags in (KEYEVENTF_UNICODE, KEYEVENTF_UNICODE | KEYEVENTF_KEYUP):
            event = INPUT()
            event.type = INPUT_KEYBOARD
            event.union.ki = KEYBDINPUT(0, ord(char), flags, 0, 0)
            sent = user32.SendInput(1, ctypes.byref(event), ctypes.sizeof(INPUT))
            if sent != 1:
                fail(f"SendInput FAILED FOR {char!r}: {ctypes.get_last_error()}")
        time.sleep(0.005)


def navigate(hwnd, url, load_marker, before_count):
    hotkey(ord("L"), ctrl=True)
    time.sleep(0.4)
    type_unicode(url)
    time.sleep(0.2)
    press_enter()
    wait_until(
        lambda: count(load_marker) > before_count,
        20.0,
        f"PAGE DID NOT LOAD AFTER ADDRESS-BAR NAVIGATION: {url}",
    )


def main():
    log_handle = kernel32.CreateFileW(
        browser_log_path,
        win.DWORD(0x40000000),
        3,
        None,
        CREATE_ALWAYS,
        FILE_ATTRIBUTE_NORMAL,
        None,
    )
    if log_handle in (None, win.HANDLE(-1).value, 0xFFFFFFFFFFFFFFFF):
        fail("COULD NOT OPEN THE BROWSER LOG")

    si = STARTUPINFOW()
    si.cb = ctypes.sizeof(STARTUPINFOW)
    si.dwFlags = STARTF_USESTDHANDLES
    si.hStdInput = kernel32.GetStdHandle(win.DWORD(-10))
    si.hStdOutput = log_handle
    si.hStdError = log_handle
    pi = PROCESS_INFORMATION()

    command_line = ctypes.create_unicode_buffer(f'"{exe}" "{base_url}a.html"')

    if not kernel32.CreateProcessW(
        exe,
        command_line,
        None,
        None,
        True,
        0,
        None,
        os.path.dirname(exe),
        ctypes.byref(si),
        ctypes.byref(pi),
    ):
        fail(f"COULD NOT START THE BROWSER: {ctypes.get_last_error()}")

    pid = pi.dwProcessId
    print(f"browser pid {pid}")
    hwnd = None
    closed = False

    try:
        wait_until(
            lambda: count("GET /loaded-a") > 0,
            40.0,
            "START PAGE NEVER LOADED",
        )

        hwnd, cls, title = find_main_window(pid)
        print(f"window hwnd=0x{hwnd:x} class={cls!r} title={title!r}")
        wait_title(hwnd, "gui-a")
        focus(hwnd)

        # 1. Address-bar navigation to B in the same tab.
        b_before = count("GET /loaded-b")
        navigate(hwnd, f"{base_url}b.html", "GET /loaded-b", b_before)
        title_b = wait_title(hwnd, "gui-b")
        print(f"navigated to B: title={title_b!r}")
        time.sleep(0.5)

        # 2. Ctrl+T opens a new tab (New tab page, no page B title).
        hotkey(ord("T"), ctrl=True)
        wait_until(
            lambda: "gui-b" not in window_title(hwnd) and "New tab" in window_title(hwnd),
            10.0,
            f"CTRL+T DID NOT OPEN A NEW TAB (title {window_title(hwnd)!r})",
        )
        print(f"new tab opened: title={window_title(hwnd)!r}")

        # Navigate the new tab to C through the address bar.
        c_before = count("GET /loaded-c")
        navigate(hwnd, f"{base_url}c.html", "GET /loaded-c", c_before)
        title_c = wait_title(hwnd, "gui-c")
        print(f"navigated new tab to C: title={title_c!r}")
        time.sleep(0.5)

        # 3. Ctrl+Tab switches to the previous live tab (B), and back to C.
        hotkey(VK_TAB, ctrl=True)
        wait_title(hwnd, "gui-b")
        print("Ctrl+Tab switched to B")
        time.sleep(0.4)
        hotkey(VK_TAB, ctrl=True)
        wait_title(hwnd, "gui-c")
        print("Ctrl+Tab switched back to C")
        time.sleep(0.4)

        # 4. Ctrl+W closes the active tab (C), revealing B.
        hotkey(ord("W"), ctrl=True)
        wait_title(hwnd, "gui-b")
        print("Ctrl+W closed the C tab and revealed B")
        time.sleep(0.4)

        # 5. Ctrl+Shift+T reopens the closed tab (C).
        hotkey(ord("T"), ctrl=True, shift=True)
        wait_title(hwnd, "gui-c")
        print("Ctrl+Shift+T reopened C")
        time.sleep(0.4)

        # 6. Closing the window ends the process cleanly by itself.
        user32.PostMessageW(hwnd, WM_CLOSE, 0, 0)
        result = kernel32.WaitForSingleObject(pi.hProcess, 15000)
        if result != 0:
            fail("WINDOW DID NOT CLOSE AFTER WM_CLOSE")
        exit_code = win.DWORD()
        if not kernel32.GetExitCodeProcess(pi.hProcess, ctypes.byref(exit_code)):
            fail("COULD NOT READ THE BROWSER EXIT CODE")
        if exit_code.value != 0:
            fail(f"BROWSER EXITED WITH STATUS {exit_code.value}")
        closed = True
        print("window closed and process exited with status 0")

        try:
            with open(browser_log_path, "r", errors="replace") as handle:
                if "Gtk-CRITICAL" in handle.read():
                    fail("CRITICAL GTK ERRORS DURING GUI SMOKE")
        except OSError:
            pass

        print("WINDOWS GUI SMOKE OK")
    finally:
        if not closed:
            if hwnd:
                user32.PostMessageW(hwnd, WM_CLOSE, 0, 0)
                kernel32.WaitForSingleObject(pi.hProcess, 3000)
            kernel32.TerminateProcess(pi.hProcess, 1)
            kernel32.WaitForSingleObject(pi.hProcess, 5000)
        kernel32.CloseHandle(pi.hThread)
        kernel32.CloseHandle(pi.hProcess)
        kernel32.CloseHandle(log_handle)


main()
