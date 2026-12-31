//! Processor and memory used by the game, for the in-game display and the log.
use std::time::{Duration, Instant};

#[derive(Default)]
pub struct Measurements { depart: Option<(Instant, Duration)>, pub cpu: f64, pub ram: u64, /** Graphics card, in %; `None`: the system does not say. */ pub gpu: Option<u32> }

impl Measurements {
    /// To call twice per second. `cpu`: share of all the cores, in %; `ram`: resident MB.
    pub fn refresh(&mut self) {
        self.gpu = crate::gpu::occupation();
        let (now_value, Some((cpu, ram))) = (Instant::now(), processus()) else { return };
        if let Some((t, before_value)) = self.depart {
            let cores = std::thread::available_parallelism().map_or(1, |n| n.get()) as f64;
            let duration = now_value.duration_since(t).as_secs_f64();
            if duration > 0.0 { self.cpu = (cpu.saturating_sub(before_value).as_secs_f64() / duration / cores * 100.0).min(100.0); }
        }
        self.depart = Some((now_value, cpu));
        self.ram = ram >> 20;
    }
}

/// Total computing time and resident bytes.
#[cfg(not(any(windows, target_os = "macos", target_os = "ios")))]
fn processus() -> Option<(Duration, u64)> {
    let state_value = std::fs::read_to_string("/proc/self/stat").ok()?;
    // The program name, in parentheses, may contain spaces.
    let fields: Vec<u64> = state_value.rsplit(')').next()?.split_whitespace().skip(1).map(|v| v.parse().unwrap_or(0)).collect();
    // utime, stime in hundredths of a second (USER_HZ); memory in `status`, without assuming the size of a page.
    let time_value = Duration::from_millis(10 * (fields.get(10)? + fields.get(11)?));
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    let ko: u64 = status.lines().find_map(|l| l.strip_prefix("VmRSS:"))?.split_whitespace().next()?.parse().ok()?;
    Some((time_value, ko << 10))
}

#[cfg(any(target_os = "macos", target_os = "ios"))]
fn processus() -> Option<(Duration, u64)> {
    #[repr(C)]
    #[derive(Default)]
    struct TimeVal { tv_sec: i64, tv_usec: i32, _pad: i32 }
    #[repr(C)]
    struct Rusage { ru_utime: TimeVal, ru_stime: TimeVal, _rest: [i64; 14] }
    #[repr(C)]
    #[derive(Default)]
    struct MachTaskBasicInfo {
        virtual_size: u64,
        resident_size: u64,
        resident_size_max: u64,
        user_time: [u32; 2],
        system_time: [u32; 2],
        policy: i32,
        suspend_count: i32,
    }
    const RUSAGE_SELF: i32 = 0;
    const MACH_TASK_BASIC_INFO: u32 = 20;
    extern "C" {
        static mach_task_self_: u32;
        fn getrusage(who: i32, usage: *mut Rusage) -> i32;
        fn task_info(target_task: u32, flavor: u32, task_info_out: *mut MachTaskBasicInfo, task_info_out_cnt: *mut u32) -> i32;
    }
    // SAFETY: POD structs with exact Darwin arm64/x86_64 ABI layout.
    unsafe {
        let mut ru: Rusage = std::mem::zeroed();
        if getrusage(RUSAGE_SELF, &mut ru) != 0 { return None; }
        let us = (ru.ru_utime.tv_sec.max(0) as u64 + ru.ru_stime.tv_sec.max(0) as u64) * 1_000_000
            + ru.ru_utime.tv_usec.max(0) as u64 + ru.ru_stime.tv_usec.max(0) as u64;
        let mut info = MachTaskBasicInfo::default();
        let mut count = (std::mem::size_of::<MachTaskBasicInfo>() / std::mem::size_of::<u32>()) as u32;
        if task_info(mach_task_self_, MACH_TASK_BASIC_INFO, &mut info, &mut count) != 0 { return None; }
        Some((Duration::from_micros(us), info.resident_size))
    }
}

#[cfg(windows)]
fn processus() -> Option<(Duration, u64)> {
    #[repr(C)]
    #[derive(Default)]
    struct Memory { size_value: u32, defaults: u32, pointe: usize, resident: usize, rest: [usize; 6] }
    #[link(name = "kernel32")]
    extern "system" {
        fn GetCurrentProcess() -> isize;
        fn GetProcessTimes(p: isize, start_data: *mut u64, end_value: *mut u64, kernel: *mut u64, program_value: *mut u64) -> i32;
        fn K32GetProcessMemoryInfo(p: isize, m: *mut Memory, size_value: u32) -> i32;
    }
    let (mut t, mut m) = ([0u64; 4], Memory { size_value: std::mem::size_of::<Memory>() as u32, ..Default::default() });
    // SAFETY: local buffers of the size expected by these functions.
    unsafe {
        let p = GetCurrentProcess();
        let [a, b, c, d] = &mut t;
        if GetProcessTimes(p, a, b, c, d) == 0 || K32GetProcessMemoryInfo(p, &mut m, m.size_value) == 0 { return None; }
    }
    Some((Duration::from_nanos(100 * (t[2] + t[3])), m.resident as u64))
}

#[cfg(test)]
mod tests {
    #[test]
    fn processus_readable() {
        let (_, ram) = super::processus().unwrap();
        assert!(ram > 1 << 20);
    }
}
