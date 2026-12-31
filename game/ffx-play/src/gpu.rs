//! Share of the time the graphics card works, in %, read by a separate thread (some readings are slow).
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
use std::time::Duration;

const UNKNOWN: u32 = u32::MAX;
static VALUE: AtomicU32 = AtomicU32::new(UNKNOWN);
static DEPART: std::sync::Once = std::sync::Once::new();

/// Last reading; `None`: no reading yet, or a system that does not provide it.
pub fn occupation() -> Option<u32> {
    DEPART.call_once(|| {
        let _ = std::thread::Builder::new().name("gpu".into()).spawn(|| {
            let Some(mut reading) = nvidia().or_else(source) else { return };
            loop {
                std::thread::sleep(Duration::from_millis(500));
                VALUE.store(reading().map_or(UNKNOWN, |v| (v.round() as u32).min(100)), Relaxed);
            }
        });
    });
    Some(VALUE.load(Relaxed)).filter(|&v| v != UNKNOWN)
}

type Reading = Box<dyn FnMut() -> Option<f64>>;

/// First number that follows `key_value` in `text_value` (`key_value` empty: first number of the text).
#[cfg_attr(any(windows, target_os = "macos", target_os = "ios"), allow(dead_code))]
fn count_data(text_value: &str, key_value: &str) -> Option<f64> {
    let next_here = &text_value[text_value.find(key_value)? + key_value.len()..];
    let start_data = next_here.find(|c: char| c.is_ascii_digit())?;
    let end_value = next_here[start_data..].find(|c: char| !c.is_ascii_digit() && c != '.').map_or(next_here.len(), |f| start_data + f);
    next_here[start_data..end_value].parse().ok()
}

#[cfg(any(target_os = "macos", target_os = "ios"))]
fn nvidia() -> Option<Reading> {
    None
}

/// NVIDIA cards: their driver comes with its own library (NVML) and gives nothing to the usual places of Linux. Only if the
/// game draws on such a card: a laptop may have two.
#[cfg(not(any(target_os = "macos", target_os = "ios")))]
fn nvidia() -> Option<Reading> {
    const MAKER: u32 = 0x10de;
    let since = std::time::Instant::now();
    while ffx_engine::VENDOR.load(Relaxed) == 0 && since.elapsed() < Duration::from_secs(20) { std::thread::sleep(Duration::from_millis(200)); }
    if ffx_engine::VENDOR.load(Relaxed) != MAKER { return None; }
    #[repr(C)]
    #[derive(Default)]
    struct Load { gpu: u32, memory: u32 }
    type Init = unsafe extern "C" fn() -> i32;
    type Handle = unsafe extern "C" fn(u32, *mut *mut std::ffi::c_void) -> i32;
    type Rates = unsafe extern "C" fn(*mut std::ffi::c_void, *mut Load) -> i32;
    // SAFETY: nvml.h signatures; the library lives until the end of the program.
    unsafe {
        let names: &[&str] = if cfg!(windows) { &["nvml.dll", "C:\\Program Files\\NVIDIA Corporation\\NVSMI\\nvml.dll"] } else { &["libnvidia-ml.so.1", "libnvidia-ml.so"] };
        let Some(library) = names.iter().find_map(|n| libloading::Library::new(n).ok()) else { println!("GPU usage: NVIDIA's library not found"); return None; };
        let library: &'static libloading::Library = Box::leak(Box::new(library));
        let start = library.get::<Init>(b"nvmlInit_v2\0").ok()?;
        let handle = library.get::<Handle>(b"nvmlDeviceGetHandleByIndex_v2\0").ok()?;
        let rates = library.get::<Rates>(b"nvmlDeviceGetUtilizationRates\0").ok()?;
        let mut card = std::ptr::null_mut();
        if start() != 0 || handle(0, &mut card) != 0 || rates(card, &mut Load::default()) != 0 { println!("GPU usage: refused by NVIDIA's library"); return None; }
        println!("GPU usage read from NVIDIA's library");
        let card = card as usize;
        Some(Box::new(move || { let mut load = Load::default(); (rates(card as *mut _, &mut load) == 0).then_some(load.gpu as f64) }))
    }
}

