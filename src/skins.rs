//! The looks the Theme menu offers besides Download Craft's own:
//!
//! - **Ledger**: a desktop-classic look: grey window, white list with grid
//!   lines, a large labelled toolbar, the Windows blue accent, square corners.
//! - **Petal**: an airy card look: white surfaces on a light grey page,
//!   summary tiles, downloads as cards, the blue accent, round corners.
//! - **Classic**: laid out the way Internet Download Manager users know: a
//!   grey Windows window, a toolbar of coloured icons over their labels in
//!   that order (Add URL, Resume, Stop, Stop All, Delete, Delete Completed,
//!   Options, Scheduler, Start/Stop Queue, Grabber), a Categories tree of
//!   folders, and a plain list (File Name, Size, Status, Time left, Transfer
//!   rate, Last Try Date). Drawn here with Download Craft's own icons.
//! - **Pelican**: laid out like the Pelican Down download manager: a warm
//!   grey title bar with Menu, Theme and Help, Limit and
//!   Auto/Light/Dark, a side list (actions, Downloads, Queues, Settings at
//!   the foot), the list title with search and All/Not done/Done, a row of
//!   outlined tools, the list in a rounded card, an address box under it and
//!   a details pane at the right. Reimplemented here (`app/pelican.rs`).
//!
//! Both are written here from scratch (palettes, layouts, drawing). Each look has a light and a
//! dark side; the mode (system, dark, light) chooses between them.
//!
//! A theme key is `"<mode>"` (Download Craft's look) or `"<look>:<mode>"`.

use crate::app::{Palette, DARK_PAL, LIGHT_PAL};
use egui::Color32;

const fn rgb(hex: u32) -> Color32 {
    Color32::from_rgb((hex >> 16) as u8, (hex >> 8) as u8, hex as u8)
}

/// A colour at alpha `a` out of 255, premultiplied (as `Color32` stores it).
const fn wash(hex: u32, a: u8) -> Color32 {
    Color32::from_rgba_premultiplied(pm(hex >> 16, a), pm(hex >> 8, a), pm(hex, a), a)
}

const fn pm(c: u32, a: u8) -> u8 {
    ((c & 0xFF) * a as u32 / 255) as u8
}

/// Looks in the order the menus list them: (key, name). Ledger was folded
/// into Classic, which is built on it.
pub const LOOKS: [(&str, &str); 4] = [("craft", "Craft"), ("classic", "Classic"), ("petal", "Petal"), ("pelican", "Pelican")];

/// `"petal:light"` → `("petal", "light")`; a bare mode is Download Craft's look.
/// A saved Ledger look opens as Classic.
pub fn split(theme: &str) -> (&str, &str) {
    match theme.split_once(':') {
        Some(("ledger", mode)) => ("classic", mode),
        Some((look, mode)) if LOOKS.iter().any(|(k, _)| *k == look) || look.starts_with("user.") => (look, mode),
        Some((_, mode)) => ("craft", mode),
        None => ("craft", theme),
    }
}

/// The key for `look` in `mode` (Download Craft's look keeps the bare mode,
/// so older settings and other windows read it as before).
pub fn join(look: &str, mode: &str) -> String {
    let mode = if mode.is_empty() { "system" } else { mode };
    if look == "craft" || look.is_empty() {
        mode.to_string()
    } else {
        // Every look has an AMOLED ("black") side.
        format!("{look}:{mode}")
    }
}

/// AMOLED: a dark palette with true black where the screen is largest
/// (window, list, panels) and near-black cards, so an OLED panel switches
/// those pixels off. Accents, text and state colours are the look's own.
pub fn amoled(p: Palette) -> Palette {
    let black = rgb(0x000000);
    let card = rgb(0x0A0A0A);
    let lift = rgb(0x161616);
    let line = rgb(0x1E1E1E);
    Palette {
        bg: black,
        surface: card,
        surface_lt: lift,
        header_bg: black,
        central_bg: black,
        card_bd: line,
        modal_bg: card,
        modal_bd: line,
        track: lift,
        dm_card: black,
        dm_line: line,
        dm_box_bd: rgb(0x2A2A2A),
        dm_hover2: lift,
        dm_trough: black,
        cg_bg: black,
        cg_bd: line,
        cg_box_bg: card,
        cg_box_bd: line,
        cg_hover: lift,
        ..p
    }
}

