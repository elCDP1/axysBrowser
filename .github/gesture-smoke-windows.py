"""Drives the packaged Windows browser with native mouse input.

Runs the whole gesture smoke on an isolated Windows desktop when one can be
created (so the test never moves the pointer on the user's desktop), then falls
back to the current desktop. Injection uses SetCursorPos + mouse_event, the
same input path a real mouse takes, so GTK's event controllers and Servo's
input handling are exercised end to end.

Usage: gesture-smoke-windows.py EXE BASE_URL BROWSER_LOG SERVER_LOG
"""

import ctypes
import ctypes.wintypes as win
import os
import sys
import time

exe, base_url, browser_log_path, server_log_path = sys.argv[1:5]

user32 = ctypes.WinDLL("user32", use_last_error=True)
kernel32 = ctypes.WinDLL("kernel32", use_last_error=True)

GENERIC_ALL = 0x10000000
STARTF_USESTDHANDLES = 0x00000100
CREATE_ALWAYS = 2
FILE_ATTRIBUTE_NORMAL = 0x80
MOUSEEVENTF_LEFTDOWN = 0x0002
MOUSEEVENTF_LEFTUP = 0x0004
MOUSEEVENTF_RIGHTDOWN = 0x0008
MOUSEEVENTF_RIGHTUP = 0x0010
VK_ESCAPE = 0x1B
KEYEVENTF_KEYUP = 0x0002
PROCESS_TERMINATE = 0x0001
SW_SHOW = 5
SW_RESTORE = 9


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


class POINT(ctypes.Structure):
    _fields_ = [("x", win.LONG), ("y", win.LONG)]


class RECT(ctypes.Structure):
    _fields_ = [("left", win.LONG), ("top", win.LONG), ("right", win.LONG), ("bottom", win.LONG)]


user32.CreateDesktopW.restype = win.HANDLE
user32.CreateDesktopW.argtypes = [
    win.LPCWSTR,
    win.LPCWSTR,
    ctypes.c_void_p,
    win.DWORD,
    win.DWORD,
    ctypes.c_void_p,
]
user32.SetThreadDesktop.restype = win.BOOL
user32.SetThreadDesktop.argtypes = [win.HANDLE]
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
user32.GetClientRect.restype = win.BOOL
user32.GetClientRect.argtypes = [win.HWND, ctypes.POINTER(RECT)]
user32.ClientToScreen.restype = win.BOOL
user32.ClientToScreen.argtypes = [win.HWND, ctypes.POINTER(POINT)]
user32.GetClassNameW.restype = ctypes.c_int
user32.GetClassNameW.argtypes = [win.HWND, win.LPWSTR, ctypes.c_int]
user32.GetWindowTextW.restype = ctypes.c_int
user32.GetWindowTextW.argtypes = [win.HWND, win.LPWSTR, ctypes.c_int]
user32.SetCursorPos.restype = win.BOOL
user32.SetCursorPos.argtypes = [ctypes.c_int, ctypes.c_int]
user32.mouse_event.argtypes = [win.DWORD, win.DWORD, win.DWORD, win.DWORD, ctypes.c_size_t]
user32.keybd_event.argtypes = [win.BYTE, win.BYTE, win.DWORD, ctypes.c_size_t]
user32.EnumWindows.restype = win.BOOL
user32.EnumChildWindows.restype = win.BOOL
user32.GetForegroundWindow.restype = win.HWND
user32.GetForegroundWindow.argtypes = []
user32.PostMessageW.restype = win.BOOL
user32.PostMessageW.argtypes = [win.HWND, win.UINT, win.WPARAM, win.LPARAM]
kernel32.GetCurrentThreadId.restype = win.DWORD
kernel32.GetCurrentThreadId.argtypes = []


WNDENUMPROC = ctypes.WINFUNCTYPE(win.BOOL, win.HWND, win.LPARAM)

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


def fail(message):
    print(message)
    for path, label in ((server_log_path, "server log"), (browser_log_path, "browser log")):
        try:
            with open(path, "r", errors="replace") as handle:
                lines = [
                    line
                    for line in handle.read().splitlines()
                    if "GET /alive" not in line and "code 404" not in line
                ]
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


def wait_count(pattern, before, timeout=6.0):
    deadline = time.time() + timeout
    while time.time() < deadline:
        now = count(pattern)
        if now > before:
            return now
        time.sleep(0.1)
    return count(pattern)


def list_windows(pid, include_children=True):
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
        title = ctypes.create_unicode_buffer(256)
        cls = ctypes.create_unicode_buffer(256)
        user32.GetWindowTextW(hwnd, title, 256)
        user32.GetClassNameW(hwnd, cls, 256)
        found.append((hwnd, cls.value, title.value, rect))
        return True

    callback = WNDENUMPROC(visit)
    user32.EnumWindows(callback, 0)

    if include_children and found:
        for parent, *_ in list(found):
            user32.EnumChildWindows(parent, WNDENUMPROC(visit), 0)

    return found


