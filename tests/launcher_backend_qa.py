#!/usr/bin/env python3
"""Exercise the actual launcher with observable tool doubles, not an actual engine/container."""
import concurrent.futures
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest

LAUNCHER = Path(os.environ.get("OPENMOOT_QA_LAUNCHER", Path(__file__).resolve().parents[1] / "openmoot.sh"))
DOCKER = '''#!/bin/sh
printf 'docker %s\\n' "$*" >>"$TRACE"
case "$1 $2" in
  'compose version') exit 0;;
  'context inspect') printf '%s\\n' "${TEST_ENDPOINT:-unix:///var/run/docker.sock}";;
  'version --format') [ "$DAEMON" = up ] || exit 1; printf '%s\\n' "${TEST_VERSION:-28.0.1}";;
  'compose up') printf 'RUN:docker\\n' >>"$TRACE";;
  'info ') [ "$DAEMON" = up ];;
  *) exit 98;;
esac
'''
class Launcher(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name) / "checkout with spaces"
        self.root.mkdir()
        self.script = self.root / "openmoot.sh"
        shutil.copy2(LAUNCHER, self.script)
        self.bin = self.root / "bin"
        self.bin.mkdir()
        self.trace = self.root / "trace"
        self.trace.touch()
        self.pin = self.root / ".openmoot-backend"
        def write(path, body):
            path.write_text(body);path.chmod(0o700)
        (self.bin/"dirname").symlink_to(shutil.which("dirname"))
        write(self.bin / "docker", DOCKER)
        write(self.bin / "cargo", '#!/bin/sh\nexit "${TEST_BUILD_RC:-0}"\n')
        native = self.root / "target/release/openmoot"
        native.parent.mkdir(parents=True)
        write(native, '#!/bin/sh\nprintf "RUN:native\\n" >>"$TRACE"\n')
    def start(self, *args, daemon="up", **env):
        return subprocess.run([self.script, *args], env=dict(PATH=str(self.bin),TRACE=str(self.trace),DAEMON=daemon,**env),capture_output=True, text=True, timeout=5)
    def runs(self):
        return [s[4:] for s in self.trace.read_text().splitlines() if s.startswith("RUN:")]
    def test_native_then_install_docker(self):
        docker=self.bin/"docker";docker.rename(self.bin/"later")
        self.assertEqual(self.start().returncode,0)
        (self.bin/"later").rename(docker)
        self.assertEqual(self.start().returncode,0)
        self.assertEqual(self.runs(),["native","native"])
    def test_docker_then_outage_then_recovery(self):
        self.assertEqual(self.start().returncode,0)
        off=self.start(daemon="down")
        self.assertNotEqual(off.returncode,0)
        self.assertIn("Docker",off.stderr)
        self.assertEqual(self.start().returncode,0)
        self.assertEqual(self.runs(),["docker","docker"])
    def test_unmarked_unavailable_docker(self):
        off=self.start(daemon="down")
        self.assertNotEqual(off.returncode,0)
        self.assertIn("explicitly",off.stderr)
        self.assertFalse(self.pin.exists())
        self.assertEqual(self.runs(),[])
    def test_explicit_legacy_docker_adoption(self):
        self.assertEqual(self.start("docker").returncode,0)
        self.assertEqual(self.pin.read_text(),"docker\n")
    @unittest.skipIf(os.geteuid()==0,"root cannot model ordinary checkout permissions")
    def test_readonly_checkout(self):
        self.root.chmod(0o500)
        try:
            self.assertNotEqual(self.start("native").returncode,0)
            self.assertEqual(self.runs(),[])
        finally:
            self.root.chmod(0o700)
    def test_custom_path_pin(self):
        path=str(self.root/"room one")
        self.assertEqual(self.start("native",OPENMOOT_DATA_DIR=path).returncode,0)
        self.assertEqual(self.pin.read_text().splitlines(),["native",path])
        self.assertEqual(self.start().returncode,0)
        self.assertNotEqual(self.start(OPENMOOT_DATA_DIR=str(self.root/"room two")).returncode,0)
        self.assertEqual(self.runs(),["native","native"])
    def test_conflicting_native_locations_race(self):
        def launch(i):
            return self.start("native",OPENMOOT_DATA_DIR=str(self.root/str(i)))
        with concurrent.futures.ThreadPoolExecutor(2) as pool:
            outcomes=list(pool.map(launch, [1,2]))
        self.assertEqual(sum(r.returncode==0 for r in outcomes),1)
        self.assertEqual(self.runs(),["native"])
    def test_explicit_mismatch(self):
        self.assertEqual(self.start("native").returncode,0)
        self.assertNotEqual(self.start("docker").returncode,0)
        self.assertEqual(self.runs(),["native"])
    def test_old_native_data(self):
        (self.root/"data").mkdir()
        self.assertEqual(self.start().returncode,0)
        self.assertEqual(self.runs(),["native"])
    def test_native_env(self):
        self.assertEqual(self.start(OPENMOOT_DATA_DIR=str(self.root/"other")).returncode,0)
        self.assertEqual(self.runs(),["native"])
    def test_no_remote_daemon_contact(self):
        self.assertEqual(self.start(TEST_ENDPOINT="ssh://example.invalid").returncode,0)
        lines=self.trace.read_text()
        self.assertNotIn("docker version",lines)
        self.assertNotIn("docker info",lines)
        self.assertEqual(self.runs(),["native"])
    def test_old_docker_native_fallback(self):
        self.assertEqual(self.start(TEST_VERSION="27.5.0").returncode,0)
        self.assertEqual(self.runs(),["native"])
    def test_explicit_docker_never_falls_back(self):
        self.assertNotEqual(self.start("docker",TEST_VERSION="27.5.0").returncode,0)
        self.assertFalse(self.pin.exists())
        self.assertEqual(self.runs(),[])
    def test_native_build_failure_does_not_pin(self):
        self.assertNotEqual(self.start("native",TEST_BUILD_RC="3").returncode,0)
        self.assertFalse(self.pin.exists())
        self.assertEqual(self.runs(),[])
    def test_invalid_or_symlink_marker(self):
        self.pin.write_text("invalid\n")
        self.assertNotEqual(self.start().returncode,0)
        self.pin.unlink(); other=self.root/"untouched";other.write_text("docker\n")
        self.pin.symlink_to(other)
        self.assertNotEqual(self.start().returncode,0)
        self.assertEqual(other.read_text(),"docker\n")
        self.assertEqual(self.runs(),[])
    def test_distinct_first_launches(self):
        with concurrent.futures.ThreadPoolExecutor(2) as pool:
            outcomes=list(pool.map(self.start, ["docker","native"]))
        self.assertEqual(sum(r.returncode==0 for r in outcomes),1)
        self.assertEqual(self.runs(),[self.pin.read_text().splitlines()[0]])
    def test_explicit_native_settings_not_silently_ignored(self):
        self.assertEqual(self.start("docker").returncode,0)
        self.assertNotEqual(self.start(OPENMOOT_OAUTH_CONFIG="/unused/config").returncode,0)
        self.assertEqual(self.runs(),["docker"])
if __name__=="__main__":
    unittest.main()
