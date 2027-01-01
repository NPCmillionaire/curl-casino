#!/usr/bin/env python3
"""Plays the curl script in a real terminal.

    cargo build -p server && python3 server/tests/play_tty.py sh [test ...]
"""
import concurrent.futures, contextlib, fcntl, os, pathlib, re, shutil, signal, socket
import sqlite3, stat, struct, subprocess, sys, tempfile, termios, threading, time

ROOT = pathlib.Path(__file__).resolve().parents[2]
SERVER = ROOT / "target/debug/server"
SHELL = sys.argv[1] if len(sys.argv) > 1 else "sh"
READY = re.compile(rb"bet \d+ >")


def own_terminal():
    """Runs in the child: take the terminal on stdin, with Ctrl-C working even
    if these tests were started as a background job."""
    signal.signal(signal.SIGINT, signal.SIG_DFL)
    fcntl.ioctl(0, termios.TIOCSCTTY, 0)


def settings(fd):
    """Terminal settings, without the "input pending" note macOS keeps there."""
    s = termios.tcgetattr(fd)
    s[3] &= ~getattr(termios, "PENDIN", 0x20000000 if sys.platform == "darwin" else 0)
    return s


def free_port():
    with socket.socket() as s:
        s.bind(("127.0.0.1", 0))
        return s.getsockname()[1]


class Casino:
    def __init__(self, public_port=None):
        self.dir = pathlib.Path(tempfile.mkdtemp(prefix="casino-"))
        self.home = self.dir / "home"
        self.home.mkdir()
        self.token_file = self.home / ".config/curl-casino/token"
        self.port = free_port()
        self.url = f"http://127.0.0.1:{public_port or self.port}"
        env = dict(os.environ, CASINO_ADDR=f"127.0.0.1:{self.port}",
                   CASINO_DB=str(self.dir / "casino.db"), CASINO_URL=self.url,
                   CASINO_CRASH_BETTING_SECS="1", CASINO_CRASH_PAUSE_SECS="1")
        self.proc = subprocess.Popen([SERVER], env=env, stdout=subprocess.DEVNULL)
        for _ in range(100):
            with contextlib.suppress(OSError):
                socket.create_connection(("127.0.0.1", self.port)).close()
                return
            time.sleep(0.05)
        raise RuntimeError("server did not start")

    def sql(self, query, *args):
        with contextlib.closing(sqlite3.connect(self.dir / "casino.db", timeout=5)) as db:
            rows = db.execute(query, args).fetchall()
            db.commit()
            return rows

    def rounds(self):
        return self.sql("SELECT count(*) FROM rounds")[0][0]

    def balance(self):
        return self.sql("SELECT balance FROM accounts ORDER BY last_seen DESC, id DESC")[0][0]

    def __enter__(self):
        return self

    def __exit__(self, *_):
        self.proc.kill()
        self.proc.wait()
        shutil.rmtree(self.dir, ignore_errors=True)


