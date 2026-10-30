//! Palettes of retro computers and consoles, in hardware order.

/// IBM EGA, all 64 colors in hardware order: index bits `rgbRGB`, where the upper-case bit adds
/// two thirds of a channel and the lower-case bit one third, so each channel has the levels 0x00,
/// 0x55, 0xaa and 0xff. Source: IBM *Enhanced Graphics Adapter* technical reference (1984), as
/// summarised in Wikipedia, "Enhanced Graphics Adapter", section "Color palette" (the default
/// 16-color table there is indices 0–5, 20, 7 and 56–63 of this one).
pub(super) const EGA: [u32; 64] = ega();

const fn ega() -> [u32; 64] {
    /// A channel from its two bits: the upper-case one at `high`, the lower-case one 3 above.
    const fn level(index: u32, high: u32) -> u32 {
        0xaa * (index >> high & 1) + 0x55 * (index >> (high + 3) & 1)
    }
    let mut out = [0u32; 64];
    let mut i = 0;
    while i < 64 {
        out[i as usize] = level(i, 2) << 16 | level(i, 1) << 8 | level(i, 0);
        i += 1;
    }
    out
}

/// Amstrad CPC, the 27 colors in firmware order: color `9·G + 3·R + B` with each channel off, half
/// on or on. Sources: Wikipedia, "Amstrad CPC", section "Video" ("each colour component assigned as
/// either off, half on, or on"), and the firmware numbering and names in Wikipedia, "List of 8-bit
/// computer hardware graphics", section "Amstrad CPC". Half on is taken as 0x80; real monitors
/// differ.
pub(super) const AMSTRAD_CPC: [u32; 27] = amstrad_cpc();

const fn amstrad_cpc() -> [u32; 27] {
    const LEVELS: [u32; 3] = [0x00, 0x80, 0xff];
    let mut out = [0u32; 27];
    let mut i = 0;
    while i < 27 {
        let (g, r, b) = (LEVELS[i / 9], LEVELS[i / 3 % 3], LEVELS[i % 3]);
        out[i] = r << 16 | g << 8 | b;
        i += 1;
    }
    out
}

