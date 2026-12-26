use std::f32::consts::PI;

use agam_core::Result;
use serde::{Deserialize, Serialize};

use crate::recorder::AudioChannel;

/// Stored voiceprint profile used for matching remote speakers across turns and meetings.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SpeakerProfile {
    pub id: Option<i64>,
    pub label: String,
    pub is_self: bool,
    pub embedding: Vec<f32>,
    pub sample_count: u32,
}

/// Raw speech turn produced by energy/VAD segmentation.
#[derive(Debug, Clone, PartialEq)]
pub struct SpeechTurn {
    pub channel: AudioChannel,
    pub start_ms: u64,
    pub end_ms: u64,
    pub samples: Vec<f32>,
}

/// Speech turn attributed to a specific speaker.
#[derive(Debug, Clone, PartialEq)]
pub struct LabeledTurn {
    pub channel: AudioChannel,
    pub start_ms: u64,
    pub end_ms: u64,
    pub speaker_id: Option<String>,
    pub speaker_label: String,
    pub is_self: bool,
    pub samples: Vec<f32>,
}

/// Configuration for VAD turn segmentation and speaker clustering.
#[derive(Debug, Clone, Copy)]
pub struct DiarizationConfig {
    pub frame_ms: u64,
    pub rms_threshold: f32,
    pub min_turn_ms: u64,
    pub merge_gap_ms: u64,
    /// Minimum cosine similarity required to assign a turn to an existing speaker profile.
    pub similarity_threshold: f32,
    /// Label assigned to local microphone turns.
    pub self_label: &'static str,
}

impl Default for DiarizationConfig {
    fn default() -> Self {
        Self {
            frame_ms: 25,
            rms_threshold: 0.015,
            min_turn_ms: 300,
            merge_gap_ms: 350,
            similarity_threshold: 0.85,
            self_label: "You",
        }
    }
}

/// Pluggable speaker-embedding extractor.
///
/// Production deployments can implement this trait with an ONNX/WeSpeaker model via `ort`;
/// [`AcousticEmbedder`] provides a deterministic offline fallback.
pub trait SpeakerEmbedder: Send + Sync {
    fn name(&self) -> &str;
    fn dimension(&self) -> usize;
    fn embed(&self, samples: &[f32], sample_rate: u32) -> Result<Vec<f32>>;
}

/// Deterministic offline spectral/ZCR feature embedder (Goertzel log-filterbank + statistics).
///
/// Extracts a 36-dimensional L2-normalized vector capturing the speaker's spectral envelope
/// (16 log-spaced bands from 100 Hz to 3.8 kHz: mean + std), zero-crossing rate (mean + std),
/// and spectral centroid/bandwidth proxies.
#[derive(Debug, Clone, Copy)]
pub struct AcousticEmbedder {
    band_freqs: [f32; 16],
}

impl Default for AcousticEmbedder {
    fn default() -> Self {
        Self::new()
    }
}

impl AcousticEmbedder {
    pub const DIM: usize = 36;

    pub fn new() -> Self {
        let mut band_freqs = [0.0f32; 16];
        let f_min = 100.0f32;
        let f_max = 3800.0f32;
        let ratio = (f_max / f_min).powf(1.0 / 15.0);
        for (i, slot) in band_freqs.iter_mut().enumerate() {
            *slot = f_min * ratio.powi(i as i32);
        }
        Self { band_freqs }
    }
}

impl SpeakerEmbedder for AcousticEmbedder {
    fn name(&self) -> &str {
        "acoustic-goertzel-v1"
    }

    fn dimension(&self) -> usize {
        Self::DIM
    }

