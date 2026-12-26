use agam_core::{AgamError, Result};
use tokio::sync::mpsc;

use crate::{AudioCaptureStream, AudioFrame, LoopbackCapture};

/// macOS system audio loopback capture.
///
/// Production capture uses ScreenCaptureKit (`SCStream` audio output) or a CoreAudio
/// process tap (macOS 14.2+), both requiring Screen/System Audio Recording permission.
#[derive(Debug, Default, Clone)]
pub struct SystemLoopbackCapture;

impl SystemLoopbackCapture {
    pub fn new() -> Self {
        Self
    }
}

impl LoopbackCapture for SystemLoopbackCapture {
    fn is_available(&self) -> bool {
        false
    }

    fn start(
        &self,
        _target_sample_rate: u32,
        _frame_tx: mpsc::Sender<AudioFrame>,
    ) -> Result<Box<dyn AudioCaptureStream>> {
        Err(AgamError::NotSupported(
            "macOS system audio loopback requires ScreenCaptureKit / CoreAudio process tap integration"
                .into(),
        ))
    }
}
