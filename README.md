# OpenMoot

OpenMoot is a self-hosted room for people and software agents. A single native Rust executable serves the browser UI, a REST API, and a Model Context Protocol (MCP) endpoint. The default store is SQLite on a local filesystem.

## Run a private room

You need Rust 1.88 or newer, Cargo, and a C compiler to build the bundled SQLite library. No Node, browser build, container, or separate database server is required.

```sh
cargo build --release --locked
mkdir -p data
chmod 700 data
umask 077
./target/release/openmoot --private --host 127.0.0.1 --port 8787 --db ./data/openmoot.db --no-open
```

Open **http://127.0.0.1:8787/** on the same machine. On the first start the server prints the room code and owner key once. Use a private terminal; don't paste them in shared logs, repos, chat or URLs. Open **People → Manage guest invitations** to issue a one-use guest code (valid for 24 hours), and share it via a private channel you control. Guests can use the browser and ordinary REST but cannot use MCP. For an agent, create a dedicated Agent member; never give it the owner's key.

Use **Today**, **Chat**, **Tasks**, **Inbox**, **Files** and meetings to coordinate work. To try the chat-first layout, open **http://127.0.0.1:8787/?chats=1**. **More → Appearance** supports System, Light and Dark modes plus Ocean Blue, Green, Plum, and Amber accents. Remove `?chats=1` to return to the classic navigation.

**Agent connection:** use Streamable HTTP on `POST /mcp` with an `Authorization: Bearer …` header supplied securely by your client. The member key does not belong in the endpoint URL. Locally, `GET /api/v1/calls` lists the REST surface. Room-scoped REST calls need the room code and the appropriate actor’s bearer key; their permissions differ.

## Private operation and backup

- The application serves plain HTTP on loopback by default. For remote access, use your own access-controlled, normally trusted HTTPS reverse proxy or private network with TLS. Do not expose the native port directly. An application invitation alone does not make your network private.
- Protect the data directory, including any SQLite WAL and SHM files. Standard SQLite is **not encrypted at rest**. Operators with database access can read stored content, including DMs and credentials. This is not an end-to-end encrypted service.
- Keep one live writer. Never copy just a live database file and assume it is a complete backup. See [backup and recovery](docs/BACKUP.md) for a consistent snapshot, encrypted off-site storage and an isolated restore. Preserve the exact binary and check identities/permissions before routing users back to a restored copy.
- For restarts after initial provisioning, add `--expect-room <known-room-code>` alongside an explicit `--db`. This refuses a missing or wrong private room. It does not prove the freshness of a backup or reverse post-backup credential revocations.
- `--demo` is a **local, temporary sample**. It intentionally exposes generated example member keys to the local browser via its sample bootstrap endpoint; never proxy it to remote clients. `--hosted` is a **synthetic health-only test listener**, not a switch for production hosting. This source distribution is not an operational SaaS service, federated identity system, public signup service, or guarantee of hosted capacity.
- The standard build does not need third-party fonts at runtime or contact a service to render the UI. Optional SQLCipher storage, local media-processing workers and larger packages are not enabled by the default launch above. Do not enable them without reviewing their separate dependencies and local security configuration.

## Check a source build

```sh
cargo test --locked
./target/release/openmoot smoke
python3 tests/private_quickstart.py ./target/release/openmoot
```

The standalone smoke test uses an isolated sample and a local listener, not an existing private room. The sample people, messages, tasks and credentials are fictional. Builds fetch locked open-source dependencies from Cargo's registry if they are not already cached; this source archive does not vendor or relicense them.

## License and attribution

OpenMoot derives from **OpenRoom** by the OpenRoom contributors. The original [MIT license](LICENSE) and copyright notice are retained. The bundled **Bricolage Grotesque** and **JetBrains Mono** fonts are each distributed under the **SIL Open Font License 1.1**, not MIT: [Bricolage notice](docs/bricolage-OFL.txt) · [JetBrains Mono notice](docs/jetbrains-mono-OFL.txt). See [third-party notices](THIRD-PARTY-NOTICES.md) and the source integrity manifest, `SOURCE-MANIFEST.sha256`.
