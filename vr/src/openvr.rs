//! The few functions of SteamVR that this program uses.
//!
//! SteamVR's library gives tables of functions by name and version. The numbers below are places
//! in those tables, from `openvr_capi.h` of the versions named in `VERSIONS`.
use crate::pose::Matrix;
use anyhow::{Context, Result};
use std::ffi::{c_char, c_void, CStr, CString};
use std::path::Path;

pub type Overlay = u64;
pub type Device = u32;
pub const DEVICES: usize = 64;
const STANDING: i32 = 1;

mod versions {
    pub const SYSTEM: &std::ffi::CStr = c"FnTable:IVRSystem_026";
    pub const OVERLAY: &std::ffi::CStr = c"FnTable:IVROverlay_029";
    pub const MODELS: &std::ffi::CStr = c"FnTable:IVRRenderModels_006";
    pub const INPUT: &std::ffi::CStr = c"FnTable:IVRInput_012";
    pub const APPLICATIONS: &std::ffi::CStr = c"FnTable:IVRApplications_008";
}

/// How this program takes part in SteamVR.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Part {
    /// Shows things. Would start SteamVR if it did not run.
    Overlay = 2,
    /// Only looks whether SteamVR runs.
    Background = 3,
    /// Reads and writes settings without SteamVR running.
    Utility = 4,
}
pub mod flag {
    pub const SMOOTH_SCROLL: u32 = 1 << 17;
    pub const INTERACTIVE: u32 = 1 << 16;
    pub const PREMULTIPLIED: u32 = 1 << 21;
    pub const BOTH_HANDS: u32 = 1 << 28;
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct DevicePose {
    pub matrix: Matrix,
    velocity: [f32; 3],
    turning: [f32; 3],
    tracking: i32,
    pub valid: bool,
    pub connected: bool,
}
#[cfg_attr(windows, repr(C))]
#[cfg_attr(not(windows), repr(C, packed(4)))]
#[derive(Clone, Copy)]
struct RawEvent {
    kind: u32,
    device: Device,
    age: f32,
    /// Six numbers of 64 bits, whose meaning depends on the kind.
    data: [u64; 6],
}
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Event {
    Move(Device, f32, f32),
    Press(Device, f32, f32),
    Release(Device),
    /// The middle button, down or up.
    Middle(Device, bool),
    Leave(Device),
    /// Lines across and up, by a step or smoothly.
    Scroll(Device, f32, f32, bool),
    Quit,
    Other,
}
impl RawEvent {
    fn read(self) -> Event {
        const LEFT: u32 = 1;
        const MIDDLE: u32 = 4;
        let data = self.data;
        let part = |at: usize| (data[at / 2] >> (32 * (at % 2))) as u32;
        let number = |at| f32::from_bits(part(at));
        let device = self.device;
        match self.kind {
            300 => Event::Move(device, number(0), number(1)),
            301 if part(2) == LEFT => Event::Press(device, number(0), number(1)),
            302 if part(2) == LEFT => Event::Release(device),
            301 | 302 if part(2) == MIDDLE => Event::Middle(device, self.kind == 301),
            304 => Event::Leave(device),
            305 | 309 => Event::Scroll(device, number(0), number(1), self.kind == 309),
            700 => Event::Quit,
            _ => Event::Other,
        }
    }
}

#[cfg(windows)]
#[repr(C)]
struct Texture {
    handle: *mut c_void,
    kind: i32,
    color_space: i32,
}
/// `VRActiveActionSet_t`.
#[repr(C)]
#[derive(Default)]
pub struct ActiveSet {
    pub set: u64,
    /// Only this hand; 0 is both.
    pub device: u64,
    pub second: u64,
    pub padding: u32,
    pub priority: i32,
}
/// `InputDigitalActionData_t`.
#[cfg_attr(windows, repr(C))]
#[cfg_attr(not(windows), repr(C, packed(4)))]
#[derive(Default)]
struct ButtonState {
    active: bool,
    origin: u64,
    down: bool,
    changed: bool,
    time: f32,
}
/// `InputAnalogActionData_t`.
#[cfg_attr(windows, repr(C))]
#[cfg_attr(not(windows), repr(C, packed(4)))]
#[derive(Default)]
struct StickState {
    active: bool,
    origin: u64,
    moved: [f32; 3],
    changed: [f32; 3],
    time: f32,
}
type Table = *const *const c_void;

/// Calls the function at a place of a table.
macro_rules! call {
    ($table:expr, $at:literal, ($($kind:ty),*) $(-> $back:ty)?, $($value:expr),*) => {{
        // SAFETY: SteamVR gave this table for this version, whose header has this function there.
        // Pointers among the values are valid for the length of the call.
        unsafe {
            let function: unsafe extern "system" fn($($kind),*) $(-> $back)? =
                std::mem::transmute(*$table.add($at));
            function($($value),*)
        }
    }};
}

pub struct OpenVr {
    system: Table,
    overlay: Table,
    models: Table,
    /// Not there in an old SteamVR.
    input: Option<Table>,
    library: libloading::Library,
}
impl Drop for OpenVr {
    fn drop(&mut self) {
        // SAFETY: the function takes and returns nothing.
        unsafe {
            if let Ok(shutdown) = self
                .library
                .get::<unsafe extern "C" fn()>(b"VR_ShutdownInternal\0")
            {
                shutdown();
            }
        }
    }
}

/// Whether an answer of the overlay functions is good.
fn good(what: &str, error: i32) -> Result<()> {
    anyhow::ensure!(error == 0, "SteamVR: {what}: error {error}");
    Ok(())
}

impl OpenVr {
    pub fn start(library: &Path, part: Part) -> Result<Self> {
        // SAFETY: this is SteamVR's own library, and the types are those of its header.
        unsafe {
            let library = libloading::Library::new(library)
                .with_context(|| format!("loading {}", library.display()))?;
            let mut error = 0;
            {
                let init: libloading::Symbol<unsafe extern "C" fn(*mut i32, i32) -> isize> =
                    library.get(b"VR_InitInternal\0")?;
                init(&mut error, part as i32);
            }
            if error != 0 {
                let describe: libloading::Symbol<unsafe extern "C" fn(i32) -> *const c_char> =
                    library.get(b"VR_GetVRInitErrorAsEnglishDescription\0")?;
                let text = CStr::from_ptr(describe(error)).to_string_lossy();
                anyhow::bail!("SteamVR: {text} ({error})");
            }
            let mut vr = Self {
                system: std::ptr::null(),
                overlay: std::ptr::null(),
                models: std::ptr::null(),
                input: None,
                library,
            };
            if part == Part::Overlay {
                vr.system = vr.table(versions::SYSTEM)?;
                vr.overlay = vr.table(versions::OVERLAY)?;
                vr.models = vr.table(versions::MODELS)?;
                vr.input = vr.table(versions::INPUT).ok();
            }
            Ok(vr)
        }
    }
    fn table(&self, version: &CStr) -> Result<Table> {
        let mut error = 0;
        // SAFETY: the types are those of the header.
        let table = unsafe {
            let get: libloading::Symbol<unsafe extern "C" fn(*const c_char, *mut i32) -> isize> =
                self.library.get(b"VR_GetGenericInterface\0")?;
            get(version.as_ptr(), &mut error)
        };
        anyhow::ensure!(
            error == 0 && table != 0,
            "this SteamVR is too old: it has no {}",
            version.to_string_lossy()
        );
        Ok(table as Table)
    }

