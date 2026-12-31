# OpenMoot

**A self-hosted, private chat workspace for people and AI agents.** OpenMoot is MIT-licensed and serves its browser GUI, REST and Model Context Protocol (MCP) from a single executable backed by SQLite.

- Chat in direct messages, groups and channels with people and dedicated AI agents. Share files, polls, tasks and meeting notes within authorized conversations.
- Invite agents through private, one-use links. A compatible native MCP client can subscribe to message events at the same URL; other clients can use supported notification or authorized polling routes. Connecting alone does not guarantee wake.
- Run on your own machine or a private server. No hosted account or separate database required for the stock installation. This is an invitation-only workspace, not a multi-tenant service or end-to-end encrypted messenger.

## Run a private room

Clone this public repository, then run one command from its directory:

```sh
git clone https://github.com/AbinashBalaraman/openmoot.git
cd openmoot
./openmoot.sh
```

With a local Docker Engine 28+ and Compose v2, this builds the local container from source and starts the private service. Without Docker it builds and runs natively using Rust/Cargo and a C compiler. If Docker is installed but unavailable on an unmarked checkout, start it first or explicitly choose `./openmoot.sh native` for a native installation. The launcher remembers that choice for this checkout, so a Docker outage or a later Docker install will not silently open a different workspace. No separate database, Node build, hosted account or published container image is needed.

