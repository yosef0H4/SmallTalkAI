//! What the computer, or one app, is playing, as 16 kHz mono sound. For subtitles.
use crate::config::SubtitleSource;
use anyhow::Result;
use crossbeam_channel::Sender;

/// Sound arrives until this is dropped.
pub struct SoundHandle(Kind);
#[allow(dead_code)] // Held open until the subtitles end.
enum Kind {
    Playing(platform::Stream),
    Microphone(super::audio::CaptureHandle),
}

impl SoundHandle {
    /// Whether another microphone listens because the chosen one is not connected.
    pub fn is_replacement(&self) -> bool {
        matches!(&self.0, Kind::Microphone(handle) if handle.selection().using_default_fallback)
    }
}

/// `microphone` is the one chosen for dictation.
pub fn start(
    source: SubtitleSource,
    app: &str,
    microphone: &str,
    tx: Sender<Vec<i16>>,
) -> Result<SoundHandle> {
    Ok(SoundHandle(match source {
        SubtitleSource::Computer => Kind::Playing(platform::start(None, tx)?),
        SubtitleSource::App => Kind::Playing(platform::start(Some(app), tx)?),
        SubtitleSource::Microphone => Kind::Microphone(super::audio::start_capture(
            microphone, 1.0, tx, None, None, None,
        )?),
    }))
}

/// Names of the apps that have sound right now, for the list in Settings.
pub fn apps() -> Vec<String> {
    let mut apps = platform::apps().unwrap_or_else(|error| {
        tracing::warn!(%error, "listing apps with sound");
        Vec::new()
    });
    apps.sort_by_key(|name| name.to_lowercase());
    apps.dedup_by(|left, right| left.eq_ignore_ascii_case(right));
    apps
}

