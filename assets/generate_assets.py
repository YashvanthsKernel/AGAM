#!/usr/bin/env python3
"""Clean-room procedural asset generator for Agam.

Generates original minimalist acoustic-wave icons (SVG + 32x32 RGBA PNG)
and gentle synthesized WAV sound cues using only the Python standard library.
No external assets are referenced or copied.

PNG files use standard PNG framing with filter type 0 (None) and zlib level 0
(stored DEFLATE blocks), making them 100% spec-compliant while remaining trivially
decodable by Agam's zero-dependency icon loader in `crates/agam-ui/src/icons.rs`.
"""

from __future__ import annotations

import math
import os
import struct
import wave
import zlib
from pathlib import Path

ROOT = Path(__file__).resolve().parent
ICONS_DIR = ROOT / "icons"
SOUNDS_DIR = ROOT / "sounds"


def clamp_u8(v: float) -> int:
    return max(0, min(255, int(round(v))))


def lerp(a: float, b: float, t: float) -> float:
    return a + (b - a) * t


def blend_pixel(buf: bytearray, w: int, h: int, x: int, y: int, r: float, g: float, b: float, a: float) -> None:
    if x < 0 or y < 0 or x >= w or y >= h or a <= 0.0:
        return
    a = min(1.0, a)
    idx = (y * w + x) * 4
    dr, dg, db, da = buf[idx] / 255.0, buf[idx + 1] / 255.0, buf[idx + 2] / 255.0, buf[idx + 3] / 255.0
    out_a = a + da * (1.0 - a)
    if out_a <= 1e-6:
        return
    out_r = (r * a + dr * da * (1.0 - a)) / out_a
    out_g = (g * a + dg * da * (1.0 - a)) / out_a
    out_b = (b * a + db * da * (1.0 - a)) / out_a
    buf[idx] = clamp_u8(out_r * 255.0)
    buf[idx + 1] = clamp_u8(out_g * 255.0)
    buf[idx + 2] = clamp_u8(out_b * 255.0)
    buf[idx + 3] = clamp_u8(out_a * 255.0)


def sd_round_rect(px: float, py: float, cx: float, cy: float, hw: float, hh: float, r: float) -> float:
    qx = abs(px - cx) - hw + r
    qy = abs(py - cy) - hh + r
    return math.hypot(max(qx, 0.0), max(qy, 0.0)) + min(max(qx, qy), 0.0) - r


def sd_capsule_v(px: float, py: float, cx: float, cy: float, half_len: float, radius: float) -> float:
    dy = max(0.0, abs(py - cy) - half_len)
    return math.hypot(px - cx, dy) - radius


def coverage(sd: float, aa: float = 1.0) -> float:
    return max(0.0, min(1.0, 0.5 - sd / aa))


def hex_rgb(s: str) -> tuple[float, float, float]:
    s = s.lstrip("#")
    return (int(s[0:2], 16) / 255.0, int(s[2:4], 16) / 255.0, int(s[4:6], 16) / 255.0)


def write_png_rgba(path: Path, width: int, height: int, rgba: bytes) -> None:
    def chunk(tag: bytes, data: bytes) -> bytes:
        crc = zlib.crc32(tag + data) & 0xFFFFFFFF
        return struct.pack(">I", len(data)) + tag + data + struct.pack(">I", crc)

    raw = bytearray()
    stride = width * 4
    for y in range(height):
        raw.append(0)  # filter type 0 (None)
        raw.extend(rgba[y * stride : (y + 1) * stride])

    ihdr = struct.pack(">IIBBBBB", width, height, 8, 6, 0, 0, 0)
    idat = zlib.compress(bytes(raw), level=0)
    png = b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", ihdr) + chunk(b"IDAT", idat) + chunk(b"IEND", b"")
    path.write_bytes(png)


def render_tray_icon(
    path: Path,
    bg_hex: str,
    border_hex: str,
    bar_hex: str,
    accent_hex: str,
    bar_heights: list[float],
    ring_alpha: float = 0.0,
) -> None:
    w = h = 32
    buf = bytearray(w * h * 4)
    bg = hex_rgb(bg_hex)
    border = hex_rgb(border_hex)
    bar = hex_rgb(bar_hex)
    accent = hex_rgb(accent_hex)

    cx, cy = 16.0, 16.0
    for y in range(h):
        for x in range(w):
            px, py = x + 0.5, y + 0.5
            # Outer soft squircle badge
            d_bg = sd_round_rect(px, py, cx, cy, 13.8, 13.8, 8.2)
            a_bg = coverage(d_bg)
            if a_bg > 0.0:
                t = py / h
                r = lerp(bg[0] * 1.15, bg[0] * 0.85, t)
                g = lerp(bg[1] * 1.15, bg[1] * 0.85, t)
                b = lerp(bg[2] * 1.15, bg[2] * 0.85, t)
                blend_pixel(buf, w, h, x, y, r, g, b, a_bg)

            # Subtle border stroke
            d_ring = abs(d_bg + 1.0) - 0.8
            a_ring = coverage(d_ring)
            if a_ring > 0.0:
                blend_pixel(buf, w, h, x, y, border[0], border[1], border[2], a_ring * max(0.55, ring_alpha))

            # Five original acoustic wave bars
            xs = [8.0, 12.0, 16.0, 20.0, 24.0]
            for i, (bx, half_h) in enumerate(zip(xs, bar_heights)):
                d_bar = sd_capsule_v(px, py, bx, cy, half_h, 1.35)
                a_bar = coverage(d_bar)
                if a_bar > 0.0:
                    col = accent if i == 2 else bar
                    blend_pixel(buf, w, h, x, y, col[0], col[1], col[2], a_bar)

    write_png_rgba(path, w, h, bytes(buf))