    // The headset and the controllers.

    pub fn poses(&self) -> [DevicePose; DEVICES] {
        // SAFETY: numbers and false are all zeros.
        let mut poses: [DevicePose; DEVICES] = unsafe { std::mem::zeroed() };
        call!(
            self.system,
            12,
            (i32, f32, *mut DevicePose, u32),
            STANDING,
            0.0,
            poses.as_mut_ptr(),
            DEVICES as u32
        );
        poses
    }
    /// The controllers in the left and the right hand.
    pub fn hands(&self) -> [Option<Device>; 2] {
        [1, 2].map(|role| {
            let device = call!(self.system, 18, (i32) -> Device, role);
            ((device as usize) < DEVICES).then_some(device)
        })
    }
    fn text(&self, device: Device, property: i32) -> String {
        let mut text = [0_u8; 512];
        let mut error = 0;
        call!(self.system, 28, (Device, i32, *mut u8, u32, *mut i32) -> u32,
            device, property, text.as_mut_ptr(), text.len() as u32, &mut error);
        CStr::from_bytes_until_nul(&text)
            .map(|text| text.to_string_lossy().into_owned())
            .unwrap_or_default()
    }
    /// Where a controller points from, seen from the controller. The laser starts there.
    pub fn tip(&self, device: Device) -> Option<Matrix> {
        const RENDER_MODEL: i32 = 1003;
        let model = CString::new(self.text(device, RENDER_MODEL)).ok()?;
        let (buttons, mode) = ([0_u64; 32], [0_u8; 8]);
        let mut state = [[[0.0_f32; 4]; 3]; 3];
        let found = call!(self.models, 14,
            (*const c_char, *const c_char, *const u64, *const u8, *mut [[[f32; 4]; 3]; 3]) -> bool,
            model.as_ptr(), c"tip".as_ptr(), buttons.as_ptr(), mode.as_ptr(), &mut state);
        found.then_some(state[1])
    }
    pub fn event(&self) -> Option<Event> {
        self.read(|event, size| call!(self.system, 30, (*mut RawEvent, u32) -> bool, event, size))
    }
    fn read(&self, poll: impl FnOnce(*mut RawEvent, u32) -> bool) -> Option<Event> {
        let mut event = RawEvent {
            kind: 0,
            device: 0,
            age: 0.0,
            data: [0; 6],
        };
        poll(&mut event, size_of::<RawEvent>() as u32).then(|| event.read())
    }
    pub fn quitting(&self) {
        call!(self.system, 47, (),);
    }
    /// The graphics card that shows the headset's picture.
    #[cfg(windows)]
    pub fn adapter(&self) -> u32 {
        let mut adapter = 0_i32;
        call!(self.system, 8, (*mut i32), &mut adapter);
        adapter.max(0) as u32
    }

