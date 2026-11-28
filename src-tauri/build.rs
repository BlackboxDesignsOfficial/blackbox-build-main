fn main() {
    // Windows test STATUS_ENTRYPOINT_NOT_FOUND fix lives in CI (post-link mt.exe
    // Common Controls v6 on the test harness). Do NOT add /MANIFESTINPUT here:
    // tauri_build already embeds a Windows app manifest; a second one fails
    // link with CVT1100 "duplicate resource".
    //
    // Blackbox Build ships without an in-app updater: no update endpoint or
    // signing key is compiled in, so nothing can replace this build remotely.
    tauri_build::build()
}
