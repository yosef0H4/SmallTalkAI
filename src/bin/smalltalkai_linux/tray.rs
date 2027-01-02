//! The icon in the tray, with its menu.
use super::*;

#[cfg(target_os = "linux")]
#[derive(Debug)]
pub(crate) struct LinuxTray {
    pub(crate) locale: Locale,
    /// A model is in memory: the icon has a green dot.
    pub(crate) loaded: bool,
}

/// The app's icon in each size the tray may ask for, as the colors and widths of its pixels.
#[cfg(target_os = "linux")]
fn tray_icons(loaded: bool) -> Vec<ksni::Icon> {
    let sizes: &[&[u8]] = &[
        include_bytes!("../../../icons/hicolor/16x16/apps/smalltalkai.png"),
        include_bytes!("../../../icons/hicolor/22x22/apps/smalltalkai.png"),
        include_bytes!("../../../icons/hicolor/24x24/apps/smalltalkai.png"),
        include_bytes!("../../../icons/hicolor/32x32/apps/smalltalkai.png"),
        include_bytes!("../../../icons/hicolor/48x48/apps/smalltalkai.png"),
    ];
    sizes
        .iter()
        .filter_map(|bytes| {
            let mut png = image::load_from_memory(bytes).ok()?.into_rgba8();
            if loaded {
                add_loaded_dot(&mut png);
            }
            let (width, height) = png.dimensions();
            let mut data = png.into_raw();
            for pixel in data.as_chunks_mut::<4>().0 {
                pixel.rotate_right(1);
            }
            Some(ksni::Icon {
                width: width as i32,
                height: height as i32,
                data,
            })
        })
        .collect()
}

/// The dot of the tooltip, with a gap around it so that it stands out on every panel.
#[cfg(target_os = "linux")]
pub(crate) fn add_loaded_dot(icon: &mut image::RgbaImage) {
    use smalltalkai::common::colors::{loaded_dot, LOADED_ON_DARK};
    let [_, green @ ..] = LOADED_ON_DARK.to_be_bytes();
    let size = icon.width() as i32;
    for (x, y, pixel) in icon.enumerate_pixels_mut() {
        let (dot, hole) = loaded_dot(x as i32, y as i32, size);
        if hole <= 0.0 {
            continue;
        }
        let rest = f32::from(pixel[3]) / 255.0 * (1.0 - hole) * (1.0 - dot);
        let total = dot + rest;
        for (part, green) in green.into_iter().enumerate() {
            let mixed = f32::from(green) * dot + f32::from(pixel[part]) * rest;
            pixel[part] = (mixed / total.max(f32::EPSILON)).round() as u8;
        }
        pixel[3] = (total * 255.0).round() as u8;
    }
}

#[cfg(target_os = "linux")]
impl ksni::Tray for LinuxTray {
    fn id(&self) -> String {
        "smalltalkai".to_owned()
    }

    fn title(&self) -> String {
        "SmallTalkAI".to_owned()
    }

    fn text_direction(&self) -> ksni::TextDirection {
        if self.locale == Locale::Ar {
            ksni::TextDirection::RightToLeft
        } else {
            ksni::TextDirection::LeftToRight
        }
    }

    fn icon_name(&self) -> String {
        // A name wins over the picture, and there is no name for the one with the dot.
        if self.loaded {
            String::new()
        } else {
            "smalltalkai".to_owned()
        }
    }

    fn icon_pixmap(&self) -> Vec<ksni::Icon> {
        static ICONS: [std::sync::OnceLock<Vec<ksni::Icon>>; 2] =
            [const { std::sync::OnceLock::new() }; 2];
        ICONS[usize::from(self.loaded)]
            .get_or_init(|| tray_icons(self.loaded))
            .clone()
    }

    fn status(&self) -> ksni::Status {
        ksni::Status::Active
    }

    fn tool_tip(&self) -> ksni::ToolTip {
        let words = |id| smalltalkai::localization::translate(self.locale, id, &[]);
        let state = if self.loaded {
            "menu.modelLoaded"
        } else {
            "menu.modelNotLoaded"
        };
        ksni::ToolTip {
            title: format!("SmallTalkAI · {}", words(state)),
            description: words("menu.tip"),
            ..Default::default()
        }
    }