class Terminal:
    """`curl URL/path | SHELL` in a 40x24 terminal."""

    def __init__(self, casino, path, **env):
        self.master, self.slave = os.openpty()
        fcntl.ioctl(self.slave, termios.TIOCSWINSZ, struct.pack("HHHH", 24, 40, 0, 0))
        self.before = settings(self.slave)
        full = dict(os.environ, HOME=str(casino.home), TERM="xterm-256color", LC_ALL="en_US.UTF-8")
        full.pop("NO_COLOR", None)
        full.update(env)
        # The outer shell stays, as a real one would, and reports the exit code.
        self.proc = subprocess.Popen(
            ["sh", "-c", f"trap : INT; curl -fsSL {casino.url}{path} | {SHELL}\n"
                         "printf 'exit=%s.' $?; exec sleep 60"],
            stdin=self.slave, stdout=self.slave, stderr=self.slave, env=full,
            start_new_session=True,
            preexec_fn=own_terminal)
        self.out, self.seen = b"", 0
        threading.Thread(target=self._read, daemon=True).start()

    def _read(self):
        with contextlib.suppress(OSError):
            while data := os.read(self.master, 65536):
                self.out += data

    def send(self, keys):
        os.write(self.master, keys.encode())

    def expect(self, want, timeout=15):
        """Waits for text after the last match and returns everything up to it."""
        pattern = want if isinstance(want, re.Pattern) else re.compile(re.escape(want.encode()))
        end = time.time() + timeout
        while time.time() < end:
            if m := pattern.search(self.out, self.seen):
                text = self.out[self.seen:m.end()]
                self.seen = m.end()
                return text.decode()
            time.sleep(0.01)
        raise AssertionError(f"never saw {want!r} in {self.out[self.seen:]!r}")

    def ready(self):
        return self.expect(READY)

    def wait(self):
        """The exit code. Checks that the terminal was put back as it was."""
        code = int(re.search(r"exit=(\d+)", self.expect(re.compile(rb"exit=\d+\.")))[1])
        assert settings(self.slave) == self.before
        self.proc.kill()
        self.proc.wait()
        return code

    def quit(self, answer="n"):
        self.send("q")
        self.expect("[y/N]")
        self.send(answer)
        assert self.wait() == 0


class CutProxy:
    """Passes connections through, cutting the first `cuts` responses from `path`."""

    def __init__(self, cuts, after_frame, path=b"/v1/play/"):
        self.path = path
        self.listener = socket.create_server(("127.0.0.1", 0))
        self.port = self.listener.getsockname()[1]
        self.target, self.cuts, self.after_frame = None, cuts, after_frame
        threading.Thread(target=self._accept, daemon=True).start()

    def _accept(self):
        while True:
            client, _ = self.listener.accept()
            threading.Thread(target=self._serve, args=(client,), daemon=True).start()

    def _serve(self, client):
        with client, socket.create_connection(("127.0.0.1", self.target)) as server:
            request = b""
            while b"\r\n\r\n" not in request:
                request += client.recv(65536)
            head, body = request.split(b"\r\n\r\n", 1)
            m = re.search(rb"content-length: (\d+)", head, re.I)
            while m and len(body) < int(m[1]):
                body += client.recv(65536)
            server.sendall(head + b"\r\n\r\n" + body)
            cut = self.path in head and self.cuts > 0
            self.cuts -= cut
            seen = b""
            while data := server.recv(65536):
                seen += data
                if cut and not self.after_frame:
                    return
                client.sendall(data)
                if cut and seen.count(b"\x1b[K\n") >= 8:
                    return


def fake_curl(casino, last_line):
    """Puts a `curl` first in PATH that logs its arguments."""
    folder, log = casino.dir / "bin", casino.dir / "curl.log"
    folder.mkdir()
    script = folder / "curl"
    script.write_text(f'#!/bin/sh\nprintf "%s\\n" "$*" >>"{log}"\n{last_line}\n')
    script.chmod(0o755)
    log.touch()
    return f"{folder}:{os.environ['PATH']}", log


def test_play_and_quit():
    with Casino() as c:
        t = Terminal(c, "/slots")
        t.ready()
        t.expect("1000 chips")
        t.send(" ")
        t.expect("round 1 ")
        t.ready()
        t.quit()
        assert list(c.home.iterdir()) == []


def test_every_game_from_the_menu():
    with Casino() as c:
        t = Terminal(c, "/play")
        t.expect("[q]uit")
        rounds = 0
        for menu, keys in [("1", " "), ("2", "ht"), ("3", "uso"), ("4", "pbt")]:
            t.send(menu)
            t.ready()
            for key in keys:
                rounds += 1
                t.send(key)
                t.expect(f"round {rounds} ")
                t.ready()
            t.send("m")
            t.expect("[q]uit")
        t.quit()
        picks = [p for p, in c.sql("SELECT pick FROM rounds ORDER BY id")]
        assert picks == ["", "heads", "tails", "under", "seven", "over", "player", "banker", "tie"], picks


