//! System tray integration using `tray-icon`, built on the main thread and polled via timer.

use std::collections::HashMap;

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

/// System tray controller owning the OS tray icon and live engine-switch submenus.
///
/// Must be constructed and dropped on the GUI main thread (important on Windows/macOS).
pub struct SystemTray {
    tray: TrayIcon,
    dictate_item: MenuItem,
    pause_item: MenuItem,
    open_hub_id: MenuId,
    quit_id: MenuId,
    asr_items: Vec<(String, CheckMenuItem)>,
    llm_items: Vec<(String, CheckMenuItem)>,
    id_map: HashMap<MenuId, TrayAction>,
    current_visual: TrayVisualState,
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
        let open_hub_id = open_hub_item.id().clone();
        id_map.insert(open_hub_id.clone(), TrayAction::OpenHub);
        menu.append(&open_hub_item)
            .map_err(|e| AgamError::Platform(format!("tray append failed: {e}")))?;

        let pause_item = MenuItem::new("Pause Hotkeys", true, None);
        id_map.insert(pause_item.id().clone(), TrayAction::TogglePause);
        menu.append(&pause_item)
            .map_err(|e| AgamError::Platform(format!("tray append failed: {e}")))?;

        menu.append(&PredefinedMenuItem::separator())
            .map_err(|e| AgamError::Platform(format!("tray append failed: {e}")))?;

        let quit_item = MenuItem::new("Quit Agam", true, None);
        let quit_id = quit_item.id().clone();
        id_map.insert(quit_id.clone(), TrayAction::Quit);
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
            open_hub_id,
            quit_id,
            asr_items,
            llm_items,
            id_map,
            current_visual: TrayVisualState::Idle,
        })
    }

    /// Non-blocking poll for menu actions (call from a 50 ms `slint::Timer`).
    pub fn poll_action(&self) -> Option<TrayAction> {
        let ev = MenuEvent::receiver().try_recv().ok()?;
        if ev.id == self.open_hub_id {
            return Some(TrayAction::OpenHub);
        }
        if ev.id == self.quit_id {
            return Some(TrayAction::Quit);
        }
        self.id_map.get(&ev.id).cloned()
    }

    pub fn set_visual_state(&mut self, state: TrayVisualState, tooltip: &str) {
        let _ = self.tray.set_tooltip(Some(tooltip));
        if state != self.current_visual {
            if let Ok(icon) = load_tray_icon(state) {
                let _ = self.tray.set_icon(Some(icon));
            }
            self.current_visual = state;
        }
    }

    pub fn set_dictating(&self, active: bool) {
        let label = if active {
            "Stop Dictation"
        } else {
            "Start Dictation"
        };
        self.dictate_item.set_text(label);
    }

    pub fn set_paused(&self, paused: bool) {
        let label = if paused {
            "Resume Hotkeys"
        } else {
            "Pause Hotkeys"
        };
        self.pause_item.set_text(label);
    }

    pub fn set_active_asr(&self, active_id: &str) {
        for (id, item) in &self.asr_items {
            item.set_checked(id == active_id);
        }
    }

    pub fn set_active_llm(&self, active_id: &str) {
        for (id, item) in &self.llm_items {
            item.set_checked(id == active_id);
        }
    }
}
