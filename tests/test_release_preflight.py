"""Offline regression checks. Only synthetic trees under TemporaryDirectory are modified."""

from pathlib import Path
import runpy
import shutil
import subprocess
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]
CHECK = "scripts/release-preflight"
LIST = "scripts/alpha-source.files"
EXPORT = "scripts/alpha-source"


class Preflight(unittest.TestCase):
    def setUp(self):
        scratch = tempfile.TemporaryDirectory()
        self.addCleanup(scratch.cleanup)
        self.root = Path(scratch.name).resolve() / "checkout"
        self.tree = self.root.parent / "export"
        mod = runpy.run_path(str(ROOT / CHECK))
        self.names = set(mod["REQUIRED"])
        copy_files = {EXPORT, CHECK, "THIRD_PARTY_NOTICES.md", "Cargo.lock", "Cargo.toml", *mod["CRATES"]}
        for name in self.names:
            target = self.root / name
            target.parent.mkdir(parents=True, exist_ok=True)
            if name in copy_files:
                shutil.copy(ROOT / name, target)
            else:
                target.write_text("fixture\n")
        self.manifest()

    def manifest(self):
        (self.root / LIST).write_text("".join(s + "\n" for s in sorted(self.names)))

    def check(self, *args, failure=None):
        result = subprocess.run([sys.executable, self.root / CHECK, *args], cwd=self.root.parent,
                                capture_output=True, text=True)
        output = result.stdout + result.stderr
        self.assertEqual(result.returncode, int(failure is not None), output)
        if failure:
            self.assertIn(failure, output)
        return output

    def export(self):
        subprocess.run([sys.executable, self.root / EXPORT, "export", self.tree], check=True)

    def test_exact_export_and_ignored_working_files(self):
        (self.root / ".env").write_text("private")
        self.export()
        self.check("--tree", self.tree)
        extra = self.tree / "unreviewed-sensitive-name"
        extra.write_text("private")
        self.assertNotIn(extra.name, self.check("--tree", self.tree, failure="export differs"))
        extra.unlink()
        (self.tree / CHECK).chmod(0o644)
        self.check("--tree", self.tree, failure="export differs")
        (self.tree / CHECK).chmod(0o755)
        (self.tree / "SECURITY.md").write_text("changed\n")
        self.check("--tree", self.tree, failure="export differs")
        (self.tree / "SECURITY.md").unlink()
        self.check("--tree", self.tree, failure="export differs")

    def test_no_symlinks(self):
        self.export()
        for base, error in [(self.tree, "export differs"), (self.root, "Cannot verify")]:
            file = base / "SECURITY.md"
            file.unlink()
            file.symlink_to(base / "THIRD_PARTY_NOTICES.md")
            self.check("--tree", self.tree, failure=error)

    def test_sensitive_content_redacted(self):
        examples = ["-----BEGIN " + "OPENSSH PRIVATE KEY-----", "ghp_" + "y" * 36,
                    "password" + ' = "example-secret"', "https://" + "alice:secret@host/",
                    "/Users/" + "fixture/docs", "100." + "70.80.90", "device.tail." + "ts.net"]
        (self.root / "SECURITY.md").write_text("\n".join(examples))
        output = self.check(failure="possible")
        for n, sample in enumerate(examples, 1):
            self.assertIn(f"SECURITY.md:{n}:", output)
            self.assertNotIn(sample, output)

    def test_unpublishable_even_if_listed(self):
        for name in ["experiments/demo.rs", "benchmarks/timing.py", "apple-session/src/auth.rs",
                     "apple-session/examples/alt.rs", "local.patch", ".env", "result.jsonl", "ipad/icon.png"]:
            self.names.add(name)
            path = self.root / name
            path.parent.mkdir(parents=True, exist_ok=True)
            path.touch()
        self.manifest()
        self.assertEqual(self.check(failure="excluded").count("excluded"), 8)

    def test_only_icons_and_shaders_are_binary_files(self):
        name = "crates/omaportal-host/mac/Omaportal.icns"
        icon = (ROOT / name).read_bytes()
        note = b"\0\0\0\4tEXtme\0x\0\0\0\0"
        first = 8 + int.from_bytes(icon[12:16], "big")
        noted = icon[8:12] + (first - 8 + len(note)).to_bytes(4, "big") + icon[16:first] + note
        noted = b"icns" + (8 + len(noted)).to_bytes(4, "big") + noted
        self.names.update({name, "other.icns"})
        for file in (self.root / name, self.root / "other.icns"):
            file.parent.mkdir(parents=True, exist_ok=True)
            file.write_bytes(icon)
        self.manifest()
        self.assertEqual(self.check(failure="binary").count("binary"), 1)
        (self.root / "other.icns").write_text("text")
        self.check()
        for bad in (icon + b"\0", icon[:-1], noted, b"icns\0\0\0\x10abcd\0\0\0\0"):
            (self.root / name).write_bytes(bad)
            self.check(failure="binary")
        (self.root / name).write_bytes(icon)
        for name in ("windows/omaportal.ico", "windows/shaders/quad_vs.cso",
                     "ipad/Sources/Assets.xcassets/AppIcon.appiconset/icon.png"):
            good, file = (ROOT / name).read_bytes(), self.root / name
            self.names.add(name)
            self.manifest()
            file.parent.mkdir(parents=True, exist_ok=True)
            file.write_bytes(good)
            self.check()
            for bad in (good + b"\0", good[:-1], good[:40], good.replace(b"IDAT", b"tEXt").replace(b"STAT", b"SPDB")):
                file.write_bytes(bad)
                self.check(failure="binary")
            file.write_bytes(good)

    def test_license_and_notice(self):
        self.check("--release", failure="missing project license")
        self.names.add("LICENSE")
        self.manifest()
        license_file = self.root / "LICENSE"
        license_file.write_text("TBD")
        self.check("--release", failure="unmodified Mozilla")
        shutil.copy(ROOT / "LICENSE", license_file)
        self.check("--release")
        (self.root / "crates/omaportal-launcher/Cargo.toml").write_text("[package]\n")
        self.check("--release", failure="package metadata")
        (self.root / "THIRD_PARTY_NOTICES.md").write_text("altered")
        self.check(failure="Opus")

    def test_regression_coverage_and_origin(self):
        self.names.remove("tests/clipboard.m")
        self.manifest()
        lock = self.root / "Cargo.lock"
        lock.write_text(lock.read_text().replace("registry+", "git+", 1))
        output = self.check(failure="review package origins")
        self.assertIn("tests/clipboard.m", output)


if __name__ == "__main__":
    unittest.main()
