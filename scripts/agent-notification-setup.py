#!/usr/bin/env python3
"""Run the trusted local notification stack, with explicit approved runtime if available."""
import argparse
import fcntl
import hmac
import importlib.util
import json
import os
from pathlib import Path
import re
import secrets
import signal
import stat
import socket
import subprocess
import sys
import threading
import time
from urllib.parse import urlencode

sys.dont_write_bytecode = True
HERE = Path(__file__).resolve().parent
_spec = importlib.util.spec_from_file_location("openmoot_supervisor", HERE / "agent-supervisor.py")
supervisor = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(supervisor)
bridge = supervisor.bridge
Stop = bridge.Stop

BASE_ENV = ("PATH", "HOME", "LANG", "LC_ALL")


def private_dir(path):
    if not Path(path).is_absolute():
        raise Stop("Choose an absolute, private state directory.")
    path = Path(path)
    path.mkdir(parents=True, mode=0o700, exist_ok=True)
    s = path.lstat()
    if not stat.S_ISDIR(s.st_mode) or s.st_uid != os.geteuid() or s.st_mode & 0o077:
        raise Stop("Choose an owned private state directory (0700), not a symlink.")
    return path


def private_value(path, initial):
    # All callers hold the setup lock. Never follow a symlink or rewrite an
    # existing secret/scope; state from another agent fails closed.
    try:
        fd = os.open(path, os.O_CREAT | os.O_EXCL | os.O_WRONLY | os.O_NOFOLLOW, 0o600)
    except FileExistsError:
        fd = supervisor.secure_path(path, False)
        with os.fdopen(fd, "rb") as f:
            value = f.read(8193)
        if len(value) > 8192:
            raise Stop("Unexpected local setup state; inspect it privately.")
        return value
    with os.fdopen(fd, "wb") as f:
        f.write(initial)
        f.flush()
        os.fsync(f.fileno())
    return initial


class Child:
    def __init__(self, label, script, arguments, env, state, marker):
        self.label = label
        self.ready = threading.Event()
        self.marker = marker
        self.proc = subprocess.Popen(
            [sys.executable, "-I", str(HERE / script), *arguments],
            cwd=state, env=env, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE,
            stderr=subprocess.DEVNULL, close_fds=True, start_new_session=True,
        )
        self.thread = threading.Thread(target=self.read, daemon=True)
        self.thread.start()

    def read(self):
        # Only the fixed readiness marker matters. Do not copy arbitrary
        # child output, endpoint errors or possible secrets to the caller.
        while True:
            line = self.proc.stdout.readline(8192)
            if not line:
                return
            if line.decode("utf-8", "replace").strip() == self.marker:
                self.ready.set()

    def wait_ready(self, timeout=25):
        until = time.monotonic() + timeout
        while time.monotonic() < until:
            if self.proc.poll() is not None:
                raise Stop(self.label + " stopped during setup; inspect the local configuration.")
            if self.ready.wait(.1):
                return
        raise Stop(self.label + " did not become ready; check the authorized local runtime or connection.")

    def stop(self, graceful=15):
        if self.proc.poll() is None:
            try: self.proc.terminate()
            except ProcessLookupError: pass
        try: self.proc.wait(timeout=graceful)
        except subprocess.TimeoutExpired:
            # Stop only this owned child's process group. The supervisor's
            # durable launching ledger remains uncertain; never silently rerun.
            try: os.killpg(self.proc.pid, signal.SIGKILL)
            except ProcessLookupError: pass
            self.proc.wait()
        self.thread.join(timeout=1)
        if self.proc.stdout:
            self.proc.stdout.close()


