"""The text of a GitHub release page: download buttons by system, this
version's notes only, and the install steps folded away.

    python scripts/release_page.py v0.12.4 dist > page.md

Reads RELEASE-NOTES.md (whose older sections start with "# Earlier:") and the
names of the files in `dist`; a file that is not there gets no button.
"""
import base64
import re
import sys
from pathlib import Path
from urllib.parse import quote

REPO = "https://github.com/hungry-detective/downloadcraft"
FIREFOX = "https://addons.mozilla.org/firefox/addon/download-craft/"
EDGE = "https://microsoftedge.microsoft.com/addons/detail/download-craft/bmjjepniglflidaclilkibodbkdogoio"
# The badge service has no Windows or Edge mark of its own.
WINDOWS = "data:image/svg+xml;base64," + base64.b64encode(
    b'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="#fff"><path d="M2 2h9.5v9.5H2zM12.5 2H22v9.5h-9.5zM2 12.5h9.5V22H2zM12.5 12.5H22V22h-9.5z"/></svg>'
).decode()

# System, then (pattern of the file name, left side, right side, icon, colour).
BUTTONS = [
    ("Windows 10 / 11", [
        (r"windows-x64-setup\.exe$", "64-bit", "Installer", WINDOWS, "0078D4"),
        (r"windows-x64(-portable)?\.zip$", "64-bit", "Portable", WINDOWS, "0078D4"),
        (r"windows-arm64-setup\.exe$", "ARM64", "Installer", WINDOWS, "0078D4"),
        (r"windows-arm64\.zip$", "ARM64", "Portable", WINDOWS, "0078D4"),
        (r"windows-x86-setup\.exe$", "32-bit", "Installer", WINDOWS, "0078D4"),
        (r"windows-x86\.zip$", "32-bit", "Portable", WINDOWS, "0078D4"),
    ]),
    ("Windows 7 / 8.1", [(r"windows-x64-win7\.zip$", "64-bit", "Portable", WINDOWS, "0078D4")]),
    ("Android 8+", [(r"android\.apk$", "Android", "APK", "android", "2E7D32")]),
    ("macOS 12+", [(r"macos-Universal\.zip$", "Intel + Apple chip", "ZIP", "apple", "0A84FF")]),
    ("Linux 64-bit", [
        (r"_amd64\.deb$", "Ubuntu, Debian", "DEB", "debian", "A81D33"),
        (r"[-.]x86_64\.rpm$", "Fedora, openSUSE", "RPM", "fedora", "294172"),
        (r"x86_64\.pkg\.tar\.zst$", "Arch", "PKG", "archlinux", "1070A0"),
        (r"x86_64\.AppImage$", "Any Linux", "AppImage", "linux", "B35C00"),
    ]),
    ("Linux ARM64", [
        (r"_arm64\.deb$", "Ubuntu, Debian", "DEB", "debian", "A81D33"),
        (r"aarch64\.rpm$", "Fedora, openSUSE", "RPM", "fedora", "294172"),
        (r"arm64-[\d.]+\.AppImage$", "Any Linux", "AppImage", "linux", "B35C00"),
    ]),
    ("Browser extension", [
        (r"-Chrome-[\d.]+\.zip$", "Chrome, Brave", "ZIP", "googlechrome", "1A73E8"),
        (r"-Firefox-[\d.]+\.xpi$", "Firefox", "XPI", "firefoxbrowser", "C2410C"),
    ]),
]


def badge(left, right, icon, colour):
    part = lambda s: quote(s.replace("-", "--").replace("_", "__"), safe="")
    return f"https://img.shields.io/badge/{part(left)}-{part(right)}-{colour}?style=for-the-badge&logo={quote(icon, safe='')}&logoColor=white"


def button(link, left, right, icon, colour):
    return f'<a href="{link}"><img alt="{left} {right}" src="{badge(left, right, icon, colour)}"></a>'


def downloads(tag, names):
    rows = []
    for system, kinds in BUTTONS:
        found = []
        for pattern, left, right, icon, colour in kinds:
            for n in names:
                if re.search(pattern, n):
                    found.append(button(f"{REPO}/releases/download/{tag}/{quote(n)}", left, right, icon, colour))
                    break
        if system == "Browser extension" and found:
            found.append(button(FIREFOX, "Firefox", "Add-ons store", "firefoxbrowser", "C2410C"))
            found.append(button(EDGE, "Edge", "Add-ons store", "data:,", "0F766E").replace("&logo=data%3A%2C&logoColor=white", ""))
        if found:
            name = system.replace(" ", "&nbsp;")
            rows.append(f"<tr><td><b>{name}</b></td><td>{' '.join(found)}</td></tr>")
    return "## Download\n\n<table>\n" + "\n".join(rows) + "\n</table>\n" if rows else ""


def unwrap(text):
    """One line per paragraph or point: a release page breaks the line at
    every line end of its text."""
    out, code = [], False
    for line in text.split("\n"):
        s = line.strip()
        if s.startswith("```"):
            code = not code
            out.append(line)
            continue
        new = code or not s or re.match(r"([-*+] |\d+\. |#|>|\||<|```)", s)
        if not new and out and out[-1].strip() and not re.match(r"\s*(#|\||<|```)", out[-1]):
            out[-1] = out[-1].rstrip() + " " + s
        else:
            out.append(line.rstrip())
    return "\n".join(out)


def page(tag, notes, names):
    notes = notes.replace("\r\n", "\n")
    # Older versions have pages of their own.
    notes = re.split(r"(?m)^#+ *Earlier\b", notes)[0].strip()
    # GitHub shows the title already.
    notes = re.sub(r"\A#+ *Download Craft [\d.]+ *\n", "", notes).strip()
    notes = unwrap(notes)
    # The steps to install, folded.
    cut = re.search(r"(?m)^## (Install|Updating from)\b.*$", notes)
    steps = ""
    if cut:
        notes, steps = notes[:cut.start()].strip(), notes[cut.start():].strip()
        steps = re.sub(r"\A## Install *\n", "", steps).strip()
        steps = f"\n\n<details>\n<summary><b>How to install</b></summary>\n\n{steps}\n\n</details>"
    return f"{downloads(tag, names)}\n{notes}{steps}\n\n[All versions]({REPO}/releases)\n"


if __name__ == "__main__":
    tag, dist = sys.argv[1:3]
    root = Path(__file__).resolve().parent.parent
    names = sorted(p.name for p in Path(dist).iterdir())
    sys.stdout.reconfigure(encoding="utf-8")
    sys.stdout.write(page(tag, (root / "RELEASE-NOTES.md").read_text(encoding="utf-8"), names))
