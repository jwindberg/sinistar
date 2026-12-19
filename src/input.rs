//! Keyboard + Gamepad input handler for Sinistar (analog/8-way steering + Fire + Sinibomb + menus).

use winit::event::ElementState;
use winit::keyboard::{KeyCode, PhysicalKey};

use crate::game::FrameInput;
use crate::gamepad::GamepadReader;

pub struct InputState {
    gamepad: GamepadReader,
    up_w: bool,
    up_arrow: bool,
    down_s: bool,
    down_arrow: bool,
    left_a: bool,
    left_arrow: bool,
    right_d: bool,
    right_arrow: bool,

    fire_space: bool,
    fire_z: bool,
    fire_lctrl: bool,
    fire_j: bool,
    fire_pressed: bool,

    bomb_x: bool,
    bomb_lshift: bool,
    bomb_rshift: bool,
    bomb_k: bool,
    bomb_pressed: bool,

    start_1p: bool,
    menu_up: bool,
    menu_down: bool,
    menu_left: bool,
    menu_right: bool,
    menu_confirm: bool,
    menu_back: bool,
    open_options: bool,
    pause: bool,
    toggle_mute: bool,
    toggle_scanlines: bool,
    toggle_fullscreen: bool,
    alt_held: bool,
}

impl InputState {
    pub fn new() -> Self {
        Self {
            gamepad: GamepadReader::new(),
            up_w: false,
            up_arrow: false,
            down_s: false,
            down_arrow: false,
            left_a: false,
            left_arrow: false,
            right_d: false,
            right_arrow: false,
            fire_space: false,
            fire_z: false,
            fire_lctrl: false,
            fire_j: false,
            fire_pressed: false,
            bomb_x: false,
            bomb_lshift: false,
            bomb_rshift: false,
            bomb_k: false,
            bomb_pressed: false,
            start_1p: false,
            menu_up: false,
            menu_down: false,
            menu_left: false,
            menu_right: false,
            menu_confirm: false,
            menu_back: false,
            open_options: false,
            pause: false,
            toggle_mute: false,
            toggle_scanlines: false,
            toggle_fullscreen: false,
            alt_held: false,
        }
    }

    pub fn handle_key(&mut self, key: PhysicalKey, state: ElementState, repeat: bool) {
        let PhysicalKey::Code(code) = key else {
            return;
        };
        let down = state == ElementState::Pressed;
        let fresh = down && !repeat;

        if matches!(code, KeyCode::AltLeft | KeyCode::AltRight) {
            self.alt_held = down;
        }

        if fresh && (code == KeyCode::F11 || (code == KeyCode::Enter && self.alt_held)) {
            self.toggle_fullscreen = true;
            return;
        }

        match code {
            KeyCode::KeyW => {
                self.up_w = down;
                if fresh { self.menu_up = true; }
            }
            KeyCode::ArrowUp => {
                self.up_arrow = down;
                if fresh { self.menu_up = true; }
            }
            KeyCode::KeyS => {
                self.down_s = down;
                if fresh { self.menu_down = true; }
            }
            KeyCode::ArrowDown => {
                self.down_arrow = down;
                if fresh { self.menu_down = true; }
            }
            KeyCode::KeyA => {
                self.left_a = down;
                if fresh { self.menu_left = true; }
            }
            KeyCode::ArrowLeft => {
                self.left_arrow = down;
                if fresh { self.menu_left = true; }
            }
            KeyCode::KeyD => {
                self.right_d = down;
                if fresh { self.menu_right = true; }
            }
            KeyCode::ArrowRight => {
                self.right_arrow = down;
                if fresh { self.menu_right = true; }
            }

            // Fire laser
            KeyCode::Space => {
                self.fire_space = down;
                if fresh {
                    self.fire_pressed = true;
                    self.menu_confirm = true;
                }
            }
            KeyCode::KeyZ => {
                self.fire_z = down;
                if fresh { self.fire_pressed = true; }
            }
            KeyCode::ControlLeft | KeyCode::ControlRight => {
                self.fire_lctrl = down;
                if fresh { self.fire_pressed = true; }
            }
            KeyCode::KeyJ => {
                self.fire_j = down;
                if fresh { self.fire_pressed = true; }
            }

            // Fire Sinibomb
            KeyCode::KeyX => {
                self.bomb_x = down;
                if fresh { self.bomb_pressed = true; }
            }
            KeyCode::ShiftLeft => {
                self.bomb_lshift = down;
                if fresh { self.bomb_pressed = true; }
            }
            KeyCode::ShiftRight => {
                self.bomb_rshift = down;
                if fresh { self.bomb_pressed = true; }
            }
            KeyCode::KeyK => {
                self.bomb_k = down;
                if fresh { self.bomb_pressed = true; }
            }

            // System & Menus
            KeyCode::Digit1 => if fresh { self.start_1p = true; },
            KeyCode::Enter => if fresh { self.menu_confirm = true; },
            KeyCode::Escape => if fresh { self.menu_back = true; },
            KeyCode::KeyO | KeyCode::Tab => if fresh { self.open_options = true; },
            KeyCode::KeyP => if fresh { self.pause = true; },
            KeyCode::KeyM => if fresh { self.toggle_mute = true; },
            KeyCode::KeyG | KeyCode::F2 => if fresh { self.toggle_scanlines = true; },
            _ => {}
        }
    }

