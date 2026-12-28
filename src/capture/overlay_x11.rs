//! The dictation bar on desktops without Wayland layers: GNOME and X11.
use super::super::overlay_model::{OverlayCommand, OverlayContent, OverlayView};
use super::super::overlay_panel::{Panel, Repaint, Shown};
use super::super::overlay_render::{paint_bars, plan, render_surface};
use super::{next_change, MARGIN_TOP};
use crate::common::x11_layer::Layer;
use anyhow::{Context, Result};
use smithay_client_toolkit::reexports::calloop::{
    channel::{Channel, Event},
    EventLoop,
};
use std::sync::{
    atomic::{AtomicU32, Ordering},
    Arc,
};
use std::time::{Duration, Instant};

const RETRY: Duration = Duration::from_secs(2);

struct Bar {
    content: OverlayContent,
    view: OverlayView,
    panel: Panel,
    shown: Shown,
    image: Option<cairo::ImageSurface>,
    /// Opened with the first thing to show: on GNOME that starts XWayland.
    layer: Option<Layer>,
    failed: Option<Instant>,
    exit: bool,
}

pub(super) fn run(commands: Channel<OverlayCommand>, waveform: &Arc<AtomicU32>) -> Result<()> {
    let mut events: EventLoop<Bar> = EventLoop::try_new().context("creating the event loop")?;
    events
        .handle()
        .insert_source(commands, |event, (), bar| match event {
            Event::Msg(command) => bar.content.apply(command, Instant::now()),
            Event::Closed => bar.exit = true,
        })
        .map_err(|error| anyhow::anyhow!("registering overlay commands: {error:?}"))?;
    let content = OverlayContent::default();
    let mut bar = Bar {
        view: content.view(false),
        content,
        panel: Panel::default(),
        shown: Shown::default(),
        image: None,
        layer: None,
        failed: None,
        exit: false,
    };
    while !bar.exit {
        events.dispatch(next_change(&bar.content, &bar.view), &mut bar)?;
        bar.content.expire_notice(Instant::now());
        bar.view = bar.content.view(false);
        if bar.failed.is_some_and(|at| at.elapsed() < RETRY) {
            continue;
        }
        bar.failed = None;
        if let Err(error) = bar.present(bar.content.waveform(waveform.load(Ordering::Relaxed))) {
            tracing::warn!(%error, "showing the dictation bar");
            // XWayland can stop and start again. The next try asks for a new window.
            bar.layer = None;
            bar.shown = Shown::default();
            bar.failed = Some(Instant::now());
        }
    }
    Ok(())
}

impl Bar {
    fn present(&mut self, waveform: u32) -> Result<()> {
        let repaint = self.shown.update(&self.view, 96, waveform);
        if repaint == Repaint::Everything {
            self.image = None;
            self.panel = plan(&self.view, 96).unwrap_or_default();
        }
        if self.view.is_empty() {
            return self.layer.as_mut().map_or(Ok(()), Layer::hide);
        }
        if repaint == Repaint::Nothing {
            return Ok(());
        }
        match &mut self.image {
            Some(image) => {
                paint_bars(image, &self.panel, waveform);
            }
            None => self.image = render_surface(&self.panel, waveform),
        }
        let image = self.image.as_mut().context("drawing the bar")?;
        let layer = match &mut self.layer {
            Some(layer) => layer,
            none => none.insert(Layer::open("SmallTalkAI")?),
        };
        while layer.event()?.is_some() {}
        let monitor = layer.monitor()?;
        image.flush();
        let size = (self.panel.width, self.panel.height);
        let at = (
            monitor.at.0 + monitor.size.0 - size.0,
            monitor.at.1 + MARGIN_TOP,
        );
        layer.show(at, size, &image.data()?)
    }
}