/// The palette for `look` on its dark or light side.
pub fn palette(look: &str, dark: bool) -> Palette {
    // A theme file (src/theme_files.rs): its colours over its layout.
    if look.starts_with("user.") {
        return crate::theme_files::load(look).map(|t| t.palette(dark)).unwrap_or(if dark { DARK_PAL } else { LIGHT_PAL });
    }
    // Every layout wears Download Craft's own colours; each keeps only its
    // shape (the corner radius, which is also how `active()` tells the
    // layouts apart).
    let craft = if dark { DARK_PAL } else { LIGHT_PAL };
    match look {
        "petal" => Palette { radius: PETAL_LIGHT.radius, ..craft },
        "classic" => Palette { radius: CLASSIC_LIGHT.radius, ..craft },
        // Pelican wears its own warm greys and blue: the layout is meant to
        // look like the program it copies.
        "pelican" => if dark { PELICAN_DARK } else { PELICAN_LIGHT },
        _ => craft,
    }
}

/// Classic: the Windows grey of a classic download manager, white list,
/// the pale blue selection of a Windows list view, near-square corners.
pub const CLASSIC_LIGHT: Palette = Palette {
    bg: rgb(0xF0F0F0),
    surface: rgb(0xFFFFFF),
    surface_lt: rgb(0xE5F3FF),
    header_bg: rgb(0xF0F0F0),
    central_bg: rgb(0xFFFFFF),
    card_bd: rgb(0xC9C9C9),
    sel_bg: rgb(0xCCE8FF),
    sel_bd: rgb(0x99D1FF),
    hover_bg: rgb(0xE5F3FF),
    radius: 1.0,
    ..LEDGER_LIGHT
};

/// Classic on a dark desktop: the same layout in near-black.
pub const CLASSIC_DARK: Palette = Palette {
    sel_bg: wash(0x0078D4, 120),
    radius: 1.0,
    ..LEDGER_DARK
};

pub const LEDGER_LIGHT: Palette = Palette {
    bg: rgb(0xF0F0F0),
    surface: rgb(0xFFFFFF),
    surface_lt: rgb(0xE5F1FB),
    header_bg: rgb(0xF0F0F0),
    central_bg: rgb(0xFFFFFF),
    card_bd: rgb(0xD0D0D0),
    primary: rgb(0x0078D4),
    secondary: rgb(0x005A9E),
    txt: rgb(0x000000),
    dim: rgb(0x5F5F5F),
    success: rgb(0x0F7B0F),
    warning: rgb(0x9D5D00),
    error: rgb(0xC42B1C),
    sel_bg: wash(0x0078D4, 48),
    sel_bd: rgb(0x0078D4),
    hover_bg: wash(0x0078D4, 22),
    modal_bg: rgb(0xFFFFFF),
    modal_bd: rgb(0xC8C8C8),
    scrim: wash(0x000000, 70),
    bar_bd: wash(0x000000, 30),
    track: rgb(0xE6E6E6),
    notice: rgb(0xB04A08),
    dm_card: rgb(0xFFFFFF),
    dm_line: rgb(0xE5E5E5),
    dm_box_bd: rgb(0xC8C8C8),
    dm_txt: rgb(0x000000),
    dm_dim: rgb(0x5F5F5F),
    dm_hover: rgb(0xE5F1FB),
    dm_hover2: rgb(0xCCE4F7),
    dm_trough: rgb(0xF0F0F0),
    dm_lbl: rgb(0x6D6D6D),
    dm_head: rgb(0x6D6D6D),
    dm_warn: rgb(0xC42B1C),
    cg_bg: rgb(0xF0F0F0),
    cg_box_bg: rgb(0xFFFFFF),
    cg_box_bd: rgb(0xC8C8C8),
    cg_hover: rgb(0xE5F1FB),
    acc: rgb(0x0078D4),
    acc2: rgb(0x0078D4),
    radius: 3.0,
    done: rgb(0x0F7B0F),
    fail: rgb(0xC42B1C),
    ..LIGHT_PAL
};

