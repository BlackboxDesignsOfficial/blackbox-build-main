# Contributing to Blackbox Build

Thanks for your interest in Blackbox Build. Issues, pull requests and feedback are welcome.

## Development

**Package manager:** the root app uses **pnpm only** (`pnpm-lock.yaml`). Do not run `npm install` or `yarn` at the repository root: that regenerates a stale `package-lock.json` and can bring back old vulnerable versions. `remote-bridge/` may use npm on its own.

```bash
pnpm install
pnpm dev          # Tauri + Vite, identifier com.blackboxbuild.desktop.dev (runs beside an installed build)
pnpm dev:ui       # web UI only
BLACKBOX_ACP=mock pnpm dev   # mock agent, no Grok Build CLI needed
```

The default agent is the real Grok Build CLI (`grok agent stdio`).

Checks before a pull request:

```bash
pnpm deps:check   # root lockfile hygiene (no package-lock.json)
pnpm audit:prod   # production advisories (moderate and up)
pnpm typecheck
pnpm lint
pnpm test
pnpm build:ui
cd src-tauri && cargo fmt --all -- --check && cargo clippy --all-targets -- -D warnings && cargo test
```

## Workflow

1. Fork the repository and create a branch.
2. Keep each change small and focused.
3. Run the checks above.
4. Put user-visible text in the i18n catalogs (`src/i18n/messages/<locale>/`, `en` is the key authority; see `docs/llm-wiki/i18n.md`).
5. Never use `window.confirm` / `prompt` / `alert` in the UI (see `docs/llm-wiki/dialogs.md`).
6. Open a pull request that explains the motivation, the change and how you verified it.

Product rules for contributors and coding agents are in [AGENTS.md](./AGENTS.md) and [docs/llm-wiki/](./docs/llm-wiki/).

## Guidelines

- The product is **Blackbox Build** (identifier `com.blackboxbuild.desktop`, binary `blackbox-build`, links `blackbox-build://`, skin packs `.bbskin`). The Grok Build CLI and Grok models keep their own names.
- Sessions and settings live in the app data folder (override with `BLACKBOX_HOME`).
- Do not commit `node_modules`, `target`, `dist`, local tokens, `secrets.json`, `coding-embed.key` or `auth.json`.
- Report security issues as described in [SECURITY.md](./SECURITY.md), not in public issues.

## Versions and the changelog

Blackbox Build is published in the GitHub releases of [BlackboxDesignsOfficial/Blackbox-Build-App](https://github.com/BlackboxDesignsOfficial/Blackbox-Build-App/releases), and the app checks them for updates. Installers are built locally (see [docs/BUILD.md](./docs/BUILD.md)) and attached to a release tagged `vX.Y.Z` with the install guide (`docs/INSTALLER-README.md`, placed next to each installer by `scripts/place-installer-readme.mjs`). For a new version:

1. Bump `package.json`, `src-tauri/Cargo.toml` and `src-tauri/tauri.conf.json` together.
2. Add a `## [X.Y.Z] - YYYY-MM-DD` section to [CHANGELOG.md](./CHANGELOG.md) with English and Chinese bullets. The What's New popup shows only the first sentence of each bullet: keep it to one short line (at most 90 characters). Do not rewrite a released section.
3. Build and test the installers on each platform you ship.
