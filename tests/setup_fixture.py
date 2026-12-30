"""Stand-ins for other computers, so that setup and update need no network.

Their half of the work really runs, in a bash with its own home and with stand-ins
for the tools that only macOS has, or that would change this computer.
"""
import hashlib
import io
import json
import os
from pathlib import Path
import plistlib
import pty
import shutil
import subprocess
import tarfile
import tempfile
import textwrap
import unittest

from manager_fixture import BINARY, MAC

ROOT = Path(__file__).resolve().parents[1]
APPLE = "A" * 40
DEVELOPER = "D" * 40


def certificate(mac):
    """Every Mac makes one of its own."""
    return hashlib.sha1(mac.encode()).hexdigest().upper()


# What cargo leaves behind. It knows whether macOS lets it work.
PROGRAM = """#!/bin/bash
case "$*" in
    --help | --test) ;;
    '--bridge capabilities')
        [[ $0 != */ready/* || ! -e ${0%/.cache/*}/too-old ]] && [ ! -e "$HOME/other-processor" ] && echo PORTAL2 ;;
    '--bridge retire') ;;
    '--bridge unlock-console') [ -e "$HOME/sharing" ] && echo '{"sharing": true}' || echo '{"sharing": false}' ;;
    '--bridge links') [ -e "$HOME/links" ] && echo on || echo off ;;
    '--bridge links on') touch "$HOME/links" ;;
    'manager stop') echo "${0%/Contents/*}" >> "$HOME/restarted" ;;
    '--bridge status') [ -e "$HOME/allowed" ] && echo 'capture=1 input=1 AX=1' || echo 'capture=0 input=0 AX=0' ;;
    *) exit 1 ;;
esac
"""
CARGO = """
    if [ "$1" = --version ]; then echo 'cargo 1.100.1 (test)'; exit; fi
    echo "$*" >> "$HOME/cargo"
    [ -e "$HOME/broken" ] && { echo 'error: could not compile' >&2; exit 101; }
    echo '   Compiling omaportal-host' >&2
    mkdir -p "$CARGO_TARGET_DIR/release"
    for name in omaportal-host omaportal-iphone omaportal omaportal-launcher omaportal-unlock; do
        cp "$HOME/program" "$CARGO_TARGET_DIR/release/$name"
    done
    [ ! -e "$HOME/busy" ] || echo another > "$HOME/Library/Caches/omaportal/build/unpacked"
"""
MAC_TOOLS = {
    "uname": """
        [ "$1" = -m ] && echo arm64 || echo Darwin
    """,
    "sw_vers": "echo 27.2.1",
    "xcode-select": """
        [ -e "$HOME/no-clang" ] && exit 2
        echo "$HOME"
    """,
    "brew": """
        case "$1 $2" in
            '--prefix opus') echo "$HOME/opus" ;;
            'install rust') mkdir -p "$HOME/opus/lib"; touch "$HOME/opus/lib/libopus.a"; echo 'Pouring opus' >&2 ;;
            *) exit 1 ;;
        esac
    """,
    "cargo": CARGO,
    "clang": '''
        for output; do :; done
        echo "links" > "$output"
    ''',
    "sandbox-exec": '''
        [[ $1 == -p && $2 == *'deny process-exec'*codesign_allocate* ]] || exit 1
        echo "quietly ${*:3:1}" >> "${0%/.cargo/*}/events"
        shift 2
        exec "$@"
    ''',
    "socketfilterfw": """
        [ "$1" = --getglobalstate ] || exit 1
        [ -e "$HOME/firewall" ] && echo 'Firewall is enabled. (State = 1)' || echo 'Firewall is disabled. (State = 0)'
    """,
    "tccutil": """
        echo "$*" >> "$HOME/events"
    """,
    "open": '''
        echo "open $*" >> "$HOME/events"
        case "$*" in *Sharing*) touch "$HOME/sharing" ;; *) touch "$HOME/allowed" ;; esac
    ''',
}
PLUTIL = """
import plistlib, sys
action, key, *rest, path = sys.argv[1:]
data = plistlib.load(open(path, "rb"))
if action == "-extract":
    if key not in data:
        sys.exit(1)
    print(data[key])
else:
    data[key] = rest[-1]
    plistlib.dump(data, open(path, "wb"))
"""
CODESIGN = f"""
import os, sys
from pathlib import Path
args = sys.argv[1:]
mac = Path(__file__).parents[2]
target = Path(args[-1])
folder = target / "Contents/_CodeSignature"
signer = (folder / "signer").read_text() if folder.exists() else None
published = "anchor apple generic and certificate leaf[field.1.2.840.113635.100.6.1.13]"
rule = {{None: None, "-": 'cdhash H"1234"', "{APPLE}": 'identifier "io.github.unayung.omaportal" and anchor apple generic',
         "{DEVELOPER}": 'identifier "io.github.unayung.omaportal" and anchor apple generic and certificate leaf[subject.OU] = TEAM'}}.get(
    signer, f'identifier "io.github.unayung.omaportal" and certificate leaf = H"{{signer}}"')
if "--sign" in args:
    identity = args[args.index("--sign") + 1]
    if (mac / "unable").exists() and identity != "-":
        sys.exit("replacing existing signature\\nthe codesign_allocate helper tool cannot be found or used")
    if identity == "{APPLE}" and (mac / "locked").exists():
        sys.exit("errSecInternalComponent")
    if identity not in ("-", "{APPLE}"):
        keychain = Path(args[args.index("--keychain") + 1])
        listed = Path.home() / "Library/Preferences/com.apple.security.plist"
        if not (keychain.is_file() and listed.exists() and listed.read_text() == str(keychain)):
            sys.exit("error: The specified item could not be found in the keychain.")
    if target.is_file():
        name = args[args.index("--identifier") + 1]
        with (mac / "programs").open("a") as signed:
            signed.write(f"{{target.name}} {{name}} {{identity}}\\n")
        sys.exit()
    folder.mkdir(exist_ok=True)
    (folder / "signer").write_text(identity)
elif "-dr-" in args:
    print("# designated =>" if signer == "-" else "designated =>", rule, file=sys.stderr)
elif "-dv" in args:
    print("Signature=adhoc" if signer == "-" else "Signature size=1652", file=sys.stderr)
else:
    assert "--verify" in args
    wanted = [a[3:] for a in args if a.startswith("-R=")]
    if signer == "{DEVELOPER}":
        wanted = [w.removeprefix(published).removeprefix(" and (").removesuffix(")") or rule for w in wanted]
    sys.exit(0 if signer and all(w == rule for w in wanted) else 3)
"""
SECURITY = f"""
import hashlib, sys
from pathlib import Path
action, *args = sys.argv[1:]
if action == "create-keychain":
    Path(args[-1]).write_text(args[1])
elif action in ("unlock-keychain", "set-key-partition-list"):
    password = args[args.index("-p" if "-p" in args else "-k") + 1]
    assert Path(args[-1]).read_text() == password
elif action == "import":
    assert args[0].endswith(".p12") and "-x" in args  # It goes by the file name.
elif action == "list-keychains":
    assert args[0] == "-s"
    (Path.home() / "Library/Preferences/com.apple.security.plist").write_text(args[1])
elif action == "find-identity" and "-v" in args:
    if (Path.home() / "developer").exists():
        print('  1) {APPLE} "Apple Development: Sam (TEAM)"')
elif action == "find-identity":
    own = hashlib.sha1(Path.home().name.encode()).hexdigest().upper()
    print(f'Policy: Code Signing\\n  1) {{own}} "Omaportal on this Mac" (CSSMERR_TP_NOT_TRUSTED)')
"""
# Everything else on such a computer is a real program, but no more than these.
LINUX_BASICS = ("bash", "cat", "chmod", "cmp", "cp", "cut", "env", "find", "grep", "gzip", "mkdir", "mktemp", "mv", "nice",
                "nproc", "python3", "rm", "sed", "sh", "ssh", "tail", "tar", "touch")