/// IBM VGA, the 256 colors the BIOS loads for mode 13h, in DAC order: the 16 EGA colors, a gray ramp,
/// 24 hues at 3 saturations and 3 intensities, then 8 blacks. The 6-bit DAC values `v` are scaled
/// to 8 bits as `round(v · 255 / 63)`. Source: `DEFAULT_PALETTE` in `src/colors.rs` of the
/// `vga` crate, <https://github.com/rust-osdev/vga> at b91c228 (MIT or Apache-2.0), which follows
/// the IBM *PS/2 Hardware Interface Technical Reference* (1988).
pub(super) const VGA: &[u32] = &[
    0x000000, 0x0000aa, 0x00aa00, 0x00aaaa, 0xaa0000, 0xaa00aa, 0xaa5500, 0xaaaaaa, 0x555555, 0x5555ff, 0x55ff55,
    0x55ffff, 0xff5555, 0xff55ff, 0xffff55, 0xffffff, 0x000000, 0x141414, 0x202020, 0x2d2d2d, 0x393939, 0x454545,
    0x515151, 0x616161, 0x717171, 0x828282, 0x929292, 0xa2a2a2, 0xb6b6b6, 0xcacaca, 0xe3e3e3, 0xffffff, 0x0000ff,
    0x4100ff, 0x7d00ff, 0xbe00ff, 0xff00ff, 0xff00be, 0xff007d, 0xff0041, 0xff0000, 0xff4100, 0xff7d00, 0xffbe00,
    0xffff00, 0xbeff00, 0x7dff00, 0x41ff00, 0x00ff00, 0x00ff41, 0x00ff7d, 0x00ffbe, 0x00ffff, 0x00beff, 0x007dff,
    0x0041ff, 0x7d7dff, 0x9e7dff, 0xbe7dff, 0xdf7dff, 0xff7dff, 0xff7ddf, 0xff7dbe, 0xff7d9e, 0xff7d7d, 0xff9e7d,
    0xffbe7d, 0xffdf7d, 0xffff7d, 0xdfff7d, 0xbeff7d, 0x9eff7d, 0x7dff7d, 0x7dff9e, 0x7dffbe, 0x7dffdf, 0x7dffff,
    0x7ddfff, 0x7dbeff, 0x7d9eff, 0xb6b6ff, 0xc6b6ff, 0xdbb6ff, 0xebb6ff, 0xffb6ff, 0xffb6eb, 0xffb6db, 0xffb6c6,
    0xffb6b6, 0xffc6b6, 0xffdbb6, 0xffebb6, 0xffffb6, 0xebffb6, 0xdbffb6, 0xc6ffb6, 0xb6ffb6, 0xb6ffc6, 0xb6ffdb,
    0xb6ffeb, 0xb6ffff, 0xb6ebff, 0xb6dbff, 0xb6c6ff, 0x000071, 0x1c0071, 0x390071, 0x550071, 0x710071, 0x710055,
    0x710039, 0x71001c, 0x710000, 0x711c00, 0x713900, 0x715500, 0x717100, 0x557100, 0x397100, 0x1c7100, 0x007100,
    0x00711c, 0x007139, 0x007155, 0x007171, 0x005571, 0x003971, 0x001c71, 0x393971, 0x453971, 0x553971, 0x613971,
    0x713971, 0x713961, 0x713955, 0x713945, 0x713939, 0x714539, 0x715539, 0x716139, 0x717139, 0x617139, 0x557139,
    0x457139, 0x397139, 0x397145, 0x397155, 0x397161, 0x397171, 0x396171, 0x395571, 0x394571, 0x515171, 0x595171,
    0x615171, 0x695171, 0x715171, 0x715169, 0x715161, 0x715159, 0x715151, 0x715951, 0x716151, 0x716951, 0x717151,
    0x697151, 0x617151, 0x597151, 0x517151, 0x517159, 0x517161, 0x517169, 0x517171, 0x516971, 0x516171, 0x515971,
    0x000041, 0x100041, 0x200041, 0x310041, 0x410041, 0x410031, 0x410020, 0x410010, 0x410000, 0x411000, 0x412000,
    0x413100, 0x414100, 0x314100, 0x204100, 0x104100, 0x004100, 0x004110, 0x004120, 0x004131, 0x004141, 0x003141,
    0x002041, 0x001041, 0x202041, 0x282041, 0x312041, 0x392041, 0x412041, 0x412039, 0x412031, 0x412028, 0x412020,
    0x412820, 0x413120, 0x413920, 0x414120, 0x394120, 0x314120, 0x284120, 0x204120, 0x204128, 0x204131, 0x204139,
    0x204141, 0x203941, 0x203141, 0x202841, 0x2d2d41, 0x312d41, 0x352d41, 0x3d2d41, 0x412d41, 0x412d3d, 0x412d35,
    0x412d31, 0x412d2d, 0x41312d, 0x41352d, 0x413d2d, 0x41412d, 0x3d412d, 0x35412d, 0x31412d, 0x2d412d, 0x2d4131,
    0x2d4135, 0x2d413d, 0x2d4141, 0x2d3d41, 0x2d3541, 0x2d3141, 0x000000, 0x000000, 0x000000, 0x000000, 0x000000,
    0x000000, 0x000000, 0x000000,
];

/// Ricoh 2C02 (NTSC NES) PPU colors \$00–\$3F without emphasis, in hardware order. Values vary
/// between sources; these are the NESdev wiki table generated by Persune's `pally` (v0.23.0),
/// file `docs/NESDev/2C02G_U_wiki.pal` of <https://github.com/Gumball2415/pally> at 9635e9b
/// (MIT No Attribution). \$0D–\$0F, \$1D–\$1F, \$2E, \$2F, \$3E and \$3F are black (\$0D is the
/// "blacker than black" level games avoid); \$20 and \$30 are both white.
pub(super) const NES: &[u32] = &[
    0x575757, 0x000c8e, 0x0800a6, 0x340096, 0x550061, 0x630015, 0x5a0000, 0x3c0e00, 0x112800, 0x003b00, 0x004200,
    0x003a05, 0x002652, 0x000000, 0x000000, 0x000000, 0xa5a5a5, 0x0041d9, 0x2f1eff, 0x6704f2, 0x9400b4, 0xaa0057,
    0xa31800, 0x803900, 0x4b5b00, 0x137600, 0x008100, 0x007923, 0x006288, 0x000000, 0x000000, 0x000000, 0xffffff,
    0x4a9fff, 0x797eff, 0xaf63ff, 0xdd55ff, 0xf757c2, 0xf76a63, 0xdc8810, 0xaea900, 0x78c400, 0x4ad211, 0x2fcf64,
    0x2fbdc4, 0x414141, 0x000000, 0x000000, 0xffffff, 0xb9ddff, 0xcad1ff, 0xdec6ff, 0xf0c0ff, 0xfcc0ee, 0xfdc6ca,
    0xf5d0aa, 0xe4dd95, 0xd0e892, 0xbdeea2, 0xb2eec0, 0xb0e8e3, 0xb3b3b3, 0x000000, 0x000000,
];

