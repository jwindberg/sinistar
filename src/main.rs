//! Sinistar (1983 Williams Electronics Arcade) — faithful native cross-platform Rust recreation.
//!
//! Uses the lightweight native stack (`winit` + `softbuffer` + `cpal`):
//! - Authentic 240×304 vertical 16-color Williams raster software renderer with optional CRT scanlines
//! - Authentic sprites, 20-piece Sinistar skull with lip-sync, and Ken Lantz/Mike Metz marquee
//!   extracted directly from Williams 6809 arcade source (`SAM/IMAGE.ASM`, `MICA/MARQUEE.ASM`)
//! - Authentic HC-55516 CVSD digitized speech decoder playing the original 1983 Sinistar voice ROMs
//!   (`SPEECH.ASM`) mixed with Williams 8-bit DAC sound effects over `cpal`
//! - Persistent Options / DIP-switches & Hall of Fame

mod audio;
mod game;
mod gamepad;
mod highscores;
mod input;
mod settings;
mod speech_data;
mod sprites;
mod video;

use std::num::NonZeroU32;
use std::rc::Rc;
use std::time::{Duration, Instant};

use winit::application::ApplicationHandler;
use winit::dpi::LogicalSize;
use winit::event::{ElementState, KeyEvent, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::keyboard::{KeyCode, PhysicalKey};
use winit::window::{Fullscreen, Window, WindowId};

use crate::audio::AudioEngine;
use crate::game::{FrameInput, Game};
use crate::input::InputState;
use crate::settings::UserSettings;
use crate::video::{Framebuffer, SCREEN_H, SCREEN_W};

/// Default vertical arcade CRT window dimensions (2.5× of 240×304 -> 600×760).
const DEFAULT_WIN_W: u32 = 600;
const DEFAULT_WIN_H: u32 = 760;

/// Exact 60 Hz Williams arcade VBLANK cadence.
const FRAME_DURATION: Duration = Duration::from_nanos(16_666_667);

struct CliOpts {
    start_zone: Option<u32>,
    sinistar_now: bool,
    no_scanlines: bool,
    screenshot: Option<String>,
    screenshot_title: Option<String>,
    screenshot_options: Option<String>,
}

impl CliOpts {
    fn parse() -> Self {
        let mut opts = Self {
            start_zone: None,
            sinistar_now: false,
            no_scanlines: false,
            screenshot: None,
            screenshot_title: None,
            screenshot_options: None,
        };
        let mut args = std::env::args().skip(1);
        while let Some(arg) = args.next() {
            match arg.as_str() {
                "--zone" | "--wave" | "--level" => {
                    if let Some(v) = args.next().and_then(|s| s.parse::<u32>().ok()) {
                        opts.start_zone = Some(v.clamp(1, 99));
                    }
                }
                "--sinistar" => opts.sinistar_now = true,
                "--no-scanlines" => opts.no_scanlines = true,
                "--screenshot" => opts.screenshot = args.next(),
                "--screenshot-title" => opts.screenshot_title = args.next(),
                "--screenshot-options" => opts.screenshot_options = args.next(),
                "--help" | "-h" => {
                    println!("Sinistar (1983 Williams Electronics Arcade — Native Rust Recreation)");
                    println!("  --zone N                Start directly at zone 1..99");
                    println!("  --sinistar              Awaken Sinistar immediately");
                    println!("  --no-scanlines          Disable CRT scanlines");
                    println!("  --screenshot PATH       Render gameplay screenshot to PPM and exit");
                    println!("  --screenshot-title P    Render title marquee screenshot to PPM and exit");
                    println!("  --screenshot-options P  Render options menu screenshot to PPM and exit");
                    std::process::exit(0);
                }
                _ => {}
            }
        }
        opts
    }
}

struct App {
    fb: Framebuffer,
    game: Game,
    input: InputState,
    audio: AudioEngine,
    window: Option<Rc<Window>>,
    surface: Option<softbuffer::Surface<Rc<Window>, Rc<Window>>>,
    next_tick: Instant,
    applied_fullscreen: bool,
}

impl App {
    fn new(opts: &CliOpts) -> Self {
        let mut settings = UserSettings::load();
        if opts.no_scanlines {
            settings.scanlines = false;
        }
        let mut fb = Framebuffer::new();
        fb.scanlines = settings.scanlines;

        let audio = AudioEngine::new();
        audio.set_volume(settings.audio_volume);
        audio.set_muted(settings.muted);

        let mut game = Game::new(settings);
        if let Some(zone) = opts.start_zone {
            game.start_game(zone, &audio);
            if opts.sinistar_now {
                game.force_sinistar_alive(&audio);
            }
        } else if opts.sinistar_now {
            game.start_game(1, &audio);
            game.force_sinistar_alive(&audio);
        }

        Self {
            fb,
            game,
            input: InputState::new(),
            audio,
            window: None,
            surface: None,
            next_tick: Instant::now(),
            applied_fullscreen: false,
        }
    }

    fn sync_window(&mut self) {
        self.fb.scanlines = self.game.settings.scanlines;
        let want_fs = self.game.settings.fullscreen;
        if want_fs != self.applied_fullscreen {
            if let Some(win) = &self.window {
                win.set_fullscreen(if want_fs {
                    Some(Fullscreen::Borderless(None))
                } else {
                    None
                });
                self.applied_fullscreen = want_fs;
            }
        }
    }

    fn present(&mut self) {
        let (Some(win), Some(surface)) = (&self.window, &mut self.surface) else {
            return;
        };
        let size = win.inner_size();
        let (Some(win_w), Some(win_h)) = (NonZeroU32::new(size.width), NonZeroU32::new(size.height)) else {
            return;
        };
        if surface.resize(win_w, win_h).is_err() {
            return;
        }
        let Ok(mut buf) = surface.buffer_mut() else {
            return;
        };

        let dst_w = win_w.get() as usize;
        let dst_h = win_h.get() as usize;

        // Aspect-preserving vertical Williams CRT scaling
        let target_aspect = (SCREEN_W as f32) / (SCREEN_H as f32);
        let win_aspect = (dst_w as f32) / (dst_h as f32);
        let (draw_w, draw_h) = if win_aspect > target_aspect {
            let h = dst_h;
            let w = ((h as f32 * target_aspect).round() as usize).clamp(1, dst_w);
            (w, h)
        } else {
            let w = dst_w;
            let h = ((w as f32 / target_aspect).round() as usize).clamp(1, dst_h);
            (w, h)
        };
        let off_x = (dst_w - draw_w) / 2;
        let off_y = (dst_h - draw_h) / 2;

        let scanlines = self.fb.scanlines && draw_h >= SCREEN_H * 2;
        buf.fill(0x0000_0000);

        for dy in 0..draw_h {
            let sy = (dy * SCREEN_H) / draw_h;
            let src_row = sy * SCREEN_W;
            let dst_row = (off_y + dy) * dst_w + off_x;
            let darken_line = scanlines && (dy % 3 == 2);
            if darken_line {
                for dx in 0..draw_w {
                    let sx = (dx * SCREEN_W) / draw_w;
                    let c = self.fb.pixels[src_row + sx];
                    let r = (((c >> 16) & 0xFF) * 3) >> 2;
                    let g = (((c >> 8) & 0xFF) * 3) >> 2;
                    let b = ((c & 0xFF) * 3) >> 2;
                    buf[dst_row + dx] = (r << 16) | (g << 8) | b;
                }
            } else {
                for dx in 0..draw_w {
                    let sx = (dx * SCREEN_W) / draw_w;
                    buf[dst_row + dx] = self.fb.pixels[src_row + sx];
                }
            }
        }
        let _ = buf.present();
    }
}

impl ApplicationHandler for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }
        let attrs = Window::default_attributes()
            .with_title("SINISTAR (1983 Williams Electronics)")
            .with_inner_size(LogicalSize::new(DEFAULT_WIN_W, DEFAULT_WIN_H));
        let window = Rc::new(
            event_loop
                .create_window(attrs)
                .expect("failed to create window"),
        );
        let context = softbuffer::Context::new(window.clone()).expect("softbuffer context");
        let surface = softbuffer::Surface::new(&context, window.clone()).expect("softbuffer surface");
        self.window = Some(window);
        self.surface = Some(surface);
        self.next_tick = Instant::now();
        self.sync_window();
    }

    fn window_event(
        &mut self,
        event_loop: &ActiveEventLoop,
        _window_id: WindowId,
        event: WindowEvent,
    ) {
        match event {
            WindowEvent::CloseRequested => event_loop.exit(),
            WindowEvent::KeyboardInput {
                event:
                    KeyEvent {
                        physical_key,
                        state,
                        repeat,
                        ..
                    },
                ..
            } => {
                if state == ElementState::Pressed
                    && !repeat
                    && matches!(physical_key, PhysicalKey::Code(KeyCode::Escape))
                {
                    if self.game.is_menu() {
                        self.input.handle_key(physical_key, state, repeat);
                    } else if self.game.is_attract() {
                        event_loop.exit();
                    } else {
                        self.game.open_options();
                    }
                    return;
                }
                self.input.handle_key(physical_key, state, repeat);
            }
            WindowEvent::RedrawRequested => {
                self.game.render(&mut self.fb, &self.audio);
                self.present();
            }
            _ => {}
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        let now = Instant::now();
        if now >= self.next_tick {
            let frame_in = self.input.poll_frame();
            self.game.update(frame_in, &self.audio);
            self.sync_window();
            if let Some(win) = &self.window {
                win.request_redraw();
            }
            self.next_tick += FRAME_DURATION;
            if self.next_tick < now {
                self.next_tick = now + FRAME_DURATION;
            }
        }
        event_loop.set_control_flow(ControlFlow::WaitUntil(self.next_tick));
    }
}

