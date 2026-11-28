import { describe, expect, it } from "vitest";
import {
  APP_RELEASES_URL,
  APP_UPDATE_INTERVAL_MS,
  appUpdateCheckDue,
  markAppUpdateChecked,
  markVersionAnnounced,
  shouldAnnounceVersion,
  type AppUpdateStorage,
} from "./appUpdate";

function memory(): AppUpdateStorage {
  const m = new Map<string, string>();
  return { getItem: (k) => m.get(k) ?? null, setItem: (k, v) => void m.set(k, v) };
}

describe("release update checks", () => {
  it("points at the Blackbox Build releases on GitHub", () => {
    expect(APP_RELEASES_URL).toBe("https://github.com/BlackboxDesignsOfficial/Blackbox-Build-App/releases");
  });

  it("checks at most once a day", () => {
    const store = memory();
    const now = 1_800_000_000_000;
    expect(appUpdateCheckDue(now, store)).toBe(true);
    markAppUpdateChecked(now, store);
    expect(appUpdateCheckDue(now + 60_000, store)).toBe(false);
    expect(appUpdateCheckDue(now + APP_UPDATE_INTERVAL_MS, store)).toBe(true);
  });

  it("announces each new version once", () => {
    const store = memory();
    expect(shouldAnnounceVersion("0.4.0", store)).toBe(true);
    markVersionAnnounced("0.4.0", store);
    expect(shouldAnnounceVersion("0.4.0", store)).toBe(false);
    expect(shouldAnnounceVersion("0.4.1", store)).toBe(true);
    expect(shouldAnnounceVersion("", store)).toBe(false);
  });
});
