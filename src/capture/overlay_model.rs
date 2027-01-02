use crate::common::dictation_waveform::{bar_index, centered_levels, glyphs, MAX_BAR_INDEX};
use crate::localization::{translate, Locale};
use std::time::{Duration, Instant};

/// The colours that are drawn, once `Auto` has been settled.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Look {
    #[default]
    Light,
    Dark,
    Oled,
}

impl Look {
    pub const ALL: [Self; 3] = [Self::Light, Self::Dark, Self::Oled];
}

pub const BAR_COUNT: usize = 10;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OverlayPrimary {
    Hidden,
    Recording,
    /// The computer's voice is heard, in reading aloud or from the typing box.
    Speaking,
    Transcribing,
    Typing,
    Cleaning,
    PreparingClipboard,
    Pasting,
    WaitingForPaste,
    ClipboardBusy,
    AppNotReady,
    WaitingForKeys,
}

impl OverlayPrimary {
    pub fn for_delivery(phase: crate::common::shell_protocol::DeliveryPhase) -> Self {
        use crate::common::shell_protocol::DeliveryPhase;
        match phase {
            DeliveryPhase::Typing => Self::Typing,
            DeliveryPhase::WaitingForKeys => Self::WaitingForKeys,
            DeliveryPhase::PreparingClipboard => Self::PreparingClipboard,
            DeliveryPhase::Pasting => Self::Pasting,
            DeliveryPhase::WaitingForPaste => Self::WaitingForPaste,
            DeliveryPhase::ClipboardBusy => Self::ClipboardBusy,
            DeliveryPhase::AppNotReady => Self::AppNotReady,
        }
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct RecordingIndicators {
    pub ai_cleanup: bool,
    pub screen_context: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
pub enum NoticeLevel {
    #[default]
    Info,
    Warning,
    Error,
}

/// What reading aloud shows. Dictation comes first in the one tooltip.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Reading {
    pub text: String,
    /// How loud the voice is, 0 to 1, while it is heard.
    pub level: Option<f32>,
    pub paused: bool,
    /// Whether the shortcuts may be listed below it.
    pub reminders: bool,
}

#[derive(Debug, Clone)]
pub(super) enum OverlayCommand {
    Reading(Option<Reading>),
    SetLocale(Locale),
    SetTheme(crate::config::UiTheme),
    SystemDark(bool),
    SetShortcuts(String, bool),
    StartRecording(RecordingIndicators),
    RecordingTranscript(usize, String),
    SetPrimary(OverlayPrimary),
    Notify {
        level: NoticeLevel,
        text: String,
        duration: Option<Duration>,
    },
    ClearNotice,
    /// Takes away what goes on, and leaves a warning until it was read.
    ClearProgress,
    ModelLoaded(bool),
    Hide,
}

/// How long a message stays at least, so that it can be read. What went wrong stays longer
/// than what goes on, and a long sentence longer than a short one.
fn reading_time(level: NoticeLevel, text: &str) -> Duration {
    let least = match level {
        NoticeLevel::Info => 2_000,
        NoticeLevel::Warning => 4_500,
        NoticeLevel::Error => 6_000,
    };
    Duration::from_millis(least.max(70 * text.chars().count().min(150) as u64))
}

struct Notice {
    level: NoticeLevel,
    text: String,
    expires_at: Option<Instant>,
}

pub(super) struct OverlayContent {
    pub(super) primary: OverlayPrimary,
    pub(super) locale: Locale,
    theme: crate::config::UiTheme,
    system_dark: bool,
    shortcuts: String,
    shortcut_reminders: bool,
    indicators: RecordingIndicators,
    recording_transcript: Option<(usize, String)>,
    notice: Option<Notice>,
    /// Whether the app has a model in memory.
    model_loaded: bool,
    reading: Option<Reading>,
    /// The text of a reading that dictation paused. It does not come back until it goes on.
    set_aside: Option<String>,
}

impl Default for OverlayContent {
    fn default() -> Self {
        Self {
            primary: OverlayPrimary::Hidden,
            locale: Locale::En,
            theme: crate::config::UiTheme::default(),
            system_dark: false,
            shortcuts: String::new(),
            shortcut_reminders: true,
            indicators: RecordingIndicators::default(),
            recording_transcript: None,
            notice: None,
            model_loaded: false,
            reading: None,
            set_aside: None,
        }
    }
}

impl OverlayContent {
    pub(super) fn apply(&mut self, command: OverlayCommand, now: Instant) {
        match command {
            OverlayCommand::Reading(reading) => {
                let paused = reading.as_ref().filter(|reading| reading.paused);
                if self.primary != OverlayPrimary::Hidden {
                    self.set_aside = paused.map(|reading| reading.text.clone());
                } else if paused.is_none() {
                    self.set_aside = None;
                }
                self.reading = reading;
            }
            OverlayCommand::SetTheme(theme) => self.theme = theme,
            OverlayCommand::SystemDark(dark) => self.system_dark = dark,
            OverlayCommand::SetLocale(locale) => {
                if self.locale != locale {
                    self.locale = locale;
                    self.notice = None;
                }
            }
            OverlayCommand::SetShortcuts(text, enabled) => {
                self.shortcuts = text;
                self.shortcut_reminders = enabled;
            }
            OverlayCommand::StartRecording(indicators) => {
                self.primary = OverlayPrimary::Recording;
                self.indicators = indicators;
                self.recording_transcript = None;
            }
            OverlayCommand::RecordingTranscript(number, text) => {
                if self.primary == OverlayPrimary::Recording {
                    self.recording_transcript = Some((number, text));
                }
            }
            OverlayCommand::SetPrimary(primary) => {
                self.primary = primary;
                if primary != OverlayPrimary::Recording {
                    self.recording_transcript = None;
                }
            }
            OverlayCommand::Notify {
                level,
                text,
                duration,
            } => {
                self.expire_notice(now);
                let text = text.trim();
                // Repeated callbacks must not extend a notice indefinitely or
                // replace an active warning with a lower-priority message.
                if !text.is_empty()
                    && !self.notice.as_ref().is_some_and(|current| {
                        current.level > level || (current.level == level && current.text == text)
                    })
                {
                    self.notice = Some(Notice {
                        level,
                        text: text.to_owned(),
                        expires_at: duration
                            .map(|duration| now + duration.max(reading_time(level, text))),
                    });
                }
            }
            OverlayCommand::ClearNotice => self.notice = None,
            OverlayCommand::ClearProgress => {
                self.notice
                    .take_if(|notice| notice.level == NoticeLevel::Info);
            }
            OverlayCommand::ModelLoaded(loaded) => self.model_loaded = loaded,
            OverlayCommand::Hide => {
                self.primary = OverlayPrimary::Hidden;
                self.notice = None;
                self.recording_transcript = None;
            }
        }
    }

    pub(super) fn notice_expires_at(&self) -> Option<Instant> {
        self.notice.as_ref().and_then(|notice| notice.expires_at)
    }

    pub(super) fn expire_notice(&mut self, now: Instant) -> bool {
        let expired = self
            .notice_expires_at()
            .is_some_and(|deadline| now >= deadline);
        if expired {
            self.notice = None;
        }
        expired
    }

    /// When the current notice disappears by itself.
    pub(super) fn notice_deadline(&self) -> Option<Instant> {
        self.notice.as_ref().and_then(|notice| notice.expires_at)
    }

    #[cfg(windows)]
    pub(super) fn follows_system_theme(&self) -> bool {
        self.theme == crate::config::UiTheme::Auto
    }

    pub(super) fn look(&self) -> Look {
        use crate::config::UiTheme;
        match self.theme {
            UiTheme::Auto if self.system_dark => Look::Dark,
            UiTheme::Auto | UiTheme::Light => Look::Light,
            UiTheme::Dark => Look::Dark,
            UiTheme::Oled => Look::Oled,
        }
    }

    /// The reading, unless dictation has the tooltip.
    fn shown_reading(&self) -> Option<&Reading> {
        self.reading.as_ref().filter(|reading| {
            self.primary == OverlayPrimary::Hidden && self.set_aside.as_ref() != Some(&reading.text)
        })
    }

    /// The bars to draw: those of the voice that is heard, or else of the microphone.
    pub(super) fn waveform(&self, microphone: u32) -> u32 {
        self.shown_reading()
            .and_then(|reading| reading.level)
            .map_or(microphone, pack_waveform)
    }

    /// Everything the tooltip shows now, apart from the live bar heights.
    pub(super) fn view(&self, show_shortcuts: bool) -> OverlayView {
        let reading = self.shown_reading();
        let mut view = OverlayView::new(
            if reading.is_some_and(|reading| reading.level.is_some()) {
                OverlayPrimary::Speaking
            } else {
                self.primary
            },
            self.notice
                .as_ref()
                .map(|notice| (notice.level, notice.text.as_str())),
            self.indicators,
            self.locale,
        );
        view.look = self.look();
        view.model_loaded = self.model_loaded;
        if let Some((number, text)) = &self.recording_transcript {
            view.transcript = translate(
                self.locale,
                "notice.recordingChunk",
                &[("number", &number.to_string())],
            );
            if !text.is_empty() {
                view.transcript.push_str(" · \u{2068}");
                view.transcript.push_str(text);
                view.transcript.push('\u{2069}');
            }
        }
        if let Some(reading) = reading {
            view.transcript = compact_notice(&reading.text, self.locale);
        }
        let reminders = self.shortcut_reminders && reading.is_none_or(|reading| reading.reminders);
        if show_shortcuts || (reminders && !view.is_empty()) {
            view.add_shortcuts(&self.shortcuts);
        }
        view
    }

    #[cfg(test)]
    pub(super) fn text(&self, levels: &VisualizerLevels, show_shortcuts: bool) -> String {
        self.view(show_shortcuts).text(levels)
    }
}

/// One tooltip's content. A recording and speech always carry their voice bars; the
/// notice, transcript and shortcuts sit below them and never replace them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OverlayView {
    /// Whether the bars are shown, and whose voice they follow.
    pub bars: Option<Voice>,
    /// AI and screen privacy indicators beside the bars.
    pub indicators: String,
    /// Localized phase text when not recording.
    pub status: String,
    pub notice: Option<(NoticeLevel, String)>,
    pub transcript: String,
    pub shortcuts: String,
    /// Lights the green dot on the app's icon.
    pub model_loaded: bool,
    pub locale: Locale,
    pub look: Look,
}

/// Whose voice the bars follow.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Voice {
    Microphone,
    Computer,
}