    fn activate(&mut self, _x: i32, _y: i32) {
        if let Err(error) = settings() {
            tell_failure("tray settings", "notice.actionFailed", &error);
        }
    }

    fn menu(&self) -> Vec<ksni::MenuItem<Self>> {
        use ksni::menu::{MenuItem, StandardItem};

        #[derive(serde::Deserialize)]
        struct Item<'a> {
            action: &'a str,
            label: &'a str,
            alternate: Option<&'a str>,
            linux_icon: Option<&'a str>,
        }

        static GROUPS: std::sync::LazyLock<Vec<Vec<Item<'static>>>> =
            std::sync::LazyLock::new(|| {
                serde_json::from_str(include_str!("../../../assets/tray-menu.json"))
                    .expect("validated shared tray menu")
            });

        let recording = read_session().is_ok_and(|state| state.recording);
        let mut menu = Vec::new();
        for group in GROUPS.iter() {
            let items = group.iter().filter_map(|item| {
                let icon = item.linux_icon?;
                let action = item.action;
                let label = if recording {
                    item.alternate.unwrap_or(item.label)
                } else {
                    item.label
                };
                Some(
                    StandardItem {
                        label: smalltalkai::localization::translate(self.locale, label, &[]),
                        icon_name: icon.to_owned(),
                        activate: Box::new(move |_| {
                            std::thread::spawn(move || {
                                if let Err(error) = activate_tray_action(action) {
                                    let reason = failed_action(action, &error);
                                    tell_failure(&format!("tray {action}"), reason, &error);
                                }
                            });
                        }),
                        ..Default::default()
                    }
                    .into(),
                )
            });
            let mut items = items.peekable();
            if items.peek().is_none() {
                continue;
            }
            if !menu.is_empty() {
                menu.push(MenuItem::Separator);
            }
            menu.extend(items);
        }
        menu
    }
}

#[cfg(target_os = "linux")]
pub(crate) fn activate_tray_action(action: &str) -> Result<()> {
    match action {
        "record" => toggle_recording(RecordingSource::Tray, 90.0, false),
        "read_region" | "read_along" | "copy_region" => {
            smalltalkai::reader::action(action, "").map(drop)
        }
        "abort" => cancel(false),
        "settings" => settings(),
        "say" => say_box(),
        "unload" => unload_all_models(),
        "subtitles" => subtitles(Switch::Toggle),
        "live_talk" => live_talk(Switch::Toggle),
        "exit" => shutdown(),
        _ => bail!("unknown Linux tray action: {action}"),
    }
}

#[cfg(target_os = "linux")]
pub(crate) fn start_linux_tray() -> Option<ksni::blocking::Handle<LinuxTray>> {
    use ksni::blocking::TrayMethods;
    let locale = saved_ui_locale();
    let memory_file = AppConfig::model_memory_path(&state_file());
    // What a crashed service left behind.
    let _ = fs::remove_file(&memory_file);
    let tray = LinuxTray {
        locale,
        loaded: false,
    };
    match tray.assume_sni_available(true).spawn() {
        Ok(handle) => {
            let watcher = handle.clone();
            std::thread::spawn(move || {
                let mut files = wait::FileWatch::new(&[
                    &AppConfig::config_path(),
                    &session_file(),
                    &memory_file,
                ]);
                let mut previous = (locale, false, false);
                loop {
                    files.wait(&[], None);
                    let next = (
                        saved_ui_locale(),
                        read_session().is_ok_and(|state| state.recording),
                        fs::read(&memory_file).is_ok_and(|text| text == b"true"),
                    );
                    if next != previous {
                        let (locale, _, loaded) = next;
                        watcher.update(move |tray| {
                            tray.locale = locale;
                            tray.loaded = loaded;
                        });
                        previous = next;
                    }
                }
            });
            Some(handle)
        }
        Err(error) => {
            eprintln!("[{APP}] system tray unavailable: {error}");
            None
        }
    }
}

#[cfg(target_os = "linux")]
pub(crate) fn saved_ui_locale() -> Locale {
    let language = fs::read(AppConfig::config_path())
        .ok()
        .and_then(|raw| serde_json::from_slice::<serde_json::Value>(&raw).ok())
        .and_then(|value| serde_json::from_value(value["general"]["ui_language"].clone()).ok())
        .unwrap_or_default();
    smalltalkai::localization::resolve(language)
}