// Near-black like the other dark looks (it was a mid grey, #202020).
pub const LEDGER_DARK: Palette = Palette {
    bg: rgb(0x141414),
    surface: rgb(0x1C1C1C),
    surface_lt: rgb(0x2A2A2A),
    header_bg: rgb(0x0E0E0E),
    central_bg: rgb(0x1C1C1C),
    card_bd: rgb(0x333333),
    primary: rgb(0x2E8AE6),
    secondary: rgb(0x60CDFF),
    txt: rgb(0xFFFFFF),
    dim: rgb(0xABABAB),
    success: rgb(0x6CCB5F),
    warning: rgb(0xF7B040),
    error: rgb(0xFF9999),
    sel_bg: wash(0x0078D4, 110),
    sel_bd: rgb(0x0078D4),
    hover_bg: wash(0xFFFFFF, 16),
    modal_bg: rgb(0x1C1C1C),
    modal_bd: rgb(0x3A3A3A),
    scrim: wash(0x000000, 150),
    bar_bd: wash(0xFFFFFF, 20),
    track: rgb(0x3A3A3A),
    notice: rgb(0xFFA080),
    dm_card: rgb(0x1C1C1C),
    dm_line: rgb(0x2A2A2A),
    dm_box_bd: rgb(0x444444),
    dm_txt: rgb(0xF0F0F0),
    dm_dim: rgb(0xABABAB),
    dm_hover: rgb(0x2D4A60),
    dm_hover2: rgb(0x2A2A2A),
    dm_trough: rgb(0x101010),
    dm_lbl: rgb(0x8A8A8A),
    dm_head: rgb(0x8A8A8A),
    dm_warn: rgb(0xFF9999),
    cg_bg: rgb(0x1C1C1C),
    cg_bd: rgb(0x333333),
    cg_box_bg: rgb(0x242424),
    cg_box_bd: rgb(0x3A3A3A),
    cg_btn_bd: rgb(0x444444),
    cg_hover: rgb(0x2A2A2A),
    acc: rgb(0x0078D4),
    acc2: rgb(0x0078D4),
    radius: 3.0,
    done: rgb(0x6CCB5F),
    fail: rgb(0xFF9999),
    ..DARK_PAL
};

/// Pelican's light side: warm near-white page, a slightly darker side list
/// and title bar, off-white cards, one blue.
pub const PELICAN_LIGHT: Palette = Palette {
    bg: rgb(0xF2F1EE),
    surface: rgb(0xFAF9F7),
    surface_lt: rgb(0xE4E4E1),
    header_bg: rgb(0xE9E8E4),
    central_bg: rgb(0xFAF9F7),
    card_bd: rgb(0xCECDCB),
    primary: rgb(0x1659C4),
    secondary: rgb(0x1659C4),
    txt: rgb(0x101014),
    dim: rgb(0x5D5C5E),
    success: rgb(0x127536),
    warning: rgb(0x9A6700),
    error: rgb(0xB3261E),
    sel_bg: rgb(0xDFE8F9),
    sel_bd: rgb(0x1659C4),
    hover_bg: rgb(0xE4E4E1),
    modal_bg: rgb(0xFAF9F7),
    modal_bd: rgb(0xCECDCB),
    scrim: wash(0x000000, 70),
    bar_bd: wash(0x000000, 24),
    track: rgb(0xDBDAD8),
    dm_card: rgb(0xFAF9F7),
    dm_line: rgb(0xE9E8E4),
    dm_box_bd: rgb(0xCECDCB),
    dm_txt: rgb(0x101014),
    dm_dim: rgb(0x5D5C5E),
    dm_hover: rgb(0xE4E4E1),
    dm_hover2: rgb(0xDBDAD8),
    dm_trough: rgb(0xE9E8E4),
    dm_lbl: rgb(0x5D5C5E),
    dm_head: rgb(0x5D5C5E),
    dm_warn: rgb(0xB3261E),
    cg_bg: rgb(0xFAF9F7),
    cg_bd: rgb(0xCECDCB),
    cg_txt: rgb(0x101014),
    cg_box_bg: rgb(0xFFFFFF),
    cg_box_bd: rgb(0xCECDCB),
    cg_hover: rgb(0xE4E4E1),
    acc: rgb(0x1659C4),
    acc2: rgb(0x2D81FF),
    radius: 8.0,
    done: rgb(0x127536),
    fail: rgb(0xB3261E),
    ..LIGHT_PAL
};

