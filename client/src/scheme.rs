//! Material 3 colour schemes for the window, from one source colour.
//!
//! The daemon picks a source colour per cover once (`GameSummary::seed_color`); the window
//! builds the scheme here, on the fly, because variant and light/dark are view settings.
//! Ported from the prototype (`experiments/qt-material-ui/src/material.rs`) without the cover
//! analysis, which moves to the daemon.
//!
//! A scheme reaches QML as one packed string: `#source,<37 dark roles>,<37 light roles>`, each
//! `#rrggbb`, in the order of [`ROLES`]. `Theme.qml` blends two of them on a spring.

use material_colors::color::Argb;
use material_colors::dynamic_color::{DynamicScheme, Variant};
use material_colors::hct::Hct;

/// Role order shared with `kit/qml/Theme.qml` (keep both lists in sync). M3 names; QML calls
/// the `on*` roles `content*` (a property named `on<Upper>` is a signal handler there).
pub const ROLES: [&str; 37] = [
    "primary",
    "onPrimary",
    "primaryContainer",
    "onPrimaryContainer",
    "secondary",
    "onSecondary",
    "secondaryContainer",
    "onSecondaryContainer",
    "tertiary",
    "onTertiary",
    "tertiaryContainer",
    "onTertiaryContainer",
    "error",
    "onError",
    "errorContainer",
    "onErrorContainer",
    "surface",
    "onSurface",
    "surfaceVariant",
    "onSurfaceVariant",
    "surfaceDim",
    "surfaceBright",
    "surfaceContainerLowest",
    "surfaceContainerLow",
    "surfaceContainer",
    "surfaceContainerHigh",
    "surfaceContainerHighest",
    "outline",
    "outlineVariant",
    "inverseSurface",
    "inverseOnSurface",
    "inversePrimary",
    "scrim",
    "shadow",
    "primaryFixed",
    "primaryFixedDim",
    "surfaceTint",
];

/// The colour the window wears when nothing is tinted (the idle scheme), and
/// the default of `ui.color_seed`: the old brand colour, kept so a colour
/// source stored as "brand" reads the same through "custom" - 瑠璃色
/// (ruri-iro), lapis blue.
pub const DEFAULT_SEED: u32 = 0xFF1E_50A2;

/// The scheme variants the window knows; it wears the first. (A palette button cycled through
/// them in the demo days; the author took it out, 25.11.2026.)
pub const VARIANTS: [&str; 5] = ["content", "tonalspot", "vibrant", "expressive", "fidelity"];

pub fn variant_by_name(name: &str) -> Variant {
    match name {
        "tonalspot" => Variant::TonalSpot,
        "vibrant" => Variant::Vibrant,
        "expressive" => Variant::Expressive,
        "fidelity" => Variant::Fidelity,
        _ => Variant::Content,
    }
}

/// `#rrggbb`, or `#aarrggbb` as Qt writes it (the alpha is ignored: a source colour is
/// opaque). Exactly 6 or 8 hex digits, nothing else (no sign, no spaces).
pub fn parse_hex(text: &str) -> Option<Argb> {
    let hex = text.strip_prefix('#')?;
    if !(hex.len() == 6 || hex.len() == 8) || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let value = u32::from_str_radix(hex, 16).ok()?;
    Some(Argb::from_u32(0xFF00_0000 | (value & 0x00FF_FFFF)))
}

/// A saturated mid-tone source for a hue in 0..1 (games without a source colour).
pub fn hue_seed(hue: f64) -> Argb {
    Hct::from(hue * 360.0, 48.0, 50.0).into()
}

/// The HSL hue of a colour in 0..1, as a generated cover takes it (`Theme.fallbackTop` is
/// `Qt.hsla`; HCT's hue is another scale). Grey gives 0.
pub fn hue_of(colour: Argb) -> f64 {
    let [r, g, b] = [colour.red, colour.green, colour.blue].map(|c| f64::from(c) / 255.0);
    let max = r.max(g).max(b);
    let chroma = max - r.min(g).min(b);
    if chroma <= 0.0 {
        return 0.0;
    }
    let sector = if max == r {
        ((g - b) / chroma).rem_euclid(6.0)
    } else if max == g {
        (b - r) / chroma + 2.0
    } else {
        (r - g) / chroma + 4.0
    };
    sector / 6.0
}

pub fn default_seed() -> Argb {
    Argb::from_u32(DEFAULT_SEED)
}

fn hex(c: Argb) -> String {
    format!("#{:02x}{:02x}{:02x}", c.red, c.green, c.blue)
}

