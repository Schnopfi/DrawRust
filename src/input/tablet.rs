use std::sync::Arc;

use octotablet::builder::Builder;
use octotablet::events::{Event, ToolEvent};
use octotablet::tool::{ButtonID, Type as ToolType};
use octotablet::Manager;
use winit::window::Window;

/// Linux evdev button codes emitted by Wayland `zwp_tablet_v2`.
const EVDEV_BTN_STYLUS: u32 = 0x14b; // 331 - lower side button (Pan)
const EVDEV_BTN_STYLUS2: u32 = 0x14c; // 332 - upper side button (Eraser)

#[derive(Debug, Clone, Copy)]
pub enum StylusAction {
    Enter { pos: [f32; 2] },
    Move { pos: [f32; 2], pressure: f32 },
    Down { pos: [f32; 2], pressure: f32 },
    Up,
    ButtonChanged,
    Out,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SideButtonRole {
    Pan,
    Erase,
}

pub struct TabletState {
    manager: Option<Manager>,
    pub connected: bool,
    pub in_proximity: bool,
    pub pen_down: bool,
    pub position: Option<[f32; 2]>,
    pub pressure: f32,
    pub side_btn_pan: bool,
    pub side_btn_erase: bool,
    pub hardware_eraser: bool,
    fallback_pan_button: Option<ButtonID>,
    fallback_erase_button: Option<ButtonID>,
    pressed_pan_buttons: Vec<ButtonID>,
    pressed_erase_buttons: Vec<ButtonID>,
}

impl TabletState {
    pub fn new(window: &Arc<Window>) -> Self {
        let manager = match Builder::new()
            .emulate_tool_from_mouse(false)
            .build_shared(window)
        {
            Ok(mgr) => {
                eprintln!("[drawrust] octotablet initialized successfully");
                Some(mgr)
            }
            Err(err) => {
                eprintln!("[drawrust] octotablet unavailable ({err}); using mouse fallback only");
                None
            }
        };

        let connected = manager.is_some();
        Self {
            manager,
            connected,
            in_proximity: false,
            pen_down: false,
            position: None,
            pressure: 0.0,
            side_btn_pan: false,
            side_btn_erase: false,
            hardware_eraser: false,
            fallback_pan_button: None,
            fallback_erase_button: None,
            pressed_pan_buttons: Vec::new(),
            pressed_erase_buttons: Vec::new(),
        }
    }

