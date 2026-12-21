"""docs/images/platforms-{light,dark}.svg: the systems Download Craft runs on,
a row of logos with names (README). Logos other than Windows are Simple
Icons (CC0, https://simpleicons.org), fetched once when this runs; the two
Windows marks are drawn here. python tools/make_platforms_svg.py"""
import re, urllib.request, pathlib
OUT = pathlib.Path(__file__).resolve().parents[1] / "docs" / "images"
ITEMS = [
    ("Windows 7", "win7", None), ("Windows 10", "win", "#0078D4"), ("Windows 11", "win11", "#0078D4"),
    ("macOS", "apple", None), ("Ubuntu", "ubuntu", None), ("Debian", "debian", None),
    ("Fedora", "fedora", None), ("Mint", "linuxmint", None), ("Arch", "archlinux", None),
    ("openSUSE", "opensuse", None), ("Android", "android", None),
]
W, CELL, ICON = 880, 80, 34
def simple(slug):
    req = urllib.request.Request(f"https://cdn.simpleicons.org/{slug}", headers={"User-Agent": "curl/8"})
    s = urllib.request.urlopen(req).read().decode()
    return re.search(r'fill="(#[0-9A-Fa-f]{6})"', s).group(1), re.search(r' d="([^"]+)"', s).group(1)
def win_squares(color, gap=1.2):
    h = (24 - gap) / 2
    return "".join(f'<rect x="{x}" y="{y}" width="{h:.2f}" height="{h:.2f}" fill="{color}"/>' for x in (0, h + gap) for y in (0, h + gap))
def win10(color):
    # The Windows 10 mark: four panes in perspective.
    return (f'<path fill="{color}" d="M0 3.4 9.8 2v9.4H0zM11 1.8 24 0v11.4H11zM0 12.6h9.8V22L0 20.6zM11 12.6h13V24l-13-1.8z"/>')
def win7():
    # Windows 7's four-colour flag, waving.
    q = [("#F25022", "M1 4.5c2.6-1.2 5.3-1.4 9.6.4l-1.5 6.4C5 9.6 2.4 9.7 0 10.7z"),
         ("#7FBA00", "M11.4 5.2c4 1.7 7.4 1.8 11.4 0l-1.6 6.6c-3.8 1.8-7.3 1.7-11.3-.1z"),
         ("#00A4EF", "M0 11.9c2.4-1 5-1.1 8.9.6l-1.6 6.6C3.5 17.4 1 17.4-1.5 18.5z"),
         ("#FFB900", "M9.7 13c4 1.8 7.5 1.9 11.3.1l-1.6 6.6c-3.8 1.8-7.3 1.7-11.3-.1z")]
    return "".join(f'<path fill="{c}" d="{d}"/>' for c, d in q)
def build(dark):
    text = "#c9d1d9" if dark else "#3b4048"
    parts = [f'<svg xmlns="http://www.w3.org/2000/svg" width="{W}" height="86" viewBox="0 0 {W} 86" font-family="-apple-system,BlinkMacSystemFont,\'Segoe UI\',Helvetica,Arial,sans-serif">']
    x0 = (W - CELL * len(ITEMS)) / 2
    for i, (name, slug, color) in enumerate(ITEMS):
        cx = x0 + CELL * i + CELL / 2
        s = ICON / 24
        g = f'<g transform="translate({cx - ICON / 2:.1f},10) scale({s:.4f})">'
        if slug == "win7":
            g += win7()
        elif slug == "win":
            g += win10(color)
        elif slug == "win11":
            g += win_squares(color)
        else:
            c, d = simple(slug)
            if slug == "apple":
                c = "#a2aaad" if dark else "#555555"
            g += f'<path fill="{c}" d="{d}"/>'
        parts.append(g + "</g>")
        parts.append(f'<text x="{cx:.1f}" y="70" font-size="12.5" text-anchor="middle" fill="{text}">{name}</text>')
    parts.append("</svg>")
    (OUT / f"platforms-{'dark' if dark else 'light'}.svg").write_text("\n".join(parts), encoding="utf-8")
for d in (False, True):
    build(d)
print("written")
