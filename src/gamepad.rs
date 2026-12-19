//! Cross-platform zero-dependency gamepad support for Sinistar.
//!
//! - On Linux: reads `/dev/input/js0..js7` directly via non-blocking `js_event` packets
//!   (no `libudev-dev` or extra system libraries required!) with automatic hotplug/reconnect.
//! - Automatically distinguishes 10-button retro USB pads (e.g. Retro-Bit / SNES / DragonRise
//!   2-axis 10-button pads) from modern dual-stick Xbox/PlayStation/Switch Pro controllers.

#![allow(dead_code)]

#[derive(Clone, Copy, Default)]
pub struct GamepadSnapshot {
    pub connected: bool,
    /// Analog or D-pad X in `-1.0..=1.0`
    pub move_x: f32,
    /// Analog or D-pad Y in `-1.0..=1.0`
    pub move_y: f32,
    pub fire_held: bool,
    pub fire_pressed: bool,
    pub bomb_held: bool,
    pub bomb_pressed: bool,
    pub start_pressed: bool,
    pub select_pressed: bool,
    pub menu_up: bool,
    pub menu_down: bool,
    pub menu_left: bool,
    pub menu_right: bool,
    pub menu_confirm: bool,
    pub menu_back: bool,
}

#[cfg(target_os = "linux")]
mod platform {
    use super::GamepadSnapshot;
    use std::fs::{File, OpenOptions};
    use std::io::Read;
    use std::os::unix::fs::OpenOptionsExt;

    const O_NONBLOCK: i32 = 0o4000;
    const JS_EVENT_BUTTON: u8 = 0x01;
    const JS_EVENT_AXIS: u8 = 0x02;
    const DEADZONE: f32 = 0.20;
    const MENU_THRESH: f32 = 0.55;

    pub struct GamepadReader {
        file: Option<File>,
        rescan_cooldown: u32,
        axes: [f32; 16],
        max_axis_seen: usize,
        buttons: [bool; 24],
        prev_buttons: [bool; 24],
        max_btn_seen: usize,
        prev_dir: (i8, i8),
        repeat_timer: u32,
    }

    impl GamepadReader {
        pub fn new() -> Self {
            let mut r = Self {
                file: None,
                rescan_cooldown: 0,
                axes: [0.0; 16],
                max_axis_seen: 0,
                buttons: [false; 24],
                prev_buttons: [false; 24],
                max_btn_seen: 0,
                prev_dir: (0, 0),
                repeat_timer: 0,
            };
            r.try_connect();
            r
        }

        fn try_connect(&mut self) {
            for i in 0..8 {
                let path = format!("/dev/input/js{i}");
                if let Ok(f) = OpenOptions::new()
                    .read(true)
                    .custom_flags(O_NONBLOCK)
                    .open(&path)
                {
                    self.file = Some(f);
                    self.axes = [0.0; 16];
                    self.max_axis_seen = 0;
                    self.buttons = [false; 24];
                    self.prev_buttons = [false; 24];
                    self.max_btn_seen = 0;
                    self.prev_dir = (0, 0);
                    self.repeat_timer = 0;
                    return;
                }
            }
        }

