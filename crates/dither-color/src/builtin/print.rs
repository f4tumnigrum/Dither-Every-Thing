//! Printing inks.

/// Process inks on coated paper with their overprints, as sRGB: cyan, magenta, yellow, black, red
/// (M+Y), green (C+Y), blue (C+M), C+M+Y, and the paper. Converted from the CIELAB (D50) solids of
/// FOGRA39 (ISO 12647-2:2004/Amd 1, paper types 1 and 2), file `FOGRA39L.txt` of the ICC
/// Characterization Data Registry, <https://www.color.org/chardata/fogra39.xalter>, by Bradford
/// adaptation to D65 and clipping to sRGB (cyan, yellow and green lie outside it). [`CMYK_LAB`]
/// keeps the measured values.
pub(super) const CMYK: &[u32] = &[
    0x0097da, 0xd80b7b, 0xf7e000, 0x282828, 0xd71d24, 0x008f44, 0x342f80, 0x373737, 0xeff1f4,
];

/// The FOGRA39 CIELAB (D50) values behind [`CMYK`], in the same order (patches 1287, 1307, 1327,
/// 1347, 657, 721, 81, 729 and 1367).
#[cfg(test)]
pub(super) const CMYK_LAB: [[f32; 3]; 9] = [
    [55.0, -37.0, -50.0],
    [48.0, 74.0, -3.0],
    [89.0, -5.0, 93.0],
    [16.0, 0.0, 0.0],
    [47.0, 68.0, 48.0],
    [50.0, -65.0, 27.0],
    [24.0, 22.0, -46.0],
    [23.0, 0.0, 0.0],
    [95.0, 0.0, -2.0],
];

pub(super) const CMYK_NAMES: &[&str] = &[
    "Cyan",
    "Magenta",
    "Yellow",
    "Black",
    "Red (M+Y)",
    "Green (C+Y)",
    "Blue (C+M)",
    "C+M+Y",
    "Paper",
];

// Riso inks: sRGB approximations with each ink's name, Pantone reference and Riso Z-type code, in
// the order of `riso-colors.json` from <https://github.com/mattdesl/riso-colors> at 9080a64, which
// its author collected from stencil.wiki. That file is under the MIT License:
//
// Copyright (c) 2017 Matt DesLauriers
//
// Permission is hereby granted, free of charge, to any person obtaining a copy of this software and
// associated documentation files (the "Software"), to deal in the Software without restriction,
// including without limitation the rights to use, copy, modify, merge, publish, distribute,
// sublicense, and/or sell copies of the Software, and to permit persons to whom the Software is
// furnished to do so, subject to the following conditions:
//
// The above copyright notice and this permission notice shall be included in all copies or
// substantial portions of the Software.
//
// THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR IMPLIED, INCLUDING BUT
// NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND
// NONINFRINGEMENT. IN NO EVENT SHALL THE AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM,
// DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM, OUT
// OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE SOFTWARE.

pub(super) const RISO: &[u32] = &[
    0x000000, 0x914e72, 0x0078bf, 0x00a95c, 0x3255a4, 0xf15060, 0x3d5588, 0x765ba7, 0x00838a, 0xbb8b41, 0x407060,
    0xff665e, 0x925f52, 0xffe800, 0xd2515e, 0xff6c2f, 0xff48b0, 0x88898a, 0xac936e, 0xe45d50, 0xff7477, 0x62a8e5,
    0x4982cf, 0x0074a2, 0x235ba8, 0x484d7a, 0x435060, 0xd5e4c0, 0xa5aaa8, 0x70747c, 0x5f8289, 0x375e77, 0x5e695e,
    0x00aa93, 0x19975d, 0x397e58, 0x516e5a, 0x4a635d, 0x68724d, 0x62c2b1, 0x67b346, 0x009da5, 0x169b62, 0x237e74,
    0x2f6165, 0x9d7ad2, 0xaa60bf, 0x845991, 0x775d7a, 0x6c5d80, 0xf65058, 0xd2515e, 0xd1517a, 0x9e4c6e, 0xd1517a,
    0xa75154, 0xe3ed55, 0xffb511, 0xffae3b, 0xf6a04d, 0xee7f4b, 0xff6f4c, 0xb49f29, 0xba8032, 0xbd6439, 0x8e595a,
    0xf2cdcf, 0xf984ca, 0xe6b5c9, 0xbd8ca6, 0x914e72, 0x928d88, 0xffffff, 0x5ec8e5, 0x82d8d5, 0xffe900, 0xff4c65,
    0x44d62c,
];

