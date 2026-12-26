# /// script
# requires-python = ">=3.11"
# dependencies = ["pillow", "openvr", "numpy", "psutil"]
# ///
"""Uses the VR program like a person, in a private SteamVR without a headset.

Two fake controllers (vr/fake-hands) talk and correct with the panel on the wrist, pull the keyboard
out of them, type with the laser and with the hand, swipe, turn, resize and dictate. The settings, the service and the typed text are
the test's own, and SteamVR's own settings are not touched.

    cargo build --release -p smalltalkai-vr -p smalltalkai-fake-hands
    uv run scripts/vr-test.py [--menu] [--hold SECONDS] [--shots FOLDER]
"""
import ctypes
import argparse, json, math, os, shutil, socket, subprocess, sys, tempfile, threading, time
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
BUILT = ROOT / "target/release"
EXE = ".exe" if os.name == "nt" else ""
parser = argparse.ArgumentParser()
parser.add_argument("--hold", type=float, default=0, help="keep the keyboard open for this long")
parser.add_argument("--shots", type=Path, help="save what the headset would show here")
parser.add_argument("--game", type=lambda line: line.split("|"), help="a VR game to show it in: PROGRAM|OPTION|OPTION")
parser.add_argument("--program", type=Path, default=BUILT, help="the folder of the VR program, such as a package")
parser.add_argument("--menu", action="store_true", help="only try the page in SteamVR's own menu")
options = parser.parse_args()
FOLDER = Path(tempfile.mkdtemp(prefix="smalltalkai-vr-"))
started = time.time()


sys.stdout.reconfigure(encoding="utf-8")


def say(*words):
    print(f"{time.time() - started:5.1f}", *words, flush=True)


# --- A private SteamVR ---------------------------------------------------------------------------
def steamvr_folder():
    base = Path(os.environ["LOCALAPPDATA"]) if os.name == "nt" else Path.home() / ".config"
    text = (base / "openvr/openvrpaths.vrpath").read_text("utf-8-sig")
    return next(p for p in json.loads(text)["runtime"] if Path(p).is_dir())


def private_steamvr():
    driver = FOLDER / "fakehands"
    (driver / "bin/win64").mkdir(parents=True)
    shutil.copy(BUILT / "driver_fakehands.dll", driver / "bin/win64/driver_fakehands.dll")
    (driver / "driver.vrdrivermanifest").write_text(json.dumps({
        "alwaysActivate": True, "name": "fakehands", "directory": "", "resourceOnly": False,
        "hmd_presence": []}))
    (FOLDER / "cfg").mkdir()
    (FOLDER / "log").mkdir()
    (FOLDER / "cfg/steamvr.vrsettings").write_text(json.dumps({
        "steamvr": {"forcedDriver": "null", "activateMultipleDrivers": True,
                    "enableHomeApp": False, "showMirrorView": False, "requireHmd": False,
                    "startMonitorFromAppLaunch": False, "startDashboardFromAppLaunch": False},
        "driver_null": {"enable": True, "windowWidth": 1280, "windowHeight": 720,
                        "renderWidth": 1280, "renderHeight": 1440, "displayFrequency": 90.0},
        # The headset never moves, which looks like nobody is wearing it.
        "power": {"turnOffScreensTimeout": 86400.0, "pauseCompositorOnStandby": False},
        "dashboard": {"enableDashboard": options.menu},
        "driver_fakehands": {"enable": True}}))
    paths = FOLDER / "paths.vrpath"
    paths.write_text(json.dumps({
        "config": [str(FOLDER / "cfg")], "external_drivers": [str(driver)], "jsonid": "vrpathreg",
        "log": [str(FOLDER / "log")], "runtime": [steamvr_folder()], "version": 1}))
    os.environ["VR_PATHREG_OVERRIDE"] = str(paths)


# --- A pretend background service ----------------------------------------------------------------
class Service:
    """Answers like the real one: dictation always hears what `hears` says."""

    hears = "Hello from my voice."

    def __init__(self):
        self.events, self.caption, self.count = [], ("", "", False), 1
        self.lock = threading.Condition()
        self.server = socket.create_server(("127.0.0.1", 0))
        self.address = "127.0.0.1:%d" % self.server.getsockname()[1]
        self.requests = []
        threading.Thread(target=self.accept, daemon=True).start()

    def write_state(self, path):
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(json.dumps({"protocol": protocol(), "pid": os.getpid(),
                                    "address": self.address, "started_unix_ms": 1}))

    def accept(self):
        while True:
            client, _ = self.server.accept()
            threading.Thread(target=self.serve, args=(client,), daemon=True).start()

    def show(self, settled, unsure="", on=True):
        with self.lock:
            self.caption, self.count = (settled, unsure, on), self.count + 1
            self.lock.notify_all()

    def event(self, kind, session, text):
        self.events.append({"seq": len(self.events) + 1, "kind": kind, "session_id": session,
                            "level": "info", "text": text, "values": {}})

    def answer(self, command):
        name = command["name"]
        values, events = {}, []
        self.requests.append(name)
        if name == "captions":
            with self.lock:
                self.lock.wait_for(lambda: self.count != command["after"],
                                   min(command["wait_ms"] / 1000, 4))
                settled, unsure, on = self.caption
                values = {"count": str(self.count), "on": str(on).lower(), "settled": settled,
                          "unsure": unsure}
        elif name == "poll_events":
            if command["wait_ms"]:
                time.sleep(0.03)
            events = [e for e in self.events if e["seq"] > command["after_seq"]]
            values = {"latest_seq": str(len(self.events))}
        elif name == "stop_recording":
            self.event("transcript", command["session_id"], self.hears)
        elif name == "last_delivery":
            values = {"text": "Said before."}
        elif name == "recording_preview_waveform":
            values = {"waveform": "▂▃▅▇▆█▅▃▄▂"}
        return {"ok": True, "message": "", "values": values, "events": events}

    def serve(self, client):
        lines = client.makefile("rwb")
        try:
            for line in lines:
                message = json.loads(line)
                if "token" in message:
                    reply = {"type": "hello_ack", "protocol": protocol(), "service_pid": os.getpid()}
                else:
                    reply = {"type": "response", "request_id": message["request_id"],
                             "response": self.answer(message["command"])}
                lines.write(json.dumps(reply).encode() + b"\n")
                lines.flush()
        except OSError:
            pass


def protocol():
    text = (ROOT / "src/common/shell_protocol.rs").read_text("utf-8")
    return int(text.split("SHELL_PROTOCOL_VERSION: u32 = ")[1].split(";")[0])