impl OverlayView {
    pub fn new(
        primary: OverlayPrimary,
        notice: Option<(NoticeLevel, &str)>,
        indicators: RecordingIndicators,
        locale: Locale,
    ) -> Self {
        let bars = match primary {
            OverlayPrimary::Recording => Some(Voice::Microphone),
            OverlayPrimary::Speaking => Some(Voice::Computer),
            _ => None,
        };
        Self {
            bars,
            indicators: if bars == Some(Voice::Microphone) {
                indicator_text(indicators, locale)
            } else {
                String::new()
            },
            status: status_key(primary)
                .map(|key| compact_notice(&translate(locale, key, &[]), locale))
                .unwrap_or_default(),
            notice: notice
                .map(|(level, text)| (level, compact_notice(text, locale)))
                .filter(|(_, text)| !text.is_empty()),
            transcript: String::new(),
            shortcuts: String::new(),
            model_loaded: false,
            locale,
            look: Look::default(),
        }
    }

    /// An explicit shortcut list in a notice is not repeated below it.
    pub fn add_shortcuts(&mut self, shortcuts: &str) {
        if !self
            .notice
            .as_ref()
            .is_some_and(|(_, text)| text.contains(shortcuts))
        {
            self.shortcuts = shortcuts.to_owned();
        }
    }