LINUX_TOOLS = {
    "uname": """
        [ "$1" = -m ] && cat "$HOME/processor" || echo Linux
    """,
    "cargo": CARGO,
    "pkg-config": """
        ! grep -qx "$2" "$HOME/lacks" 2>/dev/null
    """,
    "sudo": """
        echo "sudo $*" >> "$HOME/events"
        rm -f "$HOME/lacks"
        [ ! -e "$HOME/wrong-password" ]
    """,
    **{name: "exit 0" for name in ("cc", "c++", "make", "cmake", "nasm")},
}
# Windows has another shell, which gets every step line by line. This one does what the
# steps in packaging/windows-setup.ps1 do.
POWERSHELL = """#!/usr/bin/env python3
import re, shutil, sys
from pathlib import Path
first = sys.stdin.readline()
lines = [sys.stdin.readline() for _ in range(int(re.search(r"1\\.\\.(\\d+) ", first)[1]))]
assert lines[0].startswith("#") and lines[-1] == "}\\n", lines[-1]
step, *words = re.findall("'([^']*)'", first.rpartition("))")[2])
home = Path.home()
installed = home / "installed"
if step == "probe":
    print("arch=x86_64")
    if installed.exists():
        print("version={}\\nsource={}".format(*installed.read_text().split()))
elif step == "install":
    folder = home / words[0]
    installed.write_bytes(next(folder.glob("omaportal-*/version")).read_bytes())
    shutil.rmtree(folder)
elif step == "desktop":
    print("desktop=" + ("yes" if (home / "allowed").exists() else "later"))
elif step == "accept":
    (home / ".ssh").mkdir()
    (home / ".ssh/authorized_keys").write_text(words[0] + "\\n")
else:
    sys.exit("Unknown step")
"""
CMD = """#!/bin/bash
[[ "$1 $2" =~ ^"/c rmdir /s /q "([a-z0-9-]+)" 2>nul & mkdir "([a-z0-9-]+)" & tar -xzf - -C " ]] || exit 9
folder=${BASH_REMATCH[1]}
[ "$folder" = "${BASH_REMATCH[2]}" ] && cd "$HOME" && rm -rf "./$folder" && mkdir "$folder" && tar -xzf - -C "$folder"
"""
# What a connection finds depends on the first line of the computer's "state", which
# is gone after that. A socket is a file that says that somebody has signed in.
SSH = """#!/usr/bin/env python3
import json, os, subprocess, sys
from pathlib import Path
root = Path(os.environ["LAB"])
args = sys.argv[1:]
home = Path.home()
keys = [Path(key.replace("~", str(home))) for key in os.environ["KEYS"].split()]
if args[0] == "-G":
    print("user sam", *(f"identityfile {key}" for key in os.environ["KEYS"].split()), sep="\\n")
    print(os.getenv("SSH_CONFIG", ""))
    sys.exit()
options, (host, *command) = args[:args.index("--")], args[args.index("--") + 1:]
place = root / host.rpartition("@")[2]
# The last one counts.
socket = options[len(options) - options[::-1].index("-S")]
socket = None if socket == "none" else Path(socket)
if options[-2:] == ["-O", "exit"]:
    socket.unlink()
    sys.exit()

def end(text):
    print(text, file=sys.stderr)
    sys.exit(255)

def knows_us():
    # Without asking for a passphrase, ssh only has these.
    own = set()
    for key in keys:
        if key.suffix != ".pub" and key.is_file():
            kind, name = (key.read_text().split() + ["test-key"])[:2]
            own |= {name} if kind == "private" else set()
    agent = Path(os.getenv("SSH_AUTH_SOCK", "/nowhere"))
    if agent.is_file():
        own |= {line.split()[1] for line in agent.read_text().splitlines()}
    door = place / ".ssh/authorized_keys"
    return door.is_file() and bool(own & {line.split()[1] for line in door.read_text().splitlines() if line})

def run(words):
    if (place / "processor").exists():
        path = f"{place}/.cargo/bin:{root}/basics"
    else:
        path = f"{place}/.cargo/bin:/usr/bin:/bin"
    env = dict(HOME=str(place), PATH=path, LAB=str(root), CARGO_TARGET_DIR="wrong")
    sys.exit(subprocess.run(["/bin/bash", "-c", words], env=env).returncode)

if socket and socket.exists():
    assert "-oBatchMode=yes" in options
    run(*command)
with (root / "connections").open("a") as connections:
    connections.write(f"{host}\\n")
state = place / "state"
now, _, later = state.read_text().partition("\\n")
said = dict(
    changed="@ WARNING: REMOTE HOST IDENTIFICATION HAS CHANGED! @\\nHost key verification failed.",
    refused=f"ssh: connect to host {host} port 22: Connection refused",
    silent=f"ssh: connect to host {host} port 22: Operation timed out",
)
if (place / "windows").exists() and "-oLogLevel=DEBUG1" in options:
    print("debug1: Remote protocol version 2.0, remote software version OpenSSH_for_Windows_9.5", file=sys.stderr)
if now in said:
    # A change over there takes a while.
    if now != "changed":
        state.write_text(later)
    end(said[now])
if now == "unverified":
    if "-oStrictHostKeyChecking=ask" not in options or (place / "declined").exists():
        end("No ED25519 host key is known for studio and you have requested strict checking.\\nHost key verification failed.")
    assert "-oHostKeyAlgorithms=ssh-ed25519" in options and "-oNumberOfPasswordPrompts=0" in options
    state.write_text(later)
    now = later.partition("\\n")[0]
elif "-oPreferredAuthentications=keyboard-interactive,password" in options:
    assert now == "locked" and socket is None and "-oStrictHostKeyChecking=yes" in options
    if (place / "wrong-password").exists():
        end(f"sam@{host}: Permission denied (publickey,password).")
    with (root / "events").open("a") as events:
        events.write(f"signed in to {host} with a password\\n")
    run(*command)
else:
    assert "-oBatchMode=yes" in options and "-oStrictHostKeyChecking=yes" in options, options
if now in ("locked", "bolted") and not knows_us():
    end(f"sam@{host}: Permission denied (" + ("publickey,password" if now == "locked" else "publickey") + ").")
if socket:
    socket.touch()
run(*command)
"""


