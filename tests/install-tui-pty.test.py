#!/usr/bin/env python3
import errno
import codecs
import unicodedata
import fcntl
import os
import re
import pty
import select
import struct
import tempfile
import termios
import time
from pathlib import Path

REPO = Path(__file__).resolve().parents[1]

def harness(directory):
    path = Path(directory) / "harness.sh"
    path.write_text(f'''#!/usr/bin/env bash
set -u
source {str(REPO / "install.sh")!r}
record() {{ printf '%s\\n' "$1" >> "$TUI_LOG"; }}
installer_detect_runtime() {{
  if [[ ${{TUI_RUNTIME_FAILURE:-0}} == 1 ]]; then INSTALLER_RUNTIME_ERROR='Podman is installed but its local runtime is unavailable to this user.'; return 4; fi
  INSTALLER_DETECTED_RUNTIME=podman-rootless; INSTALLER_DETECTED_PRIVILEGE=rootless; return 0
}}
CONNECT_ATTEMPT=0
installer_test_connectivity() {{
  CONNECT_ATTEMPT=$((CONNECT_ATTEMPT + 1)); record "connect:$1:$CONNECT_ATTEMPT"
  if [[ ${{TUI_FAIL_FIRST_PROXY:-0}} == 1 && $1 != direct && $CONNECT_ATTEMPT == 1 ]]; then
    INSTALLER_CONNECTIVITY_ERROR='Connection timed out using the selected route.'; return 28
  fi
  if [[ ${{TUI_FAIL_FIRST_DIRECT:-0}} == 1 && $1 == direct && $CONNECT_ATTEMPT == 1 ]]; then
    INSTALLER_CONNECTIVITY_ERROR='Connection timed out using the selected route.'; return 28
  fi
  INSTALLER_CONNECTIVITY_ERROR=''; return 0
}}
acquire_registry_digest() {{ [[ $2 == ghcr.io/ousioo/chetor:0.1.0-alpha.26 ]]; REPLY=sha256:0000000000000000000000000000000000000000000000000000000000000000; }}
installer_verify_release_image() {{ [[ $3 == 0.1.0-alpha.26 ]]; }}
installer_acquire() {{
  record "acquire:$1:$2:$3:$4:$5"
  if [[ ${{TUI_BLOCK_ACQUIRE:-0}} == 1 ]]; then
    sleep 30 &
    printf '%s\n' "$!" > "$TUI_CHILD_PID_FILE"
    wait "$!"
    return $?
  fi
  return 0
}}
installer_install_preflight() {{ record "preflight:$1:$2:$4"; return 0; }}
installer_install() {{ [[ $# == 8 ]] || return 1; [[ $6 == wizard-secret-123 && $7 == now && $8 == chetor ]] || return 1; record "install:$1:$2:$3:$4:$5:$7:$8"; return 0; }}
installer_update() {{ record update; return 0; }}
installer_rollback() {{ record rollback; return 0; }}
installer_doctor() {{ record doctor; printf 'MOCK DIAGNOSTICS\\n'; }}
installer_uninstall() {{ record uninstall; return 0; }}
main --wizard
''')
    return path

class VtScreen:
    def __init__(self, rows, columns):
        self.decoder = codecs.getincrementaldecoder("utf-8")()
        self.resize(rows, columns)

    def resize(self, rows, columns):
        self.rows, self.columns = rows, columns
        self.cells = [[" "] * columns for _ in range(rows)]
        self.row, self.column = 0, 0
        self.cursor_visible = True
        self.sequence = None
        self.csi = ""

    def feed(self, raw):
        for char in self.decoder.decode(raw):
            if self.sequence == "esc":
                if char == "[": self.sequence = "csi"; self.csi = ""
                else: self.sequence = None
                continue
            if self.sequence == "csi":
                if "@" <= char <= "~":
                    self._csi(char)
                    self.sequence = None
                else: self.csi += char
                continue
            if char == "\x1b": self.sequence = "esc"; continue
            if char == "\r": self.column = 0; continue
            if char == "\n": self.row = min(self.rows - 1, self.row + 1); continue
            if char == "\b": self.column = max(0, self.column - 1); continue
            if ord(char) < 32: continue
            width = 2 if unicodedata.east_asian_width(char) in ("W", "F") else 1
            if 0 <= self.row < self.rows and 0 <= self.column < self.columns:
                self.cells[self.row][self.column] = char
                for offset in range(1, width):
                    if self.column + offset < self.columns: self.cells[self.row][self.column + offset] = ""
            self.column += width

    def _csi(self, final):
        values = self.csi.lstrip("?").split(";") if self.csi else []
        if final == "J" and values and values[0] == "2":
            self.cells = [[" "] * self.columns for _ in range(self.rows)]
        elif final in ("H", "f"):
            row = int(values[0] or "1") if values else 1
            col = int(values[1] or "1") if len(values) > 1 else 1
            self.row, self.column = max(0, row - 1), max(0, col - 1)
        elif final == "l" and self.csi == "?25": self.cursor_visible = False
        elif final == "h" and self.csi == "?25": self.cursor_visible = True

    def line(self, row):
        return "".join(self.cells[row]).rstrip()

    def lines(self):
        return [self.line(row) for row in range(self.rows)]


