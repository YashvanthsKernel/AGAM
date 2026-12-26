//! System tray integration using `tray-icon` with event-driven menu dispatch
//! and dirty-checked setters (zero idle polling wakeups / zero redundant Win32 IPC).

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
    ToggleDictation,
    SwitchAsr(String),
    SwitchLlm(String),
    OpenHub,
    TogglePause,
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
    pub active_asr: String,
    pub active_llm: String,
}

impl TrayDirtyState {
    pub fn new(active_asr: &str, active_llm: &str) -> Self {
        Self {
            visual: TrayVisualState::Idle,
            tooltip: "Agam — Idle".to_string(),
            dictating: false,
            paused: false,
            active_asr: active_asr.to_string(),
            active_llm: active_llm.to_string(),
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
}

/// System tray controller owning the OS tray icon and live engine-switch submenus.
///
/// Must be constructed and dropped on the GUI main thread (important on Windows/macOS).
pub struct SystemTray {
    tray: TrayIcon,
    dictate_item: MenuItem,
    pause_item: MenuItem,
    asr_items: Vec<(String, CheckMenuItem)>,
    llm_items: Vec<(String, CheckMenuItem)>,
    id_map: HashMap<MenuId, TrayAction>,
    dirty: TrayDirtyState,
}

impl SystemTray {
    pub fn new(
        asr_backends: &[String],
        active_asr: &str,
        llm_backends: &[String],
        active_llm: &str,
    ) -> Result<Self> {
        let menu = Menu::new();
        let mut id_map = HashMap::new();

        let dictate_item = MenuItem::new("Start Dictation", true, None);
        id_map.insert(dictate_item.id().clone(), TrayAction::ToggleDictation);
        menu.append(&dictate_item)
            .map_err(|e| AgamError::Platform(format!("tray append failed: {e}")))?;

        menu.append(&PredefinedMenuItem::separator())
            .map_err(|e| AgamError::Platform(format!("tray append failed: {e}")))?;

        // ASR engine submenu
        let asr_sub = Submenu::new("Switch ASR Engine", true);
        let mut asr_items = Vec::new();
        for id in asr_backends {
            let checked = id == active_asr;
            let item = CheckMenuItem::new(id, true, checked, None);
            id_map.insert(item.id().clone(), TrayAction::SwitchAsr(id.clone()));
            asr_sub
                .append(&item)
                .map_err(|e| AgamError::Platform(format!("tray asr append failed: {e}")))?;
            asr_items.push((id.clone(), item));
        }
        menu.append(&asr_sub)
            .map_err(|e| AgamError::Platform(format!("tray append failed: {e}")))?;

        // LLM refiner submenu
        let llm_sub = Submenu::new("Switch LLM Refiner", true);
        let mut llm_items = Vec::new();
        for id in llm_backends {
            let checked = id == active_llm;
            let item = CheckMenuItem::new(id, true, checked, None);
            id_map.insert(item.id().clone(), TrayAction::SwitchLlm(id.clone()));
            llm_sub
                .append(&item)
                .map_err(|e| AgamError::Platform(format!("tray llm append failed: {e}")))?;
            llm_items.push((id.clone(), item));
        }
        menu.append(&llm_sub)
            .map_err(|e| AgamError::Platform(format!("tray append failed: {e}")))?;

        menu.append(&PredefinedMenuItem::separator())
            .map_err(|e| AgamError::Platform(format!("tray append failed: {e}")))?;

        let open_hub_item = MenuItem::new("Open Hub", true, None);
        id_map.insert(open_hub_item.id().clone(), TrayAction::OpenHub);
        menu.append(&open_hub_item)
            .map_err(|e| AgamError::Platform(format!("tray append failed: {e}")))?;

        let pause_item = MenuItem::new("Pause Hotkeys", true, None);
        id_map.insert(pause_item.id().clone(), TrayAction::TogglePause);
        menu.append(&pause_item)
            .map_err(|e| AgamError::Platform(format!("tray append failed: {e}")))?;

        menu.append(&PredefinedMenuItem::separator())
            .map_err(|e| AgamError::Platform(format!("tray append failed: {e}")))?;

        let quit_item = MenuItem::new("Quit Agam", true, None);
        id_map.insert(quit_item.id().clone(), TrayAction::Quit);
        menu.append(&quit_item)
            .map_err(|e| AgamError::Platform(format!("tray append failed: {e}")))?;

        let icon = load_tray_icon(TrayVisualState::Idle)?;
        let tray = TrayIconBuilder::new()
            .with_menu(Box::new(menu))
            .with_tooltip("Agam — Idle")
            .with_icon(icon)
            .build()
            .map_err(|e| AgamError::Platform(format!("failed to build system tray: {e}")))?;

        Ok(Self {
            tray,
            dictate_item,
            pause_item,
            asr_items,
            llm_items,
            id_map,
            dirty: TrayDirtyState::new(active_asr, active_llm),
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
        let label = if active {
            "Stop Dictation"
        } else {
            "Start Dictation"
        };
        self.dictate_item.set_text(label);
    }

    pub fn set_paused(&mut self, paused: bool) {
        if !self.dirty.update_paused(paused) {
            return;
        }
        let label = if paused {
            "Resume Hotkeys"
        } else {
            "Pause Hotkeys"
        };
        self.pause_item.set_text(label);
    }

    pub fn set_active_asr(&mut self, active_id: &str) {
        if !self.dirty.update_asr(active_id) {
            return;
        }
        for (id, item) in &self.asr_items {
            item.set_checked(id == active_id);
        }
    }

    pub fn set_active_llm(&mut self, active_id: &str) {
        if !self.dirty.update_llm(active_id) {
            return;
        }
        for (id, item) in &self.llm_items {
            item.set_checked(id == active_id);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dirty_state_skips_redundant_updates() {
        let mut s = TrayDirtyState::new("sherpa-parakeet", "rules");

        // Initial idle state produces no diffs
        assert_eq!(
            s.update_visual(TrayVisualState::Idle, "Agam — Idle"),
            (false, false)
        );
        assert!(!s.update_dictating(false));
        assert!(!s.update_paused(false));
        assert!(!s.update_asr("sherpa-parakeet"));
        assert!(!s.update_llm("rules"));

        // Actual changes fire exactly once
        assert_eq!(
            s.update_visual(TrayVisualState::Listening, "Agam — Listening"),
            (true, true)
        );
        assert_eq!(
            s.update_visual(TrayVisualState::Listening, "Agam — Listening"),
            (false, false)
        );

        assert!(s.update_dictating(true));
        assert!(!s.update_dictating(true));

        assert!(s.update_paused(true));
        assert!(!s.update_paused(true));

        assert!(s.update_asr("whisper-turbo"));
        assert!(!s.update_asr("whisper-turbo"));

        assert!(s.update_llm("ollama"));
        assert!(!s.update_llm("ollama"));
    }
}