    pub fn is_empty(&self) -> bool {
        self.bars.is_none()
            && self.status.is_empty()
            && self.notice.is_none()
            && self.transcript.is_empty()
            && self.shortcuts.is_empty()
    }

    /// The same content as plain text, with block glyphs for the bars.
    pub fn text(&self, levels: &VisualizerLevels) -> String {
        let mut header = self.status.clone();
        if let Some(voice) = self.bars {
            let icon = match voice {
                Voice::Microphone => "🎙",
                Voice::Computer => "🔊",
            };
            header = format!("{icon}{} {}", self.indicators, ascii_visualizer(levels));
            if self.locale == Locale::Ar {
                header = format!("\u{2066}{header}\u{2069}");
            }
        }
        let notice = self.notice.as_ref().map_or("", |(_, text)| text);
        let content = [header.as_str(), notice, &self.transcript]
            .into_iter()
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .join("\n");
        if content.is_empty() {
            self.shortcuts.clone()
        } else {
            crate::shortcuts::append(content, &self.shortcuts, true)
        }
    }
}

fn indicator_text(indicators: RecordingIndicators, locale: Locale) -> String {
    let mut line = String::new();
    if indicators.ai_cleanup {
        line.push_str(" AI");
        if indicators.screen_context {
            line.push(' ');
            line.push_str(&translate(locale, "overlay.screenContext", &[]));
        }
    }
    line
}