private_steamvr()
import numpy as np  # noqa: E402
import openvr  # noqa: E402
import psutil  # noqa: E402

TYPED = FOLDER / "typed.txt"
TYPED.write_text("")
FRONT = TYPED.with_suffix(".front")  # the program in front, as the VR program should see it
CONFIG = FOLDER / "home/config.json"
service = Service()
failures = []


def check(good, what):
    say("PASS" if good else "FAIL", what)
    if not good:
        failures.append(what)


def wait(until, seconds=3.0):
    end = time.time() + seconds
    while time.time() < end:
        value = until()
        if len(value) if hasattr(value, "__len__") else value:
            return value
        time.sleep(0.004)
    return until()


def steady(until, seconds=3.0, still=0.1):
    """Waits for something that then stays so. SteamVR tells what was true a few frames ago."""
    end = time.time() + seconds
    since = None
    while time.time() < end:
        since = (since or time.time()) if until() else None
        if since and time.time() - since >= still:
            return True
        time.sleep(0.004)
    return False


def in_settings():
    """What is saved about VR. Windows refuses to read while the program replaces the file."""
    for _ in range(50):
        try:
            return json.loads(CONFIG.read_text("utf-8"))["vr"]
        except (PermissionError, FileNotFoundError):
            time.sleep(0.01)
    raise TimeoutError("the settings cannot be read")


# --- Hands ---------------------------------------------------------------------------------------
def matrix(m):
    return np.vstack([np.array([[m.m[r][c] for c in range(4)] for r in range(3)]), [0, 0, 0, 1]])


def looking(at, way, up=(0, 1, 0)):
    """A pose at a place whose -Z looks along `way`."""
    z = -np.array(way, float) / np.linalg.norm(way)
    x = np.cross(up, z)
    x /= np.linalg.norm(x)
    pose = np.eye(4)
    pose[:3, 0], pose[:3, 1], pose[:3, 2], pose[:3, 3] = x, np.cross(z, x), z, at
    return pose


def quaternion(m):
    """The eigenvector of a rotation, which also holds for half turns."""
    (a, b, c), (d, e, f), (g, h, i) = m[:3, :3]
    parts = np.array([[a - e - i, b + d, c + g, h - f], [b + d, e - a - i, f + h, c - g],
                      [c + g, f + h, i - a - e, d - b], [h - f, c - g, d - b, a + e + i]]) / 3
    x, y, z, w = np.linalg.eigh(parts)[1][:, -1]
    return w, x, y, z


class Hands:
    def __init__(self, vr):
        self.vr, self.buzzes = vr, []
        self.socket = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
        self.socket.bind(("127.0.0.1", 0))
        self.tip, self.last, self.grips = {}, {}, {}
        self.raw = np.linalg.inv(matrix(vr.getRawZeroPoseToStandingAbsoluteTrackingPose()))
        threading.Thread(target=self.listen, daemon=True).start()

    def listen(self):
        while True:
            try:
                self.buzzes.append(self.socket.recv(200).decode())
            except OSError:
                time.sleep(0.05)

    def grip(self, side, pose, trigger=0.0, stick=(0, 0)):
        """Puts the controller itself at a pose in the room."""
        self.last[side] = pose
        raw = self.raw @ pose
        line = " ".join(f"{v:.6f}" for v in (*raw[:3, 3], *quaternion(raw), trigger, *stick,
                                                   self.grips.get(side, 0.0)))
        self.socket.sendto(f"{side} {line}".encode(), ("127.0.0.1", 27815))

    def point(self, side, tip, trigger=0.0, stick=(0, 0)):
        """Puts the point the laser comes from at a pose in the room."""
        self.grip(side, tip @ np.linalg.inv(self.tip[side]), trigger, stick)

    def find_tips(self):
        models = openvr.IVRRenderModels()
        for side in ("left", "right"):
            state = openvr.VRControllerState_t()
            mode = openvr.RenderModel_ControllerMode_State_t()
            name = f"oculus_quest2_controller_{side}"
            found = wait(lambda: tip_of(models, name, state, mode), 10)
            self.tip[side] = found if found is not None else np.eye(4)
            say("tip", side, np.round(self.tip[side][:3, 3], 3), "found" if found is not None else "?")


def tip_of(models, name, state, mode):
    try:
        answer = models.getComponentState(name, "tip", state, mode)
        answer = answer[1] if isinstance(answer, tuple) else answer
        m = matrix(answer.mTrackingToComponentLocal)
        return m if abs(np.linalg.det(m[:3, :3])) > 0.5 else None
    except Exception:  # noqa: BLE001  not loaded yet
        return None


# --- Panels --------------------------------------------------------------------------------------
class Panel:
    def __init__(self, key, size):
        self.overlays, self.size = openvr.IVROverlay(), size
        self.handle = wait(lambda: self.find(key), 10)

    def find(self, key):
        try:
            return self.overlays.findOverlay(key)
        except openvr.error_code.OverlayError:
            return None

    def shown(self):
        return self.overlays.isOverlayVisible(self.handle)

    def pose(self):
        answer = self.overlays.getOverlayTransformAbsolute(self.handle)
        return matrix(answer[-1] if isinstance(answer, tuple) else answer)

    def meters(self):
        return self.overlays.getOverlayWidthInMeters(self.handle)

    def place(self, pixel, front=0.0, pose=None):
        """Where a pixel is in the room, some meters in front of the panel."""
        scale = self.meters() / self.size[0]
        x = (pixel[0] - self.size[0] / 2) * scale
        y = (self.size[1] / 2 - pixel[1]) * scale
        bend = self.overlays.getOverlayCurvature(self.handle) * 2 * math.pi / self.meters()
        turn = x * bend
        z = (1 - math.cos(turn)) / bend if bend else 0
        x = math.sin(turn) / bend if bend else x
        there = [x - front * math.sin(turn), y, z + front * math.cos(turn), 1]
        return ((self.pose() if pose is None else pose) @ there)[:3]

    def told(self, pixel, eyes):
        """The pixel that SteamVR's own laser meets, when it goes from the eyes to this one."""
        way = self.place(pixel) - eyes
        ray = openvr.VROverlayIntersectionParams_t()
        ray.vSource.v[:], ray.vDirection.v[:] = eyes.tolist(), (way / np.linalg.norm(way)).tolist()
        ray.eOrigin = openvr.TrackingUniverseStanding
        answer = self.overlays.computeOverlayIntersection(self.handle, ray)
        met, spot = answer if isinstance(answer, tuple) else (True, answer)
        if not met:
            return np.array([np.inf, np.inf])
        return np.array([spot.vUVs.v[0] * self.size[0], (1 - spot.vUVs.v[1]) * self.size[1]])


