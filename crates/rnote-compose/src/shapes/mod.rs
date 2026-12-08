// Modules
/// Arrow
pub mod arrow;
/// Cubic-bezier curve
pub mod cubbez;
/// Ellipse
pub mod ellipse;
/// Fitting hand-drawn strokes to clean shapes
pub mod fitting;
/// Line
pub mod line;
/// Polygon
pub mod polygon;
/// Polyline
pub mod polyline;
/// Polyline
pub mod quadbez;
/// Rectangle
pub mod rectangle;
/// Shape
pub mod shape;
/// Shapeable
pub mod shapeable;

// Re-exports
pub use arrow::Arrow;
pub use cubbez::CubicBezier;
pub use ellipse::Ellipse;
pub use line::Line;
pub use polygon::Polygon;
pub use polyline::Polyline;
pub use quadbez::QuadraticBezier;
pub use rectangle::Rectangle;
pub use shape::Shape;
pub use shapeable::Shapeable;

/// Calculate the number hitbox elems for the given length ( e.g. length of a line, curve, etc.).
fn hitbox_elems_for_shape_len(len: f64) -> i32 {
    const MAX_HITBOX_DIAGONAL: f64 = 15.0;
    const MAX_HITBOX_ELEMS: f64 = 512.0;

    if !len.is_finite() || len <= 0.0 {
        return 1;
    }

    (len / MAX_HITBOX_DIAGONAL)
        .ceil()
        .clamp(1.0, MAX_HITBOX_ELEMS) as i32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hitbox_elems_for_shape_len_is_bounded() {
        assert_eq!(hitbox_elems_for_shape_len(f64::NAN), 1);
        assert_eq!(hitbox_elems_for_shape_len(f64::INFINITY), 1);
        assert_eq!(hitbox_elems_for_shape_len(-10.0), 1);
        assert_eq!(hitbox_elems_for_shape_len(1e12), 512);
    }
}
