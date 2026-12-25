"""Offline publication checks on synthetic files and an isolated Git tree."""
import hashlib
import os
from pathlib import Path
import subprocess
import tarfile
import tempfile
import unittest
from unittest.mock import patch

import public_source as public


class SourcePolicy(unittest.TestCase):
    def test_artifacts_and_secrets_are_rejected_even_when_tracked(self):
        for path in (".codex/config.toml", ".agents/local", "backup.bundle", "state/vault", "artifacts/log", ".npmrc", ".env.production", "server/store/.private/x",
                     "a/target/cache", "model.gguf", "user.key", "disk.img", "a/.aws/config", "../outside",
                     "devices/mt6763-tablet/reference/crelander-t40/assets/device.bin"):
            with self.subTest(path=path), self.assertRaises(ValueError):
                public.validate_path(path)
        public.validate_path("server/store/.env.example")
        public.validate_path("devices/mt6763-tablet/evidence/sample.json")

    def test_secret_diagnostics_omit_the_value(self):
        for value in (b"ghp_" + b"A" * 36, b"-----BEGIN " + b"PRIVATE KEY-----",
                      b"//registry.example/:_authToken=" + b"B" * 20,
                      b"https://" + b"user:password@example.org/", b"/home/" + b"sample/Desktop/path"):
            with self.assertRaises(ValueError) as caught:
                public.check_content("example.rs", value)
            self.assertNotIn(value.decode(), str(caught.exception))

    def test_licenses_and_local_links_are_checked(self):
        with self.assertRaises(ValueError):
            public.check_content("crates/test/Cargo.toml", b'[package]\nlicense = "MIT"')
        public.check_content("vendor/external/Cargo.toml", b'[package]\nlicense = "MIT"')
        public.check_content("crates/test/Cargo.toml", b'[package]\nlicense.workspace = true')
        with self.assertRaises(ValueError):
            public.check_content("server/store/package-lock.json", b'{"packages":{"":{"license":"MIT"}}}')
        with self.assertRaises(ValueError):
            public.check_links("docs/a.md", b"[file](../artifacts/test.json)", set())
        public.check_links("docs/a.md", b"[top](../README.md#start)", {"README.md"})

    def test_archive_has_exact_bytes_executable_launcher_and_no_history(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp).resolve()
            # Parent Git hooks may set GIT_DIR and GIT_INDEX_FILE. Run the
            # synthetic commit and the export against this temporary tree only.
            local_env = {k: v for k, v in os.environ.items() if not k.startswith("GIT_")}
            local_env.update(GIT_CONFIG_NOSYSTEM="1", GIT_CONFIG_GLOBAL=os.devnull)
            clean_env = patch.dict(os.environ, local_env, clear=True)
            clean_env.start()
            self.addCleanup(clean_env.stop)

            def git(*args):
                subprocess.run(["git", "-c", "user.name=Test", "-c", "user.email=test@example.invalid",
                                "-c", "commit.gpgsign=false", "-c", "core.hooksPath=/dev/null", *args],
                               cwd=root, check=True, stdout=subprocess.DEVNULL)
            git("init", "-q", "-b", "main")
            for name in public.REQUIRED:
                path = root / name
                path.parent.mkdir(parents=True, exist_ok=True)
                path.write_bytes(b"# Test" if name.endswith(".md") else (public.ROOT / name).read_bytes())
            (root / "ogen-qemu").chmod(0o755)
            (root / ".codex").mkdir()
            (root / ".codex/local").write_text("local")
            (root / ".npmrc").write_text("private")
            git("add", "--all")
            git("commit", "-qm", "test")
            files = public.check_tree(root)
            output = public.export(root, files)
            digest = hashlib.sha256(output.read_bytes()).hexdigest()
            self.assertEqual(Path(str(output) + ".sha256").read_text(), f"{digest}  {output.name}\n")
            with tarfile.open(output) as archive:
                self.assertEqual({m.name for m in archive if m.isfile()},
                                 {public.PREFIX + name for name in public.REQUIRED})
            with self.assertRaises(ValueError):
                public.verify_archive(output, {**files, "LICENSE": bytes(32)})
            (root / "README.md").write_text("uncommitted")
            with self.assertRaises(ValueError):
                public.export(root, files)
            (root / "symlink").symlink_to(root / "LICENSE")
            with self.assertRaises(ValueError):
                public.check_tree(root)