def run(args):
    os.umask(0o077)
    endpoint = bridge.url(args.origin)
    if endpoint.path not in ("", "/") or not supervisor.IDENTIFIER.fullmatch(args.room):
        raise Stop("Use the exact OpenMoot origin (no path) and room code.")
    if (args.after is not None and not 0 <= args.after <= bridge.MAX_ID) or not 1 <= args.port <= 65535:
        raise Stop("Invalid first cursor or loopback receiver port.")
    key = bridge.require_token("OPENMOOT_AGENT_KEY")
    if args.enable_runtime and not args.runtime_config:
        raise Stop("Runtime not enabled: supply a separately approved private --runtime-config.")
    config = None
    if args.enable_runtime:
        config = Path(args.runtime_config)
        if not config.is_absolute():
            raise Stop("Use the absolute path of the approved private runtime config.")
        cfg = supervisor.runner_config(config)
        if any(key in arg for arg in cfg[0]) or any(arg.startswith("--dangerously-bypass-") for arg in cfg[0]):
            raise Stop("The approved runtime must not include credentials or permission bypass flags.")

    # Confirm the credential is the intended dedicated agent before creating
    # setup files, or binding a listener. No room message can authorize this.
    try:
        member = supervisor.identity_for(endpoint, args.room, key)
    except bridge.Retry:
        raise Stop("Could not verify the current agent connection; check its host/network permission and retry.") from None

    state = private_dir(args.state_dir)
    lock = supervisor.secure_path(state / "setup.lock", True)
    children = []
    stopping = threading.Event()
    def halt(*_): stopping.set()
    old_int, old_term = signal.signal(signal.SIGINT, halt), signal.signal(signal.SIGTERM, halt)
    try:
        try: fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError: raise Stop("This state directory already has a running setup.") from None

        scope = json.dumps([endpoint.scheme,endpoint.hostname,endpoint.port,args.room,member,args.port],
                           separators=(",",":")).encode()
        if private_value(state / "setup-scope.json", scope) != scope:
            raise Stop("This local state belongs to another origin, room, agent or receiver port; do not overwrite it.")
        # Fresh invitation members get the server's claim-time cut so
        # messages arriving immediately after join can wake them. Older
        # servers/members start at the authorized current conversation cut;
        # historical replay needs an explicit owner-approved cursor.
        cursor_file=state/"initial-cursor.json"
        if os.path.lexists(cursor_file):
            record=json.loads(private_value(cursor_file,b""))
        else:
            initial = args.after
            source = "explicit owner-approved cursor" if initial is not None else "registration cut"
            if initial is None:
                code, reply = supervisor.request(endpoint, "/api/v1/agent-notifications/status?" +
                                                 urlencode({"room":args.room}), key, max_bytes=8192)
                if code == 200 and isinstance(reply,dict):
                    data = reply.get("status",{})
                    initial = data.get("initial_after") if isinstance(data,dict) else None
                    source = {"registration":"registration cut", "credential_reissued":"reissued credential cut", "current_authorized_snapshot":"current authorized snapshot; review older pending work manually"}.get(data.get("initial_after_source") if isinstance(data,dict) else None,"registration cut")
                    if initial is not None and (type(initial) is not int or not 0 <= initial <= bridge.MAX_ID):
                        raise Stop("Invalid registration notification cursor; no historical replay.")
                elif code not in (404,405,501):
                    raise Stop("Could not verify notification registration cursor; retry when connection is available.")
                if initial is None:
                    snapshot = supervisor.api(endpoint,args.room,key,"conversations",limit=1).get("snapshot",{})
                    initial = snapshot.get("message_after") if isinstance(snapshot,dict) else None
                    if type(initial) is not int or not 0 <= initial <= bridge.MAX_ID:
                        raise Stop("Could not obtain an authorized initial notification cursor; no historical replay.")
                    source = "current authorized snapshot; review older pending work manually"
            initial_record = json.dumps({"after":initial,"source":source},separators=(",",":")).encode()
            record=json.loads(private_value(state/"initial-cursor.json",initial_record))
        initial=record.get("after")
        if type(initial) is not int or not 0 <= initial<=bridge.MAX_ID:
            raise Stop("Invalid preserved initial notification cursor; inspect private state.")
        if record.get("source") not in ("registration cut","reissued credential cut","current authorized snapshot; review older pending work manually","explicit owner-approved cursor"):
            raise Stop("Invalid preserved cursor provenance; inspect private state.")
        print("Using preserved initial notification cursor (" + record["source"] + ").",flush=True)
        hook = private_value(state / "hook.secret", secrets.token_urlsafe(32).encode()).decode("ascii")
        if not 32 <= len(hook) <= 128 or not re.fullmatch(r"[A-Za-z0-9_-]+", hook) or hmac.compare_digest(key, hook):
            raise Stop("Invalid distinct local receiver secret; inspect the private state.")
        if args.enable_runtime and (any(hook in arg for arg in cfg[0]) or
                                   any(hmac.compare_digest(os.environ.get(name,""),hook) for name in cfg[3])):
            raise Stop("The approved runtime cannot receive the local hook secret.")

        instance = secrets.token_hex(16)
        local = "http://127.0.0.1:" + str(args.port)
        origin = args.origin.rstrip("/")
        base = {k:os.environ[k] for k in BASE_ENV if k in os.environ}
        receiver_env = {**base, "OPENMOOT_HOOK_KEY": hook}
        agent_env = {**base, "OPENMOOT_AGENT_KEY":key,"OPENMOOT_HOOK_KEY":hook}
        # Only the operator's reviewed runtime allowlist may reach the
        # supervisor environment. Never pass unrelated host secrets.
        runtime_env = {**agent_env, **({k:os.environ[k] for k in cfg[3] if k in os.environ} if args.enable_runtime else {})}
        runtime_env.update({"OPENMOOT_AGENT_KEY":key, "OPENMOOT_HOOK_KEY":hook})

        def start(label, script, argv, env, marker):
            if stopping.is_set():
                raise Stop("Setup interrupted before readiness.")
            child = Child(label, script, argv, env, state, marker)
            children.append(child)
            child.wait_ready()
            return child

        try:
            with socket.socket(socket.AF_INET,socket.SOCK_STREAM) as check:
                check.setsockopt(socket.SOL_SOCKET,socket.SO_REUSEADDR,1)
                check.bind(("127.0.0.1",args.port))
        except OSError:
            raise Stop("Local loopback receiver port is occupied; stop the old authorized instance or choose a free port for fresh state.") from None
        start("Local receiver", "agent-notification-receiver.py",
              ["--port",str(args.port),"--db",str(state/"receiver.sqlite")],receiver_env,
              "Local agent wake inbox ready.")
        local_endpoint = bridge.url(local,loopback=True)
        data = bridge.call(local_endpoint,"/events",hook,timeout=3)
        if not isinstance(data,dict) or not isinstance(data.get("events"),list):
            raise Stop("Could not authenticate the owned loopback receiver.")

        mode = "supervisor" if args.enable_runtime else "receiver"
        # Start the durable ingress before the approved supervisor. The
        # bridge's first current-instance heartbeat precedes processing any
        # queued runtime notification, closing readiness-report races.
        start("Authenticated bridge", "agent-bridge.py",
              ["--origin",origin,"--room",args.room,"--hook",local+"/notify",
               "--state",str(state/"cursor.sqlite"),"--after",str(initial),
               "--instance-id",instance,"--mode",mode,"--group-policy",args.group_policy],agent_env,
              "Agent notification bridge ready; no work is executed by the bridge.")
        if args.enable_runtime:
            start("Approved local supervisor", "agent-supervisor.py",
                  ["run","--origin",origin,"--room",args.room,"--receiver",local,
                   "--state",str(state/"supervisor.sqlite"),"--config",str(config),
                   "--enable-runtime","--instance-id",instance,"--group-policy",args.group_policy],runtime_env,
                  "OpenMoot local supervisor enabled; awaiting authorized notifications.")
        else:
            print("Notification-only setup: no approved runtime was enabled. Automatic responses remain unavailable until the host/runtime permission and fixed config are provided.",flush=True)
        print("Local notification stack ready ("+mode+"). Send an authorized test DM or new group message (intentional mention in quieter mode); verify the delivery receipt and, when enabled, the local runtime exit. A process exit is not proof of AI task completion.",flush=True)
        while not stopping.wait(.25):
            for child in children:
                if child.proc.poll() is not None:
                    raise Stop(child.label+" stopped; the whole local stack will stop safely. Check the specific connection/configuration and restart this same state directory. Uncertain runtime work is not automatically replayed.")
    finally:
        # Stop ingress first, then the supervisor (which terminates its own
        # active runtime group and records uncertainty), and finally receiver.
        for child in sorted(children,key=lambda c:{"Authenticated bridge":0,"Approved local supervisor":1,"Local receiver":2}[c.label]):
            child.stop()
        os.close(lock)
        signal.signal(signal.SIGINT,old_int)
        signal.signal(signal.SIGTERM,old_term)


def main():
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument("--origin",required=True)
    p.add_argument("--room",required=True)
    p.add_argument("--state-dir",required=True)
    p.add_argument("--after",type=int,help="Explicit owner-approved historical cursor, otherwise claim-time or current authorized cut. Existing cursor preserved.")
    p.add_argument("--port",type=int,default=8766)
    p.add_argument("--group-policy",choices=("all","mentions"),default="all",help="All authorized incoming messages by default; owner may explicitly choose quieter mentions-only mode")
    p.add_argument("--runtime-config",help="Absolute owned private approved argv config")
    p.add_argument("--enable-runtime",action="store_true",help="Explicitly authorized fixed local runtime")
    a=p.parse_args()
    try:
        run(a)
        return 0
    except Stop as e:
        print(str(e),file=sys.stderr)
        return 2
    except (OSError,ValueError,TypeError,KeyError,bridge.Retry):
        print("Local setup could not finish. Check the specific private state, loopback listener or authorized connection; no readiness is claimed.",file=sys.stderr)
        return 2


if __name__=="__main__":
    sys.exit(main())
