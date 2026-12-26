//! Which picture of the screen is being taken.
use super::*;

#[derive(Debug)]
pub(crate) struct ScreenCaptureSlot {
    pub(crate) value: Mutex<ScreenCaptureState>,
    pub(crate) ready: Condvar,
}

#[derive(Debug)]
pub(crate) enum ScreenCaptureState {
    Pending,
    Complete(Option<cleanup::CleanupImage>),
}

impl ScreenCaptureSlot {
    pub(crate) fn complete(&self, image: Option<cleanup::CleanupImage>) {
        if let Ok(mut value) = self.value.lock() {
            *value = ScreenCaptureState::Complete(image);
            self.ready.notify_all();
        }
    }

    pub(crate) fn wait(&self, timeout: Duration) -> Option<cleanup::CleanupImage> {
        let value = self.value.lock().ok()?;
        let (value, _) = self
            .ready
            .wait_timeout_while(value, timeout, |state| {
                matches!(state, ScreenCaptureState::Pending)
            })
            .ok()?;
        match &*value {
            ScreenCaptureState::Pending => None,
            ScreenCaptureState::Complete(image) => image.clone(),
        }
    }
}
