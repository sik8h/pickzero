#!/usr/bin/env python3
"""PickZero 자체 제작 아이콘 생성기.

외부 이미지·글꼴·상표를 쓰지 않고 PIL 도형만으로 그린다.
모티프: 둥근 사각형(파랑->청록 그라데이션) 위에 중앙 허브 노드와
주변 업체 노드 4개를 연결선으로 이은 형태. 아이콘 저작권은
프로젝트 자체 코드와 같은 MIT License다 (루트 LICENSE 참조).

사용법:
    python3 app/tools/generate_icon.py [--out DIR]
기본 출력: app/src-tauri/icons/ (50개 생성: 루트 17개·iOS 18개·
Android PNG 15개. Android XML 2개(ic_launcher.xml·
ic_launcher_background.xml)는 생성하지 않으며 저장소에 이미 있다)
의존성: Pillow
"""
import argparse
import math
from pathlib import Path

from PIL import Image, ImageDraw

S = 2048  # 슈퍼샘플링 캔버스 (축소해 안티앨리어싱)
TOP = (29, 78, 216)      # #1d4ed8
BOTTOM = (8, 145, 178)   # #0891b2
NODE_COLORS = [(245, 158, 11), (52, 211, 153), (244, 114, 182), (250, 204, 21)]


def gradient(size):
    small = 256
    img = Image.new("RGB", (small, small))
    px = img.load()
    for y in range(small):
        t = y / (small - 1)
        # 대각선 느낌을 위해 x 방향 비중을 섞는다
        for x in range(small):
            u = 0.65 * t + 0.35 * (x / (small - 1))
            px[x, y] = tuple(round(TOP[i] + (BOTTOM[i] - TOP[i]) * u) for i in range(3))
    return img.resize((size, size), Image.BILINEAR)


def draw_motif(draw, cx, cy, scale):
    """중앙 허브 + 주변 노드 4개. scale=모티프 반지름(px)."""
    nodes = []
    for i in range(4):
        ang = math.radians(45 + 90 * i)
        nodes.append((cx + scale * math.cos(ang), cy + scale * math.sin(ang)))
    line_w = max(8, int(scale * 0.16))
    for nx, ny in nodes:
        draw.line([cx, cy, nx, ny], fill=(255, 255, 255, 190), width=line_w)
    node_r = scale * 0.30
    ring = max(6, int(scale * 0.07))
    for (nx, ny), color in zip(nodes, NODE_COLORS):
        draw.ellipse([nx - node_r, ny - node_r, nx + node_r, ny + node_r],
                     fill=color + (255,), outline=(255, 255, 255, 255), width=ring)
    hub_r = scale * 0.42
    draw.ellipse([cx - hub_r, cy - hub_r, cx + hub_r, cy + hub_r],
                 fill=(255, 255, 255, 255))
    inner_r = hub_r * 0.52
    draw.ellipse([cx - inner_r, cy - inner_r, cx + inner_r, cy + inner_r],
                 fill=TOP + (255,))


def master(rounded=True):
    img = Image.new("RGBA", (S, S), (0, 0, 0, 0))
    bg = gradient(S).convert("RGBA")
    if rounded:
        mask = Image.new("L", (S, S), 0)
        ImageDraw.Draw(mask).rounded_rectangle([0, 0, S - 1, S - 1],
                                               radius=int(S * 0.22), fill=255)
        img.paste(bg, (0, 0), mask)
    else:
        img.paste(bg, (0, 0))
    draw_motif(ImageDraw.Draw(img), S / 2, S / 2, S * 0.30)
    return img


def foreground():
    """Android 적응형 아이콘 전경: 투명 배경 + 안전 영역 안 모티프."""
    img = Image.new("RGBA", (S, S), (0, 0, 0, 0))
    draw_motif(ImageDraw.Draw(img), S / 2, S / 2, S * 0.24)
    return img


def round_icon(square):
    mask = Image.new("L", (S, S), 0)
    ImageDraw.Draw(mask).ellipse([0, 0, S - 1, S - 1], fill=255)
    img = Image.new("RGBA", (S, S), (0, 0, 0, 0))
    img.paste(square, (0, 0), mask)
    return img


def save(img, path, size):
    path.parent.mkdir(parents=True, exist_ok=True)
    img.resize((size, size), Image.LANCZOS).save(path)
    print("wrote", path, f"{size}x{size}")


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--out", default=str(Path(__file__).resolve().parent.parent
                                         / "src-tauri" / "icons"))
    out = Path(ap.parse_args().out)
    icon = master(rounded=True)
    square = master(rounded=False)
    fg = foreground()
    rnd = round_icon(square)

    # Tauri 번들 (tauri.conf.json bundle.icon) + Windows 스토어 로고
    for name, size in [("32x32.png", 32), ("64x64.png", 64),
                       ("128x128.png", 128), ("128x128@2x.png", 256),
                       ("icon.png", 512),
                       ("Square30x30Logo.png", 30), ("Square44x44Logo.png", 44),
                       ("Square71x71Logo.png", 71), ("Square89x89Logo.png", 89),
                       ("Square107x107Logo.png", 107),
                       ("Square142x142Logo.png", 142),
                       ("Square150x150Logo.png", 150),
                       ("Square284x284Logo.png", 284),
                       ("Square310x310Logo.png", 310),
                       ("StoreLogo.png", 50)]:
        save(icon, out / name, size)

    ico_sizes = [(16, 16), (24, 24), (32, 32), (48, 48), (64, 64),
                 (128, 128), (256, 256)]
    icon.resize((256, 256), Image.LANCZOS).save(out / "icon.ico", sizes=ico_sizes)
    print("wrote", out / "icon.ico", ico_sizes)
    icon.resize((1024, 1024), Image.LANCZOS).save(
        out / "icon.icns",
        sizes=[(16, 16), (32, 32), (64, 64), (128, 128), (256, 256),
               (512, 512), (1024, 1024)])
    print("wrote", out / "icon.icns")

    # iOS: 모서리는 OS가 마스킹하므로 전면 채움(square) 사용
    for name, size in [("AppIcon-20x20@1x.png", 20), ("AppIcon-20x20@2x.png", 40),
                       ("AppIcon-20x20@2x-1.png", 40), ("AppIcon-20x20@3x.png", 60),
                       ("AppIcon-29x29@1x.png", 29), ("AppIcon-29x29@2x.png", 58),
                       ("AppIcon-29x29@2x-1.png", 58), ("AppIcon-29x29@3x.png", 87),
                       ("AppIcon-40x40@1x.png", 40), ("AppIcon-40x40@2x.png", 80),
                       ("AppIcon-40x40@2x-1.png", 80), ("AppIcon-40x40@3x.png", 120),
                       ("AppIcon-60x60@2x.png", 120), ("AppIcon-60x60@3x.png", 180),
                       ("AppIcon-76x76@1x.png", 76), ("AppIcon-76x76@2x.png", 152),
                       ("AppIcon-83.5x83.5@2x.png", 167),
                       ("AppIcon-512@2x.png", 1024)]:
        save(square, out / "ios" / name, size)

    # Android: 레거시/원형/적응형 전경
    for density, base, fg_size in [("mdpi", 48, 108), ("hdpi", 72, 162),
                                   ("xhdpi", 96, 216), ("xxhdpi", 144, 324),
                                   ("xxxhdpi", 192, 432)]:
        d = out / "android" / f"mipmap-{density}"
        save(square, d / "ic_launcher.png", base)
        save(rnd, d / "ic_launcher_round.png", base)
        save(fg, d / "ic_launcher_foreground.png", fg_size)


if __name__ == "__main__":
    main()
