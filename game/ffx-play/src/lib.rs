//! Mobile entry point: Android SDLActivity (`libmain.so`) and iOS `SDL_UIKitRunApp` (`libmain.a`) call `SDL_main`.
include!("main.rs");

/// Android throws stdout and stderr away: keep them in a dated file, which the "Share last log" button sends.
#[cfg(target_os = "android")]
fn log_to_file() {
    // Only if the player agreed, at the installation or in the settings of the application.
    if std::env::var_os("FFX_KEEP_LOGS").is_none_or(|v| v != "1") { return; }
    use std::os::fd::IntoRawFd;
    extern "C" { fn dup2(from: c_int, to: c_int) -> c_int; }
    let seconds = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    // Fixed-width numbers sort by date; keep the last ten.
    let mut old: Vec<_> = std::fs::read_dir(".").into_iter().flatten().flatten().map(|f| f.path())
        .filter(|p| p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with("log_ms_") && n.ends_with(".txt"))).collect();
    old.sort();
    for p in old.iter().rev().skip(9) { let _ = std::fs::remove_file(p); }
    let Ok(file) = std::fs::File::create(format!("log_ms_{seconds:012}.txt")) else { return };
    let fd = file.into_raw_fd();
    // SAFETY: `fd` was just opened and stays open for the whole life of the process.
    unsafe { dup2(fd, 1); dup2(fd, 2); }
}

#[cfg(target_os = "android")]
#[no_mangle]
pub unsafe extern "C" fn SDL_main(_argc: c_int, _argv: *mut *mut c_char) -> c_int {
    // Relative paths (logs, shaders, snapshots) belong in the app data folder, not "/".
    let moved = std::env::var_os("FFX_DATA_DIR").map(|dir| (std::env::set_current_dir(&dir), dir));
    log_to_file();
    if let Some((Err(e), dir)) = moved { eprintln!("FFX_DATA_DIR {dir:?}: {e}"); }
    // SDL's Java thread has a stack of about 1 MB; the game expects the 8 MB of a desktop program.
    // Same settings as the launchers of the other systems; the app may give its own.
    for (name, value) in [("FFX_PLAY_RENDER", "vk"), ("FFX_VBL_HZ", "50"), ("FFX_PLAY_FULLSCREEN", "1"), ("FFX_PAD_ANALOG", "1"),
        ("FFX_IOP_LLE", "1"), ("FFX_AUDIO", "1"), ("FFX_AUDIO_CLOCK", "1"), ("FFX_AUDIO_BUFFER", "1"), ("FFX_PLAY_STATS_STDOUT", "1")] {
        if std::env::var_os(name).is_none() { std::env::set_var(name, value); }
    }
    match std::thread::Builder::new().name("game".into()).stack_size(32 << 20).spawn(main) {
        Ok(game) => if game.join().is_err() { eprintln!("the game stopped on an internal error") },
        Err(e) => eprintln!("cannot start the game thread: {e}"),
    }
    0
}

#[cfg(target_os = "ios")]
#[no_mangle]
pub unsafe extern "C" fn SDL_main(_argc: c_int, _argv: *mut *mut c_char) -> c_int {
    ios_runtime::sdl_main()
}