class Terminal:
    def __init__(self, path, log):
        pid, fd = pty.fork()
        if pid == 0:
            env = os.environ.copy()
            home = Path(log).parent / "home"
            home.mkdir(exist_ok=True)
            env.update({"HOME": str(home), "TUI_LOG": str(log), "TERM": "xterm-256color", "COLUMNS": "100", "LINES": "30", "CHETOR_TUI_FORCE_PLAIN": "0", "CHETOR_ENABLE_UNVERIFIED_INSTALL": "1"})
            if Path(log).stem == "proxy-install": env["TUI_FAIL_FIRST_PROXY"] = "1"
            if Path(log).stem == "direct-failure": env["TUI_FAIL_FIRST_DIRECT"] = "1"
            if Path(log).stem == "runtime-failure": env["TUI_RUNTIME_FAILURE"] = "1"
            if Path(log).stem == "acquisition-cancel":
                env["TUI_BLOCK_ACQUIRE"] = "1"
                env["TUI_CHILD_PID_FILE"] = str(Path(log).with_suffix(".child"))
            os.execve("/bin/bash", ["bash", str(path)], env)
        self.pid, self.fd = pid, fd
        fcntl.ioctl(fd, termios.TIOCSWINSZ, struct.pack("HHHH", 30, 100, 0, 0))
        self.output = bytearray()
        self.position = 0
        self.screen = VtScreen(30, 100)

    def expect(self, needle, timeout=5):
        target = needle.encode()
        deadline = time.monotonic() + timeout
        while target not in self.output[self.position:]:
            remaining = deadline - time.monotonic()
            if remaining <= 0:
                raise AssertionError(f"Timed out waiting for {needle!r}; terminal output tail: {self.output[-1200:]!r}")
            ready, _, _ = select.select([self.fd], [], [], remaining)
            if not ready:
                continue
            try:
                chunk = os.read(self.fd, 65536)
            except OSError as exc:
                if exc.errno == errno.EIO:
                    break
                raise
            if not chunk:
                break
            self.output.extend(chunk)
            self.screen.feed(chunk)
        offset = self.output.find(target, self.position)
        if offset < 0:
            raise AssertionError(f"Missing {needle!r}; terminal output tail: {self.output[-1200:]!r}")
        self.position = offset + len(target)

    def expect_bytes(self, values, timeout=2, after_position=False):
        targets = [value if isinstance(value, bytes) else value.encode() for value in values]
        deadline = time.monotonic() + timeout
        while not all(target in self.output[self.position:] for target in targets) if after_position else not all(target in self.output for target in targets):
            remaining = deadline - time.monotonic()
            if remaining <= 0:
                missing = [target for target in targets if target not in (self.output[self.position:] if after_position else self.output)]
                raise AssertionError(f"Missing terminal byte sequences: {missing!r}; output head={self.output[:800]!r}")
            ready, _, _ = select.select([self.fd], [], [], remaining)
            if not ready:
                continue
            try:
                chunk = os.read(self.fd, 65536)
            except OSError as exc:
                if exc.errno == errno.EIO:
                    break
                raise
            if not chunk:
                break
            self.output.extend(chunk)
            self.screen.feed(chunk)

    def resize(self, rows, columns):
        fcntl.ioctl(self.fd, termios.TIOCSWINSZ, struct.pack("HHHH", rows, columns, 0, 0))
        self.screen.resize(rows, columns)

    def send(self, value):
        os.write(self.fd, value.encode())

    def exit(self, expected_status=0):
        deadline = time.monotonic() + 5
        while time.monotonic() < deadline:
            done, status = os.waitpid(self.pid, os.WNOHANG)
            if done:
                os.close(self.fd)
                if os.waitstatus_to_exitcode(status) != expected_status:
                    raise AssertionError(f"wizard exited with {os.waitstatus_to_exitcode(status)}, expected {expected_status}")
                return
            time.sleep(0.02)
        os.kill(self.pid, 9)
        os.waitpid(self.pid, 0)
        raise AssertionError(f"wizard did not exit; terminal tail: {self.output[-600:]!r}")


