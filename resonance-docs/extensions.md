# Building Resonance extensions

An extension adds an optional integration or capability without changing the
core listening-history model. The long-term design is capability-based; see
[Plugin System in the specification](../references/SPEC.md#7-plugin-system).

## What works today

| Extension route | Status | How to use it |
| --- | --- | --- |
| Native Rust metadata provider | Implemented, compiled into the server | Add a provider to `crates/resonance-plugin` and wire it into the server provider chain. See [Native metadata providers](native-metadata-provider.md). |
| Declarative YAML metadata mapper | Implemented and loadable at runtime | Register a YAML manifest from the admin API; it joins the provider chain without a rebuild. See [Declarative providers](declarative-provider.md). |
| Provider enable/disable + priority | Implemented | Toggle any built-in or custom provider and reorder the chain from **Admin → Metadata providers** or **Settings → Metadata priority**. |
| `plugin.toml` manifest | Parser and basic validation implemented | Describe metadata using the [manifest reference](plugin-manifest.md). Parsing a manifest does not install or execute it. |
| WASM, sidecar, UI, source, destination, importer, exporter, and other plugin capabilities | Planned | The manifest enum includes several capability names, but their runtimes and host integrations are not available yet. |

There is currently no `resonance plugin new`, `resonance plugin install`, or
WASM/sidecar runtime package loader. Native Rust code cannot be dropped into a
running instance; a native provider must be compiled into Resonance or
maintained in a fork. Declarative YAML providers are the supported runtime
extension point for metadata.

## Add a native metadata provider

This is the supported path for adding a new provider today:

1. Read [`native-metadata-provider.md`](native-metadata-provider.md) and pick
   an existing implementation in `crates/resonance-plugin/src/` to use as a
   style and parsing reference.
2. Implement the `MetadataProvider` trait in a new module. Keep network access
   bounded, return normalized `Candidate` values, and preserve attribution and
   external IDs where available.
3. Export the module from `crates/resonance-plugin/src/lib.rs`.
4. Add the provider to `provider_by_id` in
   `crates/resonance-server/src/metadata.rs` and list it in
   `DEFAULT_PROVIDER_ORDER`. A provider that needs operator credentials also
   needs explicit config parsing and enablement there; the generic manifest or
   registry does not do that wiring for you.
5. Add unit tests using saved response fixtures. Avoid live-provider calls in
   normal tests.
6. Run:

   ```sh
   cargo test -p resonance-plugin
   cargo test -p resonance-server
   ```

The resolver currently queries providers in order, ignores provider errors so
the chain can continue, assigns confidence scores, and merges candidates.
Provider errors should therefore be specific and should not panic.

## Manage metadata providers

The native API exposes:

- `GET /api/v1/metadata/providers` — list the provider chain with `id`, `name`,
  `enabled`, `configured`, `internal_only`, and `custom` flags.
- `POST /api/v1/metadata/providers/{id}` — enable/disable a provider. For
  built-ins this also stores credentials; for custom providers it can replace
  the manifest and name.
- `POST /api/v1/metadata/providers` — register or replace a custom declarative
  provider (`{ "id", "name", "manifest" }`).
- `DELETE /api/v1/metadata/providers/{id}` — remove a custom provider.
  Built-ins can only be disabled, so their credentials survive.
- `PUT /api/v1/metadata/providers/priority` — save the query/preference order.
  Unknown ids are rejected; any registered provider not listed is appended.

All write endpoints require an administrator account. Public built-in providers
(`musicbrainz`, `itunes`, `deezer`, `reccobeats`) are enabled by default;
gated providers (`tidal`, `qobuz`, `apple`) stay disabled until credentials
are configured. ReccoBeats needs no key and returns ISRCs plus Spotify IDs
(no album or cover art), so it serves as a low-priority fallback whose
matches the resolver merges with richer providers.
Disabling a provider removes it from the resolution chain without deleting its
configuration.

Provider configuration is instance-wide and stored in the `plugin_installs`
table. Built-ins use `dev.resonance.metadata.{id}`; custom providers use
`dev.resonance.metadata.custom.{id}`. The same table stores the priority order
under `dev.resonance.metadata.priority`.

## Security and compatibility

- Treat provider endpoints and response data as untrusted input.
- Use HTTPS, strict host allow-lists, bounded responses, and request timeouts.
- Do not commit credentials or log authorization headers. Keep secrets in
  operator-managed configuration.
- Follow each provider's API terms, rate limits, caching rules, and attribution
  requirements.
- Preserve the raw listen data; provider results enrich or resolve metadata,
  they must not silently rewrite the original submission.
- A `plugin.toml` `permissions` declaration is metadata today; it is not a
  sandbox or an enforcement boundary for arbitrary native code.
- Declarative providers can only fetch hosts listed in their manifest, but the
  check is performed by the mapper rather than an OS-level network sandbox.

The permission model, package lifecycle, WASM/sidecar isolation, signatures,
and resource controls described in the specification are future work unless a
specific current implementation is called out in these guides.
