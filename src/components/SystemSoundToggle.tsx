/**
 * Top-bar speaker: turns System Sound FX on and off.
 * Turning sounds on plays the sidebar-select chime as confirmation.
 */

import { createT, type Locale } from "@/i18n";
import {
  playSystemSound,
  setSystemSoundsEnabled,
  useSystemSoundsEnabled,
} from "@/lib/systemSounds";

function SpeakerIcon({ on, size = 16 }: { on: boolean; size?: number }) {
  return (
    <svg
      width={size}
      height={size}
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      strokeWidth={1.8}
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden
    >
      <path d="M11 5 6 9H3v6h3l5 4V5Z" />
      {on ? (
        <>
          <path d="M15.5 8.5a5 5 0 0 1 0 7" />
          <path d="M18.5 5.5a9 9 0 0 1 0 13" />
        </>
      ) : (
        <>
          <path d="m16 9 5 6" />
          <path d="m21 9-5 6" />
        </>
      )}
    </svg>
  );
}

export function SystemSoundToggle({ locale }: { locale: Locale }) {
  const on = useSystemSoundsEnabled();
  const t = createT(locale);
  const label = on ? t("main.soundsMute") : t("main.soundsUnmute");
  return (
    <button
      type="button"
      className={"chrome-btn main__sound-toggle" + (on ? " is-on" : "")}
      aria-label={label}
      aria-pressed={on}
      title={label}
      data-testid="system-sound-toggle"
      onClick={() => {
        const next = !on;
        void setSystemSoundsEnabled(next).then(() => {
          if (next) playSystemSound("sidebar-select");
        });
      }}
    >
      <SpeakerIcon on={on} />
    </button>
  );
}