    pub fn pump(&mut self) -> Vec<StylusAction> {
        let Some(manager) = self.manager.as_mut() else {
            return Vec::new();
        };

        let events = match manager.pump() {
            Ok(iter) => iter,
            Err(err) => {
                eprintln!("[drawrust] tablet pump error: {err:?}");
                return Vec::new();
            }
        };

        let mut actions = Vec::new();
        enum OwnedToolEvent {
            In,
            Pose {
                pos: [f32; 2],
                pressure: Option<f32>,
            },
            Down,
            Up,
            Button {
                button_id: ButtonID,
                pressed: bool,
            },
            Out,
        }

        // Collect owned events first so the mutable borrow of `self.manager` ends immediately.
        let collected: Vec<(bool, OwnedToolEvent)> = events
            .into_iter()
            .filter_map(|event| match event {
                Event::Tool { tool, event } => {
                    let is_hw_eraser = matches!(tool.tool_type, Some(ToolType::Eraser));
                    let owned = match event {
                        ToolEvent::In { .. } => OwnedToolEvent::In,
                        ToolEvent::Pose(pose) => OwnedToolEvent::Pose {
                            pos: pose.position,
                            pressure: pose.pressure.get(),
                        },
                        ToolEvent::Down => OwnedToolEvent::Down,
                        ToolEvent::Up => OwnedToolEvent::Up,
                        ToolEvent::Button { button_id, pressed } => {
                            OwnedToolEvent::Button { button_id, pressed }
                        }
                        ToolEvent::Out | ToolEvent::Removed => OwnedToolEvent::Out,
                        ToolEvent::Added | ToolEvent::Frame(_) => return None,
                    };
                    Some((is_hw_eraser, owned))
                }
                _ => None,
            })
            .collect();

        for (is_hw_eraser, event) in collected {
            match event {
                OwnedToolEvent::In => {
                    self.in_proximity = true;
                    self.hardware_eraser = is_hw_eraser;
                    if let Some(pos) = self.position {
                        actions.push(StylusAction::Enter { pos });
                    }
                }
                OwnedToolEvent::Pose { pos, pressure } => {
                    let was_in_proximity = self.in_proximity;
                    self.in_proximity = true;
                    self.hardware_eraser = is_hw_eraser;
                    let pressure = pressure.unwrap_or(if self.pen_down { 1.0 } else { 0.0 });
                    self.position = Some(pos);
                    self.pressure = pressure;
                    if !was_in_proximity {
                        actions.push(StylusAction::Enter { pos });
                    }
                    actions.push(StylusAction::Move { pos, pressure });
                }
                OwnedToolEvent::Down => {
                    self.in_proximity = true;
                    self.hardware_eraser = is_hw_eraser;
                    self.pen_down = true;
                    let pos = self.position.unwrap_or([0.0, 0.0]);
                    let pressure = if self.pressure > 0.0 {
                        self.pressure
                    } else {
                        1.0
                    };
                    actions.push(StylusAction::Down { pos, pressure });
                }
                OwnedToolEvent::Up => {
                    if self.pen_down {
                        self.pen_down = false;
                        self.pressure = 0.0;
                        actions.push(StylusAction::Up);
                    }
                }
                OwnedToolEvent::Button { button_id, pressed } => {
                    let numeric_id = format!("{button_id:?}").parse::<u32>().ok();

                    let role = self.classify_button(button_id, numeric_id);
                    if let Some(role) = role {
                        let list = match role {
                            SideButtonRole::Pan => &mut self.pressed_pan_buttons,
                            SideButtonRole::Erase => &mut self.pressed_erase_buttons,
                        };
                        if pressed {
                            if !list.contains(&button_id) {
                                list.push(button_id);
                            }
                        } else {
                            list.retain(|&b| b != button_id);
                        }
                        self.side_btn_pan = !self.pressed_pan_buttons.is_empty();
                        self.side_btn_erase = !self.pressed_erase_buttons.is_empty();
                        actions.push(StylusAction::ButtonChanged);
                    }
                }
                OwnedToolEvent::Out => {
                    if self.pen_down {
                        self.pen_down = false;
                        actions.push(StylusAction::Up);
                    }
                    self.in_proximity = false;
                    self.pressure = 0.0;
                    self.hardware_eraser = false;
                    self.pressed_pan_buttons.clear();
                    self.pressed_erase_buttons.clear();
                    self.side_btn_pan = false;
                    self.side_btn_erase = false;
                    actions.push(StylusAction::Out);
                }
            }
        }

        actions
    }

    fn classify_button(
        &mut self,
        button_id: ButtonID,
        numeric_id: Option<u32>,
    ) -> Option<SideButtonRole> {
        match numeric_id {
            Some(EVDEV_BTN_STYLUS) => Some(SideButtonRole::Pan),
            Some(EVDEV_BTN_STYLUS2) => Some(SideButtonRole::Erase),
            _ => {
                // Dynamic fallback for non-evdev backends (e.g., Windows Ink).
                if self.fallback_pan_button == Some(button_id) {
                    Some(SideButtonRole::Pan)
                } else if self.fallback_erase_button == Some(button_id) {
                    Some(SideButtonRole::Erase)
                } else if self.fallback_pan_button.is_none() {
                    self.fallback_pan_button = Some(button_id);
                    Some(SideButtonRole::Pan)
                } else if self.fallback_erase_button.is_none() {
                    self.fallback_erase_button = Some(button_id);
                    Some(SideButtonRole::Erase)
                } else {
                    None
                }
            }
        }
    }
}
