#!/usr/bin/env node
/**
 * Put docs/INSTALLER-README.md, as README.md, next to every installer the
 * build produced (src-tauri/target/<target?>/release/bundle/<kind>/). Run it
 * after `pnpm tauri build`; `pnpm build` (scripts/build-local.sh) runs it.
 */
import { copyFileSync, existsSync, readdirSync, statSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const root = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const readme = join(root, "docs", "INSTALLER-README.md");
const target = join(root, "src-tauri", "target");
const INSTALLER = /(-setup\.exe|\.msi|\.dmg|\.appimage|\.deb|\.rpm)$/i;

if (!existsSync(readme)) {
  console.error(`missing ${readme}`);
  process.exit(1);
}
const bundles = [];
const isDir = (p) => {
  try {
    return statSync(p).isDirectory();
  } catch {
    return false;
  }
};
// target/release/bundle and target/<triple>/release/bundle
for (const first of existsSync(target) ? readdirSync(target) : []) {
  for (const candidate of [join(target, first, "bundle"), join(target, first, "release", "bundle")]) {
    if (isDir(candidate)) bundles.push(candidate);
  }
}
let placed = 0;
for (const bundle of new Set(bundles)) {
  for (const kind of readdirSync(bundle)) {
    const dir = join(bundle, kind);
    if (!isDir(dir) || !readdirSync(dir).some((f) => INSTALLER.test(f))) continue;
    copyFileSync(readme, join(dir, "README.md"));
    console.log(`README.md → ${dir}`);
    placed += 1;
  }
}
if (!placed) console.log("No installers found under src-tauri/target yet.");