fn status_key(primary: OverlayPrimary) -> Option<&'static str> {
    Some(match primary {
        OverlayPrimary::Hidden | OverlayPrimary::Recording | OverlayPrimary::Speaking => {
            return None
        }
        OverlayPrimary::Transcribing => "overlay.transcribing",
        OverlayPrimary::Typing => "overlay.typing",
        OverlayPrimary::Cleaning => "overlay.cleaning",
        OverlayPrimary::PreparingClipboard => "overlay.preparingClipboard",
        OverlayPrimary::Pasting => "overlay.pasting",
        OverlayPrimary::WaitingForPaste => "overlay.waitingForPaste",
        OverlayPrimary::ClipboardBusy => "overlay.clipboardBusy",
        OverlayPrimary::AppNotReady => "overlay.appNotReady",
        OverlayPrimary::WaitingForKeys => "overlay.waitingForKeys",
    })
}

pub type VisualizerLevels = [f32; BAR_COUNT];

pub fn empty_visualizer_levels() -> VisualizerLevels {
    [0.0; BAR_COUNT]
}

pub fn set_visualizer_level(levels: &mut VisualizerLevels, level: f32) {
    centered_levels(levels, level);
}

// Ten three-bit bar heights fit in one atomic update from the audio callback.
pub fn pack_waveform(level: f32) -> u32 {
    let mut levels = empty_visualizer_levels();
    set_visualizer_level(&mut levels, level);
    levels.iter().enumerate().fold(0, |frame, (i, &height)| {
        frame | (bar_index(height) as u32) << (i * 3)
    })
}

pub(super) fn unpack_waveform(frame: u32) -> VisualizerLevels {
    std::array::from_fn(|i| ((frame >> (i * 3)) & 7) as f32 / MAX_BAR_INDEX as f32)
}

pub fn waveform_text(frame: u32) -> String {
    ascii_visualizer(&unpack_waveform(frame))
}

pub fn waveform_for_level(level: f32) -> String {
    let mut levels = empty_visualizer_levels();
    set_visualizer_level(&mut levels, level);
    ascii_visualizer(&levels)
}

pub fn ascii_visualizer(levels: &VisualizerLevels) -> String {
    glyphs(levels)
}

pub fn render_overlay_text(
    primary: OverlayPrimary,
    notice_text: Option<&str>,
    visualizer: &VisualizerLevels,
    indicators: RecordingIndicators,
) -> String {
    render_overlay_text_with_locale(
        primary,
        notice_text,
        visualizer,
        indicators,
        crate::localization::Locale::En,
    )
}

pub fn render_overlay_text_with_locale(
    primary: OverlayPrimary,
    notice_text: Option<&str>,
    visualizer: &VisualizerLevels,
    indicators: RecordingIndicators,
    locale: crate::localization::Locale,
) -> String {
    OverlayView::new(
        primary,
        notice_text.map(|text| (NoticeLevel::Info, text)),
        indicators,
        locale,
    )
    .text(visualizer)
}

