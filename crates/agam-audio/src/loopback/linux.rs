use agam_core::{AgamError, Result};
use cpal::traits::{DeviceTrait, HostTrait};
use tokio::sync::mpsc;

use crate::capture::start_cpal_stream;
use crate::{AudioCaptureStream, AudioFrame, LoopbackCapture};

/// Linux system audio loopback capture using PipeWire / PulseAudio `.monitor` sources.
#[derive(Debug, Default, Clone)]
pub struct SystemLoopbackCapture;

impl SystemLoopbackCapture {
    pub fn new() -> Self {
        Self
    }

    fn find_monitor_device() -> Option<cpal::Device> {
        let host = cpal::default_host();
        let devices = host.input_devices().ok()?;
        devices.into_iter().find(|d| {
            d.description()
                .map(|desc| {
                    let lower = desc.name().to_ascii_lowercase();
                    lower.contains("monitor")
                })
                .unwrap_or(false)
        })
    }
}

impl LoopbackCapture for SystemLoopbackCapture {
    fn is_available(&self) -> bool {
        Self::find_monitor_device().is_some()
    }

    fn start(
        &self,
        target_sample_rate: u32,
        frame_tx: mpsc::Sender<AudioFrame>,
    ) -> Result<Box<dyn AudioCaptureStream>> {
        let device = Self::find_monitor_device().ok_or_else(|| {
            AgamError::Audio("no PulseAudio/PipeWire .monitor loopback input device found".into())
        })?;
        let supported = device
            .default_input_config()
            .map_err(|e| AgamError::Audio(format!("failed to read monitor device config: {e}")))?;

        let stream = start_cpal_stream(
            device,
            supported,
            target_sample_rate,
            0,
            frame_tx,
            "linux-loopback",
        )?;
        Ok(Box::new(stream))
    }
}
