# TIDAL metadata and ISRC setup

Track details in listening history and recommendations use TIDAL as the
authoritative ISRC source.

1. Create or select an application in the [TIDAL Developer Portal](https://developer.tidal.com/).
2. In Resonance, open **Admin → TIDAL API**.
3. Set **Provider ID** to `tidal`, then enter the application's client ID,
   client secret, and OAuth refresh token and save.
4. Open **Details** on a track in listening history or recommendations. Resonance
   searches TIDAL's catalog and displays its ISRC when a confident match includes one.

Resonance supports both TIDAL's official v2 JSON:API (`openapi.tidal.com/v2`:
`/v2/searchResults?filter[query]=…` and `/v2/tracks?filter[isrc]=…`) and TIDAL's v1
catalog routes (`/v1/search/tracks` and `/v1/tracks?isrc=…`). When a refresh
token is configured, Resonance uses the OAuth refresh-token grant and tries
the v1 catalog routes first with automatic fallback to v2; when no refresh
token is configured, it uses the OAuth client-credentials grant against the v2
catalog routes first with fallback to v1.
The admin page's provider status reports TIDAL enabled only when both
client ID and client secret are configured. No server restart is required after
saving credentials; they are read for each metadata lookup.

Credentials are stored in the Resonance database. Protect the database and its
backups with filesystem access controls. If no confident TIDAL match is found,
the details panel reports that the ISRC was not found; it does not substitute an
ISRC from another catalog.
