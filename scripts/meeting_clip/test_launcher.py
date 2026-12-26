"""Standalone synthetic launcher CLI smoke; real app/browser are separate."""
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile

CAP=524288
LAUNCHER=Path(__file__).resolve().with_name("launcher.py")
PROTOCOL={"protocol":"openmoot-meeting-clip/1"}

def invoke(mode,config,body=b""):
    return subprocess.run([sys.executable,"-I","-B",str(LAUNCHER),mode,"--config",str(config)],
                          input=body,env={},cwd="/",capture_output=True,timeout=23)

def generated(ffmpeg,shape,fps,seconds,container="webm",extra=False):
    args=[ffmpeg,"-v","error","-nostdin","-f","lavfi","-i",
          f"testsrc2=size={shape}:rate={fps}:duration={seconds}","-map","0:v"]
    if extra:
        args.extend(("-map","0:v"))
    args.extend(("-c:v","libvpx","-threads","1","-deadline","realtime","-cpu-used","8","-lag-in-frames","0",
                 "-auto-alt-ref","0","-b:v","0","-crf","35","-pix_fmt","yuv420p","-an",
                 "-metadata","title=INVENTED_SOURCE_TAG", "-f",container,"pipe:1"))
    # Seekable stdout gives genuine positive duration metadata without storing bytes.
    with os.fdopen(os.memfd_create("generated-clip",os.MFD_CLOEXEC),"w+b") as sink:
        args[-1:]=["-fd","1","fd:"]
        p=subprocess.run(args,stdout=sink,stderr=subprocess.PIPE,env={},cwd="/",timeout=8)
        assert p.returncode==0 and not p.stderr
        sink.seek(0)
        raw=sink.read(CAP+1)
        assert 32<len(raw)<=CAP
        return raw

def main(config):
    first=invoke("preflight",config)
    assert (first.returncode,first.stderr)==(0,b"")
    assert json.loads(first.stdout)==PROTOCOL
    raw_config=json.loads(config.read_text())
    ffmpeg=raw_config["tools"]["ffmpeg"]["path"]
    for shape,fps,seconds in (("320x180",12,"2"),("640x360",30,"1.6"),("640x360",30,"2")):
        source=generated(ffmpeg,shape,fps,seconds)
        result=invoke("normalize",config,source)
        assert result.returncode==0, f"supported {shape} returned {result.returncode}"
        assert result.stderr==b""
        assert result.stdout.startswith(b"\x1a\x45\xdf\xa3")
        assert 32<len(result.stdout)<=CAP and result.stdout!=source
        assert b"INVENTED_SOURCE_TAG" in source and b"INVENTED_SOURCE_TAG" not in result.stdout
    for source in (b"not a clip",b"x"*(CAP+1),
                   generated(ffmpeg,"320x180",12,"2",container="matroska"),
                   generated(ffmpeg,"320x180",12,"2",extra=True),
                   generated(ffmpeg,"640x360",30,"2.2"),
                   generated(ffmpeg,"160x90",12,"2")):
        rejected=invoke("normalize",config,source)
        assert (rejected.returncode,rejected.stdout,rejected.stderr)==(3,b"",b"meeting_clip_unsupported\n")
    # In-memory simulation of a bad digest in a private disposable config file.
    with tempfile.TemporaryDirectory(prefix="openmoot-clip-launcher-") as name:
        wrong=Path(name)/"wrong.json"
        raw_config["tools"]["ffprobe"]["sha256"]="0"*64
        wrong.write_text(json.dumps(raw_config))
        blocked=invoke("preflight",wrong)
        assert (blocked.returncode,blocked.stdout,blocked.stderr)==(2,b"",b"meeting_clip_unavailable\n")
    print("PASS: exact launcher protocol, two generated profiles, six explicit refusals, and failed runtime pin.")

if __name__=="__main__":
    if len(sys.argv)!=2:
        raise SystemExit("Usage: test_launcher.py /absolute/reviewed-worker.json")
    main(Path(sys.argv[1]).resolve(strict=True))
