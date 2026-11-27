"""tests/os_support.py: the capability probes answer from what the system does, and decorators skip on that answer."""
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import types
import unittest
from unittest import mock

from tests import os_support


def skipped(decorator):
    """The skip reason `decorator` gives a test, or None when it leaves the test running."""
    @decorator
    def test():
        pass
    return getattr(test, "__unittest_skip_why__", None) if getattr(test, "__unittest_skip__", False) else None


class CanSymlinkTests(unittest.TestCase):
    def can_symlink_with(self, refuse_files):
        real = os.symlink

        def symlink(source, link, target_is_directory=False):
            if refuse_files and not target_is_directory:
                raise OSError("a privilege is required")
            return real(source, link, target_is_directory=target_is_directory)

        os_support.can_symlink.cache_clear()
        try:
            with mock.patch.object(os_support.os, "symlink", symlink):
                return os_support.can_symlink()
        finally:
            os_support.can_symlink.cache_clear()

    def test_a_refused_file_symlink_fails_the_probe_though_a_directory_one_works(self):
        self.assertFalse(self.can_symlink_with(refuse_files=True))

    def test_both_kinds_of_symlink_passing_succeeds_the_probe(self):
        self.assertTrue(self.can_symlink_with(refuse_files=False))


class NeedsCommandTests(unittest.TestCase):
    def test_an_existing_command_runs_the_test_and_a_missing_one_skips_it(self):
        python = Path(sys.executable)
        with mock.patch.dict(os.environ, PATH=str(python.parent)):
            self.assertIsNone(skipped(os_support.needs_command(python.name)))
            self.assertEqual(skipped(os_support.needs_command("no-such-command-6060")), "needs no-such-command-6060")
            self.assertEqual(skipped(os_support.needs_command("no-such-command-6060", "because")), "because")


class Ed25519OpenSSLTests(unittest.TestCase):
    def probe(self, openssl=None):
        """has_ed25519_openssl on a PATH holding only an `openssl` stub script with this body (none when None)."""
        with tempfile.TemporaryDirectory() as directory:
            if openssl is not None:
                stub = Path(directory, "openssl")
                stub.write_text("#!/bin/sh\n" + openssl)
                stub.chmod(0o755)
            os_support.has_ed25519_openssl.cache_clear()
            try:
                return os_support.has_ed25519_openssl(directory)
            finally:
                os_support.has_ed25519_openssl.cache_clear()

    @os_support.needs_command("sh")
    def test_only_an_openssl_that_exits_cleanly_with_a_key_passes(self):
        self.assertFalse(self.probe("exit 1\n"))
        self.assertFalse(self.probe("printf key; exit 1\n"))
        self.assertFalse(self.probe("exit 0\n"))
        self.assertTrue(self.probe('[ "$1 $2 $3 $4 $5" = "genpkey -algorithm ed25519 -outform DER" ] && printf key\n'))

    def test_a_path_without_openssl_is_false_not_an_error(self):
        self.assertFalse(self.probe())

    @os_support.needs_ed25519_openssl()
    def test_the_decorator_runs_a_test_where_the_probe_passes(self):
        self.assertIsNone(skipped(os_support.needs_ed25519_openssl()))

    def test_the_decorator_skips_with_its_reason_where_the_probe_fails(self):
        with tempfile.TemporaryDirectory() as directory:
            self.assertEqual(skipped(os_support.needs_ed25519_openssl(directory)), "needs OpenSSL with Ed25519 support")


@unittest.skipUnless(sys.platform.startswith("linux"), "this host's answers are pinned on Linux")
class LinuxCapabilityTests(unittest.TestCase):
    def test_fcntl_and_pass_fds_are_available(self):
        self.assertTrue(os_support.has_fcntl())
        self.assertTrue(os_support.can_pass_fds())
        self.assertIsNone(skipped(os_support.needs_fcntl))
        self.assertIsNone(skipped(os_support.needs_pass_fds))


class FailingCapabilityTests(unittest.TestCase):
    def test_a_missing_fcntl_or_one_without_flock_is_false(self):
        os_support.has_fcntl.cache_clear()
        try:
            with mock.patch.dict(sys.modules, {"fcntl": None}):
                self.assertFalse(os_support.has_fcntl())
            os_support.has_fcntl.cache_clear()
            with mock.patch.dict(sys.modules, {"fcntl": types.ModuleType("fcntl")}):
                self.assertFalse(os_support.has_fcntl())
                self.assertEqual(skipped(os_support.needs_fcntl), "needs fcntl.flock")
        finally:
            os_support.has_fcntl.cache_clear()

    def test_pass_fds_is_false_when_the_child_cannot_start_or_fails_and_the_pipe_is_closed(self):
        for outcome in (ValueError("pass_fds is not supported"), NotImplementedError(), OSError("no fork"),
                        subprocess.CompletedProcess([], 1)):
            with self.subTest(outcome=outcome):
                pipes = []
                real_pipe = os.pipe

                def pipe():
                    pipes.extend(real_pipe())
                    return tuple(pipes)

                os_support.can_pass_fds.cache_clear()
                try:
                    with mock.patch.object(os_support.os, "pipe", pipe), mock.patch.object(
                            os_support.subprocess, "run",
                            side_effect=outcome if isinstance(outcome, Exception) else None,
                            return_value=None if isinstance(outcome, Exception) else outcome):
                        self.assertFalse(os_support.can_pass_fds())
                        self.assertEqual(skipped(os_support.needs_pass_fds), "needs subprocess pass_fds")
                finally:
                    os_support.can_pass_fds.cache_clear()
                for descriptor in pipes:
                    with self.assertRaises(OSError):
                        os.fstat(descriptor)


if __name__ == "__main__":
    unittest.main()
