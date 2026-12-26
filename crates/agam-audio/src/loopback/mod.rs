#[cfg(target_os = "windows")]
mod windows;
#[cfg(target_os = "windows")]
pub use windows::SystemLoopbackCapture;

#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
pub use macos::SystemLoopbackCapture;

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
pub use linux::SystemLoopbackCapture;

#[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
mod unsupported {
    use agam_core::{AgamError, Result};
    use tokio::sync::mpsc;

    use crate::{AudioCaptureStream, AudioFrame, LoopbackCapture};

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
                "system audio loopback is not implemented on this platform".into(),
            ))
        }
    }
}

#[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
pub use unsupported::SystemLoopbackCapture;
