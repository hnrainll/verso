"""Offline failure-path tests; only candidate Rust/JS validation is mocked here."""

import difflib
import importlib.util
import json
from pathlib import Path
import subprocess
import tempfile
import unittest
from unittest.mock import patch

SPEC = importlib.util.spec_from_file_location(
    "foliate_vendor", Path(__file__).resolve().parents[2] / "scripts/foliate_vendor.py")
vendor = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(vendor)


class VendorWorkflowTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(prefix="verso-vendor-test-")
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name) / "repo"
        self.upstream = Path(self.temp.name) / "upstream"
        self.upstream.mkdir()
        self.git("init", "-q")
        (self.upstream / "engine.js").write_text("export const safe = false\n")
        (self.upstream / "version.js").write_text("v1\n")
        self.commit = self.commit_upstream()
        (self.root / "foliate-js").mkdir(parents=True)
        (self.root / "scripts").mkdir()
        patches = self.root / "patches/foliate-js"
        patches.mkdir(parents=True)
        (self.root / "scripts/foliate-js-files.txt").write_text("engine.js\nversion.js\n")
        (patches / "series").write_text("0001-safe.patch\n")
        self.patch_path = patches / "0001-safe.patch"
        self.patch_path.write_text("".join(difflib.unified_diff(
            ["export const safe = false\n"], ["export const safe = true\n"],
            fromfile="a/engine.js", tofile="b/engine.js")))
        (self.root / "foliate-js/engine.js").write_text("export const safe = true\n")
        (self.root / "foliate-js/version.js").write_text("v1\n")
        upstream = {"repo": str(self.upstream), "commit": self.commit,
                    "date": self.git("show", "-s", "--format=%cs", "HEAD"), "subject": "fixture"}
        self.lock = vendor.manifest(self.root, self.root / "foliate-js", upstream)
        self.write_lock(self.lock)
        self.transport = patch.dict("os.environ", {"FOLIATE_JS_REPO": str(self.upstream)})
        self.transport.start()
        self.addCleanup(self.transport.stop)

    def git(self, *args):
        return subprocess.check_output(["git", "-C", str(self.upstream), *args], text=True).strip()

    def commit_upstream(self):
        self.git("add", ".")
        self.git("-c", "user.name=Test", "-c", "user.email=test@example.invalid",
                 "commit", "-q", "-m", "fixture")
        return self.git("rev-parse", "HEAD")

    def write_lock(self, lock):
        (self.root / "scripts/foliate-js-lock.json").write_text(json.dumps(lock))
        (self.root / "scripts/foliate-js-upstream.txt").write_text(
            vendor.metadata_text(lock["upstream"], lock["patches"]))

    def installed_state(self):
        return {str(p.relative_to(self.root)): p.read_bytes()
                for name in ("foliate-js", "scripts")
                for p in (self.root / name).rglob("*") if p.is_file()}

    def test_verify_reconstructs_without_replacing_files(self):
        before = self.installed_state()
        with patch.object(vendor, "validate") as validate:
            vendor.execute(self.root, "verify")
            validate.assert_called_once()
        self.assertEqual(before, self.installed_state())

    def test_update_pins_new_commit_after_validation(self):
        (self.upstream / "version.js").write_text("v2\n")
        new_commit = self.commit_upstream()
        with patch.object(vendor, "validate") as validate:
            vendor.execute(self.root, "update", new_commit)
            validate.assert_called_once()
        self.assertEqual(vendor.read_lock(self.root)["upstream"]["commit"], new_commit)
        self.assertEqual((self.root / "foliate-js/version.js").read_text(), "v2\n")
        vendor.check_local(self.root, vendor.read_lock(self.root))

    def test_patch_conflict_preserves_vendor_and_metadata(self):
        # Also covers an upstream fix that makes the patch unnecessary: no skip.
        (self.upstream / "engine.js").write_text("export const safe = true\n")
        new_commit = self.commit_upstream()
        before = self.installed_state()
        with patch.object(vendor, "validate") as validate:
            with self.assertRaisesRegex(vendor.VendorError, "Patch failed: 0001-safe.patch"):
                vendor.execute(self.root, "update", new_commit)
            validate.assert_not_called()
        self.assertEqual(before, self.installed_state())

    def test_failed_regression_preserves_vendor_and_metadata(self):
        before = self.installed_state()
        with patch.object(vendor, "validate", side_effect=vendor.VendorError("regression failed")):
            with self.assertRaisesRegex(vendor.VendorError, "regression failed"):
                vendor.execute(self.root, "update")
        self.assertEqual(before, self.installed_state())

    def test_unrecorded_edit_blocks_update_before_fetch(self):
        (self.root / "foliate-js/engine.js").write_text("unrecorded edit\n")
        before = self.installed_state()
        with patch.object(vendor, "prepare") as prepare:
            with self.assertRaisesRegex(vendor.VendorError, "Unrecorded vendor changes"):
                vendor.execute(self.root, "update")
            prepare.assert_not_called()
        self.assertEqual(before, self.installed_state())

    def test_patch_edit_blocks_verify_but_can_be_applied_by_update(self):
        self.patch_path.write_text(self.patch_path.read_text().replace("safe = true", "safe = 1"))
        with self.assertRaisesRegex(vendor.VendorError, "checksum mismatch"):
            vendor.execute(self.root, "verify")
        with patch.object(vendor, "validate"):
            vendor.execute(self.root, "update")
        self.assertEqual((self.root / "foliate-js/engine.js").read_text(), "export const safe = 1\n")

    def test_verify_detects_drift_even_if_file_hash_was_updated(self):
        (self.root / "foliate-js/engine.js").write_text("unrecorded edit\n")
        self.write_lock(vendor.manifest(self.root, self.root / "foliate-js", self.lock["upstream"]))
        with self.assertRaisesRegex(vendor.VendorError, "Reconstructed upstream"):
            vendor.execute(self.root, "verify")

    def test_series_rejects_unlisted_and_duplicate_patches(self):
        extra = self.patch_path.with_name("0002-forgotten.patch")
        extra.write_text(self.patch_path.read_text())
        with self.assertRaisesRegex(vendor.VendorError, "missing from series"):
            vendor.patch_files(self.root)
        extra.unlink()
        (self.patch_path.parent / "series").write_text("0001-safe.patch\n0001-safe.patch\n")
        with self.assertRaisesRegex(vendor.VendorError, "Duplicate"):
            vendor.patch_files(self.root)

    def test_patch_cannot_modify_files_outside_the_source_list(self):
        self.patch_path.write_text(self.patch_path.read_text().replace("engine.js", "outside.js"))
        before = self.installed_state()
        with self.assertRaisesRegex(vendor.VendorError, "outside the source file list"):
            vendor.execute(self.root, "update")
        self.assertEqual(before, self.installed_state())

    def test_validation_time_edits_block_installation(self):
        def edit_during_validation(*args):
            (self.root / "foliate-js/engine.js").write_text("concurrent edit\n")
        with patch.object(vendor, "validate", side_effect=edit_during_validation):
            with self.assertRaisesRegex(vendor.VendorError, "Unrecorded vendor changes"):
                vendor.execute(self.root, "update")
        self.assertEqual((self.root / "foliate-js/engine.js").read_text(), "concurrent edit\n")
        self.assertEqual(vendor.read_lock(self.root), self.lock)

    def test_install_failure_rolls_back_vendor_and_metadata(self):
        before = self.installed_state()
        stage = Path(self.temp.name) / "stage"
        stage.mkdir()
        (stage / "engine.js").write_text("replacement\n")
        lock_path = self.root / "scripts/foliate-js-lock.json"
        rename = Path.rename
        def fail_lock_rename(path, target):
            if path.name == "new-lock.json" and target == lock_path:
                raise OSError("injected write failure")
            return rename(path, target)
        with patch.object(Path, "rename", fail_lock_rename):
            with self.assertRaisesRegex(OSError, "injected"):
                vendor.install(self.root, stage, self.lock)
        self.assertEqual(before, self.installed_state())


if __name__ == "__main__":
    unittest.main()
