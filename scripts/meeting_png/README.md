# Optional static meeting PNG worker (Linux)

A separately supervised optional PNG verifier/re-encoder and native REST
adapter. Text notes and download-only attachments remain the defaults.
Running this optional worker locally is not proof that a hosted or desktop
deployment supports the necessary Linux sandbox.

## Explicit operator preflight

Use only already provisioned, trusted Linux prlimit, unshare and bubblewrap,
with user/network and nested PID/IPC/UTS namespaces and bubblewrap's
--disable-userns. Select a narrow, immutable Python installation with a vetted
Pillow package directly inside that runtime. Keep room data and credentials
out of that installation. The worker does not install or update packages.

The launcher takes absolute paths for the trusted commands, Python, runtime
root and its PIL directory. Never let a room, request or browser choose those
paths. Standard system library paths (/usr/lib, /usr/lib64, /lib, /lib64, when
present), the selected runtime and the worker script are mounted read-only.
The worker has no workspace, home, room database, host environment, named file
from a room, or network from the host. It uses no shell or outside resolver.

Fingerprint an already vetted dependency set:

    python3 -I -B scripts/meeting_png/launcher.py fingerprint \
      --runtime-root /trusted/png-runtime \
      --python /trusted/png-runtime/bin/python3 \
      --pillow-dir /trusted/png-runtime/lib/pythonX.Y/site-packages/PIL

The printed SHA-256 covers the selected interpreter, Pillow package files and
adjacent pillow.libs when present. Python bytecode caches are not used. This
checks identity, not origin or security. Confirm provenance separately using
approved packaging, match an independently trusted digest, audit the remaining
Python and system runtime libraries, prevent concurrent changes to the runtime,
and review official security updates. Do not approve a package because this
tool printed its digest. No automatic pin refresh occurs.

Supply the approved digest and exact Pillow/zlib versions:

    python3 -I -B scripts/meeting_png/launcher.py preflight \
      --runtime-root /trusted/png-runtime \
      --python /trusted/png-runtime/bin/python3 \
      --pillow-dir /trusted/png-runtime/lib/pythonX.Y/site-packages/PIL \
      --dependency-sha256 APPROVED_SHA256 \
      --pillow-version APPROVED_PILLOW_VERSION --zlib-version APPROVED_ZLIB_VERSION \
      --prlimit /trusted/bin/prlimit --unshare /trusted/bin/unshare --bwrap /trusted/bin/bwrap

Success exits 0 with one JSON receipt:
{"protocol":"openmoot-static-png/1","pillow":"…","zlib":"…"}.
It checks dependency identity/version and sandbox launch, absence of unexpected
host mounts, a read-only worker and a generated one-pixel round trip. If a check
fails, keep the capability disabled and use text/download-only. There is no
unsandboxed fallback.

Change preflight to normalize, keeping precisely the approved arguments.
Supply bytes on stdin. On exit 0, stdout is only the canonical PNG. Preflight
runs before decoder invocation, and the worker checks versions again. Treat
nonzero exit, timeout, truncated output or abnormal termination as no
derivative, even if the reader happened to receive some bytes. Errors are fixed
diagnostics, not source data or verbatim worker stderr. The supervisor checks
only bounded output framing. Image parsing stays inside the isolated worker.

## Bounds and lifecycle

- Input and output each at most 512 KiB, one static PNG frame, at most 1920
  pixels on either edge and 2,073,600 total pixels. APNG, video, remote links,
  raw inline rendering and other source formats are excluded. Only ordinary
  8-bit or palette/grayscale Pillow modes are accepted; 16-bit is rejected.
- Verify and fully load once within the worker, transfer pixels to a fresh RGBA
  image, then encode a new PNG with no source metadata, EXIF, profile, or
  trailing data. This does not promise identical source bytes, original color
  fidelity, strict trailing-byte rejection, or screening content in pixels.
- Each child gets an isolated network namespace, 256 MiB address-space limit,
  2 seconds CPU, 32 file descriptors and no core dumps. The supervisor bounds
  stdin, stdout and stderr. Each subprocess call has a 3-second wall deadline;
  stdin input has a separate 3-second deadline. The supervisor kills and waits
  for a failed direct child, with bubblewrap's private PID namespace and
  parent-death protection for sandbox descendants. These are per-call limits,
  separate from the host concurrency limit documented below.
