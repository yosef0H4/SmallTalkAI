//! Keeps the programs a graphics driver compiled, so a later worker does not compile them again.
//!
//! Compiling takes about as long as loading the model, and every new worker process would repeat
//! it. Dawn asks for each result by a key that covers its own version, the graphics card, the
//! driver and the program. The file only ever saves time: when anything about it looks wrong, it
//! starts over.
use std::collections::HashMap;
use std::ffi::{c_char, c_void};
use std::fs::File;
use std::hash::{Hash, Hasher};
use std::io::{Read, Seek, SeekFrom, Write};
use std::ops::Range;
use std::path::Path;
use std::sync::{Mutex, PoisonError};

const MAGIC: &[u8; 8] = b"STAIgpu1";
const HEADER: usize = 16;
const RECORD: usize = 16;
/// Far above what all models together need. Old drivers and models leave entries behind.
const LIMIT: u64 = 96 * 1024 * 1024;

/// `OrtDawnCacheInterface` in `webgpu_provider_factory.h`, version 1.
#[repr(C)]
struct Interface {
    version: u32,
    load: unsafe extern "C" fn(*const c_void, usize, *mut c_void, usize, *mut c_void) -> usize,
    store: unsafe extern "C" fn(*const c_void, usize, *const c_void, usize, *mut c_void),
    userdata: *mut c_void,
    isolation_key: *const c_char,
}

struct Cache {
    file: File,
    /// The file as it was at the start.
    saved: Vec<u8>,
    index: HashMap<Vec<u8>, Range<usize>>,
    added: HashMap<Vec<u8>, Vec<u8>>,
    length: u64,
}

fn checksum(key: &[u8], value: &[u8]) -> u64 {
    let mut hasher = std::hash::DefaultHasher::new();
    hasher.write(key);
    hasher.write(value);
    hasher.finish()
}

/// Changes with every build of the runtime.
fn fingerprint(library: &Path) -> u64 {
    let mut hasher = std::hash::DefaultHasher::new();
    if let Ok(status) = std::fs::metadata(library) {
        status.len().hash(&mut hasher);
        status.modified().ok().hash(&mut hasher);
    }
    hasher.finish()
}

fn index(saved: &[u8]) -> (HashMap<Vec<u8>, Range<usize>>, usize) {
    let mut found = HashMap::new();
    let mut at = HEADER;
    while let Some((head, rest)) = saved[at..].split_first_chunk::<RECORD>() {
        let word = |i: usize| u32::from_le_bytes([head[i], head[i + 1], head[i + 2], head[i + 3]]);
        let (key, value) = (word(0) as usize, word(4) as usize);
        let sum = u64::from(word(8)) | u64::from(word(12)) << 32;
        let Some(body) = key.checked_add(value).and_then(|size| rest.get(..size)) else {
            break;
        };
        if checksum(&body[..key], &body[key..]) != sum {
            break;
        }
        let start = at + RECORD + key;
        found.insert(body[..key].to_vec(), start..start + value);
        at = start + value;
    }
    (found, at)
}

impl Cache {
    fn open(path: &Path, fingerprint: u64) -> std::io::Result<Self> {
        if let Some(folder) = path.parent() {
            std::fs::create_dir_all(folder)?;
        }
        let mut file = File::options()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(path)?;
        let header: Vec<u8> = [MAGIC.as_slice(), &fingerprint.to_le_bytes()].concat();
        let mut saved = Vec::new();
        if file.metadata()?.len() <= LIMIT {
            file.read_to_end(&mut saved)?;
        }
        if !saved.starts_with(&header) {
            saved.clone_from(&header);
            file.set_len(0)?;
            file.rewind()?;
            file.write_all(&header)?;
        }
        let (index, end) = index(&saved);
        if end < saved.len() {
            // A worker that was closed while writing leaves half a record.
            saved.truncate(end);
            file.set_len(end as u64)?;
        }
        Ok(Self {
            file,
            saved,
            index,
            added: HashMap::new(),
            length: end as u64,
        })
    }

    fn get(&self, key: &[u8]) -> Option<&[u8]> {
        match self.index.get(key) {
            Some(range) => self.saved.get(range.clone()),
            None => self.added.get(key).map(Vec::as_slice),
        }
    }