    pub fn poll_frame(&mut self) -> FrameInput {
        let gp = self.gamepad.poll();

        let mut dx = 0.0f32;
        let mut dy = 0.0f32;
        if self.left_a || self.left_arrow { dx -= 1.0; }
        if self.right_d || self.right_arrow { dx += 1.0; }
        if self.up_w || self.up_arrow { dy -= 1.0; }
        if self.down_s || self.down_arrow { dy += 1.0; }

        // Normalize diagonal keyboard input so diagonal isn't sqrt(2) faster
        let kb_mag = (dx * dx + dy * dy).sqrt();
        if kb_mag > 1.0 {
            dx /= kb_mag;
            dy /= kb_mag;
        }

        // Gamepad takes priority whenever moved (preserving full analog magnitude!)
        if gp.move_x.abs() > 0.01 || gp.move_y.abs() > 0.01 {
            dx = gp.move_x;
            dy = gp.move_y;
        }

        let out = FrameInput {
            move_x: dx,
            move_y: dy,
            fire_held: self.fire_space || self.fire_z || self.fire_lctrl || self.fire_j || gp.fire_held,
            fire_pressed: self.fire_pressed || gp.fire_pressed,
            bomb_held: self.bomb_x || self.bomb_lshift || self.bomb_rshift || self.bomb_k || gp.bomb_held,
            bomb_pressed: self.bomb_pressed || gp.bomb_pressed,
            start_1p: self.start_1p || gp.start_pressed,
            menu_up: self.menu_up || gp.menu_up,
            menu_down: self.menu_down || gp.menu_down,
            menu_left: self.menu_left || gp.menu_left,
            menu_right: self.menu_right || gp.menu_right,
            menu_confirm: self.menu_confirm || gp.menu_confirm,
            menu_back: self.menu_back || gp.menu_back,
            open_options: self.open_options || gp.select_pressed,
            pause: self.pause || gp.start_pressed,
            toggle_mute: self.toggle_mute,
            toggle_scanlines: self.toggle_scanlines,
            toggle_fullscreen: self.toggle_fullscreen,
            gamepad_connected: gp.connected,
        };

        self.fire_pressed = false;
        self.bomb_pressed = false;
        self.start_1p = false;
        self.menu_up = false;
        self.menu_down = false;
        self.menu_left = false;
        self.menu_right = false;
        self.menu_confirm = false;
        self.menu_back = false;
        self.open_options = false;
        self.pause = false;
        self.toggle_mute = false;
        self.toggle_scanlines = false;
        self.toggle_fullscreen = false;

        out
    }
}
