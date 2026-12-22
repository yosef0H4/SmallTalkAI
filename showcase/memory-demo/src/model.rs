use crate::{Backend, Options};
use anyhow::{Context, Result};
use libloading::Library;
use std::ffi::{c_char, c_int, c_void, CStr, CString};
use std::path::{Path, PathBuf};
use std::ptr::NonNull;

type ContextPtr = *mut c_void;
type FreeModel = unsafe extern "C" fn(ContextPtr);

pub fn library_path(root: &Path) -> Result<PathBuf> {
    let name = if cfg!(windows) {
        "parakeet.dll"
    } else {
        "libparakeet.so"
    };
    ["bin", "lib", ""]
        .into_iter()
        .map(|subdir| root.join(subdir).join(name))
        .find(|path| path.is_file())
        .with_context(|| format!("Missing {name} under {}", root.display()))
}

pub fn library_dirs(root: &Path) -> Vec<PathBuf> {
    let mut dirs = vec![root.join("bin"), root.join("lib"), root.to_owned()];
    if let Some(parent) = root.parent() {
        for sibling in [
            "parakeet-cu12-runtime-windows",
            "parakeet-cu12-cublas-windows",
            "cuda-runtime",
            "cuda-cublas",
        ] {
            dirs.push(parent.join(sibling).join("bin"));
            dirs.push(parent.join(sibling).join("lib"));
        }
    }
    dirs.retain(|path| path.is_dir());
    dirs
}

struct Runtime {
    _library: Library,
    load: unsafe extern "C" fn(*const c_char) -> ContextPtr,
    free: FreeModel,
    transcribe: unsafe extern "C" fn(ContextPtr, *const c_char, c_int) -> *mut c_char,
    free_string: unsafe extern "C" fn(*mut c_char),
    last_error: unsafe extern "C" fn(ContextPtr) -> *const c_char,
}

impl Runtime {
    fn open(options: &Options) -> Result<Self> {
        let path = library_path(&options.runtime)?;
        #[cfg(windows)]
        {
            windows_search(&options.runtime)?;
            if options.backend == Backend::Cuda {
                anyhow::ensure!(
                    library_dirs(&options.runtime)
                        .iter()
                        .any(|dir| dir.join("ggml-cuda.dll").is_file()),
                    "Choose a CUDA Parakeet runtime containing ggml-cuda.dll"
                );
            }
        }
        // This code only runs in the host or worker executable. Set the
        // requested device before opening the native runtime.
        std::env::set_var(
            "PARAKEET_DEVICE",
            match options.backend {
                Backend::Cpu => "cpu",
                Backend::Vulkan => "Vulkan0",
                Backend::Cuda => "CUDA0",
            },
        );
        #[cfg(windows)]
        {
            use std::ffi::c_char;
            #[link(name = "ucrt")]
            extern "C" {
                fn _putenv(value: *const c_char) -> c_int;
            }
            let assignment = CString::new(format!(
                "PARAKEET_DEVICE={}",
                std::env::var("PARAKEET_DEVICE")?
            ))?;
            anyhow::ensure!(
                unsafe { _putenv(assignment.as_ptr()) } == 0,
                "Cannot configure the native runtime device"
            );
        }
        unsafe {
            let library =
                Library::new(&path).with_context(|| format!("Cannot load {}", path.display()))?;
            let abi =
                library.get::<unsafe extern "C" fn() -> c_int>(b"parakeet_capi_abi_version\0")?();
            anyhow::ensure!(
                abi == 6,
                "Parakeet C ABI {abi} is unsupported. Use a runtime with ABI 6"
            );
            Ok(Self {
                load: *library.get(b"parakeet_capi_load\0")?,
                free: *library.get(b"parakeet_capi_free\0")?,
                transcribe: *library.get(b"parakeet_capi_transcribe_path\0")?,
                free_string: *library.get(b"parakeet_capi_free_string\0")?,
                last_error: *library.get(b"parakeet_capi_last_error\0")?,
                _library: library,
            })
        }
    }
}

#[cfg(windows)]
fn windows_search(root: &Path) -> Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::System::LibraryLoader::{
        AddDllDirectory, SetDefaultDllDirectories, LOAD_LIBRARY_SEARCH_DEFAULT_DIRS,
        LOAD_LIBRARY_SEARCH_USER_DIRS,
    };
    let result = unsafe {
        SetDefaultDllDirectories(LOAD_LIBRARY_SEARCH_DEFAULT_DIRS | LOAD_LIBRARY_SEARCH_USER_DIRS)
    };
    anyhow::ensure!(result != 0, "Cannot configure DLL search");
    for dir in library_dirs(root) {
        let wide: Vec<u16> = dir.as_os_str().encode_wide().chain([0]).collect();
        anyhow::ensure!(
            !unsafe { AddDllDirectory(wide.as_ptr()) }.is_null(),
            "Cannot add DLL directory {}",
            dir.display()
        );
    }
    Ok(())
}

struct Model {
    ptr: NonNull<c_void>,
    free: FreeModel,
}

impl Drop for Model {
    fn drop(&mut self) {
        unsafe { (self.free)(self.ptr.as_ptr()) };
    }
}

#[derive(Default)]
pub struct Engine {
    // Fields drop in declaration order. Free the model before its DLL.
    model: Option<Model>,
    runtime: Option<Runtime>,
}

impl Engine {
    pub fn load(&mut self, options: &Options) -> Result<()> {
        anyhow::ensure!(self.model.is_none(), "Unload the current model first");
        if self.runtime.is_none() {
            self.runtime = Some(Runtime::open(options)?);
        }
        let runtime = self.runtime.as_ref().context("Missing runtime")?;
        let path = native_path(&options.model)?;
        let ptr = NonNull::new(unsafe { (runtime.load)(path.as_ptr()) })
            .context("The Parakeet runtime could not load the model")?;
        self.model = Some(Model {
            ptr,
            free: runtime.free,
        });
        Ok(())
    }

    pub fn transcribe(&self, path: &Path) -> Result<String> {
        let model = self.model.as_ref().context("Load the model first")?;
        let runtime = self.runtime.as_ref().context("Missing runtime")?;
        let path = native_path(path)?;
        let ptr = unsafe { (runtime.transcribe)(model.ptr.as_ptr(), path.as_ptr(), 0) };
        if ptr.is_null() {
            let error = unsafe { (runtime.last_error)(model.ptr.as_ptr()) };
            let message = if error.is_null() {
                "No details".into()
            } else {
                unsafe { CStr::from_ptr(error) }
                    .to_string_lossy()
                    .into_owned()
            };
            anyhow::bail!("Transcription failed: {message}");
        }
        let text = unsafe { CStr::from_ptr(ptr) }
            .to_string_lossy()
            .trim()
            .to_owned();
        unsafe { (runtime.free_string)(ptr) };
        anyhow::ensure!(!text.is_empty(), "No speech was recognized in the WAV file");
        Ok(text)
    }

    pub fn unload_model(&mut self) {
        self.model = None;
    }
}

fn native_path(path: &Path) -> Result<CString> {
    Ok(CString::new(
        path.to_str().context("Runtime paths must use UTF-8")?,
    )?)
}