/// Pelican's dark side: graphite page, near-black side list and title bar.
/// `secondary` is the lighter blue Pelican writes with on dark.
pub const PELICAN_DARK: Palette = Palette {
    bg: rgb(0x121316),
    surface: rgb(0x1B1C1F),
    surface_lt: rgb(0x2A2B2E),
    header_bg: rgb(0x101014),
    central_bg: rgb(0x1B1C1F),
    card_bd: rgb(0x343436),
    primary: rgb(0x1659C4),
    secondary: rgb(0x74AAFF),
    txt: rgb(0xF2F1EE),
    dim: rgb(0x9A9A99),
    success: rgb(0x5BBF8F),
    warning: rgb(0xE0A23A),
    error: rgb(0xFF6259),
    sel_bg: rgb(0x1D2F4F),
    sel_bd: rgb(0x74AAFF),
    hover_bg: rgb(0x2A2B2E),
    modal_bg: rgb(0x1B1C1F),
    modal_bd: rgb(0x343436),
    scrim: wash(0x000000, 150),
    bar_bd: wash(0xFFFFFF, 20),
    track: rgb(0x333437),
    dm_card: rgb(0x1B1C1F),
    dm_line: rgb(0x242527),
    dm_box_bd: rgb(0x343436),
    dm_txt: rgb(0xF2F1EE),
    dm_dim: rgb(0x9A9A99),
    dm_hover: rgb(0x2A2B2E),
    dm_hover2: rgb(0x333437),
    dm_trough: rgb(0x121316),
    dm_lbl: rgb(0x8D8D8D),
    dm_head: rgb(0x8D8D8D),
    dm_warn: rgb(0xFF6259),
    cg_bg: rgb(0x1B1C1F),
    cg_bd: rgb(0x343436),
    cg_box_bg: rgb(0x222326),
    cg_box_bd: rgb(0x343436),
    cg_btn_bd: rgb(0x6C6C6C),
    cg_hover: rgb(0x2A2B2E),
    acc: rgb(0x1659C4),
    acc2: rgb(0x2D81FF),
    radius: 8.0,
    done: rgb(0x5BBF8F),
    fail: rgb(0xFF6259),
    ..DARK_PAL
};

pub const PETAL_LIGHT: Palette = Palette {
    bg: rgb(0xF7F7F7),
    surface: rgb(0xFFFFFF),
    surface_lt: rgb(0xF2F2F2),
    header_bg: rgb(0xFFFFFF),
    central_bg: rgb(0xFFFFFF),
    card_bd: rgb(0xEBEBEB),
    primary: rgb(0x2563EB),
    secondary: rgb(0x1D4ED8),
    txt: rgb(0x222222),
    dim: rgb(0x6A6A6A),
    success: rgb(0x0A7A30),
    warning: rgb(0x8A4B00),
    error: rgb(0xB32D0E),
    sel_bg: wash(0x2563EB, 30),
    sel_bd: rgb(0x2563EB),
    hover_bg: wash(0x000000, 13),
    modal_bg: rgb(0xFFFFFF),
    modal_bd: rgb(0xDDDDDD),
    scrim: wash(0x000000, 102),
    bar_bd: wash(0x000000, 20),
    track: rgb(0xEBEBEB),
    notice: rgb(0xB04A08),
    dm_card: rgb(0xFFFFFF),
    dm_line: rgb(0xEBEBEB),
    dm_box_bd: rgb(0xDDDDDD),
    dm_txt: rgb(0x222222),
    dm_dim: rgb(0x6A6A6A),
    dm_hover: rgb(0xF2F2F2),
    dm_hover2: rgb(0xE8E8E8),
    dm_trough: rgb(0xF2F2F2),
    dm_lbl: rgb(0x6A6A6A),
    dm_head: rgb(0x6A6A6A),
    dm_warn: rgb(0xB32D0E),
    cg_bg: rgb(0xFFFFFF),
    cg_bd: rgb(0xEBEBEB),
    cg_txt: rgb(0x222222),
    cg_box_bg: rgb(0xF7F7F7),
    cg_box_bd: rgb(0xDDDDDD),
    cg_hover: rgb(0xF2F2F2),
    acc: rgb(0x2563EB),
    acc2: rgb(0x3B82F6),
    radius: 14.0,
    done: rgb(0x0A7A30),
    fail: rgb(0xB32D0E),
    ..LIGHT_PAL
};

