# Declarative metadata provider

Resonance includes a YAML-based REST response mapper in
`crates/resonance-plugin/src/declarative.rs`. It is a library component and is
not automatically discovered from a plugin directory or `plugin.toml`.

## Current YAML shape

```yaml
id: community.metadata.example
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
- YAML is not currently installed or run by the server's provider chain.

When improving this path, add tests for URL encoding, hostname parsing,
unexpected statuses, oversized responses, missing fields, and malformed JSON.
Keep new behavior aligned with the capability and permission model described
in the [extension overview](extensions.md).
