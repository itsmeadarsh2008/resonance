/**
 * Normalize listening-history export files into the canonical CSV the
 * server `csv` import already accepts (`artist,track,album,listened_at`).
 *
 * Supports the two shapes Last.fm exporters produce:
 * - CSV with a header row (`uts,utc_time,artist,…,album,…,track,…` —
 *   `uts` maps to `listened_at`; the generic `artist/track/album`,
 *   `listened_at`/`timestamp` aliases keep working too).
 * - JSON page arrays (`[{"track": [...], "@attr": …}, …]`, a bare
 *   `{"recenttracks": {"track": [...]}}` page, or a bare track array),
 *   with `artist: {"#text"}`, `name`, `album: {"#text"}`, `date: {uts}`.
 *
 * Pure and dependency-free so it runs in the browser and under plain
 * node for verification. Rows missing artist or track are skipped and
 * counted; unparseable timestamps are left empty (the server defaults
 * them) and counted separately.
 */

export interface HistoryRow {
  artist: string;
  track: string;
  album: string;
  listened_at: string;
}

export interface HistoryParseResult {
  rows: HistoryRow[];
  /** Rows dropped for missing artist or track. */
  skipped: number;
  /** Rows kept with an empty timestamp. */
  missingTimestamp: number;
  warnings: string[];
}

function parseCsv(text: string): string[][] {
  const rows: string[][] = [];
  let row: string[] = [];
  let field = "";
  let quoted = false;
  let i = 0;
  // Normalize lone CR (old Mac exports) so \n is the only line break.
  const src = text.replace(/\r\n?/g, "\n");
  const pushField = () => {
    row.push(field);
    field = "";
  };
  const pushRow = () => {
    // Skip blank lines (a single empty field).
    if (!(row.length === 1 && row[0] === "")) rows.push(row);
    row = [];
  };
  while (i < src.length) {
    const c = src[i];
    if (quoted) {
      if (c === '"') {
        if (src[i + 1] === '"') {
          field += '"';
          i += 2;
        } else {
          quoted = false;
          i += 1;
        }
      } else {
        field += c;
        i += 1;
      }
    } else if (c === '"') {
      quoted = true;
      i += 1;
    } else if (c === ",") {
      pushField();
      i += 1;
    } else if (c === "\n") {
      pushField();
      pushRow();
      i += 1;
    } else {
      field += c;
      i += 1;
    }
  }
  pushField();
  pushRow();
  return rows;
}