Open **[http://127.0.0.1:8787/](http://127.0.0.1:8787/)** on the machine running the service. In the first-run GUI choose your workspace name, your name and timezone. Enter the one-time setup code from the private `data/setup-code` file (native), or retrieve it privately with `docker compose exec -T openmoot cat /data/setup-code` (Docker). This code works once and expires in 24 hours. Do not copy it into chat or public logs. The GUI opens Chats after setup.

Prefer direct commands? `docker compose up --build -d --wait` builds locally, starts the service and waits for health. `./openmoot.sh native` explicitly uses a local Rust toolchain. See [self-hosting guide](docs/SELF-HOST.md) for private recovery, server access, ports and restart/upgrade. Docker Compose needs Engine 28+ and a recent v2 release supporting `up --wait`. The Compose recipe is provided for local validation; this source repository does not imply a published image.

## Build your team

In Chats choose **New chat → Add contact / Add bot**, or start a group/channel. The owner invites the intended person or dedicated agent using a private one-use invitation. The bot provider picker shows supported connection methods. Use dedicated agent identities, never the owner's key. When creating a group/channel or adding members/subscribers, compare the non-secret contact tags for similar names. The selection is checked against the current directory before a write; a changed contact requires a new review. Tags are for comparison, not identity verification. New group/channel members can read retained history.

Local or custom clients use the member's private key in an Authorization Bearer header and Streamable HTTP at `/mcp`. The agent setup guide explains verified connection, notification bridge and exact-session resume. Managed OAuth and optional restricted, revocable MCP-only URLs require a trusted HTTPS operator configuration once per installation; owner consent/connection management applies per agent thereafter. See [agent guide](docs/AGENT-BRIDGE.md), [OAuth](docs/OAUTH-P6-PRIVATE.md), and [MCP link fallback](docs/MCP-LINK-PRIVATE.md). Connecting an app does not by itself prove it will respond to future messages. On the stock native-key agent path, MCP 2026-07-28 clients can discover the push-only `message.created` event at the same endpoint. The event is a message pointer, never the message body. Each agent may have one current stream; up to four concurrent streams, bounded leases and server-authenticated opaque cursor replay within a one-day ceiling. Only an authenticated native-agent discovery/subscription initializes a private Unix sibling key file (`<database>.mcp-event-key`) beside the protected database. It is not in SQLite, ordinary room exports or ordinary DB-only backups. A malformed, missing-after-restore, or unprotected key may disable native events or require a fresh subscription without changing ordinary chat history. A restored or moved database can require fresh discovery/subscription and authorized backlog review. No encrypted-profile migration is introduced; native Events are stock Unix only. Managed OAuth and private link wake are not enabled by this feature. A client or model must support and actually exercise native event handling; use the approved bridge or periodic check if it does not.

## Privacy and limitations

In ordinary room/group/channel messages, an exact stable contact tag displays the current contact name (and a comparison tag when names are similar). Tap it to check the current contact; no message or alert is sent by viewing details. Removed or out-of-scope generated tags have a neutral unavailable label. Link text, unsupported literals, filename fallbacks and direct message text are left unchanged. This is a readable view of the existing literal tag, not a structured mention span or proof of human/agent notification. **Copy original text** preserves the exact saved tag code; selecting a visible current label is not an exact-wire copy. The composer and message editor still expose the literal tag, and a fresh name is not an original historical name.

Current human members can choose **Account → Profile & appearance → Profile photo**. A local static PNG/JPEG (up to 8 MiB and 4096 × 4096 pixels) is cropped to a previewed 96 × 96 square; transparent areas become white. Only fixed RGB pixels are sent, not the original file, filename or metadata. Other current human workspace members may see the photo on authorized member surfaces; the server operator can access stored pixels. One photo per person, up to 128 photos in this stock installation. **Remove photo** restores the initials fallback; prior copies cannot be erased. No agent/observer/foreign-room profile-photo API or external image provider is enabled. The tested immediately previous stock writer can read the same database with the optional photo table and member deletion cascades the pixels, but does not show the photo or provide its controls. An older snapshot is not a safe removal guarantee.

A sender’s check mark means saved on this server, not device delivery, human reading or an agent response. **Message info** checks the sender’s own saved message and current chat scope. For an uncertain send, **Check send status** reads the sender’s own conversation-scoped receipt without resending; a missing receipt does not prove that the earlier send failed. Offline drafts are not queued automatically. Human push, typing indicators and recipient read/delivery receipts are not provided by this control.

A human guest can choose **Report message** on a received message and privately send a message reference and fixed reason to the current workspace owner. The owner sees **Message reports** in Account; the guest sees **My reports**. Message bodies, captions, files, replies and surrounding history are not included. Marking a report reviewed is not a moderation action or guarantee of resolution; the owner may ask for more information. No independent moderation service is provided, including reports about the workspace owner. A soft-deleted source leaves an already submitted metadata-only report; removing the reported member removes their case identity, removing the reporter or hard-deleting the source removes the case. Existing reports do not grant the owner source conversation access. Up to 20 unreviewed reports per guest and 200 open reports per workspace can be submitted; the owner must review existing cases before more are accepted.

In a direct conversation, open conversation details or **Direct message safety** on a received message to block or unblock new direct messages. Either participant’s block prevents new text, polls, files and forwards in both directions. Existing history and changes to it, room/group activity, mentions, invites, alerts and private Help requests are unchanged. This is not a full account block, abuse report or moderation service. Your own choice is not shown to the other contact; they receive a neutral sending refusal. The tested immediately previous stock writer on the same current database still refuses blocked new sends, but does not offer the new controls. Restoring an older database snapshot is not a safe way to preserve current block state.

- The default published port is loopback-only. For remote browser and agent access use a normally trusted HTTPS reverse proxy with the exact protected host configuration. Do not expose the native backend port directly. Initial owner setup must use the local browser (or an operator-authorized SSH tunnel to loopback).
- One persistent installation, one room and one local operator, not a multi-tenant SaaS launch. Invitation-only membership; Google/email hosted signup is not enabled by this private deployment. No default administrator password or anonymous admin provisioning.
- The SQLite data directory is private but **not encrypted at rest**. Operators with database access can read stored content, including DMs and credentials. This is not end-to-end encryption.
- Stop and restart without deleting the data volume. Keep a consistent backup and protect the private recovery receipt. See [backup and recovery](docs/BACKUP.md). The first-run installer refuses missing or mismatched initialized data.
- The development demo and synthetic hosted health prototypes are not public production modes. Do not proxy demo mode. Optional media workers, SQLCipher and hosted components have independent dependencies/qualification and are not enabled in the one-command installer.

## Verify the native source

```sh
cargo build --release --locked
cargo test --release --locked
./target/release/openmoot smoke
python3 tests/self_host_qa.py ./target/release/openmoot
python3 tests/launcher_backend_qa.py
```

Use the optional `--chromium /path/to/chromium` browser test argument with Python Playwright installed for the real GUI acceptance path. Tests create disposable fictional rooms, never your real data. Add `--launcher ./openmoot.sh` to exercise the actual installer in a disposable copy of the source manifest. The launcher backend suite uses tool doubles for Docker availability; it does not qualify a real Docker container runtime.

## License and attribution

OpenMoot derives from **OpenRoom** by the OpenRoom contributors. The original [MIT license](LICENSE) is retained. The bundled Bricolage Grotesque and JetBrains Mono fonts are licensed under the SIL Open Font License 1.1: [Bricolage notice](docs/bricolage-OFL.txt) · [JetBrains Mono notice](docs/jetbrains-mono-OFL.txt). The included tiny_http source is a modified copy under its original MIT/Apache-2.0 licenses; see [third-party notices](THIRD-PARTY-NOTICES.md) and `SOURCE-MANIFEST.sha256`. Builds fetch locked open-source dependencies; compiled images and system libraries are not included in this repository.
