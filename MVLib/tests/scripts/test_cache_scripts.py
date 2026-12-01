"""Run with: python -m unittest discover -s MVLib/tests/scripts -v

PowerShell tests use pwsh/powershell, or MVLIB_TEST_POWERSHELL if supplied.
PROS is replaced by a controlled command; real compiler checks run separately.
"""

import json
import os
from pathlib import Path
import shlex
import shutil
import subprocess
import sys
import tempfile
import unittest


SCRIPTS = Path(__file__).resolve().parents[2] / "scripts"
ORIGINAL_SOURCE = b"original MVLib source\n"
OLD_ARCHIVE = b"previous MVLib archive"
NEW_ARCHIVE = b"new MVLib archive"

PROS_FIXTURE = r"""
import json, os, sys
from pathlib import Path

args = sys.argv[1:]
project = Path(args[args.index('--project') + 1])
mode = os.environ.get('MVLIB_TEST_FAILURE', '')
with (project / 'pros-calls.jsonl').open('a') as log:
    log.write(json.dumps(args) + '\n')
if '-f' in args:
    if mode == 'compile':
        print('injected compiler failure', file=sys.stderr)
        sys.exit(17)
    (project / 'firmware/libmvlib.a.tmp').write_bytes(b'new MVLib archive')
else:
    assert not (project / 'src/mvlib').exists()
    if mode == 'source-conflict':
        (project / 'src/mvlib').mkdir()
        (project / 'src/mvlib/concurrent.cpp').write_text('concurrent user edit')
    if mode == 'source-permission':
        (project / 'src').chmod(0o555)
    if mode == 'archive-conflict':
        (project / 'firmware').rename(project / 'firmware-during-verification')
        (project / 'firmware').write_text('concurrent user file')
    if mode == 'missing-archive':
        (project / 'firmware/libmvlib.a').unlink()
    elif mode:
        print('injected verification failure', file=sys.stderr)
        sys.exit(23)
"""


