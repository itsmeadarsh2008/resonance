# Building Resonance extensions

An extension adds an optional integration or capability without changing the
core listening-history model. The long-term design is capability-based; see
[Plugin System in the specification](../references/SPEC.md#7-plugin-system).

## What works today

| Extension route | Status | How to use it |
| --- | --- | --- |
| Native Rust metadata provider | Implemented, compiled into the server | Add a provider to `crates/resonance-plugin` and wire it into the server provider chain. See [Native metadata providers](native-metadata-provider.md). |
| Declarative YAML metadata mapper | Parser and mapper implemented; not loaded from installed files | Use it as a library component or extend its tests. See [Declarative providers](declarative-provider.md). |
| `plugin.toml` manifest | Parser and basic validation implemented | Describe metadata using the [manifest reference](plugin-manifest.md). Parsing a manifest does not install or execute it. |
| WASM, sidecar, UI, source, destination, importer, exporter, and other plugin capabilities | Planned | The manifest enum includes several capability names, but their runtimes and host integrations are not available yet. |

There is currently no `resonance plugin new`, `resonance plugin install`, or
runtime package loader. Third-party Rust code cannot be dropped into a running
instance; a native provider must be compiled into Resonance or maintained in a
fork.

## Add a native metadata provider

This is the supported path for adding a new provider today:

1. Read [`native-metadata-provider.md`](native-metadata-provider.md) and pick
   an existing implementation in `crates/resonance-plugin/src/` to use as a
   style and parsing reference.
2. Implement the `MetadataProvider` trait in a new module. Keep network access
   bounded, return normalized `Candidate` values, and preserve attribution and
   external IDs where available.
3. Export the module from `crates/resonance-plugin/src/lib.rs`.
4. Add the provider to the ordered `provider_chain` in
   `crates/resonance-server/src/metadata.rs`. A provider that needs operator
   credentials also needs explicit config parsing and enablement there; the
   generic manifest or registry does not do that wiring for you.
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

## Configure providers already known to the server

The native API exposes:

- `GET /api/v1/metadata/providers` — list the providers in the current chain.
- `POST /api/v1/metadata/providers/{id}` — store configuration for an existing
  provider; admin access is required.

The current server only reads the built-in IDs `tidal`, `qobuz`, and `apple`
from this configuration when building the provider chain. Storing a manifest
or a new ID does not register arbitrary provider code. Some gated provider
implementations are intentionally incomplete; check their source and tests
before enabling them.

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

The permission model, package lifecycle, WASM/sidecar isolation, signatures,
and resource controls described in the specification are future work unless a
specific current implementation is called out in these guides.