fn run_headless_screenshots(opts: &CliOpts) -> bool {
    let mut handled = false;
    let audio = AudioEngine::new();
    audio.set_muted(true);

    if let Some(path) = &opts.screenshot_title {
        let mut fb = Framebuffer::new();
        let mut game = Game::new(UserSettings::default());
        for _ in 0..24 {
            game.update(FrameInput::default(), &audio);
        }
        game.render(&mut fb, &audio);
        fb.save_ppm(path).expect("failed to save title screenshot");
        println!("Saved title screenshot to {path}");
        handled = true;
    }

    if let Some(path) = &opts.screenshot_options {
        let mut fb = Framebuffer::new();
        let mut game = Game::new(UserSettings::default());
        game.open_options();
        game.render(&mut fb, &audio);
        fb.save_ppm(path).expect("failed to save options screenshot");
        println!("Saved options screenshot to {path}");
        handled = true;
    }

    if let Some(path) = &opts.screenshot {
        let mut fb = Framebuffer::new();
        let mut game = Game::new(UserSettings::default());
        let zone = opts.start_zone.unwrap_or(1);
        game.start_game(zone, &audio);
        game.force_sinistar_alive(&audio);
        for f in 0..24 {
            let mut inp = FrameInput::default();
            inp.move_x = 0.7;
            inp.move_y = -0.7;
            inp.fire_pressed = f % 8 == 0;
            inp.bomb_pressed = f == 12;
            game.update(inp, &audio);
        }
        game.render(&mut fb, &audio);
        fb.save_ppm(path).expect("failed to save gameplay screenshot");
        println!("Saved gameplay screenshot to {path}");
        handled = true;
    }

    handled
}

fn main() {
    let opts = CliOpts::parse();
    if run_headless_screenshots(&opts) {
        return;
    }

    let event_loop = EventLoop::new().expect("failed to create event loop");
    let mut app = App::new(&opts);
    event_loop.run_app(&mut app).expect("event loop error");
}
