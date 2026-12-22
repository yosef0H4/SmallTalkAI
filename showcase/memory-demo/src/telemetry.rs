use crate::Backend;
use serde::Serialize;

#[derive(Clone, Copy)]
pub struct Target {
    pub name: &'static str,
    pub pid: u32,
    pub can_use_gpu: bool,
}

#[derive(Serialize)]
pub struct Reading {
    pub name: &'static str,
    pub pid: u32,
    pub ram: Option<u64>,
    pub vram: Option<u64>,
}

pub fn sample(targets: &[Target], backend: Backend) -> Vec<Reading> {
    #[cfg(windows)]
    let gpu = (backend != Backend::Cpu)
        .then(|| windows_gpu(targets))
        .flatten();
    targets
        .iter()
        .map(|target| {
            let ram = private_ram(target.pid);
            let vram = if !target.can_use_gpu || backend == Backend::Cpu {
                Some(0)
            } else {
                #[cfg(windows)]
                {
                    gpu.as_ref()
                        .map(|bytes| bytes.get(&target.pid).copied().unwrap_or(0))
                }
                #[cfg(target_os = "linux")]
                {
                    linux_gpu(target.pid, backend)
                }
                #[cfg(not(any(windows, target_os = "linux")))]
                {
                    None
                }
            };
            Reading {
                name: target.name,
                pid: target.pid,
                ram,
                vram,
            }
        })
        .collect()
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

#[cfg(windows)]
fn windows_gpu(targets: &[Target]) -> Option<std::collections::HashMap<u32, u64>> {
    use std::collections::HashMap;
    use std::os::windows::process::CommandExt;
    use std::process::Command;
    let eligible = targets
        .iter()
        .filter(|target| target.can_use_gpu)
        .map(|target| target.pid.to_string())
        .collect::<Vec<_>>();
    if eligible.is_empty() {
        return Some(HashMap::new());
    }
    // WDDM reports graphics and compute allocations; NVML's Windows process
    // memory counters are unavailable on WDDM.
    let script = format!(
        "$ErrorActionPreference='Stop'; Get-CimInstance Win32_PerfFormattedData_GPUPerformanceCounters_GPUProcessMemory -OperationTimeoutSec 3 | Where-Object {{ $_.Name -match '^pid_({})_' }} | ForEach-Object {{ Write-Output ($_.Name + ' ' + $_.DedicatedUsage) }}",
        eligible.join("|"),
    );
    let root = std::env::var_os("SystemRoot")?;
    let powershell =
        std::path::PathBuf::from(root).join("System32/WindowsPowerShell/v1.0/powershell.exe");
    let output = Command::new(powershell)
        .args(["-NoProfile", "-NonInteractive", "-Command", &script])
        .creation_flags(0x08000000)
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let mut result = HashMap::new();
    for line in String::from_utf8_lossy(&output.stdout).lines() {
        let (instance, bytes) = line.trim().split_once(' ')?;
        let pid = instance.split('_').nth(1)?.parse::<u32>().ok()?;
        *result.entry(pid).or_insert(0) += bytes.trim().parse::<u64>().ok()?;
    }
    Some(result)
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
fn linux_gpu(pid: u32, backend: Backend) -> Option<u64> {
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

    // The compute query covers CUDA. For Vulkan on NVIDIA, the per-process
    // monitor can also report graphics clients when the driver supports it.
    let nvidia = if backend == Backend::Cuda {
        Command::new("nvidia-smi")
            .args([
                "--query-compute-apps=pid,used_gpu_memory",
                "--format=csv,noheader,nounits",
            ])
            .output()
            .ok()?
    } else {
        Command::new("nvidia-smi")
            .args(["pmon", "-s", "m", "-c", "1"])
            .output()
            .ok()?
    };
    if !nvidia.status.success() {
        return None;
    }
    let mut samples = Vec::new();
    for line in String::from_utf8_lossy(&nvidia.stdout)
        .lines()
        .filter(|line| !line.trim_start().starts_with('#'))
    {
        let fields = if backend == Backend::Cuda {
            line.split(',').map(str::trim).collect::<Vec<_>>()
        } else {
            line.split_whitespace().skip(1).collect::<Vec<_>>()
        };
        if fields.first().and_then(|field| field.parse::<u32>().ok()) == Some(pid) {
            let index = if backend == Backend::Cuda { 1 } else { 2 };
            samples.push(fields.get(index)?.parse::<u64>().ok()? * 1024 * 1024);
        }
    }
    (!samples.is_empty()).then(|| samples.iter().sum())
}

#[cfg(not(any(windows, target_os = "linux")))]
fn private_ram(_: u32) -> Option<u64> {
    None
}
