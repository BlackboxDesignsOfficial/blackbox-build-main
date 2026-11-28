/**
 * "Hide my name in the sidebar": the toggle (Account settings) and the
 * wrapper the sidebar footer uses. Both read one live preference, so the
 * sidebar changes the moment the box is ticked.
 */

import type { ReactNode } from "react";
import { createT } from "@/i18n";
import { setHideSidebarName, useHideSidebarName } from "@/lib/brand";

/** Renders `hidden` instead of `children` while the name is hidden. */
export function PrivateInSidebar({ children, hidden }: { children: ReactNode; hidden: ReactNode }) {
  return <>{useHideSidebarName() ? hidden : children}</>;
}

export function SidebarNamePrivacyToggle({ locale }: { locale: string }) {
  const hide = useHideSidebarName();
  const t = createT(locale as Parameters<typeof createT>[0]);
  return (
    <label
      className="account-hero__privacy"
      style={{
        display: "inline-flex",
        alignItems: "center",
        gap: 6,
        marginTop: 6,
        fontSize: 12,
        opacity: 0.85,
        cursor: "pointer",
        userSelect: "none",
      }}
    >
      <input
        type="checkbox"
        checked={hide}
        onChange={(event) => setHideSidebarName(event.target.checked)}
        data-testid="account-hide-sidebar-name"
      />
      <span>{t("account.hideSidebarName")}</span>
    </label>
  );
}