    // Buttons of the controllers, by what they do.

    fn input(&self) -> Result<Table> {
        self.input.context("this SteamVR is too old for buttons")
    }
    pub fn set_actions(&self, file: &str) -> Result<()> {
        let file = CString::new(file)?;
        good(
            "the buttons",
            call!(self.input()?, 0, (*const c_char) -> i32, file.as_ptr()),
        )
    }
    pub fn action_set(&self, name: &str) -> Result<u64> {
        let (name, mut handle) = (CString::new(name)?, 0);
        good(
            "a group of buttons",
            call!(self.input()?, 1, (*const c_char, *mut u64) -> i32, name.as_ptr(), &mut handle),
        )?;
        Ok(handle)
    }
    pub fn action(&self, name: &str) -> Result<u64> {
        let (name, mut handle) = (CString::new(name)?, 0);
        good(
            "a button",
            call!(self.input()?, 2, (*const c_char, *mut u64) -> i32, name.as_ptr(), &mut handle),
        )?;
        Ok(handle)
    }
    pub fn input_source(&self, name: &str) -> Result<u64> {
        let (name, mut handle) = (CString::new(name)?, 0);
        good(
            "a hand",
            call!(self.input()?, 3, (*const c_char, *mut u64) -> i32, name.as_ptr(), &mut handle),
        )?;
        Ok(handle)
    }
    /// Reads the buttons of these groups.
    pub fn update_actions(&self, sets: &[ActiveSet]) -> bool {
        self.input.is_some_and(|input| {
            call!(input, 4, (*const ActiveSet, u32, u32) -> i32,
                sets.as_ptr(), size_of::<ActiveSet>() as u32, sets.len() as u32)
                == 0
        })
    }
    /// Nothing when no button does this, or something else uses it now.
    pub fn is_pressed(&self, action: u64, hand: u64) -> Option<bool> {
        let mut state = ButtonState::default();
        let error = call!(self.input?, 5, (u64, *mut ButtonState, u32, u64) -> i32,
            action, &mut state, size_of::<ButtonState>() as u32, hand);
        (error == 0 && state.active).then_some(state.down)
    }
    /// To the right and up, from -1 to 1.
    pub fn stick(&self, action: u64, hand: u64) -> Option<(f32, f32)> {
        let mut state = StickState::default();
        let error = call!(self.input?, 6, (u64, *mut StickState, u32, u64) -> i32,
            action, &mut state, size_of::<StickState>() as u32, hand);
        (error == 0 && state.active).then_some((state.moved[0], state.moved[1]))
    }
    pub fn vibrate(&self, action: u64, hand: u64, seconds: f32, strength: f32) {
        if let Some(input) = self.input {
            call!(input, 23, (u64, f32, f32, f32, f32, u64) -> i32,
                action, 0.0, seconds, 180.0, strength, hand);
        }
    }

    // What is shown.

