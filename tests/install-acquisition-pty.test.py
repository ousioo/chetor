#!/usr/bin/env python3
import os
import pathlib
import pty
import select
import signal
import tempfile
import termios
import time

repo = pathlib.Path(__file__).resolve().parents[1]
with tempfile.TemporaryDirectory() as temporary:
    root = pathlib.Path(temporary)
    bindir = root / "bin"
    bindir.mkdir()
    marker = root / "started"
    podman = bindir / "podman"
    podman.write_text(
        "#!/usr/bin/env bash\n"
        f"echo $$ > {marker}\n"
        "printf 'Copying blob sha256:fixture 1.2 MiB / 4.0 MiB\\n' >&2\n"
        "sleep 30\n"
    )
    podman.chmod(0o755)
    pid, fd = pty.fork()
    if pid == 0:
        os.environ["PATH"] = f"{bindir}:{os.environ['PATH']}"
        os.execlp(
            "bash",
            "bash",
            "-c",
            f"source {repo / 'install.sh'}; TUI_TTY_DEVICE=/dev/tty; TUI_INTERACTIVE=yes; "
            "TUI_PROXY=direct; TUI_STTY_STATE=$(stty -g </dev/tty); stty -echo </dev/tty; TUI_RAW_ACTIVE=yes; "
            "trap 'tui_signal 130' INT; trap 'tui_restore_terminal' EXIT; "
            "tui_acquisition_begin; acquire_retry direct podman pull fixture; result=$?; "
            "tui_acquisition_end; exit $result",
        )
    output = bytearray()
    deadline = time.monotonic() + 8
    while time.monotonic() < deadline and not marker.exists():
        ready, _, _ = select.select([fd], [], [], 0.1)
        if ready:
            try:
                output.extend(os.read(fd, 4096))
            except OSError:
                break
    assert marker.exists(), "fake Podman acquisition never started"
    assert termios.tcgetattr(fd)[3] & termios.ECHO, "acquisition area did not restore terminal input mode"
    ready, _, _ = select.select([fd], [], [], 1)
    if ready:
        output.extend(os.read(fd, 4096))
    assert b"1.2 MiB / 4.0 MiB" in output, output.decode(errors="replace")
    assert b"Downloading verified image" in output, output.decode(errors="replace")
    assert b"Press Ctrl+C to cancel" in output, output.decode(errors="replace")
    assert b"move   Enter select" not in output, output.decode(errors="replace")
    assert b"RUNNING" not in output, output.decode(errors="replace")
    os.write(fd, b"\x03")
    deadline = time.monotonic() + 8
    status = None
    while time.monotonic() < deadline:
        waited, status = os.waitpid(pid, os.WNOHANG)
        if waited:
            break
        ready, _, _ = select.select([fd], [], [], 0.1)
        if ready:
            try:
                output.extend(os.read(fd, 4096))
            except OSError:
                pass
    else:
        os.kill(pid, signal.SIGKILL)
        os.waitpid(pid, 0)
        raise AssertionError("Ctrl+C did not cancel acquisition")
    assert os.WIFSIGNALED(status) or os.WEXITSTATUS(status) in (130, 143), status
    assert termios.tcgetattr(fd)[3] & termios.ECHO, "terminal echo was not restored after cancellation"
    podman_pid = int(marker.read_text())
    try:
        os.kill(podman_pid, 0)
    except ProcessLookupError:
        pass
    else:
        # A zombie is already terminated and cannot perform acquisition.
        state = pathlib.Path(f"/proc/{podman_pid}/stat")
        assert state.exists() and state.read_text().split()[2] == "Z"
print("acquisition PTY progress and cancellation checks passed")
