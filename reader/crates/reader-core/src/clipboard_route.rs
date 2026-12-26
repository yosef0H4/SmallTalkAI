//! Which clipboard an app without a window can use on this Linux desktop.
use wayland_client::{
    globals::{registry_queue_init, GlobalListContents},
    protocol::wl_registry,
    Connection, Dispatch, QueueHandle,
};

struct Globals;
impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for Globals {
    fn event(
        _: &mut Self,
        _: &wl_registry::WlRegistry,
        _: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

/// GNOME lets only the focused window use the Wayland clipboard, but keeps the X11 one in step
/// with it for everybody.
pub fn through_x11() -> bool {
    let set = |name| std::env::var_os(name).is_some_and(|value| !value.is_empty());
    if !set("WAYLAND_DISPLAY") {
        return true;
    }
    // A desktop that does not answer yet is not judged.
    set("DISPLAY") && offers_no_clipboard().unwrap_or(false)
}

fn offers_no_clipboard() -> Option<bool> {
    let connection = Connection::connect_to_env().ok()?;
    let (globals, _queue) = registry_queue_init::<Globals>(&connection).ok()?;
    let offered = globals.contents().with_list(|list| {
        list.iter().any(|global| {
            matches!(
                global.interface.as_str(),
                "ext_data_control_manager_v1" | "zwlr_data_control_manager_v1"
            )
        })
    });
    Some(!offered)
}