class Small(Panel):
    """The panel on the wrist and in SteamVR's menu, as SteamVR itself says where it is."""

    def __init__(self, key):
        super().__init__(key, (760, 178))

    def high(self):
        return round(self.overlays.getOverlayMouseScale(self.handle).v[1])

    def place(self, pixel, front=0.0, pose=None):
        at = openvr.HmdVector2_t(pixel[0], self.high() - pixel[1])
        there = matrix(self.overlays.getTransformForOverlayCoordinates(
            self.handle, openvr.TrackingUniverseStanding, at))
        return (there @ [0, 0, front, 1])[:3]


# The first row, the row for placing, and where the rows for correcting and for subtitles begin.
TALK, REPEAT, SUBTITLES, KEYBOARD, MORE = [(x, 89) for x in (140, 320, 440, 560, 680)]
LEFT, RIGHT, FLOAT, OFF, RESET, LOCK = [(80 + 120 * at, 214) for at in range(6)]
TURN, EASE = [(lambda part, x=x: (x + 304 * part, 330)) for x in (48, 408)]  # where the sliders are
DELETE, ENTER, UNDO, PASTE, COPY, ALL = [(80 + 120 * at, 292) for at in range(6)]
CHAT = (277, 292)  # where a game has one, and there are seven buttons
SEND = (236, 292)  # in the chat, with five
LARGER = (415, 404)
UNIT, MARGIN = 156, 20
WIDE, HIGH = 13 * UNIT + 2 * MARGIN, 952
ROWS = {"qwertyuiop": (384, 1.5), "asdfghjkl": (496, 2), "zxcvbnm": (608, 3)}


def key(name):
    """The middle of a key at the normal width, in pixels."""
    for row, (y, left) in ROWS.items():
        if len(name) == 1 and name in row:
            return MARGIN + (left + row.index(name) + 0.5) * UNIT, y + 56
    at = {"target": (1.25, 60), "close": (12.5, 60), "talk": (1.25, 148), "repeat": (3, 148), "emoji": (5, 148),
          "search": (1.5, 240), "found": (4.03, 148),
          "bar3": (8.21, 148), "more": (12.5, 148), "enter": (12, 552), "ctrl": (0.75, 776),
          "win": (2.125, 776), "space": (7, 776), "smaller": (0.55, 892), "larger": (1.65, 892),
          "narrower": (2.75, 892), "wider": (3.85, 892), "move": (6.5, 892), "flatter": (9.15, 892), "bent": (10.25, 892), "fainter": (11.35, 892),
          "clearer": (12.45, 892)}[name]
    return MARGIN + at[0] * UNIT, at[1]


def typed():
    lines = TYPED.read_text("utf-8").splitlines()
    text = ""
    for line in lines:
        kind, rest = line.split(" ", 1)
        if kind == "text":
            text += json.loads(rest)
        elif rest.startswith("Named(Backspace)"):
            text = text[:-1]
    return text


vr = None


def main():
    global vr
    CONFIG.parent.mkdir()
    moved = {"keyboard_place": [100, 0, 30], "keyboard_turn": [0, 0, 30], "keyboard_size": 120}
    CONFIG.write_text(json.dumps({"vr": {"enabled": True, "typing_language": "both",
                                         **(moved if options.menu else {})}}))
    # SteamVR passes these on when it starts the program by itself.
    os.environ.update(
        SMALLTALKAI_CONFIG=str(CONFIG), SMALLTALKAI_HOME=str(FOLDER / "home"),
        SMALLTALKAI_TEST_TOKEN="test", SMALLTALKAI_TEST_TYPED=str(TYPED))
    vr = openvr.init(openvr.VRApplication_Overlay)
    say("SteamVR runs:", vr.getStringTrackedDeviceProperty(0, openvr.Prop_TrackingSystemName_String))
    service.write_state(FOLDER / "home/state/capture-state.json")
    if options.game:
        start_game()
    program = subprocess.Popen([options.program / f"smalltalkai-vr{EXE}"])
    try:
        use(program)
    finally:
        openvr.shutdown()
        program.poll() is None and program.terminate()


def start_game():
    """Waits until the game shows its own pictures."""
    subprocess.Popen(options.game, cwd=Path(options.game[0]).parent)
    games = openvr.IVRApplications()
    wait(games.getCurrentSceneProcessId, 45)
    say("the game runs:", games.getCurrentSceneProcessId())
    time.sleep(12)


