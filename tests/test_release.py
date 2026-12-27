"""Complete a release of pretend packages, then get it with its own installer."""

import functools
import hashlib
import http.server
import io
import os
from pathlib import Path
import platform
import re
import subprocess
import tarfile
import tempfile
import threading
import unittest

ROOT = Path(__file__).resolve().parents[1]
VERSION = re.search(r'^version = "(.+)"$', (ROOT / "Cargo.toml").read_text(), re.M)[1]
MACHINE = platform.machine()


def archive(files, **into):
    with tarfile.open(mode="w:gz", **into) as out:
        for name, data in files.items():
            item = tarfile.TarInfo(name)
            item.size, item.mode = len(data), 0o755
            out.addfile(item, io.BytesIO(data))


class Files(http.server.SimpleHTTPRequestHandler):
    def log_message(self, *args):
        pass


@unittest.skipUnless(platform.system() == "Linux", "macOS has none of these tools")
class Release(unittest.TestCase):
    def setUp(self):
        stage = tempfile.TemporaryDirectory()
        self.addCleanup(stage.cleanup)
        self.base = Path(stage.name)
        self.files = self.base / "releases/latest/download"
        for folder in (self.files, self.base / "home", self.base / "bin"):
            folder.mkdir(parents=True)
        # Containers run this as root, which the installer refuses.
        fake = self.base / "bin/id"
        fake.write_text("#!/bin/sh\necho ${FAKE_ID:-1000}\n")
        fake.chmod(0o755)
        server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), functools.partial(Files, directory=self.base))
        self.addCleanup(server.server_close)
        self.addCleanup(server.shutdown)
        threading.Thread(target=server.serve_forever, daemon=True).start()
        self.address = f"http://127.0.0.1:{server.server_port}/releases"

    def pack(self, machine):
        name = f"omaportal-{VERSION}-linux-{machine}"
        script = b'#!/bin/sh\necho "$0" > "$HOME/ran"\n'
        package = self.files / f"{name}.tar.gz"
        archive({f"{name}/install-linux": script, f"{name}/releases": self.address.encode()}, name=package)
        return package

    def pack_app(self, **more):
        """What a Mac gets has the script for its installation in its source."""
        script = b'#!/bin/bash\necho "$*" > "$HOME/ran"; cat > "$HOME/app"; echo permissions=new\n'
        source, app = io.BytesIO(), self.files / f"omaportal-{VERSION}-macos-arm64.tar.gz"
        archive({"packaging/mac-setup": script}, fileobj=source)
        files = {"source.tar.gz": source.getvalue(), **more}
        archive({f"Omaportal.app/Contents/Resources/{name}": data for name, data in files.items()}, name=app)
        return app

    def finish(self, address=None, code=0):
        done = subprocess.run([ROOT / "packaging/finish", self.files, address or self.address],
                              capture_output=True, text=True)
        self.assertEqual(done.returncode, code, done.stderr)

    def install(self, expected, text=None, code=1, **settings):
        """Runs the installer as in: curl ... | sh"""
        env = {"HOME": str(self.base / "home"), "PATH": f"{self.base / 'bin'}:{os.environ['PATH']}", **settings}
        done = subprocess.run(["sh"], input=text or (self.files / "install.sh").read_text(), env=env,
                              cwd=self.base, capture_output=True, text=True, timeout=60)
        self.assertEqual(done.returncode, code, done.stderr)
        self.assertIn(expected, done.stdout + done.stderr)
        ran = self.base / "home/ran"
        self.assertEqual(ran.exists(), "Getting" in done.stdout and not code)
        ran.unlink(missing_ok=True)

    @unittest.skipIf(Path("/usr/lib/omaportal").exists(), "a package manager has installed Omaportal here")
    def test_installer(self):
        package = self.pack(MACHINE)
        self.pack("other")
        self.finish()
        self.install(f"Getting {package.name}", code=0)
        self.install("without sudo", FAKE_ID="0")
        # The connection broke halfway.
        self.install("", text=(self.files / "install.sh").read_text().removesuffix("main\n"), code=0)
        package.write_bytes(package.read_bytes() + b"x")
        self.install("The download is damaged")
        package.unlink()
        self.install("Cannot get")
        self.finish()
        self.install(f"There is no package for {MACHINE}")

    def test_installer_on_a_mac(self):
        self.pack(MACHINE)
        # An app that doesn't know where its updates are stays out of a release.
        self.pack_app()
        self.finish(code=1)
        app = self.pack_app(releases=self.address.encode())
        self.finish()
        fake = self.base / "bin/uname"
        fake.write_text("#!/bin/sh\n[ $1 = -m ] && echo arm64 || echo ${FAKE_SYSTEM:-Darwin}\n")
        fake.chmod(0o755)
        self.install("Installed Omaportal in the Applications folder", code=0)
        self.assertEqual((self.base / "home/app").read_bytes(), app.read_bytes())
        self.install("runs on Linux and on macOS", FAKE_SYSTEM="FreeBSD")

    def test_checksums_and_recipe(self):
        packages = [self.pack("aarch64"), self.pack("x86_64")]
        source = self.files / "ffmpeg-9.1.tar.xz"
        source.write_bytes(b"source")
        # What packaging/linux leaves for a single package.
        (self.files / "omaportal.tar.gz.sha256").write_text("")
        self.finish()
        subprocess.run(["sha256sum", "-c", "--quiet", "SHA256SUMS"], cwd=self.files, check=True)
        listed = [line.split("  ")[1] for line in (self.files / "SHA256SUMS").read_text().splitlines()]
        self.assertEqual(listed, sorted(["PKGBUILD", "install.ps1", "install.sh", source.name,
                                         *(p.name for p in packages)]))
        self.assertEqual(sorted(p.name for p in self.files.iterdir()), sorted([*listed, "SHA256SUMS"]))
        said = subprocess.run(["bash", "-c", '. ./PKGBUILD; echo "$pkgver ${arch[*]}"; '
                               'echo "$source_aarch64 $sha256sums_aarch64"; echo "$source_x86_64 $sha256sums_x86_64"'],
                              cwd=self.files, check=True, capture_output=True, text=True).stdout.splitlines()
        self.assertEqual(said, [f"{VERSION} aarch64 x86_64"] + [
            f"{self.address}/download/v{VERSION}/{p.name} {hashlib.sha256(p.read_bytes()).hexdigest()}"
            for p in packages])

    def test_nothing_to_finish(self):
        self.finish(code=1)
        self.pack(MACHINE)
        self.finish("https://example.com/elsewhere", code=1)
        self.finish("https://example.com/releases", code=1)


if __name__ == "__main__":
    unittest.main()
