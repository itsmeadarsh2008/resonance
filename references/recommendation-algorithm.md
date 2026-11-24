# Audra Recommendation Engine — v2

> A complete reference for how Audra thinks, what changed from v1, why every decision was made, and how to implement and extend it.

---

## Table of Contents

1. [What Changed and Why](#1-what-changed-and-why)
2. [Architecture Overview](#2-architecture-overview)
3. [Phase System](#3-phase-system)
4. [Signal Reference](#4-signal-reference)
   - 4.1 [Personal Taste Profile](#41-personal-taste-profile)
   - 4.2 [Listening History](#42-listening-history)
   - 4.3 [Time Proximity](#43-time-proximity)
   - 4.4 [Playback Duration](#44-playback-duration)
   - 4.5 [Metadata Match](#45-metadata-match)
   - 4.6 [Embedding Similarity](#46-embedding-similarity)
   - 4.7 [Sequence Continuity](#47-sequence-continuity)
   - 4.8 [Exploration Factor](#48-exploration-factor)
   - 4.9 [Collaborative Filtering](#49-collaborative-filtering)
   - 4.10 [Recency / Freshness](#410-recency--freshness)
   - 4.11 [Onboarding Seed Match](#411-onboarding-seed-match)
5. [Retired Signals](#5-retired-signals)
6. [Weight Profiles](#6-weight-profiles)
7. [Diversity Gate](#7-diversity-gate)
8. [Scoring Pipeline (Code)](#8-scoring-pipeline-code)
9. [Cold Start Path](#9-cold-start-path)
10. [Feedback Loop Prevention](#10-feedback-loop-prevention)
11. [Tuning Guide](#11-tuning-guide)
12. [Known Limitations](#12-known-limitations)
13. [v1 → v2 Diff at a Glance](#13-v1--v2-diff-at-a-glance)

---

## 1. What Changed and Why

### The core problem with v1

v1 had one scoring table, one weight set, and everything ran through it — deduplication, recommendations, cold-start users, and power users all shared the same 12 fixed percentages. This caused four structural failures.

First, deduplication and recommendation were entangled. A signal tuned to improve diversity would silently degrade dedup accuracy, and vice versa, because they shared weights. The two systems have opposite failure modes — a dedup error that merges real tracks is permanent and uncorrectable; a bad recommendation is annoying and self-heals. They should never share a scoring path.

Second, static weights meant the algorithm was equally wrong for everyone. A user with 20 scrobbles and a user with 20,000 scrobbles received the same weight profile. For the new user, Personal Taste Profile (10% in v1) was scoring against an effectively empty vector. For the power user, Onboarding Seed Match — had it existed — would be irrelevant noise. Fixed weights cannot adapt to data availability.

Third, the 2% Exploration Factor was cosmetic. At that weight it could not meaningfully compete against signals that had strong data behind them. The feedback loop described in problem #10 was mathematically inevitable — the system would converge to a stable taste profile and stop discovering within weeks of active use.

Fourth, Global Popularity at 6% as a scored signal meant every user's recommendations had a permanent gravitational pull toward mainstream content. This is the single highest-harm bias in a recommendation system — it reduces personalisation for heavy users and makes the service indistinguishable from a chart app for light users.

### What v2 does differently

v2 makes three structural changes and several signal-level changes.

The structural changes: dedup is fully separated into its own pipeline that runs before scoring and shares no weights. A phase system replaces the single static weight table — the algorithm detects which of three user states applies and applies a different profile. A diversity gate is added as a post-score filter that enforces artist and genre spread independently of the scoring signals.

The signal changes: Exploration Factor doubles from 2% to 7% in mature users. Playback Duration rises from 4% to 10% — it is repositioned as a primary behavioral signal, not a secondary one. Global Popularity is retired entirely from the scored signal set and becomes a tie-breaker only. Personal Taste Profile rises to the top position (20%) in mature users because at that point it is the richest and most reliable signal available. Onboarding Seed Match is added as a new cold-start signal.

---

## 2. Architecture Overview

The recommendation system sits at stage 3 of a three-stage pipeline. It only ever operates on data that has already been cleaned and deduplicated.

```
Inbound scrobble event
        │
        ▼
┌─────────────────────┐
│  Stage 1            │
│  Pre-processing     │  Timestamp canonicalisation, noise filter,
│                     │  event classification, device normalisation
└─────────┬───────────┘
          │  clean event
          ▼
┌─────────────────────┐
│  Stage 2            │
│  Deduplication      │  Three-pass check: exact match, burst detection,
│  (standalone)       │  offline sync storm. Flags only — never scores.
└─────────┬───────────┘
          │  deduplicated record
          ▼
┌─────────────────────┐
│  Stage 3            │
│  Recommendation     │  Phase detection → weighted scoring →
│  Engine (Audra v2)  │  diversity gate → ranked result set
└─────────────────────┘
```

The recommendation engine itself has four internal steps:

```
1. Phase detection
   Determine user phase (cold / developing / mature)
   based on total scrobble count and phase thresholds.

2. Weight selection
   Load the weight profile for this phase.
   If user has a custom weight_config override, apply it.
   If session_track_count > 0, modulate exploration weight.

3. Signal scoring
   For each candidate track, compute a score per signal (0.0–1.0).
   Multiply each by its phase weight and sum to a total score.

4. Diversity gate
   Apply post-score filter: max 2 tracks per artist,
   max 3 tracks per genre, per window of 10 results.
   Return final ranked list.
```

The result set is cached per user with a 30-minute TTL. Cache is invalidated on any new accepted scrobble, so the first scrobble of a new session always gets a fresh recommendation set.

---

## 3. Phase System

User behaviour is fundamentally different at different levels of data richness. A single weight profile cannot serve all three user states well. The phase system detects which state applies and routes to a purpose-built weight profile.

### Phase definitions

| Phase | Scrobble count | Behaviour |
|---|---|---|
| `cold` | 0 – 50 | First-time user. Personalisation data is negligible. System leans on seeds and content signals. |
| `developing` | 51 – 500 | History is building. Personalisation becomes primary but collaborative signals are still sparse. |
| `mature` | 500+ | Rich history. Full personalisation. Feedback loop prevention becomes the primary concern. |

### Phase transitions

Transitions are gradual, not hard cuts. When a user crosses a threshold, the system blends the old and new profiles over 20 scrobbles using a linear interpolation parameter `t`:

```typescript
const t = Math.min((scrobbleCount % 20) / 20, 1)
blendedWeight[signal] = oldWeight * (1 - t) + newWeight * t
```

This prevents the jarring recommendation shift that would occur if profile A applied on scrobble 500 and profile B applied on scrobble 501.

### Phase storage

The current phase is stored on the `users` table as a text enum alongside a `phase_updated_at` timestamp. A background job re-evaluates phase on every scrobble that crosses a threshold boundary. Between boundary crossings, phase is read from the users row — no recalculation needed.

---

## 4. Signal Reference

Each signal returns a normalised score between `0.0` and `1.0`. The final score for a candidate track is:

```
finalScore = Σ (signalScore[i] × weight[i])
```

All weights in a profile sum to 1.0.

---

### 4.1 Personal Taste Profile

**Weight in mature profile: 20% (top position)**

The taste profile is a 1536-dimension embedding vector representing the user's listening identity. It is computed nightly as the weighted centroid of the embeddings of tracks the user has played, with recency decay applied — tracks played in the last 30 days have 3× the contribution weight of tracks played 6 months ago.

The signal score for a candidate track is the cosine similarity between the track's embedding and the user's taste profile vector, normalised to [0, 1]:

```typescript
score = (1 + cosineSimilarity(trackEmbedding, tasteProfileEmbedding)) / 2
```

This signal is powerful precisely because it is holistic — it captures the aggregate of everything the user has listened to and loved, not just the most recent session or top artists. A user who listens to a lot of post-punk will score post-punk-adjacent tracks highly even if they haven't heard a specific artist before.

**Why it moved to #1 in mature:** In v1 it sat at 10% and was outweighed by Listening History (18%) and Time Proximity (22%). The problem with that arrangement is that Listening History tells you what the user has already heard, and Time Proximity tells you when they heard it — neither of them says much about what the user would enjoy next. The taste profile is the only signal that captures the shape of a user's musical identity. At 500+ scrobbles it is the most data-rich, most reliable, and most personally accurate signal available. It deserves the top position.

**Implementation note:** The nightly rebuild job (`src/jobs/tasteProfile.ts`) fetches the 500 most recent scrobbles with a recency weight, retrieves their embeddings from the `tracks` table, computes the weighted centroid, and upserts it into `taste_profiles`. The HNSW index on `taste_profiles.embedding` enables approximate nearest-neighbour search in under 1ms for the recommendation query.

---

### 4.2 Listening History

**Weight in mature profile: 17%**

Measures how often the user has played a track or tracks from the same artist/album cluster, normalised by the user's overall play volume to avoid bias toward power users. A track the user has played 10 times scores higher than one they've played once. Tracks loved by the user receive a 1.5× multiplier on top.

The score is a log-normalised play frequency:

```typescript
const userPlays    = userTrackStats.playCount ?? 0
const loveBonus    = userTrackStats.loved ? 1.5 : 1.0
const rawScore     = Math.log1p(userPlays) / Math.log1p(maxUserPlays)
score              = Math.min(rawScore * loveBonus, 1.0)
```

`maxUserPlays` is the user's highest play count for any single track, used as the normalisation ceiling so the signal is relative to that user's listening intensity rather than a global absolute.

**Difference from Taste Profile:** Listening History tells you what the user has done. Taste Profile tells you what they are. A user might have high history scores for tracks they listened to intensively two years ago but have since moved away from. The taste profile, with its recency decay, reflects who they are today. Both signals are needed.

---

### 4.3 Time Proximity

**Weight in mature profile: 15% (reduced from 22% in v1)**

Measures how recently the user listened to a track or similar tracks, and whether the current time of day or day of week matches historical listening patterns. A track a user tends to play on Sunday mornings will score higher on Sunday mornings.

Three sub-components are averaged:

1. **Recency of direct plays** — how recently the user played this track. Decays exponentially with a 14-day half-life.
2. **Time-of-day affinity** — does the user's listening history show this artist/genre cluster tends to appear at this time of day? Scored using a Gaussian around the user's historical listening time distribution for this cluster.
3. **Day-of-week affinity** — same logic applied to days of the week.

**Why it dropped from 22% to 15%:** At 22% it was the dominant signal and brittle in practice. Clock drift, offline playback, and incorrect device timestamps (Problem #3) directly corrupted the time-of-day calculation. The signal is still valuable — there is real evidence that people listen to different music in the morning versus late at night — but it should support the taste and history signals, not outweigh them.

**Timestamp contract:** Time Proximity only reads from `listened_at` (the canonical, server-normalised timestamp), never from `listened_at_raw`. The pre-processing pipeline owns the contract that `listened_at` is trustworthy. This signal trusts that contract.

---

### 4.4 Playback Duration

**Weight in mature profile: 10% (raised from 4% in v1)**

The most honest implicit signal in the system. A user who plays 95% of a track, skips back 10 seconds, and plays the rest has told you something clearer than any model-derived inference. A user who plays 12% of a track before moving on has told you something equally clear.

The signal reads from `play_ratio` (stored as a generated column on the `scrobbles` table: `duration_played_sec / track_duration_sec`).

```typescript
// Average play_ratio for this user × this track, weighted toward recent plays
const recentRatios = await getRecentPlayRatios(userId, trackId, limit = 10)
const weightedAvg  = recentRatios.reduce((sum, r, i) =>
  sum + r.ratio * Math.pow(0.9, i), 0
) / recentRatios.length
score = weightedAvg  // already 0–1
```

For candidate tracks the user has never played, the signal falls back to the track's global average `play_ratio` across all users, normalised against the genre average. A track with a 0.88 average play ratio in a genre where the average is 0.72 scores higher than one at 0.65.

**Why it rose to 10%:** In v1 it sat at 4% — barely enough to influence results. Playback duration data is already being collected for noise filtering in pre-processing. Raising it to 10% costs nothing in infrastructure and significantly improves the quality of the signal mix. It also directly counteracts the problem of the system recommending tracks the user repeatedly skips (a common failure mode in systems that only track play events, not completion).

---

### 4.5 Metadata Match

**Weight in mature profile: 9%**

Measures structural similarity between a candidate track and the user's listening history using deterministic metadata fields: genre tags, artist tags, decade/era of release, and instrumentation tags where available.

Each field contributes a sub-score using Jaccard similarity on the tag sets:

```typescript
function jaccardSimilarity(a: Set<string>, b: Set<string>): number {
  const intersection = new Set([...a].filter(x => b.has(x)))
  const union        = new Set([...a, ...b])
  return union.size === 0 ? 0 : intersection.size / union.size
}

score = (
  jaccardSimilarity(trackTags, userTopTags)       * 0.4 +
  jaccardSimilarity(trackGenres, userTopGenres)   * 0.4 +
  eraMatch(trackReleaseYear, userEraDistribution) * 0.2
)
```

Metadata Match and Embedding Similarity are deliberately both present in the profile at similar weights. They are not redundant — Metadata Match is deterministic and human-curated (Last.fm tags, MusicBrainz genre data), while Embedding Similarity is learned and latent. A track can score high on one and low on the other. Together they give better coverage than either alone.

---

### 4.6 Embedding Similarity

**Weight in mature profile: 9%**

Cosine similarity between a candidate track's embedding and the embeddings of tracks in the user's listening history, using an approximate nearest-neighbour query against the HNSW index:

```sql
SELECT t.id,
       1 - (t.embedding <=> $1::vector) AS similarity
FROM tracks t
ORDER BY t.embedding <=> $1::vector
LIMIT 200
```

The `$1` parameter is the user's taste profile embedding (not a single track embedding), so the query returns the 200 tracks most similar to the user's overall listening identity. These become the candidate pool.

**Important distinction from Taste Profile:** This signal directly queries track embeddings in vector space. The Taste Profile signal measures similarity to a centroid that represents the user's aggregate identity. This signal measures geometric proximity in embedding space — which is more sensitive to local clusters and clusters of similar-sounding tracks, while the taste profile is more sensitive to the overall shape of listening behaviour.

**Embedding model:** `text-embedding-3-small` from OpenAI, fed with the concatenation of `{artist name} — {track title} [{genre tags}]`. Embeddings are generated at track creation time and refreshed nightly for any track whose metadata has changed. The background job batches requests to stay within API rate limits.

---

### 4.7 Sequence Continuity

**Weight in mature profile: 7%**

Measures whether a candidate track is a natural continuation of the user's current listening session — not their all-time history, but specifically what they have listened to in the last 30–60 minutes.

This captures session-local coherence: a user deep into a 90s britpop session should receive more britpop recommendations, even if their all-time history shows equal time spent on jazz. The taste profile captures the all-time pattern; sequence continuity captures the immediate context.

```typescript
// Get last 10 tracks in this session (gap < 30 min between plays)
const sessionTracks = await getSessionTracks(userId, limit = 10)
if (sessionTracks.length === 0) return 0

// Compute centroid of session track embeddings
const sessionCentroid = computeCentroid(sessionTracks.map(t => t.embedding))

// Score = cosine similarity of candidate to session centroid
score = cosineSimilarity(candidateEmbedding, sessionCentroid)
```

Session boundary detection uses a 30-minute gap rule — if more than 30 minutes have elapsed since the last scrobble, a new session is inferred. This is stored on the `sessions` table.

**Relationship with Exploration Factor:** Sequence Continuity and Exploration Factor are in productive tension. Sequence Continuity pushes toward staying in the current session's mood; Exploration Factor pushes away from it. The balance between them — 7% sequence vs 7% exploration in mature users — is intentional. Neither wins outright; the system stays coherent but doesn't stagnate.

---

### 4.8 Exploration Factor

**Weight in mature profile: 7% (up from 2% in v1)**

The single most important change in v2 from a long-term system health perspective. Exploration Factor injects a controlled randomness that prevents the feedback loop described in Problem #10 from converging the recommendation set to a fixed state.

It works by scoring candidate tracks inversely to how familiar they are to the user — tracks the user has never encountered, from artists they have never heard, score highest on this signal:

```typescript
const hasPlayed      = userTrackStats?.playCount > 0
const artistFamiliar = userArtistStats?.playCount > 0

let score = 0
if (!hasPlayed && !artistFamiliar) score = 1.0   // fully new
else if (!hasPlayed)               score = 0.6   // new track, known artist
else                               score = 0.1   // already played

// Add small random noise to prevent deterministic ordering among equal-score candidates
score += Math.random() * 0.05
```

**Session length modulation:** In mature users, the exploration weight is not static — it is modulated by how far into a session the user is. The logic: someone who just opened the app probably wants familiar comfort; someone 25 tracks deep is in an active listening session and more receptive to discovery.

```typescript
function modulateExploration(baseWeight: number, sessionTrackCount: number): number {
  if (sessionTrackCount < 5)  return Math.max(baseWeight * 0.6, 0.04)
  if (sessionTrackCount > 20) return Math.min(baseWeight * 1.4, 0.10)
  return baseWeight
}
```

**Why 2% was too low:** At 2%, Exploration Factor was outweighed by almost every other signal. A track with a perfect taste profile score (0.91 × 20%) would contribute 0.182 to the total. A perfectly novel track scoring 1.0 on exploration would contribute only 0.02. The exploration signal was statistically invisible. At 7%, it contributes enough to regularly surface genuinely new material in the top 20 results.

---

### 4.9 Collaborative Filtering

**Weight in mature profile: 4%**

Classic user-based collaborative filtering: find users with similar listening histories to the target user, score candidate tracks by how popular they are among those neighbours.

```typescript
// Find top 50 neighbour users by taste profile embedding similarity
const neighbours = await db.query(
  `SELECT user_id, 1 - (embedding <=> $1) AS similarity
   FROM taste_profiles
   ORDER BY embedding <=> $1
   LIMIT 50`,
  [userTasteEmbedding]
)

// Score = weighted play count among neighbours
const neighbourPlays = await getNeighbourPlayCounts(
  neighbours.map(n => n.user_id),
  trackId
)
score = normalise(
  neighbourPlays.reduce((sum, n) => sum + n.plays * n.similarity, 0)
)
```

**Why it stays low (4%) even in mature users:** Collaborative filtering is valuable but carries two persistent problems. It is biased toward popular content — tracks that many users have played show up in the neighbourhood even if they don't match the target user's specific taste. It also degrades the personalisation for users in minority taste profiles who have few genuine neighbours. Keeping it at 4% means it contributes meaningful signal from the crowd without overriding the individual-level signals that are more accurate.

In cold start it is 0%. At 0–50 scrobbles the user has no meaningful taste profile to find neighbours against. Adding noisy collaborative signal at this stage would make recommendations worse, not better.

---

### 4.10 Recency / Freshness

**Weight in mature profile: 2%**

Scores candidate tracks by how recently they were added to the Audra catalogue, with a decay function. Promotes newly discovered or newly added tracks that the user might not have encountered yet.

```typescript
const ageInDays = (Date.now() - track.createdAt.getTime()) / 86400000
score = Math.exp(-ageInDays / 30)   // 30-day half-life
```

At 2% this is a gentle nudge, not a directive. It exists to prevent catalogue stagnation — without any freshness signal, recently added tracks would need to accumulate enough play history before appearing in recommendations, creating a cold-start problem for new tracks rather than new users. The 2% weight gives new tracks a small boost into the candidate pool where they can begin accumulating real signals.

---

### 4.11 Onboarding Seed Match

**Weight in cold profile: 25% — drops to 0% in developing/mature**

A signal that only exists in the cold start phase. When a new user completes onboarding, they provide 3–5 genre seeds and optionally 1–3 artist seeds. These are stored as `onboarding_seeds` on the `users` table.

The signal scores candidate tracks by how closely they match the declared seeds:

```typescript
const seeds = user.onboardingSeeds  // { genres: [...], artists: [...] }

const genreMatch  = jaccardSimilarity(
  new Set(track.tags),
  new Set(seeds.genres)
)
const artistMatch = seeds.artists.includes(track.artistId) ? 1.0 : 0.0
const artistSimilar = await getArtistEmbeddingSimilarity(
  track.artistId,
  seeds.artists
)

score = (genreMatch * 0.5) + (artistMatch * 0.3) + (artistSimilar * 0.2)
```

This signal is the primary mechanism by which Audra gives new users tolerable recommendations from day one, before any real listening data exists. Without it, a 0-scrobble user would score near-zero on every personalisation signal and receive essentially random or popularity-driven results.

As the user crosses 50 scrobbles and enters the developing phase, this signal's weight drops to 0% and real listening signals take over. The transition is blended over 20 scrobbles.

---

## 5. Retired Signals

### Global Popularity (was 6% in v1, fully retired)

Global popularity — how many total plays a track has across all Audra users — is no longer a scored signal in any phase. It was the primary source of mainstream bias in v1. At 6% it contributed more to the final score than Playback Duration (4%) or Exploration Factor (2%), meaning the chart was effectively acting as a sixth finger on the scale, tipping results toward well-known tracks regardless of user taste.

In v2, global popularity still exists in the system but only as a **tie-breaker**: when two candidate tracks have identical final scores (rare but possible), the one with more global plays is returned first. It cannot influence the ranking in any other circumstance.

The one exception is the cold start phase, where a **genre-scoped** popularity signal is used at approximately 14% of the cold profile weight. This is scoped — it is popularity within the user's declared seed genres, not global popularity across all content. A user who seeds "ambient" does not receive pop hits; they receive the most-listened-to ambient tracks on Audra. This is retired the moment the user exits the cold phase.

### Device / Source Context (was 1% in v1, moved to pre-processing)

Device context was not really a recommendation signal — it was a data quality signal. Whether a scrobble came from an Android app, a web client, or a third-party scrobbler tells you something about how to interpret the data (what timestamp resolution to expect, whether offline sync is likely), but it does not tell you what to recommend. In v2 it lives where it belongs: in the pre-processing pipeline's device normalisation step, where it informs how events are cleaned before they reach the recommendation engine.

---

## 6. Weight Profiles

Three complete profiles. All weights sum to 1.0.

### Cold profile (0–50 scrobbles)

| Signal | Weight | Rationale |
|---|---|---|
| Onboarding Seed Match | 0.25 | Primary signal — only real personalisation data available |
| Metadata Match | 0.22 | Content-based matching against declared seeds |
| Embedding Similarity | 0.20 | Vector proximity to seed track/artist embeddings |
| Genre-scoped Popularity | 0.14 | Safety net for seed genres, not global chart |
| Exploration Factor | 0.12 | High — limited history means broad discovery is appropriate |
| Time Proximity | 0.07 | Minimal — too little history for time patterns to form |
| All other signals | 0.00 | No meaningful data to score against |

### Developing profile (51–500 scrobbles)

| Signal | Weight | Rationale |
|---|---|---|
| Listening History | 0.20 | History is now the richest personal signal |
| Personal Taste Profile | 0.18 | Profile is building but not yet fully reliable |
| Time Proximity | 0.16 | Enough plays to detect time-of-day patterns |
| Metadata Match | 0.13 | Still important as content anchor |
| Embedding Similarity | 0.10 | Vector-based content signal |
| Playback Duration | 0.08 | Duration data accumulating, starting to signal |
| Exploration Factor | 0.07 | Maintained to prevent early convergence |
| Sequence Continuity | 0.04 | Session context starting to be meaningful |
| Collaborative Filtering | 0.03 | Enters gently — neighbour graph still sparse |
| Recency / Freshness | 0.01 | Minimal freshness nudge |
| Onboarding Seed Match | 0.00 | Fully retired |

### Mature profile (500+ scrobbles)

| Signal | Weight | Rationale |
|---|---|---|
| Personal Taste Profile | 0.20 | Top position — richest, most accurate signal at this scale |
| Listening History | 0.17 | Strong complement to taste profile |
| Time Proximity | 0.15 | Well-established time patterns |
| Playback Duration | 0.10 | Repositioned as primary behavioral signal |
| Metadata Match | 0.09 | Content anchor |
| Embedding Similarity | 0.09 | Vector-based content signal |
| Sequence Continuity | 0.07 | Session coherence |
| Exploration Factor | 0.07 | Diversity maintenance — see §10 |
| Collaborative Filtering | 0.04 | Crowd signal, kept low intentionally |
| Recency / Freshness | 0.02 | Gentle catalogue freshness nudge |
| Onboarding Seed Match | 0.00 | Not applicable |

---

## 7. Diversity Gate

The diversity gate is a post-score filter, not a signal. It runs after the ranking is computed and enforces structural diversity that the scoring signals cannot guarantee on their own.

### Problem it solves

Without a gate, the top-20 results for a user who listens heavily to a single artist could contain 8 or 9 tracks from that artist — technically correct by every signal, but a terrible listening experience. The gate imposes a hard structural constraint that the scoring layer is not designed to handle.

### Rules

Per every 10 positions in the ranked result list:
- Maximum 2 tracks from the same artist
- Maximum 3 tracks from the same genre tag

These are window-local rules, not global. Positions 1–10 form window 0; positions 11–20 form window 1; and so on. An artist can appear at positions 2 and 8 (both in window 0) but not at positions 2, 8, and 14 (windows 0, 0, 1). Position 14 would be blocked for that artist.

### Implementation

```typescript
export function applyDiversityGate(
  candidates: ScoredTrack[],
  pageSize: number = 20
): ScoredTrack[] {
  const result:      ScoredTrack[]        = []
  const artistCount: Map<string, number>  = new Map()
  const genreCount:  Map<string, number>  = new Map()
  const windowSize   = 10
  const maxArtist    = 2
  const maxGenre     = 3

  for (const track of candidates) {
    if (result.length >= pageSize) break

    const window           = Math.floor(result.length / windowSize)
    const artistKey        = `${window}:${track.artistId}`
    const artistInWindow   = artistCount.get(artistKey) ?? 0

    if (artistInWindow >= maxArtist) continue

    const genreBlocked = track.genres.some(
      g => (genreCount.get(`${window}:${g}`) ?? 0) >= maxGenre
    )
    if (genreBlocked) continue

    result.push(track)
    artistCount.set(artistKey, artistInWindow + 1)
    for (const g of track.genres) {
      const gk = `${window}:${g}`
      genreCount.set(gk, (genreCount.get(gk) ?? 0) + 1)
    }
  }

  return result
}
```

### Why post-score rather than signal-based

An alternative approach would add a diversity penalty directly to the scoring function — reduce the score of a track when a same-artist track already appears high in the ranking. This is problematic because it creates scoring interactions: the score of track B depends on the score of track A, which means the algorithm is no longer independently scoring candidates, it is doing a joint optimisation. This is harder to reason about, harder to tune, and harder to debug. The post-score gate is a clean separation: score independently, then filter.

---

## 8. Scoring Pipeline (Code)

### `src/algorithm/score.ts`

```typescript
import { db }               from '../db/client'
import { detectPhase, WEIGHT_PROFILES, modulateExploration, blendPhase } from './weights'
import { applyDiversityGate }   from './diversityGate'
import * as signals             from './signals'

export interface ScoredTrack {
  trackId:      string
  artistId:     string
  genres:       string[]
  score:        number
  signalScores: Record<string, number>
}

export async function buildRecommendations(
  userId:            string,
  sessionTrackCount: number = 0,
  pageSize:          number = 20
): Promise<ScoredTrack[]> {

  // Load user context
  const user = await db.query(
    `SELECT scrobble_count, phase, weight_config, onboarding_seeds FROM users WHERE id = $1`,
    [userId]
  ).then(r => r.rows[0])

  // Detect phase and select weights
  const phase   = detectPhase(user.scrobble_count)
  let   weights = user.weight_config
    ? JSON.parse(user.weight_config)       // custom override if set
    : WEIGHT_PROFILES[phase]

  // Smooth transition around phase boundaries
  if (user.scrobble_count % 20 < 20) {
    const prevPhase = detectPhase(user.scrobble_count - 20)
    if (prevPhase !== phase) {
      weights = blendPhase(user.scrobble_count, WEIGHT_PROFILES[prevPhase], weights)
    }
  }

  // Modulate exploration for session length (mature only)
  if (phase === 'mature') {
    weights = {
      ...weights,
      explorationFactor: modulateExploration(weights.explorationFactor, sessionTrackCount)
    }
  }

  // Build candidate pool (~500 tracks via embedding ANN + history)
  const candidates = await buildCandidatePool(userId, user)

  // Score each candidate
  const context = await loadUserContext(userId)

  const scored: ScoredTrack[] = await Promise.all(
    candidates.map(async (track) => {
      const s: Record<string, number> = {}

      if (weights.onboardingSeed > 0)
        s.onboardingSeed      = await signals.onboardingSeed(track, user.onboarding_seeds)
      if (weights.listeningHistory > 0)
        s.listeningHistory    = await signals.listeningHistory(track, context)
      if (weights.personalTasteProfile > 0)
        s.personalTasteProfile = await signals.tasteProfile(track, context)
      if (weights.timeProximity > 0)
        s.timeProximity       = await signals.timeProximity(track, context)
      if (weights.metadataMatch > 0)
        s.metadataMatch       = await signals.metadataMatch(track, context)
      if (weights.embeddingSimilarity > 0)
        s.embeddingSimilarity = await signals.embeddingSimilarity(track, context)
      if (weights.sequenceContinuity > 0)
        s.sequenceContinuity  = await signals.sequenceContinuity(track, context)
      if (weights.playbackDuration > 0)
        s.playbackDuration    = await signals.playbackDuration(track, context)
      if (weights.collaborativeFilter > 0)
        s.collaborativeFilter = await signals.collaborativeFilter(track, context)
      if (weights.recencyFreshness > 0)
        s.recencyFreshness    = await signals.recencyFreshness(track)
      if (weights.explorationFactor > 0)
        s.explorationFactor   = await signals.explorationFactor(track, context)

      const totalScore = Object.entries(s).reduce(
        (sum, [key, val]) => sum + val * (weights[key as keyof typeof weights] ?? 0),
        0
      )

      return {
        trackId:      track.id,
        artistId:     track.artistId,
        genres:       track.tags ?? [],
        score:        totalScore,
        signalScores: s,
      }
    })
  )

  // Sort descending by score
  scored.sort((a, b) => b.score - a.score)

  // Apply diversity gate
  return applyDiversityGate(scored, pageSize)
}

async function buildCandidatePool(userId: string, user: any) {
  // Source 1: ANN search against taste profile embedding
  const tasteProfile = await db.query(
    `SELECT embedding FROM taste_profiles WHERE user_id = $1`, [userId]
  ).then(r => r.rows[0])

  let vectorCandidates: any[] = []
  if (tasteProfile) {
    const { rows } = await db.query(
      `SELECT t.id, t.artist_id, t.tags, t.embedding
       FROM tracks t
       WHERE 1 - (t.embedding <=> $1::vector) > 0.4
       ORDER BY t.embedding <=> $1::vector
       LIMIT 300`,
      [tasteProfile.embedding]
    )
    vectorCandidates = rows
  }

  // Source 2: Tracks from artists the user has played but not fully explored
  const { rows: artistCandidates } = await db.query(
    `SELECT DISTINCT t.id, t.artist_id, t.tags, t.embedding
     FROM tracks t
     JOIN user_artist_stats uas ON uas.artist_id = t.artist_id AND uas.user_id = $1
     LEFT JOIN user_track_stats uts ON uts.track_id = t.id AND uts.user_id = $1
     WHERE uts.track_id IS NULL
     ORDER BY uas.play_count DESC
     LIMIT 200`,
    [userId]
  )

  // Deduplicate and merge pools
  const seen  = new Set<string>()
  const pool: any[] = []
  for (const t of [...vectorCandidates, ...artistCandidates]) {
    if (!seen.has(t.id)) { seen.add(t.id); pool.push(t) }
  }

  return pool
}

async function loadUserContext(userId: string) {
  const [history, tasteProfile, session, topTags] = await Promise.all([
    db.query(
      `SELECT track_id, play_count, skip_count, total_played_sec, loved, last_played
       FROM user_track_stats WHERE user_id = $1 ORDER BY play_count DESC LIMIT 500`,
      [userId]
    ),
    db.query(
      `SELECT embedding, top_genres, top_artists, top_tags FROM taste_profiles WHERE user_id = $1`,
      [userId]
    ),
    db.query(
      `SELECT track_id FROM scrobbles
       WHERE user_id = $1 AND listened_at > NOW() - INTERVAL '90 minutes'
       ORDER BY listened_at DESC LIMIT 20`,
      [userId]
    ),
    db.query(
      `SELECT unnest(top_tags) AS tag, COUNT(*) FROM taste_profiles WHERE user_id = $1
       GROUP BY tag ORDER BY count DESC LIMIT 30`,
      [userId]
    )
  ])

  return {
    history:      history.rows,
    tasteProfile: tasteProfile.rows[0] ?? null,
    session:      session.rows,
    topTags:      topTags.rows.map((r: any) => r.tag),
  }
}
```

---

## 9. Cold Start Path

New users are the hardest case. Before any listening data exists, every personalisation signal returns 0. Without explicit handling, recommendations would be random or default to global popularity — neither is acceptable for a first-week experience.

### Three-step cold start handling

**Step 1: Onboarding (required).** On account creation, users are prompted to select 3–5 genres and optionally name 1–3 artists they like. This takes under 30 seconds and provides the minimum viable personalisation data. Audra must not let users skip this entirely — a minimum of 2 genre seeds should be required to proceed.

Stored as:
```json
{
  "genres":  ["shoegaze", "indie rock", "ambient"],
  "artists": ["uuid-of-slowdive", "uuid-of-four-tet"]
}
```

**Step 2: Cold profile.** As long as scrobble count ≤ 50, the cold weight profile applies. The Onboarding Seed Match signal (25%) dominates, backed by Metadata Match and Embedding Similarity against the seed data. Genre-scoped popularity fills the remainder as a safety net — not global Hot 100, but the most-played shoegaze and ambient tracks on Audra.

**Step 3: Graduated transition.** At 50 scrobbles the user transitions to the developing profile over 20 scrobbles. By this point Listening History and a nascent Taste Profile have enough data to take over. The seed signals fade out proportionally as the real signals build up.

### What the cold start user sees

With 2 genre seeds and 0 scrobbles, the top-20 results will be drawn from the most-played tracks tagged with those genres on Audra, filtered through the genre-scoped popularity signal, with 12% exploration to add some variety. As they scrobble, the mix shifts toward their actual listening behaviour. By scrobble 50, the recommendations should feel meaningfully personal.

---

## 10. Feedback Loop Prevention

Problem #10 from the original audit — the system reinforcing its own recommendations — is the most insidious long-term failure mode for any recommendation system. If the system only ever recommends what the user has already shown interest in, and the user only hears what the system recommends, the taste profile converges to a fixed point and the user's perceived musical world shrinks over time.

v2 addresses this through three independent mechanisms.

### Mechanism 1: Exploration Factor at 7%

At this weight, exploration is loud enough to consistently place novel tracks in the top 20 results. The session modulation ensures it is louder in longer sessions (up to 10%) and quieter when the user just opened the app (minimum 4%).

### Mechanism 2: Diversity Gate

Even if all 11 signals agree that the next 20 tracks should come from one artist and two genres, the gate enforces that no more than 2 of those tracks can appear per window of 10. This is a structural guarantee — it cannot be overridden by the signal mix.

### Mechanism 3: Taste Profile Recency Decay

The taste profile centroid is computed with recency decay (tracks from the last 30 days contribute 3× more than tracks from 6 months ago). This means the profile naturally evolves as listening changes. A user who moved from metal to jazz over six months will have a jazz-weighted profile within weeks, even though their all-time history shows more metal plays.

The combination of all three means:
- The signal mix always includes novelty (Exploration Factor)
- The output set always includes diversity (Diversity Gate)
- The profile itself evolves rather than freezing (Taste Profile decay)

---

## 11. Tuning Guide

The weight profiles are stored as named configuration, not hardcoded. This means they can be adjusted without code deploys and A/B tested across user cohorts.

### How to A/B test a weight change

1. Create an alternate weight profile in `WEIGHT_PROFILES` (e.g. `mature_experiment_a`)
2. Assign a subset of mature users to the experiment by setting `weight_config` on their user row
3. Query `signal_scores` to compare distribution of scores across signals between groups
4. Compare engagement metrics: scrobble count, session length, recommendation skip rate

### Signals to adjust if specific problems appear

| Problem | Try adjusting |
|---|---|
| Results feel repetitive week to week | Increase Exploration Factor, reduce Listening History |
| Results don't reflect current taste | Reduce Taste Profile decay half-life (more recency-weighted) |
| Sessions feel incoherent, jumpy | Increase Sequence Continuity, reduce Exploration |
| New users complain about generic results | Review onboarding seed collection; check cold profile Metadata Match weight |
| Power users see too much of one artist | Tighten Diversity Gate (reduce `maxArtist` from 2 to 1) |
| Recommendations too similar to Last.fm | Reduce Collaborative Filtering; this is the most "crowd-sourced" signal |
| New tracks never appear | Increase Recency / Freshness weight; check embedding job is running |

### Threshold sensitivity

The Diversity Gate thresholds (`maxArtist = 2`, `maxGenre = 3`, window size 10) are the most sensitive parameters in the system. A change from `maxArtist = 2` to `maxArtist = 1` would reduce per-artist representation by 50%. Adjust these only after observing actual distribution data from `signal_scores`, and always in a controlled A/B test.

---

## 12. Known Limitations

These are not bugs — they are inherent constraints of the current design that are worth understanding before extending the system.

**No ground truth.** There is no objective measure of a "correct" recommendation. Engagement signals (play, skip, love, session length) are the closest proxies, but a skip could mean "wrong song" or "I've heard this recently." The system optimises for measurable engagement, which is correlated with but not identical to user satisfaction.

**Collaborative Filtering sparsity.** At small user counts (under ~10,000 active users), the neighbour graph is too sparse for collaborative filtering to add meaningful signal. The 4% weight is appropriate for a mature platform but negligible at launch. Consider reducing it to 1–2% for the first 12 months and increasing as the user base grows.

**Embedding quality ceiling.** The recommendation quality for content signals is bounded by the quality of the track embeddings. `text-embedding-3-small` embeddings trained on track title + artist name + genre tags are good but not perfect. Tracks with minimal metadata, unusual names, or genres that are poorly represented in the training data will have lower-quality embeddings and appear less often in embedding-based results.

**Cold start for tracks.** Newly added tracks have no play history, no user stats, and may have just-generated embeddings. They rely on Recency/Freshness (2%) to appear in recommendations at all before accumulating plays. This is intentional — the system should not aggressively promote unknown tracks — but it means a great track added to the catalogue today may take weeks to reach users who would love it.

**Real-time vs batch.** The Taste Profile and Collaborative Filtering signals rely on batch-built artefacts (the nightly profile rebuild, the neighbour graph). A user who listens intensively for 4 hours in the evening will not see their profile update until the next morning. The session-level signals (Sequence Continuity, Time Proximity) do update in real time and compensate for this, but the deeper personalisation signals are always slightly behind.

---

## 13. v1 → v2 Diff at a Glance

| Signal | v1 | v2 (mature) | Change | Reason |
|---|---|---|---|---|
| Time Proximity | 22% | 15% | -7% | Overweighted, brittle vs clock drift |
| Listening History | 18% | 17% | -1% | Minor reduction, still strong |
| Metadata Match | 12% | 9% | -3% | Reduced to make room for stronger signals |
| Embedding Similarity | 12% | 9% | -3% | Same |
| Personal Taste Profile | 10% | 20% | +10% | Repositioned as primary signal in mature phase |
| Collaborative Filtering | 8% | 4% | -4% | Popularity bias, sparse at small scale |
| Global Popularity | 6% | 0% | retired | Primary source of mainstream bias |
| Sequence Continuity | 5% | 7% | +2% | Session coherence underweighted in v1 |
| Playback Duration | 4% | 10% | +6% | Honest signal, was criminally underweighted |
| Recency / Freshness | 3% | 2% | -1% | Minor |
| Exploration Factor | 2% | 7% | +5% | Critical — feedback loop prevention |
| Device / Source Context | 1% | retired | moved | Belongs in pre-processing, not scoring |
| Onboarding Seed Match | — | 25% (cold only) | new | Cold start path |
| Diversity Gate | — | post-score filter | new | Structural diversity guarantee |
| Dedup pipeline | shared | separated | fixed | Fundamental architectural fix |
| Phase system | — | 3 profiles | new | Static weights cannot serve all user states |

---

*Audra Recommendation Engine — v2 specification*  
*Follows the three-pipeline architecture: pre-processing → deduplication → recommendation*  