def use(program):
    hands = Hands(vr)
    poses = vr.getDeviceToAbsoluteTrackingPose(openvr.TrackingUniverseStanding, 0,
                                               openvr.k_unMaxTrackedDeviceCount)
    head = matrix(poses[0].mDeviceToAbsoluteTracking)
    eyes, ahead = head[:3, 3], -head[:3, 2]
    say("eyes", np.round(eyes, 2), "looking", np.round(ahead, 2))
    away = {side: looking(eyes + [x, -0.7, 0.1], [0, -1, -0.2], (0, 0, -1))
            for side, x in (("left", -0.4), ("right", 0.4))}
    for side in away:
        hands.grip(side, away[side])
    hands.find_tips()

    keyboard = Panel("smalltalkai.keyboard", (WIDE, HIGH))
    buttons = Small("smalltalkai.hand")
    check(keyboard.handle and buttons.handle, "the program shows its panels")
    if not keyboard.handle:
        log = next((FOLDER / "home").rglob("vr.log"), None)
        print(log.read_text("utf-8")[-2000:] if log else "no log")
        return
    process = psutil.Process(program.pid)
    time.sleep(1)  # still starting
    process.cpu_percent()
    time.sleep(3)
    idle = process.cpu_percent()
    check(idle < 2, f"it rests while nothing is shown: {idle:.1f} % of one core, "
                    f"{process.memory_info().private / 1e6:.0f} MB")
    check(not buttons.shown(), "the panel on the wrist is hidden while the hand is down")

    # Right in front of the eyes, the hands of someone who plays do not show it.
    near = eyes + ahead * 0.4
    for name, way, up in (("the thumb up", (0.1, 0.2, -1), (0, 1, 0)), ("the hand at rest", (0.2, 0.1, -1), (1, 1, 0)),
                          ("the inside of the wrist turned to the eyes", (0.2, 1, 0.1), (-1, 0, 0)),
                          ("the hand turned over, pointing ahead", (0.3, 0.1, -1), (1, -0.3, 0))):
        hands.grip("left", looking(near, way, up))
        time.sleep(0.6)
        check(not buttons.shown(), f"it stays hidden with {name}")

    def read_watch(side="left", turn=0.0):
        """The hand flat with its back up, as it looks to the eyes, and turned over by `turn` degrees more."""
        up, left, lean = np.radians([24, -64, -114 - turn])
        (sp, cp), (sy, cy), (sr, cr) = ((np.sin(a), np.cos(a)) for a in (up, left, lean))
        hand = np.eye(4)
        hand[:3, :3] = np.array([[cy * cr + sy * sp * sr, cp * sr, cy * sp * sr - sy * cr],
                                 [sy * sp * cr - cy * sr, cp * cr, sy * sr + cy * sp * cr],
                                 [sy * cp, -sp, cy * cp]]).T
        if side == "right":
            mirror = np.diag([-1, 1, 1, 1])
            hand = mirror @ hand @ mirror
        hand[:3, :3] = head[:3, :3] @ hand[:3, :3]
        hand[:3, 3] = near - hand[:3, 2] * 0.1  # the wrist is behind the controller
        hands.grip(side, hand)

    for turn in (0, 22, -22):
        read_watch(turn=turn)
        check(steady(buttons.shown, 2), f"it comes over a hand that is flat, {turn} degrees off")
        hands.grip("left", away["left"])
        check(steady(lambda: not buttons.shown(), 2), "and goes with the hand")
    def ease(percent):
        saved = json.loads(CONFIG.read_text("utf-8"))
        saved.setdefault("vr", {})["wrist_ease"] = percent
        CONFIG.write_text(json.dumps(saved), "utf-8")
        time.sleep(0.6)

    for percent in (100, 0, 50):
        hands.grip("left", away["left"])
        ease(percent)
        read_watch(turn=40)
        time.sleep(0.9)
        comes = percent == 100
        check(buttons.shown() == comes, f"a hand that is not quite flat is {'' if comes else 'not '}enough at {percent} %")
    for what, by in (("low", [0, -0.35, 0]), ("far ahead", [0, 0, -0.3])):
        read_watch()
        pose = hands.last["left"].copy()
        pose[:3, 3] += by
        hands.grip("left", away["left"])
        steady(lambda: not buttons.shown(), 2)
        hands.grip("left", pose)
        time.sleep(0.8)
        check(not buttons.shown(), f"it stays hidden with the same turn of a hand that is {what}")
    hands.grip("left", away["left"])
    steady(lambda: not buttons.shown(), 2)
    read_watch()
    if not steady(buttons.shown, 2):
        return check(False, "the panel on the wrist comes back")
    time.sleep(0.2)
    wrist_at = (hands.last["left"] @ [0, 0, 0.1, 1])[:3]
    over = buttons.place((380, 89)) - wrist_at
    check(np.allclose(over, [0, 0.12, 0], atol=0.01), f"it floats above the wrist: {np.round(over, 3)}")
    across = buttons.place((700, 89)) - buttons.place((60, 89))
    check(across @ head[:3, 0] > 0.8 * np.linalg.norm(across), "its text runs from left to right")
    check(buttons.high() == 178, "only one row is there at first")

    def aim(panel, pixel, trigger=0.0, stick=(0, 0), pose=None):
        target = panel.place(pixel, pose=pose)
        start = target + (eyes - target) * 0.75 + np.array([0.14, -0.16, 0])
        hands.point("right", looking(start, target - start), trigger, stick)

    def click(panel, pixel, pose=None, hold=0.07):
        aim(panel, pixel, pose=pose)
        time.sleep(0.1)
        aim(panel, pixel, 1.0, pose=pose)
        time.sleep(hold)
        aim(panel, pixel, pose=pose)
        time.sleep(0.05)

    if options.menu:
        return use_menu(hands, buttons, keyboard, click, read_watch)

    # Only the panel on the wrist: talking, and making it right.
    if options.shots:
        shoot("wrist")
    aim(buttons, TALK)
    time.sleep(0.5)
    click(buttons, TALK)
    check(wait(lambda: "recording_preview_waveform" in service.requests, 2), "Talk on the wrist listens")
    check(wait(lambda: buttons.high() == 366, 2), "and brings what corrects the text")
    if options.shots:
        shoot("wrist-talk")
    click(buttons, TALK)
    check(wait(lambda: typed().strip() == service.hears, 2), f"and types: {typed()!r}")
    service.requests.clear()
    for name, at, wanted in (("Undo", UNDO, "Char('z') [Ctrl]"), ("Paste", PASTE, "Char('v') [Ctrl]"),
                             ("Delete", DELETE, "Named(Backspace)"), ("Enter", ENTER, "text")):
        TYPED.write_text("")
        click(buttons, at)
        check(wait(lambda: wanted in TYPED.read_text(), 1), f"{name}: {TYPED.read_text().strip()!r}")
    TYPED.write_text("")
    click(buttons, DELETE, hold=1.0)
    check(TYPED.read_text().count("Backspace") > 4, "holding Delete goes on")

    click(buttons, SUBTITLES)
    check(wait(lambda: any("caption" in one or "subtitle" in one for one in service.requests if one != "captions"), 2),
          "its button turns the subtitles on")
    service.show("What the film says.")
    check(wait(lambda: buttons.high() == 474, 2), "and then it has what changes them")
    if options.shots:
        shoot("wrist-subtitles")
    click(buttons, LARGER)
    size = lambda: in_settings().get("subtitles_size", 100)  # noqa: E731
    check(wait(lambda: size() == 105, 4), f"larger subtitles: {size()} %")
    service.show("", on=False)
    check(wait(lambda: buttons.high() == 366, 2), "which goes away with them")

    wrist = lambda: in_settings().get("wrist", "left")  # noqa: E731
    click(buttons, MORE)
    wait(lambda: buttons.high() == 570, 2)
    if options.shots:
        shoot("wrist-more")
    click(buttons, RIGHT)
    check(wait(lambda: not buttons.shown() and wrist() == "right", 4), "it can be put on the other wrist")
    hands.grip("left", away["left"])
    read_watch("right")
    check(wait(buttons.shown, 2), "and is seen there")
    hands.grip("right", away["right"])
    CONFIG.write_text(CONFIG.read_text("utf-8").replace('"right"', '"left"'), "utf-8")
    time.sleep(0.5)
    read_watch()
    check(wait(buttons.shown, 3), "Settings puts it back")
    time.sleep(0.2)

    # Locked, it stays however the hand is held, and unlocked it wants the hand like that.
    if buttons.high() == 178:
        click(buttons, MORE)
        wait(lambda: buttons.high() > 500, 2)
        time.sleep(0.1)
    click(buttons, LOCK)
    inside = looking(near, (0.2, 1, 0.1), (-1, 0, 0))
    hands.grip("right", away["right"])
    hands.grip("left", away["left"])
    time.sleep(0.8)
    check(buttons.shown(), "locked, it stays with a hand that hangs down")
    hands.grip("left", inside)
    time.sleep(0.4)
    if options.shots:
        shoot("wrist-locked")
    click(buttons, LOCK)
    taught = lambda: in_settings().get("wrist_pose")  # noqa: E731
    check(wait(lambda: taught() not in (None, [-24, -64, -114]), 4), f"unlocked, it keeps how the hand is held: {taught()}")
    hands.grip("right", away["right"])
    hands.grip("left", away["left"])
    check(steady(lambda: not buttons.shown(), 2), "and goes away with the hand again")
    read_watch()
    time.sleep(0.8)
    check(not buttons.shown(), "it does not come over a flat hand any more")
    hands.grip("left", inside)
    check(steady(buttons.shown, 2), "but with the hand held as it was unlocked")
    if buttons.high() == 178:
        click(buttons, MORE)
        wait(lambda: buttons.high() > 500, 2)
        time.sleep(0.1)
    click(buttons, EASE(0.25))
    check(wait(lambda: in_settings().get("wrist_ease") == 25, 4), "a slider says how easily it comes")
    click(buttons, TURN(0.75))
    check(wait(lambda: abs((taught() or [0, 0, 0])[2] + 90) < 4, 4), f"and one how far the hand is turned: {taught()}")
    check(buttons.shown(), "and it stays while a hand points at it")
    click(buttons, RESET)
    check(wait(lambda: taught() == [-24, -64, -114], 4), "Reset wants a flat hand again")
    hands.grip("right", away["right"])
    read_watch()
    check(steady(buttons.shown, 2), "and it comes over one")
    time.sleep(0.2)
    if buttons.high() > 500:
        click(buttons, MORE)
        time.sleep(0.2)

    click(buttons, KEYBOARD)
    check(wait(keyboard.shown), "its button opens the keyboard with the laser")
    click(buttons, KEYBOARD)
    check(steady(lambda: not keyboard.shown()), "and closes it")

    # The grip button moves it, and it comes back there.
    aim(buttons, REPEAT)
    time.sleep(0.1)
    before = buttons.place((380, 89))
    start = hands.last["right"]
    hands.grips["right"] = 1.0
    for step in range(11):
        moved = start.copy()
        moved[:3, 3] += np.array([0.08, -0.05, 0.02]) * step / 10
        hands.grip("right", moved)
        time.sleep(0.02)
    hands.grips["right"] = 0.0
    hands.grip("right", moved)
    time.sleep(0.2)
    by = buttons.place((380, 89)) - before
    check(np.allclose(by, [0.08, -0.05, 0.02], atol=0.012), f"the grip button moves it: {np.round(by, 3)}")
    check(not keyboard.shown(), "and does not bring the keyboard")
    hands.grip("left", away["left"])
    check(wait(lambda: not buttons.shown(), 2), "it goes away from there too")
    check(wait(lambda: in_settings().get("wrist_place", [0, 120, 0])[0] > 60, 4), f"its place is saved: {in_settings().get('wrist_place')}")
    read_watch()
    wait(buttons.shown, 2)
    time.sleep(0.1)
    by = buttons.place((380, 89)) - before
    check(np.allclose(by, [0.08, -0.05, 0.02], atol=0.012), "and it comes back there")

    aim(buttons, KEYBOARD)
    time.sleep(0.1)
    hands.grips["right"] = 1.0
    aim(buttons, KEYBOARD)
    check(wait(keyboard.shown), "the grip button pulls the keyboard out of its button")
    hands.grip("left", away["left"])
    first = keyboard.pose()[:3, 3]
    hands.point("right", looking(eyes + [0.1, -0.35, -0.15], ahead + [0, -0.15, 0]))
    check(wait(lambda: np.linalg.norm(keyboard.pose()[:3, 3] - first) > 0.05), "it follows that hand")
    hands.grips["right"] = 0.0
    hands.point("right", looking(eyes + [0.1, -0.35, -0.15], ahead + [0, -0.15, 0]))
    time.sleep(0.3)
    first = keyboard.pose()
    hands.grip("right", away["right"])
    time.sleep(0.3)
    check(np.allclose(keyboard.pose(), first, atol=0.001), "and stays where it is let go")
    check(wait(lambda: not buttons.shown(), 2), "the buttons on the hand hide again")
    if not keyboard.shown():
        return
    flat = keyboard.pose()
    say("keyboard at", np.round(flat[:3, 3] - eyes, 2), f"{keyboard.meters():.2f} m wide")
    time.sleep(1.2)  # the word lists

    places = [(40, 40), (WIDE / 2, HIGH / 2), (WIDE - 40, HIGH - 40), (WIDE * 0.75, 300), (300, 800)]
    apart = [np.linalg.norm(keyboard.told(at, eyes) - at) for at in places]
    check(max(apart) < 8, f"SteamVR bends it as this program thinks: {np.round(apart, 1)} pixels apart")
    if options.shots:
        shoot("bent")

    # The laser.
    aim(keyboard, key("h"))
    time.sleep(0.4)
    takes_all = lambda: keyboard.overlays.getOverlayFlag(  # noqa: E731
        keyboard.handle, openvr.VROverlayFlags_MakeOverlaysInteractiveIfVisible)
    check(not takes_all(), "the game keeps its controls while a key is pointed at")
    hands.buzzes.clear()
    for letter in "hello":
        click(keyboard, key(letter))
    check(wait(lambda: typed() == "hello", 1), f"the laser types: {typed()!r}")
    if typed() != "hello" and not options.hold:
        time.sleep(1)
        return
    check(wait(lambda: hands.buzzes, 1), f"the hand feels it: {hands.buzzes[:2]}")
    waits = []
    for letter in "asdf":
        aim(keyboard, key(letter))
        time.sleep(0.15)
        aim(keyboard, key(letter), 1.0)
        time.sleep(0.05)
        before, begin = typed(), time.perf_counter()
        aim(keyboard, key(letter))
        wait(lambda: typed() != before, 1)
        waits.append((time.perf_counter() - begin) * 1000)
    check(max(waits) < 80, f"from letting go to the letter: {np.round(waits)} ms")
    click(keyboard, key("space"))

    # A swipe, with the shake of a hand.
    def swipe(word, touch):
        path = [np.array(key(letter), float) for letter in word]
        points = [path[0]]
        for a, b in zip(path, path[1:]):
            steps = max(2, int(np.linalg.norm(b - a) / 26))
            points += [a + (b - a) * (i + 1) / steps for i in range(steps)]
        show = touching if touch else lambda p, down: aim(keyboard, p, float(down))
        show(path[0], False)
        time.sleep(0.15)
        for at, point in enumerate(points):
            show(point + [6 * math.sin(at * 1.3), 5 * math.cos(at * 2.1)], True)
            time.sleep(0.011)
        time.sleep(0.03)
        show(path[-1], False)
        time.sleep(0.15)

    TYPED.write_text("")
    swipe("keyboard", False)
    check(wait(lambda: typed().strip().lower() == "keyboard", 1), f"the laser swipes: {typed()!r}")

    # The hand itself, through the panel like a finger.
    def touching(pixel, down):
        tip = keyboard.place(pixel, -0.012 if down else 0.03)
        hands.point("right", looking(tip, -flat[:3, 2] + [0, -0.2, 0]))

    def tap(pixel):
        for front in (0.05, 0.03, 0.015, 0.003, -0.01, -0.02, -0.008, 0.01, 0.03, 0.05):
            tip = keyboard.place(pixel, front)
            hands.point("right", looking(tip, -flat[:3, 2] + [0, -0.2, 0]))
            time.sleep(0.014)

    TYPED.write_text("")
    for letter in "touch":
        tap(key(letter))
    check(wait(lambda: typed().strip() == "touch", 1), f"the hand types: {typed()!r}")
    tap(key("space"))
    TYPED.write_text("")
    swipe("other", True)
    check(wait(lambda: typed().strip().lower() == "other", 1), f"the hand swipes: {typed()!r}")

    # The stick is the game's. The bar has a key for its next page.
    aim(keyboard, key("bar3"))
    time.sleep(0.4)
    for push in (0.5, 1, 1, 1, 0.5, 0):
        aim(keyboard, key("bar3"), stick=(0, -push))
        time.sleep(0.05)
    TYPED.write_text("")
    click(keyboard, key("bar3"))
    time.sleep(0.2)
    check("Named(F3)" not in TYPED.read_text(), "the stick changes nothing")
    click(keyboard, key("more"))
    click(keyboard, key("bar3"))
    check(wait(lambda: "Named(F3)" in TYPED.read_text(), 1),
          f"the bar has more keys: {TYPED.read_text().strip()!r}")
    TYPED.write_text("")
    click(keyboard, key("emoji"))
    if options.shots:
        shoot("emoji")
    click(keyboard, key("search"))
    for letter in "pizza":
        click(keyboard, key(letter))
    click(keyboard, key("found"))
    check(wait(lambda: typed() == "🍕", 1), f"an emoji is found by its name: {typed()!r}")
    service.hears = "I want the fire emoji."
    click(keyboard, key("talk"))
    check(wait(lambda: "recording_preview_waveform" in service.requests, 2), "the search listens")
    click(keyboard, key("talk"))
    wait(lambda: "stop_recording" in service.requests, 2)
    time.sleep(0.4)
    if options.shots:
        shoot("search")
    click(keyboard, key("found"))
    check(wait(lambda: typed() == "🍕🔥", 1), f"and by saying it: {typed()!r}")
    service.hears, service.requests[:] = Service.hears, []
    click(keyboard, key("close"))
    TYPED.write_text("")
    click(keyboard, key("ctrl"))
    if options.shots:
        shoot("ctrl")
    click(keyboard, key("c"))
    check(wait(lambda: "Char('c') [Ctrl]" in TYPED.read_text(), 1),
          f"Ctrl and C copy: {TYPED.read_text().strip()!r}")

    process.cpu_percent()
    for at in range(60):
        aim(keyboard, (300 + at * 15, 500))
        time.sleep(0.03)
    say(f"     while the laser moves over the keys: {process.cpu_percent():.1f} % of one core, "
        f"{process.memory_info().private / 1e6:.0f} MB")

    # Size, width, transparency.
    wide = keyboard.meters()
    click(keyboard, key("larger"))
    check(wait(lambda: keyboard.meters() > wide * 1.03, 1), "larger")
    click(keyboard, key("smaller"))
    wait(lambda: abs(keyboard.meters() - wide) < 0.001, 1)
    click(keyboard, key("wider"))
    check(wait(lambda: keyboard.meters() > wide * 1.03, 1), "wider")
    keyboard.size = (round(13 * UNIT * 1.05) + 2 * MARGIN, HIGH)
    click(keyboard, key("narrower"))
    check(wait(lambda: abs(keyboard.meters() - wide) < 0.001, 1), "narrower")
    keyboard.size = (WIDE, HIGH)
    click(keyboard, key("fainter"))
    faint = lambda: in_settings().get("keyboard_transparency", 50)  # noqa: E731
    check(wait(lambda: faint() > 50, 4), f"fainter: {faint()} %")
    click(keyboard, key("clearer"))
    check(wait(lambda: faint() == 50, 4), "clearer")

    curve = lambda: keyboard.overlays.getOverlayCurvature(keyboard.handle)  # noqa: E731
    was = curve()
    click(keyboard, key("bent"))
    check(wait(lambda: curve() > was, 1), f"more bent: {was:.3f} to {curve():.3f}")
    TYPED.write_text("")
    for at in range(8):
        if not curve():
            break
        click(keyboard, key("flatter"))
        time.sleep(0.05)
    for at in range(8):
        curve() and click(keyboard, key("flatter"))
    check(curve() == 0, "and flat")
    click(keyboard, key("q"))
    check(wait(lambda: typed().strip().lower() == "q", 1), f"where the laser still types: {typed()!r}")
    for at in range(5):
        click(keyboard, key("bent"))
        time.sleep(0.05)
    check(wait(lambda: abs(curve() - was) < 0.001, 1), "and bent as before")

    # Dictation.
    TYPED.write_text("")
    click(keyboard, key("talk"))
    check(wait(lambda: "recording_preview_waveform" in service.requests, 2), "Talk listens")
    if options.shots:
        shoot("listening")
    click(keyboard, key("talk"))
    check(wait(lambda: typed().strip() == "Hello from my voice.", 2), f"Talk types: {typed()!r}")

    TYPED.write_text("")
    click(keyboard, key("repeat"))
    check(wait(lambda: "Said before." in typed(), 2), f"Repeat types the last words again: {typed()!r}")

    # Windows itself.
    TYPED.write_text("")
    click(keyboard, key("win"))
    click(keyboard, key("win"))
    check(wait(lambda: "press Named(Win) []" in TYPED.read_text(), 1), "Win twice opens the Start menu")

    # Any game gets the text like from a keyboard.
    hands.grip("right", away["right"])

    def says():
        TYPED.write_text("")
        service.requests.clear()
        click(buttons, TALK)
        wait(lambda: "recording_preview_waveform" in service.requests, 2)
        click(buttons, TALK)
        wait(lambda: "stop_recording" in service.requests, 2)
        time.sleep(0.4)

    FRONT.write_text("Some Game")
    time.sleep(0.5)
    read_watch()
    check(wait(buttons.shown, 2), "the panel comes in front of the keyboard")
    time.sleep(0.2)
    says()
    check(typed().strip() == service.hears, f"what is said goes into the game in front: {typed()!r}")

    # VRChat too, and its chat only when that is wanted.
    game = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
    try:
        game.bind(("127.0.0.1", 9000))
    except OSError:
        say("SKIP the chat: another program listens there")
    else:
        def chat_hears():
            game.settimeout(1.5)
            try:
                while True:
                    heard = game.recv(500)
                    if b"/chatbox/input" in heard:
                        return heard
            except TimeoutError:
                return b""

        FRONT.write_text("VRChat")
        time.sleep(0.5)
        says()
        check(typed().strip() == service.hears, f"also into VRChat: {typed()!r}")
        check(chat_hears() == b"", "and not into its chat")
        TYPED.write_text("")
        click(buttons, CHAT)
        click(buttons, SEND)
        heard = chat_hears()
        check(service.hears.encode() in heard and typed() == "", f"unless its button is pressed: {heard!r}")
        hands.grip("left", away["left"])
        wait(lambda: not buttons.shown(), 2)
        for letter in "hi":
            click(keyboard, key(letter))
        time.sleep(3.6)  # the chat takes no messages faster
        click(keyboard, key("enter"))
        heard = chat_hears()
        check(b"hi\0" in heard, f"the keyboard writes there too: {heard!r}")
        click(keyboard, key("target"))
    FRONT.unlink()
    hands.grip("left", away["left"])
    wait(lambda: not buttons.shown(), 2)

    # Floating, with the keyboard still open.
    read_watch()
    wait(buttons.shown, 2)
    time.sleep(0.2)
    click(buttons, MORE)
    time.sleep(0.3)
    before = buttons.place((380, 89))
    click(buttons, FLOAT)
    hands.grip("left", away["left"])
    hands.grip("right", away["right"])
    time.sleep(0.8)
    apart = np.linalg.norm(buttons.place((380, 89)) - before)
    check(buttons.shown() and apart < 0.01, f"it floats where it was, without the hand: {apart * 1000:.0f} mm off")
    check(wait(lambda: in_settings().get("wrist") == "float", 4), f"and that is saved: {in_settings().get('float_place')}")
    if options.shots:
        shoot("float")
    check(wait(lambda: buttons.high() == 178, 8), "it gets small when nobody uses it")
    process.cpu_percent()
    time.sleep(5)  # Windows counts in steps of 16 ms
    idle = process.cpu_percent()
    check(idle < 3, f"and rests, with the keyboard still open: {idle:.1f} % of one core")
    aim(buttons, REPEAT)
    time.sleep(0.2)
    start = hands.last["right"]
    hands.grips["right"] = 1.0
    for step in range(11):
        moved = start.copy()
        moved[:3, 3] += np.array([-0.1, 0.1, -0.05]) * step / 10
        hands.grip("right", moved)
        time.sleep(0.02)
    hands.grips["right"] = 0.0
    hands.grip("right", moved)
    time.sleep(0.2)
    by = buttons.place((380, 89)) - before
    check(np.allclose(by, [-0.1, 0.1, -0.05], atol=0.012), f"the grip button moves it: {np.round(by, 3)}")
    says()
    check(typed().strip() == service.hears, "and its buttons work")
    aim(keyboard, key("g"))
    time.sleep(0.2)
    TYPED.write_text("")
    click(keyboard, key("g"))
    check(wait(lambda: typed().strip().lower() == "g", 1), f"beside it the keyboard types: {typed()!r}")
    click(buttons, MORE)
    time.sleep(0.3)
    click(buttons, LEFT)
    hands.grip("right", away["right"])
    check(wait(lambda: not buttons.shown(), 2), "it goes back to the wrist")

    # Subtitles.
    captions = Panel("smalltalkai.subtitles", (1000, 400))
    service.show("And this is what the film says right now, ", "with words that")
    check(wait(captions.shown, 2), "subtitles appear")
    if options.shots:
        time.sleep(0.5)
        say("captions", np.round(captions.pose(), 2).tolist(), captions.meters(), captions.overlays.getOverlayAlpha(captions.handle))
        shoot("everything")
    time.sleep(options.hold)
    service.show("", on=False)
    check(wait(lambda: not captions.shown(), 2), "and go away")

    # Moving it by its handle.
    before = keyboard.pose()
    aim(keyboard, key("move"), pose=before)
    time.sleep(0.15)
    for step in range(20):
        aim(keyboard, (key("move")[0] + step * 12, key("move")[1] - step * 8), 1.0, pose=before)
        time.sleep(0.02)
    after = keyboard.pose()
    aim(keyboard, (key("move")[0] + 228, key("move")[1] - 152), pose=before)
    moved = np.linalg.norm(after[:3, 3] - before[:3, 3])
    check(0.05 < moved < 0.3, f"the handle moves it: {moved:.2f} m")
    place = lambda: in_settings().get("keyboard_place")  # noqa: E731
    check(wait(place, 4), f"its place is saved: {place()}")

    # The grip button takes it anywhere, by the laser and by touch, and it turns with the hand.
    def rolled(pose, degrees):
        a = np.radians(degrees)
        roll = np.eye(4)
        roll[:2, :2] = [[np.cos(a), -np.sin(a)], [np.sin(a), np.cos(a)]]
        return pose @ roll

    def carry(name, start):
        before = keyboard.pose()
        hands.point("right", start)
        time.sleep(0.3)
        TYPED.write_text("")
        hands.grips["right"] = 1.0
        for degrees in range(0, 42, 2):
            hands.point("right", rolled(start, degrees))
            time.sleep(0.02)
        time.sleep(0.1)
        after = keyboard.pose()
        hands.grips["right"] = 0.0
        hands.point("right", rolled(start, 40))
        time.sleep(0.2)
        both = np.trace(before[:3, :3].T @ after[:3, :3])
        turn = np.degrees(np.arccos(np.clip((both - 1) / 2, -1, 1)))
        check(35 < turn < 45 and typed() == "", f"the grip button turns it {name}: {turn:.0f} degrees")
        hands.point("right", start)
        time.sleep(0.2)
        check(np.allclose(keyboard.pose(), after, atol=0.01), "and lets go")

    target = keyboard.place(key("g"))
    start = target + (eyes - target) * 0.75 + np.array([0.14, -0.16, 0])
    carry("from afar", looking(start, target - start))
    flat = keyboard.pose()
    carry("by touch", looking(keyboard.place(key("g"), 0.05), -flat[:3, 2]))
    turned = lambda: in_settings().get("keyboard_turn")  # noqa: E731
    check(wait(lambda: any(turned() or []), 4), f"how it is turned is saved: {turned()}")
    if options.shots:
        shoot("turned")

    click(keyboard, key("close"))
    check(wait(lambda: not keyboard.shown(), 2), "the cross closes it")
    hands.grip("right", away["right"])

    # Turned off in the settings, it ends by itself.
    settings = json.loads(CONFIG.read_text("utf-8"))
    settings["vr"]["enabled"] = False
    CONFIG.write_text(json.dumps(settings))
    check(wait(lambda: program.poll() is not None, 5), "turning it off ends the program")


