# Audra v2 recommendations

Audra uses local listen history and catalog metadata for recommendations. To
enable semantic similarity and nightly profile rebuilding, configure
`JINA_API_KEY` in the server process environment. Audra sends batches of
`artist — track [genre/tag metadata]` strings to Jina's Embeddings API and
caches the returned `jina-embeddings-v5-text-small` vectors in SQLite. Jina
receives catalog track text, not usernames, account IDs, or listen-event records.
If `TYPESAFE_API_KEY` is configured, Jev separately receives seed preferences,
top artists, up to 20 aggregated history tracks, up to 10 recent-session tracks,
and one candidate at a time. It does not receive usernames, account IDs, or
timestamps.

Without the key, recommendations continue to work using the available
non-embedding signals. Embedding failures also degrade to those signals rather
than failing the recommendation request.

New accounts must choose 2–5 genre seeds and may add up to 3 artist seeds.
Existing users can review or update seeds through
`GET`/`PUT /api/v1/users/{username}/recommendation-seeds`.

The recommendations endpoint returns 50 tracks by default (maximum 100 per
batch). Use `offset` to page through a stable snapshot of up to 500 ranked
candidates. Pass `refresh=true` to recompute and replace the 30-minute cached
snapshot. Otherwise, offset requests page through the same snapshot so tracks
do not repeat between batches. The web page's Refresh button advances to the
next batch, then starts a fresh snapshot when the current one is exhausted.

For progressive updates, use
`GET /api/v1/users/{username}/recommendations/stream` with the same query
parameters and bearer authentication. It emits `recommendations` SSE events:
a provisional local ranking first in 2–3-track chunks when candidates are
available, then appends the final ranking in the same chunk sizes after
configured semantic signals finish. Clients should append chunks marked
`append: true` to the visible list tail and deduplicate tracks that are already
present. The ordinary JSON endpoint remains available for clients that do not
support server-sent events.

To populate the catalog embeddings and rebuild stored taste-profile centroids,
run the operator job periodically (for example, nightly):

```sh
JINA_API_KEY=... cargo run -p resonance -- admin rebuild-recommendation-embeddings --db resonance.sqlite
```

The command is repeatable: it submits only missing vectors or vectors from an
older embedding model, then rebuilds each user's profile from up to 500 recent
embedded tracks. Keep the API key out of source control and logs. The online
recommendation endpoint can also fill missing vectors in bounded batches when
the key is configured.

Optionally, configure `TYPESAFE_API_KEY` to add Jev's bounded taste-fit,
listening-history, and session judgments to the ranked shortlist. Jev calls are
limited to at most 40 candidates per recommendation request; Jina vectors and
Jev judgments remain independent signals.
