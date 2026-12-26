use std::collections::BTreeSet;

use chrono::{DateTime, Utc};

use crate::{DiarizedSegment, MeetingSummary};

/// Metadata header passed to [`export_markdown`].
#[derive(Debug, Clone)]
pub struct ExportMetadata {
    pub title: String,
    pub started_at: DateTime<Utc>,
    pub duration_ms: u64,
    pub app_name: Option<String>,
}

/// Format milliseconds as `HH:MM:SS` (when >= 1 hour) or `MM:SS`.
pub fn format_timestamp(ms: u64) -> String {
    let total_secs = ms / 1_000;
    let hours = total_secs / 3_600;
    let mins = (total_secs % 3_600) / 60;
    let secs = total_secs % 60;
    if hours > 0 {
        format!("{hours:02}:{mins:02}:{secs:02}")
    } else {
        format!("{mins:02}:{secs:02}")
    }
}

/// Render a meeting summary section as clean Markdown.
pub fn summary_to_markdown(summary: &MeetingSummary) -> String {
    let mut md = String::new();
    if !summary.overview.trim().is_empty() {
        md.push_str(summary.overview.trim());
        md.push('\n');
    }
    if !summary.key_points.is_empty() {
        md.push_str("\n### Key Points\n\n");
        for pt in &summary.key_points {
            md.push_str(&format!("- {pt}\n"));
        }
    }
    if !summary.decisions.is_empty() {
        md.push_str("\n### Decisions\n\n");
        for d in &summary.decisions {
            md.push_str(&format!("- {d}\n"));
        }
    }
    if !summary.action_items.is_empty() {
        md.push_str("\n### Action Items\n\n");
        for item in &summary.action_items {
            md.push_str(&format!("- [ ] {item}\n"));
        }
    }
    md
}

/// Export a complete meeting note (header, participants, summary, timestamped transcript) to Markdown.
pub fn export_markdown(
    meta: &ExportMetadata,
    segments: &[DiarizedSegment],
    summary: Option<&MeetingSummary>,
) -> String {
    let mut md = String::new();
    md.push_str(&format!("# {}\n\n", meta.title));
    md.push_str(&format!(
        "- **Date:** {}\n",
        meta.started_at.format("%Y-%m-%d %H:%M UTC")
    ));
    md.push_str(&format!(
        "- **Duration:** {}\n",
        format_timestamp(meta.duration_ms)
    ));
    if let Some(ref app) = meta.app_name {
        md.push_str(&format!("- **App:** {app}\n"));
    }

    let participants: BTreeSet<&str> = segments.iter().map(|s| s.speaker_label.as_str()).collect();
    if !participants.is_empty() {
        let joined = participants.into_iter().collect::<Vec<_>>().join(", ");
        md.push_str(&format!("- **Participants:** {joined}\n"));
    }

    if let Some(s) = summary {
        md.push_str("\n## Summary\n\n");
        md.push_str(&summary_to_markdown(s));
    }

    md.push_str("\n## Transcript\n\n");
    for seg in segments {
        md.push_str(&format!(
            "[{}] **{}:** {}\n\n",
            format_timestamp(seg.start_ms),
            seg.speaker_label,
            seg.text
        ));
    }

    md
}