pub(super) fn is_shortcut_row(text: &str) -> bool {
    text.contains(" \u{2066}[") && text.trim_end_matches('\u{2069}').ends_with(']')
}

/// Use the same text for status and reading progress in both presenters.
fn compact_notice(text: &str, locale: Locale) -> String {
    let mut result = String::with_capacity(text.len());
    for line in text.trim().lines() {
        let line = line.trim();
        let body = if is_shortcut_row(line) {
            line
        } else if let Some((prefix, rest)) = line.split_once(' ') {
            match prefix.trim_end_matches('\u{fe0f}') {
                "⏸" if rest.starts_with('\u{2068}') => {
                    result.push_str(&crate::localization::translate(
                        locale,
                        "reader.phase.paused",
                        &[],
                    ));
                    result.push_str(" · ");
                    rest
                }
                "🎙" | "🔊" | "📋" | "📄" | "🌐" | "🔍" | "⏸" | "⏳" | "⟳" | "⚠" => {
                    rest
                }
                _ => line,
            }
        } else {
            line
        };
        if is_shortcut_row(body) {
            result.push_str(body);
        } else {
            result.extend(body.chars().map(|ch| if ch == '\t' { '\n' } else { ch }));
        }
        result.push('\n');
    }
    result.trim_end().to_owned()
}

/// GDI text shaping predates Unicode isolates. Embeddings give a passage the
/// same direction and keep neighbouring counts and punctuation in place.
#[cfg(any(windows, test))]
pub(super) fn windows_tooltip_text(text: &str) -> String {
    let mut result = String::with_capacity(text.len());
    for (index, ch) in text.char_indices() {
        result.push(match ch {
            '\u{2066}' => '\u{202a}',
            '\u{2067}' => '\u{202b}',
            '\u{2068}' if starts_right_to_left(&text[index..]) => '\u{202b}',
            '\u{2068}' => '\u{202a}',
            '\u{2069}' => '\u{202c}',
            '\u{fe0f}' => continue,
            _ => ch,
        });
    }
    result
}

