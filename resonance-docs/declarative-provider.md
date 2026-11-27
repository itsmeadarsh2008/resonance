# Declarative metadata provider

Resonance includes a YAML-based REST response mapper in
`crates/resonance-plugin/src/declarative.rs`. Operators can register a manifest
at runtime through the admin API; the server stores it in `plugin_installs` and
adds it to the metadata provider chain. No rebuild or restart is required.

## Registering a provider

`POST /api/v1/metadata/providers` with an administrator credential:

```json
{
  "id": "acme",
  "name": "Acme Music",
  "manifest": "permissions:\n  network:\n    - api.acme.invalid\nendpoints:\n  search_recording:\n    ..."
}
```

The `id` must be unique, start with a lowercase letter or digit, and contain
only lowercase letters, digits, `.`, `-`, or `_`. Built-in provider ids are
reserved. The server assigns this registry id to every candidate, so the
`id` field inside the YAML is optional and informational.

Saving an existing custom id replaces its manifest. Use
`POST /api/v1/metadata/providers/{id}` with `{"enabled": false}` to disable it
without deleting the manifest, or `DELETE /api/v1/metadata/providers/{id}` to
remove it. Custom providers participate in
`PUT /api/v1/metadata/providers/priority` like built-ins.

The manifest is validated before it is stored: it must parse, contain a
`search_recording` endpoint, and declare at least one host in
`permissions.network`.

## Current YAML shape

```yaml
id: community.metadata.example
attribution: Data from Example
permissions:
  network:
    - api.example.invalid
endpoints:
  search_recording:
    request:
      method: GET
      url: "https://api.example.invalid/search?artist={{artist}}&track={{track}}&limit={{limit}}"
    map:
      items: "$.results[*]"
      fields:
        title: "$.title"
        artist: "$.artist.name"
        album: "$.album.title"
        duration_ms:
          path: "$.duration_ms"
        isrc: "$.isrc"
        cover_url: "$.images.cover"
```

Construct it with `DeclarativeProvider::from_manifest(yaml)`. The parser
requires a `search_recording` endpoint. During search, the current implementation:

1. Supports GET requests only.
2. Substitutes `{{artist}}`, `{{track}}`, and `{{limit}}` in the URL.
3. Checks that the parsed hostname exactly matches one of
   `permissions.network`.
4. Reads JSON and maps the `items` path into candidates.
5. Returns at most 10 candidates with a non-empty `title`.
6. Copies `attribution` onto every candidate, when present.

Paths use a small subset of JSONPath: `$.a.b` for a field and `$.results[*]`
for an array of items. Mapped fields are `title`, `artist`, `album`,
`duration_ms`, `cover_url`, `isrc`, and `external_id`. `duration_ms` may use
`{ path: "$.duration", multiply: 1000 }`; `external_id` may specify a
`scheme`.

The implementation and tests are the authoritative reference:
`DeclarativeManifest`, `DeclarativeEndpoint`, `FieldSpec`,
`DeclarativeProvider::from_manifest`, and the tests in `declarative.rs`.

## Important limitations

This is an early mapper, not a complete secure plugin runtime:

- Template values are inserted as plain strings; they are **not URL-encoded**.
  Do not interpolate arbitrary user input into a URL until encoding is added.
- The current declarative request shape has no headers, authentication, POST
  body, pagination, or per-endpoint timeout settings.
- The response is buffered before the JSON-size helper checks its 256 KiB
  limit. Do not treat that helper as a streaming memory bound.
- The host allow-list is a check in this mapper, not an OS-level network
  sandbox. Do not use it as proof that arbitrary plugin code cannot make other
  network requests.
- There is no per-provider circuit breaker in the declarative mapper yet; a
  failing endpoint simply returns no candidates and the chain continues.

When improving this path, add tests for URL encoding, hostname parsing,
unexpected statuses, oversized responses, missing fields, and malformed JSON.
Keep new behavior aligned with the capability and permission model described
in the [extension overview](extensions.md).
