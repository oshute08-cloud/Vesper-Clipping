//! What Vesper uses right now, read from Windows once a second and only while
//! someone looks at it.
use std::collections::HashMap;
use windows_sys::Win32::{
    Foundation::{CloseHandle, FILETIME, INVALID_HANDLE_VALUE},
    System::{
        Diagnostics::ToolHelp::*,
        ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX},
        Threading::{GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION},
    },
};

#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct Use {
    /// Share of the whole processor, in percent.
    pub cpu: f32,
    pub megabytes: f32,
}
#[derive(Default)]
pub struct Cost {
    last: f64,
    /// Processor time of each process at the last look.
    times: HashMap<u32, u64>,
    /// The window, and everything that records.
    pub window: Use,
    pub recorder: Use,
    /// Whether two looks were made, so that processor use is known.
    pub known: bool,
}

/// Every process with its parent.
fn parents() -> Vec<(u32, u32)> {
    let mut found = vec![];
    unsafe {
        let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snapshot == INVALID_HANDLE_VALUE {
            return found;
        }
        let mut entry: PROCESSENTRY32W = std::mem::zeroed();
        entry.dwSize = size_of::<PROCESSENTRY32W>() as u32;
        let mut more = Process32FirstW(snapshot, &mut entry);
        while more != 0 {
            found.push((entry.th32ProcessID, entry.th32ParentProcessID));
            more = Process32NextW(snapshot, &mut entry);
        }
        CloseHandle(snapshot);
    }
    found
}
/// A process and those it started.
fn family(root: u32, all: &[(u32, u32)]) -> Vec<u32> {
    let mut found = vec![root];
    let mut i = 0;
    while i < found.len() {
        let parent = found[i];
        for (pid, of) in all {
            if *of == parent && !found.contains(pid) {
                found.push(*pid);
            }
        }
        i += 1;
    }
    found
}
/// Processor time in units of 100 ns, and private bytes.
fn read(pid: u32) -> Option<(u64, usize)> {
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if process.is_null() {
            return None;
        }
        let mut times: [FILETIME; 4] = std::mem::zeroed();
        let [made, gone, kernel, user] = &mut times;
        let mut memory: PROCESS_MEMORY_COUNTERS_EX = std::mem::zeroed();
        let size = size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32;
        let good = GetProcessTimes(process, made, gone, kernel, user) != 0
            && GetProcessMemoryInfo(process, (&raw mut memory).cast(), size) != 0;
        CloseHandle(process);
        let ticks = |t: &FILETIME| (u64::from(t.dwHighDateTime) << 32) | u64::from(t.dwLowDateTime);
        good.then(|| (ticks(&times[2]) + ticks(&times[3]), memory.PrivateUsage))
    }
}

impl Cost {
    /// `recorder` is the process that runs the capture, or 0.
    pub fn look(&mut self, now: f64, recorder: u32) {
        let passed = now - self.last;
        if self.last > 0. && passed < 1. {
            return;
        }
        let all = parents();
        let own = std::process::id();
        let recording = if recorder == 0 {
            vec![]
        } else {
            family(recorder, &all)
        };
        let window: Vec<_> = family(own, &all)
            .into_iter()
            .filter(|p| !recording.contains(p))
            .collect();
        let cores = std::thread::available_parallelism().map_or(1, |n| n.get()) as f64;
        let mut times = HashMap::new();
        let mut sum = |group: &[u32]| {
            let mut total = Use::default();
            for pid in group {
                let Some((time, bytes)) = read(*pid) else {
                    continue;
                };
                let before = self.times.get(pid).copied().unwrap_or(time);
                total.cpu += (time.saturating_sub(before) as f64 / 1e5 / passed / cores) as f32;
                total.megabytes += bytes as f32 / 1048576.;
                times.insert(*pid, time);
            }
            total
        };
        self.window = sum(&window);
        self.recorder = sum(&recording);
        // A look after a long pause would average over the pause.
        self.known = self.last > 0. && passed < 3.;
        self.times = times;
        self.last = now;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_family_is_the_process_and_all_it_started() {
        let all = [(2, 1), (3, 2), (4, 3), (5, 9), (1, 4)];
        assert_eq!(family(2, &all), [2, 3, 4, 1]);
        assert_eq!(family(5, &all), [5]);
    }
    #[test]
    fn this_process_uses_memory_and_a_busy_one_uses_time() {
        let mut cost = Cost::default();
        cost.look(1., 0);
        assert!(!cost.known && cost.window.megabytes > 0.5);
        let start = std::time::Instant::now();
        while start.elapsed().as_millis() < 300 {
            std::hint::black_box(0);
        }
        cost.look(2., 0);
        assert!(cost.known && cost.window.cpu > 0., "{:?}", cost.window);
        assert_eq!(cost.recorder, Use::default());
    }
}
