//! System tray integration using `tray-icon` with event-driven menu dispatch
//! and dirty-checked setters (zero idle polling wakeups / zero redundant Win32 IPC).
//!
//! Menu layout (DESIGN_DIRECTION.md):
//! Open Agam · Start dictation (<shortcut>) · Model: <name> ▸ · Pause/Resume Agam ·
//! Microphone ▸ · Settings · Quit

use std::collections::HashMap;
use std::sync::Arc;

use agam_core::{AgamError, Result};
use tray_icon::menu::{
    CheckMenuItem, Menu, MenuEvent, MenuId, MenuItem, PredefinedMenuItem, Submenu,
};
use tray_icon::{TrayIcon, TrayIconBuilder};

use crate::icons::{TrayVisualState, load_tray_icon};

/// Action emitted when the user selects a system tray menu item.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TrayAction {
    OpenHub,
    ToggleDictation,
    SwitchAsr(String),
    SwitchLlm(String),
    SelectMic(String),
    TogglePause,
    OpenSettings,
    Quit,
}

/// Tracks the last pushed tray presentation state so repeated identical updates
/// never emit redundant Win32 shell/menu IPC calls.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrayDirtyState {
    pub visual: TrayVisualState,
    pub tooltip: String,
    pub dictating: bool,
    pub paused: bool,
    pub shortcut_label: String,
    pub active_asr: String,
    pub active_llm: String,
    pub active_mic: String,
}

impl TrayDirtyState {
    pub fn new(active_asr: &str, active_llm: &str, active_mic: &str, shortcut_label: &str) -> Self {
        Self {
            visual: TrayVisualState::Idle,
            tooltip: "Agam — Ready".to_string(),
            dictating: false,
            paused: false,
            shortcut_label: shortcut_label.to_string(),
            active_asr: active_asr.to_string(),
            active_llm: active_llm.to_string(),
            active_mic: active_mic.to_string(),
        }
    }

    pub fn update_visual(&mut self, visual: TrayVisualState, tooltip: &str) -> (bool, bool) {
        let icon_changed = self.visual != visual;
        let tip_changed = self.tooltip != tooltip;
        if icon_changed {
            self.visual = visual;
        }
        if tip_changed {
            self.tooltip = tooltip.to_string();
        }
        (icon_changed, tip_changed)
    }

    pub fn update_dictating(&mut self, active: bool) -> bool {
        if self.dictating == active {
            return false;
        }
        self.dictating = active;
        true
    }

    pub fn update_paused(&mut self, paused: bool) -> bool {
        if self.paused == paused {
            return false;
        }
        self.paused = paused;
        true
    }

    pub fn update_shortcut(&mut self, label: &str) -> bool {
        if self.shortcut_label == label {
            return false;
        }
        self.shortcut_label = label.to_string();
        true
    }

    pub fn update_asr(&mut self, id: &str) -> bool {
        if self.active_asr == id {
            return false;
        }
        self.active_asr = id.to_string();
        true
    }

    pub fn update_llm(&mut self, id: &str) -> bool {
        if self.active_llm == id {
            return false;
        }
        self.active_llm = id.to_string();
        true
    }

    pub fn update_mic(&mut self, name: &str) -> bool {
        if self.active_mic == name {
            return false;
        }
        self.active_mic = name.to_string();
        true
    }
}

fn format_dictate_label(active: bool, shortcut: &str) -> String {
    if active {
        "Stop dictation".to_string()
    } else if shortcut.is_empty() {
        "Start dictation".to_string()
    } else {
        format!("Start dictation ({shortcut})")
    }
}

fn format_model_menu_label(active_asr: &str) -> String {
    if active_asr.is_empty() {
        "Model: Not selected".to_string()
    } else {
        format!("Model: {active_asr}")
    }
}

/// System tray controller owning the OS tray icon and live model/microphone submenus.
///
/// Must be constructed and dropped on the GUI main thread (important on Windows/macOS).
pub struct SystemTray {
    tray: TrayIcon,
    dictate_item: MenuItem,
    model_submenu: Submenu,
    pause_item: MenuItem,
    asr_items: Vec<(String, CheckMenuItem)>,
    mic_items: Vec<(String, CheckMenuItem)>,
    id_map: HashMap<MenuId, TrayAction>,
    dirty: TrayDirtyState,
}