    fn embed(&self, samples: &[f32], sample_rate: u32) -> Result<Vec<f32>> {
        if samples.is_empty() || sample_rate == 0 {
            return Ok(vec![0.0; Self::DIM]);
        }

        let frame_len = ((sample_rate as usize) * 25 / 1_000)
            .max(64)
            .min(samples.len());
        let hop_len = ((sample_rate as usize) * 10 / 1_000).max(32);

        let window: Vec<f32> = (0..frame_len)
            .map(|n| {
                if frame_len == 1 {
                    1.0
                } else {
                    0.54 - 0.46 * (2.0 * PI * (n as f32) / ((frame_len - 1) as f32)).cos()
                }
            })
            .collect();

        let coeffs: Vec<f32> = self
            .band_freqs
            .iter()
            .map(|&f| {
                let k = (f / sample_rate as f32) * frame_len as f32;
                let omega = 2.0 * PI * k / frame_len as f32;
                2.0 * omega.cos()
            })
            .collect();

        let mut band_sum = [0.0f32; 16];
        let mut band_sq = [0.0f32; 16];
        let mut zcr_sum = 0.0f32;
        let mut zcr_sq = 0.0f32;
        let mut centroid_sum = 0.0f32;
        let mut spread_sum = 0.0f32;
        let mut frames = 0u32;

        let mut pos = 0usize;
        while pos + frame_len <= samples.len() {
            let slice = &samples[pos..pos + frame_len];
            let rms = compute_rms(slice);
            if rms < 1e-4 {
                pos += hop_len;
                continue;
            }

            // Normalize frame amplitude so volume differences don't skew speaker similarity.
            let inv_rms = 1.0 / rms;
            let mut zc = 0u32;
            for i in 1..frame_len {
                if (slice[i] >= 0.0) != (slice[i - 1] >= 0.0) {
                    zc += 1;
                }
            }
            let zcr = zc as f32 / (frame_len - 1) as f32;
            zcr_sum += zcr;
            zcr_sq += zcr * zcr;

            let mut energies = [0.0f32; 16];
            let mut total_e = 1e-9f32;
            for (b, &coeff) in coeffs.iter().enumerate() {
                let mut s1 = 0.0f32;
                let mut s2 = 0.0f32;
                for i in 0..frame_len {
                    let x = slice[i] * inv_rms * window[i];
                    let s0 = x + coeff * s1 - s2;
                    s2 = s1;
                    s1 = s0;
                }
                let power = (s1 * s1 + s2 * s2 - coeff * s1 * s2).max(0.0) / (frame_len as f32);
                energies[b] = power;
                total_e += power;
            }

            let mut c_num = 0.0f32;
            for (b, &e) in energies.iter().enumerate() {
                let log_e = (e / total_e + 1e-6).ln();
                band_sum[b] += log_e;
                band_sq[b] += log_e * log_e;
                c_num += (b as f32 / 15.0) * e;
            }
            let centroid = c_num / total_e;
            let mut sp_num = 0.0f32;
            for (b, &e) in energies.iter().enumerate() {
                let d = (b as f32 / 15.0) - centroid;
                sp_num += d * d * e;
            }
            centroid_sum += centroid;
            spread_sum += (sp_num / total_e).sqrt();

            frames += 1;
            pos += hop_len;
        }

        if frames == 0 {
            return Ok(vec![0.0; Self::DIM]);
        }

        let n = frames as f32;
        let mut feat = Vec::with_capacity(Self::DIM);
        for &sum in &band_sum {
            feat.push(sum / n);
        }
        for b in 0..16 {
            let mean = band_sum[b] / n;
            let var = (band_sq[b] / n - mean * mean).max(0.0);
            feat.push(var.sqrt());
        }
        let zcr_mean = zcr_sum / n;
        let zcr_std = (zcr_sq / n - zcr_mean * zcr_mean).max(0.0).sqrt();
        feat.push(zcr_mean * 10.0);
        feat.push(zcr_std * 10.0);
        feat.push((centroid_sum / n) * 5.0);
        feat.push((spread_sum / n) * 5.0);

        l2_normalize(&mut feat);
        Ok(feat)
    }
}

/// Normalize a vector in-place to unit L2 norm (no-op for zero vector).
pub fn l2_normalize(v: &mut [f32]) {
    let norm = v.iter().map(|x| x * x).sum::<f32>().sqrt();
    if norm > 1e-12 {
        for x in v.iter_mut() {
            *x /= norm;
        }
    }
}

/// Compute cosine similarity between two equal-length embeddings.
pub fn cosine_similarity(a: &[f32], b: &[f32]) -> f32 {
    if a.len() != b.len() || a.is_empty() {
        return 0.0;
    }
    let mut dot = 0.0f32;
    let mut na = 0.0f32;
    let mut nb = 0.0f32;
    for (x, y) in a.iter().zip(b.iter()) {
        dot += x * y;
        na += x * x;
        nb += y * y;
    }
    let denom = na.sqrt() * nb.sqrt();
    if denom <= 1e-12 { 0.0 } else { dot / denom }
}

/// Serialize a float32 embedding to little-endian bytes for `speakers.embedding`.
pub fn encode_embedding(emb: &[f32]) -> Vec<u8> {
    let mut out = Vec::with_capacity(emb.len() * 4);
    for &v in emb {
        out.extend_from_slice(&v.to_le_bytes());
    }
    out
}

/// Deserialize a little-endian float32 embedding from `speakers.embedding`.
pub fn decode_embedding(bytes: &[u8]) -> Option<Vec<f32>> {
    if !bytes.len().is_multiple_of(4) || bytes.is_empty() {
        return None;
    }
    let mut out = Vec::with_capacity(bytes.len() / 4);
    for &chunk in bytes.as_chunks::<4>().0 {
        out.push(f32::from_le_bytes(chunk));
    }
    Some(out)
}

