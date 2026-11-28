/**
 * Appearance → Colour: presets, a custom picker, or RGB cycling, on top of the
 * chosen skin. "Skin" hands the colours back to the skin.
 */

import {
  ACCENT_PRESETS,
  resolveAccent,
  saveAccentPrefs,
  useAccentPrefs,
  type AccentMode,
  type AccentPrefs,
} from "@/lib/accentColors";

const MODES: Array<{ id: AccentMode; label: string }> = [
  { id: "skin", label: "Skin" },
  { id: "preset", label: "Preset" },
  { id: "custom", label: "Custom" },
  { id: "rgb", label: "RGB" },
];

function Dots({ colors }: { colors: string[] }) {
  return (
    <span className="bb-accent__dots" aria-hidden>
      {colors.map((c, i) => (
        <span key={i} style={{ background: c }} />
      ))}
    </span>
  );
}

export function AccentColorPanel() {
  const prefs = useAccentPrefs();
  const set = (patch: Partial<AccentPrefs>) => saveAccentPrefs({ ...prefs, ...patch });
  const custom = resolveAccent({ ...prefs, mode: "custom" });
  return (
    <div className="bb-accent" data-testid="accent-color-panel">
      <div className="bb-accent__head">
        <span className="bb-accent__title">Colour</span>
        <div className="bb-accent__modes" role="radiogroup" aria-label="Colour mode">
          {MODES.map((m) => (
            <button
              key={m.id}
              type="button"
              role="radio"
              aria-checked={prefs.mode === m.id}
              className={"bb-accent__mode" + (prefs.mode === m.id ? " is-on" : "")}
              onClick={() => set({ mode: m.id })}
            >
              {m.label}
            </button>
          ))}
        </div>
      </div>

      <div className="bb-accent__grid" role="listbox" aria-label="Colour presets">
        {ACCENT_PRESETS.map((p) => {
          const on = prefs.mode === "preset" && prefs.preset === p.id;
          return (
            <button
              key={p.id}
              type="button"
              role="option"
              aria-selected={on}
              className={"bb-accent__preset" + (on ? " is-on" : "")}
              onClick={() => set({ mode: "preset", preset: p.id })}
            >
              <Dots colors={[p.primary, p.signal, p.select]} />
              <span>{p.name}</span>
            </button>
          );
        })}
      </div>

      <div className="bb-accent__row">
        <label className="bb-accent__pick">
          <input type="color" value={prefs.primary} onChange={(e) => set({ mode: "custom", primary: e.target.value })} />
          <span>Primary {prefs.primary.toUpperCase()}</span>
        </label>
        <label className="bb-accent__pick">
          <input type="color" value={prefs.secondary} onChange={(e) => set({ mode: "custom", secondary: e.target.value })} />
          <span>Secondary {prefs.secondary.toUpperCase()}</span>
        </label>
        {custom ? <Dots colors={[custom.primary, custom.signal, custom.select]} /> : null}
      </div>

      <div className="bb-accent__row">
        <button
          type="button"
          className={"bb-accent__rgb" + (prefs.mode === "rgb" ? " is-on" : "")}
          aria-pressed={prefs.mode === "rgb"}
          onClick={() => set({ mode: prefs.mode === "rgb" ? "skin" : "rgb" })}
        >
          RGB cycle
        </button>
        <label className="bb-accent__speed">
          <span>Speed</span>
          <input
            type="range"
            min={3}
            max={60}
            step={1}
            value={63 - prefs.speed}
            onChange={(e) => set({ speed: 63 - Number(e.target.value) })}
            aria-label="RGB speed"
          />
          <span className="bb-accent__speed-value">{prefs.speed}s / cycle</span>
        </label>
      </div>
    </div>
  );
}
