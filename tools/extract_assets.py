#!/usr/bin/env python3
"""
Extract authentic 1983 Williams Electronics Sinistar assets directly from the
original 6809/6800 arcade source code in reference/sinistar/:
  - SAM/IMAGE.ASM    -> 4bpp Williams sprites (player, workers, warriors,
                        planetoids, 20 Sinistar pieces, lip-sync eyes/mouth,
                        sinibombs, shots, crystals, fragments, explosions)
  - SAM/SAMTABLE.ASM -> PIECETB & ANIMTBL piece offsets
  - MICA/MARQUEE.ASM -> Ken Lantz & Mike Metz RLE-encoded SINISTAR marquee
  - SAM/MESSAGE.ASM  -> Authentic Williams 5x7 font
  - SPEECH.ASM       -> Authentic HC-55516 CVSD digitized speech ROM bytes

Generates:
  - src/sprites.rs
  - src/speech_data.rs
"""

import os
import re
import sys

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
REF = os.path.join(ROOT, "reference", "sinistar")
SRC = os.path.join(ROOT, "src")


def parse_asm_number(tok: str, radix: int) -> int:
    tok = tok.strip()
    if not tok:
        return 0
    if tok.startswith("$"):
        return int(tok[1:], 16)
    if tok.startswith("%"):
        return int(tok[1:], 2)
    if tok.startswith("@"):
        return int(tok[1:], 8)
    return int(tok, radix)


def strip_comment(line: str) -> str:
    return line.split(";", 1)[0].strip()


def parse_image_asm():
    path = os.path.join(REF, "SAM", "IMAGE.ASM")
    with open(path, "r", encoding="latin-1") as f:
        lines = f.readlines()

    radix = 16
    labels_fcb = {}  # label -> list of bytes
    labels_fdb = {}  # label -> list of raw token strings
    cur_label = None
    cur_kind = None

    for raw in lines:
        line = strip_comment(raw)
        if not line:
            continue
        m_rad = re.match(r"^RADIX\s+(\d+)", line, re.IGNORECASE)
        if m_rad:
            radix = int(m_rad.group(1))
            continue

        # Check if line starts with a label (column 0 in raw)
        m_lbl = re.match(r"^([A-Za-z0-9_]+)\s+(FCB|FDB)\s+(.*)$", line, re.IGNORECASE)
        if m_lbl:
            cur_label = m_lbl.group(1).upper()
            cur_kind = m_lbl.group(2).upper()
            rest = m_lbl.group(3)
            if cur_kind == "FCB":
                labels_fcb[cur_label] = []
                for tok in rest.split(","):
                    tok = tok.strip()
                    if tok:
                        labels_fcb[cur_label].append(parse_asm_number(tok, radix) & 0xFF)
            else:
                labels_fdb[cur_label] = [t.strip() for t in rest.split(",") if t.strip()]
            continue

        m_cont = re.match(r"^(FCB|FDB)\s+(.*)$", line, re.IGNORECASE)
        if m_cont and cur_label:
            kind = m_cont.group(1).upper()
            rest = m_cont.group(2)
            if kind == "FCB" and cur_kind == "FCB":
                for tok in rest.split(","):
                    tok = tok.strip()
                    if tok:
                        labels_fcb[cur_label].append(parse_asm_number(tok, radix) & 0xFF)
            elif kind == "FDB" and cur_kind == "FDB":
                labels_fdb[cur_label].extend([t.strip() for t in rest.split(",") if t.strip()])
            continue

        # Any other label resets
        m_only_lbl = re.match(r"^([A-Za-z0-9_]+)\s*$", line)
        if m_only_lbl:
            cur_label = m_only_lbl.group(1).upper()
            cur_kind = None

    return labels_fdb, labels_fcb