def test_switching_slot_machines():
    with Casino() as c:
        t = Terminal(c, "/slots")
        t.expect("[3] fortune")
        t.ready()
        for n, (key, name) in enumerate([("2", "buffalo"), ("3", "fortune"), ("1", "slots")], 1):
            t.send(key)
            t.expect(f"CURL CASINO  {name}")
            t.ready()
            t.send(" ")
            t.expect(f"round {n} ")
            t.ready()
        t.quit()
        assert [r[0] for r in c.sql("SELECT game FROM rounds ORDER BY id")] == [
            "buffalo", "fortune", "slots"]


def test_space_repeats_and_bet_changes():
    with Casino() as c:
        t = Terminal(c, "/coinflip")
        t.ready()
        t.send(" ")  # nothing to repeat yet
        t.expect("Pick")
        t.send("+")
        t.expect("bet 50 >")
        t.send("t")
        t.expect("round 1 ")
        t.ready()
        t.send("---")
        t.expect("bet 10 >")
        t.send(" ")
        t.expect("round 2 ")
        t.ready()
        t.quit()
        rows = c.sql("SELECT pick, bet FROM rounds ORDER BY id")
        assert rows == [("tails", 50), ("tails", 10)], rows


def test_save_login():
    with Casino() as c:
        t = Terminal(c, "/slots")
        t.ready()
        t.send(" ")
        t.expect("round 1 ")
        t.ready()
        t.quit("y")
        assert stat.S_IMODE(c.token_file.stat().st_mode) == 0o600
        t = Terminal(c, "/dice")
        t.ready()
        t.expect(f"{c.balance()} chips")
        t.send("q")
        assert t.wait() == 0
        assert b"[y/N]" not in t.out
        assert c.sql("SELECT count(*) FROM accounts") == [(1,)]


def test_held_space():
    with Casino() as c:
        t = Terminal(c, "/slots")
        t.ready()
        t.send(" ")
        t.expect("bet 25")
        t.send(" " * 20)
        t.expect("round 1 ")
        t.ready()
        time.sleep(0.5)
        t.quit()
        assert c.rounds() == 1, c.rounds()


def test_dropped_connection():
    proxy = CutProxy(cuts=1, after_frame=True)
    with Casino(proxy.port) as c:
        proxy.target = c.port
        t = Terminal(c, "/coinflip")
        t.ready()
        t.send("h")
        t.expect("round 1 ")
        t.ready()
        t.quit()
        assert proxy.cuts == 0 and c.rounds() == 1


def test_lost_twice_finishes_the_same_bet():
    proxy = CutProxy(cuts=2, after_frame=False)
    with Casino(proxy.port) as c:
        proxy.target = c.port
        t = Terminal(c, "/coinflip")
        t.ready()
        t.send("h")
        t.expect("Connection lost")
        t.send("t")
        t.expect("on heads")
        t.expect("round 1 ")
        t.ready()
        t.quit()
        assert c.rounds() == 1


def test_bad_token():
    for content in ["zzz\n", "0" * 64 + "\n"]:
        with Casino() as c:
            c.token_file.parent.mkdir(parents=True)
            c.token_file.write_text(content)
            t = Terminal(c, "/slots")
            t.ready()
            t.expect("Saved login didn't work")
            t.send("q")
            assert t.wait() == 0
            assert c.token_file.read_text() == content


def test_server_down_makes_no_guest():
    with Casino() as c:
        path, _ = fake_curl(c, 'case "$*" in *v1*) exit 7;; esac\nexec ' + shutil.which("curl") + ' "$@"')
        t = Terminal(c, "/slots", PATH=path)
        t.expect("Can't reach the casino")
        assert t.wait() != 0


