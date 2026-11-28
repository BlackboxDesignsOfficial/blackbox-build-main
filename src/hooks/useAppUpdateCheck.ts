/**
 * Once a day, when the workbench is ready, check the GitHub releases of
 * Blackbox Build and say once (a toast) when a newer version is out. Settings →
 * About shows it and opens the download. Quiet when offline or nothing is new.
 * Hosts must not put this state on App / AppWorkbench.
 */

import { useEffect } from "react";
import { appUpdateCheck } from "@/lib/api/appUpdate";
import {
  appUpdateCheckDue,
  markAppUpdateChecked,
  markVersionAnnounced,
  shouldAnnounceVersion,
} from "@/lib/appUpdate";

/** Wait after the gate opens so startup work goes first. */
const START_DELAY_MS = 8000;

export function useAppUpdateCheck(opts: {
  gateReady: boolean;
  /** Text for the toast, e.g. t("settings.appUpdate.toast", { version }). */
  announce: (version: string) => string;
  showToast: (message: string, ms: number) => void;
}): void {
  const { gateReady, announce, showToast } = opts;
  useEffect(() => {
    if (!gateReady || !appUpdateCheckDue()) return;
    let live = true;
    const timer = window.setTimeout(() => {
      markAppUpdateChecked();
      void appUpdateCheck()
        .then((r) => {
          if (!live || !r?.updateAvailable || !r.latest) return;
          if (!shouldAnnounceVersion(r.latest)) return;
          markVersionAnnounced(r.latest);
          showToast(announce(r.latest), 9000);
        })
        .catch(() => undefined);
    }, START_DELAY_MS);
    return () => {
      live = false;
      window.clearTimeout(timer);
    };
    // Once per gate opening; the text callbacks may change identity with the locale.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [gateReady]);
}