fn roles(s: &DynamicScheme) -> [Argb; ROLES.len()] {
    [
        s.primary(),
        s.on_primary(),
        s.primary_container(),
        s.on_primary_container(),
        s.secondary(),
        s.on_secondary(),
        s.secondary_container(),
        s.on_secondary_container(),
        s.tertiary(),
        s.on_tertiary(),
        s.tertiary_container(),
        s.on_tertiary_container(),
        s.error(),
        s.on_error(),
        s.error_container(),
        s.on_error_container(),
        s.surface(),
        s.on_surface(),
        s.surface_variant(),
        s.on_surface_variant(),
        s.surface_dim(),
        s.surface_bright(),
        s.surface_container_lowest(),
        s.surface_container_low(),
        s.surface_container(),
        s.surface_container_high(),
        s.surface_container_highest(),
        s.outline(),
        s.outline_variant(),
        s.inverse_surface(),
        s.inverse_on_surface(),
        s.inverse_primary(),
        s.scrim(),
        s.shadow(),
        s.primary_fixed(),
        s.primary_fixed_dim(),
        s.surface_tint(),
    ]
}

/// The light scheme's surfaces, their text and outlines: from "surface" to "inverseOnSurface"
/// in [`ROLES`].
const LIGHT_CALM_ROLES: std::ops::RangeInclusive<usize> = 16..=30;

/// Dark and light scheme of one source colour, packed for QML. The light one takes its
/// surfaces (and their text and outlines) from the Neutral variant: with a saturated cover the
/// whole light window turned its colour, pink pages and rails (the author, 25.11.2026); the
/// accents keep the game's colour.
pub fn pack(source: Argb, variant: &Variant) -> String {
    let mut out = hex(source);
    for dark in [true, false] {
        let scheme = DynamicScheme::by_variant(source, variant, dark, Some(0.0));
        let mut colours = roles(&scheme);
        if !dark {
            let calm = roles(&DynamicScheme::by_variant(
                source,
                &Variant::Neutral,
                false,
                Some(0.0),
            ));
            for i in LIGHT_CALM_ROLES {
                colours[i] = calm[i];
            }
        }
        for c in colours {
            out.push(',');
            out.push_str(&hex(c));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn luma(hex: &str) -> u32 {
        let v = u32::from_str_radix(&hex[1..], 16).unwrap();
        ((v >> 16) & 255) * 3 + ((v >> 8) & 255) * 6 + (v & 255)
    }

    #[test]
    fn pack_has_the_source_and_all_roles_twice() {
        let s = pack(default_seed(), &Variant::Content);
        let parts: Vec<&str> = s.split(',').collect();
        assert_eq!(parts.len(), 1 + 2 * ROLES.len());
        assert_eq!(parts[0], "#1e50a2");
        let surface = ROLES.iter().position(|r| *r == "surface").unwrap();
        assert!(luma(parts[1 + surface]) < luma(parts[1 + ROLES.len() + surface]));
    }

    #[test]
    fn the_light_pages_are_calm_and_the_accents_keep_the_colour() {
        // A saturated red cover.
        let red = Argb::new(255, 200, 30, 40);
        let s = pack(red, &Variant::Content);
        let parts: Vec<&str> = s.split(',').collect();
        let light = |name: &str| {
            let i = ROLES.iter().position(|r| *r == name).unwrap_or(0);
            parse_hex(parts[1 + ROLES.len() + i]).unwrap_or(red)
        };
        let chroma = |c: Argb| Hct::new(c).get_chroma();
        assert_eq!(ROLES[*LIGHT_CALM_ROLES.start()], "surface");
        assert_eq!(ROLES[*LIGHT_CALM_ROLES.end()], "inverseOnSurface");
        assert!(
            chroma(light("surfaceContainer")) < 4.0,
            "{}",
            chroma(light("surfaceContainer"))
        );
        assert!(chroma(light("primary")) > 20.0);
    }

    #[test]
    fn hex_parsing_is_strict() {
        assert_eq!(parse_hex("#1e50a2"), Some(default_seed()));
        assert_eq!(parse_hex("1e50a2"), None);
        assert_eq!(parse_hex("#1e50a"), None);
        assert_eq!(parse_hex("#zzzzzz"), None);
        assert_eq!(parse_hex("#+12345"), None);
        assert_eq!(parse_hex("#-12345"), None);
        assert_eq!(parse_hex("# 12345"), None);
        assert_eq!(parse_hex("#801e50a2"), Some(default_seed()));
        assert_eq!(parse_hex("#1e50a2ff0"), None);
    }
}
