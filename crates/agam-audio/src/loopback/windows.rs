use agam_core::{AgamError, Result};
use cpal::traits::{DeviceTrait, HostTrait};
use tokio::sync::mpsc;

use crate::capture::start_cpal_stream;
use crate::{AudioCaptureStream, AudioFrame, LoopbackCapture};

/// Windows WASAPI loopback capture via `cpal`.
///
/// On Windows WASAPI, building an input stream on the default output device
/// automatically configures `AUDCLNT_STREAMFLAGS_LOOPBACK`, capturing system audio
/// without requiring any virtual audio cable or driver.
#[derive(Debug, Default, Clone)]
pub struct SystemLoopbackCapture;

impl SystemLoopbackCapture {
    pub fn new() -> Self {
        Self
    }
}

impl LoopbackCapture for SystemLoopbackCapture {
    fn is_available(&self) -> bool {
        let host = cpal::default_host();
        host.default_output_device()
            .and_then(|d| d.default_output_config().ok())
            .is_some()
    }

    fn start(
        &self,
        target_sample_rate: u32,
        frame_tx: mpsc::Sender<AudioFrame>,
    ) -> Result<Box<dyn AudioCaptureStream>> {
        let host = cpal::default_host();
        let output_device = host.default_output_device().ok_or_else(|| {
            AgamError::Audio("no default output device for WASAPI loopback".into())
        })?;
        let supported = output_device
            .default_output_config()
            .map_err(|e| AgamError::Audio(format!("failed to read default output config: {e}")))?;

        let stream = start_cpal_stream(
            output_device,
            supported,
            target_sample_rate,
            0,
            frame_tx,
            "wasapi-loopback",
        )?;
        Ok(Box::new(stream))
    }
}