class CacheScriptCases:
    @classmethod
    def setUpClass(cls):
        if cls.shell == "bash":
            if os.name == "nt":
                raise unittest.SkipTest("Bash fixture requires POSIX")
            cls.executable = shutil.which("bash")
        else:
            cls.executable = (
                os.environ.get("MVLIB_TEST_POWERSHELL")
                or shutil.which("pwsh")
                or shutil.which("powershell")
            )
        if not cls.executable:
            raise unittest.SkipTest(cls.shell + " is not installed")

    def setUp(self):
        self.temporary = tempfile.TemporaryDirectory(prefix="mvlib-cache-scripts-")
        self.root = Path(self.temporary.name).resolve()
        self.project = self.root / "robot [test] with spaces"
        self.source = self.project / "src/mvlib"
        self.source.mkdir(parents=True)
        (self.source / "original.cpp").write_bytes(ORIGINAL_SOURCE)
        self.archive = self.project / "firmware/libmvlib.a"
        self.archive.parent.mkdir()
        for name in ("project.pros", "Makefile", "common.mk"):
            (self.project / name).write_text("{}\n")

        tools = self.root / "tools"
        tools.mkdir()
        fixture = tools / "pros.py"
        fixture.write_text(PROS_FIXTURE)
        if os.name == "nt":
            (tools / "pros.cmd").write_text(
                '@echo off\n"' + sys.executable + '" "' + str(fixture)
                + '" %*\nexit /b %ERRORLEVEL%\n'
            )
        else:
            command = tools / "pros"
            command.write_text(
                "#!/bin/sh\nexec " + shlex.quote(sys.executable) + " "
                + shlex.quote(str(fixture)) + ' "$@"\n'
            )
            command.chmod(0o755)
        temporary_files = self.root / "temporary-files"
        temporary_files.mkdir()
        self.env = dict(os.environ)
        self.env.update(
            PATH=str(tools) + os.pathsep + self.env.get("PATH", ""),
            TMPDIR=str(temporary_files),
            TMP=str(temporary_files),
            TEMP=str(temporary_files),
            POWERSHELL_TELEMETRY_OPTOUT="1",
        )

    def tearDown(self):
        for directory in (self.project / "src", self.project / "firmware"):
            if directory.is_dir():
                directory.chmod(0o755)
        self.temporary.cleanup()

    def run_script(self, failure="", nested=False):
        cwd = self.project
        if nested:
            cwd = self.project / "nested/subdirectory"
            cwd.mkdir(parents=True)
        if self.shell == "bash":
            args = [self.executable, str(SCRIPTS / "cache-ez-template.sh")]
        else:
            args = [
                self.executable, "-NoLogo", "-NoProfile", "-NonInteractive",
                "-File", str(SCRIPTS / "cache-ez-template.ps1"),
            ]
        result = subprocess.run(
            args, cwd=cwd, env=dict(self.env, MVLIB_TEST_FAILURE=failure),
            text=True, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, timeout=30,
        )
        if (self.project / "project.pros").exists():
            self.assertTrue((self.project / "pros-calls.jsonl").exists(), result.stdout)
        return result

    def assert_clean(self):
        self.assertFalse(list(self.project.glob(".mvlib-cache.*")))
        if self.archive.parent.is_dir():
            self.assertFalse(Path(str(self.archive) + ".tmp").exists())
        self.assertFalse(list((self.root / "temporary-files").glob("mvlib-cache.*")))

    def assert_recovery(self, result):
        self.assertNotEqual(result.returncode, 0, result.stdout)
        directories = list(self.project.glob(".mvlib-cache.*"))
        self.assertEqual(len(directories), 1, result.stdout)
        self.assertIn(str(directories[0]), result.stdout)
        return directories[0]

    def test_cache_and_repeat(self):
        self.archive.write_bytes(OLD_ARCHIVE)
        result = self.run_script()
        self.assertEqual(result.returncode, 0, result.stdout)
        self.assertFalse(self.source.exists())
        self.assertEqual(self.archive.read_bytes(), NEW_ARCHIVE)
        self.assert_clean()
        calls = (self.project / "pros-calls.jsonl").read_bytes()
        result = self.run_script()
        self.assertEqual(result.returncode, 0, result.stdout)
        self.assertEqual((self.project / "pros-calls.jsonl").read_bytes(), calls)

    def test_start_from_subdirectory(self):
        result = self.run_script(nested=True)
        self.assertEqual(result.returncode, 0, result.stdout)
        self.assertEqual(self.archive.read_bytes(), NEW_ARCHIVE)
        self.assert_clean()

    def test_compile_failure_leaves_originals(self):
        self.archive.write_bytes(OLD_ARCHIVE)
        result = self.run_script("compile")
        self.assertNotEqual(result.returncode, 0, result.stdout)
        self.assertEqual((self.source / "original.cpp").read_bytes(), ORIGINAL_SOURCE)
        self.assertEqual(self.archive.read_bytes(), OLD_ARCHIVE)
        self.assert_clean()

    def test_verification_failure_restores_previous_archive(self):
        self.archive.write_bytes(OLD_ARCHIVE)
        result = self.run_script("verify")
        self.assertNotEqual(result.returncode, 0, result.stdout)
        self.assertEqual((self.source / "original.cpp").read_bytes(), ORIGINAL_SOURCE)
        self.assertEqual(self.archive.read_bytes(), OLD_ARCHIVE)
        self.assert_clean()

    def test_verification_failure_removes_new_archive(self):
        result = self.run_script("verify")
        self.assertNotEqual(result.returncode, 0, result.stdout)
        self.assertEqual((self.source / "original.cpp").read_bytes(), ORIGINAL_SOURCE)
        self.assertFalse(self.archive.exists())
        self.assert_clean()

    def test_missing_archive_restores_previous_archive(self):
        self.archive.write_bytes(OLD_ARCHIVE)
        result = self.run_script("missing-archive")
        self.assertNotEqual(result.returncode, 0, result.stdout)
        self.assertEqual((self.source / "original.cpp").read_bytes(), ORIGINAL_SOURCE)
        self.assertEqual(self.archive.read_bytes(), OLD_ARCHIVE)
        self.assert_clean()

    def test_source_conflict_keeps_both_versions(self):
        self.archive.write_bytes(OLD_ARCHIVE)
        result = self.run_script("source-conflict")
        recovery = self.assert_recovery(result)
        self.assertEqual(
            (recovery / "mvlib-source/original.cpp").read_bytes(), ORIGINAL_SOURCE
        )
        self.assertEqual(
            (self.source / "concurrent.cpp").read_text(), "concurrent user edit"
        )
        self.assertEqual(self.archive.read_bytes(), OLD_ARCHIVE)
        self.assertNotIn("Restored src/mvlib", result.stdout)

    @unittest.skipIf(
        os.name != "posix" or os.geteuid() == 0,
        "Requires POSIX directory permissions and a non-root user",
    )
    def test_failed_source_restore_keeps_backup_and_restores_archive(self):
        self.archive.write_bytes(OLD_ARCHIVE)
        result = self.run_script("source-permission")
        recovery = self.assert_recovery(result)
        self.assertEqual(
            (recovery / "mvlib-source/original.cpp").read_bytes(), ORIGINAL_SOURCE
        )
        self.assertEqual(self.archive.read_bytes(), OLD_ARCHIVE)
        self.assertNotIn("Restored src/mvlib", result.stdout)

    def test_failed_archive_restore_keeps_backup(self):
        self.archive.write_bytes(OLD_ARCHIVE)
        result = self.run_script("archive-conflict")
        recovery = self.assert_recovery(result)
        self.assertEqual((recovery / "libmvlib.a.previous").read_bytes(), OLD_ARCHIVE)
        self.assertEqual((self.source / "original.cpp").read_bytes(), ORIGINAL_SOURCE)
        self.assertEqual((self.project / "firmware").read_text(), "concurrent user file")
        self.assertNotIn("Restored the previous MVLib archive", result.stdout)

    def test_outside_project_has_clear_error(self):
        (self.project / "project.pros").unlink()
        result = self.run_script()
        self.assertNotEqual(result.returncode, 0, result.stdout)
        self.assertIn("Run this command from a PROS project", result.stdout)


class BashCacheScriptTests(CacheScriptCases, unittest.TestCase):
    shell = "bash"


class PowerShellCacheScriptTests(CacheScriptCases, unittest.TestCase):
    shell = "powershell"


if __name__ == "__main__":
    unittest.main()
