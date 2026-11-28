# Building Blackbox Build

Blackbox Build is published in the GitHub releases of [BlackboxDesignsOfficial/Blackbox-Build-App](https://github.com/BlackboxDesignsOfficial/Blackbox-Build-App/releases). The app checks the latest release once a day and in **Settings → About → Check for updates**, and offers its installer; it never downloads or installs on its own. To publish a version, build the installers yourself, on your own machine, and attach them to a GitHub release (tag `vX.Y.Z`, the version in `package.json`). This page covers the toolchain, the build commands, where the installers land and the usual problems.

Every installer gets the short install guide next to it: `docs/INSTALLER-README.md` copied as `README.md` (`node scripts/place-installer-readme.mjs`, which `pnpm build` runs; after a plain `pnpm tauri build`, run it yourself). Attach it to the release too.

| Platform | Rust target | Builds on | Installers |
|----------|-------------|-----------|------------|
| Windows x64 | `x86_64-pc-windows-msvc` | Windows, or macOS / Linux with `cargo-xwin` | NSIS `*-setup.exe` (+ optional portable zip) |
| macOS Apple Silicon | `aarch64-apple-darwin` | macOS | `.app` + `.dmg` |
| macOS Intel | `x86_64-apple-darwin` | macOS (cross-built on Apple Silicon) | `.app` + `.dmg` |
| Linux x64 | `x86_64-unknown-linux-gnu` | Linux | AppImage, `.deb`, `.rpm` |

Cross-building Windows installers from macOS / Linux uses Tauri's runner, `cargo-xwin` + `makensis` ([Tauri docs](https://v2.tauri.app/distribute/windows-installer/#build-windows-apps-on-linux-and-macos)).

## Window chrome

| Platform | Config | UI |
|----------|--------|----|
| macOS | `tauri.macos.conf.json`: `decorations` + `titleBarStyle: Overlay` + transparent sidebar | native traffic lights |
| Windows | `tauri.windows.conf.json`: `decorations: false`, opaque | drawn minimise / maximise / close |

Closing the window hides it to the tray; quit from the tray menu.

## 1. Toolchain

All platforms: **Node.js 22+**, **pnpm 9+**, stable **Rust** ([rustup](https://rustup.rs)).

```bash
pnpm install
pnpm setup:cross   # Rust targets, and on macOS the cargo-xwin / NSIS / LLVM check
```

**Windows**
- [Visual Studio Build Tools](https://visualstudio.microsoft.com/visual-cpp-build-tools/) with *Desktop development with C++*.
- [WebView2 Runtime](https://developer.microsoft.com/microsoft-edge/webview2/) (included in Windows 11 and current Windows 10).
- The MSVC Rust toolchain: `rustup default stable-x86_64-pc-windows-msvc`.

**macOS**
- Xcode Command Line Tools: `xcode-select --install`.
- Intel builds on Apple Silicon: `rustup target add x86_64-apple-darwin` (the script does it).
- Windows cross-builds:
  ```bash
  brew install llvm makensis
  cargo install --locked cargo-xwin
  export PATH="/opt/homebrew/opt/llvm/bin:$PATH"   # clang-cl on Apple Silicon
  ```
  The first Windows build downloads the MSVC CRT / SDK into `~/.cache/cargo-xwin`.

**Linux**
```bash
# Debian / Ubuntu (Ayatana only: libappindicator3-dev conflicts with libayatana-appindicator3-dev)
sudo apt install libwebkit2gtk-4.1-dev librsvg2-dev patchelf libgtk-3-dev libayatana-appindicator3-dev libssl-dev rpm

# Arch
sudo pacman -S webkit2gtk-4.1 base-devel curl wget file openssl appmenu-gtk-module libappindicator-gtk3 librsvg
```

### `pnpm dev` beside an installed build

`pnpm dev` merges [`src-tauri/tauri.dev.conf.json`](../src-tauri/tauri.dev.conf.json): identifier `com.blackboxbuild.desktop.dev`, product **Blackbox Build Dev**, dev icons from `src-tauri/icons/dev`. Its single-instance lock, taskbar grouping and notifications are separate from the installed app; both use the same data folder unless `BLACKBOX_HOME` points elsewhere (`scripts/dev-white-icon.sh` uses a temporary one). Do not run bare `tauri dev` without `--config`: it takes the installed app's single-instance lock.

## 2. Build commands

```bash
pnpm build:help         # every target

pnpm tauri build        # Windows, native (PowerShell or cmd)
pnpm build              # this machine (macOS / Linux; the script needs bash)
pnpm build:mac          # this Mac: .app + .dmg
pnpm build:mac-arm      # Apple Silicon
pnpm build:mac-intel    # Intel Mac
pnpm build:mac-all      # both Mac targets (macOS only)
pnpm build:win          # Windows x64 NSIS (native, or cargo-xwin on macOS / Linux)
pnpm build:linux        # AppImage / .deb / .rpm (Linux only)
pnpm build:all          # mac-arm + mac-intel + win (macOS only)
```

Output:

```text
src-tauri/target/[<target>/]release/bundle/
  nsis/       Blackbox Build_<version>_x64-setup.exe
  macos/      Blackbox Build.app
  dmg/        Blackbox Build_<version>_<arch>.dmg
  appimage/   AppImage
  deb/        .deb
  rpm/        .rpm
src-tauri/target/[<target>/]release/blackbox-build(.exe)   the bare binary
```

A native Windows build (`pnpm tauri build`) writes to `src-tauri/target/release/`; builds with `--target` (the scripts) write to `src-tauri/target/<target>/release/`.

**Portable Windows zip** (after a Windows build): `bash scripts/package-windows-portable.sh` packs `blackbox-build.exe` into `Blackbox-Build_<version>_x64-portable.zip`. It still needs WebView2 and the Grok Build CLI on the target machine.

**Upgrading an installed build.** Install the new setup over the old one. Settings, sessions, memory and the Coding Agent setup live in the data folder and are kept. Builds made before the app had its own name are migrated on first launch (data folder, WebView storage, keychain entries, deep links, skin packs); the NSIS installer also removes the old executable and its link / file-type registrations when they point into the install folder.

### Signing (optional)

Unsigned builds work; Windows SmartScreen and macOS Gatekeeper warn on first launch.

- **Windows Authenticode** needs a code-signing certificate (OV / EV). Import the `.pfx`, then add `bundle.windows.certificateThumbprint`, `digestAlgorithm: "sha256"` and a `timestampUrl` in a local config file passed with `tauri build --config <file>` ([Tauri: Windows signing](https://v2.tauri.app/distribute/sign/windows/)).
- **macOS** signs and notarises when `APPLE_SIGNING_IDENTITY`, `APPLE_CERTIFICATE` / `APPLE_CERTIFICATE_PASSWORD` and the notarisation variables (`APPLE_API_ISSUER`, `APPLE_API_KEY`, `APPLE_API_KEY_PATH`, or Apple ID credentials) are set in the build environment ([Tauri: macOS signing](https://v2.tauri.app/distribute/sign/macos/)).

## 3. Version numbers

Keep these equal:

- `package.json` → `version`
- `src-tauri/tauri.conf.json` → `version`
- `src-tauri/Cargo.toml` → `[package].version`

Add a `## [X.Y.Z]` section to `CHANGELOG.md` for the What's New popup (rules at the top of that file). The About page shows the version when `HEAD` is exactly a `vX.Y.Z` tag, otherwise the short commit hash.

## 4. Known issue: AppImage black window (AMD + Hyprland / Wayland)

The AppImage carries the WebKitGTK of an Ubuntu 22.04 build environment. On some AMD + Hyprland setups it logs `Could not create default EGL display: EGL_BAD_PARAMETER` and the window stays black while the app itself (media, agent, sign-in) keeps working. The cause is the bundled WebKit's EGL stack, not the app: `.deb` / `.rpm` link the system WebKit and are not affected.

When the system has WebKitGTK 4.1, the AppImage re-executes itself with `WEBKIT_EXEC_PATH` / `LD_LIBRARY_PATH` pointing at it (`src-tauri/src/linux_webkit.rs`). That avoids the black window and the `SIGBUS` in a leftover `WebKitNetworkProcess` when the squashfs unmounts. `GROK_SKIP_SYSTEM_WEBKIT=1` keeps the bundled WebKit. Other workarounds: `WEBKIT_DISABLE_DMABUF_RENDERER=1`, or `scripts/run-linux-appimage-system-webkit.sh`, which extracts the AppImage and runs it against the system WebKit.

## 5. Troubleshooting

| Symptom | Fix |
|---------|-----|
| `link.exe` not found (Windows) | Install Visual Studio Build Tools with *Desktop development with C++*. |
| `failed to run light.exe` while building an MSI | Turn on the VBSCRIPT optional Windows feature, or build NSIS only. |
| macOS Intel target missing | `rustup target add x86_64-apple-darwin`. |
| Windows cross-build: missing makensis / clang-cl | `brew install makensis llvm`; `export PATH="$(brew --prefix llvm)/bin:$PATH"`. |
| The first cargo-xwin build is slow | Expected: it downloads the CRT / SDK (cache in `~/.cache/cargo-xwin`). |
| macOS says the app is damaged | Unsigned build: System Settings → Privacy & Security → Open Anyway, or `xattr -cr "/Applications/Blackbox Build.app"`. |
| `pnpm install` skips dev tools | `NODE_ENV=production` is set: use `pnpm install --production=false`. |
| Packages missing under OneDrive | OneDrive removed pnpm's links: `pnpm install --frozen-lockfile --prefer-offline --production=false --force`. |
| The app cannot find the Grok CLI (Windows) | Install Grok Build and make sure `grok.exe` is in `%USERPROFILE%\.grok\bin` or on `PATH`. |
| Rebuilding while the app runs fails | The running app locks its executable: quit it (tray → Quit) first. |