/// Apple platforms do not expose a public per-process GPU busy percentage API.
#[cfg(any(target_os = "macos", target_os = "ios"))]
fn source() -> Option<Reading> {
    None
}

#[cfg(not(any(windows, target_os = "macos", target_os = "ios")))]
fn source() -> Option<Reading> {
    use std::{fs, path::PathBuf};
    let folders = |root_value: &str| -> Vec<PathBuf> { fs::read_dir(root_value).into_iter().flatten().flatten().map(|d| d.path()).collect() };
    let mut trials: Vec<(PathBuf, &str)> = Vec::new();
    for d in folders("/sys/class/drm") { trials.push((d.join("device/gpu_busy_percent"), "")); }
    trials.push(("/sys/class/kgsl/kgsl-3d0/gpu_busy_percentage".into(), ""));
    // PowerVR (Linux handhelds): line "GPU Utilisation: 23%", readable by root if debugfs is mounted.
    for p in ["/sys/kernel/debug/pvr/status", "/proc/pvr/status"] { trials.push((p.into(), "GPU Utilisation")); }
    for d in folders("/sys/class/misc").into_iter().filter(|d| d.to_string_lossy().contains("mali")) {
        for f in ["device/utilization", "device/utilisation", "device/gpuinfo_utilization"] { trials.push((d.join(f), "")); }
    }
    for d in folders("/sys/class/devfreq").into_iter().filter(|d| d.to_string_lossy().to_lowercase().contains("gpu") || d.to_string_lossy().contains("mali")) { trials.push((d.join("load"), "")); }
    for (path_value, key_value) in trials {
        if fs::read_to_string(&path_value).ok().and_then(|t| count_data(&t, key_value)).is_some() {
            println!("GPU usage read from {}", path_value.display());
            return Some(Box::new(move || count_data(&fs::read_to_string(&path_value).ok()?, key_value)));
        }
    }
    // DRM drivers (Intel, AMD, consoles with an open driver): work time of our program, per engine.
    let mut before_value = engines_drm();
    if before_value.is_empty() {
        println!("GPU usage: not available; devfreq={:?} debug={:?}", folders("/sys/class/devfreq"), folders("/sys/kernel/debug").iter().filter(|d| { let n = d.to_string_lossy().to_lowercase(); ["pvr", "gpu", "mali"].iter().any(|m| n.contains(m)) }).collect::<Vec<_>>());
        return None;
    }
    println!("GPU usage read from the DRM driver");
    let mut instant = std::time::Instant::now();
    Some(Box::new(move || {
        let (t, after) = (std::time::Instant::now(), engines_drm());
        let duration = t.duration_since(instant).as_nanos() as f64;
        let part = after.iter().map(|(k, v)| v.saturating_sub(*before_value.get(k).unwrap_or(v)) as f64 / duration * 100.0).fold(0.0, f64::max);
        (instant, before_value) = (t, after);
        Some(part)
    }))
}

/// Nanoseconds of work per graphics engine, once per client (one same client often has several files).
#[cfg(not(any(windows, target_os = "macos", target_os = "ios")))]
fn engines_drm() -> std::collections::HashMap<String, u64> {
    let mut clients = std::collections::HashMap::new();
    for f in std::fs::read_dir("/proc/self/fdinfo").into_iter().flatten().flatten() {
        let Ok(t) = std::fs::read_to_string(f.path()) else { continue };
        let client = t.lines().find(|l| l.starts_with("drm-client-id")).unwrap_or("").to_string();
        for l in t.lines().filter(|l| l.starts_with("drm-engine-") && l.ends_with(" ns")) {
            if let Some((name_value, v)) = l.split_once(':') { if let Some(v) = count_data(v, "") { clients.insert((client.clone(), name_value.to_string()), v as u64); } }
        }
    }
    let mut sum_value = std::collections::HashMap::new();
    for ((_, name_value), v) in clients { *sum_value.entry(name_value).or_insert(0) += v; }
    sum_value
}

