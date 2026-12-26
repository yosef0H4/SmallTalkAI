//! A SteamVR driver with two controllers that a script moves, to test the VR program without a
//! headset. It is never shipped. `scripts/vr-test.py` installs it into a private SteamVR.
//!
//! Each UDP packet to 127.0.0.1:27815 is one line for one hand:
//! `left|right x y z qw qx qy qz trigger stick_x stick_y grip`. Vibrations come back as
//! `buzz left|right seconds strength`.
//!
//! The tables below are the virtual functions of the classes in Valve's `openvr_driver.h`.
use std::ffi::{c_char, c_void, CStr};
use std::net::{SocketAddr, UdpSocket};
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock};

const ADDRESS: &str = "127.0.0.1:27815";
type Handle = u64;

/// `DriverPose_t`.
#[repr(C)]
#[derive(Clone, Copy)]
struct Pose {
    time_offset: f64,
    world_rotation: [f64; 4],
    world_translation: [f64; 3],
    head_rotation: [f64; 4],
    head_translation: [f64; 3],
    position: [f64; 3],
    velocity: [f64; 3],
    acceleration: [f64; 3],
    rotation: [f64; 4],
    turning: [f64; 3],
    turning_faster: [f64; 3],
    result: i32,
    valid: bool,
    drifts: bool,
    head_model: bool,
    connected: bool,
}
impl Pose {
    const fn at(position: [f64; 3], rotation: [f64; 4]) -> Self {
        const NONE: [f64; 4] = [1.0, 0.0, 0.0, 0.0];
        const RUNNING: i32 = 200;
        Self {
            time_offset: 0.0,
            world_rotation: NONE,
            world_translation: [0.0; 3],
            head_rotation: NONE,
            head_translation: [0.0; 3],
            position,
            velocity: [0.0; 3],
            acceleration: [0.0; 3],
            rotation,
            turning: [0.0; 3],
            turning_faster: [0.0; 3],
            result: RUNNING,
            valid: true,
            drifts: false,
            head_model: false,
            connected: true,
        }
    }
}

#[repr(C)]
struct DeviceTable {
    activate: extern "C" fn(&Hand, u32) -> i32,
    deactivate: extern "C" fn(&Hand),
    standby: extern "C" fn(&Hand),
    component: extern "C" fn(&Hand, *const c_char) -> *mut c_void,
    debug: extern "C" fn(&Hand, *const c_char, *mut c_char, u32),
    pose: extern "C" fn(&Hand, *mut Pose) -> *mut Pose,
}
#[repr(C)]
struct Hand {
    table: &'static DeviceTable,
    side: usize,
    id: AtomicU32,
    /// Trigger, trigger click, stick across, stick up, vibration, grip, grip click.
    inputs: [AtomicU64; 7],
    pose: Mutex<Pose>,
}
static DEVICE: DeviceTable = DeviceTable {
    activate,
    deactivate: nothing_hand,
    standby: nothing_hand,
    component,
    debug,
    pose,
};
const fn hand(side: usize) -> Hand {
    Hand {
        table: &DEVICE,
        side,
        id: AtomicU32::new(u32::MAX),
        inputs: [const { AtomicU64::new(0) }; 7],
        pose: Mutex::new(Pose::at(
            [side as f64 * 0.6 - 0.3, 0.9, 0.0],
            [1.0, 0.0, 0.0, 0.0],
        )),
    }
}
static HANDS: [Hand; 2] = [hand(0), hand(1)];
const NAMES: [&str; 2] = ["left", "right"];

/// An object of SteamVR: the first thing in it is its table of functions.
#[repr(transparent)]
#[derive(Clone, Copy)]
struct Object(*const *const *const c_void);
// SAFETY: SteamVR's interfaces may be used from any thread.
unsafe impl Send for Object {}
// SAFETY: as above.
unsafe impl Sync for Object {}
struct Host {
    server: Object,
    input: Object,
    properties: Object,
    socket: UdpSocket,
    script: Mutex<Option<SocketAddr>>,
}
static HOST: OnceLock<Host> = OnceLock::new();

macro_rules! call {
    ($object:expr, $at:literal, ($($kind:ty),*) -> $back:ty, $($value:expr),*) => {{
        let object: Object = $object;
        // SAFETY: the place and the types are those of the class in Valve's header.
        unsafe {
            let function: unsafe extern "C" fn(*const c_void, $($kind),*) -> $back =
                std::mem::transmute(*(*object.0).add($at));
            function(object.0.cast(), $($value),*)
        }
    }};
}

