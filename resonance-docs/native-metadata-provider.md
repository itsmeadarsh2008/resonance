# Add a native metadata provider

Native providers are Rust implementations of
`resonance_plugin::MetadataProvider`. They are compiled into the Resonance
server and are fully trusted code; this is not a runtime plugin API.

## Provider contract

The trait is defined in
`crates/resonance-plugin/src/provider.rs`:

```rust
#[async_trait]
pub trait MetadataProvider: Send + Sync {
    fn id(&self) -> &str;
    async fn search(&self, query: &SearchQuery) -> Result<Vec<Candidate>, ProviderError>;
    async fn lookup_isrc(&self, _isrc: &str) -> Result<Vec<Candidate>, ProviderError> {
        Ok(vec![])
    }
}
```

`SearchQuery` contains the artist, track, optional album, and result limit.
Return `Candidate` values with the provider's stable ID, title, artist, optional
album and duration in milliseconds, external IDs, artwork URL, and attribution
when available. The resolver—not the provider—sets each candidate's confidence.

## Implementation outline

Create a module under `crates/resonance-plugin/src/`, following
`providers_public.rs` or `providers_musicbrainz.rs`. A minimal implementation
looks like this:

```rust
use async_trait::async_trait;

use super::provider::{Candidate, MetadataProvider, ProviderError, SearchQuery};

pub struct ExampleProvider;

#[async_trait]
impl MetadataProvider for ExampleProvider {
    fn id(&self) -> &str {
        "example"
    }

    async fn search(&self, query: &SearchQuery) -> Result<Vec<Candidate>, ProviderError> {
        // Call the provider API, validate its response, and map each result to
        // a Candidate. Return ProviderError rather than panicking.
        let _ = query;
        Ok(Vec::new())
    }
}
```

This is only a trait skeleton; it does not make the provider discoverable.
Complete the integration:

1. Add `pub mod providers_example;` to `crates/resonance-plugin/src/lib.rs`.
2. Add `Box::new(resonance_plugin::providers_example::ExampleProvider)` to
   `provider_chain` in `crates/resonance-server/src/metadata.rs`, at the
   intended position. The chain order determines call order.
3. If configuration or credentials are needed, explicitly read and validate
   them when assembling the chain. Do not assume the manifest parser handles
   runtime configuration.
4. Add tests for response parsing, missing fields, empty results, malformed
   responses, and provider errors.

## Network and data handling

Use the shared `http_client()` helper where appropriate; it currently sets a
10-second timeout and a Resonance user agent. The `bounded()` helper rejects
JSON response bodies larger than 256 KiB, but it checks the size after the
response has been read. For a provider with potentially large responses, enforce
streaming/body limits before buffering.

Encode query values with a URL/query builder rather than interpolating raw user
input into a URL. Check HTTP status codes, tolerate provider schema changes,
limit the number of parsed candidates, and keep attribution and API terms in
view. Do not make live network requests from unit tests; store representative
fixtures and test the parser separately from the HTTP call.

The resolver currently uses a 0.5 confidence threshold, sorts candidates by
confidence, and continues after individual provider failures. Exact ISRC
lookups receive a fixed confidence score in the resolver. See
`crates/resonance-plugin/src/resolver.rs` before changing those semantics.

## Verify

```sh
cargo test -p resonance-plugin
cargo test -p resonance-server
```

For broader changes, run the workspace test suite with `cargo test
--workspace`.
