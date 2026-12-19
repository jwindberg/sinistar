//! Williams Electronics 1983 Sinistar vertical raster video renderer (`240 × 304`, 16-color palette).
//!
//! Uses the exact `PALETTE` BBGGGRRR color table from `reference/sinistar/SAM/SAMTABLE.ASM`,
//! authentic vertical-monitor sprites extracted from `SAM/IMAGE.ASM`, and the Ken Lantz / Mike Metz
//! `MARKEY` title marquee from `MICA/MARQUEE.ASM`.

#![allow(dead_code)]

use std::fs::File;
use std::io::Write;

use crate::sprites::{
    SINISTAR_EYES_ANIM, SINISTAR_MOUTH_ANIM, SINISTAR_PIECES, SPR_MARQUEE, Sprite, font57_glyph,
};

/// Authentic vertical Williams CRT resolution (240 wide × 304 tall).
/// Top 72px (y = 0..72) is the Scanner + Score/Lives/Sinibombs HUD (`DINHIB = $74`).
/// Bottom 232px (y = 72..304) is the scrolling deep-space playfield.
pub const SCREEN_W: usize = 240;
pub const SCREEN_H: usize = 304;
pub const HUD_H: usize = 72;
pub const PLAY_H: usize = SCREEN_H - HUD_H; // 232

/// Decode a Williams 8-bit `BBGGGRRR` palette byte into `0x00RRGGBB`.
pub const fn williams_color(raw: u8) -> u32 {
    let r3 = (raw & 0x07) as u32;
    let g3 = ((raw >> 3) & 0x07) as u32;
    let b2 = ((raw >> 6) & 0x03) as u32;

    let r = (r3 * 255 + 3) / 7;
    let g = (g3 * 255 + 3) / 7;
    let b = (b2 * 255 + 1) / 3;
    (r << 16) | (g << 8) | b
}

/// Exact `PALETTE` from `reference/sinistar/SAM/SAMTABLE.ASM` (octal BBGGGRRR bytes).
pub const GAME_PALETTE_RAW: [u8; 16] = [
    0o000, // 0: Black (background)
    0o377, // 1: White (stars, highlights, text)
    0o277, // 2: Cream (ship cockpit, bright accents)
    0o256, // 3: Salmon pink (Sinistar face, accents)
    0o255, // 4: Tan grey (planetoids, ship hull)
    0o244, // 5: Grey (metal, asteroids)
    0o232, // 6: Blue-grey (shaded rock, planetoid zone)
    0o037, // 7: Special effect (orange-gold, explosions/flames)
    0o350, // 8: Special effect (bright cyan, crystals/shields)
    0o311, // 9: Blue-intense (Sinibombs, workers, lasers)
    0o120, // 10 (A): Dark grey (shadows, outlines)
    0o113, // 11 (B): Dark purple (Sinistar shading, warrior zone)
    0o005, // 12 (C): Burgundy (deep red shading)
    0o007, // 13 (D): Red (Sinistar, warriors, worker zone, danger)
    0o007, // 14 (E): Special effect (marquee red / flash)
    0o067, // 15 (F): Yellow (crystals, explosions, score)
];

pub const GAME_PALETTE: [u32; 16] = [
    williams_color(GAME_PALETTE_RAW[0]),
    williams_color(GAME_PALETTE_RAW[1]),
    williams_color(GAME_PALETTE_RAW[2]),
    williams_color(GAME_PALETTE_RAW[3]),
    williams_color(GAME_PALETTE_RAW[4]),
    williams_color(GAME_PALETTE_RAW[5]),
    williams_color(GAME_PALETTE_RAW[6]),
    williams_color(GAME_PALETTE_RAW[7]),
    williams_color(GAME_PALETTE_RAW[8]),
    williams_color(GAME_PALETTE_RAW[9]),
    williams_color(GAME_PALETTE_RAW[10]),
    williams_color(GAME_PALETTE_RAW[11]),
    williams_color(GAME_PALETTE_RAW[12]),
    williams_color(GAME_PALETTE_RAW[13]),
    williams_color(GAME_PALETTE_RAW[14]),
    williams_color(GAME_PALETTE_RAW[15]),
];