def use_menu(hands, buttons, keyboard, click, read_watch):
    """SteamVR's own laser works while its menu is open, as the game then does not play."""
    click(buttons, KEYBOARD)
    check(wait(keyboard.shown), "the panel on the wrist works while SteamVR's menu is open")
    wide = keyboard.meters()
    check(abs(keyboard.pose()[1, 0]) > 0.3, "the keyboard opens as it was left, turned")
    down = looking([-0.4, -0.7, 0.1], [0, -1, -0.2], (0, 0, -1))
    hands.grip("left", down)
    page = Small("smalltalkai.menu")
    for again in range(4):  # a menu that is still starting forgets what was asked
        if again:
            say("SteamVR's menu is asked again")
        page.overlays.showDashboard("smalltalkai.menu")
        if steady(page.shown, 3):
            break
    check(page.shown(), "SteamVR's menu shows the same panel")
    time.sleep(1.5)

    def press(pixel):
        there = page.place(pixel)
        start = np.array([0.2, -0.3, -0.1])
        for trigger in (0, 0, 0, 1, 1, 0, 0):
            hands.point("right", looking(start, there - start), trigger)
            time.sleep(0.15)

    if options.shots:
        shoot("menu")
    press(MORE)
    press(OFF)
    if options.shots:
        shoot("menu-more")
    check(wait(lambda: in_settings().get("wrist") == "off", 4), "it takes the panel off the wrist")
    read_watch()
    time.sleep(0.8)
    check(not buttons.shown(), "where it then stays away")
    press(LEFT)
    check(wait(lambda: in_settings().get("wrist") == "left", 4), "and puts it on again")
    check(wait(buttons.shown, 2), "where it is seen at once")
    hands.grip("left", down)
    steady(lambda: not buttons.shown(), 2)
    press(LOCK)
    check(steady(buttons.shown, 2), "locked in the menu, it is on the hand however it is held")
    press(LOCK)
    press(RESET)
    check(steady(lambda: not buttons.shown(), 3), "and goes when it is unlocked and reset")
    press(RESET)
    check(wait(lambda: abs(keyboard.pose()[1, 0]) < 0.01, 2), "Reset makes the keyboard straight")
    check(keyboard.meters() < wide * 0.9, "and as large as at first")
    check(wait(lambda: not any(in_settings().get("keyboard_turn") or []), 4), "and saves that")
    check(in_settings().get("wrist") == "left", "the panel stays on its wrist")