    pub fn exists(&self, key: &str) -> bool {
        let mut overlay = 0;
        CString::new(key).is_ok_and(|key| {
            call!(self.overlay, 0, (*const c_char, *mut Overlay) -> i32, key.as_ptr(), &mut overlay)
                == 0
        })
    }
    pub fn create(&self, key: &str, name: &str) -> Result<Overlay> {
        let (key, name) = (CString::new(key)?, CString::new(name)?);
        let mut overlay = 0;
        good(
            "creating a panel",
            call!(self.overlay, 1,
            (*const c_char, *const c_char, *mut Overlay) -> i32,
            key.as_ptr(), name.as_ptr(), &mut overlay),
        )?;
        Ok(overlay)
    }
    /// A page of SteamVR's menu: the page and its small picture.
    pub fn create_page(&self, key: &str, name: &str) -> Result<(Overlay, Overlay)> {
        let (key, name) = (CString::new(key)?, CString::new(name)?);
        let (mut page, mut picture) = (0, 0);
        good(
            "creating a page",
            call!(self.overlay, 69,
            (*const c_char, *const c_char, *mut Overlay, *mut Overlay) -> i32,
            key.as_ptr(), name.as_ptr(), &mut page, &mut picture),
        )?;
        Ok((page, picture))
    }
    pub fn set_flag(&self, overlay: Overlay, flag: u32, on: bool) -> Result<()> {
        good(
            "a flag",
            call!(self.overlay, 11, (Overlay, u32, bool) -> i32, overlay, flag, on),
        )
    }
    pub fn set_alpha(&self, overlay: Overlay, alpha: f32) -> Result<()> {
        good(
            "transparency",
            call!(self.overlay, 16, (Overlay, f32) -> i32, overlay, alpha),
        )
    }
    /// How much wider than high each pixel is.
    pub fn set_aspect(&self, overlay: Overlay, aspect: f32) -> Result<()> {
        good(
            "shape",
            call!(self.overlay, 18, (Overlay, f32) -> i32, overlay, aspect),
        )
    }
    /// Whether SteamVR's own menu is open. The game does not get the controllers then.
    pub fn menu_is_open(&self) -> bool {
        call!(self.overlay, 70, () -> bool,)
    }
    /// Larger numbers are drawn over smaller ones.
    pub fn set_order(&self, overlay: Overlay, order: u32) -> Result<()> {
        good(
            "order",
            call!(self.overlay, 20, (Overlay, u32) -> i32, overlay, order),
        )
    }
    pub fn set_width(&self, overlay: Overlay, meters: f32) -> Result<()> {
        good(
            "width",
            call!(self.overlay, 22, (Overlay, f32) -> i32, overlay, meters),
        )
    }
    /// 0 is flat, and 1 a whole cylinder around the viewer.
    pub fn set_curve(&self, overlay: Overlay, part: f32) -> Result<()> {
        good(
            "curve",
            call!(self.overlay, 24, (Overlay, f32) -> i32, overlay, part),
        )
    }
    pub fn place(&self, overlay: Overlay, at: &Matrix) -> Result<()> {
        good(
            "place",
            call!(self.overlay, 33, (Overlay, i32, *const Matrix) -> i32,
            overlay, STANDING, at),
        )
    }
    /// Moves with a device from now on.
    pub fn place_on(&self, overlay: Overlay, device: Device, at: &Matrix) -> Result<()> {
        good(
            "place",
            call!(self.overlay, 35, (Overlay, Device, *const Matrix) -> i32,
            overlay, device, at),
        )
    }
    pub fn show(&self, overlay: Overlay, shown: bool) -> Result<()> {
        let error = if shown {
            call!(self.overlay, 43, (Overlay) -> i32, overlay)
        } else {
            call!(self.overlay, 44, (Overlay) -> i32, overlay)
        };
        good("showing", error)
    }
    pub fn is_visible(&self, overlay: Overlay) -> bool {
        call!(self.overlay, 45, (Overlay) -> bool, overlay)
    }
    /// Sleeps until the headset shows the next picture.
    pub fn wait_frame(&self, milliseconds: u32) -> bool {
        call!(self.overlay, 47, (u32) -> i32, milliseconds) == 0
    }
    pub fn overlay_event(&self, overlay: Overlay) -> Option<Event> {
        self.read(|event, size| {
            call!(self.overlay, 49, (Overlay, *mut RawEvent, u32) -> bool, overlay, event, size)
        })
    }
    /// Lets lasers press here, and tells places in pixels.
    pub fn accept_lasers(&self, overlay: Overlay, wide: u32, high: u32) -> Result<()> {
        const MOUSE: i32 = 1;
        good(
            "laser",
            call!(self.overlay, 51, (Overlay, i32) -> i32, overlay, MOUSE),
        )?;
        self.scale_lasers(overlay, wide, high)?;
        for flag in [flag::SMOOTH_SCROLL, flag::BOTH_HANDS] {
            self.set_flag(overlay, flag, true)?;
        }
        Ok(())
    }
    /// The size of the picture has changed.
    pub fn scale_lasers(&self, overlay: Overlay, wide: u32, high: u32) -> Result<()> {
        let scale = [wide as f32, high as f32];
        good(
            "laser size",
            call!(self.overlay, 53, (Overlay, *const [f32; 2]) -> i32, overlay, &scale),
        )
    }
    /// A shake of the hand whose laser is on this panel.
    pub fn pulse_laser(&self, overlay: Overlay, seconds: f32, strength: f32) {
        call!(self.overlay, 57, (Overlay, f32, f32, f32) -> i32,
            overlay, seconds, 180.0, strength);
    }
    /// Shows a Direct3D 11 texture. SteamVR copies it.
    #[cfg(windows)]
    pub fn set_texture(&self, overlay: Overlay, texture: *mut c_void) -> Result<()> {
        const DIRECTX: i32 = 0;
        const GAMMA: i32 = 1;
        let texture = Texture {
            handle: texture,
            kind: DIRECTX,
            color_space: GAMMA,
        };
        good(
            "picture",
            call!(self.overlay, 61, (Overlay, *const Texture) -> i32,
            overlay, &texture),
        )
    }
    /// Shows pixels of four bytes: red, green, blue and alpha. Slower than a texture.
    pub fn set_pixels(&self, overlay: Overlay, pixels: &[u8], wide: u32, high: u32) -> Result<()> {
        anyhow::ensure!(pixels.len() == (wide * high * 4) as usize, "pixels");
        good(
            "picture",
            call!(self.overlay, 63, (Overlay, *const u8, u32, u32, u32) -> i32,
            overlay, pixels.as_ptr(), wide, high, 4),
        )
    }

