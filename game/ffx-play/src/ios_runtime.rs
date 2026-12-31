//! Static SDL2 + UIKit main-thread bridge for iOS 27 (ARM64, Apple Metal, no libloading).
use super::*;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU16, AtomicU32, AtomicU64, AtomicUsize, Ordering};

extern "C" {
    fn SDL_SetHint(name: *const c_char, value: *const c_char) -> c_int;
    fn SDL_Init(flags: u32) -> c_int;
    fn SDL_GetError() -> *const c_char;
    fn SDL_CreateWindow(title: *const c_char, x: c_int, y: c_int, w: c_int, h: c_int, flags: u32) -> *mut c_void;
    fn SDL_Metal_CreateView(window: *mut c_void) -> *mut c_void;
    fn SDL_Metal_GetLayer(view: *mut c_void) -> *mut c_void;
    fn SDL_Metal_DestroyView(view: *mut c_void);
    fn SDL_GetWindowFlags(window: *mut c_void) -> u32;
    fn SDL_PollEvent(event: *mut c_void) -> c_int;
    fn SDL_NumJoysticks() -> c_int;
    fn SDL_IsGameController(index: c_int) -> c_int;
    fn SDL_GameControllerOpen(index: c_int) -> *mut c_void;
    fn SDL_GameControllerName(gc: *mut c_void) -> *const c_char;
    fn SDL_GameControllerGetButton(gc: *mut c_void, button: c_int) -> u8;
    fn SDL_GameControllerGetAxis(gc: *mut c_void, axis: c_int) -> i16;
    fn SDL_GameControllerClose(gc: *mut c_void);
    fn SDL_GameControllerGetAttached(gc: *mut c_void) -> c_int;
    fn SDL_DestroyWindow(window: *mut c_void);
    fn SDL_Quit();

    // Objective-C helpers defined in ios/main.m.
    fn openfayth_ios_documents_dir() -> *const c_char;
    fn openfayth_ios_wait_for_scene();
    fn openfayth_ios_attach_touch_overlay();
    fn openfayth_ios_drawable_size(w: *mut c_int, h: *mut c_int);
    fn openfayth_ios_touch_buttons() -> u16;
    fn openfayth_ios_touch_stick(lx: *mut u8, ly: *mut u8) -> c_int;
    fn openfayth_ios_consume_menu_request() -> c_int;
    fn openfayth_ios_set_gamepad_connected(connected: c_int);
    fn openfayth_ios_show_missing_iso_alert(docs_dir: *const c_char);
}

pub static IOS_LAYER: AtomicUsize = AtomicUsize::new(0);
pub static IOS_WIN_W: AtomicU32 = AtomicU32::new(0);
pub static IOS_WIN_H: AtomicU32 = AtomicU32::new(0);
pub static IOS_PAD: AtomicU16 = AtomicU16::new(0);
/// Bit 32 = sticks active; low 32 bits = [rx, ry, lx, ly].
pub static IOS_STICKS: AtomicU64 = AtomicU64::new(0);
pub static IOS_GC_CONNECTED: AtomicBool = AtomicBool::new(false);
pub static IOS_MENU_REQ: AtomicBool = AtomicBool::new(false);
pub static IOS_QUIT: AtomicBool = AtomicBool::new(false);
pub static IOS_GAME_DONE: AtomicBool = AtomicBool::new(false);

/// Called from `OpenFaythSceneDelegate` (ios/main.m) and from `SDL_APP_*` events.
#[no_mangle]
pub extern "C" fn openfayth_ios_set_paused(paused: c_int) {
    let is_paused = paused != 0;
    let prev = engine::PAUSED_IN_BG.swap(is_paused, Ordering::Relaxed);
    ps2_rt::audio::set_ios_audio_paused(is_paused);
    if prev && !is_paused {
        engine::BACK_ON_SCREEN.store(true, Ordering::Relaxed);
        eprintln!("IOS lifecycle: resumed foreground");
    } else if !prev && is_paused {
        eprintln!("IOS lifecycle: paused for background");
    }
}

pub fn quit_requested() -> bool {
    IOS_QUIT.load(Ordering::Relaxed)
}

fn sdl_err() -> String {
    unsafe {
        let p = SDL_GetError();
        if p.is_null() { String::new() } else { CStr::from_ptr(p).to_string_lossy().into_owned() }
    }
}