def shoot(name):
    """What the headset shows, from the window that stands for it."""
    from PIL import Image
    user, gdi = ctypes.windll.user32, ctypes.windll.gdi32
    user.SetProcessDpiAwarenessContext(ctypes.c_void_p(-4))
    for call in (user.FindWindowW, user.GetDC, gdi.CreateCompatibleDC, gdi.CreateCompatibleBitmap,
                 gdi.SelectObject):
        call.restype = ctypes.c_void_p
    window = ctypes.c_void_p(user.FindWindowW(None, "Headset Window"))
    box = (ctypes.c_long * 4)()
    user.GetClientRect(window, box)
    wide, high = box[2], box[3]
    if not wide:
        return say("no picture: the headset window is missing")
    screen = ctypes.c_void_p(user.GetDC(None))
    memory = ctypes.c_void_p(gdi.CreateCompatibleDC(screen))
    bitmap = ctypes.c_void_p(gdi.CreateCompatibleBitmap(screen, wide, high))
    gdi.SelectObject(memory, bitmap)
    CLIENT_AND_FULL = 3
    user.PrintWindow(window, memory, CLIENT_AND_FULL)
    head = (ctypes.c_int32 * 10)(40, wide, -high, 1 | 32 << 16)
    pixels = ctypes.create_string_buffer(wide * high * 4)
    gdi.GetDIBits(memory, bitmap, 0, high, pixels, head, 0)
    gdi.DeleteObject(bitmap)
    gdi.DeleteDC(memory)
    user.ReleaseDC(None, screen)
    options.shots.mkdir(parents=True, exist_ok=True)
    Image.frombuffer("RGB", (wide, high), pixels, "raw", "BGRX").save(options.shots / f"{name}.png")