function escCsv(value: string): string {
  return /[",\n]/.test(value) ? `"${value.replace(/"/g, '""')}"` : value;
}

export function rowsToCsv(rows: HistoryRow[]): string {
  const out = ["artist,track,album,listened_at"];
  for (const r of rows) {
    out.push(
      [r.artist, r.track, r.album, r.listened_at].map(escCsv).join(","),
    );
  }
  return out.join("\n") + "\n";
}

function toTimestamp(raw: unknown): string {
  if (typeof raw === "number" && Number.isFinite(raw) && raw > 0) {
    return String(Math.floor(raw));
  }
  if (typeof raw !== "string") return "";
  const t = raw.trim();
  if (/^\d+$/.test(t)) return String(parseInt(t, 10));
  const parsed = Date.parse(t);
  return Number.isNaN(parsed) ? "" : String(Math.floor(parsed / 1000));
}

function textOf(value: unknown): string {
  if (typeof value === "string") return value.trim();
  if (value !== null && typeof value === "object") {
    const maybe = (value as Record<string, unknown>)["#text"];
    if (typeof maybe === "string") return maybe.trim();
  }
  return "";
}

function trackToRow(track: unknown): HistoryRow | null {
  if (track === null || typeof track !== "object") return null;
  const t = track as Record<string, unknown>;
  const artist = textOf(t["artist"]);
  const title = textOf(t["name"] ?? t["track"] ?? t["title"]);
  if (!artist || !title) return null;
  const album = textOf(t["album"]);
  const date = t["date"];
  const uts =
    date !== null && typeof date === "object"
      ? (date as Record<string, unknown>)["uts"]
      : date;
  return { artist, track: title, album, listened_at: toTimestamp(uts) };
}

function collectJsonTracks(value: unknown): unknown[] {
  if (Array.isArray(value)) {
    const out: unknown[] = [];
    for (const el of value) {
      if (el !== null && typeof el === "object") {
        const rec = el as Record<string, unknown>;
        if (Array.isArray(rec["track"])) {
          out.push(...(rec["track"] as unknown[]));
          continue;
        }
        const recent = rec["recenttracks"];
        if (
          recent !== null &&
          typeof recent === "object" &&
          Array.isArray((recent as Record<string, unknown>)["track"])
        ) {
          out.push(...((recent as Record<string, unknown>)["track"] as unknown[]));
          continue;
        }
      }
      out.push(el);
    }
    return out;
  }
  if (value !== null && typeof value === "object") {
    const rec = value as Record<string, unknown>;
    if (Array.isArray(rec["track"])) return rec["track"] as unknown[];
    const recent = rec["recenttracks"];
    if (
      recent !== null &&
      typeof recent === "object" &&
      Array.isArray((recent as Record<string, unknown>)["track"])
    ) {
      return (recent as Record<string, unknown>)["track"] as unknown[];
    }
    return [value];
  }
  return [];
}

function parseJsonFile(text: string): HistoryParseResult {
  const result: HistoryParseResult = { rows: [], skipped: 0, missingTimestamp: 0, warnings: [] };
  let parsed: unknown;
  try {
    parsed = JSON.parse(text);
  } catch {
    result.warnings.push("Not valid JSON.");
    return result;
  }
  for (const track of collectJsonTracks(parsed)) {
    const row = trackToRow(track);
    if (!row) {
      result.skipped += 1;
      continue;
    }
    if (!row.listened_at) result.missingTimestamp += 1;
    result.rows.push(row);
  }
  if (result.rows.length === 0 && result.skipped === 0) {
    result.warnings.push("No scrobbles found in this JSON file.");
  }
  return result;
}

function parseCsvFile(text: string): HistoryParseResult {
  const result: HistoryParseResult = { rows: [], skipped: 0, missingTimestamp: 0, warnings: [] };
  const table = parseCsv(text);
  if (table.length === 0) {
    result.warnings.push("Empty CSV file.");
    return result;
  }
  const header = table[0].map((h) => h.trim().toLowerCase().replace(/^\uFEFF/, ""));
  const col = (names: string[]): number =>
    header.findIndex((h) => names.indexOf(h) !== -1);
  const ai = col(["artist", "artist_name"]);
  const ti = col(["track", "track_name", "title", "song"]);
  if (ai === -1 || ti === -1) {
    result.warnings.push("CSV needs artist and track columns.");
    return result;
  }
  const albumI = col(["album", "album_name", "record"]);
  // Last.fm exports timestamp as `uts`; generic exports use listened_at/timestamp.
  const tsI = col(["listened_at", "timestamp", "uts", "time", "date"]);
  for (const record of table.slice(1)) {
    const artist = (record[ai] ?? "").trim();
    const title = (record[ti] ?? "").trim();
    if (!artist || !title) {
      result.skipped += 1;
      continue;
    }
    const album = albumI === -1 ? "" : (record[albumI] ?? "").trim();
    const listened_at = tsI === -1 ? "" : toTimestamp(record[tsI] ?? "");
    if (!listened_at) result.missingTimestamp += 1;
    result.rows.push({ artist, track: title, album, listened_at });
  }
  return result;
}

/** Dispatch on file extension; unknown extensions try JSON, then CSV. */
export function parseHistoryFile(fileName: string, text: string): HistoryParseResult {
  const lower = fileName.toLowerCase();
  if (lower.endsWith(".json")) return parseJsonFile(text);
  if (lower.endsWith(".csv") || lower.endsWith(".tsv")) return parseCsvFile(text);
  const asJson = parseJsonFile(text);
  if (asJson.rows.length > 0) return asJson;
  return parseCsvFile(text);
}
