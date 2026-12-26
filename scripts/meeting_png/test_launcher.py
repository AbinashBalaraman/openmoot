"""Portable supervisor tests; optional actual provisioned-worker replay."""
import io
import json
import os
import random
from pathlib import Path
import subprocess
import sys
import time
import unittest
from unittest.mock import patch

import launcher

HERE = Path(__file__).resolve().parent
CONFIG = []

class Supervisor(unittest.TestCase):
    def command(self, code):
        return [sys.executable, "-I", "-B", "-c", code]

    def test_roundtrip_pipe_bytes(self):
        raw = bytes(range(256))*1536
        self.assertEqual(launcher.supervised(self.command(
            "import sys;sys.stdout.buffer.write(sys.stdin.buffer.read())"),raw,len(raw)),raw)

    def test_output_limit(self):
        with self.assertRaisesRegex(launcher.Blocked,"worker_pipe_cap"):
            launcher.supervised(self.command("import os;os.write(1,b'x'*4096)"),b"",30)

    def test_diagnostic_limit_does_not_echo_child(self):
        with self.assertRaisesRegex(launcher.Blocked,"worker_pipe_cap"):
            launcher.supervised(self.command("import os;os.write(2,b'synthetic-private-marker'*300)"),b"",1024)

    def test_nonzero_does_not_return_partial_output(self):
        with self.assertRaisesRegex(launcher.Blocked,"sandbox_or_decoder_rejected"):
            launcher.supervised(self.command("print('partial');raise SystemExit(2)"),b"",1024)

    def test_wall_clock_kills_and_reaps(self):
        start = time.monotonic()
        original = subprocess.Popen
        seen = []
        def capture(*args, **kwargs):
            child = original(*args, **kwargs)
            seen.append(child)
            return child
        with patch.object(launcher.subprocess,"Popen",capture):
            with self.assertRaisesRegex(launcher.Blocked,"worker_deadline"):
                launcher.supervised(self.command("import time;time.sleep(20)"),b"",1024,wall=.20)
        self.assertLess(time.monotonic()-start,3.0)
        self.assertEqual(len(seen),1)
        self.assertIsNotNone(seen[0].returncode)
        with self.assertRaises(ChildProcessError):
            os.waitpid(seen[0].pid,os.WNOHANG)

@unittest.skipUnless("--" in sys.argv,"supply approved sandbox fixture settings after --")
class RealWorker(unittest.TestCase):
    def run_mode(self,mode,data=b"",config=None):
        return subprocess.run([sys.executable,"-I","-B",str(HERE/"launcher.py"),mode,
                               *(CONFIG if config is None else config)],input=data,
                              capture_output=True,check=False,timeout=12)

    def with_arg(self,name,value):
        conf = list(CONFIG)
        conf[conf.index(name)+1]=value
        return conf

    def pack(self,im,**opts):
        out=io.BytesIO();im.save(out,format="PNG",**opts);return out.getvalue()

    def test_pin_and_worker_preflight_fail_closed(self):
        r=self.run_mode("preflight")
        self.assertEqual(r.returncode,0,r.stderr.decode())
        self.assertEqual(json.loads(r.stdout)["protocol"],launcher.PROTOCOL)
        r=self.run_mode("normalize",b"ignored",self.with_arg("--dependency-sha256","0"*64))
        self.assertEqual((r.returncode,r.stdout,r.stderr),(2,b"",b"dependency_pin_mismatch\n"))
        r=self.run_mode("normalize",b"ignored",self.with_arg("--pillow-version","0.0.0"))
        self.assertEqual((r.returncode,r.stdout),(2,b""))
        r=self.run_mode("normalize",b"ignored",self.with_arg("--bwrap",str(HERE/"absent")))
        self.assertEqual((r.returncode,r.stdout),(2,b""))

    def test_real_static_and_rejection_controls(self):
        # Unlike the trusted supervisor, this test uses Pillow to read known
        # outputs from its own generated images.
        from PIL import Image, PngImagePlugin
        im=Image.new("RGBA",(1080,1920),(30,10,90,180))
        info=PngImagePlugin.PngInfo();info.add_text("Comment","synthetic metadata to remove")
        r=self.run_mode("normalize",self.pack(im,pnginfo=info)+b"benign appended fixture marker")
        self.assertEqual(r.returncode,0,r.stderr.decode())
        with Image.open(io.BytesIO(r.stdout),formats=["PNG"]) as out:
            self.assertEqual(out.tobytes(),im.tobytes())
            self.assertEqual(out.info,{})
        a=Image.new("RGB",(5,5),"red")
        anim=self.pack(a,save_all=True,append_images=[Image.new("RGB",a.size,"blue")],duration=20,loop=0)
        info=PngImagePlugin.PngInfo();info.add_text("Comment","X"*100000,zip=True)
        noise=Image.frombytes("P",(1800,1024),bytes(n%4 for n in random.Random(3).randbytes(1800*1024)))
        noise.putpalette([0,1,2,255,20,15,32,180,5,4,6,240]+[0]*756)
        expansion=self.pack(noise,bits=2)
        self.assertLessEqual(len(expansion),launcher.CAP)
        samples=[b"not PNG",self.pack(a)[:38],anim,
                 self.pack(Image.new("RGB",(1921,10))),self.pack(Image.new("RGB",(1800,1800))),
                 self.pack(Image.new("I;16",(1,1))),b"X"*(launcher.CAP+1),
                 self.pack(a,pnginfo=info),expansion]
        for raw in samples:
            with self.subTest(size=len(raw)):
                blocked=self.run_mode("normalize",raw)
                self.assertIn(blocked.returncode,(2,3))
                self.assertEqual(blocked.stdout,b"")

if __name__=="__main__":
    if "--" in sys.argv:
        i=sys.argv.index("--")
        CONFIG=sys.argv[i+1:]
        sys.argv=sys.argv[:i]
    unittest.main()