#[cfg(windows)]
mod platform {
    //! Windows mixes this for us: everything except our own sounds, or one app and the
    //! processes it started. It follows the chosen output device and converts the format.
    use super::*;
    use anyhow::{bail, Context};
    use std::mem::ManuallyDrop;
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
    use std::sync::mpsc;
    use std::thread::JoinHandle;
    use std::time::{Duration, Instant};
    use windows::core::{implement, Interface, Ref, HRESULT};
    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::Media::Audio::*;
    use windows::Win32::System::Com::StructuredStorage::{
        PROPVARIANT, PROPVARIANT_0, PROPVARIANT_0_0, PROPVARIANT_0_0_0,
    };
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoUninitialize, BLOB, CLSCTX_ALL, COINIT_MULTITHREADED,
    };
    use windows::Win32::System::Variant::VT_BLOB;
    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE, WAIT_OBJECT_0};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
        TH32CS_SNAPPROCESS,
    };
    use windows_sys::Win32::System::Threading::{CreateEventW, WaitForSingleObject};

    /// Windows keeps only 30 ms of this kind of sound, whatever length is asked for, and drops
    /// the rest. It signals every 10 ms, so this thread follows that.
    const SIGNAL: u32 = 50;
    /// What the subtitles get at once.
    const PACKET: usize = 16 * 80;
    const LOOK_FOR_APP: Duration = Duration::from_secs(3);

    pub struct Stream {
        stop: Option<mpsc::Sender<()>>,
        thread: Option<JoinHandle<()>>,
    }
    impl Drop for Stream {
        fn drop(&mut self) {
            self.stop.take();
            if let Some(thread) = self.thread.take() {
                let _ = thread.join();
            }
        }
    }

    struct Com;
    impl Com {
        fn start() -> Result<Self> {
            unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).ok()? };
            Ok(Self)
        }
    }
    impl Drop for Com {
        fn drop(&mut self) {
            unsafe { CoUninitialize() };
        }
    }

    pub fn start(app: Option<&str>, tx: Sender<Vec<i16>>) -> Result<Stream> {
        let app = app.map(str::to_owned);
        let (stop, stopped) = mpsc::channel();
        let (ready_tx, ready) = mpsc::channel();
        let thread = std::thread::Builder::new()
            .name("computer-sound".into())
            .spawn(move || {
                let run = || -> Result<()> {
                    let _com = Com::start()?;
                    // Without an app, everything is heard but what this app says itself. That is the
                    // reader, which often is no child of this process: whoever started it is gone.
                    let find = |current| match &app {
                        Some(app) => app_process(app, current),
                        None => app_process("smalltalkai-reader", current)
                            .or_else(|| Some(std::process::id())),
                    };
                    let mut target = find(None);
                    let mut open = target
                        .map(|id| Loopback::open(id, app.is_some()))
                        .transpose()?;
                    let _ = ready_tx.send(Ok(()));
                    let mut looked = Instant::now();
                    let mut samples = Vec::new();
                    while stopped.try_recv() == Err(mpsc::TryRecvError::Empty) {
                        if looked.elapsed() >= LOOK_FOR_APP {
                            looked = Instant::now();
                            // The app was closed, started again, was not running yet, or another copy plays.
                            let now = find(target);
                            if now.is_some() && now != target {
                                target = now;
                                open = now
                                    .map(|id| Loopback::open(id, app.is_some()))
                                    .transpose()?;
                            }
                        }
                        let Some(open) = &open else {
                            std::thread::sleep(Duration::from_millis(SIGNAL.into()));
                            continue;
                        };
                        let quiet = !open.wait();
                        open.read(&mut samples)?;
                        if samples.len() >= PACKET || (quiet && !samples.is_empty()) {
                            let packet = std::mem::take(&mut samples);
                            if tx
                                .try_send(packet)
                                .is_err_and(|error| error.is_disconnected())
                            {
                                bail!("nobody listens");
                            }
                        }
                    }
                    Ok(())
                };
                if let Err(error) = run() {
                    tracing::warn!(%error, "computer sound ended");
                    // Dropping `tx` tells the subtitles, if they already started.
                    let _ = ready_tx.send(Err(error));
                }
            })?;
        ready
            .recv()
            .context("the computer sound thread stopped")??;
        Ok(Stream {
            stop: Some(stop),
            thread: Some(thread),
        })
    }

    #[implement(IActivateAudioInterfaceCompletionHandler)]
    struct Activated(mpsc::Sender<()>);
    impl IActivateAudioInterfaceCompletionHandler_Impl for Activated_Impl {
        fn ActivateCompleted(
            &self,
            _: Ref<IActivateAudioInterfaceAsyncOperation>,
        ) -> windows::core::Result<()> {
            let _ = self.0.send(());
            Ok(())
        }
    }

    struct Loopback {
        client: IAudioClient,
        capture: IAudioCaptureClient,
        signal: OwnedHandle,
    }
    impl Loopback {
        /// Only this process and its children, or everything but them.
        fn open(process: u32, only: bool) -> Result<Self> {
            let mut parameters = AUDIOCLIENT_ACTIVATION_PARAMS {
                ActivationType: AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK,
                Anonymous: AUDIOCLIENT_ACTIVATION_PARAMS_0 {
                    ProcessLoopbackParams: AUDIOCLIENT_PROCESS_LOOPBACK_PARAMS {
                        TargetProcessId: process,
                        ProcessLoopbackMode: if only {
                            PROCESS_LOOPBACK_MODE_INCLUDE_TARGET_PROCESS_TREE
                        } else {
                            PROCESS_LOOPBACK_MODE_EXCLUDE_TARGET_PROCESS_TREE
                        },
                    },
                },
            };
            // Borrows `parameters`, so it must not be cleared as if it owned them.
            let variant = ManuallyDrop::new(PROPVARIANT {
                Anonymous: PROPVARIANT_0 {
                    Anonymous: ManuallyDrop::new(PROPVARIANT_0_0 {
                        vt: VT_BLOB,
                        Anonymous: PROPVARIANT_0_0_0 {
                            blob: BLOB {
                                cbSize: size_of::<AUDIOCLIENT_ACTIVATION_PARAMS>() as u32,
                                pBlobData: (&raw mut parameters).cast(),
                            },
                        },
                        ..Default::default()
                    }),
                },
            });
            let (done, activated) = mpsc::channel();
            let handler: IActivateAudioInterfaceCompletionHandler = Activated(done).into();
            let client: IAudioClient = unsafe {
                let operation = ActivateAudioInterfaceAsync(
                    VIRTUAL_AUDIO_DEVICE_PROCESS_LOOPBACK,
                    &IAudioClient::IID,
                    Some(&*variant),
                    &handler,
                )?;
                activated
                    .recv_timeout(Duration::from_secs(5))
                    .context("Windows did not answer the request for its sound")?;
                let (mut result, mut client) = (HRESULT(0), None);
                operation.GetActivateResult(&mut result, &mut client)?;
                result.ok()?;
                client.context("Windows returned no sound")?.cast()?
            };
            let format = WAVEFORMATEX {
                wFormatTag: WAVE_FORMAT_PCM as u16,
                nChannels: 1,
                nSamplesPerSec: 16_000,
                nAvgBytesPerSec: 32_000,
                nBlockAlign: 2,
                wBitsPerSample: 16,
                cbSize: 0,
            };
            unsafe {
                let signal = CreateEventW(std::ptr::null(), 0, 0, std::ptr::null());
                anyhow::ensure!(!signal.is_null(), std::io::Error::last_os_error());
                let signal = OwnedHandle::from_raw_handle(signal);
                client.Initialize(
                    AUDCLNT_SHAREMODE_SHARED,
                    AUDCLNT_STREAMFLAGS_LOOPBACK
                        | AUDCLNT_STREAMFLAGS_EVENTCALLBACK
                        | AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM
                        // Without this, Windows folds high sounds into the speech.
                        | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY,
                    0,
                    0,
                    &format,
                    None,
                )?;
                client.SetEventHandle(HANDLE(signal.as_raw_handle()))?;
                let capture = client.GetService()?;
                client.Start()?;
                Ok(Self {
                    client,
                    capture,
                    signal,
                })
            }
        }

        /// Sleeps until there is sound. Returns false when none came for a while.
        fn wait(&self) -> bool {
            unsafe { WaitForSingleObject(self.signal.as_raw_handle(), SIGNAL) == WAIT_OBJECT_0 }
        }

        fn read(&self, samples: &mut Vec<i16>) -> Result<()> {
            unsafe {
                while self.capture.GetNextPacketSize()? > 0 {
                    let (mut data, mut frames, mut flags) = (std::ptr::null_mut(), 0, 0);
                    self.capture
                        .GetBuffer(&mut data, &mut frames, &mut flags, None, None)?;
                    let length = samples.len() + frames as usize;
                    if flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0 || data.is_null() {
                        samples.resize(length, 0);
                    } else {
                        // SAFETY: the packet holds `frames` 16-bit samples until it is released.
                        samples.extend_from_slice(std::slice::from_raw_parts(
                            data.cast::<i16>(),
                            frames as usize,
                        ));
                    }
                    self.capture.ReleaseBuffer(frames)?;
                }
            }
            Ok(())
        }
    }
    impl Drop for Loopback {
        fn drop(&mut self) {
            unsafe {
                let _ = self.client.Stop();
            }
        }
    }

    /// Process, parent and program name of everything that runs.
    fn processes() -> Vec<(u32, u32, String)> {
        let mut found = Vec::new();
        unsafe {
            let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
            if snapshot == INVALID_HANDLE_VALUE {
                return found;
            }
            let mut entry = PROCESSENTRY32W {
                dwSize: size_of::<PROCESSENTRY32W>() as u32,
                ..Default::default()
            };
            let mut more = Process32FirstW(snapshot, &mut entry);
            while more != 0 {
                let name = &entry.szExeFile;
                let length = name
                    .iter()
                    .position(|&unit| unit == 0)
                    .unwrap_or(name.len());
                found.push((
                    entry.th32ProcessID,
                    entry.th32ParentProcessID,
                    String::from_utf16_lossy(&name[..length]),
                ));
                more = Process32NextW(snapshot, &mut entry);
            }
            CloseHandle(snapshot);
        }
        found
    }

    /// Which process of `app` to listen to. An app can run several times, so one that is
    /// playing wins, then one that has played, then `current`. Its sound can come from a
    /// helper, so this returns the first process of the same app above it.
    fn choose(
        app: &str,
        processes: &[(u32, u32, String)],
        sounds: &[(u32, bool)],
        current: Option<u32>,
    ) -> Option<u32> {
        let plain = |name: &str| {
            name.trim()
                .to_lowercase()
                .trim_end_matches(".exe")
                .to_owned()
        };
        let app = plain(app);
        let same: Vec<_> = processes
            .iter()
            .filter(|(_, _, name)| plain(name) == app)
            .collect();
        let first = |mut id: u32| {
            // Process numbers are reused, so parents could form a circle.
            for _ in 0..same.len() {
                match same.iter().find(|entry| entry.0 == id) {
                    Some((_, parent, _)) if same.iter().any(|entry| entry.0 == *parent) => {
                        id = *parent
                    }
                    _ => break,
                }
            }
            id
        };
        let mut best = None;
        for entry in &same {
            let root = first(entry.0);
            let sound = sounds
                .iter()
                .filter(|(id, _)| *id == entry.0)
                .map(|(_, playing)| 1 + u8::from(*playing))
                .max()
                .unwrap_or(0);
            let rank = (sound, current == Some(root));
            if best.is_none_or(|(known, _)| rank > known) {
                best = Some((rank, root));
            }
        }
        best.map(|(_, root)| root)
    }

    fn app_process(app: &str, current: Option<u32>) -> Option<u32> {
        let sounds = sounds().unwrap_or_else(|error| {
            tracing::warn!(%error, "looking for the app that plays");
            Vec::new()
        });
        choose(app, &processes(), &sounds, current)
    }

    /// Processes with sound on any output, and whether they play right now.
    fn sounds() -> Result<Vec<(u32, bool)>> {
        let mut found = Vec::new();
        unsafe {
            let devices: IMMDeviceEnumerator =
                CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
            let outputs = devices.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE)?;
            for output in 0..outputs.GetCount()? {
                // One broken output must not hide the others.
                let Ok(sessions) = outputs
                    .Item(output)
                    .and_then(|output| output.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None))
                    .and_then(|manager| manager.GetSessionEnumerator())
                else {
                    continue;
                };
                for index in 0..sessions.GetCount()? {
                    let session: IAudioSessionControl2 = sessions.GetSession(index)?.cast()?;
                    let id = session.GetProcessId().unwrap_or_default();
                    if id != 0 {
                        found.push((id, session.GetState()? == AudioSessionStateActive));
                    }
                }
            }
        }
        Ok(found)
    }

    pub fn apps() -> Result<Vec<String>> {
        let _com = Com::start()?;
        let sounds = sounds()?;
        Ok(processes()
            .into_iter()
            .filter(|(id, _, name)| {
                sounds.iter().any(|(sound, _)| sound == id)
                    && !name.to_lowercase().starts_with("smalltalkai")
            })
            .map(|(_, _, name)| name)
            .collect())
    }

    #[cfg(test)]
    mod tests {
        use super::choose;

        #[test]
        fn the_copy_of_an_app_that_plays_is_chosen() {
            let app = |id, parent| (id, parent, "Player.exe".to_owned());
            // Two separate copies; the second one plays through a helper.
            let running = [
                app(10, 1),
                app(20, 1),
                app(21, 20),
                (30, 1, "other.exe".into()),
            ];
            assert_eq!(choose("player", &running, &[(21, true)], None), Some(20));
            assert_eq!(
                choose("PLAYER.EXE", &running, &[(10, false), (21, true)], Some(10)),
                Some(20)
            );
            // Nothing plays: stay where we are, or start with the first copy.
            assert_eq!(choose("player", &running, &[], Some(20)), Some(20));
            assert_eq!(choose("player", &running, &[(30, true)], None), Some(10));
            assert_eq!(choose("no such app", &running, &[(30, true)], None), None);
            // Reused numbers that form a circle still end.
            assert!(choose("player", &[app(1, 2), app(2, 1)], &[], None).is_some());
        }

        #[test]
        fn running_programs_are_listed() {
            assert!(super::processes()
                .iter()
                .any(|entry| entry.0 == std::process::id()));
        }
    }
}