def script(path, text):
    path.write_text(textwrap.dedent(text).lstrip())
    path.chmod(0o755)


def identify(archive):
    """What scripts/alpha-source says about the source in there."""
    with tempfile.TemporaryDirectory() as folder, tarfile.open(archive) as tar:
        # Older versions of Python don't know that every member is one of our own files.
        tar.extraction_filter = getattr(tarfile, "data_filter", None)
        tar.extractall(folder)
        command = [Path(folder).resolve() / "scripts/alpha-source", "identify"]
        return subprocess.run(command, check=True, capture_output=True, text=True).stdout


class Lab(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        packed = tempfile.TemporaryDirectory(prefix="fl.")
        cls.addClassCleanup(packed.cleanup)
        cls.source = Path(packed.name) / "source.tar.gz"
        subprocess.run([ROOT / "scripts/alpha-source", "archive", cls.source], check=True)
        cls.identity = subprocess.run([ROOT / "scripts/alpha-source", "identify"], check=True,
                                      capture_output=True, text=True).stdout

    def setUp(self):
        # The names of sockets have little room on macOS.
        stage = tempfile.TemporaryDirectory(prefix="fl.", dir="/private/tmp" if MAC else None)
        self.addCleanup(stage.cleanup)
        self.root = Path(stage.name).resolve()
        self.home = self.root / "home"
        app = self.home / "Applications/Omaportal.app/Contents"
        self.programs = app / "MacOS" if MAC else self.home / ".local/lib/omaportal"
        self.lib = app / "Resources" if MAC else self.programs
        self.tool = self.programs / ("omaportal-viewer" if MAC else "omaportal")
        for folder in (self.programs, self.lib, self.root / "run"):
            folder.mkdir(parents=True, exist_ok=True)
        shutil.copy(BINARY, self.tool)
        for name in ("omaportal-unlock", *(["omaportal"] if MAC else ["omaportal-host", "omaportal-iphone"])):
            script(self.programs / name, PROGRAM)
        script(self.programs / "omaportal-launcher", """#!/bin/bash
            [[ $1 == --help ]] || echo "launcher $*" >> "$LAB/events"
        """)
        shutil.copy(self.source, self.lib)
        (self.lib / "version").write_text(self.identity)
        self.tools = self.root / "bin"
        self.basics = self.root / "basics"
        for folder in (self.tools, self.basics):
            folder.mkdir()
        for name in LINUX_BASICS:
            if shutil.which(name):
                (self.basics / name).symlink_to(shutil.which(name))
        self.stand_in_for_ssh()
        self.env = dict(
            HOME=str(self.home), LAB=str(self.root), PATH=f"{self.tools}:{os.environ['PATH']}",
            KEYS="~/.ssh/id_rsa ~/.ssh/id_ed25519", SSH_AUTH_SOCK=str(self.root / "agent"),
            XDG_CONFIG_HOME=str(self.home / ".config"), XDG_CACHE_HOME=str(self.home / ".cache"),
            XDG_RUNTIME_DIR=str(self.root / "run"), OMAPORTAL_HURRY="1", OMAPORTAL_QUIET="1")
        self.studio = self.mac("studio")

    def stand_in_for_ssh(self):
        script(self.tools / "ssh", SSH)
        script(self.tools / "ssh-keygen", """#!/bin/bash
            key=${*: -1}
            if [[ $1 == -lf ]]; then echo '256 SHA256:of-this-computer root@here (ED25519)'; exit; fi
            if [[ $1 == -y ]]; then
                read -r kind name < "$key"
                [[ $kind != locked || $2 != -P ]] || kind=forgotten
                case $kind in
                    private | locked) echo "ssh-ed25519 ${name:-test-key}" ;;
                    forgotten) echo "Load key \\"$key\\": incorrect passphrase supplied to decrypt private key" >&2 ;;
                    *) echo "Load key \\"$key\\": invalid format" >&2 ;;
                esac
                [[ $kind == private || $kind == locked ]]
                exit
            fi
            [[ ! -e $key ]] || { echo "$key already exists. Overwrite (y/n)?"; exit 1; }
            echo private > "$key"; echo 'ssh-ed25519 test-key sam' > "$key.pub"
            echo "made $key" >> "$LAB/events"
        """)
        script(self.tools / "ssh-add", """#!/bin/bash
            agent=$SSH_AUTH_SOCK
            [[ -e $agent ]] || { echo 'Could not open a connection to your authentication agent.' >&2; exit 2; }
            if [[ $1 == -L ]]; then cat "$agent"; exit; fi
            read -r kind name < "$1"
            [[ $kind != forgotten ]] || { echo "Bad passphrase, try again for $1:" >&2; exit 1; }
            echo "ssh-ed25519 ${name:-test-key} $1" >> "$agent"
        """)

    def computer(self, name, state, tools):
        home = self.root / name
        folder = home / ".cargo/bin"
        folder.mkdir(parents=True)
        (home / "state").write_text(state)
        for tool, text in tools.items():
            script(folder / tool, "#!/bin/bash\n" + textwrap.dedent(text))
        script(home / "program", PROGRAM)
        return home

    def mac(self, name, state="ready", tools=True):
        home = self.computer(name, state, {k: v for k, v in MAC_TOOLS.items() if tools or k != "cargo"})
        for tool, text in (("plutil", PLUTIL), ("codesign", CODESIGN), ("security", SECURITY)):
            script(home / ".cargo/bin" / tool, "#!/usr/bin/env python3\n" + text)
        if tools:
            (home / "opus/lib").mkdir(parents=True)
            (home / "opus/lib/libopus.a").touch()
        return home

    def linux(self, name, state="ready", processor=None):
        home = self.computer(name, state, LINUX_TOOLS)
        (home / "processor").write_text(f"{processor or os.uname().machine}\n")
        (home / "allowed").touch()
        return home

    def windows(self, name, state="ready"):
        home = self.computer(name, state, {})
        script(home / ".cargo/bin/powershell", POWERSHELL)
        script(home / ".cargo/bin/cmd", CMD)
        for mark in ("processor", "windows"):
            (home / mark).touch()
        return home

    def save(self, *hosts):
        folder = self.home / ("Library/Application Support" if MAC else ".config") / "omaportal"
        folder.mkdir(parents=True, exist_ok=True)
        rows = [dict(id=f"{i:016x}", host=host) for i, host in enumerate(hosts)]
        (folder / "machines.json").write_text(json.dumps(dict(default=rows[0]["id"], machines=rows)))

    def run_tool(self, *args, answers="", code=0, terminal=True, **env):
        """Answers at a terminal, where every question without one hears the end of the input."""
        keyboard, end = pty.openpty()
        try:
            os.write(keyboard, answers.encode() + b"\x04" * 40)
            result = subprocess.run([self.tool, *args], env=dict(self.env, **env), timeout=60, text=True,
                                    stdin=end if terminal else subprocess.DEVNULL,
                                    stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
        finally:
            os.close(keyboard)
            os.close(end)
        self.assertEqual(result.returncode, code, result.stdout)
        # Nothing stays open behind it.
        self.assertEqual(list((self.root / "run").iterdir()), [])
        return result.stdout

    def lines(self, name):
        path = self.root / name
        return path.read_text().splitlines() if path.exists() else []

    def events(self):
        return self.lines("events")

    def in_order(self, text, *parts):
        places = [text.find(part) for part in parts]
        self.assertNotIn(-1, places, text)
        self.assertEqual(places, sorted(places), text)

    @property
    def id(self):
        """Names this version, as long as nobody changes its source."""
        return (self.lib / "version").read_text().split()[1]

    @property
    def version(self):
        return (self.lib / "version").read_text().split()[0]

    def app(self, home=None):
        """The source and the signer of a Mac's app."""
        app = (home or self.studio) / "Applications/Omaportal.app/Contents"
        info = plistlib.loads((app / "Info.plist").read_bytes())
        self.assertFalse([p for p in app.parents[1].iterdir() if p.name != "Omaportal.app"])
        return info["OmaportalSource"], (app / "_CodeSignature/signer").read_text()

    def change_source(self, name, data):
        path = self.lib / "source.tar.gz"
        with tarfile.open(path) as tar:
            files = [(m, data if m.name == name else tar.extractfile(m).read()) for m in tar.getmembers()]
        with tarfile.open(path, "w:gz") as tar:
            for member, content in files:
                member.size = len(content)
                tar.addfile(member, io.BytesIO(content))
        (self.lib / "version").write_text(identify(path))

    def bring_app(self, minimum="15.0", source=None, signer="-"):
        """An app that was built elsewhere comes with this version."""
        app = self.root / "elsewhere/Omaportal.app"
        shutil.rmtree(app.parent, ignore_errors=True)
        info = dict(CFBundleIdentifier="io.github.unayung.omaportal", CFBundleShortVersionString=self.version,
                    OmaportalSource=source or self.id, LSMinimumSystemVersion=minimum)
        for bundle, program in ((app, "omaportal"), (app / "Contents/Helpers/Omaportal Links.app", "Omaportal Links")):
            (bundle / "Contents/MacOS").mkdir(parents=True)
            (bundle / "Contents/_CodeSignature").mkdir()
            (bundle / "Contents/_CodeSignature/signer").write_text(signer)
            (bundle / "Contents/Info.plist").write_bytes(plistlib.dumps(info))
            script(bundle / "Contents/MacOS" / program, PROGRAM)
        script(app / "Contents/MacOS/omaportal-viewer", PROGRAM)
        with tarfile.open(self.lib / "omaportal-macos-arm64.tar.gz", "w:gz") as tar:
            tar.add(app, app.name)