pub const PETAL_DARK: Palette = Palette {
    bg: rgb(0x0F0F10),
    surface: rgb(0x1C1C1E),
    surface_lt: rgb(0x2C2C2E),
    header_bg: rgb(0x1C1C1E),
    central_bg: rgb(0x1C1C1E),
    card_bd: rgb(0x333335),
    primary: rgb(0x3B82F6),
    secondary: rgb(0x60A5FA),
    txt: rgb(0xF5F5F7),
    dim: rgb(0xC7C7CC),
    success: rgb(0x30D158),
    warning: rgb(0xFF9F0A),
    error: rgb(0xFF8A70),
    sel_bg: wash(0x3B82F6, 46),
    sel_bd: rgb(0x3B82F6),
    hover_bg: wash(0xFFFFFF, 18),
    modal_bg: rgb(0x262628),
    modal_bd: rgb(0x3A3A3C),
    scrim: wash(0x000000, 153),
    bar_bd: wash(0xFFFFFF, 26),
    track: rgb(0x3A3A3C),
    notice: rgb(0xFFA080),
    dm_card: rgb(0x1C1C1E),
    dm_line: rgb(0x2C2C2E),
    dm_box_bd: rgb(0x48484A),
    dm_txt: rgb(0xF5F5F7),
    dm_dim: rgb(0xC7C7CC),
    dm_hover: rgb(0x2C2C2E),
    dm_hover2: rgb(0x3A3A3C),
    dm_trough: rgb(0x0F0F10),
    dm_lbl: rgb(0x98989F),
    dm_head: rgb(0x98989F),
    dm_warn: rgb(0xFF8A70),
    cg_bg: rgb(0x1C1C1E),
    cg_bd: rgb(0x333335),
    cg_box_bg: rgb(0x2C2C2E),
    cg_box_bd: rgb(0x3A3A3C),
    cg_btn_bd: rgb(0x48484A),
    cg_hover: rgb(0x2C2C2E),
    acc: rgb(0x2563EB),
    acc2: rgb(0x3B82F6),
    radius: 14.0,
    done: rgb(0x30D158),
    fail: rgb(0xFF8A70),
    ..DARK_PAL
};

#[cfg(test)]
mod tests {
    use super::*;

    fn lum(c: Color32) -> f32 {
        let l = |v: u8| {
            let v = v as f32 / 255.0;
            if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
        };
        0.2126 * l(c.r()) + 0.7152 * l(c.g()) + 0.0722 * l(c.b())
    }

    fn ratio(a: Color32, b: Color32) -> f32 {
        let (x, y) = (lum(a), lum(b));
        (x.max(y) + 0.05) / (x.min(y) + 0.05)
    }

    #[test]
    fn keys_round_trip() {
        assert_eq!(split("dark"), ("craft", "dark"));
        assert_eq!(split("petal:light"), ("petal", "light"));
        assert_eq!(split("nope:light"), ("craft", "light"));
        assert_eq!(join("craft", "light"), "light");
        assert_eq!(join("ledger", "system"), "ledger:system");
        // A saved Ledger look opens as Classic; the menus list three looks.
        assert_eq!(split("ledger:dark"), ("classic", "dark"));
        assert_eq!(LOOKS.map(|(k, _)| k), ["craft", "classic", "petal", "pelican"]);
        assert_eq!(split("pelican:light"), ("pelican", "light"));
        assert_eq!(join("petal", "black"), "petal:black");
    }

    #[test]
    fn text_is_readable_in_every_look() {
        for (name, p) in [
            ("ledger light", LEDGER_LIGHT),
            ("ledger dark", LEDGER_DARK),
            ("petal light", PETAL_LIGHT),
            ("petal dark", PETAL_DARK),
            ("classic light", CLASSIC_LIGHT),
            ("classic dark", CLASSIC_DARK),
            ("pelican light", PELICAN_LIGHT),
            ("pelican dark", PELICAN_DARK),
        ] {
            for (what, bg) in [("bg", p.bg), ("surface", p.surface), ("list", p.central_bg)] {
                assert!(ratio(p.txt, bg) >= 7.0, "{name}: text on {what}");
                assert!(ratio(p.dim, bg) >= 4.5, "{name}: secondary text on {what}");
            }
            // White text on the accent buttons.
            assert!(ratio(Color32::WHITE, p.acc) >= 4.5, "{name}: text on the accent");
        }
    }
}

/// Ledger's layout (toolbar of glyphs over labels, gridded list), which
/// Classic builds on.
pub fn ledger_like() -> bool {
    matches!(active(), "ledger" | "classic")
}

/// Is the active look `key`? (The palette knows: each look has its radius.)
pub fn active() -> &'static str {
    let r = crate::app::pl().radius;
    // Ledger's radius (a palette built on it) is Classic now.
    if r == LEDGER_LIGHT.radius {
        "classic"
    } else if r == PETAL_LIGHT.radius {
        "petal"
    } else if r == CLASSIC_LIGHT.radius {
        "classic"
    } else if r == PELICAN_LIGHT.radius {
        "pelican"
    } else {
        "craft"
    }
}
