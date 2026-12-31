//! Entry point of the launcher (optional home page): order of the sources and opening of the interface.
//!
//! Called first thing in `main()`, before the basic settings and `Ctx::new()`, so that the runtime reads the
//! variables set here. Outputs: environment variables, arguments left to the game, `ffx-config.ini` rewritten
//! after a "Play" click.

use std::cell::RefCell;
#[cfg(not(target_os = "ios"))]
use std::ffi::c_int;
#[cfg(not(target_os = "ios"))]
use std::path::Path;

pub mod capture;
#[cfg(not(target_os = "ios"))]
mod layout;
#[cfg(not(target_os = "ios"))]
mod options;
pub mod font;
#[cfg(not(target_os = "ios"))]
mod ui;

#[cfg(not(target_os = "ios"))]
use options::SurroundingsReal;

thread_local! {
    /// Arguments left to the game, stored by [`start_value`] and read back by `main()`.
    static ARGUMENTS_GAME: RefCell<Vec<String>> = RefCell::new(Vec::new());
}

/// Positional arguments (ELF, budget) after the launcher's options are removed.
pub fn arguments_game() -> Vec<String> {
    ARGUMENTS_GAME.with(|a| a.borrow().clone())
}

/// To call on the first line of `main()`. May end the process in
/// three cases: `--help`, closing the interface with Esc, capture mode.
#[cfg(target_os = "ios")]
pub fn start_value() {}

/// To call on the first line of `main()`. May end the process in
/// three cases: `--help`, closing the interface with Esc, capture mode.
#[cfg(not(target_os = "ios"))]
pub fn start_value() {
    if cfg!(target_os = "android") {
        // No desktop launcher or configuration window on Android: the Java shell starts the game directly.
        return;
    }
    let args: Vec<String> = std::env::args().collect();
    let cli = options::analyse(&args);
    if cli.help {
        print!("{}", options::help());
        let _ = std::io::Write::flush(&mut std::io::stdout());
        unsafe { dry_output(0) };
    }
    ARGUMENTS_GAME.with(|a| *a.borrow_mut() = cli.arguments_game.clone());

    let path_ini = capture::path_config();
    let ini = options::Ini::read_data(&path_ini);
    let mut values_value = options::resolve_all(&cli.values_value, &SurroundingsReal, &ini);

    // Resolved priority: ALL the explicit values are set here, before the runtime
    // initialises its LazyLock/OnceLock. The values left at the
    // default are not set (default path strictly unchanged).
    options::apply(&values_value);
    if let Some(e) = &cli.error_value {
        eprintln!("LAUNCHER: {e}");
    }

    // Opt-in capture mode for test_integration.sh: one picture, a PNG, output.
    if let Ok(p) = std::env::var("FFX_LAUNCHER_CAPTURE") {
        if !p.is_empty() {
            ui::capture_unique(Path::new(&p), &values_value);
        }
    }

    // The existing scripts (run_intro.sh, tests, FFX_PLAY_NOSDL) see
    // no window: the launcher never opens in these modes.
    // One menu (the one in the game): the launcher page only opens with FFX_LAUNCHER=1.
    if std::env::var_os("FFX_LAUNCHER").is_none()
        || cli.without_launcher
        || std::env::var_os("FFX_PLAY_NOSDL").is_some()
        || capture::video_offscreen()
    {
        return;
    }

    // Settings that the game leaves off without a variable but that the home page
    // shows as ticked: we set them, so that the screen tells the truth.
    for v in values_value.iter_mut().filter(|v| v.name_value == "iop") {
        if v.origin == options::Origin::DefaultValue {
            v.origin = options::Origin::CommandLine;
            options::apply(std::slice::from_ref(v));
        }
    }

    let result = ui::loop_value(&values_value);
    if !result.play_value {
        unsafe { dry_output(0) };
    }
    options::mark_modifications(&mut values_value, &result.values_value);
    options::apply(&values_value);
    if let Err(e) = ini.write_value(&path_ini, &values_value) {
        eprintln!("LAUNCHER: ffx-config.ini not written ({e})");
    }
}

// Exit without SDL destructors, as `main.rs:1291-1295`.
#[cfg(not(target_os = "ios"))]
extern "C" {
    #[link_name = "_exit"]
    fn dry_output(code: c_int) -> !;
}