def decode_williams_vertical_sprite(raw_bytes, h_bytes: int, w_cols: int):
    """
    Decode Williams Sinistar vertical-monitor sprite data.
    In Sinistar:
      - w_cols columns along S (horizontal, left-to-right: x = 0..w_cols-1)
      - h_bytes bytes per column along L (vertical, bottom-to-top: each byte = 2 pixels)
      - High nibble = even/lower L pixel, low nibble = odd/upper L pixel
    Returns (width, height, pixels) in standard top-to-bottom row-major order.
    """
    w = w_cols
    h = h_bytes * 2
    pixels = [0] * (w * h)
    for x in range(w):
        for lb in range(h_bytes):
            idx = x * h_bytes + lb
            b = raw_bytes[idx] if idx < len(raw_bytes) else 0
            hi = (b >> 4) & 0x0F
            lo = b & 0x0F
            # L=0 is bottom of sprite, L=h-1 is top of sprite
            y_hi = (h - 1) - (lb * 2)
            y_lo = (h - 1) - (lb * 2 + 1)
            if 0 <= y_hi < h:
                pixels[y_hi * w + x] = hi
            if 0 <= y_lo < h:
                pixels[y_lo * w + x] = lo
    return w, h, pixels


def parse_descriptor_list(fdb_tokens, stride=4):
    """Parse FDB $HHWW, DATA_LBL, CLIP_LBL, $CLCS ... entries."""
    out = []
    i = 0
    while i + 1 < len(fdb_tokens):
        dim = parse_asm_number(fdb_tokens[i], 16)
        h_bytes = (dim >> 8) & 0xFF
        w_cols = dim & 0xFF
        data_lbl = fdb_tokens[i + 1].upper()
        out.append((h_bytes, w_cols, data_lbl))
        i += stride
    return out


def parse_marquee_asm():
    path = os.path.join(REF, "MICA", "MARQUEE.ASM")
    with open(path, "r", encoding="latin-1") as f:
        lines = f.readlines()

    in_markey = False
    data = []
    for raw in lines:
        line = strip_comment(raw)
        if not line:
            continue
        if line.upper().startswith("MARKEY"):
            in_markey = True
            rest = re.sub(r"^MARKEY\s+FCB\s+", "", line, flags=re.IGNORECASE)
            for tok in rest.split(","):
                tok = tok.strip()
                if tok:
                    data.append(parse_asm_number(tok, 16) & 0xFF)
            continue
        if in_markey:
            m = re.match(r"^FCB\s+(.*)$", line, re.IGNORECASE)
            if m:
                for tok in m.group(1).split(","):
                    tok = tok.strip()
                    if tok:
                        data.append(parse_asm_number(tok, 16) & 0xFF)
            else:
                break

    # Decode MARKEY RLE columns ($26..$D0 -> 171 columns, max height ~72 px)
    # In MARQUEE.ASM:
    #   bit 7 (0x80) = last run in column
    #   bit 6 (0x40) = color (0=black, 1=red)
    #   bits 0..5 (0x3F) = length in vertical pixels (moving down from top)
    cols = []
    col = []
    for b in data:
        is_last = (b & 0x80) != 0
        is_red = (b & 0x40) != 0
        length = b & 0x3F
        col.extend([1 if is_red else 0] * length)
        if is_last:
            cols.append(col)
            col = []
    if col:
        cols.append(col)

    w = len(cols)
    h = max((len(c) for c in cols), default=0)
    # Pack into 1-bit bitmap (row-major)
    pixels = [0] * (w * h)
    for x, c in enumerate(cols):
        for y, v in enumerate(c):
            if v:
                pixels[y * w + x] = 1
    return w, h, pixels


def parse_speech_asm():
    path = os.path.join(REF, "SPEECH.ASM")
    with open(path, "r", encoding="latin-1") as f:
        lines = f.readlines()

    word_names = ["ROAR", "I", "AM", "SINISTAR", "COWARD", "RUN", "LIVE", "HUNGER", "BEWARE"]
    words = {name: [] for name in word_names}
    cur = None
    for raw in lines:
        line = strip_comment(raw)
        if not line:
            continue
        m_end = re.match(r"^([A-Za-z0-9_]+)_END\s+", line, re.IGNORECASE)
        if m_end:
            cur = None
            continue
        m_start = re.match(r"^([A-Za-z0-9_]+)\s+fcb\s+(.*)$", line, re.IGNORECASE)
        if m_start:
            lbl = m_start.group(1).upper()
            if lbl in words:
                cur = lbl
                for tok in m_start.group(2).split(","):
                    tok = tok.strip()
                    if tok:
                        words[cur].append(int(tok, 16) & 0xFF)
            else:
                cur = None
            continue
        if cur:
            m_fcb = re.match(r"^fcb\s+(.*)$", line, re.IGNORECASE)
            if m_fcb:
                for tok in m_fcb.group(1).split(","):
                    tok = tok.strip()
                    if tok:
                        words[cur].append(int(tok, 16) & 0xFF)
            else:
                # Stop if we hit another label/section
                if not line.startswith(";") and not line.upper().startswith("ORG"):
                    cur = None

    return words


