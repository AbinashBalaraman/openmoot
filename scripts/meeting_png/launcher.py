#!/usr/bin/env python3
"""Trusted Linux supervisor. Imports no image library and parses no input pixels."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import select
import selectors
import signal
import stat
import subprocess
import sys
import time

CAP = 512 * 1024
ERR_CAP = 4096
WALL = 3.0
PROTOCOL = "openmoot-static-png/1"
PNG_MAGIC = bytes.fromhex("89504e470d0a1a0a")
WORKER_MOUNT = "/openmoot-png-worker.py"
LIB_PATHS = ("/usr/lib", "/usr/lib64", "/lib", "/lib64")

def overall_deadline(_signum, _frame):
    raise Blocked("launcher_deadline")

class Blocked(ValueError):
    """A fixed diagnostic safe for an operator; never includes untrusted bytes."""

def absolute_path(value):
    path = Path(value)
    if not path.is_absolute():
        raise Blocked("absolute_paths_required")
    return path.resolve(strict=True)

def executable(value):
    path = absolute_path(value)
    if not path.is_file() or not os.access(path, os.X_OK):
        raise Blocked("trusted_tool_unavailable")
    return path

def runtime_paths(args):
    root, python, package = (absolute_path(args.runtime_root), executable(args.python),
                             absolute_path(args.pillow_dir))
    private_roots = ("/", "/usr", "/lib", "/lib64", "/home", "/root", "/workspace", "/tmp")
    if not root.is_dir() or str(root) in private_roots or root.is_relative_to("/home")             or root.is_relative_to("/root") or root.is_relative_to("/workspace")             or root.is_relative_to("/proc") or root.is_relative_to("/sys")             or root.is_relative_to("/dev"):
        raise Blocked("select_a_dedicated_trusted_runtime")
    if not package.is_dir() or package.name != "PIL" or not (package / "__init__.py").is_file()             or not python.is_relative_to(root) or not package.is_relative_to(root):
        raise Blocked("python_and_pillow_must_belong_to_the_runtime")
    return root, python, package

def digest_files(python, package):
    """Fingerprint the selected interpreter and Pillow package/bundled libraries."""
    roots = [(b"PIL/",package)]
    bundled = package.parent / "pillow.libs"
    if bundled.exists() or bundled.is_symlink():
        if not bundled.is_dir() or bundled.is_symlink():
            raise Blocked("unsupported_dependency_layout")
        roots.append((b"pillow.libs/",bundled))
    entries = [(b"python",python)]
    for prefix, directory in roots:
        for item in directory.rglob("*"):
            rel = item.relative_to(directory)
            if "__pycache__" in rel.parts:
                continue
            mode = item.lstat().st_mode
            if stat.S_ISDIR(mode):
                continue
            if not stat.S_ISREG(mode):
                raise Blocked("unsupported_dependency_layout")
            entries.append((prefix + rel.as_posix().encode(),item))
            if len(entries)>8192:
                raise Blocked("dependency_tree_too_large")
    overall = hashlib.sha256()
    cumulative = 0
    for name,item in sorted(entries):
        digest = hashlib.sha256()
        with item.open("rb") as source:
            for block in iter(lambda: source.read(131072), b""):
                cumulative += len(block)
                if cumulative > 256 * 1024 * 1024:
                    raise Blocked("dependency_tree_too_large")
                digest.update(block)
        overall.update(len(name).to_bytes(4,"big"))
        overall.update(name)
        overall.update(digest.digest())
    return overall.hexdigest()

def read_input():
    data = bytearray()
    fd = sys.stdin.fileno()
    end = time.monotonic() + WALL
    while len(data) <= CAP:
        remaining = end-time.monotonic()
        if remaining <= 0 or not select.select([fd],[],[],remaining)[0]:
            raise Blocked("input_deadline")
        piece = os.read(fd,min(65536,CAP+1-len(data)))
        if not piece:
            if data:
                return bytes(data)
            raise Blocked("empty_input")
        data.extend(piece)
    raise Blocked("input_cap")

def supervised(argv, data, stdout_cap, wall=WALL):
    """Bound both pipe directions and always close/reap. No shell and no environment."""
    end = time.monotonic() + wall
    child = subprocess.Popen(argv, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                             cwd="/",env={},close_fds=True,start_new_session=True)
    output, diagnostics, offset = bytearray(), bytearray(), 0
    channels = (child.stdin, child.stdout, child.stderr)
    try:
        with selectors.DefaultSelector() as selector:
            for f in channels:
                os.set_blocking(f.fileno(),False)
            if data:
                selector.register(child.stdin,selectors.EVENT_WRITE,"input")
            else:
                child.stdin.close()
            selector.register(child.stdout,selectors.EVENT_READ,"output")
            selector.register(child.stderr,selectors.EVENT_READ,"diagnostic")
            while selector.get_map():
                remaining=end-time.monotonic()
                if remaining <= 0:
                    raise Blocked("worker_deadline")
                for event,_ in selector.select(remaining):
                    f = event.fileobj
                    if event.data == "input":
                        try:
                            offset += os.write(f.fileno(),data[offset:offset+65536])
                        except BlockingIOError:
                            continue
                        except BrokenPipeError:
                            offset = len(data)
                        if offset == len(data):
                            selector.unregister(f); f.close()
                    else:
                        target,cap = (output,stdout_cap) if event.data=="output" else (diagnostics,ERR_CAP)
                        try:
                            part=os.read(f.fileno(),min(65536,cap+1-len(target)))
                        except BlockingIOError:
                            continue
                        if not part:
                            selector.unregister(f); f.close()
                        else:
                            target.extend(part)
                            if len(target)>cap:
                                raise Blocked("worker_pipe_cap")
        remaining = end-time.monotonic()
        if remaining <= 0:
            raise Blocked("worker_deadline")
        if child.wait(timeout=remaining)!=0:
            raise Blocked("sandbox_or_decoder_rejected")
        return bytes(output)
    except subprocess.TimeoutExpired:
        raise Blocked("worker_deadline") from None
    finally:
        # Do this on error even if the leader already exited: another process
        # might still hold a pipe. Outer group + bubblewrap's PID namespace
        # and die-with-parent cover the two intentionally separate sessions.
        if child.returncode is None:
            try:
                os.killpg(child.pid,signal.SIGKILL)
            except ProcessLookupError:
                pass
            child.wait()
        for f in channels:
            f.close()

def launch_args(args, paths, mode):
    root, python, package = paths
    prlimit, unshare, bwrap = map(executable,(args.prlimit,args.unshare,args.bwrap))
    script = Path(__file__).resolve().with_name("worker.py")
    if not script.is_file():
        raise Blocked("worker_unavailable")
    argv=[str(prlimit),"--as=268435456","--cpu=2","--core=0","--nofile=32","--",
          str(unshare),"--user","--map-root-user","--net",
          str(bwrap),"--unshare-user","--unshare-pid","--unshare-ipc","--unshare-uts",
          "--die-with-parent","--new-session","--disable-userns","--clearenv","--chdir","/"]
    for path in LIB_PATHS:
        if Path(path).is_dir():
            argv.extend(("--ro-bind",path,path))
    argv.extend(("--ro-bind",str(root),str(root),"--ro-bind",str(script),WORKER_MOUNT,"--",
                 str(python),"-I","-B","-X","pycache_prefix=/openmoot-disabled-cache",WORKER_MOUNT,
                 mode,str(package),args.pillow_version,args.zlib_version))
    return argv

def parse(argv=None):
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument("mode",choices=("fingerprint","preflight","normalize"))
    for name in ("runtime-root","python","pillow-dir"):
        p.add_argument("--"+name,required=True)
    for name in ("bwrap","unshare","prlimit","dependency-sha256","pillow-version","zlib-version"):
        p.add_argument("--"+name)
    return p.parse_args(argv)

def main():
    try:
        args=parse()
        if not sys.platform.startswith("linux"):
            raise Blocked("linux_sandbox_required")
        signal.signal(signal.SIGALRM,overall_deadline)
        signal.alarm(12)
        paths=runtime_paths(args)
        result=digest_files(paths[1],paths[2])
        if args.mode=="fingerprint":
            # Not provenance: compare against independently trusted packaging.
            print(result)
            return 0
        if not all((args.bwrap,args.unshare,args.prlimit,args.dependency_sha256,
                    args.pillow_version,args.zlib_version)):
            raise Blocked("operator_approval_required")
        if not re.fullmatch(r"[0-9a-f]{64}",args.dependency_sha256) or result!=args.dependency_sha256:
            raise Blocked("dependency_pin_mismatch")
        if not all(re.fullmatch(r"[0-9][A-Za-z0-9.+-]{0,31}",v)
                   for v in (args.pillow_version,args.zlib_version)):
            raise Blocked("concrete_decoder_versions_required")
        expected={"protocol":PROTOCOL,"pillow":args.pillow_version,"zlib":args.zlib_version}
        probe=supervised(launch_args(args,paths,"preflight"),b"",1024)
        if json.loads(probe)!=expected:
            raise Blocked("sandbox_preflight_failed")
        if args.mode=="preflight":
            print(json.dumps(expected,separators=(",",":")))
        else:
            try:
                out=supervised(launch_args(args,paths,"normalize"),read_input(),CAP)
            except Blocked as rejected:
                if str(rejected) in ("sandbox_or_decoder_rejected","worker_deadline","worker_pipe_cap"):
                    print("png_normalization_rejected",file=sys.stderr)
                    return 3
                raise
            # Framing only; decode and canonicalization are exclusively in the worker.
            if not out.startswith(PNG_MAGIC) or len(out)<33:
                raise Blocked("invalid_worker_envelope")
            sys.stdout.buffer.write(out)
        return 0
    except (Blocked,OSError,ValueError,subprocess.SubprocessError) as error:
        # No input, Pillow diagnostics, paths or unexpected exception strings leave this boundary.
        print(str(error) if isinstance(error,Blocked) else "png_worker_unavailable",file=sys.stderr)
        return 2
    finally:
        if hasattr(signal,"alarm"):
            signal.alarm(0)

if __name__=="__main__":
    raise SystemExit(main())
