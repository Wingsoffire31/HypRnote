use crate::strokes::{BrushStroke, Stroke};
use p2d::math::Vector2;
use rnote_compose::Style;
use rnote_compose::penpath::{Element, PenPath};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum HandwritingStyle {
    #[default]
    Cursive,
    Print,
    Fountain,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CustomGlyph {
    pub advance: f64,
    /// Normalized strokes inside the guide box (ascender ~0.05, x-height ~0.38, baseline ~0.85, descender ~1.12).
    /// Each point is `[x, y, pressure]`.
    pub strokes: Vec<Vec<[f64; 3]>>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct CustomHandwritingFont {
    pub name: String,
    pub glyphs: BTreeMap<char, CustomGlyph>,
}

type Polyline = &'static [(f64, f64)];

struct GlyphDef {
    advance: f64,
    strokes: &'static [Polyline],
}

fn glyph_for_char(ch: char) -> GlyphDef {
    match ch {
        // Lowercase a-z (x-height ~0.38, baseline 0.85, ascender 0.02, descender 1.12)
        'a' => GlyphDef {
            advance: 0.62,
            strokes: &[
                &[(0.46, 0.44), (0.28, 0.37), (0.10, 0.50), (0.09, 0.76), (0.25, 0.86), (0.45, 0.72)],
                &[(0.48, 0.39), (0.47, 0.78), (0.56, 0.86)],
            ],
        },
        'b' => GlyphDef {
            advance: 0.60,
            strokes: &[
                &[(0.14, 0.02), (0.13, 0.85)],
                &[(0.13, 0.52), (0.34, 0.37), (0.50, 0.50), (0.49, 0.76), (0.32, 0.86), (0.13, 0.76)],
            ],
        },
        'c' => GlyphDef {
            advance: 0.54,
            strokes: &[&[(0.46, 0.44), (0.28, 0.37), (0.11, 0.50), (0.11, 0.75), (0.28, 0.86), (0.48, 0.79)]],
        },
        'd' => GlyphDef {
            advance: 0.62,
            strokes: &[
                &[(0.47, 0.45), (0.29, 0.37), (0.11, 0.50), (0.11, 0.76), (0.28, 0.86), (0.47, 0.72)],
                &[(0.48, 0.02), (0.47, 0.78), (0.56, 0.86)],
            ],
        },
        'e' => GlyphDef {
            advance: 0.56,
            strokes: &[&[
                (0.12, 0.60),
                (0.46, 0.56),
                (0.44, 0.41),
                (0.25, 0.37),
                (0.10, 0.53),
                (0.12, 0.77),
                (0.30, 0.86),
                (0.50, 0.78),
            ]],
        },
        'f' => GlyphDef {
            advance: 0.44,
            strokes: &[
                &[(0.42, 0.08), (0.31, 0.01), (0.21, 0.12), (0.19, 0.86)],
                &[(0.07, 0.41), (0.37, 0.39)],
            ],
        },
        'g' => GlyphDef {
            advance: 0.60,
            strokes: &[
                &[(0.47, 0.45), (0.28, 0.37), (0.10, 0.51), (0.11, 0.75), (0.29, 0.84), (0.47, 0.71)],
                &[(0.48, 0.39), (0.47, 0.96), (0.37, 1.12), (0.18, 1.10), (0.10, 1.00)],
            ],
        },
        'h' => GlyphDef {
            advance: 0.60,
            strokes: &[
                &[(0.13, 0.02), (0.12, 0.86)],
                &[(0.13, 0.53), (0.28, 0.38), (0.45, 0.43), (0.47, 0.80), (0.54, 0.86)],
            ],
        },
        'i' => GlyphDef {
            advance: 0.30,
            strokes: &[
                &[(0.14, 0.39), (0.14, 0.80), (0.22, 0.86)],
                &[(0.14, 0.18), (0.15, 0.22)],
            ],
        },
        'j' => GlyphDef {
            advance: 0.34,
            strokes: &[
                &[(0.23, 0.39), (0.22, 0.98), (0.14, 1.12), (0.04, 1.08)],
                &[(0.22, 0.18), (0.23, 0.22)],
            ],
        },
        'k' => GlyphDef {
            advance: 0.56,
            strokes: &[
                &[(0.13, 0.02), (0.12, 0.86)],
                &[(0.44, 0.38), (0.15, 0.63), (0.46, 0.85)],
            ],
        },
        'l' => GlyphDef {
            advance: 0.30,
            strokes: &[&[(0.13, 0.02), (0.13, 0.78), (0.22, 0.86)]],
        },
        'm' => GlyphDef {
            advance: 0.86,
            strokes: &[
                &[(0.10, 0.39), (0.09, 0.85)],
                &[(0.10, 0.51), (0.24, 0.38), (0.40, 0.45), (0.42, 0.85)],
                &[(0.42, 0.51), (0.58, 0.38), (0.74, 0.45), (0.75, 0.80), (0.82, 0.86)],
            ],
        },
        'n' => GlyphDef {
            advance: 0.60,
            strokes: &[
                &[(0.12, 0.39), (0.11, 0.85)],
                &[(0.12, 0.52), (0.28, 0.38), (0.46, 0.44), (0.48, 0.80), (0.55, 0.86)],
            ],
        },
        'o' => GlyphDef {
            advance: 0.58,
            strokes: &[&[
                (0.28, 0.37),
                (0.11, 0.48),
                (0.10, 0.73),
                (0.28, 0.86),
                (0.46, 0.75),
                (0.47, 0.50),
                (0.28, 0.37),
            ]],
        },
        'p' => GlyphDef {
            advance: 0.60,
            strokes: &[
                &[(0.13, 0.39), (0.12, 1.12)],
                &[(0.13, 0.48), (0.31, 0.37), (0.49, 0.49), (0.48, 0.76), (0.30, 0.86), (0.13, 0.76)],
            ],
        },
        'q' => GlyphDef {
            advance: 0.60,
            strokes: &[
                &[(0.47, 0.45), (0.29, 0.37), (0.10, 0.50), (0.11, 0.76), (0.29, 0.85), (0.47, 0.72)],
                &[(0.48, 0.39), (0.47, 1.12), (0.57, 1.03)],
            ],
        },
        'r' => GlyphDef {
            advance: 0.44,
            strokes: &[
                &[(0.13, 0.39), (0.12, 0.85)],
                &[(0.13, 0.55), (0.24, 0.39), (0.39, 0.41)],
            ],
        },
        's' => GlyphDef {
            advance: 0.50,
            strokes: &[&[
                (0.42, 0.43),
                (0.26, 0.37),
                (0.12, 0.45),
                (0.16, 0.58),
                (0.38, 0.64),
                (0.42, 0.77),
                (0.26, 0.86),
                (0.10, 0.80),
            ]],
        },
        't' => GlyphDef {
            advance: 0.42,
            strokes: &[
                &[(0.19, 0.09), (0.18, 0.76), (0.27, 0.86), (0.37, 0.81)],
                &[(0.06, 0.39), (0.35, 0.37)],
            ],
        },
        'u' => GlyphDef {
            advance: 0.60,
            strokes: &[
                &[(0.12, 0.39), (0.12, 0.73), (0.26, 0.86), (0.46, 0.73)],
                &[(0.47, 0.39), (0.47, 0.80), (0.55, 0.86)],
            ],
        },
        'v' => GlyphDef {
            advance: 0.54,
            strokes: &[&[(0.09, 0.39), (0.27, 0.85), (0.46, 0.39)]],
        },
        'w' => GlyphDef {
            advance: 0.78,
            strokes: &[&[
                (0.08, 0.39),
                (0.22, 0.85),
                (0.39, 0.52),
                (0.55, 0.85),
                (0.70, 0.39),
            ]],
        },
        'x' => GlyphDef {
            advance: 0.54,
            strokes: &[
                &[(0.10, 0.39), (0.44, 0.85)],
                &[(0.44, 0.39), (0.10, 0.85)],
            ],
        },
        'y' => GlyphDef {
            advance: 0.56,
            strokes: &[
                &[(0.10, 0.39), (0.28, 0.82)],
                &[(0.46, 0.39), (0.22, 1.00), (0.12, 1.12), (0.05, 1.08)],
            ],
        },
        'z' => GlyphDef {
            advance: 0.52,
            strokes: &[&[(0.10, 0.40), (0.44, 0.39), (0.10, 0.84), (0.46, 0.85)]],
        },
        'ä' => GlyphDef {
            advance: 0.62,
            strokes: &[
                &[(0.46, 0.44), (0.28, 0.37), (0.10, 0.50), (0.09, 0.76), (0.25, 0.86), (0.45, 0.72)],
                &[(0.48, 0.39), (0.47, 0.78), (0.56, 0.86)],
                &[(0.18, 0.21), (0.19, 0.25)],
                &[(0.38, 0.21), (0.39, 0.25)],
            ],
        },
        'ö' => GlyphDef {
            advance: 0.58,
            strokes: &[
                &[(0.28, 0.37), (0.11, 0.48), (0.10, 0.73), (0.28, 0.86), (0.46, 0.75), (0.47, 0.50), (0.28, 0.37)],
                &[(0.19, 0.21), (0.20, 0.25)],
                &[(0.38, 0.21), (0.39, 0.25)],
            ],
        },
        'ü' => GlyphDef {
            advance: 0.60,
            strokes: &[
                &[(0.12, 0.39), (0.12, 0.73), (0.26, 0.86), (0.46, 0.73)],
                &[(0.47, 0.39), (0.47, 0.80), (0.55, 0.86)],
                &[(0.19, 0.21), (0.20, 0.25)],
                &[(0.39, 0.21), (0.40, 0.25)],
            ],
        },
        'ß' => GlyphDef {
            advance: 0.62,
            strokes: &[&[
                (0.13, 0.92),
                (0.13, 0.16),
                (0.24, 0.03),
                (0.42, 0.07),
                (0.44, 0.26),
                (0.26, 0.41),
                (0.48, 0.52),
                (0.50, 0.75),
                (0.32, 0.86),
                (0.20, 0.80),
            ]],
        },

        // Uppercase A-Z
        'A' => GlyphDef {
            advance: 0.68,
            strokes: &[
                &[(0.08, 0.85), (0.34, 0.02), (0.60, 0.85)],
                &[(0.17, 0.56), (0.51, 0.55)],
            ],
        },
        'B' => GlyphDef {
            advance: 0.66,
            strokes: &[
                &[(0.13, 0.03), (0.12, 0.85)],
                &[(0.13, 0.04), (0.44, 0.05), (0.54, 0.20), (0.44, 0.40), (0.13, 0.42), (0.49, 0.44), (0.58, 0.65), (0.45, 0.84), (0.12, 0.85)],
            ],
        },
        'C' => GlyphDef {
            advance: 0.64,
            strokes: &[&[(0.56, 0.16), (0.40, 0.03), (0.18, 0.14), (0.10, 0.45), (0.18, 0.75), (0.40, 0.86), (0.58, 0.75)]],
        },
        'D' => GlyphDef {
            advance: 0.68,
            strokes: &[
                &[(0.13, 0.03), (0.12, 0.85)],
                &[(0.13, 0.04), (0.44, 0.07), (0.60, 0.30), (0.59, 0.62), (0.42, 0.84), (0.12, 0.85)],
            ],
        },
        'E' => GlyphDef {
            advance: 0.60,
            strokes: &[
                &[(0.52, 0.04), (0.13, 0.04), (0.12, 0.85), (0.54, 0.84)],
                &[(0.13, 0.43), (0.44, 0.42)],
            ],
        },
        'F' => GlyphDef {
            advance: 0.58,
            strokes: &[
                &[(0.50, 0.04), (0.13, 0.04), (0.12, 0.85)],
                &[(0.13, 0.44), (0.44, 0.43)],
            ],
        },
        'G' => GlyphDef {
            advance: 0.68,
            strokes: &[
                &[(0.56, 0.15), (0.38, 0.03), (0.17, 0.15), (0.10, 0.46), (0.18, 0.76), (0.40, 0.86), (0.58, 0.72), (0.58, 0.49), (0.38, 0.49)],
            ],
        },
        'H' => GlyphDef {
            advance: 0.68,
            strokes: &[
                &[(0.13, 0.03), (0.12, 0.85)],
                &[(0.55, 0.03), (0.54, 0.85)],
                &[(0.13, 0.44), (0.55, 0.43)],
            ],
        },
        'I' => GlyphDef {
            advance: 0.34,
            strokes: &[
                &[(0.17, 0.03), (0.17, 0.85)],
                &[(0.07, 0.04), (0.27, 0.04)],
                &[(0.07, 0.85), (0.27, 0.85)],
            ],
        },
        'J' => GlyphDef {
            advance: 0.48,
            strokes: &[&[(0.38, 0.03), (0.38, 0.64), (0.28, 0.84), (0.12, 0.84), (0.06, 0.70)]],
        },
        'K' => GlyphDef {
            advance: 0.64,
            strokes: &[
                &[(0.13, 0.03), (0.12, 0.85)],
                &[(0.55, 0.04), (0.14, 0.48), (0.56, 0.85)],
            ],
        },
        'L' => GlyphDef {
            advance: 0.56,
            strokes: &[&[(0.13, 0.03), (0.12, 0.85), (0.50, 0.84)]],
        },
        'M' => GlyphDef {
            advance: 0.82,
            strokes: &[
                &[(0.11, 0.85), (0.13, 0.03), (0.41, 0.56), (0.69, 0.03), (0.71, 0.85)],
            ],
        },
        'N' => GlyphDef {
            advance: 0.68,
            strokes: &[&[(0.13, 0.85), (0.13, 0.03), (0.55, 0.85), (0.55, 0.03)]],
        },
        'O' => GlyphDef {
            advance: 0.70,
            strokes: &[&[
                (0.35, 0.03),
                (0.14, 0.16),
                (0.10, 0.46),
                (0.16, 0.75),
                (0.36, 0.86),
                (0.56, 0.74),
                (0.60, 0.43),
                (0.54, 0.14),
                (0.35, 0.03),
            ]],
        },
        'P' => GlyphDef {
            advance: 0.62,
            strokes: &[
                &[(0.13, 0.03), (0.12, 0.85)],
                &[(0.13, 0.04), (0.45, 0.05), (0.55, 0.22), (0.45, 0.44), (0.13, 0.45)],
            ],
        },
        'Q' => GlyphDef {
            advance: 0.72,
            strokes: &[
                &[(0.35, 0.03), (0.14, 0.16), (0.10, 0.46), (0.16, 0.75), (0.36, 0.86), (0.56, 0.74), (0.60, 0.43), (0.54, 0.14), (0.35, 0.03)],
                &[(0.40, 0.64), (0.62, 0.90)],
            ],
        },
        'R' => GlyphDef {
            advance: 0.64,
            strokes: &[
                &[(0.13, 0.03), (0.12, 0.85)],
                &[(0.13, 0.04), (0.45, 0.05), (0.54, 0.22), (0.44, 0.43), (0.13, 0.44), (0.55, 0.85)],
            ],
        },
        'S' => GlyphDef {
            advance: 0.60,
            strokes: &[&[
                (0.52, 0.14),
                (0.35, 0.03),
                (0.15, 0.12),
                (0.15, 0.31),
                (0.46, 0.48),
                (0.53, 0.68),
                (0.35, 0.86),
                (0.12, 0.78),
            ]],
        },
        'T' => GlyphDef {
            advance: 0.60,
            strokes: &[
                &[(0.06, 0.04), (0.54, 0.04)],
                &[(0.30, 0.04), (0.29, 0.85)],
            ],
        },
        'U' => GlyphDef {
            advance: 0.68,
            strokes: &[&[(0.13, 0.03), (0.13, 0.64), (0.25, 0.84), (0.45, 0.84), (0.55, 0.64), (0.55, 0.03)]],
        },
        'V' => GlyphDef {
            advance: 0.64,
            strokes: &[&[(0.09, 0.03), (0.32, 0.85), (0.55, 0.03)]],
        },
        'W' => GlyphDef {
            advance: 0.88,
            strokes: &[&[(0.08, 0.03), (0.25, 0.85), (0.44, 0.30), (0.63, 0.85), (0.80, 0.03)]],
        },
        'X' => GlyphDef {
            advance: 0.64,
            strokes: &[
                &[(0.10, 0.03), (0.54, 0.85)],
                &[(0.54, 0.03), (0.10, 0.85)],
            ],
        },
        'Y' => GlyphDef {
            advance: 0.64,
            strokes: &[
                &[(0.09, 0.03), (0.32, 0.46)],
                &[(0.55, 0.03), (0.32, 0.46), (0.31, 0.85)],
            ],
        },
        'Z' => GlyphDef {
            advance: 0.62,
            strokes: &[&[(0.10, 0.04), (0.54, 0.04), (0.10, 0.85), (0.55, 0.85)]],
        },
        'Ä' => GlyphDef {
            advance: 0.68,
            strokes: &[
                &[(0.08, 0.85), (0.34, 0.08), (0.60, 0.85)],
                &[(0.17, 0.56), (0.51, 0.55)],
                &[(0.22, -0.07), (0.23, -0.02)],
                &[(0.45, -0.07), (0.46, -0.02)],
            ],
        },
        'Ö' => GlyphDef {
            advance: 0.70,
            strokes: &[
                &[(0.35, 0.08), (0.14, 0.20), (0.10, 0.48), (0.16, 0.76), (0.36, 0.86), (0.56, 0.75), (0.60, 0.46), (0.54, 0.19), (0.35, 0.08)],
                &[(0.22, -0.06), (0.23, -0.01)],
                &[(0.47, -0.06), (0.48, -0.01)],
            ],
        },
        'Ü' => GlyphDef {
            advance: 0.68,
            strokes: &[
                &[(0.13, 0.08), (0.13, 0.66), (0.25, 0.85), (0.45, 0.85), (0.55, 0.66), (0.55, 0.08)],
                &[(0.22, -0.06), (0.23, -0.01)],
                &[(0.45, -0.06), (0.46, -0.01)],
            ],
        },

        // Digits 0-9
        '0' => GlyphDef {
            advance: 0.58,
            strokes: &[&[(0.29, 0.04), (0.12, 0.18), (0.10, 0.48), (0.15, 0.76), (0.30, 0.86), (0.46, 0.74), (0.48, 0.44), (0.44, 0.16), (0.29, 0.04)]],
        },
        '1' => GlyphDef {
            advance: 0.46,
            strokes: &[&[(0.13, 0.25), (0.30, 0.04), (0.29, 0.85)]],
        },
        '2' => GlyphDef {
            advance: 0.56,
            strokes: &[&[(0.11, 0.22), (0.26, 0.04), (0.45, 0.10), (0.45, 0.34), (0.10, 0.84), (0.49, 0.85)]],
        },
        '3' => GlyphDef {
            advance: 0.56,
            strokes: &[&[(0.11, 0.14), (0.32, 0.04), (0.46, 0.18), (0.39, 0.37), (0.24, 0.42), (0.43, 0.49), (0.48, 0.71), (0.29, 0.86), (0.10, 0.78)]],
        },
        '4' => GlyphDef {
            advance: 0.58,
            strokes: &[
                &[(0.34, 0.04), (0.09, 0.56), (0.51, 0.56)],
                &[(0.41, 0.28), (0.40, 0.85)],
            ],
        },
        '5' => GlyphDef {
            advance: 0.56,
            strokes: &[
                &[(0.46, 0.05), (0.16, 0.05), (0.14, 0.40), (0.35, 0.36), (0.49, 0.52), (0.46, 0.76), (0.28, 0.86), (0.11, 0.79)],
            ],
        },
        '6' => GlyphDef {
            advance: 0.58,
            strokes: &[&[(0.45, 0.10), (0.26, 0.04), (0.12, 0.28), (0.10, 0.67), (0.26, 0.86), (0.45, 0.76), (0.47, 0.52), (0.29, 0.42), (0.12, 0.54)]],
        },
        '7' => GlyphDef {
            advance: 0.54,
            strokes: &[
                &[(0.09, 0.05), (0.47, 0.05), (0.21, 0.85)],
                &[(0.19, 0.47), (0.43, 0.46)],
            ],
        },
        '8' => GlyphDef {
            advance: 0.58,
            strokes: &[&[
                (0.30, 0.42),
                (0.13, 0.29),
                (0.15, 0.10),
                (0.32, 0.04),
                (0.46, 0.14),
                (0.43, 0.32),
                (0.28, 0.42),
                (0.11, 0.58),
                (0.13, 0.78),
                (0.30, 0.86),
                (0.47, 0.76),
                (0.46, 0.55),
                (0.30, 0.42),
            ]],
        },
        '9' => GlyphDef {
            advance: 0.58,
            strokes: &[&[
                (0.47, 0.36),
                (0.32, 0.47),
                (0.14, 0.40),
                (0.12, 0.17),
                (0.29, 0.04),
                (0.46, 0.15),
                (0.47, 0.54),
                (0.38, 0.81),
                (0.16, 0.86),
            ]],
        },

        // Punctuation & math symbols
        '.' => GlyphDef {
            advance: 0.24,
            strokes: &[&[(0.11, 0.81), (0.13, 0.85)]],
        },
        ',' => GlyphDef {
            advance: 0.26,
            strokes: &[&[(0.14, 0.78), (0.13, 0.90), (0.07, 0.99)]],
        },
        ':' => GlyphDef {
            advance: 0.26,
            strokes: &[
                &[(0.12, 0.44), (0.13, 0.48)],
                &[(0.12, 0.80), (0.13, 0.84)],
            ],
        },
        ';' => GlyphDef {
            advance: 0.28,
            strokes: &[
                &[(0.14, 0.44), (0.15, 0.48)],
                &[(0.15, 0.78), (0.13, 0.90), (0.07, 0.99)],
            ],
        },
        '!' => GlyphDef {
            advance: 0.28,
            strokes: &[
                &[(0.14, 0.04), (0.14, 0.62)],
                &[(0.14, 0.80), (0.15, 0.85)],
            ],
        },
        '?' => GlyphDef {
            advance: 0.52,
            strokes: &[
                &[(0.11, 0.19), (0.24, 0.04), (0.42, 0.12), (0.41, 0.34), (0.25, 0.49), (0.25, 0.63)],
                &[(0.25, 0.80), (0.26, 0.85)],
            ],
        },
        '-' | '–' | '—' => GlyphDef {
            advance: 0.48,
            strokes: &[&[(0.09, 0.54), (0.39, 0.53)]],
        },
        '_' => GlyphDef {
            advance: 0.52,
            strokes: &[&[(0.05, 0.92), (0.47, 0.92)]],
        },
        '+' => GlyphDef {
            advance: 0.56,
            strokes: &[
                &[(0.09, 0.50), (0.47, 0.50)],
                &[(0.28, 0.31), (0.28, 0.69)],
            ],
        },
        '=' => GlyphDef {
            advance: 0.56,
            strokes: &[
                &[(0.09, 0.41), (0.47, 0.41)],
                &[(0.09, 0.60), (0.47, 0.60)],
            ],
        },
        '*' => GlyphDef {
            advance: 0.48,
            strokes: &[
                &[(0.24, 0.18), (0.24, 0.50)],
                &[(0.10, 0.27), (0.38, 0.41)],
                &[(0.38, 0.27), (0.10, 0.41)],
            ],
        },
        '×' => GlyphDef {
            advance: 0.52,
            strokes: &[
                &[(0.12, 0.36), (0.40, 0.66)],
                &[(0.40, 0.36), (0.12, 0.66)],
            ],
        },
        '/' => GlyphDef {
            advance: 0.46,
            strokes: &[&[(0.38, 0.04), (0.08, 0.92)]],
        },
        '(' => GlyphDef {
            advance: 0.34,
            strokes: &[&[(0.27, 0.02), (0.13, 0.26), (0.11, 0.58), (0.26, 0.94)]],
        },
        ')' => GlyphDef {
            advance: 0.34,
            strokes: &[&[(0.09, 0.02), (0.22, 0.26), (0.23, 0.58), (0.09, 0.94)]],
        },
        '[' => GlyphDef {
            advance: 0.34,
            strokes: &[&[(0.26, 0.02), (0.11, 0.02), (0.11, 0.94), (0.26, 0.94)]],
        },
        ']' => GlyphDef {
            advance: 0.34,
            strokes: &[&[(0.09, 0.02), (0.24, 0.02), (0.24, 0.94), (0.09, 0.94)]],
        },
        '{' => GlyphDef {
            advance: 0.38,
            strokes: &[&[(0.30, 0.02), (0.18, 0.14), (0.19, 0.40), (0.08, 0.48), (0.19, 0.56), (0.18, 0.82), (0.30, 0.94)]],
        },
        '}' => GlyphDef {
            advance: 0.38,
            strokes: &[&[(0.08, 0.02), (0.20, 0.14), (0.19, 0.40), (0.30, 0.48), (0.19, 0.56), (0.20, 0.82), (0.08, 0.94)]],
        },
        '<' => GlyphDef {
            advance: 0.54,
            strokes: &[&[(0.45, 0.28), (0.10, 0.50), (0.45, 0.72)]],
        },
        '>' => GlyphDef {
            advance: 0.54,
            strokes: &[&[(0.10, 0.28), (0.45, 0.50), (0.10, 0.72)]],
        },
        '\'' | '’' | '‘' => GlyphDef {
            advance: 0.22,
            strokes: &[&[(0.11, 0.06), (0.09, 0.26)]],
        },
        '"' | '„' | '“' | '”' => GlyphDef {
            advance: 0.34,
            strokes: &[
                &[(0.10, 0.06), (0.09, 0.26)],
                &[(0.23, 0.06), (0.22, 0.26)],
            ],
        },
        '#' => GlyphDef {
            advance: 0.62,
            strokes: &[
                &[(0.22, 0.12), (0.16, 0.78)],
                &[(0.44, 0.12), (0.38, 0.78)],
                &[(0.08, 0.34), (0.54, 0.33)],
                &[(0.06, 0.56), (0.52, 0.55)],
            ],
        },
        '%' => GlyphDef {
            advance: 0.74,
            strokes: &[
                &[(0.58, 0.08), (0.14, 0.84)],
                &[(0.18, 0.10), (0.09, 0.20), (0.18, 0.32), (0.28, 0.20), (0.18, 0.10)],
                &[(0.55, 0.58), (0.46, 0.70), (0.55, 0.82), (0.65, 0.70), (0.55, 0.58)],
            ],
        },
        '&' => GlyphDef {
            advance: 0.68,
            strokes: &[&[
                (0.56, 0.85),
                (0.18, 0.42),
                (0.14, 0.16),
                (0.30, 0.04),
                (0.42, 0.16),
                (0.28, 0.36),
                (0.10, 0.58),
                (0.18, 0.82),
                (0.42, 0.82),
                (0.58, 0.58),
            ]],
        },
        '@' => GlyphDef {
            advance: 0.78,
            strokes: &[&[
                (0.52, 0.44),
                (0.38, 0.36),
                (0.26, 0.48),
                (0.29, 0.66),
                (0.45, 0.66),
                (0.54, 0.46),
                (0.52, 0.66),
                (0.65, 0.66),
                (0.70, 0.34),
                (0.48, 0.14),
                (0.20, 0.22),
                (0.10, 0.52),
                (0.22, 0.80),
                (0.56, 0.86),
            ]],
        },
        '°' => GlyphDef {
            advance: 0.32,
            strokes: &[&[(0.16, 0.06), (0.09, 0.14), (0.16, 0.24), (0.23, 0.14), (0.16, 0.06)]],
        },
        other => match normalize_fallback_ascii(other) {
            Some(ascii) => return glyph_for_char(ascii),
            None => GlyphDef {
                advance: 0.46,
                strokes: &[&[(0.10, 0.54), (0.36, 0.54)]],
            },
        },
    }
}

fn normalize_fallback_ascii(ch: char) -> Option<char> {
    match ch {
        'à' | 'á' | 'â' | 'ã' | 'å' => Some('a'),
        'À' | 'Á' | 'Â' | 'Ã' | 'Å' => Some('A'),
        'è' | 'é' | 'ê' | 'ë' => Some('e'),
        'È' | 'É' | 'Ê' | 'Ë' => Some('E'),
        'ì' | 'í' | 'î' | 'ï' => Some('i'),
        'Ì' | 'Í' | 'Î' | 'Ï' => Some('I'),
        'ò' | 'ó' | 'ô' | 'õ' => Some('o'),
        'Ò' | 'Ó' | 'Ô' | 'Õ' => Some('O'),
        'ù' | 'ú' | 'û' => Some('u'),
        'Ù' | 'Ú' | 'Û' => Some('U'),
        'ñ' => Some('n'),
        'Ñ' => Some('N'),
        'ç' => Some('c'),
        'Ç' => Some('C'),
        '÷' => Some('/'),
        '·' | '•' => Some('.'),
        _ => None,
    }
}

fn hash_u64(seed: u64) -> f64 {
    let mut x = seed ^ 0x9e37_79b9_7f4a_7c15;
    x = x.wrapping_mul(0xbf58_476d_1ce4_e5b9);
    x ^= x >> 27;
    x = x.wrapping_mul(0x94d0_49bb_1331_11eb);
    x ^= x >> 31;
    // Maps to [-1.0, 1.0]
    ((x >> 11) as f64 / ((1u64 << 53) as f64)) * 2.0 - 1.0
}

fn chaikin_smooth(points: Vec<(f64, f64)>, passes: usize) -> Vec<(f64, f64)> {
    let mut pts = points;
    for _ in 0..passes {
        if pts.len() < 3 {
            break;
        }
        let mut next = Vec::with_capacity(pts.len() * 2);
        next.push(pts[0]);
        for win in pts.windows(2) {
            let (x0, y0) = win[0];
            let (x1, y1) = win[1];
            next.push((0.75 * x0 + 0.25 * x1, 0.75 * y0 + 0.25 * y1));
            next.push((0.25 * x0 + 0.75 * x1, 0.25 * y0 + 0.75 * y1));
        }
        if let Some(&last) = pts.last() {
            next.push(last);
        }
        pts = next;
    }
    pts
}

fn wrap_text_lines(
    text: &str,
    font_size: f64,
    max_width: f64,
    advance_scale: f64,
    custom_font: Option<&CustomHandwritingFont>,
) -> Vec<String> {
    let mut out = Vec::new();
    let space_advance = 0.38 * font_size * advance_scale;

    for raw_line in text.split('\n') {
        if raw_line.trim().is_empty() {
            out.push(String::new());
            continue;
        }
        let expanded = raw_line.replace('\t', "    ");
        let mut current = String::new();
        let mut current_w = 0.0_f64;

        for token in expanded.split(' ') {
            if token.is_empty() {
                if current_w + space_advance <= max_width {
                    current.push(' ');
                    current_w += space_advance;
                }
                continue;
            }
            let word_w: f64 = token
                .chars()
                .map(|c| {
                    if let Some(custom) = custom_font.and_then(|f| f.glyphs.get(&c)) {
                        custom.advance * font_size
                    } else {
                        glyph_for_char(c).advance * font_size * advance_scale
                    }
                })
                .sum();
            let sep = if current.is_empty() || current.ends_with(' ') {
                0.0
            } else {
                space_advance
            };
            if !current.trim().is_empty() && current_w + sep + word_w > max_width {
                out.push(std::mem::take(&mut current));
                current_w = 0.0;
            }
            if !current.is_empty() && !current.ends_with(' ') {
                current.push(' ');
                current_w += space_advance;
            }
            current.push_str(token);
            current_w += word_w;
        }
        if !current.is_empty() {
            out.push(current);
        }
    }
    out
}

fn is_connectable_cursive(ch: char) -> bool {
    matches!(ch, 'a'..='z' | 'ä' | 'ö' | 'ü' | 'ß')
}

fn append_brush_stroke_from_pts(
    pts: Vec<(f64, f64, f64)>,
    brush_style: &mut Style,
    out: &mut Vec<Stroke>,
) {
    let elements = pts
        .into_iter()
        .map(|(x, y, p)| Element::new(Vector2::new(x, y), p))
        .collect::<Vec<_>>();
    if let Some(penpath) = PenPath::try_from_elements(elements) {
        brush_style.advance_seed();
        let st = brush_style.clone();
        out.push(Stroke::BrushStroke(BrushStroke::from_penpath(penpath, st)));
    }
}

/// Converts plain `text` into organic handwritten [`Stroke::BrushStroke`] vector paths
/// adapting cleanly to `brush_style` (pen width, color, texture/smoothness) and optional `custom_font`.
pub fn generate_handwriting_strokes(
    text: &str,
    origin: Vector2,
    font_size: f64,
    max_width: f64,
    style_kind: HandwritingStyle,
    custom_font: Option<&CustomHandwritingFont>,
    mut brush_style: Style,
) -> Vec<Stroke> {
    let font_size = font_size.clamp(12.0, 140.0);
    let max_width = max_width.max(font_size * 4.0);
    let line_height = font_size * 1.48;

    let (slant, advance_scale, x_stretch, y_stretch, smooth_passes, jitter_amp) = match style_kind {
        HandwritingStyle::Cursive => (0.34, 0.84, 0.96, 1.12, 2, 0.015),
        HandwritingStyle::Print => (0.00, 1.08, 1.08, 0.98, 0, 0.003),
        HandwritingStyle::Fountain => (0.16, 0.96, 1.00, 1.04, 2, 0.010),
    };

    let lines = wrap_text_lines(text, font_size, max_width, advance_scale, custom_font);
    let mut result = Vec::new();
    let mut char_counter = 0u64;

    for (line_idx, line) in lines.iter().enumerate() {
        let base_y = origin[1] + line_idx as f64 * line_height;
        let mut cursor_x = origin[0];
        let mut prev_cursive_exit: Option<(f64, f64)> = None;

        for ch in line.chars() {
            char_counter += 1;
            if ch == ' ' || ch == '\t' {
                cursor_x += if ch == '\t' { 0.76 } else { 0.38 } * font_size * advance_scale;
                prev_cursive_exit = None;
                continue;
            }

            if let Some(custom) = custom_font.and_then(|f| f.glyphs.get(&ch)) {
                prev_cursive_exit = None;
                let y_jitter = hash_u64(char_counter * 17 + ch as u64) * font_size * 0.015;
                for stroke_pts in &custom.strokes {
                    if stroke_pts.len() < 2 {
                        continue;
                    }
                    let raw_xy: Vec<(f64, f64)> = stroke_pts
                        .iter()
                        .map(|p| (cursor_x + p[0] * font_size, base_y + p[1] * font_size + y_jitter))
                        .collect();
                    let smoothed = chaikin_smooth(raw_xy, 1);
                    let m = smoothed.len().max(1);
                    let with_p: Vec<(f64, f64, f64)> = smoothed
                        .into_iter()
                        .enumerate()
                        .map(|(idx, (x, y))| {
                            let src_idx = (idx * stroke_pts.len() / m).min(stroke_pts.len() - 1);
                            let p = stroke_pts[src_idx][2].clamp(0.18, 0.96);
                            (x, y, p)
                        })
                        .collect();
                    append_brush_stroke_from_pts(with_p, &mut brush_style, &mut result);
                }
                cursor_x += custom.advance * font_size;
                continue;
            }

            let glyph = glyph_for_char(ch);
            let wave_y = if style_kind == HandwritingStyle::Cursive {
                (cursor_x * 0.035).sin() * font_size * 0.025
            } else {
                0.0
            };
            let y_jitter = hash_u64(char_counter * 17 + ch as u64) * font_size * jitter_amp + wave_y;
            let scale_jitter = 1.0 + hash_u64(char_counter * 31 + ch as u64) * (jitter_amp * 2.0);
            let char_slant = slant + hash_u64(char_counter * 43 + ch as u64) * jitter_amp;

            let transform_pt = |nx: f64, ny: f64, seed_a: u64| -> (f64, f64) {
                let px_j = hash_u64(seed_a) * font_size * (jitter_amp * 0.7);
                let py_j = hash_u64(seed_a.wrapping_add(7)) * font_size * (jitter_amp * 0.7);
                let ny_stretched = (ny - 0.55) * y_stretch + 0.55;
                let sx = nx * font_size * x_stretch * scale_jitter
                    + (0.85 - ny_stretched) * font_size * char_slant;
                let sy = ny_stretched * font_size * scale_jitter;
                (cursor_x + sx + px_j, base_y + sy + y_jitter + py_j)
            };

            let mut entry_pt: Option<(f64, f64)> = None;
            let mut entry_raw_y: Option<f64> = None;
            let mut exit_pt: Option<(f64, f64)> = None;
            let stroke_count = glyph.strokes.len();

            for (s_idx, poly) in glyph.strokes.iter().enumerate() {
                if poly.len() < 2 {
                    continue;
                }
                let mut raw_pts: Vec<(f64, f64)> = poly
                    .iter()
                    .enumerate()
                    .map(|(p_idx, &(nx, ny))| {
                        let seed = char_counter * 101 + (s_idx as u64) * 19 + p_idx as u64;
                        transform_pt(nx, ny, seed)
                    })
                    .collect();

                // Fountain style adds a subtle calligraphic entry flourish on uppercase strokes
                if style_kind == HandwritingStyle::Fountain
                    && s_idx == 0
                    && ch.is_uppercase()
                    && let Some(&(x0, y0)) = raw_pts.first()
                {
                    raw_pts.insert(0, (x0 - font_size * 0.08, y0 + font_size * 0.04));
                }

                if s_idx == 0 {
                    entry_pt = raw_pts.first().copied();
                    entry_raw_y = poly.first().map(|p| p.1);
                }
                if (s_idx + 1 == stroke_count && is_connectable_cursive(ch))
                    || (s_idx == 0 && exit_pt.is_none())
                {
                    if let Some(&(ex, ey)) = raw_pts.last() {
                        if ey >= base_y + font_size * 0.55 {
                            exit_pt = Some((ex, ey));
                        }
                    }
                }

                let smoothed = chaikin_smooth(raw_pts, smooth_passes);
                let n = smoothed.len();
                let mut pts_with_p = Vec::with_capacity(n);
                for (i, &(x, y)) in smoothed.iter().enumerate() {
                    let dy = if i + 1 < n {
                        smoothed[i + 1].1 - y
                    } else if i > 0 {
                        y - smoothed[i - 1].1
                    } else {
                        0.0
                    };
                    let dx = if i + 1 < n {
                        smoothed[i + 1].0 - x
                    } else if i > 0 {
                        x - smoothed[i - 1].0
                    } else {
                        0.0
                    };
                    let seg_len = dx.hypot(dy).max(0.001);
                    let down_factor = (dy / seg_len).clamp(-1.0, 1.0);
                    let end_taper = if i == 0 || i + 1 == n { 0.80 } else { 1.0 };
                    let pressure = match style_kind {
                        HandwritingStyle::Fountain => {
                            // Dramatic thick-downstroke / hairline-upstroke calligraphy contrast
                            (0.55 + down_factor * 0.42).clamp(0.16, 0.98)
                        }
                        HandwritingStyle::Cursive => {
                            ((0.50 + down_factor * 0.14) * end_taper).clamp(0.24, 0.78)
                        }
                        HandwritingStyle::Print => 0.56,
                    };
                    pts_with_p.push((x, y, pressure));
                }

                append_brush_stroke_from_pts(pts_with_p, &mut brush_style, &mut result);
            }

            // Connect consecutive lowercase letters in Cursive mode with a flowing ligature stroke
            // (skip tall ascender-top entries so letters like b/f/h/k/l/t don't get diagonal slashes)
            if style_kind == HandwritingStyle::Cursive
                && is_connectable_cursive(ch)
                && entry_raw_y.is_some_and(|ny| ny >= 0.25)
                && let (Some((px, py)), Some((nx, ny))) = (prev_cursive_exit, entry_pt)
            {
                let dist = (nx - px).hypot(ny - py);
                if dist > 0.5 && dist < font_size * 1.4 {
                    let mid_x = (px + nx) * 0.5;
                    let mid_y = (py + ny) * 0.5 + font_size * 0.05;
                    append_brush_stroke_from_pts(
                        vec![
                            (px, py, 0.34),
                            (mid_x, mid_y, 0.30),
                            (nx, ny, 0.36),
                        ],
                        &mut brush_style,
                        &mut result,
                    );
                }
            }

            prev_cursive_exit = if style_kind == HandwritingStyle::Cursive && is_connectable_cursive(ch)
            {
                exit_pt
            } else {
                None
            };
            cursor_x += glyph.advance * font_size * advance_scale;
        }
    }

    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use rnote_compose::shapes::Shapeable;

    fn stroke_pressure_spread(strokes: &[Stroke]) -> (f64, f64) {
        let mut min_p = f64::INFINITY;
        let mut max_p = f64::NEG_INFINITY;
        for s in strokes {
            if let Stroke::BrushStroke(bs) = s {
                min_p = min_p.min(bs.path.start.pressure);
                max_p = max_p.max(bs.path.start.pressure);
                for seg in &bs.path.segments {
                    let el = seg.end();
                    min_p = min_p.min(el.pressure);
                    max_p = max_p.max(el.pressure);
                }
            }
        }
        (min_p, max_p)
    }

    #[test]
    fn generates_distinct_brushstrokes_across_all_three_styles() {
        let sample = "Hallo ÄÖÜß!\n123 + x = 5";
        let cursive = generate_handwriting_strokes(
            sample,
            Vector2::new(50.0, 80.0),
            32.0,
            600.0,
            HandwritingStyle::Cursive,
            None,
            Style::default(),
        );
        let print = generate_handwriting_strokes(
            sample,
            Vector2::new(50.0, 80.0),
            32.0,
            600.0,
            HandwritingStyle::Print,
            None,
            Style::default(),
        );
        let fountain = generate_handwriting_strokes(
            sample,
            Vector2::new(50.0, 80.0),
            32.0,
            600.0,
            HandwritingStyle::Fountain,
            None,
            Style::default(),
        );

        assert!(!cursive.is_empty() && !print.is_empty() && !fountain.is_empty());
        // Cursive adds connecting strokes between lowercase letters
        assert!(cursive.len() > print.len());

        // Fountain has strong calligraphic pressure range; Print stays steady at 0.56
        let (p_min, p_max) = stroke_pressure_spread(&print);
        let (f_min, f_max) = stroke_pressure_spread(&fountain);
        assert!((p_max - p_min) < 0.05);
        assert!((f_max - f_min) > 0.5);

        for s in cursive.iter().chain(print.iter()).chain(fountain.iter()) {
            let b = s.bounds();
            assert!(b.mins[0].is_finite() && b.mins[1].is_finite());
        }
    }

    #[test]
    fn custom_font_roundtrips_and_falls_back_for_missing_chars() {
        let mut font = CustomHandwritingFont {
            name: "Meine".to_string(),
            glyphs: BTreeMap::new(),
        };
        font.glyphs.insert(
            'A',
            CustomGlyph {
                advance: 0.7,
                strokes: vec![vec![[0.1, 0.85, 0.5], [0.35, 0.05, 0.6], [0.6, 0.85, 0.5]]],
            },
        );
        let json = serde_json::to_string(&font).expect("serialize custom font");
        let loaded: CustomHandwritingFont = serde_json::from_str(&json).expect("deserialize");
        assert_eq!(loaded.name, "Meine");
        assert!(loaded.glyphs.contains_key(&'A'));

        let strokes = generate_handwriting_strokes(
            "Ab",
            Vector2::ZERO,
            32.0,
            300.0,
            HandwritingStyle::Print,
            Some(&loaded),
            Style::default(),
        );
        assert!(strokes.len() >= 3);
    }
}