// Named palette indices matching SAMTABLE.ASM
pub const COL_BLACK: u8 = 0;
pub const COL_WHITE: u8 = 1;
pub const COL_CREAM: u8 = 2;
pub const COL_SALMON: u8 = 3;
pub const COL_TAN: u8 = 4;
pub const COL_GREY: u8 = 5;
pub const COL_BLUE_GREY: u8 = 6;
pub const COL_ORANGE: u8 = 7;
pub const COL_CYAN: u8 = 8;
pub const COL_BLUE: u8 = 9;
pub const COL_DARK_GREY: u8 = 10;
pub const COL_PURPLE: u8 = 11;
pub const COL_BURGUNDY: u8 = 12;
pub const COL_RED: u8 = 13;
pub const COL_MARQUEE: u8 = 14;
pub const COL_YELLOW: u8 = 15;

pub struct Framebuffer {
    /// RGB pixels (`0x00RRGGBB`) ready for `softbuffer` blitting.
    pub pixels: Vec<u32>,
    /// Active 16-color palette for the current frame.
    pub palette: [u32; 16],
    /// Optional subtle CRT scanline darkening on presentation.
    pub scanlines: bool,
}

impl Framebuffer {
    pub fn new() -> Self {
        Self {
            pixels: vec![0; SCREEN_W * SCREEN_H],
            palette: GAME_PALETTE,
            scanlines: true,
        }
    }

    pub fn set_game_palette(&mut self) {
        self.palette = GAME_PALETTE;
    }

    pub fn clear(&mut self, color_idx: u8) {
        let rgb = self.palette[(color_idx & 0x0F) as usize];
        self.pixels.fill(rgb);
    }

    #[inline]
    pub fn set_pixel_rgb(&mut self, x: i32, y: i32, rgb: u32) {
        if x >= 0 && (x as usize) < SCREEN_W && y >= 0 && (y as usize) < SCREEN_H {
            self.pixels[(y as usize) * SCREEN_W + (x as usize)] = rgb;
        }
    }

    #[inline]
    pub fn set_pixel(&mut self, x: i32, y: i32, color_idx: u8) {
        if x >= 0 && (x as usize) < SCREEN_W && y >= 0 && (y as usize) < SCREEN_H {
            self.pixels[(y as usize) * SCREEN_W + (x as usize)] =
                self.palette[(color_idx & 0x0F) as usize];
        }
    }

    #[inline]
    pub fn set_play_pixel(&mut self, x: i32, y: i32, color_idx: u8) {
        if x >= 0 && (x as usize) < SCREEN_W && y >= HUD_H as i32 && (y as usize) < SCREEN_H {
            self.pixels[(y as usize) * SCREEN_W + (x as usize)] =
                self.palette[(color_idx & 0x0F) as usize];
        }
    }

    pub fn fill_rect(&mut self, x: i32, y: i32, w: i32, h: i32, color_idx: u8) {
        let rgb = self.palette[(color_idx & 0x0F) as usize];
        self.fill_rect_rgb(x, y, w, h, rgb);
    }

    pub fn fill_rect_rgb(&mut self, x: i32, y: i32, w: i32, h: i32, rgb: u32) {
        let x0 = x.max(0) as usize;
        let y0 = y.max(0) as usize;
        let x1 = (x + w).min(SCREEN_W as i32).max(0) as usize;
        let y1 = (y + h).min(SCREEN_H as i32).max(0) as usize;
        for py in y0..y1 {
            let row = py * SCREEN_W;
            for px in x0..x1 {
                self.pixels[row + px] = rgb;
            }
        }
    }

    pub fn draw_rect_outline(&mut self, x: i32, y: i32, w: i32, h: i32, color_idx: u8) {
        self.fill_rect(x, y, w, 1, color_idx);
        self.fill_rect(x, y + h - 1, w, 1, color_idx);
        self.fill_rect(x, y, 1, h, color_idx);
        self.fill_rect(x + w - 1, y, 1, h, color_idx);
    }

    /// Draw a 4bpp Williams sprite at `(x, y)` (0 = transparent).
    pub fn draw_sprite(&mut self, spr: &Sprite, x: i32, y: i32) {
        self.draw_sprite_clipped(spr, x, y, 0, SCREEN_H as i32);
    }

    /// Draw a 4bpp sprite clipped to playfield (`y >= HUD_H`, matching Williams `DINHIB`).
    pub fn draw_play_sprite(&mut self, spr: &Sprite, x: i32, y: i32) {
        self.draw_sprite_clipped(spr, x, y, HUD_H as i32, SCREEN_H as i32);
    }

