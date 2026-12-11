//! The ten palettes of the drawn cards, mixed by hand: a formula turned yellow and green
//! pictures into mud. A card takes the one nearest to its picture's colour.

use material_colors::color::Argb;

/// A colour, 0xRRGGBB.
pub type Ink = u32;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Palette {
    Red,
    Orange,
    Gold,
    Green,
    Teal,
    Cyan,
    Blue,
    Purple,
    Pink,
    /// For pictures without a colour of their own.
    Grey,
}

/// A palette's colours.
#[derive(Debug, Clone, Copy)]
pub struct Inks {
    /// The card's ground and two lighter ones.
    pub ground: Ink,
    pub ground2: Ink,
    pub ground3: Ink,
    /// Cream: the text too.
    pub cream: Ink,
    pub main: Ink,
    pub deep: Ink,
    /// The counter colour.
    pub counter: Ink,
}

impl Palette {
    pub const ALL: [Self; 10] = [
        Self::Red,
        Self::Orange,
        Self::Gold,
        Self::Green,
        Self::Teal,
        Self::Cyan,
        Self::Blue,
        Self::Purple,
        Self::Pink,
        Self::Grey,
    ];

    /// Its name on disk: never changes.
    pub const fn code(self) -> &'static str {
        match self {
            Self::Red => "red",
            Self::Orange => "orange",
            Self::Gold => "gold",
            Self::Green => "green",
            Self::Teal => "teal",
            Self::Cyan => "cyan",
            Self::Blue => "blue",
            Self::Purple => "purple",
            Self::Pink => "pink",
            Self::Grey => "grey",
        }
    }

    pub fn by_code(code: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|p| p.code() == code)
    }

    /// The Oklab hue (degrees) of the pictures it serves.
    const fn hue(self) -> Option<f64> {
        Some(match self {
            Self::Red => 25.0,
            Self::Orange => 52.0,
            Self::Gold => 92.0,
            Self::Green => 138.0,
            Self::Teal => 172.0,
            Self::Cyan => 215.0,
            Self::Blue => 260.0,
            Self::Purple => 302.0,
            Self::Pink => 345.0,
            Self::Grey => return None,
        })
    }

    pub const fn inks(self) -> Inks {
        // Ground, ground2, ground3, cream, main, deep, counter.
        let c: [Ink; 7] = match self {
            Self::Red => [
                0x2b_1216, 0x47_1b22, 0x6e_2a2f, 0xfb_e6cf, 0xf5_8a5b, 0xd9_413f, 0x2f_7f86,
            ],
            Self::Orange => [
                0x2c_1810, 0x47_2616, 0x6e_3a1d, 0xfc_e8c8, 0xf5_a04a, 0xd9_552f, 0x2e_8079,
            ],
            Self::Gold => [
                0x14_262b, 0x1d_3a40, 0x2b_5357, 0xfd_f0cf, 0xf2_c14b, 0xdf_7a35, 0x4f_9a8f,
            ],
            Self::Green => [
                0x12_241c, 0x1c_3b2c, 0x2c_5a3f, 0xf6_f0cf, 0xa5_cf5c, 0x3f_9a5c, 0xe0_743f,
            ],
            Self::Teal => [
                0x0f_2528, 0x16_3c3f, 0x1f_5a5a, 0xf2_f0d8, 0x63_cdb4, 0x2b_938f, 0xef_7b5a,
            ],
            Self::Cyan => [
                0x10_222f, 0x17_384c, 0x20_546d, 0xf7_efdb, 0x6c_c7e6, 0x2f_8fc0, 0xf0_804f,
            ],
            Self::Blue => [
                0x15_1a36, 0x21_2a57, 0x32_4180, 0xfb_eeda, 0x88_a9f5, 0x4f_6fdc, 0xf0_8a55,
            ],
            Self::Purple => [
                0x20_143a, 0x34_215c, 0x50_3487, 0xfd_ebdc, 0xc7_9bf7, 0x8d_5bd9, 0xf2_936b,
            ],
            Self::Pink => [
                0x2c_1230, 0x48_1d49, 0x6d_2d66, 0xff_e9d9, 0xff_9bb3, 0xe0_528a, 0x4a_9aa8,
            ],
            Self::Grey => [
                0x1d_1f26, 0x2d_313b, 0x45_4b58, 0xf4_ecdc, 0xd6_b98c, 0xb0_714f, 0x5f_8a95,
            ],
        };
        Inks {
            ground: c[0],
            ground2: c[1],
            ground3: c[2],
            cream: c[3],
            main: c[4],
            deep: c[5],
            counter: c[6],
        }
    }

    /// The colour the window takes its scheme from while the game is lit.
    pub fn seed(self) -> Argb {
        Argb::from_u32(0xff00_0000 | self.inks().main)
    }

    /// The palette of a picture: every colourful pixel votes for the palette nearest to its
    /// hue, the stronger its colour the more. `Grey` when hardly any pixel is colourful,
    /// `None` for a picture with nothing to see.
    pub fn of_pixels(pixels: &[Argb]) -> Option<Self> {
        /// Below this a pixel counts as grey.
        const COLOURFUL: f64 = 0.05;
        /// The share of colourful pixels a picture needs to count as one in colour.
        const ENOUGH: f64 = 0.12;
        let mut votes = [0.0; Self::ALL.len()];
        let (mut seen, mut colourful) = (0u32, 0u32);
        for p in pixels.iter().filter(|p| p.alpha >= 128) {
            seen += 1;
            let rgb = u32::from(p.red) << 16 | u32::from(p.green) << 8 | u32::from(p.blue);
            let [_, a, b] = oklab(rgb);
            let chroma = a.hypot(b);
            if chroma <= COLOURFUL {
                continue;
            }
            colourful += 1;
            votes[nearest(b.atan2(a).to_degrees().rem_euclid(360.0))] += chroma;
        }
        if seen == 0 {
            return None;
        }
        if f64::from(colourful) < ENOUGH * f64::from(seen) {
            return Some(Self::Grey);
        }
        let best = (0..votes.len()).max_by(|&i, &j| votes[i].total_cmp(&votes[j]))?;
        Some(Self::ALL[best])
    }

    /// For a game with nothing to take a colour from: any but the grey one.
    pub fn of_id(hash: u32) -> Self {
        Self::ALL[hash as usize % (Self::ALL.len() - 1)]
    }
}

