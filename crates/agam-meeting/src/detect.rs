use std::collections::HashMap;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

/// Known video-conferencing and voice-meeting applications.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MeetingApp {
    Zoom,
    MicrosoftTeams,
    GoogleMeet,
    Discord,
    Slack,
    Webex,
    FaceTime,
    Skype,
    GoToMeeting,
    Jitsi,
}

impl MeetingApp {
    pub fn display_name(self) -> &'static str {
        match self {
            Self::Zoom => "Zoom",
            Self::MicrosoftTeams => "Microsoft Teams",
            Self::GoogleMeet => "Google Meet",
            Self::Discord => "Discord",
            Self::Slack => "Slack",
            Self::Webex => "Webex",
            Self::FaceTime => "FaceTime",
            Self::Skype => "Skype",
            Self::GoToMeeting => "GoTo Meeting",
            Self::Jitsi => "Jitsi Meet",
        }
    }
}

/// Snapshot of a candidate foreground or mic-holding process fed into [`MeetingDetector`].
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ProcessObservation {
    pub process_name: String,
    pub window_title: Option<String>,
    pub url: Option<String>,
    pub mic_active: bool,
}

/// Result emitted when an active meeting is detected outside the cooldown window.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DetectedMeeting {
    pub app: MeetingApp,
    pub app_name: String,
    pub process_name: String,
    pub window_title: Option<String>,
}

/// Classify a process name, window title, and optional browser URL into a [`MeetingApp`].
pub fn classify_meeting_app(
    process_name: &str,
    window_title: Option<&str>,
    url: Option<&str>,
) -> Option<MeetingApp> {
    let proc_lower = process_name.to_ascii_lowercase();
    let title_lower = window_title.unwrap_or("").to_ascii_lowercase();
    let url_lower = url.unwrap_or("").to_ascii_lowercase();

    // URL matches (most reliable for browser-hosted meetings).
    if url_lower.contains("meet.google.com") {
        return Some(MeetingApp::GoogleMeet);
    }
    if url_lower.contains("teams.microsoft.com") || url_lower.contains("teams.live.com") {
        return Some(MeetingApp::MicrosoftTeams);
    }
    if url_lower.contains("zoom.us/") || url_lower.contains("app.zoom.us") {
        return Some(MeetingApp::Zoom);
    }
    if url_lower.contains("webex.com") {
        return Some(MeetingApp::Webex);
    }
    if url_lower.contains("meet.jit.si") {
        return Some(MeetingApp::Jitsi);
    }
    if url_lower.contains("app.slack.com") && title_lower.contains("huddle") {
        return Some(MeetingApp::Slack);
    }

    // Native process matches.
    if proc_lower.contains("zoom") || proc_lower.contains("cpthost") {
        return Some(MeetingApp::Zoom);
    }
    if proc_lower.contains("ms-teams")
        || proc_lower.contains("msteams")
        || proc_lower == "teams.exe"
        || proc_lower == "teams"
    {
        return Some(MeetingApp::MicrosoftTeams);
    }
    if proc_lower.contains("discord") {
        return Some(MeetingApp::Discord);
    }
    if proc_lower.contains("slack") {
        return Some(MeetingApp::Slack);
    }
    if proc_lower.contains("webex")
        || proc_lower.contains("ciscowebex")
        || proc_lower.contains("atmgr")
    {
        return Some(MeetingApp::Webex);
    }
    if proc_lower.contains("facetime") {
        return Some(MeetingApp::FaceTime);
    }
    if proc_lower.contains("skype") {
        return Some(MeetingApp::Skype);
    }
    if proc_lower.contains("gotomeeting") || proc_lower.contains("g2m") {
        return Some(MeetingApp::GoToMeeting);
    }

    // Browser window title fallbacks.
    if title_lower.contains("google meet") || title_lower.starts_with("meet - ") {
        return Some(MeetingApp::GoogleMeet);
    }
    if title_lower.contains("microsoft teams") {
        return Some(MeetingApp::MicrosoftTeams);
    }
    if title_lower.contains("zoom meeting") || title_lower.contains("zoom workplace") {
        return Some(MeetingApp::Zoom);
    }
    if title_lower.contains("jitsi meet") {
        return Some(MeetingApp::Jitsi);
    }

    None
}

