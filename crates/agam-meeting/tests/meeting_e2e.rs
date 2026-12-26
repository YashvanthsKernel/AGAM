use std::f32::consts::PI;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use agam_asr::{AsrCaps, AsrOptions, BackendId, SpeechEngine, StreamingSession, Transcript};
use agam_core::{AgamError, Result};
use agam_llm::{
    PolishRequest, PolishResponse, RefineRequest, RefineResponse, Refiner, SummaryRequest,
    SummaryResponse,
};
use agam_meeting::{
    AudioChannel, ChunkedRecorder, Diarizer, MeetingApp, MeetingDetector, ProcessObservation,
    RecorderConfig, finalize_meeting,
};
use agam_store::Store;
use async_trait::async_trait;
use tokio::sync::mpsc;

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

struct MockAsr {
    calls: Arc<Mutex<usize>>,
}

#[async_trait]
impl SpeechEngine for MockAsr {
    fn id(&self) -> BackendId {
        BackendId::from("mock-asr")
    }

    fn capabilities(&self) -> AsrCaps {
        AsrCaps {
            streaming: false,
            local: true,
            gpu_accelerated: false,
            timestamps: true,
            supported_languages: vec!["en".into()],
        }
    }

    async fn is_available(&self) -> bool {
        true
    }

    async fn transcribe(
        &self,
        samples: &[f32],
        sample_rate: u32,
        opts: &AsrOptions,
    ) -> Result<Transcript> {
        let mut guard = self.calls.lock().expect("lock");
        *guard += 1;
        let idx = *guard;
        drop(guard);

        let dur_ms = (samples.len() as u64 * 1_000) / u64::from(sample_rate);
        let text = match idx {
            1 => "Welcome everyone to the Q3 roadmap sync.",
            2 => "Let's finalize the Windows launch date.",
            3 => "I think shipping Friday works great.",
            _ => "Agreed, let's lock Friday and prepare release notes.",
        };
        Ok(Transcript {
            text: text.to_string(),
            language: opts.language.clone(),
            duration_ms: dur_ms,
            latency_ms: 12,
            engine: self.id(),
            segments: Vec::new(),
        })
    }

    async fn start_stream(
        &self,
        _opts: &AsrOptions,
        _partial_tx: mpsc::Sender<String>,
    ) -> Result<Box<dyn StreamingSession>> {
        Err(AgamError::NotSupported("mock streaming".into()))
    }
}

struct MockRefiner {
    seen_transcript: Arc<Mutex<String>>,
}

#[async_trait]
impl Refiner for MockRefiner {
    fn id(&self) -> &str {
        "mock-refiner"
    }

    async fn is_available(&self) -> bool {
        true
    }

    async fn refine(&self, _req: &RefineRequest) -> Result<RefineResponse> {
        Err(AgamError::NotSupported("unused".into()))
    }

    async fn polish(&self, _req: &PolishRequest) -> Result<PolishResponse> {
        Err(AgamError::NotSupported("unused".into()))
    }

    async fn summarize(&self, req: &SummaryRequest) -> Result<SummaryResponse> {
        *self.seen_transcript.lock().expect("lock") = req.transcript.clone();
        Ok(SummaryResponse {
            overview: "Team aligned on the Windows launch timeline.".into(),
            key_points: vec![
                "Reviewed Q3 roadmap milestones.".into(),
                "Decided to ship the Windows launch on Friday.".into(),
            ],
            action_items: vec!["Prepare release notes before Thursday.".into()],
            engine: "mock-refiner".into(),
            latency_ms: 25,
        })
    }
}