/// The index in [`Palette::ALL`] of the palette for a hue.
fn nearest(hue: f64) -> usize {
    let gap = |p: Palette| {
        p.hue().map_or(f64::MAX, |h| {
            let d = (hue - h).rem_euclid(360.0);
            d.min(360.0 - d)
        })
    };
    (0..Palette::ALL.len())
        .min_by(|&i, &j| gap(Palette::ALL[i]).total_cmp(&gap(Palette::ALL[j])))
        .unwrap_or(0)
}

fn channels(ink: Ink) -> [f64; 3] {
    [16, 8, 0].map(|shift| f64::from((ink >> shift) & 0xff) / 255.0)
}

/// Lightness, a and b (Björn Ottosson's Oklab, public domain).
fn oklab(ink: Ink) -> [f64; 3] {
    let [r, g, b] = channels(ink).map(|c| {
        if c <= 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    });
    let l = (0.412_221_470_8 * r + 0.536_332_536_3 * g + 0.051_445_994_5 * b).cbrt();
    let m = (0.211_903_498_2 * r + 0.680_699_545_1 * g + 0.107_396_956_6 * b).cbrt();
    let s = (0.088_302_461_9 * r + 0.281_718_837_6 * g + 0.629_978_700_5 * b).cbrt();
    [
        0.210_454_255_3 * l + 0.793_617_785_0 * m - 0.004_072_046_8 * s,
        1.977_998_495_1 * l - 2.428_592_205_0 * m + 0.450_593_709_9 * s,
        0.025_904_037_1 * l + 0.782_771_766_2 * m - 0.808_675_766_0 * s,
    ]
}

fn from_oklab([l, a, b]: [f64; 3]) -> Ink {
    let l1 = (l + 0.396_337_777_4 * a + 0.215_803_757_3 * b).powi(3);
    let m1 = (l - 0.105_561_345_8 * a - 0.063_854_172_8 * b).powi(3);
    let s1 = (l - 0.089_484_177_5 * a - 1.291_485_548_0 * b).powi(3);
    let channel = |c: f64| {
        let c = if c <= 0.003_130_8 {
            12.92 * c
        } else {
            1.055 * c.powf(1.0 / 2.4) - 0.055
        };
        // 0 to 255 after the clamp.
        (c.clamp(0.0, 1.0) * 255.0).round() as Ink
    };
    let r = channel(4.076_741_662_1 * l1 - 3.307_711_591_3 * m1 + 0.230_969_929_2 * s1);
    let g = channel(-1.268_438_004_6 * l1 + 2.609_757_401_1 * m1 - 0.341_319_396_5 * s1);
    let b = channel(-0.004_196_086_3 * l1 - 0.703_418_614_7 * m1 + 1.707_614_700_9 * s1);
    (r << 16) | (g << 8) | b
}

/// `share` percent of `a`, the rest `b`, mixed in Oklab (as CSS `color-mix(in oklab, ...)`).
pub fn mix(a: Ink, share: u32, b: Ink) -> Ink {
    let t = f64::from(share.min(100)) / 100.0;
    let (a, b) = (oklab(a), oklab(b));
    from_oklab([0, 1, 2].map(|i| a[i] * t + b[i] * (1.0 - t)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_takes_the_nearest_palette() {
        let of = |ink: Ink| Palette::of_pixels(&[Argb::from_u32(0xff00_0000 | ink); 10]);
        assert_eq!(of(0xd0_2020), Some(Palette::Red));
        assert_eq!(of(0xf0_c020), Some(Palette::Gold));
        assert_eq!(of(0x30_a030), Some(Palette::Green));
        assert_eq!(of(0x30_50e0), Some(Palette::Blue));
        assert_eq!(of(0x80_8080), Some(Palette::Grey));
        assert_eq!(Palette::of_pixels(&[]), None);
        assert_eq!(
            Palette::of_pixels(&[Argb::from_u32(0x00ff_0000); 9]),
            None,
            "transparent"
        );
    }

    #[test]
    fn names_lead_back_and_only_grey_has_no_hue() {
        for p in Palette::ALL {
            assert_eq!(Palette::by_code(p.code()), Some(p));
            assert_eq!(p == Palette::Grey, p.hue().is_none());
        }
        for hash in 0..100 {
            assert_ne!(Palette::of_id(hash), Palette::Grey);
        }
    }

    #[test]
    fn mixing_keeps_the_ends_and_meets_in_the_middle() {
        assert_eq!(mix(0x12_3456, 100, 0xff_ffff), 0x12_3456);
        assert_eq!(mix(0x12_3456, 0, 0xfe_dcba), 0xfe_dcba);
        // What a browser gives for color-mix(in oklab, #000 50%, #fff).
        assert_eq!(mix(0, 50, 0xff_ffff), 0x63_6363);
    }
}
