"""Device-free checks for the public packaging entry point using disposable inputs."""
import hashlib
from pathlib import Path
import subprocess
import sys
import tarfile
import tempfile
import unittest
import zipfile

SCRIPT = Path(__file__).resolve().parents[1] / "tools/package-runtime.py"


class RuntimePackage(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.root = Path(temporary.name)
        for binary in ("openanimates", "openanimates-desktop", "openanimates-telegram", "openanimates-packages"):
            for suffix in ("", ".exe"):
                self.put("rust/" + binary + suffix)
        for name in ("node/bin/node", "node/node.exe", "node/LICENSE", "rust/THIRD_PARTY_NOTICES.md",
                     "dsh/node_modules/@deepseek-ai/dsh/lib/bin.js", "dsh/node_modules/@deepseek-ai/dsh/LICENSE",
                     "dsh/THIRD_PARTY_NOTICES.md", "dsh/node_modules/.modules.yaml", "dsh/node_modules/.pnpm/lock.yaml",
                     "dsh/node_modules/sample/.env", "rust/private.vrm", "dsh/profile.json"):
            self.put(name)

    def put(self, name):
        target = self.root / name
        target.parent.mkdir(parents=True, exist_ok=True)
        target.write_text("fixture", encoding="utf-8")

    def build(self, platform, output):
        return subprocess.run([sys.executable, str(SCRIPT), "--platform", platform, "--out", self.root / output,
                               "--rust-dir", self.root / "rust", "--node-dir", self.root / "node",
                               "--dsh-dir", self.root / "dsh"], capture_output=True, text=True)

    def test_reproducibility_and_public_contents(self):
        for platform in ("linux", "windows"):
            outputs = [platform + str(i) for i in range(2)]
            for dest in outputs:
                result = self.build(platform, dest)
                self.assertEqual(result.returncode, 0, result.stderr)
            first, second = [self.root / path for path in outputs]
            self.assertEqual(hashlib.sha256(first.read_bytes()).digest(), hashlib.sha256(second.read_bytes()).digest())
            with (zipfile.ZipFile(first) if platform == "windows" else tarfile.open(first)) as bundle:
                names = bundle.namelist() if platform == "windows" else bundle.getnames()
                readme = bundle.read("README.md") if platform == "windows" else bundle.extractfile("README.md").read()
                self.assertEqual(readme, (SCRIPT.parents[1] / "README.md").read_bytes())
            self.assertIn("openanimates-packages" + (".exe" if platform == "windows" else ""), names)
            self.assertIn("runtime/dsh/THIRD_PARTY_NOTICES.md", names)
            self.assertIn("licenses/rust/THIRD_PARTY_NOTICES.md", names)
            self.assertFalse(any(name.endswith((".env", ".vrm", ".modules.yaml", "lock.yaml", "profile.json")) for name in names))

    @unittest.skipIf(sys.platform == "win32", "Unix symlink fixture")
    def test_internal_links_relocate_and_external_links_fail(self):
        modules = self.root / "dsh/node_modules"
        link = modules / "sdk-link"
        link.symlink_to(modules / "@deepseek-ai/dsh", target_is_directory=True)
        result = self.build("linux", "ok.tar.gz")
        self.assertEqual(result.returncode, 0, result.stderr)
        with tarfile.open(self.root / "ok.tar.gz") as bundle:
            self.assertEqual(bundle.getmember("runtime/dsh/node_modules/sdk-link").linkname, "@deepseek-ai/dsh")
        (modules / "outside").symlink_to(self.root / "rust/private.vrm")
        self.assertNotEqual(self.build("linux", "bad.tar.gz").returncode, 0)
        self.assertFalse((self.root / "bad.tar.gz").exists())


if __name__ == "__main__":
    unittest.main()