impl SystemTray {
    pub fn new(
        asr_backends: &[String],
        active_asr: &str,
        _llm_backends: &[String],
        active_llm: &str,
        mic_devices: &[String],
        active_mic: &str,
        shortcut_label: &str,
    ) -> Result<Self> {
        let menu = Menu::new();
        let mut id_map = HashMap::new();

        // 1. Open Agam
        let open_hub_item = MenuItem::new("Open Agam", true, None);
        id_map.insert(open_hub_item.id().clone(), TrayAction::OpenHub);
        menu.append(&open_hub_item)
            .map_err(|e| AgamError::Platform(format!("tray append failed: {e}")))?;

        // 2. Start dictation (<real shortcut>)
        let dictate_item = MenuItem::new(format_dictate_label(false, shortcut_label), true, None);
        id_map.insert(dictate_item.id().clone(), TrayAction::ToggleDictation);
        menu.append(&dictate_item)
            .map_err(|e| AgamError::Platform(format!("tray append failed: {e}")))?;

        menu.append(&PredefinedMenuItem::separator())
            .map_err(|e| AgamError::Platform(format!("tray append failed: {e}")))?;

        // 3. Model: <name> ▸
        let model_submenu = Submenu::new(format_model_menu_label(active_asr), true);
        let mut asr_items = Vec::new();
        for id in asr_backends {
            let checked = id == active_asr;
            let item = CheckMenuItem::new(id, true, checked, None);
            id_map.insert(item.id().clone(), TrayAction::SwitchAsr(id.clone()));
            model_submenu
                .append(&item)
                .map_err(|e| AgamError::Platform(format!("tray model append failed: {e}")))?;
            asr_items.push((id.clone(), item));
        }
        menu.append(&model_submenu)
            .map_err(|e| AgamError::Platform(format!("tray append failed: {e}")))?;

        // 4. Pause / Resume Agam
        let pause_item = MenuItem::new("Pause Agam", true, None);
        id_map.insert(pause_item.id().clone(), TrayAction::TogglePause);
        menu.append(&pause_item)
            .map_err(|e| AgamError::Platform(format!("tray append failed: {e}")))?;

        // 5. Microphone ▸
        let mic_sub = Submenu::new("Microphone", true);
        let mut mic_items = Vec::new();
        let effective_mics: Vec<String> = if mic_devices.is_empty() {
            vec!["System Default".to_string()]
        } else {
            mic_devices.to_vec()
        };
        for dev in &effective_mics {
            let checked = dev == active_mic || (active_mic.is_empty() && dev == "System Default");
            let item = CheckMenuItem::new(dev, true, checked, None);
            id_map.insert(item.id().clone(), TrayAction::SelectMic(dev.clone()));
            mic_sub
                .append(&item)
                .map_err(|e| AgamError::Platform(format!("tray mic append failed: {e}")))?;
            mic_items.push((dev.clone(), item));
        }
        menu.append(&mic_sub)
            .map_err(|e| AgamError::Platform(format!("tray append failed: {e}")))?;

        menu.append(&PredefinedMenuItem::separator())
            .map_err(|e| AgamError::Platform(format!("tray append failed: {e}")))?;

        // 6. Settings
        let settings_item = MenuItem::new("Settings", true, None);
        id_map.insert(settings_item.id().clone(), TrayAction::OpenSettings);
        menu.append(&settings_item)
            .map_err(|e| AgamError::Platform(format!("tray append failed: {e}")))?;

        // 7. Quit
        let quit_item = MenuItem::new("Quit", true, None);
        id_map.insert(quit_item.id().clone(), TrayAction::Quit);
        menu.append(&quit_item)
            .map_err(|e| AgamError::Platform(format!("tray append failed: {e}")))?;

        let icon = load_tray_icon(TrayVisualState::Idle)?;
        let tray = TrayIconBuilder::new()
            .with_menu(Box::new(menu))
            .with_tooltip("Agam — Ready")
            .with_icon(icon)
            .build()
            .map_err(|e| AgamError::Platform(format!("failed to build system tray: {e}")))?;

        Ok(Self {
            tray,
            dictate_item,
            model_submenu,
            pause_item,
            asr_items,
            mic_items,
            id_map,
            dirty: TrayDirtyState::new(active_asr, active_llm, active_mic, shortcut_label),
        })
    }

