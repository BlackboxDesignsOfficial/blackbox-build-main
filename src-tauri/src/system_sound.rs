//! System sound effects (the project's `System Sound FX` folder).
//!
//! Played natively with winmm `PlaySoundW` from WAV bytes compiled into the
//! executable, so:
//!   - the boot sound plays as soon as the app starts, with no WebView
//!     autoplay policy in the way,
//!   - "Taskbar Close" still plays while the window hides to the tray,
//!   - the on/off switch lives here (a marker file in the app data folder),
//!     so boot respects it before the UI exists.
//!
//! Replace a WAV in `System Sound FX/` and rebuild to change a sound.
//! Non-Windows builds compile but stay silent.

static BOOT: &[u8] = include_bytes!("../../System Sound FX/Boot.wav");
static PROMPT_SEND: &[u8] = include_bytes!("../../System Sound FX/Prompt Send.wav");
static SETTINGS_OPEN: &[u8] = include_bytes!("../../System Sound FX/Settings.wav");
static SETTINGS_EXIT: &[u8] = include_bytes!("../../System Sound FX/Settings Exit.wav");
static SIDEBAR_SELECT: &[u8] = include_bytes!("../../System Sound FX/SideBar Select.wav");
static SIDEBAR_TOGGLE: &[u8] = include_bytes!("../../System Sound FX/SideBar Toggle.wav");
static TASKBAR_CLOSE: &[u8] = include_bytes!("../../System Sound FX/Taskbar Close.wav");

const OFF_MARKER: &str = "system-sounds-off";

pub fn sound_bytes(name: &str) -> Option<&'static [u8]> {
    Some(match name {
        "boot" => BOOT,
        "prompt-send" => PROMPT_SEND,
        "settings-open" => SETTINGS_OPEN,
        "settings-exit" => SETTINGS_EXIT,
        "sidebar-select" => SIDEBAR_SELECT,
        "sidebar-toggle" => SIDEBAR_TOGGLE,
        "taskbar-close" => TASKBAR_CLOSE,
        _ => return None,
    })
}

fn off_marker() -> std::path::PathBuf {
    crate::paths::app_data_root().join(OFF_MARKER)
}

/// Sounds are on unless the user turned them off.
pub fn enabled() -> bool {
    !off_marker().exists()
}

#[cfg(windows)]
fn play_bytes(bytes: &'static [u8]) -> bool {
    #[link(name = "winmm")]
    extern "system" {
        fn PlaySoundW(psz_sound: *const u16, hmod: *mut core::ffi::c_void, fdw_sound: u32) -> i32;
    }
    const SND_ASYNC: u32 = 0x0001;
    const SND_NODEFAULT: u32 = 0x0002;
    const SND_MEMORY: u32 = 0x0004;
    // SAFETY: with SND_MEMORY the pointer is a WAV image, read by winmm only;
    // the bytes are 'static, so they outlive the async playback.
    unsafe {
        PlaySoundW(
            bytes.as_ptr().cast::<u16>(),
            core::ptr::null_mut(),
            SND_ASYNC | SND_NODEFAULT | SND_MEMORY,
        ) != 0
    }
}

#[cfg(not(windows))]
fn play_bytes(_bytes: &'static [u8]) -> bool {
    false
}

/// Play one named sound if sounds are on. A new sound replaces one still playing.
pub fn play(name: &str) -> bool {
    if !enabled() {
        return false;
    }
    sound_bytes(name).map(play_bytes).unwrap_or(false)
}

#[tauri::command]
pub fn system_sound_play(name: String) -> bool {
    play(name.trim())
}

#[tauri::command]
pub fn system_sound_enabled() -> bool {
    enabled()
}

#[tauri::command]
pub fn system_sound_set_enabled(enabled: bool) -> Result<bool, String> {
    let marker = off_marker();
    if enabled {
        if marker.exists() {
            std::fs::remove_file(&marker).map_err(|e| format!("sound setting: {e}"))?;
        }
    } else {
        if let Some(dir) = marker.parent() {
            std::fs::create_dir_all(dir).map_err(|e| format!("sound setting: {e}"))?;
        }
        std::fs::write(&marker, b"off").map_err(|e| format!("sound setting: {e}"))?;
    }
    Ok(self::enabled())
}