fn compute_rms(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        return 0.0;
    }
    let sum_sq: f32 = samples.iter().map(|s| s * s).sum();
    (sum_sq / samples.len() as f32).sqrt()
}

/// Segment mono PCM audio into voiced speech turns using frame RMS energy and gap merging.
pub fn segment_speech_turns(
    channel: AudioChannel,
    samples: &[f32],
    sample_rate: u32,
    cfg: &DiarizationConfig,
) -> Vec<SpeechTurn> {
    if samples.is_empty() || sample_rate == 0 {
        return Vec::new();
    }
    let frame_samples = ((sample_rate as u64 * cfg.frame_ms) / 1_000).max(1) as usize;
    let merge_gap_frames = (cfg.merge_gap_ms / cfg.frame_ms.max(1)) as usize;

    let mut active_ranges: Vec<(usize, usize)> = Vec::new();
    let mut in_speech = false;
    let mut start_frame = 0usize;
    let mut last_voiced_frame = 0usize;

    let total_frames = samples.len().div_ceil(frame_samples);
    for f in 0..total_frames {
        let s = f * frame_samples;
        let e = (s + frame_samples).min(samples.len());
        let voiced = compute_rms(&samples[s..e]) >= cfg.rms_threshold;
        if voiced {
            if !in_speech {
                in_speech = true;
                start_frame = f;
            }
            last_voiced_frame = f;
        } else if in_speech && f - last_voiced_frame > merge_gap_frames {
            active_ranges.push((start_frame, last_voiced_frame + 1));
            in_speech = false;
        }
    }
    if in_speech {
        active_ranges.push((start_frame, last_voiced_frame + 1));
    }

    let mut turns = Vec::new();
    for (sf, ef) in active_ranges {
        let start_sample = sf * frame_samples;
        let end_sample = (ef * frame_samples).min(samples.len());
        let start_ms = (start_sample as u64 * 1_000) / u64::from(sample_rate);
        let end_ms = (end_sample as u64 * 1_000) / u64::from(sample_rate);
        if end_ms.saturating_sub(start_ms) < cfg.min_turn_ms {
            continue;
        }
        turns.push(SpeechTurn {
            channel,
            start_ms,
            end_ms,
            samples: samples[start_sample..end_sample].to_vec(),
        });
    }
    turns
}

/// Speaker diarization pipeline combining energy VAD segmentation and online cosine clustering.
pub struct Diarizer<E: SpeakerEmbedder = AcousticEmbedder> {
    config: DiarizationConfig,
    embedder: E,
}

impl Default for Diarizer<AcousticEmbedder> {
    fn default() -> Self {
        Self::new(DiarizationConfig::default(), AcousticEmbedder::default())
    }
}

impl<E: SpeakerEmbedder> Diarizer<E> {
    pub fn new(config: DiarizationConfig, embedder: E) -> Self {
        Self { config, embedder }
    }

    pub fn config(&self) -> &DiarizationConfig {
        &self.config
    }

