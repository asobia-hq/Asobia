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

/// Brand colour when there is nothing to take colour from: 瑠璃色 (ruri-iro), lapis blue.
pub const BRAND_SEED: u32 = 0xFF1E_50A2;

/// The variants the palette button cycles through, default first.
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

/// The variant after `name` in [`VARIANTS`] (wraps around; unknown names restart).
pub fn next_variant(name: &str) -> &'static str {
    let next = VARIANTS
        .iter()
        .position(|v| *v == name)
        .map_or(0, |i| (i + 1) % VARIANTS.len());
    VARIANTS[next]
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

pub fn brand_seed() -> Argb {
    Argb::from_u32(BRAND_SEED)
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

/// Dark and light scheme of one source colour, packed for QML.
pub fn pack(source: Argb, variant: &Variant) -> String {
    let mut out = hex(source);
    for dark in [true, false] {
        let scheme = DynamicScheme::by_variant(source, variant, dark, Some(0.0));
        for c in roles(&scheme) {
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
        let s = pack(brand_seed(), &Variant::Content);
        let parts: Vec<&str> = s.split(',').collect();
        assert_eq!(parts.len(), 1 + 2 * ROLES.len());
        assert_eq!(parts[0], "#1e50a2");
        let surface = ROLES.iter().position(|r| *r == "surface").unwrap();
        assert!(luma(parts[1 + surface]) < luma(parts[1 + ROLES.len() + surface]));
    }

    #[test]
    fn hex_parsing_is_strict() {
        assert_eq!(parse_hex("#1e50a2"), Some(brand_seed()));
        assert_eq!(parse_hex("1e50a2"), None);
        assert_eq!(parse_hex("#1e50a"), None);
        assert_eq!(parse_hex("#zzzzzz"), None);
        assert_eq!(parse_hex("#+12345"), None);
        assert_eq!(parse_hex("#-12345"), None);
        assert_eq!(parse_hex("# 12345"), None);
        assert_eq!(parse_hex("#801e50a2"), Some(brand_seed()));
        assert_eq!(parse_hex("#1e50a2ff0"), None);
    }

    #[test]
    fn variants_cycle() {
        assert_eq!(next_variant("content"), "tonalspot");
        assert_eq!(next_variant("fidelity"), "content");
        assert_eq!(next_variant("unknown"), "content");
    }
}