/// `PropertyWrite_t`.
#[repr(C)]
struct Property {
    name: i32,
    write: i32,
    set_error: i32,
    value: *const c_void,
    size: u32,
    kind: u32,
    error: i32,
}
fn set(host: &Host, container: Handle, name: i32, value: &[u8], kind: u32) {
    let mut property = Property {
        name,
        write: 0,
        set_error: 0,
        value: value.as_ptr().cast(),
        size: value.len() as u32,
        kind,
        error: 0,
    };
    call!(host.properties, 1, (Handle, *mut Property, u32) -> i32, container, &mut property, 1);
}

extern "C" fn activate(hand: &Hand, id: u32) -> i32 {
    const TEXT: u32 = 5;
    const NUMBER: u32 = 2;
    let Some(host) = HOST.get() else {
        return 1;
    };
    let container = call!(host.properties, 3, (u32) -> Handle, id);
    let model = format!("oculus_quest2_controller_{}\0", NAMES[hand.side]);
    set(host, container, 1003, model.as_bytes(), TEXT);
    set(
        host,
        container,
        1037,
        b"{oculus}/input/touch_profile.json\0",
        TEXT,
    );
    set(host, container, 7000, b"oculus_touch\0", TEXT);
    set(host, container, 1001, b"Fake hand\0", TEXT);
    set(
        host,
        container,
        3007,
        &(hand.side as i32 + 1).to_le_bytes(),
        NUMBER,
    );
    let mut handles = [0; 7];
    let names = [
        c"/input/trigger/value",
        c"/input/trigger/click",
        c"/input/joystick/x",
        c"/input/joystick/y",
        c"/output/haptic",
        c"/input/grip/value",
        c"/input/grip/click",
    ];
    for (at, name) in names.into_iter().enumerate() {
        let (name, handle) = (name.as_ptr(), &mut handles[at]);
        match at {
            1 | 6 => call!(host.input, 0, (Handle, *const c_char, *mut Handle) -> i32,
                container, name, handle),
            4 => call!(host.input, 4, (Handle, *const c_char, *mut Handle) -> i32,
                container, name, handle),
            // An absolute number: from 0 to 1, or from -1 to 1.
            _ => call!(host.input, 2, (Handle, *const c_char, *mut Handle, i32, i32) -> i32,
                container, name, handle, 0, i32::from(at == 2 || at == 3)),
        };
        hand.inputs[at].store(handles[at], Relaxed);
    }
    hand.id.store(id, Relaxed);
    0
}
extern "C" fn nothing_hand(_: &Hand) {}
extern "C" fn component(_: &Hand, _: *const c_char) -> *mut c_void {
    std::ptr::null_mut()
}
extern "C" fn debug(_: &Hand, _: *const c_char, answer: *mut c_char, size: u32) {
    if size > 0 {
        // SAFETY: the buffer has this size.
        unsafe { *answer = 0 };
    }
}
extern "C" fn pose(hand: &Hand, out: *mut Pose) -> *mut Pose {
    // SAFETY: SteamVR gives room for one pose.
    unsafe { out.write(*hand.pose.lock().unwrap()) };
    out
}

/// One line of the script. Returns nothing when it cannot be read.
fn obey(host: &Host, line: &str) -> Option<()> {
    let mut words = line.split_whitespace();
    let name = words.next()?;
    let hand = &HANDS[NAMES.iter().position(|side| *side == name)?];
    let numbers: Vec<f64> = words.map_while(|word| word.parse().ok()).collect();
    let [x, y, z, qw, qx, qy, qz, trigger, across, up, grip] = numbers.try_into().ok()?;
    let id = hand.id.load(Relaxed);
    if id == u32::MAX {
        return None;
    }
    let pose = Pose::at([x, y, z], [qw, qx, qy, qz]);
    *hand.pose.lock().unwrap() = pose;
    call!(host.server, 1, (u32, *const Pose, u32) -> (), id, &pose, size_of::<Pose>() as u32);
    let input = |at: usize| hand.inputs[at].load(Relaxed);
    for (at, value) in [(0, trigger), (2, across), (3, up), (5, grip)] {
        call!(host.input, 3, (Handle, f32, f64) -> i32, input(at), value as f32, 0.0);
    }
    call!(host.input, 1, (Handle, bool, f64) -> i32, input(1), trigger > 0.8, 0.0);
    call!(host.input, 1, (Handle, bool, f64) -> i32, input(6), grip > 0.8, 0.0);
    Some(())
}