/// Windows "GPU Engine" counter (10 and later), as in the Task Manager: the busiest engine,
/// all programs combined. pdh.dll is loaded at run time: without it, no figure, but the game starts.
#[cfg(windows)]
fn source() -> Option<Reading> {
    use std::collections::HashMap;
    #[repr(C)]
    struct Value { name_value: *const u16, state_value: u32, value: f64 }
    type Open = unsafe extern "system" fn(*const u16, usize, *mut isize) -> u32;
    type AddValue = unsafe extern "system" fn(isize, *const u16, usize, *mut isize) -> u32;
    type Collect = unsafe extern "system" fn(isize) -> u32;
    type Read = unsafe extern "system" fn(isize, u32, *mut u32, *mut u32, *mut Value) -> u32;
    const DOUBLE: u32 = 0x200;
    // SAFETY: pdh.h signatures; the library and the query live until the end of the program.
    unsafe {
        let pdh: &'static libloading::Library = Box::leak(Box::new(libloading::Library::new("pdh.dll").ok()?));
        let open_data = pdh.get::<Open>(b"PdhOpenQueryW\0").ok()?;
        let add_value = pdh.get::<AddValue>(b"PdhAddEnglishCounterW\0").ok()?;
        let collect_value = pdh.get::<Collect>(b"PdhCollectQueryData\0").ok()?;
        let read_data = pdh.get::<Read>(b"PdhGetFormattedCounterArrayW\0").ok()?;
        let (mut request, mut counter) = (0isize, 0isize);
        let name_value: Vec<u16> = "\\GPU Engine(*)\\Utilization Percentage\0".encode_utf16().collect();
        let codes = [open_data(std::ptr::null(), 0, &mut request), add_value(request, name_value.as_ptr(), 0, &mut counter), collect_value(request)];
        if codes[..2] != [0, 0] { println!("GPU usage: not available ({codes:x?})"); return None; }
        println!("GPU usage read from the Windows counters");
        Some(Box::new(move || {
            if collect_value(request) != 0 { return None; }
            let (mut bytes_value, mut count_data) = (0u32, 0u32);
            read_data(counter, DOUBLE, &mut bytes_value, &mut count_data, std::ptr::null_mut());
            if bytes_value == 0 { return None; }
            // Names follow the table in the same area; 8-byte words for alignment.
            let mut zone = vec![0u64; bytes_value as usize / 8 + 1];
            if read_data(counter, DOUBLE, &mut bytes_value, &mut count_data, zone.as_mut_ptr().cast()) != 0 { return None; }
            let mut engines: HashMap<String, f64> = HashMap::new();
            for v in std::slice::from_raw_parts(zone.as_ptr().cast::<Value>(), count_data as usize) {
                if v.state_value > 1 || v.name_value.is_null() { continue; }
                let mut n = 0;
                while *v.name_value.add(n) != 0 { n += 1; }
                let name_value = String::from_utf16_lossy(std::slice::from_raw_parts(v.name_value, n));
                // "pid_1234_luid_0x..._phys_0_eng_0_engtype_3D": sum of the programs for the same engine.
                *engines.entry(name_value.split_once("_luid_").map_or(name_value.clone(), |x| x.1.to_string())).or_default() += v.value;
            }
            Some(engines.into_values().fold(0.0, f64::max))
        }))
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn drivers_numbers() {
        use super::count_data;
        assert_eq!(count_data("37\n", ""), Some(37.0));
        assert_eq!(count_data("45@600000000Hz", ""), Some(45.0));
        assert_eq!(count_data("Driver Status: OK\nHWR Event Count: 0\nGPU Utilisation: 23%\n", "GPU Utilisation"), Some(23.0));
        assert_eq!(count_data("Driver Status: OK", "GPU Utilisation"), None);
        assert_eq!(count_data("\t123456 ns", ""), Some(123456.0));
    }
}
