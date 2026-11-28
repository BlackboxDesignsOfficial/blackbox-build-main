import { BRAND_LOGO_URL, BRAND_NAME } from "@/lib/brand";

/**
 * App brand mark: the Blackbox Build logo (assets/BB.png).
 * Keeps the old component name so every existing call site (sidebar brand,
 * signed-in avatar, Account page) switches over without churn.
 */
export function GrokLogo({ size = 22 }: { size?: number }) {
  return (
    <img
      src={BRAND_LOGO_URL}
      width={size}
      height={size}
      alt={BRAND_NAME}
      title={BRAND_NAME}
      className="grok-logo brand-logo"
      draggable={false}
      style={{
        display: "block",
        width: size,
        height: size,
        objectFit: "contain",
        borderRadius: Math.round(size * 0.22),
      }}
    />
  );
}
