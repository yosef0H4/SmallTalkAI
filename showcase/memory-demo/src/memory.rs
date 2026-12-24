//! Reads the memory of a process from the system.

#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct Memory {
    pub ram: u64,
    /// Not every Linux driver reports it.
    pub video: Option<u64>,
}
impl Memory {
    pub fn total(self) -> u64 {
        self.ram + self.video.unwrap_or(0)
    }
}

/// Private memory in RAM and on the graphics card, of all `pids` together.
pub fn read(pids: &[u32], gpu: bool) -> Memory {
    Memory {
        ram: pids.iter().filter_map(|pid| private_ram(*pid)).sum(),
        video: if gpu { video_of(pids) } else { Some(0) },
    }
}

#[cfg(windows)]
fn private_ram(pid: u32) -> Option<u64> {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::{
        ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS},
        Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_VM_READ},
    };
    // PROCESS_MEMORY_COUNTERS_EX2. PrivateWorkingSetSize is resident RAM.
    #[repr(C)]
    #[derive(Default)]
    struct Memory {
        size: u32,
        faults: u32,
        peak_working_set: usize,
        working_set: usize,
        peak_paged_pool: usize,
        paged_pool: usize,
        peak_nonpaged_pool: usize,
        nonpaged_pool: usize,
        pagefile: usize,
        peak_pagefile: usize,
        private_commit: usize,
        private_working_set: usize,
        shared_commit: u64,
    }
    let process =
        unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_VM_READ, 0, pid) };
    if process.is_null() {
        return None;
    }
    let mut memory = Memory {
        size: std::mem::size_of::<Memory>() as u32,
        ..Memory::default()
    };
    let ok = unsafe {
        K32GetProcessMemoryInfo(
            process,
            (&mut memory as *mut Memory).cast::<PROCESS_MEMORY_COUNTERS>(),
            memory.size,
        )
    };
    unsafe { CloseHandle(process) };
    (ok != 0).then_some(memory.private_working_set as u64)
}

/// The counters Task Manager shows, for graphics and compute alike.
#[cfg(windows)]
fn video_of(pids: &[u32]) -> Option<u64> {
    use windows_sys::Win32::System::Performance::*;
    let path: Vec<u16> = "\\GPU Process Memory(*)\\Dedicated Usage\0"
        .encode_utf16()
        .collect();
    // SAFETY: the query is closed on every way out, and the buffer has the size and alignment
    // Windows asked for.
    unsafe {
        let mut query = std::mem::zeroed();
        if PdhOpenQueryW(std::ptr::null(), 0, &mut query) != 0 {
            return None;
        }
        let read = || {
            let mut counter = std::mem::zeroed();
            if PdhAddEnglishCounterW(query, path.as_ptr(), 0, &mut counter) != 0
                || PdhCollectQueryData(query) != 0
            {
                return None;
            }
            let (mut size, mut count) = (0, 0);
            PdhGetFormattedCounterArrayW(
                counter,
                PDH_FMT_LARGE,
                &mut size,
                &mut count,
                std::ptr::null_mut(),
            );
            let mut buffer = vec![0_u64; (size as usize).div_ceil(8)];
            let items = buffer.as_mut_ptr().cast::<PDH_FMT_COUNTERVALUE_ITEM_W>();
            if PdhGetFormattedCounterArrayW(counter, PDH_FMT_LARGE, &mut size, &mut count, items)
                != 0
            {
                return None;
            }
            let mut total = 0;
            for item in std::slice::from_raw_parts(items, count as usize) {
                let length = (0..).take_while(|at| *item.szName.add(*at) != 0).count();
                let name =
                    String::from_utf16_lossy(std::slice::from_raw_parts(item.szName, length));
                let pid = name
                    .strip_prefix("pid_")
                    .and_then(|rest| rest.split('_').next()?.parse().ok());
                if pid.is_some_and(|pid: u32| pids.contains(&pid)) {
                    total += item.FmtValue.Anonymous.largeValue.max(0) as u64;
                }
            }
            Some(total)
        };
        let total = read();
        PdhCloseQuery(query);
        total
    }
}

#[cfg(target_os = "linux")]
fn private_ram(pid: u32) -> Option<u64> {
    let rollup = std::fs::read_to_string(format!("/proc/{pid}/smaps_rollup")).ok()?;
    Some(kib(&rollup, "Private_Clean:")? + kib(&rollup, "Private_Dirty:")?)
}

#[cfg(target_os = "linux")]
fn kib(text: &str, key: &str) -> Option<u64> {
    text.lines()
        .find_map(|line| {
            line.strip_prefix(key)?
                .split_whitespace()
                .next()?
                .parse::<u64>()
                .ok()
        })
        .map(|value| value * 1024)
}

#[cfg(target_os = "linux")]
fn video(pid: u32) -> Option<u64> {
    use std::collections::HashMap;
    use std::process::Command;

    let mut clients: HashMap<(String, String), u64> = HashMap::new();
    if let Ok(entries) = std::fs::read_dir(format!("/proc/{pid}/fdinfo")) {
        for entry in entries.flatten() {
            let Ok(text) = std::fs::read_to_string(entry.path()) else {
                continue;
            };
            let field = |label: &str| {
                text.lines()
                    .find_map(|line| line.strip_prefix(label))
                    .map(str::trim)
            };
            let Some(id) = field("drm-client-id:") else {
                continue;
            };
            let adapter = field("drm-pdev:").unwrap_or("");
            if let Some(bytes) =
                kib(&text, "drm-resident-vram:").or_else(|| kib(&text, "drm-memory-vram:"))
            {
                clients
                    .entry((adapter.into(), id.into()))
                    .and_modify(|size| *size = (*size).max(bytes))
                    .or_insert(bytes);
            }
        }
    }
    if !clients.is_empty() {
        return Some(clients.values().sum());
    }
    None
}
#[cfg(target_os = "linux")]
fn video_of(pids: &[u32]) -> Option<u64> {
    let found: Vec<u64> = pids.iter().filter_map(|pid| video(*pid)).collect();
    (!found.is_empty()).then(|| found.iter().sum())
}
