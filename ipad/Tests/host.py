"""Stands between the app and the test pattern of a real host, and answers for the
clipboard there: host.py LOG COMMAND."""
import os, struct, subprocess, sys, threading, zlib

log, command = sys.argv[1:]
host = subprocess.Popen(["sh", "-c", command], stdin=subprocess.PIPE, stdout=subprocess.PIPE)
out, turn = sys.stdout.buffer, threading.Lock()


# The last picture that the app gets, and whether it has said so.
LAST, seen, pen = 20, threading.Event(), threading.Lock()


def tell(line):
    with pen:
        host.stdin.write(line)
        host.stdin.flush()


def note(text):
    with open(log, "a") as f:
        f.write(text + "\n")


def record(kind, number, data):
    with turn:
        out.write(kind + struct.pack(">IQQQIII", len(data), 1, number, 0, len(data), 0, 0) + data)
        out.flush()


def picture():
    def chunk(kind, data):
        return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data))
    rows = zlib.compress(b"".join(b"\0" + b"\xff\0\0" * 3 for _ in range(2)))
    return b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", 3, 2, 8, 2, 0, 0, 0)) + chunk(b"IDAT", rows) + chunk(b"IEND", b"")


def pictures():
    while True:
        line = host.stdout.readline()
        with turn:
            if line.startswith(b"PORTAL2 "):
                words = line.split(b" ")
                words[3] = b"1"
                line = b" ".join(words)
            out.write(line)
            out.flush()
        if line.startswith(b"PORTAL2 ") or not line:
            break
    while head := host.stdout.read(44):
        data = host.stdout.read(struct.unpack(">I", head[4:8])[0])
        # The test only presses keys once the picture stands still.
        if head[:4] == b"VID2":
            number, size, offset = struct.unpack(">Q16xII", head[8:40])
            if number > LAST:
                if offset + len(data) == size:
                    seen.wait()
                    tell(f"A {number} 1000\n".encode())
                continue
        if head[:4] == b"cap2":
            data = open(os.path.dirname(log) + "/version", "rb").read().strip()
            size = struct.pack(">I", len(data))
            head = head[:4] + size + head[8:32] + size + head[36:]
        with turn:
            out.write(head + data)
            out.flush()


threading.Thread(target=pictures, daemon=True).start()
upload, offered = b"", 0
while line := sys.stdin.buffer.readline():
    words = line.decode().split()
    if words[0] in ("PING", "A"):
        tell(line)
        if words[:2] == ["A", str(LAST)]:
            seen.set()
    elif words[0] == "X":
        upload = (upload if words[3] != "0" else b"") + sys.stdin.buffer.read(int(words[4]))
    elif words[0] in ("COMMIT", "GIVE"):
        none = words[:2] == ["GIVE", "0"]
        text = "nothing" if none else upload.decode() if upload[:1] in b"TP" else f"{upload[:1].decode()} {upload[1:5]} {len(upload)}"
        note(f"{words[0]} {text}")
    elif words[2] in "CO":
        note(" ".join(words[2:4]))
        if words[2] == "O":
            offered = int(words[4])
    elif words[2] == "K" and words[4] == "1" and int(words[6]) & 8 and words[3] in ("14", "3", "5", "47", "15", "45", "46", "12"):
        note(f"K {words[3]} {words[6]}")
    elif words[2:5] in (["K", "13", "1"], ["K", "118", "1"]):
        note(f"K {words[3]} {words[6]}")
    elif words[2] == "K" and words[3] in ("38", "40"):
        note(f"P {words[3]} {words[4]}")
    elif words[2:5] == ["K", "9", "1"]:
        note(f"V {words[6]}")
        if words[6] == "2" and offered:
            record(b"ask2", 0, struct.pack(">I", offered))
    elif words[2:] == ["K", "8", "1", "0", "8"]:
        record(b"CLP2", 100, "T從那邊來的".encode())
    elif words[2:] == ["K", "7", "1", "0", "8"]:
        record(b"CLP2", 101, b"I" + picture())
    elif words[2:] == ["K", "5", "1", "0", "2"]:
        record(b"ttl2", 0, "Holiday 假期.txt".encode())
    elif words[2:] == ["K", "6", "1", "0", "8"]:
        record(b"kpt2", 0, b"\0" + struct.pack(">I", 102))
host.kill()