def visible_popup_count(pid, main_hwnd):
    return len([item for item in list_windows(pid) if item[0] != main_hwnd])


def find_main_window(pid):
    deadline = time.time() + 60.0
    while time.time() < deadline:
        for hwnd, cls, title, rect in list_windows(pid, include_children=False):
            if rect.right - rect.left >= 400 and rect.bottom - rect.top >= 300:
                return hwnd, cls, title, rect
        time.sleep(0.25)
    fail("NO BROWSER WINDOW FOUND")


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


def pointer(x, y):
    if not user32.SetCursorPos(int(x), int(y)):
        fail(f"SetCursorPos({x}, {y}) FAILED: {ctypes.get_last_error()}")
    time.sleep(0.02)


def mouse(flags):
    user32.mouse_event(flags, 0, 0, 0, 0)


def right_click(cx, cy):
    pointer(cx, cy)
    mouse(MOUSEEVENTF_RIGHTDOWN)
    time.sleep(0.06)
    mouse(MOUSEEVENTF_RIGHTUP)


def right_drag(cx, cy, dx, dy):
    pointer(cx, cy)
    mouse(MOUSEEVENTF_RIGHTDOWN)
    time.sleep(0.15)
    for step in (1, 2, 3):
        pointer(cx + dx * step // 3, cy + dy * step // 3)
        time.sleep(0.08)
    time.sleep(0.1)
    mouse(MOUSEEVENTF_RIGHTUP)


def escape():
    user32.keybd_event(VK_ESCAPE, 0, 0, 0)
    time.sleep(0.05)
    user32.keybd_event(VK_ESCAPE, 0, KEYEVENTF_KEYUP, 0)


def left_click(cx, cy):
    pointer(cx, cy)
    mouse(MOUSEEVENTF_LEFTDOWN)
    time.sleep(0.05)
    mouse(MOUSEEVENTF_LEFTUP)


# Input injection targets the active input desktop. With
# AXYS_GESTURE_ISOLATED=1 the run moves to a private desktop first (no pointer
# movement on the user's desktop), though Windows only delivers injected input
# to the active desktop, so CI uses the default.
desktop_name = None
if os.environ.get("AXYS_GESTURE_ISOLATED"):
    desktop_name = f"axys-gesture-{os.getpid()}"
    desktop = user32.CreateDesktopW(desktop_name, None, None, 0, GENERIC_ALL, None)
    if desktop and not user32.SetThreadDesktop(desktop):
        print(f"could not switch to the test desktop: {ctypes.get_last_error()}")
        desktop_name = None
    elif not desktop:
        desktop_name = None

log_handle = kernel32.CreateFileW(
    browser_log_path,
    win.DWORD(0x40000000),  # GENERIC_WRITE
    3,  # FILE_SHARE_READ | FILE_SHARE_WRITE
    None,
    CREATE_ALWAYS,
    FILE_ATTRIBUTE_NORMAL,
    None,
)

if log_handle in (None, win.HANDLE(-1).value, 0xFFFFFFFFFFFFFFFF):
    fail("COULD NOT OPEN THE BROWSER LOG")

si = STARTUPINFOW()
si.cb = ctypes.sizeof(STARTUPINFOW)
si.lpDesktop = desktop_name
si.dwFlags = STARTF_USESTDHANDLES
si.hStdInput = kernel32.GetStdHandle(win.DWORD(-10))
si.hStdOutput = log_handle
si.hStdError = log_handle
pi = PROCESS_INFORMATION()

command_line = ctypes.create_unicode_buffer(f'"{exe}" "{base_url}a.html"')

hwnd = None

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
print(f"browser pid {pid} on desktop {desktop_name or 'current'}")

try:
    deadline = time.time() + 60.0
    while time.time() < deadline:
        if count("GET /b.html") > 0:
            break
        if kernel32.WaitForSingleObject(pi.hProcess, 0) == 0:
            fail("BROWSER DIED BEFORE PAGE B LOADED")
        time.sleep(0.2)
    else:
        fail("PAGE B NEVER LOADED")

    time.sleep(2.0)

    hwnd, cls, title, rect = find_main_window(pid)
    print(f"window hwnd=0x{hwnd:x} class={cls!r} title={title!r}")
    focus(hwnd)

    client = RECT()
    user32.GetClientRect(hwnd, ctypes.byref(client))
    origin = POINT(0, 0)
    user32.ClientToScreen(hwnd, ctypes.byref(origin))
    cx = origin.x + (client.right - client.left) // 2
    cy = origin.y + (client.bottom - client.top) // 2
    print(f"pointer target ({cx}, {cy})")

    # 1. Short right click: Servo's context menu opens and nothing else runs.
    base_popups = visible_popup_count(pid, hwnd)
    b_before = count("GET /b.html")
    back_before = count("GET /gesture-back")
    forward_before = count("GET /gesture-forward")
    right_click(cx, cy)
    time.sleep(1.0)

    popups = visible_popup_count(pid, hwnd)
    if popups <= base_popups:
        print("windows after right click:", [(c, t) for _, c, t, _ in list_windows(pid)])
        fail("SERVO CONTEXT MENU DID NOT OPEN ON A SHORT RIGHT-CLICK")

    if count("GET /gesture-back") > back_before:
        fail("SHORT RIGHT-CLICK NAVIGATED BACK")
    if count("GET /gesture-forward") > forward_before:
        fail("SHORT RIGHT-CLICK NAVIGATED FORWARD")
    if count("GET /b.html") > b_before:
        fail("SHORT RIGHT-CLICK RELOADED THE PAGE ON ITS OWN")
    if kernel32.WaitForSingleObject(pi.hProcess, 0) == 0:
        fail("SHORT RIGHT-CLICK CLOSED THE BROWSER OR TAB")

    # Dismiss the menu; the popover must close and leave no pending input grab.
    escape()
    time.sleep(0.4)
    if visible_popup_count(pid, hwnd) > base_popups:
        left_click(cx, cy)
        time.sleep(0.4)
    if visible_popup_count(pid, hwnd) > base_popups:
        fail("CONTEXT MENU DID NOT CLOSE")

    # 2. Right-drag left goes Back to A.
    back_before = count("GET /gesture-back")
    right_drag(cx, cy, -120, 0)
    if wait_count("GET /gesture-back", back_before) <= back_before:
        fail("RIGHT-DRAG LEFT DID NOT NAVIGATE BACK")
    if visible_popup_count(pid, hwnd) > base_popups:
        fail("CONTEXT MENU WAS LEFT OPEN AFTER THE BACK GESTURE")
    time.sleep(0.5)

    # 3. Right-drag right goes Forward to B.
    forward_before = count("GET /gesture-forward")
    right_drag(cx, cy, 120, 0)
    if wait_count("GET /gesture-forward", forward_before) <= forward_before:
        fail("RIGHT-DRAG RIGHT DID NOT NAVIGATE FORWARD")
    if visible_popup_count(pid, hwnd) > base_popups:
        fail("CONTEXT MENU WAS LEFT OPEN AFTER THE FORWARD GESTURE")
    time.sleep(0.5)

    # 4. Back to A again so Reload is visible on A's request count.
    back_before = count("GET /gesture-back")
    right_drag(cx, cy, -120, 0)
    if wait_count("GET /gesture-back", back_before) <= back_before:
        fail("SECOND RIGHT-DRAG LEFT DID NOT NAVIGATE BACK")
    time.sleep(0.5)

    # 5. Right-drag up reloads A.
    a_before = count("GET /a.html")
    right_drag(cx, cy, 0, -120)
    if wait_count("GET /a.html", a_before) <= a_before:
        fail("RIGHT-DRAG UP DID NOT RELOAD THE PAGE")
    if visible_popup_count(pid, hwnd) > base_popups:
        fail("CONTEXT MENU WAS LEFT OPEN AFTER THE RELOAD GESTURE")

    # 6. Right-drag down closes the tab: the page heartbeat stops.
    right_drag(cx, cy, 0, 120)
    time.sleep(1.2)
    alive_before = count("GET /alive")
    time.sleep(1.5)
    if count("GET /alive") > alive_before:
        fail("RIGHT-DRAG DOWN DID NOT CLOSE THE TAB")

    if kernel32.WaitForSingleObject(pi.hProcess, 0) == 0:
        fail("BROWSER DIED DURING GESTURE SMOKE")

    try:
        with open(browser_log_path, "r", errors="replace") as handle:
            if "Gtk-CRITICAL" in handle.read():
                fail("CRITICAL GTK ERRORS DURING GESTURE SMOKE")
    except OSError:
        pass

    print("WINDOWS GESTURE SMOKE OK")
finally:
    if hwnd:
        user32.PostMessageW(hwnd, 0x0010, 0, 0)  # WM_CLOSE
        kernel32.WaitForSingleObject(pi.hProcess, 3000)
    kernel32.TerminateProcess(pi.hProcess, 1)
    kernel32.WaitForSingleObject(pi.hProcess, 5000)
    kernel32.CloseHandle(pi.hThread)
    kernel32.CloseHandle(pi.hProcess)
    kernel32.CloseHandle(log_handle)
