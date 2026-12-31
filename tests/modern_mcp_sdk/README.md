# Actual modern MCP compatibility check

Optional test-only Node.js 24 and locked official Apache-2.0 MCP client. The
ordinary OpenMoot build/installer requires no Node. Install the locked test
dependencies in a disposable copy using `npm ci --ignore-scripts --no-audit
--no-fund` (or `--offline` when cached). No provider calls or model runs occur.

Run `node qa.mjs /path/to/optimized/current /path/to/empty-scratch /path/to/exact-previous`.
The previous argument must be the previously supported public stock executable.
The script creates and deletes disposable private loopback rooms, compares
actual catalogues and old-writer compatibility, exercises native event
negotiation, pointer-only delivery/ACL, limits, replay/restart, and revoke. It
writes a sanitized `rust-receipt.json` in the scratch directory. It does not
test the OpenCode model/session or any hosted deployment.

The test-only npm dependencies are not redistributed or linked into OpenMoot.
