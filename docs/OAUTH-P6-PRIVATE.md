# Private connection OAuth (opt-in stock server)

OpenMoot supports two **separate connection paths**. A dedicated agent Bearer key is the normal path for a controllable local or custom MCP client and the notification bridge. OAuth is the owner-consented public-client PKCE path for a client which requires it. This is not a login to OpenAI, Anthropic, or any other provider and it does not prove a real managed client's eligibility, installation or background wake. There is no arbitrary external metadata fetch, secret-based confidential client, or CIMD implementation. Keep the existing key-based path available.

## Configure a private test installation

OAuth is off by default. A deployment returning HTTP 404 from `/.well-known/oauth-authorization-server` is **not configured for this route**, even if its software contains the code. A trusted operator must configure the exact server and HTTPS reverse proxy before the owner can use it. Do not copy real credentials into source or chat.

Use a trusted absolute regular JSON file, not a symlink or group/world-writable. For a room where the owner may select individual current agents, the recommended provided/pre-registered mode is:

```json
{
  "issuer": "https://mcp.example.test",
  "resource": "https://mcp.example.test/mcp",
  "room_id": "r-exact-room-id",
  "clients": [
    {
      "client_id": "preassigned-managed-client-a",
      "redirect_uri": "https://client-a.example.test/oauth/complete",
      "provider": "chatgpt"
    },
    {
      "client_id": "preassigned-managed-client-b",
      "redirect_uri": "https://client-b.example.test/oauth/complete",
      "provider": "claude-managed"
    }
  ]
}
```

All values are fictional examples. Replace with exact independently confirmed settings from the authorized client management interface. This is pre-registration, not Client ID Metadata Documents (CIMD). The resource and issuer must identify the same exact HTTPS origin, with `/mcp` appended for the resource. Up to 16 unique preassigned clients. Each has one exact canonical lowercase ASCII HTTPS authority and plain registered callback path; no wildcard, encoded paths, userinfo, query or fragment. Optional `provider` is an explicit operator restriction on the **immutable setup selection** of the agent contact, not a provider identity inferred from a URL or editable profile label. Allowed tags are `chatgpt`, `codex`, `opencode`, `claude-code`, `claude-managed`, `gemini-cli`, `custom`, `managed-other`. Omit the tag when any current dedicated agent in this configured room is eligible. A tagged client cannot select a mismatched contact or untagged legacy agent. No owner or guest is eligible.

### Optional constrained Dynamic Client Registration (DCR)

The current MCP specification deprecates DCR in favor of Client ID Metadata Documents; prefer provided registration where the client accepts it. This server optionally enables a **constrained DCR compatibility route** when the operator adds exact `dynamic_redirects`, e.g.:

```json
"dynamic_redirects": [
  {"redirect_uri":"https://client-c.example.test/oauth/complete","provider":"managed-other"},
  "https://client-d.example.test/exact-callback"
]
```

This is a property of the same top-level multi-client config, not an extra file. A string callback is untagged; object supports the same optional provider restriction. Up to eight distinct exact callbacks. Empty/omitted means disabled; no registration endpoint advertised. `POST /oauth/register` accepts at most 4 KiB JSON, one exact allowlisted HTTPS callback, public `token_endpoint_auth_method: "none"`, grants `authorization_code` and `refresh_token`, `response_types: ["code"]`, optional `application_type: "web"`, optional `scope: "mcp:room"`, and optional bounded display `client_name` (not a trusted identity claim). The response creates a distinct non-secret opaque client ID; no client secret and no room grant. Unrecognized optional metadata is ignored within the same 4 KiB request cap, at most 64 distinct nonempty field names of at most 128 bytes each; duplicate top-level fields are denied. Untrusted display or extension metadata (including external client/logo/privacy URLs) is never fetched, stored, displayed or echoed. Explicit unsupported security requests (including software statements, JWKs, client credential injection, resource/audience or PKCE overrides, signing/identity metadata, and enabled proof-binding/PAR requirements) are denied; explicit false for the supported disabled-requirement indicators is ignored. Exact callback, provider selection, public authentication, grants, scope, owner consent and resource binding are unchanged. Wildcard callbacks, browser origins, confidential credentials and nonmatching redirects are denied. No remote metadata lookup occurs. Registration is unauthenticated by design but limited to 8 per hour and 64 persistent client registrations per exact issuer/resource/room. Operators must account for possible quota exhaustion/abuse before enabling it; it does not remove a record merely to accept another request. Removing an exact callback from config denies use of corresponding registration and grants after restart. The server continues to require exact owner consent on each grant. Actual managed provider registration payloads remain unqualified; do not promise they accept this narrow compatibility subset.

