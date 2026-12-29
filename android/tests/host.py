"""Stands between the app and the test pattern of a real host: host.py FOLDER COMMAND. Writes
down all that it hears, and answers for the clipboard there."""
import struct, subprocess, sys, threading, time, zlib

folder, command = sys.argv[1:]
host = subprocess.Popen(["sh", "-c", command], stdin=subprocess.PIPE, stdout=subprocess.PIPE)
out, turn, pen = sys.stdout.buffer, threading.Lock(), threading.Lock()


def tell(line):
    with pen:
        host.stdin.write(line)
        host.stdin.flush()


def note(text):
    with open(folder + "/log", "a") as f:
        f.write(text + "\n")


def record(kind, change, data, number=1):
    with turn:
        out.write(kind + struct.pack(">IQQQIII", len(data), number, change, 0, len(data), 0, 0) + data)
        out.flush()


def picture():
    def chunk(kind, data):
        return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data))
    rows = zlib.compress(b"".join(b"\0" + b"\xff\0\0" * 3 for _ in range(2)))
    return b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", 3, 2, 8, 2, 0, 0, 0)) + chunk(b"IDAT", rows) + chunk(b"IEND", b"")


def tone():
    """If the test wants to hear something. 20 ms of 400 Hz, which fit together without a gap."""
    part = bytes.fromhex("fcb655a74709e38d3a4e6910368a6ce4a5c8ff2198dd1ee0c6f45c10308b02ff"
                         "1d38e6b9066f481ca9c023dba4f82066a32397b7cc6ba2657b64c9f9")
    begin = time.monotonic()
    for number in range(1, 60 * 50):
        if not muted:
            record(b"AUD2", 0, part, number)
        time.sleep(max(0, begin + number / 50 - time.monotonic()))


def pictures():
    global still
    while line := host.stdout.readline():
        with turn:
            if line.startswith(b"PORTAL2 "):
                # The pattern takes no input, but this does.
                words = line.split(b" ")
                words[3] = b"1"
                line = b" ".join(words)
            out.write(line)
            out.flush()
        if line.startswith(b"PORTAL2 "):
            break
    while head := host.stdout.read(44):
        data = host.stdout.read(struct.unpack(">I", head[4:8])[0])
        if head[:4] == b"VID2" and still:
            number, whole, before = struct.unpack(">8xQ16xII4x", head)
            if before + len(data) == whole:
                tell(f"A {number} 0\n".encode())
            if number > 1:
                continue
        if head[:4] == b"cap2":
            data = open(folder + "/able", "rb").read().strip()
            # As most windows, it never changes then. The pattern does, so nobody else hears of that.
            still = b"still" in data
            if b"tone" in data:
                threading.Thread(target=tone, daemon=True).start()
            size = struct.pack(">I", len(data))
            head = head[:4] + size + head[8:32] + size + head[36:]
        with turn:
            out.write(head + data)
            out.flush()


upload, offered, muted, still = b"", 0, False, False
threading.Thread(target=pictures, daemon=True).start()
while line := sys.stdin.buffer.readline():
    words = line.decode().split()
    if words[0] in ("PING", "A"):
        if words[0] == "PING" or not still:
            tell(line)
    elif words[0] == "X":
        upload = (upload if words[3] != "0" else b"") + sys.stdin.buffer.read(int(words[4]))
    elif words[0] in ("COMMIT", "GIVE"):
        none = words[:2] == ["GIVE", "0"]
        note(f"{words[0]} " + ("nothing" if none else upload.decode() if upload[:1] in b"TP" else f"{upload[:1].decode()} {upload[1:5]} {len(upload)}"))
    elif words[0] == "I":
        said = " ".join(words[2:])
        note(said)
        if words[2] == "E":
            tell(line)
        elif words[2] == "O":
            offered = int(words[4])
        elif words[2] == "U":
            muted = words[3] == "1"
        # What an app there does with some keys: Control+V pastes what was offered, and the
        # others copy a text, a picture, a password or a file, or change the title.
        elif said == "K 9 1 0 2" and offered:
            record(b"ask2", 0, struct.pack(">I", offered))
        elif said == "K 8 1 0 8":
            record(b"CLP2", 100, "T從那邊來的".encode())
        elif said == "K 7 1 0 8":
            record(b"CLP2", 101, b"I" + picture())
        elif said == "K 35 1 0 8":
            record(b"CLP2", 102, b"Phunter2")
        elif said == "K 6 1 0 8":
            record(b"kpt2", 0, b"\0" + struct.pack(">I", 103))
        elif said == "K 5 1 0 2":
            record(b"ttl2", 0, "Holiday 假期.txt".encode())
host.kill()
