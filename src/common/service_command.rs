//! Commands the desktop shell sends as one line of arguments, either through
//! `smalltalkai-ctl` or directly to the capture service.
use crate::common::line_codec::escape_field;
use crate::common::shell_protocol::{DeliveryPhase, NoticeLevel, ShellCommand, ShellResponse};
use clap::{Subcommand, ValueEnum};

#[derive(Debug, Subcommand)]
pub enum ServiceCommand {
    /// Check that the app is running, and whether subtitles are on
    Ping,
    #[command(hide = true)]
    StartRecording {
        #[arg(long)]
        session_id: u64,
        #[arg(long)]
        target_window: Option<i64>,
    },
    #[command(hide = true)]
    StopRecording {
        #[arg(long)]
        session_id: u64,
    },
    #[command(hide = true)]
    BeginDelivery {
        #[arg(long)]
        session_id: u64,
    },
    #[command(hide = true)]
    DeliveryProgress {
        #[arg(long)]
        session_id: u64,
        #[arg(long, value_enum)]
        phase: DeliveryPhase,
    },
    #[command(hide = true)]
    DeliveryComplete {
        #[arg(long)]
        session_id: u64,
    },
    #[command(hide = true)]
    LastDelivery,
    /// Show the shortcuts on the screen
    ShowShortcuts,
    #[command(hide = true)]
    ShowReading,
    /// Turn live subtitles on or off
    Subtitles {
        #[arg(value_enum, default_value = "toggle")]
        state: Switch,
    },
    /// Turn live talking on or off: another voice says what you say
    LiveTalk {
        #[arg(value_enum, default_value = "toggle")]
        state: Switch,
    },
    /// Keep the subtitles in place ("on"), or let them be moved ("off")
    SubtitlesLock {
        #[arg(value_enum, default_value = "toggle")]
        state: Switch,
    },
    #[command(hide = true)]
    RefreshShortcuts,
    /// Stop the voice typing that is going on
    Cancel,
    #[command(hide = true)]
    PollEvents {
        #[arg(long, default_value_t = 0)]
        after_seq: u64,
        #[arg(long, default_value_t = 0)]
        wait_ms: u64,
    },
    #[command(hide = true)]
    ReloadConfig,
    /// Free the memory of the voice typing model
    UnloadModel,
    #[command(hide = true)]
    TestModel {
        #[arg(long)]
        filename: Option<String>,
        #[arg(long, value_enum, default_value = "english")]
        language: crate::config::SpeechLanguage,
    },
    #[command(hide = true)]
    DownloadModel {
        #[arg(long)]
        filename: String,
    },
    /// List the microphones
    ListInputs,
    #[command(hide = true)]
    ListModels,
    #[command(hide = true)]
    RefreshModels,
    /// Show a short message on the screen
    Notice {
        #[arg(long)]
        level: NoticeArg,
        #[arg(long)]
        text: String,
    },
    #[command(hide = true)]
    Shutdown,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum Switch {
    On,
    Off,
    Toggle,
}
impl Switch {
    pub fn wanted(self) -> Option<bool> {
        match self {
            Self::On => Some(true),
            Self::Off => Some(false),
            Self::Toggle => None,
        }
    }
}

#[derive(Debug, Clone, ValueEnum)]
pub enum NoticeArg {
    Info,
    Warning,
    Error,
}

impl From<ServiceCommand> for ShellCommand {
    fn from(command: ServiceCommand) -> Self {
        use ServiceCommand as C;
        match command {
            C::Ping => Self::Ping,
            C::StartRecording {
                session_id,
                target_window,
            } => Self::StartRecording {
                session_id,
                target_window,
                preview_language: None,
            },
            C::StopRecording { session_id } => Self::StopRecording { session_id },
            C::BeginDelivery { session_id } => Self::BeginDelivery { session_id },
            C::DeliveryProgress { session_id, phase } => {
                Self::DeliveryProgress { session_id, phase }
            }
            C::DeliveryComplete { session_id } => Self::DeliveryComplete { session_id },
            C::LastDelivery => Self::LastDelivery,
            C::ShowShortcuts => Self::ShowShortcuts,
            C::ShowReading => Self::ShowReading,
            C::Subtitles { state } => Self::Subtitles { on: state.wanted() },
            C::LiveTalk { state } => Self::LiveTalk { on: state.wanted() },
            C::SubtitlesLock { state } => Self::SubtitlesLock {
                locked: state.wanted(),
            },
            C::RefreshShortcuts => Self::RefreshShortcuts,
            C::Cancel => Self::Cancel,
            C::PollEvents { after_seq, wait_ms } => Self::PollEvents { after_seq, wait_ms },
            C::ReloadConfig => Self::ReloadConfig,
            C::UnloadModel => Self::UnloadModel,
            C::TestModel { language, filename } => Self::TestModel { language, filename },
            C::DownloadModel { filename } => Self::DownloadModel { filename },
            C::ListInputs => Self::ListInputs,
            C::ListModels => Self::ListModels,
            C::RefreshModels => Self::RefreshModels,
            C::Notice { level, text } => Self::ShowNotice {
                level: match level {
                    NoticeArg::Info => NoticeLevel::Info,
                    NoticeArg::Warning => NoticeLevel::Warning,
                    NoticeArg::Error => NoticeLevel::Error,
                },
                text,
            },
            C::Shutdown => Self::Shutdown,
        }
    }
}

/// The tab-separated form AutoHotkey reads; see ahk/lib/TabProtocol.ahk.
pub fn render_response(response: ShellResponse) -> String {
    let mut output = String::new();
    output.push_str(if response.ok {
        "status\tok\n"
    } else {
        "status\terror\n"
    });
    output.push_str("message\t");
    output.push_str(&escape_field(&response.message));
    output.push('\n');
    for (key, value) in response.values {
        output.push_str("value\t");
        output.push_str(&escape_field(&key));
        output.push('\t');
        output.push_str(&escape_field(&value));
        output.push('\n');
    }
    for event in response.events {
        output.push_str("event\t");
        output.push_str(&event.seq.to_string());
        output.push('\t');
        output.push_str(&escape_field(&event.kind));
        output.push('\t');
        output.push_str(
            &event
                .session_id
                .map(|id| id.to_string())
                .unwrap_or_default(),
        );
        output.push('\t');
        output.push_str(match event.level {
            NoticeLevel::Info => "info",
            NoticeLevel::Warning => "warning",
            NoticeLevel::Error => "error",
        });
        output.push('\t');
        output.push_str(&escape_field(&event.text));
        output.push('\n');
        for (key, value) in event.values {
            output.push_str("event_value\t");
            output.push_str(&event.seq.to_string());
            output.push('\t');
            output.push_str(&escape_field(&key));
            output.push('\t');
            output.push_str(&escape_field(&value));
            output.push('\n');
        }
    }
    output
}