#[repr(C)]
struct ProviderTable {
    init: extern "C" fn(*const c_void, Object) -> i32,
    cleanup: extern "C" fn(*const c_void),
    versions: extern "C" fn(*const c_void) -> *const *const c_char,
    frame: extern "C" fn(*const c_void),
    blocks_standby: extern "C" fn(*const c_void) -> bool,
    enter_standby: extern "C" fn(*const c_void),
    leave_standby: extern "C" fn(*const c_void),
}
#[repr(C)]
struct Provider(&'static ProviderTable);
static PROVIDER: Provider = Provider(&ProviderTable {
    init,
    cleanup: nothing,
    versions,
    frame,
    blocks_standby: no,
    enter_standby: nothing,
    leave_standby: nothing,
});
extern "C" fn nothing(_: *const c_void) {}
extern "C" fn no(_: *const c_void) -> bool {
    false
}
extern "C" fn versions(_: *const c_void) -> *const *const c_char {
    struct Names([*const c_char; 3]);
    // SAFETY: the names never change.
    unsafe impl Sync for Names {}
    static VERSIONS: Names = Names([
        c"IServerTrackedDeviceProvider_004".as_ptr(),
        c"ITrackedDeviceServerDriver_005".as_ptr(),
        std::ptr::null(),
    ]);
    VERSIONS.0.as_ptr()
}
extern "C" fn init(_: *const c_void, context: Object) -> i32 {
    const FAILED: i32 = 200;
    let get = |version: &CStr| {
        let mut error = 0;
        let object = call!(context, 0, (*const c_char, *mut i32) -> *const c_void,
            version.as_ptr(), &mut error);
        (!object.is_null()).then_some(Object(object.cast()))
    };
    let host = || {
        let socket = UdpSocket::bind(ADDRESS).ok()?;
        socket.set_nonblocking(true).ok()?;
        Some(Host {
            server: get(c"IVRServerDriverHost_006")?,
            input: get(c"IVRDriverInput_005")?,
            properties: get(c"IVRProperties_001")?,
            socket,
            script: Mutex::new(None),
        })
    };
    let Some(host) = host() else {
        return FAILED;
    };
    let host = HOST.get_or_init(|| host);
    for (hand, serial) in HANDS.iter().zip([c"FAKE-LEFT", c"FAKE-RIGHT"]) {
        const CONTROLLER: i32 = 2;
        call!(host.server, 0, (*const c_char, i32, *const Hand) -> bool,
            serial.as_ptr(), CONTROLLER, hand);
    }
    0
}
/// Called by SteamVR many times a second.
extern "C" fn frame(_: *const c_void) {
    let Some(host) = HOST.get() else {
        return;
    };
    let mut bytes = [0; 512];
    while let Ok((count, script)) = host.socket.recv_from(&mut bytes) {
        *host.script.lock().unwrap() = Some(script);
        if let Ok(text) = std::str::from_utf8(&bytes[..count]) {
            for line in text.lines() {
                obey(host, line);
            }
        }
    }
    // `VREvent_t`: kind, device, age, and then the data: container, component, three numbers.
    const VIBRATION: u32 = 1700;
    let mut event = [0_u64; 8];
    while call!(host.server, 5, (*mut [u64; 8], u32) -> bool, &mut event, 64) {
        if event[0] as u32 != VIBRATION {
            continue;
        }
        let Some(hand) = HANDS.iter().find(|h| h.inputs[4].load(Relaxed) == event[3]) else {
            continue;
        };
        let seconds = f32::from_bits(event[4] as u32);
        let strength = f32::from_bits(event[5] as u32);
        if let Some(script) = *host.script.lock().unwrap() {
            let text = format!("buzz {} {seconds} {strength}", NAMES[hand.side]);
            let _ = host.socket.send_to(text.as_bytes(), script);
        }
    }
}

/// What SteamVR asks a driver for first.
///
/// # Safety
/// `name` must be a text that ends with zero, and `error` a number or null.
#[no_mangle]
pub unsafe extern "C" fn HmdDriverFactory(name: *const c_char, error: *mut i32) -> *const c_void {
    const NOT_FOUND: i32 = 105;
    // SAFETY: promised by the caller.
    if unsafe { CStr::from_ptr(name) } == c"IServerTrackedDeviceProvider_004" {
        return std::ptr::from_ref(&PROVIDER).cast();
    }
    if !error.is_null() {
        // SAFETY: promised by the caller.
        unsafe { *error = NOT_FOUND };
    }
    std::ptr::null()
}