def down(terminal, count):
    terminal.send("\x1b[B" * count)


def assert_connectivity_failure_screen(terminal):
    visible = " ".join(line.strip() for line in terminal.screen.lines())
    expected = (
        "Connectivity test failed",
        "Source: https://ghcr.io/v2/",
        "Hostname: ghcr.io",
        "Reason: Connection timed out using the selected route.",
    )
    for item in expected:
        if item not in visible:
            raise AssertionError(f"visible terminal panel missing {item!r}: {visible!r}")
    lines = terminal.screen.lines()
    body_end = next((index for index, line in enumerate(lines) if line.strip().strip("│").strip() == "attempted."), None)
    bottom = next((index for index, line in enumerate(lines) if "└" in line), None)
    if body_end is None or bottom is None:
        raise AssertionError(f"visible failure panel boundaries missing: {visible!r}")
    menu_rows = [line.strip().strip("│").strip() for line in lines[body_end + 1:bottom] if line.strip().strip("│").strip()]
    if menu_rows != ["Retry", "Back"]:
        raise AssertionError(f"visible failure menu choices changed: {menu_rows!r}; screen={visible!r}")


def test_dispatch(directory):
    log = Path(directory) / "dispatch.log"
    log.touch()
    terminal = Terminal(harness(directory), log)
    terminal.expect("H E T O R")
    terminal.expect("INSTALLATION")
    terminal.expect("v0.1.0-alpha.26")
    terminal.expect("Welcome")
    terminal.expect("Start")
    terminal.expect("Exit")
    terminal.expect("move")
    terminal.expect_bytes((b"38;5;141m", b"38;5;183m", b"38;5;78m", b"48;5;60m"))
    if b"\x1b[2J" not in terminal.output or b"\x1b[" not in terminal.output:
        raise AssertionError("terminal layout/cursor controls missing")
    backgrounds = re.findall(rb"48;5;(\d+)m", terminal.output)
    if backgrounds != [b"60"]:
        raise AssertionError(f"unexpected terminal background colors: {backgrounds!r}")
    if b"\x1b[1m" not in terminal.output:
        raise AssertionError("brand lettering was not bold")
    screen_lines = terminal.screen.lines()
    brand_row = next(index for index, line in enumerate(screen_lines) if "H E T O R" in line)
    brand_line = screen_lines[brand_row]
    brand_column = brand_line.index("H E T O R")
    if brand_line[brand_column - 16:brand_column - 2] != "  ██████████  ":
        raise AssertionError(f"pixel row whitespace mismatch: {brand_line!r}")
    if "INSTALLATION WIZARD" not in screen_lines[brand_row + 1]:
        raise AssertionError("wizard label did not render on one line beside logo")
    top = next(index for index, line in enumerate(screen_lines) if "┌" in line)
    bottom = next(index for index, line in enumerate(screen_lines) if "└" in line)
    top_line, bottom_line = screen_lines[top], screen_lines[bottom]
    left, right = top_line.index("┌"), top_line.index("┐")
    if bottom_line.index("└") != left or bottom_line.index("┘") != right:
        raise AssertionError("panel borders do not align")
    if terminal.screen.cursor_visible:
        raise AssertionError("cursor remained visible on a menu screen")
    panel_width = right - left + 1
    if abs(left - (100 - panel_width) // 2) > 1:
        raise AssertionError("panel was not horizontally centered")

    if b"Info" in terminal.output:
        raise AssertionError("removed Info item remains in welcome menu")
    terminal.resize(20, 60)
    down(terminal, 1); time.sleep(0.15)
    resized_lines = terminal.screen.lines()
    if any(len(line) > 60 for line in resized_lines):
        raise AssertionError("rendered text exceeded resized terminal pane")
    terminal.resize(30, 100)
    terminal.send("\x1b[A"); time.sleep(0.15)
    terminal.expect("Start")
    terminal.send("\n")
    terminal.expect("1/3 Connectivity")
    terminal.expect("Direct")
    terminal.expect("HTTP proxy")
    terminal.send("b")
    terminal.expect("Installation cancelled")
    terminal.send("\n")
    terminal.expect("Welcome")
    down(terminal, 1); time.sleep(0.15); terminal.send("\n")
    terminal.exit()
    if log.read_text():
        raise AssertionError("cancelled wizard unexpectedly called an operational function")

def test_direct_failure_visible(directory):
    log = Path(directory) / "direct-failure.log"
    log.touch()
    terminal = Terminal(harness(directory), log)
    terminal.expect("Welcome")
    terminal.send("\n")
    terminal.expect("1/3 Connectivity")
    terminal.expect("Direct")
    terminal.send("\n")
    terminal.expect("Connectivity test failed")
    terminal.expect("Reason: Connection timed out using the selected route.")
    terminal.expect("Back")
    terminal.expect("move")
    assert_connectivity_failure_screen(terminal)
    down(terminal, 1); time.sleep(0.1); terminal.send("\n")
    terminal.expect("HTTP proxy")
    terminal.send("b")
    terminal.expect("Installation cancelled")
    terminal.send("\n")
    terminal.expect("Welcome")
    down(terminal, 1); time.sleep(0.1); terminal.send("\n")
    terminal.exit()
    if log.read_text().splitlines() != ["connect:direct:1"]:
        raise AssertionError(f"direct failure unexpectedly retried or bypassed route: {log.read_text().splitlines()!r}")


def test_three_screen_install(directory):
    log = Path(directory) / "install.log"
    log.touch()
    terminal = Terminal(harness(directory), log)
    terminal.expect("Welcome")
    terminal.send("\n")
    terminal.expect("1/3 Connectivity")
    terminal.expect("Direct")
    terminal.send("\n")
    terminal.expect("3/3 Review and install")
    terminal.send("\n")
    terminal.expect("Installation credentials")
    terminal.expect("Username: admin.")
    terminal.send("wizard-secret-123\n")
    terminal.expect("Input remains hidden.")
    terminal.send("wizard-secret-123\n")
    terminal.expect("3/3 Confirm installation")
    terminal.send("yes\n")
    terminal.expect("Installation complete")
    terminal.expect("Management URL: http://127.0.0.1:28780/")
    terminal.expect("Administrator: admin")
    terminal.send("\n")
    terminal.expect("Welcome")
    down(terminal, 1); time.sleep(0.15); terminal.send("\n")
    terminal.exit()
    if b"wizard-secret-123" in terminal.output:
        index = terminal.output.find(b"wizard-secret-123")
        raise AssertionError(f"administrator password appeared in PTY output near: {terminal.output[max(0,index-120):index+180]!r}")
    calls = log.read_text().splitlines()
    expected_connectivity = ["connect:direct:1"]
    expected_calls = expected_connectivity + [
        "acquire:registry:podman-rootless:direct:ghcr.io/ousioo/chetor@sha256:0000000000000000000000000000000000000000000000000000000000000000:sha256:0000000000000000000000000000000000000000000000000000000000000000",
        "preflight:podman-rootless:chetor:28780",
        "install:ghcr.io/ousioo/chetor@sha256:0000000000000000000000000000000000000000000000000000000000000000:podman-rootless:28780:" + str(Path(directory).joinpath("home/.local/share/chetor")) + ":admin:now:chetor",
    ]
    if calls != expected_calls:
        raise AssertionError(f"unexpected three-screen operation calls: {calls!r}")


def test_proxy_install(directory):
    log = Path(directory) / "proxy-install.log"
    log.touch()
    terminal = Terminal(harness(directory), log)
    terminal.expect("Welcome")
    terminal.send("\n")
    terminal.expect("1/3 Connectivity")
    down(terminal, 1); time.sleep(0.1); terminal.send("\n")
    terminal.expect_bytes((b"?25h",), after_position=True)
    proxy = "http://127.0.0.1:10808"
    terminal.expect("Enter proxy host. Press Enter to use 127.0.0.1.")
    terminal.send("127.0.0.1\n")
    terminal.expect("Enter proxy port. Press Enter to use 10808.")
    terminal.send("10808\n")
    terminal.expect("Proxy authentication")
    terminal.send("\n")
    terminal.expect("Connectivity test failed")
    terminal.expect("Reason: Connection timed out using the selected route.")
    terminal.expect("Back")
    terminal.expect("move")
    assert_connectivity_failure_screen(terminal)
    time.sleep(0.2)
    terminal.send("\n")
    try:
        terminal.expect("Connectivity result")
    except AssertionError as exc:
        raise AssertionError(f"{exc}; connectivity calls={log.read_text().splitlines()!r}") from exc
    terminal.expect("3/3 Review and install")
    terminal.send("\n")
    terminal.expect("Installation credentials")
    terminal.send("wizard-secret-123\n")
    terminal.send("wizard-secret-123\n")
    terminal.expect("3/3 Confirm installation")
    terminal.send("yes\n")
    terminal.expect("Installation complete")
    terminal.expect("Management URL: http://127.0.0.1:28780/")
    terminal.send("\n")
    terminal.expect("Welcome")
    down(terminal, 1); time.sleep(0.1); terminal.send("\n")
    terminal.exit()
    calls = log.read_text().splitlines()
    if calls[:2] != [f"connect:{proxy}:1", f"connect:{proxy}:2"]:
        raise AssertionError(f"proxy was not retained across retry: {calls!r}")
    if not any(call.startswith("acquire:registry:podman-rootless:" + proxy) for call in calls):
        raise AssertionError(f"proxy route was not passed to acquisition: {calls!r}")
    if not any(call.startswith("install:") for call in calls):
        raise AssertionError(f"proxy-assisted wizard did not reach install: {calls!r}")


def test_wizard_back_cancel(directory):
    log = Path(directory) / "cancel.log"
    log.touch()
    terminal = Terminal(harness(directory), log)
    terminal.expect("Welcome")
    terminal.send("\n")
    terminal.expect("1/3 Connectivity")
    terminal.send("b")
    terminal.expect("Installation cancelled")
    terminal.send("\n")
    terminal.expect("Welcome")
    down(terminal, 1); time.sleep(0.15); terminal.send("\n")
    terminal.exit()
    if log.read_text():
        raise AssertionError("cancelled wizard unexpectedly called an operational function")


def test_runtime_failure(directory):
    log = Path(directory) / "runtime-failure.log"
    log.touch()
    terminal = Terminal(harness(directory), log)
    terminal.expect("Welcome")
    terminal.send("\n")
    terminal.expect("1/3 Connectivity")
    terminal.expect("Direct")
    terminal.send("\n")
    terminal.expect("Installation requirements unavailable")
    terminal.expect("local runtime is unavailable")
    terminal.send("\n")
    terminal.expect("MOCK DIAGNOSTICS")
    terminal.send("\n")
    terminal.expect("Installation refused")
    terminal.send("\n")
    terminal.expect("Welcome")
    down(terminal, 1); time.sleep(0.1); terminal.send("\n")
    terminal.exit()
    expected_calls = ["connect:direct:1", "doctor"]
    if log.read_text().splitlines() != expected_calls:
        raise AssertionError("runtime failure did not preserve connectivity and diagnostics workflows")

def test_acquisition_cancel_result_persists(directory):
    log = Path(directory) / "acquisition-cancel.log"
    child_pid_file = log.with_suffix(".child")
    log.touch()
    terminal = Terminal(harness(directory), log)
    terminal.expect("Welcome")
    terminal.send("\n")
    terminal.expect("1/3 Connectivity")
    terminal.send("\n")
    terminal.expect("3/3 Review and install")
    terminal.send("\n")
    terminal.expect("Downloading verified image")
    terminal.expect("Press Ctrl+C to cancel")
    terminal.send("\x03")
    terminal.expect("Installation cancelled")
    terminal.expect("Press Enter to return.")
    if os.waitpid(terminal.pid, os.WNOHANG)[0] != 0:
        raise AssertionError("cancellation result was not left visible for acknowledgement")
    if not (termios.tcgetattr(terminal.fd)[3] & termios.ECHO):
        raise AssertionError("terminal input mode was not restored after Ctrl+C")
    terminal.send("\n")
    terminal.expect("Welcome")
    down(terminal, 1); time.sleep(0.1); terminal.send("\n")
    terminal.exit(expected_status=130)
    if child_pid_file.exists():
        child_pid = int(child_pid_file.read_text().strip())
        deadline = time.monotonic() + 2
        while time.monotonic() < deadline:
            try:
                state = Path(f"/proc/{child_pid}/stat").read_text().split()[2]
            except FileNotFoundError:
                break
            if state == "Z":
                break
            time.sleep(0.02)
        else:
            raise AssertionError("acquisition cancellation left a live child process")
    if log.read_text().count("acquire:") != 1:
        raise AssertionError("cancelled acquisition was unexpectedly repeated")

with tempfile.TemporaryDirectory(prefix="chetor-tui-pty-") as temp:
    test_dispatch(temp)
    test_direct_failure_visible(temp)
    test_three_screen_install(temp)
    test_proxy_install(temp)
    test_wizard_back_cancel(temp)
    test_runtime_failure(temp)
    test_acquisition_cancel_result_persists(temp)
print("installer TUI PTY checks passed")