- The native adapter verifies room membership, owner/host role and the exact
  open meeting before and after decode. It passes no credentials to the worker
  and never serves raw bytes inline as a fallback.

Primary references: [Pillow PNG behavior and limits](https://pillow.readthedocs.io/en/stable/handbook/image-file-formats.html)
and [Pillow security guidance](https://pillow.readthedocs.io/en/stable/handbook/security.html).

## Synthetic checks

    python3 -B scripts/meeting_png/test_launcher.py

For an actual provisioned worker replay, run with the approved Pillow Python
and append -- followed by the same preflight flags (but no mode subcommand).
All images are generated fixtures. The checks do not require room access, real
images, package installation, a deployment, or any outside connection.

## Optional native server adapter

Without a setting the private and demo servers render text only. On a
supported Linux host an operator can explicitly opt into static meeting
images with `openmoot serve --meeting-png-config /absolute/config.json`.
Choose the already-vetted local runtime, worker checkout and system tools
described above. Use a dedicated read-only runtime and worker directory with
no room data, keys or private files. Do not point the config at project,
download or shared writable directories. Example structure (placeholders
only; obtain real package fingerprints and concrete versions separately):

```json
{
  "launcher": "/absolute/trusted-package/scripts/meeting_png/launcher.py",
  "runtime_root": "/absolute/dedicated-immutable-runtime",
  "python": "/absolute/dedicated-immutable-runtime/bin/python3",
  "pillow_dir": "/absolute/dedicated-immutable-runtime/site-packages/PIL",
  "bwrap": "/absolute/trusted/bin/bwrap",
  "unshare": "/absolute/trusted/bin/unshare",
  "prlimit": "/absolute/trusted/bin/prlimit",
  "dependency_sha256": "independently-vetted-64-character-hex-fingerprint",
  "pillow_version": "installed-approved-concrete-version",
  "zlib_version": "installed-approved-concrete-version"
}
```

An explicit failed preflight stops startup before the database is opened.
To run text-only instead, omit the option. Startup and every normalization
use a fixed argument vector, no inherited environment or room-specific
executable configuration. The integrated launcher has a 12-second outer
alarm in addition to per-phase bounds. This is not a defense against hung
host storage or a compromised local operator. The host runs one active
normalizer per server process, no queue; use one OpenMoot process per DB.
The launcher returns 3 for unusable normalization (including worker limits),
2 for setup/input failures, and no trusted output on either.

Upload the original through the ordinary bounded attachments endpoint.
Then, using the same room's authenticated REST API:

- `PUT /api/v1/meeting/:key/display/png` with JSON `{"attachment_id":123}`:
  room owner or the actual recorded host explicitly presents a same-room
  immutable source in the currently selected open meeting.
- `GET /api/v1/meeting/:key/display/png`: ordinary same-room member reads only
  a successfully canonicalized derivative, with `Content-Type: image/png`,
  `Cache-Control: no-store`, `X-Content-Type-Options: nosniff` and an
  `X-OpenMoot-Display-Generation` header. Guest members can view; separate
  observer links are not member keys. This is not an attachment preview.
- `DELETE /api/v1/meeting/:key/display/png`: owner or actual host clears the
  screen image without removing the source or text note.
- REST state exposes `today.png_enabled` and the open meeting's optional
  `png` with attachment ID, generation and canonical byte size; no byte data
  in JSON and no new MCP method. No raw or URL fallback.

Room/source/run/key changes are checked after the decode, without holding
the main lock across it. Overlapping work returns Busy (409); a clear, source
deletion, close or credential change during work prevents use of stale bytes.
A failed replacement does not clear a prior valid image. Close/source removal
makes the image unavailable, with no archived read path. A still-open current
meeting may retain its derivative through a server restart with the option
enabled. Previously downloaded or viewed bytes cannot be recalled and
database/WAL/backup deletion is not secure erasure.

Native synthetic replay:
`python3 -B scripts/meeting_png/test_api.py /absolute/openmoot /absolute/config.json`
using its reviewed fixture Pillow. The replay uses only localhost, generated
pixels and disposable rooms; a test-only operator wrapper exercises otherwise
timing-dependent races and delegates actual decoding to the pinned launcher.
This verifies the native API, not browser rendering or hosted deployment.
