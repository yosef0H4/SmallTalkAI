#[cfg(target_os = "linux")]
pub mod chord;
pub mod clipboard;
pub mod colors;
pub mod dictation_waveform;
#[cfg(target_os = "linux")]
pub mod gnome_keys;
#[cfg(target_os = "linux")]
pub mod hyprland;
pub mod line_codec;
pub mod service_client;
pub mod service_command;
pub mod settings_watch;
pub mod shell_protocol;
pub mod stuck_deadline;
pub mod text_transform;
pub mod wav;

#[cfg(target_os = "linux")]
pub mod private_clipboard;

#[cfg(target_os = "linux")]
pub mod wayland_clipboard;

#[cfg(target_os = "linux")]
pub mod x11_layer;

/// Set for a media command that runs without the app, to the folder of its temporary files.
pub const CLI_WORKSPACE: &str = "SMALLTALKAI_CLI_WORKSPACE";