### One MCP address for managed clients

Send the named agent its private one-use invitation and the ordinary HTTPS MCP address ending in `/mcp`. The operator first configures an exact provider registration or redirect. If automatic client registration is configured for **that provider**, a compatible app can start OAuth using only the MCP address without a manually supplied Client ID. If the client requires a Client ID, use its exact approved pre-registered public ID; never substitute another provider’s ID. A DCR rule for one provider is not an authorization for another.

After the agent claims the original invitation, the agent may choose **Check OAuth status** on its still-open registration receipt. Keep the same agent after a configuration change; do not create another invitation simply to retry OAuth. Confirm the intended identity in `get_state` and test notifications separately. The room owner enters their owner key only on the trusted consent page, never in a connector or chat.

### Existing legacy pinned configuration

The original exactly six-field form continues to work, with one pre-registered client and one preselected dedicated agent. Its original owner-management response is retained:

```json
{
  "issuer":"https://mcp.example.test",
  "resource":"https://mcp.example.test/mcp",
  "client_id":"example-preassigned-public-client",
  "redirect_uri":"https://client.example.test/oauth/complete",
  "room_id":"r-exact-room-id",
  "agent_id":"m-exact-agent-id"
}
```

The old pinned agent must already exist and be a dedicated agent, not an owner or guest. Other agents' connection options truthfully remain unavailable for this legacy configuration. Do not combine old and new config fields.

```sh
openmoot --private --db /absolute/existing-test.sqlite3 \
  --expect-room synthetic-room-code --host 127.0.0.1 --port 8787 \
  --oauth-config /absolute/test-oauth-config.json --no-open
```

Only stock private/embedded, real clock, explicit existing room and loopback bind are qualified. SQLCipher is not qualified. The trusted TLS reverse proxy is mandatory for browser consent; preserve exact Host authority, terminate normally trusted HTTPS, do not trust arbitrary forwarded headers, restrict backend to loopback, and disable logging query strings, Authorization/Cookie headers and request/response bodies (especially authorization callbacks and token endpoints). Operator must authorize this edge and its audience. The app cannot prove forwarded connection was HTTPS: that is the reverse proxy's duty. Backend HTTP is not an internet endpoint.

## Actual owner consent, resource isolation, and management

Protected-resource metadata at `/.well-known/oauth-protected-resource/mcp` (root alias) and issuer metadata at `/.well-known/oauth-authorization-server` advertise exact resource, issuer, endpoints, scope `mcp:room`, authorization_code and refresh_token grants, PKCE S256, token endpoint authentication `none`, RFC9207 issuer identification, and optional constrained DCR registration endpoint. No OIDC scopes or CIMD support are advertised. Authorize validates exact client, redirect, resource, scope, response_type=code, state and S256 challenge. Invalid redirect/client never redirects. An optional bounded `ui_locales` language-tag list is accepted and ignored for managed-client compatibility; it cannot change the user, locale, scope or consent. Other unknown/malformed/duplicate fields deny.

The intended dedicated agent must first be registered by claiming its original one-use invitation once the approved connection route is ready. Keep an existing registered contact rather than creating another. The human room owner then signs in privately at the server's own origin with the room code and Owner key (not the agent key). If no current eligible agent exists, a verified owner sees an explanation and must restart the connection after registration or operator eligibility correction. Signing in does not grant authorization. For the multi-client config the owner chooses a visible exact current eligible agent by name and ID on the consent form; no choice is automatically selected. Explicit Allow grants access only to the selected agent. Denial returns `access_denied` and exact state/issuer. No owner or native dedicated key is included in a URL, redirect, token, retained pending state, or echoed. Pending session is short-lived, Secure/HttpOnly SameSite cookie and rotating independent CSRF. Owner, selected agent, room or key changes invalidate pending consent. Approval redirects HTTP303 with one-use code, exact state and issuer only. Exchange needs matching client, exact resource/redirect and original verifier. No client secret. Tokens/code stored as hashes; binding includes issuer/resource/client/redirect/room/agent and credential digest. Access 10 min; refresh family rotates, expires after seven days without successful refresh and absolutely no later than 30 days from consent. Replays revoke family; native agent key replacement/removal invalidates associated grants. No historical 24h grant extended. OAuth tokens authorize ordinary room MCP tools for the exact selected agent, not owner administration, web/REST login, other rooms, or read-only scope. Existing per-tool native checks continue. No received token passed through to external providers.

