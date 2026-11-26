export type CompatibilityRating =
  | "Not enough data"
  | "Very Low"
  | "Low"
  | "Moderate"
  | "High"
  | "Very High"
  | "Super"
  | "Ultra";

export interface TasteComparison {
  user: string;
  other: string;
  score: number;
  compatibility_score: number;
  coverage_score: number;
  rating: CompatibilityRating;
  shared_count: number;
  artists_user: number;
  artists_other: number;
  shared_artists: { artist: string; plays_user: number; plays_other: number }[];
}

export function sharedArtistsSummary(
  comparison: Pick<TasteComparison, "shared_count" | "shared_artists">,
): string {
  const artists = comparison.shared_artists.slice(0, 3).map(({ artist }) => artist);
  if (artists.length === 0) return "You don't have any shared artists yet.";

  const names =
    artists.length === 1
      ? artists[0]
      : `${artists.slice(0, -1).join(", ")} and ${artists[artists.length - 1]}`;
  const suffix = comparison.shared_count > artists.length ? ", among other artists." : ".";
  return `You both listen to ${names}${suffix}`;
}
