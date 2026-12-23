pub mod audio;
pub mod inference_supervisor;
pub mod input_language;
pub mod ipc_server;
pub mod overlay;
pub mod process;
#[cfg(target_os = "linux")]
pub mod pulse_input;
pub mod recording_chunks;
pub mod screen_context;
#[cfg(windows)]
pub mod shell_link;
pub mod state;
pub mod watchdog;