fn find_iso_in_dir(dir: &Path) -> Option<PathBuf> {
    for candidate in ["game.iso", "FFX.iso", "ffx.iso"] {
        let p = dir.join(candidate);
        let mut part1 = p.clone().into_os_string();
        part1.push(".001");
        if p.is_file() || Path::new(&part1).is_file() {
            return Some(p);
        }
    }
    let mut isos: Vec<PathBuf> = std::fs::read_dir(dir)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_file() && p.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("iso")))
        .collect();
    isos.sort();
    isos.into_iter().next()
}

unsafe fn open_first_controller() -> *mut c_void {
    let n = SDL_NumJoysticks();
    for i in 0..n {
        if SDL_IsGameController(i) != 0 {
            let gc = SDL_GameControllerOpen(i);
            if !gc.is_null() {
                let p = SDL_GameControllerName(gc);
                let name = if p.is_null() { "?".into() } else { CStr::from_ptr(p).to_string_lossy().into_owned() };
                eprintln!("IOS controller {i}: {name}");
                return gc;
            }
        }
    }
    std::ptr::null_mut()
}

unsafe fn read_gc_state(gc: *mut c_void) -> (u16, Option<[u8; 4]>) {
    if gc.is_null() {
        return (0, None);
    }
    let mut m = 0u16;
    let b = |btn: c_int| SDL_GameControllerGetButton(gc, btn) != 0;
    if b(GC_A) { m |= BTN_CROSS; }
    if b(GC_B) { m |= BTN_ROUND; }
    if b(GC_X) { m |= BTN_SQUARE; }
    if b(GC_Y) { m |= BTN_TRIANGLE; }
    if b(GC_BACK) { m |= BTN_SELECT; }
    if b(GC_START) { m |= BTN_START; }
    if b(GC_DPAD_UP) { m |= BTN_TOP; }
    if b(GC_DPAD_DOWN) { m |= BTN_BOTTOM; }
    if b(GC_DPAD_LEFT) { m |= BTN_LEFT; }
    if b(GC_DPAD_RIGHT) { m |= BTN_RIGHT; }
    if b(GC_LEFTSTICK) { m |= BTN_L3; }
    if b(GC_RIGHTSTICK) { m |= BTN_R3; }
    if b(GC_LEFTSHOULDER) { m |= BTN_L1; }
    if b(GC_RIGHTSHOULDER) { m |= BTN_R1; }
    if SDL_GameControllerGetAxis(gc, GC_AXIS_TRIGGERLEFT) > 8192 { m |= BTN_L2; }
    if SDL_GameControllerGetAxis(gc, GC_AXIS_TRIGGERRIGHT) > 8192 { m |= BTN_R2; }
    let axis_value = |a: c_int| -> u8 {
        let v = SDL_GameControllerGetAxis(gc, a) as i32;
        if v.abs() < 4000 { 0x80 } else { ((v + 32768) >> 8).clamp(0, 255) as u8 }
    };
    let sticks = [
        axis_value(GC_AXIS_RIGHTX),
        axis_value(GC_AXIS_RIGHTY),
        axis_value(GC_AXIS_LEFTX),
        axis_value(GC_AXIS_LEFTY),
    ];
    (m, Some(sticks))
}

/// Fallback raw SDL touch mapping if the UIKit touch overlay does not intercept a finger.
fn finger_zone_button(x: f32, y: f32) -> u16 {
    if x < 0.30 && y > 0.45 {
        let cx = 0.15;
        let cy = 0.72;
        let dx = x - cx;
        let dy = y - cy;
        if dx.abs() > dy.abs() {
            if dx < 0.0 { BTN_LEFT } else { BTN_RIGHT }
        } else if dy < 0.0 {
            BTN_TOP
        } else {
            BTN_BOTTOM
        }
    } else if x > 0.70 && y > 0.45 {
        let cx = 0.85;
        let cy = 0.72;
        let dx = x - cx;
        let dy = y - cy;
        if dx.abs() > dy.abs() {
            if dx < 0.0 { BTN_SQUARE } else { BTN_ROUND }
        } else if dy < 0.0 {
            BTN_TRIANGLE
        } else {
            BTN_CROSS
        }
    } else if y < 0.22 && x < 0.25 {
        BTN_L1
    } else if y < 0.22 && x > 0.75 {
        BTN_R1
    } else if y > 0.82 && x >= 0.35 && x < 0.50 {
        BTN_SELECT
    } else if y > 0.82 && x >= 0.50 && x <= 0.65 {
        BTN_START
    } else {
        0
    }
}