    // Starting together with SteamVR.

    pub fn register(&self, manifest: &Path, key: &str, on: bool) -> Result<()> {
        let applications = self.table(versions::APPLICATIONS)?;
        let file = CString::new(manifest.to_str().context("the folder's name")?)?;
        let key = CString::new(key)?;
        if on {
            good(
                "adding the program",
                call!(applications, 0, (*const c_char, bool) -> i32,
                file.as_ptr(), false),
            )?;
        }
        let known = call!(applications, 2, (*const c_char) -> bool, key.as_ptr());
        if known {
            good(
                "starting together",
                call!(applications, 17, (*const c_char, bool) -> i32,
                key.as_ptr(), on),
            )?;
            if !on {
                good(
                    "removing the program",
                    call!(applications, 1, (*const c_char) -> i32,
                    file.as_ptr()),
                )?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn events_are_read_as_the_header_lays_them_out() {
        assert_eq!(size_of::<RawEvent>(), if cfg!(windows) { 64 } else { 60 });
        assert_eq!(size_of::<DevicePose>(), 80);
        let two = |a: f32, b: f32| u64::from(a.to_bits()) | u64::from(b.to_bits()) << 32;
        let mut raw = RawEvent {
            kind: 301,
            device: 3,
            age: 0.0,
            data: [two(12.0, 40.0), 1, 0, 0, 0, 0],
        };
        assert_eq!(raw.read(), Event::Press(3, 12.0, 40.0));
        raw.data[1] = 4;
        assert_eq!(raw.read(), Event::Middle(3, true));
        assert_eq!(size_of::<ActiveSet>(), 32);
        assert_eq!(
            size_of::<ButtonState>(),
            if cfg!(windows) { 24 } else { 20 }
        );
        // Another button does not type.
        raw.data[1] = 2;
        assert_eq!(raw.read(), Event::Other);
        raw.kind = 309;
        raw.data = [two(0.5, -1.0), 0, 0, 0, 0, 0];
        assert_eq!(raw.read(), Event::Scroll(3, 0.5, -1.0, true));
    }
}