#[tokio::test]
async fn end_to_end_meeting_pipeline_with_recovery_and_voiceprint_reuse() {
    let sr = 16_000u32;
    let store = Store::open_in_memory().await.expect("open store");

    // 1. Detect active meeting with cooldown deduplication.
    let mut detector = MeetingDetector::new(Duration::from_secs(300), true);
    let t0 = Instant::now();
    let detected = detector.detect_at(
        &[ProcessObservation {
            process_name: "Zoom.exe".into(),
            window_title: Some("Q3 Roadmap Sync".into()),
            url: None,
            mic_active: true,
        }],
        t0,
    );
    assert_eq!(detected.len(), 1);
    assert_eq!(detected[0].app, MeetingApp::Zoom);
    assert!(
        detector
            .detect_at(
                &[ProcessObservation {
                    process_name: "Zoom.exe".into(),
                    window_title: Some("Q3 Roadmap Sync".into()),
                    url: None,
                    mic_active: true,
                }],
                t0 + Duration::from_secs(10),
            )
            .is_empty()
    );

    // 2. Record dual-stream chunked audio:
    //    - t=0.0s..0.9s  Loopback Speaker 1 (~140 Hz)
    //    - t=1.2s..2.1s  Mic "You" (~260 Hz)
    //    - t=2.4s..3.3s  Loopback Speaker 2 (~480 Hz)
    //    - t=3.9s..4.8s  Loopback Speaker 1 (~140 Hz, quieter)
    let mut loopback = Vec::new();
    loopback.extend(synth_voice(140.0, 900, sr, 0.30)); // 0..900ms
    loopback.extend(vec![0.0; (sr * 1_500 / 1_000) as usize]); // 900..2400ms
    loopback.extend(synth_voice(480.0, 900, sr, 0.30)); // 2400..3300ms
    loopback.extend(vec![0.0; (sr * 600 / 1_000) as usize]); // 3300..3900ms
    loopback.extend(synth_voice(140.0, 900, sr, 0.18)); // 3900..4800ms

    let mut mic = vec![0.0; (sr * 1_200 / 1_000) as usize];
    mic.extend(synth_voice(260.0, 900, sr, 0.25)); // 1200..2100ms
    mic.extend(vec![0.0; (sr * 2_700 / 1_000) as usize]);

    let session_dir = tempfile::tempdir().expect("session dir");
    let rec_cfg = RecorderConfig {
        sample_rate: sr,
        chunk_samples: 8_000, // 0.5s chunks
    };
    let mut rec = ChunkedRecorder::start(
        session_dir.path(),
        "Q3 Roadmap Sync",
        Some(detected[0].app_name.clone()),
        rec_cfg,
    )
    .expect("start recorder");
    rec.push_samples(AudioChannel::Mic, &mic).expect("push mic");
    rec.push_samples(AudioChannel::Loopback, &loopback)
        .expect("push loopback");
    rec.flush_all().expect("flush");
    drop(rec);

    // 3. Simulate crash recovery from session directory.
    let mut recovered = ChunkedRecorder::recover(session_dir.path()).expect("recover");

    let asr = MockAsr {
        calls: Arc::new(Mutex::new(0)),
    };
    let seen_transcript = Arc::new(Mutex::new(String::new()));
    let refiner = MockRefiner {
        seen_transcript: seen_transcript.clone(),
    };
    let diarizer = Diarizer::default();

    let finalized = finalize_meeting(
        &store,
        &mut recovered,
        &diarizer,
        &asr,
        &refiner,
        &AsrOptions {
            language: Some("en".into()),
            ..Default::default()
        },
        5_000,
    )
    .await
    .expect("finalize meeting");

    // Verify speaker attribution order.
    assert_eq!(finalized.segments.len(), 4);
    assert_eq!(finalized.segments[0].speaker_label, "Speaker 1");
    assert_eq!(finalized.segments[1].speaker_label, "You");
    assert!(finalized.segments[1].is_self);
    assert_eq!(finalized.segments[2].speaker_label, "Speaker 2");
    assert_eq!(finalized.segments[3].speaker_label, "Speaker 1");

    // Verify LLM received speaker-attributed transcript.
    let llm_input = seen_transcript.lock().expect("lock").clone();
    assert!(llm_input.contains("[00:00] Speaker 1:"));
    assert!(llm_input.contains("[00:01] You:"));
    assert!(llm_input.contains("[00:02] Speaker 2:"));

    // Verify decisions extracted and Markdown export populated.
    assert_eq!(finalized.summary.decisions.len(), 1);
    assert!(finalized.markdown.contains("# Q3 Roadmap Sync"));
    assert!(finalized.markdown.contains("- **App:** Zoom"));
    assert!(finalized.markdown.contains("Speaker 1"));
    assert!(finalized.markdown.contains("Speaker 2"));
    assert!(finalized.markdown.contains("You"));
    assert!(finalized.markdown.contains("### Decisions"));
    assert!(finalized.markdown.contains("### Action Items"));

    // Verify persistence in Store.
    let stored_meeting = store
        .get_meeting(&finalized.meeting_id)
        .await
        .expect("get meeting")
        .expect("exists");
    assert!(stored_meeting.summary_md.is_some());
    assert!(stored_meeting.ended_at.is_some());

    let stored_segs = store
        .list_meeting_segments(&finalized.meeting_id)
        .await
        .expect("segments");
    assert_eq!(stored_segs.len(), 4);
    assert_eq!(stored_segs[0].speaker_id, stored_segs[3].speaker_id);

    let stored_speakers = store.list_speakers().await.expect("speakers");
    assert_eq!(stored_speakers.len(), 3); // You + Speaker 1 + Speaker 2

    // Rename Speaker 1 to "Alice" and verify a second meeting recognizes Alice's voiceprint!
    let spk1 = stored_speakers
        .iter()
        .find(|s| s.label == "Speaker 1")
        .expect("speaker 1");
    assert!(spk1.embedding.is_some());
    store
        .rename_speaker(spk1.id, "Alice")
        .await
        .expect("rename");

    let session_dir_2 = tempfile::tempdir().expect("session dir 2");
    let mut rec2 = ChunkedRecorder::start(
        session_dir_2.path(),
        "Follow-up",
        Some("Zoom".into()),
        rec_cfg,
    )
    .expect("start rec2");
    rec2.push_samples(AudioChannel::Loopback, &synth_voice(140.0, 900, sr, 0.28))
        .expect("push alice");
    let finalized2 = finalize_meeting(
        &store,
        &mut rec2,
        &diarizer,
        &asr,
        &refiner,
        &AsrOptions {
            language: Some("en".into()),
            ..Default::default()
        },
        5_000,
    )
    .await
    .expect("finalize 2");
    assert_eq!(finalized2.segments.len(), 1);
    assert_eq!(finalized2.segments[0].speaker_label, "Alice");
}
