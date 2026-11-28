/**
 * Centre-of-chat brand on an empty session: the BB logo and "Blackbox Build".
 * Replaces the subscription mark (SuperGrok / plan tier) that used to sit here.
 */

import { BRAND_LOGO_URL, BRAND_NAME } from "@/lib/brand";

export function BlackboxWelcomeMark({ size = 72 }: { size?: number }) {
  return (
    <div className="bb-welcome-mark" data-testid="bb-welcome-mark">
      <img
        className="bb-welcome-mark__logo"
        src={BRAND_LOGO_URL}
        width={size}
        height={size}
        alt=""
        draggable={false}
      />
      <span className="bb-welcome-mark__name">{BRAND_NAME}</span>
    </div>
  );
}