def render_svg_icon(path: Path) -> None:
    svg = """<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 128 128" width="128" height="128" role="img" aria-label="Agam acoustic emblem">
  <defs>
    <linearGradient id="agamBg" x1="0" y1="0" x2="0" y2="1">
      <stop offset="0%" stop-color="#1E293B"/>
      <stop offset="100%" stop-color="#0F172A"/>
    </linearGradient>
    <linearGradient id="agamWave" x1="0" y1="0" x2="0" y2="1">
      <stop offset="0%" stop-color="#34D399"/>
      <stop offset="100%" stop-color="#22D3EE"/>
    </linearGradient>
  </defs>
  <rect x="8" y="8" width="112" height="112" rx="32" fill="url(#agamBg)" stroke="#334155" stroke-width="4"/>
  <g stroke-linecap="round">
    <line x1="34" y1="54" x2="34" y2="74" stroke="#38BDF8" stroke-width="9"/>
    <line x1="49" y1="40" x2="49" y2="88" stroke="#22D3EE" stroke-width="9"/>
    <line x1="64" y1="26" x2="64" y2="102" stroke="url(#agamWave)" stroke-width="10"/>
    <line x1="79" y1="42" x2="79" y2="86" stroke="#22D3EE" stroke-width="9"/>
    <line x1="94" y1="56" x2="94" y2="72" stroke="#38BDF8" stroke-width="9"/>
  </g>
</svg>
"""
    path.write_text(svg, encoding="utf-8")


def write_wav_mono(path: Path, samples: list[float], sample_rate: int = 44100) -> None:
    frames = bytearray()
    for s in samples:
        s = max(-0.98, min(0.98, s))
        frames.extend(struct.pack("<h", int(round(s * 32767.0))))
    with wave.open(str(path), "wb") as wf:
        wf.setnchannels(1)
        wf.setsampwidth(2)
        wf.setframerate(sample_rate)
        wf.writeframes(bytes(frames))


def synth_tone_segment(freq: float, dur_s: float, sr: int, amp: float, harmonic: float = 0.12) -> list[float]:
    n = max(1, int(round(dur_s * sr)))
    out = []
    for i in range(n):
        t = i / sr
        env = math.sin(math.pi * (i / max(1, n - 1))) ** 0.75
        val = math.sin(2.0 * math.pi * freq * t) + harmonic * math.sin(4.0 * math.pi * freq * t)
        out.append(val * amp * env)
    return out


def generate_sounds() -> None:
    sr = 44100

    # start.wav: soft rising minor-free fifth chime (E5 -> B5), ~115 ms
    start = synth_tone_segment(659.25, 0.055, sr, 0.24) + synth_tone_segment(987.77, 0.060, sr, 0.22)
    write_wav_mono(SOUNDS_DIR / "start.wav", start, sr)

    # stop.wav: gentle descending chime (B5 -> E5), ~115 ms
    stop = synth_tone_segment(987.77, 0.052, sr, 0.20) + synth_tone_segment(659.25, 0.063, sr, 0.18)
    write_wav_mono(SOUNDS_DIR / "stop.wav", stop, sr)

    # paste.wav: crisp single warm tick (A5), ~85 ms
    paste = synth_tone_segment(880.0, 0.085, sr, 0.16, harmonic=0.08)
    write_wav_mono(SOUNDS_DIR / "paste.wav", paste, sr)

    # error.wav: muted low double pulse (A3 -> F#3), ~170 ms
    gap = [0.0] * int(0.024 * sr)
    error = (
        synth_tone_segment(220.0, 0.068, sr, 0.22, harmonic=0.18)
        + gap
        + synth_tone_segment(185.0, 0.078, sr, 0.20, harmonic=0.18)
    )
    write_wav_mono(SOUNDS_DIR / "error.wav", error, sr)


def main() -> None:
    os.makedirs(ICONS_DIR, exist_ok=True)
    os.makedirs(SOUNDS_DIR, exist_ok=True)

    render_svg_icon(ICONS_DIR / "agam.svg")
    render_tray_icon(
        ICONS_DIR / "agam-tray-idle.png",
        bg_hex="#1E293B",
        border_hex="#475569",
        bar_hex="#94A3B8",
        accent_hex="#22D3EE",
        bar_heights=[1.8, 4.2, 6.2, 3.6, 1.8],
        ring_alpha=0.70,
    )
    render_tray_icon(
        ICONS_DIR / "agam-tray-listening.png",
        bg_hex="#0F2A24",
        border_hex="#34D399",
        bar_hex="#2DD4BF",
        accent_hex="#6EE7B7",
        bar_heights=[3.0, 6.5, 8.8, 6.2, 3.0],
        ring_alpha=0.95,
    )
    render_tray_icon(
        ICONS_DIR / "agam-tray-processing.png",
        bg_hex="#2B2112",
        border_hex="#FBBF24",
        bar_hex="#F59E0B",
        accent_hex="#FDE68A",
        bar_heights=[2.4, 2.4, 6.8, 2.4, 2.4],
        ring_alpha=0.95,
    )

    generate_sounds()
    print("Generated Agam clean-room assets in", ROOT)


if __name__ == "__main__":
    main()
