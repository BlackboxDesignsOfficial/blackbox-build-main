/**
 * Training sets from your own documentation and examples: the Training sets
 * tab imports a folder (one set per subfolder), a single document, or a
 * training set's JSON (`neuro_pack_import_docs`), teaches it into memory, and
 * memory's vectors fill in the background so recall finds every passage by
 * meaning as well as by words.
 */

import type { ImportedSet } from "@/lib/api/neuroWorkspace";

/** What an import did, in one line. */
export function importSummary(sets: ImportedSet[], meaning: boolean): string {
  if (!sets.length) return "Nothing imported.";
  const one = (s: ImportedSet) => {
    const from = s.files > 1 ? ` from ${s.files} files` : "";
    const change = s.added || s.removed ? ` (${s.added} new${s.removed ? `, ${s.removed} gone` : ""})` : " (unchanged)";
    return `${s.title}: ${s.passages} passages${from}${change}${s.capped ? ", capped" : ""}`;
  };
  const how = meaning
    ? "Their vectors fill in the background, so recall finds them by meaning as well as by words."
    : "Recall finds them by words; an embedding model (Settings → Account → Embed model) finds them by meaning too.";
  return `Imported ${sets.length} training set${sets.length === 1 ? "" : "s"}: ${sets.map(one).join("; ")}. ${how}`;
}
