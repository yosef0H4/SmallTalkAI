//! The subtitle window on desktops without Wayland layers: GNOME and X11.
use super::panel::{Look, Touched};
use super::stage::{Command, Stage};
use crate::common::x11_layer::Layer;
use anyhow::{Context, Result};
use smithay_client_toolkit::reexports::calloop::{
    channel::{Channel, Event},
    generic::Generic,
    EventLoop, Interest, Mode, PostAction,
};
use std::os::fd::AsFd;
use std::time::Duration;
use x11rb::protocol::Event as X11;

/// Between two pictures while the text goes up.
const STEP: Duration = Duration::from_millis(16);

#[derive(Default)]
struct News {
    commands: Vec<Command>,
    exit: bool,
}

pub(super) fn run(look: Look, commands: Channel<Command>, touched: &dyn Fn(Touched)) -> Result<()> {
    let mut layer = Layer::open("SmallTalkAI subtitles")?;
    let mut events: EventLoop<News> = EventLoop::try_new()?;
    events
        .handle()
        .insert_source(commands, |event, (), news: &mut News| match event {
            Event::Msg(command) => news.commands.push(command),
            Event::Closed => news.exit = true,
        })
        .map_err(|error| anyhow::anyhow!("registering subtitle commands: {error:?}"))?;
    let socket = layer.connection().stream().as_fd().try_clone_to_owned()?;
    // Only wakes the loop. What arrived is read below.
    events
        .handle()
        .insert_source(
            Generic::new(socket, Interest::READ, Mode::Edge),
            |_, _, _| Ok(PostAction::Continue),
        )
        .map_err(|error| anyhow::anyhow!("registering the X11 connection: {error:?}"))?;
    let mut stage = Stage::new(look, (0, 0));
    let mut news = News::default();
    while !news.exit {
        events.dispatch(stage.slides().then_some(STEP), &mut news)?;
        let slides = stage.slides();
        let mut changed = !news.commands.is_empty();
        news.commands
            .drain(..)
            .for_each(|command| stage.handle(command));
        // Showing waits for answers, and more can arrive with them.
        loop {
            changed |= pointer(&layer, &mut stage, touched)?;
            if !std::mem::take(&mut changed) {
                break;
            }
            stage.screen = layer.monitor()?.size;
            stage.draw();
            present(&mut layer, &mut stage)?;
        }
        if slides {
            stage.slide();
            present(&mut layer, &mut stage)?;
        }
    }
    Ok(())
}

/// True when the picture has to be drawn again.
fn pointer(layer: &Layer, stage: &mut Stage, touched: &dyn Fn(Touched)) -> Result<bool> {
    let mut changed = false;
    // Only the newest movement counts.
    let mut to = None;
    let monitor = layer.monitor()?.at;
    let place = |x: i16, y: i16| (i32::from(x) - monitor.0, i32::from(y) - monitor.1);
    while let Some(event) = layer.event()? {
        match event {
            X11::ButtonPress(event) if event.detail == 1 => {
                changed |= stage.press(place(event.root_x, event.root_y), touched);
            }
            X11::MotionNotify(event) => to = Some(place(event.root_x, event.root_y)),
            X11::ButtonRelease(event) if event.detail == 1 => {
                stage.drag(place(event.root_x, event.root_y));
                to = None;
                changed |= stage.release(touched);
            }
            _ => {}
        }
    }
    Ok(to.is_some_and(|to| stage.drag(to)) || changed)
}

fn present(layer: &mut Layer, stage: &mut Stage) -> Result<()> {
    let monitor = layer.monitor()?;
    let buttons = stage.buttons();
    let origin = stage.origin;
    let Some(image) = &mut stage.image else {
        return layer.hide();
    };
    image.surface.flush();
    layer.take_clicks(&buttons)?;
    let at = (monitor.at.0 + origin.0, monitor.at.1 + origin.1);
    let pixels = image.surface.data().context("reading the subtitles")?;
    layer.show(at, image.size, &pixels)
}