def test_too_poor():
    with Casino() as c:
        t = Terminal(c, "/slots")
        t.ready()
        c.sql("UPDATE accounts SET balance = 20")
        t.send(" ")
        t.expect("Not enough chips. You have 20.")
        t.ready()
        assert c.rounds() == 0
        t.send("r")
        t.expect("Refills are for under 10 chips.")
        c.sql("UPDATE accounts SET balance = 0")
        t.send("r")
        t.expect("1000 chips")
        t.quit()


def test_refill_hides_proxy_errors():
    with Casino() as c:
        path, _ = fake_curl(c, 'case "$*" in *refill*) printf "<html>\\n502"; exit;; esac\nexec ' + shutil.which("curl") + ' "$@"')
        t = Terminal(c, "/slots", PATH=path)
        t.ready()
        t.send("r")
        assert "<html>" not in t.expect("The casino had a problem.")
        t.quit()


def test_ctrl_c():
    with Casino() as c:
        for during_animation in [True, False]:
            t = Terminal(c, "/slots")
            t.ready()
            if during_animation:
                t.send(" ")
                t.expect("bet 25")
            t.send("\x03")
            t.expect("\x1b[?25h")
            t.expect("\x1b[?1049l")
            assert t.wait() == 130


def test_ctrl_c_just_before_a_key_wait():
    # Only the script gets the signal, as if its `dd` had not started yet.
    with Casino() as c:
        t = Terminal(c, "/slots")
        t.ready()
        time.sleep(0.3)
        group = subprocess.run(["ps", "-axo", "pid,pgid,comm"], capture_output=True, text=True).stdout
        pids = [int(p) for p, g, name in (line.split(None, 2) for line in group.splitlines()[1:])
                if g == str(t.proc.pid) and os.path.basename(name) == SHELL and int(p) != t.proc.pid]
        os.kill(min(pids), signal.SIGINT)
        t.expect("\x1b[?1049l", timeout=5)
        assert t.wait() == 130


def test_hang_up():
    with Casino() as c:
        t = Terminal(c, "/crash")
        t.expect("Bet to start a round")
        url = c.url
        os.close(t.slave)
        t.proc.kill()  # the session leader goes, as when a window is closed
        t.proc.wait()
        for _ in range(50):
            running = subprocess.run(["ps", "-axo", "command"], capture_output=True, text=True).stdout
            if url not in running:
                return
            time.sleep(0.1)
        raise AssertionError("still running after the terminal closed")


