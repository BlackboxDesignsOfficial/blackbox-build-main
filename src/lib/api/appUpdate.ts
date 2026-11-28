/** API domain: release updates (Rust `app_update.rs`). */

import { invoke, isTauri } from "./host";

export type AppUpdateAsset = { name: string; url: string; size: number };

export type AppUpdateCheck = {
  current: string;
  latest: string | null;
  updateAvailable: boolean;
  /** The release page, or the releases list when nothing is published yet. */
  htmlUrl: string;
  /** This platform's installer in the latest release, when it has one. */
  downloadUrl: string | null;
  name: string | null;
  publishedAt: string | null;
  notes: string | null;
  assets: AppUpdateAsset[];
  noReleases: boolean;
};

/** The latest release of Blackbox Build on GitHub, compared with this build. Null outside the desktop app. */
export async function appUpdateCheck(): Promise<AppUpdateCheck | null> {
  if (!isTauri()) return null;
  return invoke<AppUpdateCheck>("app_update_check");
}
