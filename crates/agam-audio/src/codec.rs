use std::io::Cursor;

use agam_core::{AgamError, Result};
use hound::{SampleFormat, WavReader, WavSpec, WavWriter};

use crate::EncodedAudio;

/// Encode mono f32 PCM samples as 16-bit signed linear PCM WAV bytes.
pub fn encode_wav(samples: &[f32], sample_rate: u32) -> Result<EncodedAudio> {
    if sample_rate == 0 {
        return Err(AgamError::Audio("sample_rate must be > 0".into()));
    }
    let spec = WavSpec {
        channels: 1,
        sample_rate,
        bits_per_sample: 16,
        sample_format: SampleFormat::Int,
    };
    let mut cursor = Cursor::new(Vec::with_capacity(samples.len() * 2 + 44));
    {
        let mut writer = WavWriter::new(&mut cursor, spec)
            .map_err(|e| AgamError::Audio(format!("wav writer init failed: {e}")))?;
        for &s in samples {
            let clamped = s.clamp(-1.0, 1.0);
            let pcm = (clamped * i16::MAX as f32).round() as i16;
            writer
                .write_sample(pcm)
                .map_err(|e| AgamError::Audio(format!("wav write failed: {e}")))?;
        }
        writer
            .finalize()
            .map_err(|e| AgamError::Audio(format!("wav finalize failed: {e}")))?;
    }
    let duration_ms = ((samples.len() as u64) * 1000) / (sample_rate as u64);
    Ok(EncodedAudio {
        mime_type: "audio/wav".into(),
        sample_rate,
        duration_ms,
        bytes: cursor.into_inner(),
    })
}

/// Decode WAV bytes (int16, int24/32, or float32) into mono f32 PCM samples and sample rate.
pub fn decode_wav(bytes: &[u8]) -> Result<(Vec<f32>, u32)> {
    let mut reader = WavReader::new(Cursor::new(bytes))
        .map_err(|e| AgamError::Audio(format!("wav read failed: {e}")))?;
    let spec = reader.spec();
    let channels = spec.channels.max(1) as usize;
    let raw: Vec<f32> = match spec.sample_format {
        SampleFormat::Float => reader
            .samples::<f32>()
            .map(|r| r.map_err(|e| AgamError::Audio(format!("wav sample read failed: {e}"))))
            .collect::<Result<Vec<_>>>()?,
        SampleFormat::Int => {
            let max_val = match spec.bits_per_sample {
                8 => i8::MAX as f32,
                16 => i16::MAX as f32,
                24 => 8_388_607.0,
                32 => i32::MAX as f32,
                other => {
                    return Err(AgamError::Audio(format!(
                        "unsupported WAV bit depth: {other}"
                    )));
                }
            };
            reader
                .samples::<i32>()
                .map(|r| {
                    r.map(|v| (v as f32 / max_val).clamp(-1.0, 1.0))
                        .map_err(|e| AgamError::Audio(format!("wav sample read failed: {e}")))
                })
                .collect::<Result<Vec<_>>>()?
        }
    };
    if channels == 1 {
        return Ok((raw, spec.sample_rate));
    }
    let mut mono = Vec::with_capacity(raw.len() / channels);
    for frame in raw.chunks(channels) {
        let sum: f32 = frame.iter().copied().sum();
        mono.push(sum / frame.len() as f32);
    }
    Ok((mono, spec.sample_rate))
}

/// Optional Opus encoding (20 ms mono frames at 16 kHz) gated behind feature `opus`.
#[cfg(feature = "opus")]
pub fn encode_opus(samples: &[f32], sample_rate: u32) -> Result<EncodedAudio> {
    if sample_rate != 16_000 && sample_rate != 48_000 && sample_rate != 8_000 {
        return Err(AgamError::Audio(format!(
            "unsupported opus sample_rate {sample_rate}; expected 8000, 16000, or 48000"
        )));
    }
    let mut encoder =
        opus::Encoder::new(sample_rate, opus::Channels::Mono, opus::Application::Voip)
            .map_err(|e| AgamError::Audio(format!("opus encoder init failed: {e}")))?;
    let frame_len = (sample_rate / 50) as usize; // 20 ms
    let mut out = Vec::new();
    let mut packet = vec![0u8; 4000];
    let mut padded = vec![0f32; frame_len];

    for chunk in samples.chunks(frame_len) {
        padded.fill(0.0);
        padded[..chunk.len()].copy_from_slice(chunk);
        let n = encoder
            .encode_float(&padded, &mut packet)
            .map_err(|e| AgamError::Audio(format!("opus encode failed: {e}")))?;
        // Length-prefix each frame so callers can decode without an Ogg container.
        out.extend_from_slice(&(n as u16).to_le_bytes());
        out.extend_from_slice(&packet[..n]);
    }
    let duration_ms = ((samples.len() as u64) * 1000) / (sample_rate as u64);
    Ok(EncodedAudio {
        mime_type: "audio/opus-framed".into(),
        sample_rate,
        duration_ms,
        bytes: out,
    })
}

/// Optional Opus decoding matching `encode_opus`.
#[cfg(feature = "opus")]
pub fn decode_opus(encoded: &EncodedAudio) -> Result<Vec<f32>> {
    let mut decoder = opus::Decoder::new(encoded.sample_rate, opus::Channels::Mono)
        .map_err(|e| AgamError::Audio(format!("opus decoder init failed: {e}")))?;
    let frame_len = (encoded.sample_rate / 50) as usize;
    let mut out = Vec::new();
    let mut pcm = vec![0f32; frame_len];
    let mut offset = 0;
    while offset + 2 <= encoded.bytes.len() {
        let len = u16::from_le_bytes([encoded.bytes[offset], encoded.bytes[offset + 1]]) as usize;
        offset += 2;
        if offset + len > encoded.bytes.len() {
            return Err(AgamError::Audio("truncated opus frame".into()));
        }
        let decoded = decoder
            .decode_float(&encoded.bytes[offset..offset + len], &mut pcm, false)
            .map_err(|e| AgamError::Audio(format!("opus decode failed: {e}")))?;
        out.extend_from_slice(&pcm[..decoded]);
        offset += len;
    }
    Ok(out)
}