def test_cut_off_download():
    with Casino() as c:
        script = subprocess.check_output(["curl", "-fsSL", c.url + "/play"])
        body = script.rstrip(b"\n").rsplit(b"\n", 1)[0] + b"\n"
        path, log = fake_curl(c, "exit 7")
        for i in range(1, 21):
            subprocess.run([SHELL], input=body[:len(body) * i // 20], capture_output=True,
                           env=dict(os.environ, PATH=path), timeout=10)
        assert log.read_text() == ""


def test_no_token_in_ps():
    with Casino() as c:
        path, log = fake_curl(c, f'exec {shutil.which("curl")} "$@"')
        t = Terminal(c, "/slots", PATH=path)
        t.ready()
        t.send(" ")
        t.expect("round 1 ")
        t.ready()
        t.quit("y")
        text, token = log.read_text(), c.token_file.read_text().strip()
        assert "/v1/play/slots" in text and len(token) == 64
        assert token not in text


def crash_bet(t):
    t.send("b")
    t.expect("In for 25.")


def test_crash_bet_and_cash_out():
    with Casino() as c:
        t = Terminal(c, "/play")
        t.expect("[q]uit")
        t.send("5")
        t.expect("Bet to start a round")
        for _ in range(20):
            crash_bet(t)
            t.expect("Climbing in 1")
            t.expect(re.compile(rb"1\.\d\dx"))
            t.send(" ")
            if "Out at" in t.expect(re.compile(rb"Out at|Too late")):
                break
            t.expect("Bet to start a round")
        t.expect("You have")
        t.quit()
        bet, payout = c.sql("SELECT bet, payout FROM crash_bets ORDER BY id DESC LIMIT 1")[0]
        assert bet == 25 and payout >= 25


def test_crash_automatic_cash_out():
    with Casino() as c:
        t = Terminal(c, "/crash")
        t.ready()
        t.send("aa")
        t.expect("auto 1.5x >")
        t.expect("auto 2x >")
        crash_bet(t)
        t.expect("auto 2x")
        t.send("aaaa")
        t.ready()
        t.quit()
        assert c.sql("SELECT auto FROM crash_bets") == [(200,)]


def test_crash_drawing_stops():
    for key, leaves in [("m", False), ("q", True), ("\x03", True)]:
        with Casino() as c:
            t = Terminal(c, "/crash")
            t.ready()
            crash_bet(t)
            t.expect("Climbing in 1")
            t.send(key)
            t.expect("[y/N]" if key == "q" else "exit=130." if leaves else "[q]uit")
            time.sleep(0.3)
            size = len(t.out)
            time.sleep(1.5)  # the climb starts in this time
            assert len(t.out) == size, t.out[size:]
            running = subprocess.run(["ps", "-axo", "command"], capture_output=True, text=True).stdout
            assert f"{c.url}/v1/crash/watch" not in running
            t.proc.kill()


def test_crash_stream_reconnects():
    proxy = CutProxy(cuts=1, after_frame=True, path=b"/v1/crash/watch")
    with Casino(proxy.port) as c:
        proxy.target = c.port
        t = Terminal(c, "/crash")
        t.expect("Bet to start a round")
        t.expect("Reconnecting")
        t.expect("Bet to start a round")
        crash_bet(t)
        t.expect("Climbing in 1")
        t.quit()


def test_crash_lost_bet_reply_charges_once():
    proxy = CutProxy(cuts=1, after_frame=False, path=b"/v1/crash/bet")
    with Casino(proxy.port) as c:
        proxy.target = c.port
        t = Terminal(c, "/crash")
        t.ready()
        crash_bet(t)
        t.quit()
        assert proxy.cuts == 0
        assert c.sql("SELECT count(*) FROM crash_bets") == [(1,)]


def test_crash_held_keys():
    with Casino() as c:
        t = Terminal(c, "/crash")
        t.ready()
        t.send("b" * 20)
        t.expect("In for 25.")
        time.sleep(0.3)
        assert c.sql("SELECT count(*) FROM crash_bets") == [(1,)]
        t.send("x")
        assert b"already in" not in t.out
        t.quit()


def test_plain_styles():
    with Casino() as c:
        t = Terminal(c, "/slots", LC_ALL="C")
        t.ready()
        t.send(" ")
        t.expect("round 1 ")
        t.ready()
        t.quit()
        assert t.out.isascii()
        t = Terminal(c, "/crash", LC_ALL="C")
        t.expect("Bet to start a round")
        t.quit()
        assert t.out.isascii()
        t = Terminal(c, "/slots", NO_COLOR="1")
        t.ready()
        t.send(" ")
        t.expect("round 2 ")
        t.ready()
        t.quit()
        assert "┌" in t.out.decode() and not re.search(rb"\x1b\[[\d;]*m", t.out)


def test_no_terminal():
    with Casino() as c:
        script = subprocess.check_output(["curl", "-fsSL", c.url + "/play"])
        r = subprocess.run([SHELL], input=script, capture_output=True, start_new_session=True, timeout=10)
        assert r.returncode != 0 and b"terminal" in r.stderr, r


def main():
    tests = {n[5:]: f for n, f in globals().items() if n.startswith("test_")}
    names = sys.argv[2:] or list(tests)
    failed = 0
    with concurrent.futures.ThreadPoolExecutor(4) as pool:
        runs = {n: pool.submit(tests[n]) for n in names}
        for name, run in runs.items():
            error = run.exception()
            failed += error is not None
            print(f"{SHELL}: {'FAIL' if error else 'ok  '} {name}" + (f": {error!r}" if error else ""))
    sys.exit(failed > 0)


main()