    /// Install a push-based `MenuEvent` handler so tray clicks wake the UI event loop
    /// on demand with zero idle polling.
    pub fn install_event_handler<F>(&self, on_action: F)
    where
        F: Fn(TrayAction) + Send + Sync + 'static,
    {
        let map = self.id_map.clone();
        MenuEvent::set_event_handler(Some(Arc::new(move |ev: MenuEvent| {
            if let Some(action) = map.get(&ev.id).cloned() {
                on_action(action);
            }
        })));
    }

    pub fn set_visual_state(&mut self, state: TrayVisualState, tooltip: &str) {
        let (icon_changed, tip_changed) = self.dirty.update_visual(state, tooltip);
        if tip_changed {
            let _ = self.tray.set_tooltip(Some(tooltip));
        }
        if icon_changed && let Ok(icon) = load_tray_icon(state) {
            let _ = self.tray.set_icon(Some(icon));
        }
    }

    pub fn set_dictating(&mut self, active: bool) {
        if !self.dirty.update_dictating(active) {
            return;
        }
        self.dictate_item
            .set_text(format_dictate_label(active, &self.dirty.shortcut_label));
    }

    pub fn set_shortcut_label(&mut self, shortcut: &str) {
        if !self.dirty.update_shortcut(shortcut) {
            return;
        }
        self.dictate_item
            .set_text(format_dictate_label(self.dirty.dictating, shortcut));
    }

    pub fn set_paused(&mut self, paused: bool) {
        if !self.dirty.update_paused(paused) {
            return;
        }
        let label = if paused { "Resume Agam" } else { "Pause Agam" };
        self.pause_item.set_text(label);
    }

    pub fn set_active_asr(&mut self, active_id: &str) {
        if !self.dirty.update_asr(active_id) {
            return;
        }
        self.model_submenu
            .set_text(format_model_menu_label(active_id));
        for (id, item) in &self.asr_items {
            item.set_checked(id == active_id);
        }
    }

    pub fn set_active_llm(&mut self, active_id: &str) {
        let _ = self.dirty.update_llm(active_id);
    }

    pub fn set_active_mic(&mut self, mic_name: &str) {
        if !self.dirty.update_mic(mic_name) {
            return;
        }
        for (dev, item) in &self.mic_items {
            item.set_checked(dev == mic_name);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dirty_state_skips_redundant_updates() {
        let mut s = TrayDirtyState::new("tinyasr-en", "rules", "System Default", "Ctrl + Win");

        assert_eq!(
            s.update_visual(TrayVisualState::Idle, "Agam — Ready"),
            (false, false)
        );
        assert!(!s.update_dictating(false));
        assert!(!s.update_paused(false));
        assert!(!s.update_asr("tinyasr-en"));
        assert!(!s.update_llm("rules"));
        assert!(!s.update_mic("System Default"));
        assert!(!s.update_shortcut("Ctrl + Win"));

        assert_eq!(
            s.update_visual(TrayVisualState::Listening, "Agam — Listening"),
            (true, true)
        );
        assert_eq!(
            s.update_visual(TrayVisualState::Listening, "Agam — Listening"),
            (false, false)
        );

        assert_eq!(
            s.update_visual(TrayVisualState::Paused, "Agam — Paused"),
            (true, true)
        );

        assert!(s.update_dictating(true));
        assert!(!s.update_dictating(true));

        assert!(s.update_paused(true));
        assert!(!s.update_paused(true));

        assert!(s.update_asr("tinyasr-ta"));
        assert!(!s.update_asr("tinyasr-ta"));

        assert!(s.update_mic("USB Microphone"));
        assert!(!s.update_mic("USB Microphone"));

        assert!(s.update_shortcut("Caps Lock"));
        assert!(!s.update_shortcut("Caps Lock"));
    }

    #[test]
    fn labels_match_design_direction() {
        assert_eq!(
            format_dictate_label(false, "Ctrl + Win"),
            "Start dictation (Ctrl + Win)"
        );
        assert_eq!(format_dictate_label(true, "Ctrl + Win"), "Stop dictation");
        assert_eq!(format_model_menu_label("tinyasr-en"), "Model: tinyasr-en");
    }
}