#[cfg(any(windows, test))]
fn starts_right_to_left(text: &str) -> bool {
    text.chars()
        .find(|ch| ch.is_alphabetic())
        .is_some_and(|ch| matches!(ch, '\u{590}'..='\u{8ff}' | '\u{fb1d}'..='\u{fefc}'))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recording_excerpt_sits_below_waveform_and_clears_at_stop() {
        let mut content = OverlayContent {
            locale: Locale::En,
            ..Default::default()
        };
        let now = Instant::now();
        let levels = empty_visualizer_levels();
        content.apply(OverlayCommand::StartRecording(Default::default()), now);
        content.apply(
            OverlayCommand::RecordingTranscript(
                1,
                crate::infer::chunks::recording_excerpt("first\nمرحبا"),
            ),
            now,
        );
        let visible = content.text(&levels, false);
        assert!(visible.starts_with("🎙"));
        assert!(visible.ends_with("\nPart 1 · \u{2068}first مرحبا\u{2069}"));
        let next = format!("{}last words", "earlier words ".repeat(20));
        content.apply(
            OverlayCommand::RecordingTranscript(2, crate::infer::chunks::recording_excerpt(&next)),
            now,
        );
        let visible = content.text(&levels, false);
        assert!(visible.contains("\nPart 2 · \u{2068}…"));
        assert!(visible.ends_with("last words\u{2069}"));
        assert!(!visible.contains("Part 1"));
        content.apply(
            OverlayCommand::SetPrimary(OverlayPrimary::Transcribing),
            now,
        );
        assert!(!content.text(&levels, false).contains("Part 2"));
        content.apply(OverlayCommand::StartRecording(Default::default()), now);
        assert!(!content.text(&levels, false).contains("Part 2"));
    }

    #[test]
    fn dictation_takes_the_tooltip_from_reading() {
        let mut content = OverlayContent::default();
        let now = Instant::now();
        let levels = empty_visualizer_levels();
        let reading = |text: &str, paused: bool| {
            OverlayCommand::Reading(Some(Reading {
                text: text.into(),
                level: (!paused).then_some(1.0),
                paused,
                reminders: true,
            }))
        };
        content.apply(reading("🔊 a passage", false), now);
        assert!(content.text(&levels, false).starts_with("🔊"));
        assert!(content.text(&levels, false).ends_with("a passage"));
        assert_eq!(content.waveform(0), pack_waveform(1.0));

        content.apply(OverlayCommand::StartRecording(Default::default()), now);
        // An answer that was on its way when the recording started.
        content.apply(reading("🔊 a passage", false), now);
        assert!(content.text(&levels, false).starts_with("🎙"));
        assert!(!content.text(&levels, false).contains("a passage"));
        assert_eq!(content.waveform(7), 7);

        // Paused by the dictation: it does not come back when that is over.
        content.apply(reading("⏸️ a passage", true), now);
        content.apply(OverlayCommand::Hide, now);
        content.apply(reading("⏸️ a passage", true), now);
        assert!(content.view(false).is_empty());
        // It goes on, and the user pauses it.
        content.apply(reading("🔊 a passage", false), now);
        assert!(content.text(&levels, false).contains("a passage"));
        content.apply(reading("⏸️ a passage", true), now);
        assert!(content.text(&levels, false).contains("a passage"));
        content.apply(OverlayCommand::Reading(None), now);
        assert!(content.view(false).is_empty());
    }

    #[test]
    fn a_notice_and_the_reading_share_the_tooltip() {
        let mut content = OverlayContent::default();
        let now = Instant::now();
        content.apply(
            OverlayCommand::SetShortcuts("🔴 \u{2066}[F9]\u{2069}".into(), true),
            now,
        );
        content.apply(
            OverlayCommand::Reading(Some(Reading {
                text: "a passage".into(),
                ..Default::default()
            })),
            now,
        );
        content.apply(
            OverlayCommand::Notify {
                level: NoticeLevel::Info,
                text: "Ready".into(),
                duration: Some(Duration::from_secs(1)),
            },
            now,
        );
        let levels = empty_visualizer_levels();
        assert_eq!(content.text(&levels, false), "Ready\na passage");
        content.expire_notice(now + Duration::from_secs(2));
        assert_eq!(content.text(&levels, false), "a passage");
    }

    #[test]
    fn explicit_themes_win_over_system_preference() {
        use crate::config::UiTheme;
        let mut content = OverlayContent::default();
        let now = Instant::now();
        for dark in [false, true] {
            content.apply(OverlayCommand::SystemDark(dark), now);
            for (theme, expected) in [
                (UiTheme::Light, Look::Light),
                (UiTheme::Dark, Look::Dark),
                (UiTheme::Oled, Look::Oled),
                (UiTheme::Auto, if dark { Look::Dark } else { Look::Light }),
            ] {
                content.apply(OverlayCommand::SetTheme(theme), now);
                assert_eq!(content.look(), expected);
            }
        }
    }
    #[test]
    fn both_presentations_share_every_delivery_phase() {
        use crate::common::shell_protocol::DeliveryPhase;
        for (phase, expected, key) in [
            (
                DeliveryPhase::PreparingClipboard,
                OverlayPrimary::PreparingClipboard,
                "overlay.preparingClipboard",
            ),
            (
                DeliveryPhase::Pasting,
                OverlayPrimary::Pasting,
                "overlay.pasting",
            ),
            (
                DeliveryPhase::WaitingForPaste,
                OverlayPrimary::WaitingForPaste,
                "overlay.waitingForPaste",
            ),
            (
                DeliveryPhase::ClipboardBusy,
                OverlayPrimary::ClipboardBusy,
                "overlay.clipboardBusy",
            ),
            (
                DeliveryPhase::AppNotReady,
                OverlayPrimary::AppNotReady,
                "overlay.appNotReady",
            ),
            (
                DeliveryPhase::WaitingForKeys,
                OverlayPrimary::WaitingForKeys,
                "overlay.waitingForKeys",
            ),
            (
                DeliveryPhase::Typing,
                OverlayPrimary::Typing,
                "overlay.typing",
            ),
        ] {
            let primary = OverlayPrimary::for_delivery(phase);
            assert_eq!(primary, expected);
            for locale in [Locale::En, Locale::Ar] {
                let text = render_overlay_text_with_locale(
                    primary,
                    None,
                    &empty_visualizer_levels(),
                    RecordingIndicators::default(),
                    locale,
                );
                let expected = crate::localization::translate(locale, key, &[]);
                assert_eq!(text, expected.trim_start_matches("🎙 "));
                assert_eq!(windows_tooltip_text(&text), text);
            }
        }
    }

    #[test]
    fn presenters_share_reading_text_and_keep_shaping_controls_where_supported() {
        let sample = "⏸️ \u{2068}A passage.\u{2069} · 2/6\r\n📄 Next page · ready";
        let mut overlay = OverlayContent::default();
        overlay.apply(
            OverlayCommand::Notify {
                level: NoticeLevel::Info,
                text: sample.into(),
                duration: None,
            },
            Instant::now(),
        );
        let text = overlay.text(&empty_visualizer_levels(), false);
        assert_eq!(
            text,
            "Paused · \u{2068}A passage.\u{2069} · 2/6\nNext page · ready"
        );
        assert_eq!(
            windows_tooltip_text(&text),
            "Paused · \u{202a}A passage.\u{202c} · 2/6\nNext page · ready"
        );
        let arabic = compact_notice(
            "🔊 \u{2068}نص \u{2066}SmallTalkAI\u{2069}\u{2069}",
            Locale::Ar,
        );
        assert_eq!(arabic, "\u{2068}نص \u{2066}SmallTalkAI\u{2069}\u{2069}");
        assert_eq!(
            windows_tooltip_text(&arabic),
            "\u{202b}نص \u{202a}SmallTalkAI\u{202c}\u{202c}"
        );
    }

    #[test]
    fn repeated_notices_expire_and_lower_priority_cannot_hide_an_active_error() {
        let mut overlay = OverlayContent::default();
        let now = Instant::now();
        let levels = empty_visualizer_levels();
        let deadline = Duration::from_secs(6);
        let error = OverlayCommand::Notify {
            level: NoticeLevel::Error,
            text: "⚠️ Reading failed".into(),
            duration: Some(deadline),
        };
        overlay.apply(error.clone(), now);
        overlay.apply(error, now + Duration::from_secs(2));
        overlay.apply(
            OverlayCommand::Notify {
                level: NoticeLevel::Info,
                text: "Next page · ready".into(),
                duration: None,
            },
            now + Duration::from_secs(4),
        );
        assert_eq!(overlay.text(&levels, false), "Reading failed");
        assert!(overlay.expire_notice(now + deadline));
        assert!(overlay.text(&levels, false).is_empty());
    }

    #[test]
    fn what_went_wrong_stays_long_enough_to_read() {
        let now = Instant::now();
        let shown_for = |level, text: &str| {
            let mut overlay = OverlayContent::default();
            overlay.apply(
                OverlayCommand::Notify {
                    level,
                    text: text.into(),
                    duration: Some(Duration::from_millis(1)),
                },
                now,
            );
            overlay.notice_deadline().unwrap() - now
        };
        let info = shown_for(NoticeLevel::Info, "Ready");
        let warning = shown_for(NoticeLevel::Warning, "No speech detected");
        let error = shown_for(NoticeLevel::Error, "No microphone found");
        assert!(info < warning && warning < error);
        assert!(warning >= Duration::from_secs(4));
        // A sentence takes about 70 ms for each letter.
        let long = "word ".repeat(20);
        assert!(shown_for(NoticeLevel::Warning, &long) > warning);
        assert!(shown_for(NoticeLevel::Error, &"x".repeat(9_000)) <= Duration::from_secs(11));
    }

    #[test]
    fn the_end_of_a_recording_takes_away_progress_but_no_warning() {
        let now = Instant::now();
        for (level, stays) in [(NoticeLevel::Info, false), (NoticeLevel::Warning, true)] {
            let mut overlay = OverlayContent::default();
            let notice = OverlayCommand::Notify {
                level,
                text: "Using another microphone".into(),
                duration: None,
            };
            overlay.apply(notice, now);
            overlay.apply(OverlayCommand::StartRecording(Default::default()), now);
            assert!(overlay.view(false).notice.is_some());
            overlay.apply(OverlayCommand::ClearProgress, now);
            assert_eq!(overlay.view(false).notice.is_some(), stays);
        }
    }

    #[test]
    fn recording_keeps_its_bars_beside_every_notice_level_and_transcript() {
        let now = Instant::now();
        let levels = empty_visualizer_levels();
        let bars = ascii_visualizer(&levels);
        for locale in [Locale::En, Locale::Ar] {
            for level in [NoticeLevel::Info, NoticeLevel::Warning, NoticeLevel::Error] {
                let mut content = OverlayContent {
                    locale,
                    ..Default::default()
                };
                content.apply(OverlayCommand::StartRecording(Default::default()), now);
                let view = content.view(false);
                assert!(
                    view.bars == Some(Voice::Microphone)
                        && view.notice.is_none()
                        && view.status.is_empty()
                );
                for command in [
                    OverlayCommand::Notify {
                        level,
                        text: "⚠️ Microphone changed".into(),
                        duration: None,
                    },
                    OverlayCommand::RecordingTranscript(2, "words".into()),
                    OverlayCommand::SetShortcuts("🔴 \u{2066}[F9]\u{2069}".into(), true),
                    // A finished older dictation restores the running recording.
                    OverlayCommand::SetPrimary(OverlayPrimary::Recording),
                ] {
                    content.apply(command, now);
                    let view = content.view(false);
                    assert!(view.bars.is_some());
                    assert_eq!(
                        view.notice,
                        Some((level, "Microphone changed".to_owned())),
                        "the status must stay next to the bars"
                    );
                    let text = content.text(&levels, false);
                    assert!(text.contains(&bars) && text.contains("Microphone changed"));
                }
                assert!(content.view(false).transcript.contains("words"));
                assert!(!content.view(false).shortcuts.is_empty());
            }
        }
    }

    #[test]
    fn waveform_uses_audio_level_without_phase_motion() {
        let mut levels = empty_visualizer_levels();
        set_visualizer_level(&mut levels, 0.4);
        let first = ascii_visualizer(&levels);
        let same = ascii_visualizer(&levels);
        set_visualizer_level(&mut levels, 0.8);
        let louder = ascii_visualizer(&levels);
        assert_eq!(first.chars().count(), BAR_COUNT);
        assert_eq!(first, same);
        assert_ne!(first, louder);
        assert!(first.chars().all(|glyph| {
            "\u{2581}\u{2582}\u{2583}\u{2584}\u{2585}\u{2586}\u{2587}".contains(glyph)
        }));
    }

    #[test]
    fn render_combines_primary_and_notice() {
        let text = render_overlay_text(
            OverlayPrimary::Transcribing,
            Some("Loading speech model..."),
            &empty_visualizer_levels(),
            RecordingIndicators::default(),
        );
        assert!(text.contains("Transcribing"));
        assert!(text.contains("Loading speech model..."));
    }

    #[test]
    fn recording_shows_ai_and_screen_privacy_indicators() {
        let text = render_overlay_text(
            OverlayPrimary::Recording,
            None,
            &empty_visualizer_levels(),
            RecordingIndicators {
                ai_cleanup: true,
                screen_context: true,
            },
        );
        assert!(text.starts_with("🎙 AI Screen "));
    }

    #[test]
    fn screen_indicator_never_appears_without_ai() {
        let text = render_overlay_text(
            OverlayPrimary::Recording,
            None,
            &empty_visualizer_levels(),
            RecordingIndicators {
                ai_cleanup: false,
                screen_context: true,
            },
        );
        assert_eq!(
            text,
            format!("🎙 {}", ascii_visualizer(&empty_visualizer_levels()))
        );
    }
}