def format_u8_array(data, indent="    ", per_line=24):
    lines = []
    for i in range(0, len(data), per_line):
        chunk = ", ".join(str(v) for v in data[i : i + per_line])
        lines.append(f"{indent}{chunk},")
    return "\n".join(lines)


def write_sprite_const(out, name, w, h, pixels):
    out.append(f"pub const {name}: Sprite = Sprite {{")
    out.append(f"    w: {w},")
    out.append(f"    h: {h},")
    out.append("    pixels: &[")
    out.append(format_u8_array(pixels, "        ", 24))
    out.append("    ],")
    out.append("};")
    out.append("")


def main():
    os.makedirs(SRC, exist_ok=True)
    fdb, fcb = parse_image_asm()

    out = []
    out.append("//! Authentic 1983 Williams Electronics Sinistar sprites & marquee.")
    out.append("//!")
    out.append("//! Auto-generated by `tools/extract_assets.py` directly from `reference/sinistar/`.")
    out.append("")
    out.append("#![allow(dead_code)]")
    out.append("")
    out.append("#[derive(Clone, Copy)]")
    out.append("pub struct Sprite {")
    out.append("    pub w: usize,")
    out.append("    pub h: usize,")
    out.append("    pub pixels: &'static [u8],")
    out.append("}")
    out.append("")

    # Build a flat byte buffer for IMAGE.ASM FCB data with label -> offset map
    # so mirrored *R Sinistar pieces (which point to the last column of *L and
    # are DMA-read backwards) resolve cleanly!
    flat_bytes = bytearray()
    label_offsets = {}
    radix = 16
    with open(os.path.join(REF, "SAM", "IMAGE.ASM"), "r", encoding="latin-1") as f:
        for raw in f:
            line = strip_comment(raw)
            if not line:
                continue
            m_rad = re.match(r"^RADIX\s+(\d+)", line, re.IGNORECASE)
            if m_rad:
                radix = int(m_rad.group(1))
                continue
            m_lbl = re.match(r"^([A-Za-z0-9_]+)\s+(FCB|FDB)\s+(.*)$", line, re.IGNORECASE)
            if m_lbl:
                lbl = m_lbl.group(1).upper()
                kind = m_lbl.group(2).upper()
                if kind == "FCB":
                    label_offsets[lbl] = len(flat_bytes)
                    for tok in m_lbl.group(3).split(","):
                        tok = tok.strip()
                        if tok:
                            flat_bytes.append(parse_asm_number(tok, radix) & 0xFF)
                continue
            m_cont = re.match(r"^FCB\s+(.*)$", line, re.IGNORECASE)
            if m_cont:
                for tok in m_cont.group(1).split(","):
                    tok = tok.strip()
                    if tok:
                        flat_bytes.append(parse_asm_number(tok, radix) & 0xFF)

    def get_sprite(hb, wc, lbl, mirrored=False):
        off = label_offsets[lbl]
        nbytes = hb * wc
        if not mirrored:
            raw = flat_bytes[off : off + nbytes]
            return decode_williams_vertical_sprite(raw, hb, wc)
        else:
            # *R label points to the last column (offset off); read wc columns backwards
            cols_raw = bytearray()
            for c in range(wc):
                col_off = off - c * hb
                cols_raw.extend(flat_bytes[col_off : col_off + hb])
            return decode_williams_vertical_sprite(cols_raw, hb, wc)

    # 1. Player ship (32 orientations)
    player_descs = parse_descriptor_list(fdb["IPLAYER"], stride=4)
    for idx, (hb, wc, lbl) in enumerate(player_descs):
        w, h, px = get_sprite(hb, wc, lbl)
        write_sprite_const(out, f"SPR_PLAYER_{idx}", w, h, px)
    out.append(f"pub const SPR_PLAYER: [Sprite; {len(player_descs)}] = [")
    out.append("    " + ", ".join(f"SPR_PLAYER_{i}" for i in range(len(player_descs))) + ",")
    out.append("];\n")

    # 2. Sinibombs (3 frames)
    sbomb_descs = parse_descriptor_list(fdb["ISBOMB"], stride=4)
    for idx, (hb, wc, lbl) in enumerate(sbomb_descs):
        w, h, px = get_sprite(hb, wc, lbl)
        write_sprite_const(out, f"SPR_SINIBOMB_{idx}", w, h, px)
    out.append(f"pub const SPR_SINIBOMB: [Sprite; {len(sbomb_descs)}] = [")
    out.append("    " + ", ".join(f"SPR_SINIBOMB_{i}" for i in range(len(sbomb_descs))) + ",")
    out.append("];\n")

    # 3. Planetoids (5 types)
    for i in range(1, 6):
        hb, wc, lbl = parse_descriptor_list(fdb[f"IPLAN{i}"], stride=4)[0]
        w, h, px = get_sprite(hb, wc, lbl)
        write_sprite_const(out, f"SPR_PLANET_{i - 1}", w, h, px)
    out.append("pub const SPR_PLANETS: [Sprite; 5] = [SPR_PLANET_0, SPR_PLANET_1, SPR_PLANET_2, SPR_PLANET_3, SPR_PLANET_4];\n")

    # 4. Workers (16 orientations)
    worker_descs = parse_descriptor_list(fdb["IWORKER"], stride=4)
    for idx, (hb, wc, lbl) in enumerate(worker_descs):
        w, h, px = get_sprite(hb, wc, lbl)
        write_sprite_const(out, f"SPR_WORKER_{idx}", w, h, px)
    out.append(f"pub const SPR_WORKER: [Sprite; {len(worker_descs)}] = [")
    out.append("    " + ", ".join(f"SPR_WORKER_{i}" for i in range(len(worker_descs))) + ",")
    out.append("];\n")

    # 5. Warrior body + turret (16 orientations)
    hb, wc, lbl = parse_descriptor_list(fdb["IWARRIO"], stride=4)[0]
    w, h, px = get_sprite(hb, wc, lbl)
    write_sprite_const(out, "SPR_WARRIOR", w, h, px)

    turret_descs = parse_descriptor_list(fdb["ITURRET"], stride=4)
    for idx, (hb, wc, lbl) in enumerate(turret_descs):
        w, h, px = get_sprite(hb, wc, lbl)
        write_sprite_const(out, f"SPR_TURRET_{idx}", w, h, px)
    out.append(f"pub const SPR_TURRET: [Sprite; {len(turret_descs)}] = [")
    out.append("    " + ", ".join(f"SPR_TURRET_{i}" for i in range(len(turret_descs))) + ",")
    out.append("];\n")

    # 6. Sinistar 20 pieces (exact order & offsets from SAMTABLE.ASM PIECETB)
    # Note: *R pieces are horizontally mirrored DMA reads from the last column of *L
    piece_table = [
        ("S1L", 0x27, 0x0B, False),
        ("S1R", 0x27, 0x17, True),
        ("S2L", 0x25, 0x04, False),
        ("S3L", 0x17, 0x00, False),
        ("S2R", 0x25, 0x22, True),
        ("S3R", 0x17, 0x24, True),
        ("S4R", 0x0E, 0x24, True),
        ("S4L", 0x0E, 0x00, False),
        ("S5L", 0x02, 0x04, False),
        ("S6L", 0x00, 0x11, False),
        ("S6R", 0x00, 0x17, True),
        ("S5R", 0x02, 0x20, True),
        # Face pieces (after ALIVE marker)
        ("JAWR", 0x06, 0x1C, True),
        ("CHEEKL", 0x10, 0x09, False),
        ("CHIN", 0x06, 0x15, False),
        ("JAWL", 0x06, 0x0D, False),
        ("EYEL", 0x18, 0x09, False),
        ("CHEEKR", 0x10, 0x1B, True),
        ("EYER", 0x18, 0x16, True),
        ("NEZ", 0x10, 0x13, False),
    ]
    SINI_W = 0x31  # 49
    SINI_H = 0x1A * 2  # 52
    out.append("pub const SINISTAR_W: usize = 49;")
    out.append("pub const SINISTAR_H: usize = 52;\n")
    out.append("#[derive(Clone, Copy)]")
    out.append("pub struct SinistarPiece {")
    out.append("    pub x: usize,")
    out.append("    pub y: usize,")
    out.append("    pub sprite: Sprite,")
    out.append("}\n")

    piece_consts = []
    # Also preview assembled Sinistar to verify
    preview = [[0] * SINI_W for _ in range(SINI_H)]
    for idx, (pname, l_off, s_off, mirrored) in enumerate(piece_table):
        hb, wc, lbl = parse_descriptor_list(fdb[pname], stride=4)[0]
        w, h, px = get_sprite(hb, wc, lbl, mirrored=mirrored)
        # Convert bottom-up L offset to top-down Y coordinate inside 49x52 Sinistar box
        top_y = SINI_H - (l_off + h)
        if top_y < 0:
            top_y = 0
        cname = f"SPR_SINI_PIECE_{idx}"
        write_sprite_const(out, cname, w, h, px)
        piece_consts.append((s_off, top_y, cname))
        for py in range(h):
            for px_i in range(w):
                c = px[py * w + px_i]
                if c != 0 and 0 <= top_y + py < SINI_H and 0 <= s_off + px_i < SINI_W:
                    preview[top_y + py][s_off + px_i] = c

    out.append(f"pub const SINISTAR_PIECES: [SinistarPiece; {len(piece_consts)}] = [")
    for sx, sy, cname in piece_consts:
        out.append(f"    SinistarPiece {{ x: {sx}, y: {sy}, sprite: {cname} }},")
    out.append("];\n")

    # 7. Sinistar animated eyes & mouth (3 frames each, from ANIMTBL)
    # AMOUT1..3 at L=0x06, S=0x0C; AEYE1..3 at L=0x1A, S=0x0C
    for kind, prefix, l_off, s_off in [("MOUTH", "AMOUT", 0x06, 0x0C), ("EYES", "AEYE", 0x1A, 0x0C)]:
        names = []
        for idx in range(1, 4):
            hb, wc, lbl = parse_descriptor_list(fdb[f"{prefix}{idx}"], stride=2)[0]
            w, h, px = decode_williams_vertical_sprite(fcb[lbl], hb, wc)
            top_y = SINI_H - (l_off + h)
            cname = f"SPR_SINI_{kind}_{idx - 1}"
            write_sprite_const(out, cname, w, h, px)
            names.append((s_off, top_y, cname))
        out.append(f"pub const SINISTAR_{kind}_ANIM: [SinistarPiece; 3] = [")
        for sx, sy, cname in names:
            out.append(f"    SinistarPiece {{ x: {sx}, y: {sy}, sprite: {cname} }},")
        out.append("];\n")

    # 8. Shots, crystals, fragments, explosions
    shot_descs = parse_descriptor_list(fdb["IPLSHOT"], stride=4)
    for idx, (hb, wc, lbl) in enumerate(shot_descs):
        w, h, px = decode_williams_vertical_sprite(fcb[lbl], hb, wc)
        write_sprite_const(out, f"SPR_PLSHOT_{idx}", w, h, px)
    out.append(f"pub const SPR_PLSHOT: [Sprite; {len(shot_descs)}] = [")
    out.append("    " + ", ".join(f"SPR_PLSHOT_{i}" for i in range(len(shot_descs))) + ",")
    out.append("];\n")

    hb, wc, lbl = parse_descriptor_list(fdb["ICRYSTA"], stride=4)[0]
    w, h, px = decode_williams_vertical_sprite(fcb[lbl], hb, wc)
    write_sprite_const(out, "SPR_CRYSTAL", w, h, px)

    wshot_descs = parse_descriptor_list(fdb["IWARRSH"], stride=4)
    for idx, (hb, wc, lbl) in enumerate(wshot_descs):
        w, h, px = decode_williams_vertical_sprite(fcb[lbl], hb, wc)
        write_sprite_const(out, f"SPR_WARRSHOT_{idx}", w, h, px)
    out.append(f"pub const SPR_WARRSHOT: [Sprite; {len(wshot_descs)}] = [")
    out.append("    " + ", ".join(f"SPR_WARRSHOT_{i}" for i in range(len(wshot_descs))) + ",")
    out.append("];\n")

    explo_descs = parse_descriptor_list(fdb["IEXPLO"], stride=4)
    for idx, (hb, wc, lbl) in enumerate(explo_descs):
        w, h, px = decode_williams_vertical_sprite(fcb[lbl], hb, wc)
        write_sprite_const(out, f"SPR_EXPLO_{idx}", w, h, px)
    out.append(f"pub const SPR_EXPLO: [Sprite; {len(explo_descs)}] = [")
    out.append("    " + ", ".join(f"SPR_EXPLO_{i}" for i in range(len(explo_descs))) + ",")
    out.append("];\n")

    pfrag_descs = parse_descriptor_list(fdb["IPLANFR"], stride=4)
    for idx, (hb, wc, lbl) in enumerate(pfrag_descs):
        w, h, px = decode_williams_vertical_sprite(fcb[lbl], hb, wc)
        write_sprite_const(out, f"SPR_PLANFRAG_{idx}", w, h, px)
    out.append(f"pub const SPR_PLANFRAG: [Sprite; {len(pfrag_descs)}] = [")
    out.append("    " + ", ".join(f"SPR_PLANFRAG_{i}" for i in range(len(pfrag_descs))) + ",")
    out.append("];\n")

    # 9. Marquee logo from MARQUEE.ASM
    mw, mh, mpx = parse_marquee_asm()
    write_sprite_const(out, "SPR_MARQUEE", mw, mh, mpx)

    # 10. Clean Williams-style 5x7 arcade bitmap font
    out.append("""/// Authentic Williams-style 5x7 arcade bitmap font.
pub fn font57_glyph(ch: char) -> (usize, [u8; 7]) {
    match ch.to_ascii_uppercase() {
        '0' => (6, [0x1C, 0x22, 0x26, 0x2A, 0x32, 0x22, 0x1C]),
        '1' => (6, [0x08, 0x18, 0x08, 0x08, 0x08, 0x08, 0x1C]),
        '2' => (6, [0x1C, 0x22, 0x02, 0x0C, 0x10, 0x20, 0x3E]),
        '3' => (6, [0x3E, 0x04, 0x08, 0x0C, 0x02, 0x22, 0x1C]),
        '4' => (6, [0x04, 0x0C, 0x14, 0x24, 0x3E, 0x04, 0x04]),
        '5' => (6, [0x3E, 0x20, 0x3C, 0x02, 0x02, 0x22, 0x1C]),
        '6' => (6, [0x0C, 0x10, 0x20, 0x3C, 0x22, 0x22, 0x1C]),
        '7' => (6, [0x3E, 0x02, 0x04, 0x08, 0x10, 0x10, 0x10]),
        '8' => (6, [0x1C, 0x22, 0x22, 0x1C, 0x22, 0x22, 0x1C]),
        '9' => (6, [0x1C, 0x22, 0x22, 0x1E, 0x02, 0x04, 0x18]),
        'A' => (6, [0x1C, 0x22, 0x22, 0x3E, 0x22, 0x22, 0x22]),
        'B' => (6, [0x3C, 0x22, 0x22, 0x3C, 0x22, 0x22, 0x3C]),
        'C' => (6, [0x1C, 0x22, 0x20, 0x20, 0x20, 0x22, 0x1C]),
        'D' => (6, [0x38, 0x24, 0x22, 0x22, 0x22, 0x24, 0x38]),
        'E' => (6, [0x3E, 0x20, 0x20, 0x3C, 0x20, 0x20, 0x3E]),
        'F' => (6, [0x3E, 0x20, 0x20, 0x3C, 0x20, 0x20, 0x20]),
        'G' => (6, [0x1C, 0x22, 0x20, 0x2E, 0x22, 0x22, 0x1E]),
        'H' => (6, [0x22, 0x22, 0x22, 0x3E, 0x22, 0x22, 0x22]),
        'I' => (6, [0x1C, 0x08, 0x08, 0x08, 0x08, 0x08, 0x1C]),
        'J' => (6, [0x0E, 0x04, 0x04, 0x04, 0x04, 0x24, 0x18]),
        'K' => (6, [0x22, 0x24, 0x28, 0x30, 0x28, 0x24, 0x22]),
        'L' => (6, [0x20, 0x20, 0x20, 0x20, 0x20, 0x20, 0x3E]),
        'M' => (6, [0x22, 0x36, 0x2A, 0x2A, 0x22, 0x22, 0x22]),
        'N' => (6, [0x22, 0x32, 0x2A, 0x26, 0x22, 0x22, 0x22]),
        'O' => (6, [0x1C, 0x22, 0x22, 0x22, 0x22, 0x22, 0x1C]),
        'P' => (6, [0x3C, 0x22, 0x22, 0x3C, 0x20, 0x20, 0x20]),
        'Q' => (6, [0x1C, 0x22, 0x22, 0x22, 0x2A, 0x24, 0x1A]),
        'R' => (6, [0x3C, 0x22, 0x22, 0x3C, 0x28, 0x24, 0x22]),
        'S' => (6, [0x1E, 0x20, 0x20, 0x1C, 0x02, 0x02, 0x3C]),
        'T' => (6, [0x3E, 0x08, 0x08, 0x08, 0x08, 0x08, 0x08]),
        'U' => (6, [0x22, 0x22, 0x22, 0x22, 0x22, 0x22, 0x1C]),
        'V' => (6, [0x22, 0x22, 0x22, 0x22, 0x22, 0x14, 0x08]),
        'W' => (6, [0x22, 0x22, 0x22, 0x2A, 0x2A, 0x36, 0x22]),
        'X' => (6, [0x22, 0x22, 0x14, 0x08, 0x14, 0x22, 0x22]),
        'Y' => (6, [0x22, 0x22, 0x14, 0x08, 0x08, 0x08, 0x08]),
        'Z' => (6, [0x3E, 0x02, 0x04, 0x08, 0x10, 0x20, 0x3E]),
        '-' => (6, [0x00, 0x00, 0x00, 0x3E, 0x00, 0x00, 0x00]),
        ':' => (4, [0x00, 0x04, 0x00, 0x00, 0x00, 0x04, 0x00]),
        '.' => (4, [0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x04]),
        ',' => (4, [0x00, 0x00, 0x00, 0x00, 0x00, 0x04, 0x08]),
        '!' => (4, [0x04, 0x04, 0x04, 0x04, 0x04, 0x00, 0x04]),
        '/' => (6, [0x02, 0x04, 0x08, 0x10, 0x20, 0x00, 0x00]),
        '(' => (4, [0x02, 0x04, 0x08, 0x08, 0x08, 0x04, 0x02]),
        ')' => (4, [0x08, 0x04, 0x02, 0x02, 0x02, 0x04, 0x08]),
        '>' => (6, [0x20, 0x18, 0x0C, 0x06, 0x0C, 0x18, 0x20]),
        '<' => (6, [0x02, 0x0C, 0x18, 0x30, 0x18, 0x0C, 0x02]),
        '%' => (6, [0x22, 0x24, 0x08, 0x10, 0x22, 0x00, 0x00]),
        '+' => (6, [0x00, 0x08, 0x08, 0x3E, 0x08, 0x08, 0x00]),
        '*' => (6, [0x00, 0x2A, 0x1C, 0x3E, 0x1C, 0x2A, 0x00]),
        ' ' => (4, [0x00; 7]),
        _ => (4, [0x00; 7]),
    }
}
""")

    sprites_path = os.path.join(SRC, "sprites.rs")
    with open(sprites_path, "w", encoding="utf-8") as f:
        f.write("\n".join(out))
    print(f"Wrote {sprites_path} ({len(player_descs)} player frames, {len(worker_descs)} worker frames, {len(piece_consts)} Sinistar pieces, marquee {mw}x{mh})")

    # Extract CVSD speech ROM data
    words = parse_speech_asm()
    sp = []
    sp.append("//! Authentic 1983 Williams Electronics Sinistar HC-55516 CVSD speech ROM data.")
    sp.append("//!")
    sp.append("//! Auto-generated by `tools/extract_assets.py` directly from `reference/sinistar/SPEECH.ASM`.")
    sp.append("")
    sp.append("#![allow(dead_code)]")
    sp.append("")
    total_bytes = 0
    for name, data in words.items():
        total_bytes += len(data)
        sp.append(f"pub const CVSD_{name}: &[u8] = &[")
        sp.append(format_u8_array(data, "    ", 24))
        sp.append("];\n")
    speech_path = os.path.join(SRC, "speech_data.rs")
    with open(speech_path, "w", encoding="utf-8") as f:
        f.write("\n".join(sp))
    print(f"Wrote {speech_path} ({total_bytes} CVSD bytes across {len(words)} words)")

    # Print ASCII preview of Sinistar skull to verify piece alignment!
    print("\n--- Sinistar Assembled Preview (49x52, every 2nd row) ---")
    chars = " .:-=+*#%@&$XMW#"
    for y in range(0, SINI_H, 2):
        print("".join(chars[c] for c in preview[y]))


if __name__ == "__main__":
    main()
