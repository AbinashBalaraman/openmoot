# Optional isolated meeting clip and audio workers (Linux)

The launcher is default-off in the application. It is a local optional trust
boundary for short, separately configured meeting media, not an installed
codec, generic converter, recorder, or upload route on its own. The clip
profile is still **silent**; the audio profile is **audio-only**. No URL,
remote media, autoplay, subtitle, attachment or additional stream is
supported. The application must not serve the raw upload inline.

## Explicit operator custody

The application-side JSON has exactly three absolute local file paths:
python, launcher and worker_config. Choose a trusted site-managed Python 3.11+
with ordinary stdlib, the exact reviewed launcher and the separately held
worker config. The provided sample deliberately has invalid placeholders.
Use only vetted installed distro binaries; choose their exact FFmpeg and
FFprobe version string (the token after their name and "version") and supply
independently approved SHA-256 pins. Merely calculating a digest of a new
binary does not approve it. Keep Python, the launcher, config, tools and the
whole mounted system library closure immutable to room processes. Pins cover
the listed executable/alias bytes, not full library supply chain, kernel or
host integrity. Do not have the server install dependencies, fetch anything
or automatically refresh pins. Requalify when tools or distro libraries
change. Currently exercised: Debian amd64 security package FFmpeg/ffprobe
7.1.6-0+deb13u1, stock Linux user/PID/net namespace tooling and headless
Chromium 156 in a separate synthetic fixture; other hosts need verification.

Only fixed system library roots and the selected process binary are read-only
mounted. On distributions that depend on a library shim in /etc/alternatives,
list only the exact independently vetted system library files with:
    {"sandbox_path":"/etc/alternatives/approved-name",
     "file":{"path":"/usr/lib/verified/system/library","sha256":"APPROVED_SHA256"}}
The tested Debian instance required separately pinned BLAS and LAPACK
aliases. No general /etc, home, deployment directory or app DB is mounted.
The tools have a private network namespace, no access to a user-named path,
fixed fd-only media protocol on anonymous seekable descriptors, 384 MiB AS,
2 s CPU, 5 s wall per child, 32 FDs, 1 MiB stack, 1 allocator arena and no
core dump. Input and output caps are 512 KiB each with an independent file
limit. The launcher also imposes a bounded total wait and supervised
child-group cleanup. These are resource admission bounds, not performance
promises. They are separate from the static PNG feature's smaller limit.

## Exact CLI and media scope

    /absolute/python -I -B /absolute/launcher.py preflight --config /absolute/worker.json
    /absolute/python -I -B /absolute/launcher.py normalize --config /absolute/worker.json

Preflight accepts no media and prints exactly one protocol JSON receipt.
Normalize reads the entire bounded body on stdin, and emits only checked
fresh WebM bytes on stdout on exit 0. Unsupported input uses exit 3; unavailable
pinned setup/worker uses exit 2. Neither failure returns trusted stdout; stderr
consists only of stable labels, no decoder errors, paths, or input details.
Trusted Bubblewrap process status is separate from decoder diagnostics; an
unsandboxed phase is never attempted.

Only one VP8 video stream in WebM (literal DocType WebM, no audio/other tracks)
is accepted, with finite positive duration up to 2 seconds and exactly one of:
- 320×180, constant 12 fps, up to 24 frames.
- 640×360, up to 60 frames, either constant 30 fps or the narrow decoded
  Chromium-cadence envelope below.

The small bounded DocType header check only distinguishes WebM from the
broader Matroska demuxer family; it is not a decoder or full EBML validator.
The isolated input probe fully decodes without a duration/frame clamp,
checking declared and per-frame dimensions, pixel format and cadence within
WebM millisecond granularity. The output is newly encoded as silent
320×180/12 fps VP8/WebM, independently fully decoded with exact size/profile,
finite duration and frame ceiling checks. No source title or other tags are
served (the new muxer/encoder may emit its own standard bookkeeping).
Established constant-rate profiles are checked first. Only 640×360 input
may use the second path: decode through EOF, then verify an observed mean
of 24–35 fps, strictly increasing 10–70 ms adjacent gaps, first timestamp
within 1 ms of zero, and a nominal one-frame tail keeping the decoded
timeline within 2 seconds. Require a finite declared duration within that
same hard limit and within 1/15 second of the observed bound. Reported
nominal/average rates are not a substitute for these checks. Output stays
strictly constant-rate. Unfinalized recordings without finite duration,
unusual dimensions/timing, and general-purpose encoders are not supported.
These bounds do not substitute for application-side
permissions, state revalidation, pre-Play fetch gate, cache and revocation,
CSP, or a real runtime security review.