def end_private_steamvr():
    """Only processes that were started with the settings of a test like this one.

    One that stays keeps SteamVR's menu from opening the next time, also for the user."""
    alone = 0
    for _ in range(40):
        found = 0
        for process in psutil.process_iter(["name"]):
            try:
                if process.pid != os.getpid() and process.info["name"].lower().startswith(("vr", "smalltalkai-vr")) \
                        and "smalltalkai-vr-" in process.environ().get("VR_PATHREG_OVERRIDE", ""):
                    found += 1
                    process.kill()
            except (psutil.Error, OSError):
                continue
        alone = 0 if found else alone + 1
        if alone == 3:  # none, and none that was just starting
            return
        time.sleep(0.1)
    say("some of the test's SteamVR is still there")



try:
    if b"SMALLTALKAI_TEST_TYPED" not in (options.program / f"smalltalkai-vr{EXE}").read_bytes():
        sys.exit("This program would type into your own windows. Build it again.")
    if any(p.info["name"] == f"vrserver{EXE}" for p in psutil.process_iter(["name"])):
        sys.exit("SteamVR is running. Close it first.")
    end_private_steamvr()  # what a test that was stopped left
    main()
finally:
    log = next((FOLDER / 'home').rglob('vr.log'), None)
    if failures:
        print(log.read_text('utf-8')[-1500:] if log else 'no log')
    time.sleep(1)
    end_private_steamvr()
    shutil.rmtree(FOLDER, ignore_errors=True)
say(f"{len(failures)} failed" if failures else "everything works")
os._exit(bool(failures))
