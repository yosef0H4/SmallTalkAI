//! Native WebGPU backend shared by the PaddleOCR detector and recognizer.
use anyhow::{ensure, Result};
use ort::environment::EnvironmentBuilder;
use ort::ep::ArbitrarilyConfigurableExecutionProvider;
use std::path::{Path, PathBuf};

pub fn ort_library(runtime: &Path) -> PathBuf {
    let lib = runtime.join("lib");
    let dir = if lib.is_dir() { lib.as_path() } else { runtime };
    dir.join(format!(
        "{}onnxruntime{}",
        std::env::consts::DLL_PREFIX,
        std::env::consts::DLL_SUFFIX
    ))
}

fn provider(index: Option<u32>, library: &Path) -> ort::ep::WebGPU {
    let mut provider = ort::ep::WebGPU::default();
    if let Some(cache) = reader_core::program_cache::interface("ocr", library) {
        provider = provider.with_arbitrary_config("dawnCacheInterface", cache);
    }
    match index {
        Some(index) => provider.with_arbitrary_config("adapterIndex", index.to_string()),
        None => provider.with_arbitrary_config("powerPreference", "high-performance"),
    }
}

pub fn probe(runtime: &Path) -> Result<()> {
    let library_path = ort_library(runtime);
    #[cfg(windows)]
    reader_core::native_paths::configure_windows_dll_search(runtime, &library_path)?;

    #[derive(serde::Serialize)]
    struct Adapter {
        index: u32,
        kind: u32,
        vendor_id: u32,
        device_id: u32,
        name: Option<String>,
        available: bool,
    }

    use std::ffi::{c_char, c_void};
    type Visitor = unsafe extern "system" fn(*mut c_void, u32, u32, u32, u32, *const c_char, usize);
    type Query = unsafe extern "system" fn(Visitor, *mut c_void) -> i32;

    unsafe extern "system" fn collect(
        user_data: *mut c_void,
        index: u32,
        kind: u32,
        vendor_id: u32,
        device_id: u32,
        name: *const c_char,
        length: usize,
    ) {
        // The native query calls the visitor synchronously. It owns the
        // borrowed name until the callback returns.
        let adapters = unsafe { &mut *user_data.cast::<Vec<Adapter>>() };
        let name = (!name.is_null() && (1..=4096).contains(&length)).then(|| {
            let bytes = unsafe { std::slice::from_raw_parts(name.cast::<u8>(), length) };
            String::from_utf8_lossy(bytes).into_owned()
        });
        adapters.push(Adapter {
            index,
            kind,
            vendor_id,
            device_id,
            name,
            available: true,
        });
    }

    let mut adapters = Vec::<Adapter>::new();
    unsafe {
        let library = libloading::Library::new(library_path)?;
        let query = library.get::<Query>(b"SmallTalkAIWebGpuVisitAdaptersV1")?;
        ensure!(
            query(collect, (&mut adapters as *mut Vec<Adapter>).cast()) == 0,
            "Dawn adapter enumeration failed"
        );
    }
    println!("{}", serde_json::to_string(&adapters)?);
    Ok(())
}

/// Every OCR session uses this environment. OAR keeps it in a static, so it is
/// never dropped: on Linux, releasing Dawn at exit after the Vulkan driver has
/// shut down would crash. Process exit reclaims everything.
///
/// Returns whether the sessions can share one memory pool, which `share_pool` asks for.
pub fn install_environment(builder: EnvironmentBuilder, share_pool: bool) -> Result<bool> {
    let environment = builder.build()?;
    let shared = share_pool && share_memory_pool(&environment);
    oar_ocr::core::inference::set_ort_environment(environment)?;
    Ok(shared)
}

/// One pool of memory for the detector and the recognizer, which never run at the same time. It
/// grows by what a picture needs. A pool for each would double its size every time instead.
fn share_memory_pool(environment: &ort::environment::Environment) -> bool {
    use ort::{sys, AsPointer};
    const GROW_AS_REQUESTED: i32 = 1;
    const DEFAULT: i32 = -1;
    let api = ort::api();
    let succeeded = |status: sys::OrtStatusPtr| {
        let failed = !status.0.is_null();
        if failed {
            unsafe { (api.ReleaseStatus)(status.0) };
        }
        !failed
    };
    let mut memory = std::ptr::null_mut();
    let mut pool = std::ptr::null_mut();
    unsafe {
        let shared = succeeded((api.CreateCpuMemoryInfo)(
            sys::OrtAllocatorType::OrtArenaAllocator,
            sys::OrtMemType::OrtMemTypeDefault,
            &mut memory,
        )) && succeeded((api.CreateArenaCfg)(
            0,
            GROW_AS_REQUESTED,
            DEFAULT,
            DEFAULT,
            &mut pool,
        )) && succeeded((api.CreateAndRegisterAllocator)(
            environment.ptr().cast_mut(),
            memory,
            pool,
        ));
        if !pool.is_null() {
            (api.ReleaseArenaCfg)(pool);
        }
        if !memory.is_null() {
            (api.ReleaseMemoryInfo)(memory);
        }
        shared
    }
}

#[derive(clap::Args, Debug, Default)]
pub struct Options {
    /// Use a native ONNX Runtime build with WebGPU compiled in.
    #[arg(long)]
    webgpu: bool,
    /// Write verbose ONNX Runtime operator placement to the worker log.
    #[arg(long, requires = "webgpu")]
    pub webgpu_trace: bool,
}

impl Options {
    pub fn configure(
        &self,
        environment: EnvironmentBuilder,
        device: &str,
        library: &Path,
    ) -> Result<(EnvironmentBuilder, bool)> {
        if !self.webgpu {
            return Ok((environment, false));
        }
        ensure!(device != "cpu", "Dawn is incompatible with --device cpu");
        let index = std::env::var(reader_core::routing::WEBGPU_ADAPTER_ENV)
            .ok()
            .map(|index| index.parse::<u32>())
            .transpose()?;
        let ep = provider(index, library);
        let ep = ep.build().error_on_failure();
        Ok((environment.with_execution_providers([ep]), true))
    }
}