        pub fn poll(&mut self) -> GamepadSnapshot {
            if self.file.is_none() {
                if self.rescan_cooldown == 0 {
                    self.try_connect();
                    self.rescan_cooldown = 60; // Re-check once per second for hotplug
                } else {
                    self.rescan_cooldown -= 1;
                }
            }

            let Some(ref mut file) = self.file else {
                return GamepadSnapshot::default();
            };

            let mut buf = [0u8; 8];
            let mut disconnected = false;
            loop {
                match file.read(&mut buf) {
                    Ok(8) => {
                        let value = i16::from_le_bytes([buf[4], buf[5]]);
                        let ev_type = buf[6] & !0x80; // strip JS_EVENT_INIT
                        let number = buf[7] as usize;
                        match ev_type {
                            JS_EVENT_BUTTON => {
                                if number < self.buttons.len() {
                                    self.buttons[number] = value != 0;
                                    if number + 1 > self.max_btn_seen {
                                        self.max_btn_seen = number + 1;
                                    }
                                }
                            }
                            JS_EVENT_AXIS => {
                                if number < self.axes.len() {
                                    self.axes[number] = (value as f32 / 32767.0).clamp(-1.0, 1.0);
                                    if number + 1 > self.max_axis_seen {
                                        self.max_axis_seen = number + 1;
                                    }
                                }
                            }
                            _ => {}
                        }
                    }
                    Ok(0) => {
                        disconnected = true;
                        break;
                    }
                    Ok(_) => break,
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => break,
                    Err(_) => {
                        disconnected = true;
                        break;
                    }
                }
            }

            if disconnected {
                self.file = None;
                self.rescan_cooldown = 60;
                return GamepadSnapshot::default();
            }

            // Combine primary stick (axes 0,1) and optional D-pad hat (axes 6,7 on modern pads)
            let mut mx = self.axes[0];
            let mut my = self.axes[1];
            if self.max_axis_seen >= 8 {
                if self.axes[6].abs() > mx.abs() {
                    mx = self.axes[6];
                }
                if self.axes[7].abs() > my.abs() {
                    my = self.axes[7];
                }
            }

            // Radial deadzone with smooth rescaling so subtle analog tilts work cleanly
            let mag = (mx * mx + my * my).sqrt();
            if mag < DEADZONE {
                mx = 0.0;
                my = 0.0;
            } else {
                let scaled = ((mag - DEADZONE) / (1.0 - DEADZONE)).clamp(0.0, 1.0);
                mx = (mx / mag) * scaled;
                my = (my / mag) * scaled;
            }

            // Detect retro 2-axis 10-button USB pad (e.g. Retro-Bit / SNES / Switch USB)
            // vs modern dual-stick Xbox/PS controller
            let is_retro_10btn = self.max_axis_seen <= 2 && self.max_btn_seen <= 10;

            let pressed = |idx: usize| -> bool {
                idx < self.buttons.len() && self.buttons[idx] && !self.prev_buttons[idx]
            };
            let held = |idx: usize| -> bool {
                idx < self.buttons.len() && self.buttons[idx]
            };

            let (fire_held, fire_pressed, bomb_held, bomb_pressed, start_pressed, select_pressed, back_pressed) =
                if is_retro_10btn {
                    // Retro-Bit / SNES USB (0079:0011):
                    // 2=B(bottom), 3=Y(left), 4=L -> Fire Laser
                    // 1=A(right),  0=X(top),  5=R -> Sinibomb
                    // 8=Select, 9=Start
                    let fh = held(2) || held(3) || held(4);
                    let fp = pressed(2) || pressed(3) || pressed(4);
                    let bh = held(1) || held(0) || held(5);
                    let bp = pressed(1) || pressed(0) || pressed(5);
                    let st = pressed(9);
                    let sel = pressed(8);
                    let bk = pressed(1) || pressed(8);
                    (fh, fp, bh, bp, st, sel, bk)
                } else {
                    // Standard Xbox / PlayStation / Switch Pro layout:
                    // 0=A/Cross, 2=X/Square, 4=LB -> Fire Laser
                    // 1=B/Circle, 3=Y/Triangle, 5=RB -> Sinibomb
                    // 6/8=Select/Back, 7/9=Start
                    let fh = held(0) || held(2) || held(4);
                    let fp = pressed(0) || pressed(2) || pressed(4);
                    let bh = held(1) || held(3) || held(5);
                    let bp = pressed(1) || pressed(3) || pressed(5);
                    let st = pressed(7) || pressed(9);
                    let sel = pressed(6) || pressed(8);
                    let bk = pressed(1) || pressed(6) || pressed(8);
                    (fh, fp, bh, bp, st, sel, bk)
                };

            // Menu direction edge detection + smooth repeat
            let dir_x: i8 = if mx < -MENU_THRESH { -1 } else if mx > MENU_THRESH { 1 } else { 0 };
            let dir_y: i8 = if my < -MENU_THRESH { -1 } else if my > MENU_THRESH { 1 } else { 0 };
            let cur_dir = (dir_x, dir_y);

            let mut menu_up = false;
            let mut menu_down = false;
            let mut menu_left = false;
            let mut menu_right = false;

            if cur_dir != self.prev_dir {
                menu_left = dir_x < 0;
                menu_right = dir_x > 0;
                menu_up = dir_y < 0;
                menu_down = dir_y > 0;
                self.repeat_timer = 18;
            } else if cur_dir != (0, 0) {
                if self.repeat_timer == 0 {
                    menu_left = dir_x < 0;
                    menu_right = dir_x > 0;
                    menu_up = dir_y < 0;
                    menu_down = dir_y > 0;
                    self.repeat_timer = 7;
                } else {
                    self.repeat_timer -= 1;
                }
            }
            self.prev_dir = cur_dir;
            self.prev_buttons = self.buttons;

            GamepadSnapshot {
                connected: true,
                move_x: mx,
                move_y: my,
                fire_held,
                fire_pressed,
                bomb_held,
                bomb_pressed,
                start_pressed,
                select_pressed,
                menu_up,
                menu_down,
                menu_left,
                menu_right,
                menu_confirm: fire_pressed || start_pressed,
                menu_back: back_pressed,
            }
        }
    }
}

#[cfg(not(target_os = "linux"))]
mod platform {
    use super::GamepadSnapshot;

    pub struct GamepadReader;

    impl GamepadReader {
        pub fn new() -> Self {
            Self
        }

        pub fn poll(&mut self) -> GamepadSnapshot {
            GamepadSnapshot::default()
        }
    }
}

pub use platform::GamepadReader;