    /// Diarize dual-channel audio against existing known speaker profiles.
    ///
    /// - `mic_samples` turns always map to `self_label` (default `"You"`, `is_self = true`).
    /// - `loopback_samples` turns are matched against `known_speakers` using cosine similarity;
    ///   unmatched voices auto-enroll as `"Speaker 1"`, `"Speaker 2"`, etc.
    /// - Returns time-ordered `LabeledTurn`s and the full updated list of `SpeakerProfile`s.
    pub fn diarize(
        &self,
        mic_samples: &[f32],
        loopback_samples: &[f32],
        sample_rate: u32,
        mut known_speakers: Vec<SpeakerProfile>,
    ) -> Result<(Vec<LabeledTurn>, Vec<SpeakerProfile>)> {
        let mut raw_turns =
            segment_speech_turns(AudioChannel::Mic, mic_samples, sample_rate, &self.config);
        raw_turns.extend(segment_speech_turns(
            AudioChannel::Loopback,
            loopback_samples,
            sample_rate,
            &self.config,
        ));
        raw_turns.sort_by_key(|t| (t.start_ms, t.end_ms));

        let mut next_speaker_num = known_speakers.iter().filter(|s| !s.is_self).count() + 1;

        let mut labeled = Vec::with_capacity(raw_turns.len());
        for turn in raw_turns {
            if turn.channel == AudioChannel::Mic {
                let self_profile = known_speakers.iter().find(|s| s.is_self);
                labeled.push(LabeledTurn {
                    channel: turn.channel,
                    start_ms: turn.start_ms,
                    end_ms: turn.end_ms,
                    speaker_id: self_profile.and_then(|s| s.id.map(|id| id.to_string())),
                    speaker_label: self_profile
                        .map(|s| s.label.clone())
                        .unwrap_or_else(|| self.config.self_label.to_string()),
                    is_self: true,
                    samples: turn.samples,
                });
                continue;
            }

            let emb = self.embedder.embed(&turn.samples, sample_rate)?;
            let mut best_idx: Option<usize> = None;
            let mut best_sim = f32::NEG_INFINITY;
            for (idx, profile) in known_speakers.iter().enumerate() {
                if profile.is_self || profile.embedding.is_empty() {
                    continue;
                }
                let sim = cosine_similarity(&emb, &profile.embedding);
                if sim > best_sim {
                    best_sim = sim;
                    best_idx = Some(idx);
                }
            }

            let profile_idx = match best_idx {
                Some(idx) if best_sim >= self.config.similarity_threshold => {
                    // Online centroid update.
                    let profile = &mut known_speakers[idx];
                    let w = profile.sample_count.max(1) as f32;
                    for (c, &e) in profile.embedding.iter_mut().zip(emb.iter()) {
                        *c = (*c * w + e) / (w + 1.0);
                    }
                    l2_normalize(&mut profile.embedding);
                    profile.sample_count = profile.sample_count.saturating_add(1);
                    idx
                }
                _ => {
                    let label = format!("Speaker {next_speaker_num}");
                    next_speaker_num += 1;
                    known_speakers.push(SpeakerProfile {
                        id: None,
                        label,
                        is_self: false,
                        embedding: emb,
                        sample_count: 1,
                    });
                    known_speakers.len() - 1
                }
            };

            let matched = &known_speakers[profile_idx];
            labeled.push(LabeledTurn {
                channel: turn.channel,
                start_ms: turn.start_ms,
                end_ms: turn.end_ms,
                speaker_id: matched.id.map(|id| id.to_string()),
                speaker_label: matched.label.clone(),
                is_self: false,
                samples: turn.samples,
            });
        }

        Ok((labeled, known_speakers))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn synth_voice(freq_hz: f32, dur_ms: u64, sr: u32, amp: f32) -> Vec<f32> {
        let n = (sr as u64 * dur_ms / 1_000) as usize;
        (0..n)
            .map(|i| {
                let t = i as f32 / sr as f32;
                amp * (0.65 * (2.0 * PI * freq_hz * t).sin()
                    + 0.25 * (2.0 * PI * 2.0 * freq_hz * t).sin()
                    + 0.10 * (2.0 * PI * 3.0 * freq_hz * t).sin())
            })
            .collect()
    }

    #[test]
    fn embedding_roundtrip_and_speaker_clustering() {
        let sr = 16_000u32;
        let silence_600ms = vec![0.0f32; (sr * 600 / 1_000) as usize];

        let mut loopback = Vec::new();
        // Turn 1: low voice (~140 Hz)
        loopback.extend(synth_voice(140.0, 900, sr, 0.3));
        loopback.extend(&silence_600ms);
        // Turn 2: high voice (~480 Hz)
        loopback.extend(synth_voice(480.0, 900, sr, 0.3));
        loopback.extend(&silence_600ms);
        // Turn 3: low voice again (~140 Hz, quieter)
        loopback.extend(synth_voice(140.0, 900, sr, 0.18));

        let mut mic = vec![0.0f32; (sr * 1_000 / 1_000) as usize];
        mic.extend(synth_voice(260.0, 800, sr, 0.25));

        let diarizer = Diarizer::default();
        let (turns, speakers) = diarizer
            .diarize(&mic, &loopback, sr, Vec::new())
            .expect("diarize");

        let remote_turns: Vec<&LabeledTurn> = turns.iter().filter(|t| !t.is_self).collect();
        let self_turns: Vec<&LabeledTurn> = turns.iter().filter(|t| t.is_self).collect();

        assert_eq!(self_turns.len(), 1);
        assert_eq!(self_turns[0].speaker_label, "You");
        assert_eq!(remote_turns.len(), 3);
        assert_eq!(remote_turns[0].speaker_label, "Speaker 1");
        assert_eq!(remote_turns[1].speaker_label, "Speaker 2");
        assert_eq!(remote_turns[2].speaker_label, "Speaker 1");
        assert_eq!(speakers.len(), 2);

        let bytes = encode_embedding(&speakers[0].embedding);
        let decoded = decode_embedding(&bytes).expect("decode");
        assert_eq!(decoded, speakers[0].embedding);
    }
}