#[cfg(target_os = "linux")]
mod platform {
    //! The sound server mixes, converts and resamples this.
    use super::*;
    use crate::capture::pulse_input::{self, RecordStream};

    #[allow(dead_code)]
    pub struct Stream(RecordStream);

    pub fn start(app: Option<&str>, tx: Sender<Vec<i16>>) -> Result<Stream> {
        let input = move |samples: &[f32]| {
            let _ = tx.try_send(
                samples
                    .iter()
                    .map(|&sample| crate::common::wav::sample(sample))
                    .collect(),
            );
            false
        };
        let failed = |error: String| tracing::warn!(%error, "computer sound ended");
        pulse_input::record_playing(app, 16_000, 1, input, failed).map(Stream)
    }

    pub fn apps() -> Result<Vec<String>> {
        Ok(pulse_input::playing_apps()?
            .into_iter()
            .map(|(_, name)| name)
            .collect())
    }
}

#[cfg(not(any(windows, target_os = "linux")))]
mod platform {
    use super::*;
    pub struct Stream;
    /// Android hands the sound over itself.
    pub fn start(_: Option<&str>, _: Sender<Vec<i16>>) -> Result<Stream> {
        anyhow::bail!("not available on this platform")
    }
    pub fn apps() -> Result<Vec<String>> {
        Ok(Vec::new())
    }
}