    pub fn draw_play_sprite_centered(&mut self, spr: &Sprite, cx: i32, cy: i32) {
        self.draw_play_sprite(spr, cx - (spr.w as i32) / 2, cy - (spr.h as i32) / 2);
    }

    pub fn draw_sprite_clipped(&mut self, spr: &Sprite, x: i32, y: i32, min_y: i32, max_y: i32) {
        for sy in 0..spr.h {
            let dy = y + sy as i32;
            if dy < min_y || dy >= max_y {
                continue;
            }
            let dst_row = (dy as usize) * SCREEN_W;
            let src_row = sy * spr.w;
            for sx in 0..spr.w {
                let c = spr.pixels[src_row + sx];
                if c == 0 {
                    continue;
                }
                let dx = x + sx as i32;
                if dx >= 0 && dx < SCREEN_W as i32 {
                    self.pixels[dst_row + dx as usize] = self.palette[(c & 0x0F) as usize];
                }
            }
        }
    }

    /// Draw a 4bpp sprite in solid constant color (for flashes/crystals/damage).
    pub fn draw_play_sprite_tinted(&mut self, spr: &Sprite, cx: i32, cy: i32, color_idx: u8) {
        let rgb = self.palette[(color_idx & 0x0F) as usize];
        let x = cx - (spr.w as i32) / 2;
        let y = cy - (spr.h as i32) / 2;
        for sy in 0..spr.h {
            let dy = y + sy as i32;
            if dy < HUD_H as i32 || dy >= SCREEN_H as i32 {
                continue;
            }
            let dst_row = (dy as usize) * SCREEN_W;
            let src_row = sy * spr.w;
            for sx in 0..spr.w {
                if spr.pixels[src_row + sx] == 0 {
                    continue;
                }
                let dx = x + sx as i32;
                if dx >= 0 && dx < SCREEN_W as i32 {
                    self.pixels[dst_row + dx as usize] = rgb;
                }
            }
        }
    }

    /// Render the Sinistar constructed up to `pieces` (0..=20), with optional lip-sync
    /// mouth/eye animation frame (0..=2) when alive!
    pub fn draw_sinistar(
        &mut self,
        cx: i32,
        cy: i32,
        pieces: usize,
        alive: bool,
        mouth_frame: usize,
        flash: bool,
        clip_hud: bool,
    ) {
        let min_y = if clip_hud { HUD_H as i32 } else { 0 };
        let base_x = cx - (crate::sprites::SINISTAR_W as i32) / 2;
        let base_y = cy - (crate::sprites::SINISTAR_H as i32) / 2;

        let count = pieces.min(SINISTAR_PIECES.len());
        for piece in &SINISTAR_PIECES[..count] {
            if flash {
                self.draw_sprite_solid_clipped(
                    &piece.sprite,
                    base_x + piece.x as i32,
                    base_y + piece.y as i32,
                    COL_WHITE,
                    min_y,
                    SCREEN_H as i32,
                );
            } else {
                self.draw_sprite_clipped(
                    &piece.sprite,
                    base_x + piece.x as i32,
                    base_y + piece.y as i32,
                    min_y,
                    SCREEN_H as i32,
                );
            }
        }

        // Overlay animated eyes & mouth when Sinistar is alive and speaking/chomping
        if alive && count >= SINISTAR_PIECES.len() && !flash {
            let f = mouth_frame.min(2);
            let m = &SINISTAR_MOUTH_ANIM[f];
            let e = &SINISTAR_EYES_ANIM[f];
            self.draw_sprite_clipped(&m.sprite, base_x + m.x as i32, base_y + m.y as i32, min_y, SCREEN_H as i32);
            self.draw_sprite_clipped(&e.sprite, base_x + e.x as i32, base_y + e.y as i32, min_y, SCREEN_H as i32);
        }
    }