/// Apple II low-resolution colors 0–15, as the Apple IIGS shows them (RGB, not NTSC artefact
/// colors): 12-bit values from Apple II Technical Note *Apple IIGS #63: Master Color Values*
/// (Apple Developer Technical Support, May 1991), table 1, each 4-bit channel `v` scaled by 17.
pub(super) const APPLE_2: &[u32] = &[
    0x000000, 0xdd0033, 0x000099, 0xdd22dd, 0x007722, 0x555555, 0x2222ff, 0x66aaff, 0x885500, 0xff6600, 0xaaaaaa,
    0xff9988, 0x11dd00, 0xffff00, 0x44ff99, 0xffffff,
];

/// TI TMS9918A/TMS9928A (MSX1) colors 1–15 in hardware order; color 0 is transparent and left out.
/// Derived from the Y, R−Y and B−Y levels of the *TMS9918A/TMS9928A/TMS9929A Video Display
/// Processors Data Manual* (TI, 1982), table 2-3, with the conversion and 1.6 gamma used in
/// Wikipedia, "TMS9918", section "CRT display" (revision 1373727963).
pub(super) const MSX: &[u32] = &[
    0x000000, 0x0aad1e, 0x34c84c, 0x2b2de3, 0x514bfb, 0xbd2925, 0x1ee2ef, 0xfb2c2b, 0xff5f4c, 0xbda22b, 0xd7b454,
    0x0a8c18, 0xaf329a, 0xb2b2b2, 0xffffff,
];

/// The Macintosh default 16-color palette (System 4.1 and later), index 0 white to 15 black: the
/// high byte of each of Apple's 16-bit channel values, as listed in Wikipedia, "List of software
/// palettes", section "Apple Macintosh default 16-color palette".
pub(super) const MAC_16: &[u32] = &[
    0xffffff, 0xfcf305, 0xff6402, 0xdd0806, 0xf20884, 0x4600a5, 0x0000d4, 0x02abea, 0x1fb714, 0x006411, 0x562c05,
    0x90713a, 0xc0c0c0, 0x808080, 0x404040, 0x000000,
];

/// Microsoft Windows and IBM OS/2 default 16 colors in index order. Values from the static color
/// table of the Microsoft *Windows 3.1 Device Driver Adaptation Guide*, "Color Palettes"; order as
/// in Wikipedia, "List of software palettes", section "Microsoft Windows and IBM OS/2 default
/// 16-color palette".
pub(super) const WINDOWS_16: &[u32] = &[
    0x000000, 0x800000, 0x008000, 0x808000, 0x000080, 0x800080, 0x008080, 0xc0c0c0, 0x808080, 0xff0000, 0x00ff00,
    0xffff00, 0x0000ff, 0xff00ff, 0x00ffff, 0xffffff,
];

/// The Windows 20 static colors: system palette indices 0–9 then 246–255, from the static color
/// table of the Microsoft *Windows 3.1 Device Driver Adaptation Guide*, "Color Palettes".
pub(super) const WINDOWS_20: &[u32] = &[
    0x000000, 0x800000, 0x008000, 0x808000, 0x000080, 0x800080, 0x008080, 0xc0c0c0, 0xc0dcc0, 0xa6caf0, 0xfffbf0,
    0xa0a0a4, 0x808080, 0xff0000, 0x00ff00, 0xffff00, 0x0000ff, 0xff00ff, 0x00ffff, 0xffffff,
];