## Separate audio-only mode

    /absolute/python -I -B /absolute/launcher.py preflight-audio --config /absolute/worker.json
    /absolute/python -I -B /absolute/launcher.py normalize-audio --config /absolute/worker.json

Independently enable this mode with OpenMoot's `--meeting-audio-config`.
Preflight additionally confirms the installed WAV/PCM and Opus components.
Only plain mono PCM WAVE (16-bit, 16 or 24 kHz, 0.100–10.000 seconds,
bounded to 512 KiB) is admitted. Encoding and independent full output
decode use the same fixed fd-only sandbox. Output is at most 96 KiB
and has one mono Opus track at 48 kHz; the decoder must reproduce the
exact admitted sample count after resampling. The derived muxer may
emit its own standard duration and encoder tags. There is no input
autodetection, intentional truncation, source metadata, or network fallback.
See the [audio workflow and source format](../../docs/MEETING-AUDIO.md).

## Separate synchronized A/V mode

    /absolute/python -I -B /absolute/launcher.py preflight-av --config /absolute/worker.json
    /absolute/python -I -B /absolute/launcher.py normalize-av --config /absolute/worker.json

Independently select this mode with OpenMoot's `--meeting-av-config`; it
does not enable or replace the silent-clip or audio-only mode. The operator
configuration has the same three absolute local paths, and the worker uses
the same pinned executable and fd-only Bubblewrap isolation model.
Successful preflight emits exactly `{"protocol":"openmoot-meeting-av/1"}`.
Normalization admits at most 512 KiB of source and emits only newly encoded,
independently checked WebM bytes on stdout on exit 0, capped at 192 KiB.
The application serializes preparation across all three motion/audio modes
and keeps a bounded shared cache of separate presentation derivatives.

The exact input is finalized WebM with one 320×180 yuv420p VP8 video track
at 12 fps and one 48 kHz mono Opus audio track. It must have finite declared
timing and regular, monotonic decoded timing. Opus uses the conventional
20 ms packet cadence; codec delay and bounded pre-skip/end trimming must
account for partial boundary frames rather than create gaps or conceal
extra decoded data. Both tracks must start within 10 ms of each other and
contain no more than 2 seconds of decoded media per track. The finite muxed
duration has only the narrow 20 ms bookkeeping allowance; there is no
2 seconds plus 20 ms allowance for decoded media. Both tracks are fully
decoded before and after fresh encoding, with exact admitted frame/sample
counts checked without independently retiming the streams.

The qualified native fixture decoded 24 video frames and 96,000 audio
samples; two synthetic cues were within 5 ms in that fixture. A separate
ordinary input with a +120 ms offset was rejected. These are local native fixture observations, not a general latency or
synchronization guarantee. Separate private local Chromium verification
covered the actual application; it does not establish hosted playback or
deployment.
See the [A/V meeting workflow](../../docs/MEETING-AV.md).

## Source-only synthetic acceptance

    /absolute/python -B test_launcher.py /absolute/worker.json

The test requires exactly the reviewed local runtime and config. It
generates all media locally in memory, verifies both profiles and source
rejections at the process boundary, and tests failed integrity pin preflight.
It does not start OpenMoot or attest browser, authentication, or room
lifecycle. Run the separate actual application and Chromium replay before
shipping product claims.

Primary behavior references:
- https://www.rfc-editor.org/rfc/rfc8794.html
- https://www.webmproject.org/docs/container/
- https://ffmpeg.org/ffmpeg-protocols.html
- https://ffmpeg.org/ffmpeg-codecs.html