    fn draw_sprite_solid_clipped(
        &mut self,
        spr: &Sprite,
        x: i32,
        y: i32,
        color_idx: u8,
        min_y: i32,
        max_y: i32,
    ) {
        let rgb = self.palette[(color_idx & 0x0F) as usize];
        for sy in 0..spr.h {
            let dy = y + sy as i32;
            if dy < min_y || dy >= max_y {
                continue;
            }
            let dst_row = (dy as usize) * SCREEN_W;
            let src_row = sy * spr.w;
            for sx in 0..spr.w {
                if spr.pixels[src_row + sx] == 0 {
                    continue;
                }
                let dx = x + sx as i32;
                if dx >= 0 && dx < SCREEN_W as i32 {
                    self.pixels[dst_row + dx as usize] = rgb;
                }
            }
        }
    }

    /// Render the authentic Ken Lantz / Mike Metz `MARKEY` SINISTAR logo with fiery animated sheen.
    pub fn draw_marquee_logo(&mut self, frame: u32, y_top: i32) {
        let x_left = ((SCREEN_W as i32) - (SPR_MARQUEE.w as i32)) / 2;
        let ramp: [u32; 12] = [
            williams_color(0o007), // deep red
            williams_color(0o007),
            williams_color(0o017), // red-orange
            williams_color(0o037), // orange
            williams_color(0o057), // gold
            williams_color(0o067), // bright yellow
            williams_color(0o057),
            williams_color(0o037),
            williams_color(0o017),
            williams_color(0o007),
            williams_color(0o005), // burgundy
            williams_color(0o007),
        ];
        let cycle = (frame / 4) as usize;
        for sy in 0..SPR_MARQUEE.h {
            let dy = y_top + sy as i32;
            if dy < 0 || dy >= SCREEN_H as i32 {
                continue;
            }
            let rgb = ramp[((sy / 4) + cycle) % ramp.len()];
            let dst_row = (dy as usize) * SCREEN_W;
            let src_row = sy * SPR_MARQUEE.w;
            for sx in 0..SPR_MARQUEE.w {
                if SPR_MARQUEE.pixels[src_row + sx] != 0 {
                    let dx = x_left + sx as i32;
                    if dx >= 0 && dx < SCREEN_W as i32 {
                        self.pixels[dst_row + dx as usize] = rgb;
                    }
                }
            }
        }
    }

    /// Draw text using the 5×7 arcade bitmap font.
    pub fn draw_text(&mut self, text: &str, x: i32, y: i32, color_idx: u8) {
        let rgb = self.palette[(color_idx & 0x0F) as usize];
        self.draw_text_rgb(text, x, y, rgb);
    }

    pub fn draw_text_rgb(&mut self, text: &str, mut x: i32, y: i32, rgb: u32) {
        for ch in text.chars() {
            let (w, rows) = font57_glyph(ch);
            for (ry, &mask) in rows.iter().enumerate() {
                let py = y + ry as i32;
                if py < 0 || py >= SCREEN_H as i32 {
                    continue;
                }
                for rx in 0..w {
                    let bit = (w - 1) - rx;
                    if (mask >> bit) & 1 != 0 {
                        let px = x + rx as i32;
                        if px >= 0 && px < SCREEN_W as i32 {
                            self.pixels[(py as usize) * SCREEN_W + (px as usize)] = rgb;
                        }
                    }
                }
            }
            x += w as i32;
        }
    }

    pub fn measure_text(text: &str) -> i32 {
        text.chars().map(|ch| font57_glyph(ch).0 as i32).sum()
    }

    pub fn draw_text_centered(&mut self, text: &str, y: i32, color_idx: u8) {
        let w = Self::measure_text(text);
        self.draw_text(text, (SCREEN_W as i32 - w) / 2, y, color_idx);
    }

    pub fn draw_text_centered_rgb(&mut self, text: &str, y: i32, rgb: u32) {
        let w = Self::measure_text(text);
        self.draw_text_rgb(text, (SCREEN_W as i32 - w) / 2, y, rgb);
    }

    /// Save current framebuffer as binary PPM (P6) for automated screenshot verification.
    pub fn save_ppm(&self, path: &str) -> std::io::Result<()> {
        let mut f = File::create(path)?;
        write!(f, "P6\n{} {}\n255\n", SCREEN_W, SCREEN_H)?;
        let mut buf = Vec::with_capacity(SCREEN_W * SCREEN_H * 3);
        for &rgb in &self.pixels {
            buf.push(((rgb >> 16) & 0xFF) as u8);
            buf.push(((rgb >> 8) & 0xFF) as u8);
            buf.push((rgb & 0xFF) as u8);
        }
        f.write_all(&buf)?;
        Ok(())
    }
}