    fn put(&mut self, key: &[u8], value: &[u8]) {
        let (Ok(key_size), Ok(value_size)) = (u32::try_from(key.len()), u32::try_from(value.len()))
        else {
            return;
        };
        if self.get(key) == Some(value) {
            return;
        }
        let mut record = Vec::with_capacity(RECORD + key.len() + value.len());
        record.extend(key_size.to_le_bytes());
        record.extend(value_size.to_le_bytes());
        record.extend(checksum(key, value).to_le_bytes());
        record.extend(key);
        record.extend(value);
        self.index.remove(key);
        self.added.insert(key.to_vec(), value.to_vec());
        if self.length + record.len() as u64 > LIMIT {
            return;
        }
        // Another worker may have added to the file, so ask for its end each time.
        if self
            .file
            .seek(SeekFrom::End(0))
            .and_then(|_| self.file.write_all(&record))
            .is_ok()
        {
            self.length += record.len() as u64;
        }
    }
}

unsafe fn bytes<'a>(data: *const c_void, size: usize) -> &'a [u8] {
    if data.is_null() || size == 0 {
        &[]
    } else {
        unsafe { std::slice::from_raw_parts(data.cast(), size) }
    }
}

unsafe extern "C" fn load(
    key: *const c_void,
    key_size: usize,
    value: *mut c_void,
    value_size: usize,
    cache: *mut c_void,
) -> usize {
    let cache = unsafe { &*cache.cast::<Mutex<Cache>>() };
    let cache = cache.lock().unwrap_or_else(PoisonError::into_inner);
    let Some(found) = cache.get(unsafe { bytes(key, key_size) }) else {
        return 0;
    };
    if !value.is_null() {
        if value_size != found.len() {
            return 0;
        }
        unsafe { std::ptr::copy_nonoverlapping(found.as_ptr(), value.cast(), found.len()) };
    }
    found.len()
}

unsafe extern "C" fn store(
    key: *const c_void,
    key_size: usize,
    value: *const c_void,
    value_size: usize,
    cache: *mut c_void,
) {
    let cache = unsafe { &*cache.cast::<Mutex<Cache>>() };
    cache
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .put(unsafe { bytes(key, key_size) }, unsafe {
            bytes(value, value_size)
        });
}

/// The value of ONNX Runtime's `dawnCacheInterface` option, for a worker that loads `library`.
/// It stays valid until the process ends. `None` leaves the driver to compile as before.
pub fn interface(worker: &str, library: &Path) -> Option<String> {
    let path = crate::config::data_dir()
        .join("graphics-programs")
        .join(worker);
    let cache = Cache::open(&path, fingerprint(library)).ok()?;
    let interface = Box::leak(Box::new(Interface {
        version: 1,
        load,
        store,
        userdata: Box::into_raw(Box::new(Mutex::new(cache))).cast(),
        isolation_key: std::ptr::null(),
    }));
    Some((std::ptr::from_mut(interface) as usize).to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn programs_survive_a_restart_and_a_damaged_end() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("worker");
        let mut cache = Cache::open(&path, 7).unwrap();
        assert!(cache.get(b"a").is_none());
        cache.put(b"a", b"first");
        cache.put(b"b", &[9; 5000]);
        cache.put(b"a", b"second");
        assert_eq!(cache.get(b"a"), Some(b"second".as_slice()));
        drop(cache);

        let whole = std::fs::read(&path).unwrap();
        std::fs::write(&path, [whole.as_slice(), &[1, 0, 0, 0, 200, 0]].concat()).unwrap();
        let mut cache = Cache::open(&path, 7).unwrap();
        assert_eq!(cache.get(b"a"), Some(b"second".as_slice()));
        assert_eq!(cache.get(b"b"), Some([9; 5000].as_slice()));
        cache.put(b"c", b"third");
        drop(cache);
        assert_eq!(
            Cache::open(&path, 7).unwrap().get(b"c"),
            Some(b"third".as_slice())
        );

        let mut changed = std::fs::read(&path).unwrap();
        changed[HEADER + RECORD + 2] ^= 1;
        std::fs::write(&path, changed).unwrap();
        assert!(Cache::open(&path, 7).unwrap().get(b"b").is_none());
    }

    #[test]
    fn another_runtime_starts_over() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("worker");
        Cache::open(&path, 1).unwrap().put(b"a", b"x");
        assert!(Cache::open(&path, 2).unwrap().get(b"a").is_none());
    }
}