pub unsafe fn sdl_main() -> c_int {
    openfayth_ios_wait_for_scene();

    let docs_c = openfayth_ios_documents_dir();
    let docs_str = if docs_c.is_null() {
        ".".to_string()
    } else {
        CStr::from_ptr(docs_c).to_string_lossy().into_owned()
    };
    let docs = PathBuf::from(&docs_str);
    if let Err(e) = std::env::set_current_dir(&docs) {
        eprintln!("IOS chdir {docs_str}: {e}");
    }
    let _ = std::fs::create_dir_all(docs.join("memcard0"));
    let _ = std::fs::create_dir_all(docs.join("states"));

    // Resume a save state chosen from the in-game menu before the previous exit.
    let resume_file = docs.join("resume.txt");
    if let Ok(raw) = std::fs::read_to_string(&resume_file) {
        let _ = std::fs::remove_file(&resume_file);
        let target = raw.trim();
        if !target.is_empty() && Path::new(target).is_file() {
            eprintln!("IOS resuming save state: {target}");
            std::env::set_var("FFX_SNAPSHOT_LOAD", target);
            if target.ends_with("pcsx2.tmp") {
                std::env::set_var("FFX_ENGINE_NORMALS_RAM", "1");
            }
        }
    }

    let iso_path = find_iso_in_dir(&docs);
    for (name, value) in [
        ("HOME", docs_str.as_str()),
        ("FFX_DATA_DIR", docs_str.as_str()),
        ("FFX_SETTINGS", docs.join("settings.txt").to_string_lossy().as_ref()),
        ("FFX_MC_DIR", docs.join("memcard0").to_string_lossy().as_ref()),
        ("FFX_STATES", docs.join("states").to_string_lossy().as_ref()),
        ("FFX_WITHOUT_LAUNCHER", "1"),
        ("FFX_PLAY_RENDER", "vk"),
        ("FFX_VBL_HZ", "50"),
        ("FFX_PLAY_FULLSCREEN", "1"),
        ("FFX_PAD_ANALOG", "1"),
        ("FFX_IOP_LLE", "1"),
        ("FFX_NATIVE_SOUND", "0"),
        ("FFX_AUDIO", "1"),
        ("FFX_AUDIO_CLOCK", "0"),
        ("FFX_AUDIO_BUFFER", "1"),
        ("FFX_AUDIO_BUFFER_TARGET_MS", "100"),
        ("FFX_AUDIO_BUFFER_PRIME_MS", "100"),
        ("FFX_AUDIO_BUFFER_HIGH_MS", "160"),
        ("FFX_PLAY_STATS_STDOUT", "1"),
        ("FFX_PLAY_QUIT_PAD", "1"),
    ] {
        if std::env::var_os(name).is_none() {
            std::env::set_var(name, value);
        }
    }
    if let Some(ref iso) = iso_path {
        std::env::set_var("FFX_ISO", iso);
        eprintln!("IOS Documents={docs_str} ISO={}", iso.display());
    } else {
        eprintln!("IOS no disc image found in {docs_str} (expected game.iso)");
    }

    // Prevent iOS accelerometer from appearing as a joystick.
    let h_accel = CString::new("SDL_ACCELEROMETER_AS_JOYSTICK").unwrap();
    let h_zero = CString::new("0").unwrap();
    SDL_SetHint(h_accel.as_ptr(), h_zero.as_ptr());

    if SDL_Init(SDL_INIT_VIDEO | SDL_INIT_GAMECONTROLLER) != 0 {
        eprintln!("IOS SDL_Init failed: {}", sdl_err());
        return 1;
    }
    let title = CString::new("Final Fantasy X").unwrap();
    let flags = SDL_WINDOW_SHOWN | SDL_WINDOW_METAL | SDL_WINDOW_FULLSCREEN_DESKTOP | SDL_WINDOW_ALLOW_HIGHDPI;
    let win = SDL_CreateWindow(title.as_ptr(), SDL_WINDOWPOS_UNDEFINED, SDL_WINDOWPOS_UNDEFINED, 0, 0, flags);
    if win.is_null() {
        eprintln!("IOS SDL_CreateWindow failed: {}", sdl_err());
        SDL_Quit();
        return 1;
    }

    if iso_path.is_none() {
        if let Ok(c_docs) = CString::new(docs_str.as_str()) {
            openfayth_ios_show_missing_iso_alert(c_docs.as_ptr());
        }
        let mut ev = SdlEvent { raw: [0u8; 64] };
        loop {
            while SDL_PollEvent(&mut ev as *mut SdlEvent as *mut c_void) != 0 {
                let ty = u32::from_le_bytes([ev.raw[0], ev.raw[1], ev.raw[2], ev.raw[3]]);
                if ty == SDL_QUIT || ty == SDL_APP_TERMINATING {
                    SDL_DestroyWindow(win);
                    SDL_Quit();
                    return 0;
                }
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
    }

    let metal_view = SDL_Metal_CreateView(win);
    if metal_view.is_null() {
        eprintln!("IOS SDL_Metal_CreateView returned null: {}", sdl_err());
        SDL_DestroyWindow(win);
        SDL_Quit();
        return 1;
    }
    let metal_layer = SDL_Metal_GetLayer(metal_view);
    if metal_layer.is_null() {
        eprintln!("IOS SDL_Metal_GetLayer returned null: {}", sdl_err());
        SDL_Metal_DestroyView(metal_view);
        SDL_DestroyWindow(win);
        SDL_Quit();
        return 1;
    }
    IOS_LAYER.store(metal_layer as usize, Ordering::Release);

    let (mut dw, mut dh): (c_int, c_int) = (0, 0);
    openfayth_ios_drawable_size(&mut dw, &mut dh);
    IOS_WIN_W.store(dw.max(0) as u32, Ordering::Relaxed);
    IOS_WIN_H.store(dh.max(0) as u32, Ordering::Relaxed);
    eprintln!("IOS Metal window ready: drawable={}x{}", dw, dh);

    openfayth_ios_attach_touch_overlay();

    let mut gc = open_first_controller();
    let connected = !gc.is_null();
    IOS_GC_CONNECTED.store(connected, Ordering::Relaxed);
    openfayth_ios_set_gamepad_connected(if connected { 1 } else { 0 });

    // Launch the recompiled game on a dedicated thread with a 32 MB stack.
    let handle = std::thread::Builder::new()
        .name("game".into())
        .stack_size(32 << 20)
        .spawn(|| {
            main();
            IOS_GAME_DONE.store(true, Ordering::Release);
        });
    if let Err(e) = handle {
        eprintln!("IOS cannot start game thread: {e}");
        IOS_GAME_DONE.store(true, Ordering::Release);
    }

    // Pump UIKit/SDL events and input on the main thread while the game runs.
    let mut ev = SdlEvent { raw: [0u8; 64] };
    let mut raw_fingers: Vec<(i64, u16)> = Vec::new();
    let mut scan_tick: u32 = 0;
    let mut prev_l3r3 = false;

    while !IOS_GAME_DONE.load(Ordering::Acquire) {
        while SDL_PollEvent(&mut ev as *mut SdlEvent as *mut c_void) != 0 {
            let p = &ev.raw;
            let ty = u32::from_le_bytes([p[0], p[1], p[2], p[3]]);
            match ty {
                SDL_QUIT | SDL_APP_TERMINATING => {
                    IOS_QUIT.store(true, Ordering::Relaxed);
                }
                SDL_APP_WILLENTERBACKGROUND | SDL_APP_DIDENTERBACKGROUND => {
                    openfayth_ios_set_paused(1);
                }
                SDL_APP_WILLENTERFOREGROUND | SDL_APP_DIDENTERFOREGROUND => {
                    openfayth_ios_set_paused(0);
                }
                SDL_CONTROLLERDEVICEADDED => {
                    if gc.is_null() {
                        gc = open_first_controller();
                        let has_gc = !gc.is_null();
                        IOS_GC_CONNECTED.store(has_gc, Ordering::Relaxed);
                        openfayth_ios_set_gamepad_connected(if has_gc { 1 } else { 0 });
                    }
                }
                SDL_CONTROLLERDEVICEREMOVED => {
                    if !gc.is_null() && SDL_GameControllerGetAttached(gc) == 0 {
                        eprintln!("IOS controller disconnected");
                        SDL_GameControllerClose(gc);
                        gc = open_first_controller();
                        let has_gc = !gc.is_null();
                        IOS_GC_CONNECTED.store(has_gc, Ordering::Relaxed);
                        openfayth_ios_set_gamepad_connected(if has_gc { 1 } else { 0 });
                    }
                }
                SDL_FINGERDOWN | SDL_FINGERMOTION => {
                    let fid = i64::from_le_bytes([p[16], p[17], p[18], p[19], p[20], p[21], p[22], p[23]]);
                    let x = f32::from_le_bytes([p[24], p[25], p[26], p[27]]);
                    let y = f32::from_le_bytes([p[28], p[29], p[30], p[31]]);
                    let btn = finger_zone_button(x, y);
                    if let Some(slot) = raw_fingers.iter_mut().find(|(id, _)| *id == fid) {
                        slot.1 = btn;
                    } else {
                        raw_fingers.push((fid, btn));
                    }
                }
                SDL_FINGERUP => {
                    let fid = i64::from_le_bytes([p[16], p[17], p[18], p[19], p[20], p[21], p[22], p[23]]);
                    raw_fingers.retain(|(id, _)| *id != fid);
                }
                _ => {}
            }
        }

        // Periodic controller hotplug check (every ~1 s).
        scan_tick = scan_tick.wrapping_add(1);
        if scan_tick % 200 == 0 {
            if !gc.is_null() && SDL_GameControllerGetAttached(gc) == 0 {
                SDL_GameControllerClose(gc);
                gc = std::ptr::null_mut();
            }
            if gc.is_null() {
                gc = open_first_controller();
            }
            let has_gc = !gc.is_null();
            if IOS_GC_CONNECTED.swap(has_gc, Ordering::Relaxed) != has_gc {
                openfayth_ios_set_gamepad_connected(if has_gc { 1 } else { 0 });
            }
        }

        // Keep drawable size updated (rotation, safe area, HiDPI scale).
        if SDL_GetWindowFlags(win) & SDL_WINDOW_MINIMIZED != 0 || engine::PAUSED_IN_BG.load(Ordering::Relaxed) {
            IOS_WIN_W.store(0, Ordering::Relaxed);
            IOS_WIN_H.store(0, Ordering::Relaxed);
        } else {
            let (mut w, mut h): (c_int, c_int) = (0, 0);
            openfayth_ios_drawable_size(&mut w, &mut h);
            IOS_WIN_W.store(w.max(0) as u32, Ordering::Relaxed);
            IOS_WIN_H.store(h.max(0) as u32, Ordering::Relaxed);
        }

        // Merge physical controller + native UIKit touch overlay + raw SDL finger fallback.
        let (gc_btns, gc_sticks) = read_gc_state(gc);
        let overlay_btns = openfayth_ios_touch_buttons();
        let raw_btns: u16 = raw_fingers.iter().fold(0u16, |acc, &(_, b)| acc | b);
        let l3r3 = (gc_btns & (BTN_L3 | BTN_R3)) == (BTN_L3 | BTN_R3);
        if openfayth_ios_consume_menu_request() != 0 || (l3r3 && !prev_l3r3) {
            IOS_MENU_REQ.store(true, Ordering::Relaxed);
        }
        prev_l3r3 = l3r3;
        IOS_PAD.store(gc_btns | overlay_btns | raw_btns, Ordering::Relaxed);

        let (mut tlx, mut tly): (u8, u8) = (0x80, 0x80);
        let touch_stick_active = openfayth_ios_touch_stick(&mut tlx, &mut tly) != 0;
        let sticks_opt = if let Some(s) = gc_sticks {
            if touch_stick_active { Some([s[0], s[1], tlx, tly]) } else { Some(s) }
        } else if touch_stick_active {
            Some([0x80, 0x80, tlx, tly])
        } else {
            None
        };
        let packed = match sticks_opt {
            Some([rx, ry, lx, ly]) => (1u64 << 32) | ((rx as u64) << 24) | ((ry as u64) << 16) | ((lx as u64) << 8) | (ly as u64),
            None => 0,
        };
        IOS_STICKS.store(packed, Ordering::Relaxed);

        std::thread::sleep(std::time::Duration::from_millis(if engine::PAUSED_IN_BG.load(Ordering::Relaxed) { 25 } else { 4 }));
    }

    if !gc.is_null() {
        SDL_GameControllerClose(gc);
    }
    SDL_Metal_DestroyView(metal_view);
    SDL_DestroyWindow(win);
    SDL_Quit();
    0
}