/// Deduplicated meeting-app detector with per-app prompt cooldown.
pub struct MeetingDetector {
    cooldown: Duration,
    require_mic_active: bool,
    last_notified: HashMap<MeetingApp, Instant>,
}

impl Default for MeetingDetector {
    fn default() -> Self {
        Self::new(Duration::from_secs(15 * 60), true)
    }
}

impl MeetingDetector {
    pub fn new(cooldown: Duration, require_mic_active: bool) -> Self {
        Self {
            cooldown,
            require_mic_active,
            last_notified: HashMap::new(),
        }
    }

    /// Inspect observations using the current monotonic clock.
    pub fn detect(&mut self, observations: &[ProcessObservation]) -> Vec<DetectedMeeting> {
        self.detect_at(observations, Instant::now())
    }

    /// Inspect observations at an explicit `Instant` (deterministic for tests).
    pub fn detect_at(
        &mut self,
        observations: &[ProcessObservation],
        now: Instant,
    ) -> Vec<DetectedMeeting> {
        let mut detected = Vec::new();
        for obs in observations {
            if self.require_mic_active && !obs.mic_active {
                continue;
            }
            let Some(app) = classify_meeting_app(
                &obs.process_name,
                obs.window_title.as_deref(),
                obs.url.as_deref(),
            ) else {
                continue;
            };
            if let Some(prev) = self.last_notified.get(&app)
                && now.duration_since(*prev) < self.cooldown
            {
                continue;
            }
            self.last_notified.insert(app, now);
            detected.push(DetectedMeeting {
                app,
                app_name: app.display_name().to_string(),
                process_name: obs.process_name.clone(),
                window_title: obs.window_title.clone(),
            });
        }
        detected
    }

    /// Clear cooldown state (e.g., when a meeting ends or user resets detection).
    pub fn reset(&mut self) {
        self.last_notified.clear();
    }

    /// Reset cooldown for a single app.
    pub fn reset_app(&mut self, app: MeetingApp) {
        self.last_notified.remove(&app);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_native_and_browser_meeting_apps() {
        assert_eq!(
            classify_meeting_app("Zoom.exe", Some("Zoom Meeting"), None),
            Some(MeetingApp::Zoom)
        );
        assert_eq!(
            classify_meeting_app("ms-teams.exe", Some("Daily Standup"), None),
            Some(MeetingApp::MicrosoftTeams)
        );
        assert_eq!(
            classify_meeting_app(
                "chrome.exe",
                Some("Meet - abc-defg-hij"),
                Some("https://meet.google.com/abc-defg-hij")
            ),
            Some(MeetingApp::GoogleMeet)
        );
        assert_eq!(
            classify_meeting_app("Discord.exe", Some("#voice-lounge"), None),
            Some(MeetingApp::Discord)
        );
        assert_eq!(
            classify_meeting_app("slack.exe", Some("Huddle"), None),
            Some(MeetingApp::Slack)
        );
        assert_eq!(
            classify_meeting_app("webex.exe", None, None),
            Some(MeetingApp::Webex)
        );
        assert_eq!(
            classify_meeting_app("Code.exe", Some("main.rs"), None),
            None
        );
    }

    #[test]
    fn cooldown_deduplicates_repeated_prompts() {
        let mut det = MeetingDetector::new(Duration::from_secs(60), true);
        let t0 = Instant::now();
        let obs = vec![ProcessObservation {
            process_name: "Zoom.exe".into(),
            window_title: Some("Sprint Review".into()),
            url: None,
            mic_active: true,
        }];

        let first = det.detect_at(&obs, t0);
        assert_eq!(first.len(), 1);
        assert_eq!(first[0].app, MeetingApp::Zoom);

        // Within cooldown: suppressed.
        let second = det.detect_at(&obs, t0 + Duration::from_secs(30));
        assert!(second.is_empty());

        // Past cooldown: fires again.
        let third = det.detect_at(&obs, t0 + Duration::from_secs(61));
        assert_eq!(third.len(), 1);

        // Mic inactive: suppressed.
        let muted = vec![ProcessObservation {
            mic_active: false,
            ..obs[0].clone()
        }];
        let fourth = det.detect_at(&muted, t0 + Duration::from_secs(200));
        assert!(fourth.is_empty());
    }
}