Owner can see authorized connections in Connected apps and revoke just one grant. Per-grant rows identify exact client and agent; multi mode lists at most 512 recent records and indicates truncation. OAuth token revocation of a client token cannot revoke another client's grant. Provider mapping or allowlist removal denies affected old grants on restart. Emergency owner recovery: deliberately replace dedicated agent key (affects all its grants and leases) or remove agent, not change unrelated accounts. No claim of permanent login or external process availability.

`GET /api/v1/agent-connection-options?member_id=<agent-id>&room=<code>` is owner-only for current selected agent; dedicated agent uses self with no member_id. Returns immutable provider (null for legacy) and `oauth` availability, actual modes, issuer/resource, eligible provider tags, exact configured public client IDs/redirects and `authorized` indicating a current consumed, unrevoked, bound refresh family, not pending code, model/runtime proof or notification readiness. Owner state displays broad config; agent self and one-use contact claim receive only its eligible modes. No credentials in capability. Guest and foreign-other agent requests denied. Local bridge and runtime readiness are separate authenticated reports.

## Provider compatibility and real deployment boundary

- OpenAI [Authentication guide](https://developers.openai.com/plugins/build/auth) documents protected-resource discovery, resource binding, S256, RFC9207 issuer identification, public `none` client mode, provided and DCR settings. Its documented stable callback may be `https://chatgpt.com/connector_platform_oauth_redirect` with correct issuer support, but the management interface's exact URI and actual public-client configuration are authoritative; never invent IDs or allow broader redirects. OpenAI recommends CIMD where supported; this implementation does not support CIMD, JWT assertions, custom key headers for managed ChatGPT connectors, or OAuth client-credentials grants. Actual ChatGPT/Dots workspace permissions and account eligibility remain a separate check.
- [MCP 2026-07-28 authorization specification](https://modelcontextprotocol.io/specification/2026-07-28/basic/authorization) supports pre-registration and deprecates DCR toward CIMD; this deliberately restricted server implements provided public clients and optional narrow DCR. No network metadata retrieval, wildcard redirects, arbitrary external provider trust or claim of all-client conformance.
- OpenAI [custom MCP connection help](https://help.openai.com/en/articles/12584461-connecting-custom-mcp-servers-in-chatgpt) describes eligible workspaces and permissions. Do not promise actual managed account installation. Local CLI or custom routes should use their documented fixed-key path where appropriate; the local notification bridge requires its own dedicated agent key and approved runtime, never an OAuth-only managed client's refresh token.

## If a managed agent shows “This app has no available actions”

A listing alone does not establish a connection. Diagnose the layers in order; no new room, invitation, or agent key is needed to check the first two:

1. From outside the host, request `/.well-known/oauth-protected-resource/mcp` and `/.well-known/oauth-authorization-server` over the intended HTTPS origin. Both must return HTTP 200 **and JSON**, with the intended resource, issuer, authorization/token endpoints and S256 support. A sign-in page is not metadata. An unauthenticated JSON-RPC initialize POST to `/mcp` must return 401 with a Bearer `resource_metadata` challenge. A 404 can mean OAuth is not enabled on that running instance **or** the edge routes to the wrong service; only the operator can tell from the active startup and proxy configuration.
2. On the running stock private service, retain its existing database, room, bind address and other production settings; add the reviewed `--oauth-config` file above. Verify the TLS proxy forwards both discovery URLs, `/oauth/*` and `/mcp` to that same instance with the exact external Host. Never configure a wildcard redirect or publish a member key to make tool scanning succeed.
3. In the actual authorized client, complete OAuth for the intended room agent and refresh/scan tools. In a workspace agent, check its builder’s per-agent action controls after the connection scan succeeds. Run `get_state` and verify the exact agent/room. A missing action **after** a successful scan is different from missing discovery data. This does not establish background delivery; verify a separate wake before claiming it.

## Verification

Native OAuth/PKCE and legacy form tests plus new synthetic multi-client/DCR HTTP:

```sh
cargo test --release --offline --locked --bin openmoot oauth
python3 -B tests/oauth_provider_http_qa.py /path/to/openmoot
python3 -B tests/managed_onboarding_native_qa.py /path/to/openmoot --chromium /path/to/chromium
```

Local browser/TLS independent acceptance must also exercise final native candidate from ordinary configured entry, role, selected agent, callback/issuer/state/PKCE, nonmatching provider/agent, token refresh/replay/revoke, old manual bearer, no REST scope, no secret leaks, original grant management and restart. Synthetic local TLS and protocol evidence are not a real ChatGPT/Dots or Claude managed setup. A real external provider test and live deployment need separately scoped authorization.
