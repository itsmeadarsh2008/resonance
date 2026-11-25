# `plugin.toml` manifest reference

`resonance_plugin::Manifest::parse` parses TOML and validates the manifest
structure. The manifest currently describes a plugin; it does **not** install,
load, or sandbox one.

## Example

```toml
[plugin]
id = "community.metadata.example"
name = "Example Catalog"
version = "0.1.0"
api_version = "1"
license = "MIT"
tier = "declarative" # declarative | wasm | sidecar | native
entry = "plugin.yaml"

[[provides]]
capability = "metadata.provider"
entity_types = ["recording"]
identifiers = ["isrc", "example"]
languages = ["*"]

[permissions]
network = ["api.example.invalid"]
kv = false
secrets = []
user_data = []
events = []

[limits]
rps = 5
timeout_ms = 3000
memory_mb = 64
concurrency = 8

[cache_policy]
ttl_seconds = 86400
store_metadata = false
attribution = "Metadata from Example Catalog"
```

## Fields currently parsed

### `[plugin]`

| Field | Required in TOML | Meaning |
| --- | --- | --- |
| `id` | Yes | Stable plugin identifier; the validator also requires it to be non-empty. |
| `name` | Yes | Human-readable name; the validator also requires it to be non-empty. |
| `version` | Yes | Plugin release version. |
| `api_version` | Yes | Plugin API version string. |
| `license` | No | License identifier. |
| `tier` | No | `declarative`, `wasm`, `sidecar`, or `native`. |
| `entry` | No | Entry-point path stored as metadata. It is not opened by the parser. |

### `[[provides]]`

At least one `[[provides]]` entry is required by validation. Each entry has a `capability` and optional
arrays `entity_types`, `identifiers`, and `languages`, plus an optional `slot`.
Capability names currently represented by the Rust enum are:

`metadata.provider`, `metadata.cover`, `source.poll`, `source.push`,
`destination`, `importer`, `exporter`, `recommender`, `similarity`, `hook`,
`stats.widget`, `ui.widget`, `api.extension`, `auth.provider`, and `notifier`.

These names describe the model; not all capabilities are executable in the
current server.

### `[permissions]`

Optional metadata fields:

- `network`: host strings requested by the plugin.
- `kv`: whether the plugin requests a key-value namespace.
- `secrets`: names of requested secrets.
- `user_data`: requested user-data scopes.
- `events`: requested event topics.

The parser offers helpers for checking a declared host and user-data scope.
These declarations do not constrain native code today.

### `[limits]` and `[cache_policy]`

All fields are optional. Current parser defaults are:

| Limits field | Default |
| --- | ---: |
| `rps` | 5 |
| `timeout_ms` | 3000 |
| `memory_mb` | 64 |
| `concurrency` | 8 |

`cache_policy` defaults to a `ttl_seconds` of 86400, with `store_metadata`
false and no attribution. These values are parsed metadata; they are not a
general runtime governor for dynamically installed plugins.

## Validation and unsupported fields

Current validation checks that `plugin.id` and `plugin.name` are non-empty and
that at least one `[[provides]]` entry exists. TOML parse errors and missing
required structural fields are rejected.

The richer manifest in the specification includes additional fields such as
authors, homepage, and config schemas. Those are not fields on the current
Rust `Manifest` type. Consult `crates/resonance-plugin/src/lib.rs` for the
implementation of record; do not rely on a specification-only field being
validated or acted upon.
