/**
 * Settings → About: this build's version against the latest GitHub release of
 * Blackbox Build. Download opens the installer (or the release page) in the
 * browser; the app never installs on its own.
 */

import { useCallback, useEffect, useState } from "react";
import type { MessageKey } from "@/i18n";
import { openExternalUrl, isTauri } from "@/lib/api";
import { appUpdateCheck, type AppUpdateCheck } from "@/lib/api/appUpdate";
import { APP_RELEASES_URL, markAppUpdateChecked } from "@/lib/appUpdate";

export function AppUpdateRow({
  t,
  autoCheck = false,
}: {
  t: (key: MessageKey, vars?: Record<string, string | number>) => string;
  /** Check once when the row mounts (Settings → About). */
  autoCheck?: boolean;
}) {
  const [busy, setBusy] = useState(false);
  const [result, setResult] = useState<AppUpdateCheck | null>(null);
  const [error, setError] = useState<string | null>(null);

  const check = useCallback(async () => {
    if (!isTauri()) return;
    setBusy(true);
    setError(null);
    try {
      setResult(await appUpdateCheck());
      markAppUpdateChecked();
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  }, []);

  useEffect(() => {
    if (autoCheck) void check();
  }, [autoCheck, check]);

  const open = (url: string) => {
    void openExternalUrl(url).catch((e) => setError(String(e)));
  };

  const status = error
    ? t("settings.appUpdate.failed", { error })
    : busy
      ? t("settings.appUpdate.checking")
      : !result
        ? ""
        : result.noReleases
          ? t("settings.appUpdate.noReleases")
          : result.updateAvailable && result.latest
            ? t("settings.appUpdate.available", { version: result.latest })
            : t("settings.appUpdate.latest", { version: result.current });

  return (
    <div className="settings-row settings-row--stack">
      <div className="settings-row__text">
        <div className="settings-row__label">{t("settings.appUpdate.title")}</div>
        <div className="settings-row__desc">{t("settings.appUpdate.desc")}</div>
      </div>
      <div className="settings-cli-update">
        {busy || result || error ? (
          <div className="settings-cli-update__meta" role="status">
            <span className="settings-cli-update__meta-item">{status}</span>
          </div>
        ) : null}
        <div className="settings-cli-update__actions">
          <button type="button" className="btn btn--solid" disabled={busy} onClick={() => void check()}>
            {busy ? t("settings.appUpdate.checking") : t("settings.appUpdate.check")}
          </button>
          {result?.updateAvailable ? (
            <button type="button" className="btn btn--ghost" onClick={() => open(result.downloadUrl || result.htmlUrl)}>
              {t("settings.appUpdate.download")}
            </button>
          ) : null}
          {result && !result.noReleases ? (
            <button type="button" className="btn btn--ghost" onClick={() => open(result.htmlUrl || APP_RELEASES_URL)}>
              {t("settings.appUpdate.notes")}
            </button>
          ) : null}
        </div>
      </div>
    </div>
  );
}
