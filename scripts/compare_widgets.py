#!/usr/bin/env python3
# Copyright 2026, RenkuOS Contributors.
# SPDX-License-Identifier: MIT
"""Per-widget pixel-by-pixel diff table and contact-sheet generator."""
import os
import sys
import numpy as np
from PIL import Image, ImageDraw

WIDGETS = [
    ("button_standard",      10,  10, 111, 44),
    ("button_default",      135,  10, 117, 50),
    ("button_pressed",      265,  10, 111, 44),
    ("button_focused",      390,  10, 111, 44),
    ("button_disabled",     515,  10, 111, 44),
    ("checkbox_off",         10,  75,  20, 20),
    ("checkbox_on",          45,  75,  20, 20),
    ("checkbox_disabled_on", 80,  75,  20, 20),
    ("radio_off",           130,  75,  20, 20),
    ("radio_on",            165,  75,  20, 20),
    ("radio_disabled_on",   200,  75,  20, 20),
    ("slider_65",            10, 115, 300, 24),
    ("slider_disabled",     330, 115, 300, 24),
    ("statusbar_0",          10, 155, 300, 29),
    ("statusbar_68",        330, 155, 300, 29),
    ("statusbar_100",        10, 195, 300, 29),
    ("tab_active",           10, 240, 140, 36),
    ("tab_inactive",        170, 240, 140, 36),
    ("menufield_normal",     10, 295, 220, 34),
    ("menufield_disabled",  250, 295, 220, 34),
    ("textcontrol_normal",   10, 345, 300, 32),
    ("textcontrol_focused", 330, 345, 300, 32),
    ("textcontrol_disabled", 10, 390, 300, 32),
    ("separator_horizontal",330, 405, 220,  2),
    ("separator_vertical",  570, 390,   2, 60),
    ("menubar_normal",       10, 440, 300, 28),
    ("groupframe_box",      330, 440, 220, 60),
    ("splitter_vertical",   590, 440,   7, 60),
    ("splitter_horizontal",  10, 485, 120,  7),
    ("scrollview_fancy",     10, 515, 180, 60),
    ("scrollview_focused",  210, 515, 180, 60),
    ("slider_fill_blue",    410, 515, 300, 24),
]


def main():
    if len(sys.argv) != 4:
        print("Usage: compare_widgets.py <goldens_dir> <gpui_sheet.ppm> <out_sheet.png>")
        sys.exit(1)

    golden_dir, gpui_path, out_png = sys.argv[1], sys.argv[2], sys.argv[3]
    sheet = Image.open(gpui_path).convert("RGB")

    scale = 2
    label_w = 210
    col_w = 310 * scale
    row_pad = 10
    rows_rendered = []

    print(f"{'Widget':<22} {'Size':<9} {'MAE':>6} {'RMSE':>6} {'Exact':>7} {'<=2':>7} {'<=5':>7}")
    print("-" * 70)

    total_mae = []
    for name, x, y, w, h in WIDGETS:
        g_path = os.path.join(golden_dir, f"{name}.ppm")
        nat = Image.open(g_path).convert("RGB")
        gpu = sheet.crop((x, y, x + w, y + h))

        a = np.asarray(nat, dtype=np.float32)
        b = np.asarray(gpu, dtype=np.float32)
        diff = np.abs(a - b)
        max_ch = diff.max(axis=2)

        mae = float(diff.mean())
        rmse = float(np.sqrt(np.mean((a - b) ** 2)))
        exact = float(np.mean(max_ch == 0) * 100.0)
        w2 = float(np.mean(max_ch <= 2) * 100.0)
        w5 = float(np.mean(max_ch <= 5) * 100.0)
        total_mae.append(mae)

        print(f"{name:<22} {w}x{h:<5} {mae:6.2f} {rmse:6.2f} {exact:6.1f}% {w2:6.1f}% {w5:6.1f}%")

        # Amplified 6x heatmap
        heat = (a * 0.35).astype(np.uint8)
        amp = np.clip(max_ch * 6, 0, 255).astype(np.uint8)
        mask = max_ch > 2
        heat[mask, 0] = np.maximum(heat[mask, 0], amp[mask])
        heat[mask, 1] = (heat[mask, 1] * 0.15).astype(np.uint8)
        heat[mask, 2] = (heat[mask, 2] * 0.15).astype(np.uint8)

        nat_z = nat.resize((w * scale, h * scale), Image.NEAREST)
        gpu_z = gpu.resize((w * scale, h * scale), Image.NEAREST)
        heat_z = Image.fromarray(heat).resize((w * scale, h * scale), Image.NEAREST)
        rows_rendered.append((name, f"MAE={mae:.1f} <=5={w5:.0f}%", nat_z, gpu_z, heat_z))

    print("-" * 70)
    print(f"{'AVERAGE':<22} {'':<9} {np.mean(total_mae):6.2f}")

    # Compose contact sheet
    total_h = 36 + sum(max(r[2].height, 36) + row_pad for r in rows_rendered)
    total_w = label_w + col_w * 3 + 24
    canvas = Image.new("RGB", (total_w, total_h), (28, 30, 34))
    draw = ImageDraw.Draw(canvas)
    draw.text((10, 10), "Widget / Score", fill=(220, 220, 220))
    draw.text((label_w, 10), "Native C++ (2x)", fill=(160, 220, 255))
    draw.text((label_w + col_w + 8, 10), "GPUI renku-kit (2x)", fill=(160, 255, 180))
    draw.text((label_w + col_w * 2 + 16, 10), "6x Diff Heatmap", fill=(255, 160, 160))

    cy = 36
    for name, score, nat_z, gpu_z, heat_z in rows_rendered:
        rh = max(nat_z.height, 36)
        draw.text((10, cy + 4), name, fill=(240, 240, 240))
        draw.text((10, cy + 18), score, fill=(180, 180, 180))
        canvas.paste(nat_z, (label_w, cy))
        canvas.paste(gpu_z, (label_w + col_w + 8, cy))
        canvas.paste(heat_z, (label_w + col_w * 2 + 16, cy))
        cy += rh + row_pad

    canvas.save(out_png)
    print(f"Saved contact sheet: {out_png}")


if __name__ == "__main__":
    main()