pub(super) const RISO_NAMES: &[&str] = &[
    "Black [BLACK U]",
    "Burgundy [235 U; S-4225]",
    "Blue [3005 U; S-4257]",
    "Green [354 U; S-4259]",
    "Medium Blue [286 U; S-4261]",
    "Bright Red [185 U; S-4263]",
    "RisoFederal Blue [288 U; S-4265]",
    "Purple [2685 U; S-4267]",
    "Teal [321 U; S-4269]",
    "Flat Gold [1245 U; S-4271]",
    "Hunter Green [342 U; S-4273]",
    "Red [WARM RED U; S-4275]",
    "Brown [7526 U; S-4277]",
    "Yellow [YELLOW U; S-4279]",
    "Marine Red [186 U; S-4281]",
    "Orange [ORANGE 021 U; S-4283]",
    "Fluorescent Pink [806 U; S-4287]",
    "Light Gray [424 U; S-4291]",
    "Metallic Gold [872 U;  S-2772]",
    "Crimson [485 U; S-4285]",
    "Fluorescent Orange [805 U; S-4289]",
    "Cornflower [292 U; S-4617]",
    "Sky Blue [285U; S-4618]",
    "Sea Blue [307 U; S-4619]",
    "Lake [293 U; S-4620]",
    "Indigo [2758 U; S-4621]",
    "Midnight [296 U; S-4622]",
    "Mist [7485 U; S-4623]",
    "Granite [7538 U; S-4624]",
    "Charcoal [7540 U; S-4625]",
    "Smoky Teal [5483 U; S-4626]",
    "Steel [302 U; S-4627]",
    "Slate [5605 U; S-4628]",
    "Turquoise [3275 U; S-4629]",
    "Emerald [355 U; S-4630]",
    "Grass [356 U; S-4631]",
    "Forest [357 U; S-4632]",
    "Spruce [567 U; S-4633]",
    "Moss [371 U; S-4634]",
    "Sea Foam [570 U; S-4635]",
    "Kelly Green [ 368 U; S-4636]",
    "Light Teal [320 U; S-4637]",
    "Ivy [347 U; S-4638]",
    "Pine [3295 U; S-4639]",
    "Lagoon [323 U; S-4640]",
    "Violet [265 U; S-4641]",
    "Orchid [2592 U; S-4642]",
    "Plum [2603 U; S-4644]",
    "Raisin [519 U; S-4645]",
    "Grape [2695 U; S-4646]",
    "Scarlet [RED 032 U; S-4647]",
    "Tomato [186 U; S-4648]",
    "Cranberry [214 U; S-4649]",
    "Maroon [221 U; S-4650]",
    "Raspberry Red [214U; S-4651]",
    "Brick [1807 U; S-4652]",
    "Light Lime [387 U; S-4653]",
    "Sunflower [116 U; S-4654]",
    "Melon [1235 U; S-4655]",
    "Apricot [143 U; S-4656]",
    "Paprika [158 U; S-4657]",
    "Pumpkin [1655 U; S-4658]",
    "Bright Olive Green [103 U; S-4659]",
    "Bright Gold [131 U; S-4660]",
    "Copper [1525 U; S-4661]",
    "Mahogany [491 U; S-4662]",
    "Bisque [503 U; S-4663]",
    "Bubble Gum [231 U; S-4664]",
    "Light Mauve [7430 U; S-4665]",
    "Dark Mauve [687 U; S-4666]",
    "Wine [235 U; S-4674]",
    "Gray [403 U; S-4693]",
    "White [S-4722 ]",
    "Aqua [637 U; S-4917]",
    "Mint [324 U; S-6316]",
    "Fluorescent Yellow [803 U; S-7761]",
    "Fluorescent Red [812 U; S-7762]",
    "Fluorescent Green [802 U; S-7763]",
];
