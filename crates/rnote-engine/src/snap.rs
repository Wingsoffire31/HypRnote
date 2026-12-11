// Imports
use crate::StrokeStore;
use crate::store::StrokeKey;
use crate::strokes::Stroke;
use p2d::bounding_volume::{Aabb, BoundingVolume};
use p2d::math::Vector2;
use rnote_compose::shapes::Shape;
use std::collections::HashSet;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum SnapCorner {
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}

impl SnapCorner {
    /// Determine the corner for the position to snap to depending on to which corner of the bounds it is closest to.
    pub fn determine_from_bounds(bounds: Aabb, pos: Vector2) -> Self {
        let dist_left = (pos[0] - bounds.mins[0]).abs();
        let dist_right = (pos[0] - bounds.maxs[0]).abs();
        let dist_top = (pos[1] - bounds.mins[1]).abs();
        let dist_bottom = (pos[1] - bounds.maxs[1]).abs();

        let snap_left = dist_left < dist_right;
        let snap_top = dist_top < dist_bottom;

        match (snap_left, snap_top) {
            (true, true) => Self::TopLeft,
            (true, false) => Self::BottomLeft,
            (false, true) => Self::TopRight,
            (false, false) => Self::BottomRight,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SnapTargetKind {
    Endpoint,
    Corner,
    Midpoint,
    Center,
}

#[derive(Debug, Clone, Copy)]
pub struct SnapTarget {
    pub pos: Vector2,
    pub kind: SnapTargetKind,
}

fn collect_stroke_snap_targets(stroke: &Stroke, out: &mut Vec<SnapTarget>) {
    match stroke {
        Stroke::ShapeStroke(ss) => match &ss.shape {
            Shape::Line(line) => {
                out.push(SnapTarget {
                    pos: line.start,
                    kind: SnapTargetKind::Endpoint,
                });
                out.push(SnapTarget {
                    pos: line.end,
                    kind: SnapTargetKind::Endpoint,
                });
                out.push(SnapTarget {
                    pos: (line.start + line.end) * 0.5,
                    kind: SnapTargetKind::Midpoint,
                });
            }
            Shape::Arrow(arrow) => {
                out.push(SnapTarget {
                    pos: arrow.start,
                    kind: SnapTargetKind::Endpoint,
                });
                out.push(SnapTarget {
                    pos: arrow.tip,
                    kind: SnapTargetKind::Endpoint,
                });
                out.push(SnapTarget {
                    pos: (arrow.start + arrow.tip) * 0.5,
                    kind: SnapTargetKind::Midpoint,
                });
            }
            Shape::Rectangle(rect) => {
                let he = rect.cuboid.half_extents;
                let corners = [
                    Vector2::new(-he.x, -he.y),
                    Vector2::new(he.x, -he.y),
                    Vector2::new(he.x, he.y),
                    Vector2::new(-he.x, he.y),
                ];
                for local in corners {
                    out.push(SnapTarget {
                        pos: rect.affine.transform_point2(local),
                        kind: SnapTargetKind::Corner,
                    });
                }
                out.push(SnapTarget {
                    pos: rect.affine.translation,
                    kind: SnapTargetKind::Center,
                });
            }
            Shape::Ellipse(ellipse) => {
                out.push(SnapTarget {
                    pos: ellipse.affine.translation,
                    kind: SnapTargetKind::Center,
                });
                let r = ellipse.radii;
                for local in [
                    Vector2::new(r.x, 0.0),
                    Vector2::new(-r.x, 0.0),
                    Vector2::new(0.0, r.y),
                    Vector2::new(0.0, -r.y),
                ] {
                    out.push(SnapTarget {
                        pos: ellipse.affine.transform_point2(local),
                        kind: SnapTargetKind::Endpoint,
                    });
                }
            }
            Shape::Polygon(poly) => {
                out.push(SnapTarget {
                    pos: poly.start,
                    kind: SnapTargetKind::Corner,
                });
                for &pt in &poly.path {
                    out.push(SnapTarget {
                        pos: pt,
                        kind: SnapTargetKind::Corner,
                    });
                }
            }
            Shape::Polyline(poly) => {
                out.push(SnapTarget {
                    pos: poly.start,
                    kind: SnapTargetKind::Endpoint,
                });
                if let Some(&last) = poly.path.last() {
                    out.push(SnapTarget {
                        pos: last,
                        kind: SnapTargetKind::Endpoint,
                    });
                }
            }
            Shape::QuadraticBezier(qb) => {
                out.push(SnapTarget {
                    pos: qb.start,
                    kind: SnapTargetKind::Endpoint,
                });
                out.push(SnapTarget {
                    pos: qb.end,
                    kind: SnapTargetKind::Endpoint,
                });
            }
            Shape::CubicBezier(cb) => {
                out.push(SnapTarget {
                    pos: cb.start,
                    kind: SnapTargetKind::Endpoint,
                });
                out.push(SnapTarget {
                    pos: cb.end,
                    kind: SnapTargetKind::Endpoint,
                });
            }
        },
        Stroke::BrushStroke(bs) => {
            out.push(SnapTarget {
                pos: bs.path.start.pos,
                kind: SnapTargetKind::Endpoint,
            });
            if let Some(last_seg) = bs.path.segments.last() {
                out.push(SnapTarget {
                    pos: last_seg.end().pos,
                    kind: SnapTargetKind::Endpoint,
                });
            }
        }
        _ => {}
    }
}

/// Finds the closest snap point on existing strokes within `radius` (in document units).
pub fn find_snap_point(
    store: &StrokeStore,
    exclude_key: Option<StrokeKey>,
    query: Vector2,
    radius: f64,
) -> Option<SnapTarget> {
    let search_bounds = Aabb::from_half_extents(query, Vector2::splat(radius));
    let keys = store.stroke_keys_as_rendered_intersecting_bounds(search_bounds);
    let mut candidates = Vec::new();
    let mut best: Option<(f64, SnapTarget)> = None;

    for key in keys {
        if exclude_key == Some(key) {
            continue;
        }
        let Some(stroke) = store.get_stroke_ref(key) else {
            continue;
        };
        candidates.clear();
        collect_stroke_snap_targets(stroke, &mut candidates);

        for target in &candidates {
            let dist = (target.pos - query).length();
            if dist <= radius && best.as_ref().is_none_or(|(best_d, _)| dist < *best_d) {
                best = Some((dist, *target));
            }
        }
    }

    best.map(|(_, target)| target)
}

/// Snaps a newly fitted shape's endpoints to nearby existing stroke points when within `radius`.
/// Returns the adjusted shape and an optional snap indicator position.
pub fn snap_shape_to_store(
    store: &StrokeStore,
    exclude_key: Option<StrokeKey>,
    mut shape: Shape,
    radius: f64,
) -> (Shape, Option<Vector2>) {
    let mut indicator = None;
    match &mut shape {
        Shape::Line(line) => {
            if let Some(target) = find_snap_point(store, exclude_key, line.start, radius) {
                line.start = target.pos;
                indicator = Some(target.pos);
            }
            if let Some(target) = find_snap_point(store, exclude_key, line.end, radius)
                && (target.pos - line.start).length() > 1e-3
            {
                line.end = target.pos;
                indicator = Some(target.pos);
            }
        }
        Shape::Arrow(arrow) => {
            if let Some(target) = find_snap_point(store, exclude_key, arrow.start, radius) {
                arrow.start = target.pos;
                indicator = Some(target.pos);
            }
            if let Some(target) = find_snap_point(store, exclude_key, arrow.tip, radius)
                && (target.pos - arrow.start).length() > 1e-3
            {
                arrow.tip = target.pos;
                indicator = Some(target.pos);
            }
        }
        _ => {}
    }
    (shape, indicator)
}

/// Visual alignment guide line segment rendered in document space while translating a selection.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AlignmentGuide {
    pub start: Vector2,
    pub end: Vector2,
}

/// Snaps `moving_bounds` horizontally/vertically against centers and edges of nearby non-excluded
/// shapes, images, and text blocks, returning `(snap_delta, visual_guides)`.
pub fn snap_translation_to_store(
    store: &StrokeStore,
    excluded: &[StrokeKey],
    moving_bounds: Aabb,
    viewport: Aabb,
    threshold: f64,
) -> (Vector2, Vec<AlignmentGuide>) {
    use rnote_compose::shapes::Shapeable;

    if threshold <= 0.0 || !threshold.is_finite() {
        return (Vector2::ZERO, Vec::new());
    }

    let mov_xs = [
        moving_bounds.mins[0],
        moving_bounds.center()[0],
        moving_bounds.maxs[0],
    ];
    let mov_ys = [
        moving_bounds.mins[1],
        moving_bounds.center()[1],
        moving_bounds.maxs[1],
    ];

    let excluded_set: HashSet<StrokeKey> = excluded.iter().copied().collect();
    let search_bounds = viewport.merged(&moving_bounds).loosened(200.0);

    // (abs_dist, delta, target_coord, other_bounds)
    let mut best_x: Option<(f64, f64, f64, Aabb)> = None;
    let mut best_y: Option<(f64, f64, f64, Aabb)> = None;

    for key in store.stroke_keys_as_rendered_intersecting_bounds(search_bounds) {
        if excluded_set.contains(&key) {
            continue;
        }
        let Some(stroke) = store.get_stroke_ref(key) else {
            continue;
        };
        if !matches!(
            stroke,
            Stroke::ShapeStroke(_)
                | Stroke::BitmapImage(_)
                | Stroke::VectorImage(_)
                | Stroke::TextStroke(_)
        ) {
            continue;
        }
        let tb = stroke.bounds();
        let tgt_xs = [tb.mins[0], tb.center()[0], tb.maxs[0]];
        let tgt_ys = [tb.mins[1], tb.center()[1], tb.maxs[1]];

        for &mx in &mov_xs {
            for &tx in &tgt_xs {
                let delta = tx - mx;
                let dist = delta.abs();
                if dist <= threshold && best_x.as_ref().is_none_or(|b| dist < b.0) {
                    best_x = Some((dist, delta, tx, tb));
                }
            }
        }
        for &my in &mov_ys {
            for &ty in &tgt_ys {
                let delta = ty - my;
                let dist = delta.abs();
                if dist <= threshold && best_y.as_ref().is_none_or(|b| dist < b.0) {
                    best_y = Some((dist, delta, ty, tb));
                }
            }
        }
    }

    let dx = best_x.as_ref().map(|b| b.1).unwrap_or(0.0);
    let dy = best_y.as_ref().map(|b| b.1).unwrap_or(0.0);
    let snap_delta = Vector2::new(dx, dy);
    let snapped_bounds = Aabb::new(
        moving_bounds.mins + snap_delta,
        moving_bounds.maxs + snap_delta,
    );

    let mut guides = Vec::new();
    const GUIDE_PAD: f64 = 24.0;
    if let Some((_, _, x_line, tb)) = best_x {
        let min_y = snapped_bounds.mins[1].min(tb.mins[1]) - GUIDE_PAD;
        let max_y = snapped_bounds.maxs[1].max(tb.maxs[1]) + GUIDE_PAD;
        guides.push(AlignmentGuide {
            start: Vector2::new(x_line, min_y),
            end: Vector2::new(x_line, max_y),
        });
    }
    if let Some((_, _, y_line, tb)) = best_y {
        let min_x = snapped_bounds.mins[0].min(tb.mins[0]) - GUIDE_PAD;
        let max_x = snapped_bounds.maxs[0].max(tb.maxs[0]) + GUIDE_PAD;
        guides.push(AlignmentGuide {
            start: Vector2::new(min_x, y_line),
            end: Vector2::new(max_x, y_line),
        });
    }

    (snap_delta, guides)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::strokes::ShapeStroke;
    use rnote_compose::Style;
    use rnote_compose::shapes::Line;

    #[test]
    fn snaps_line_to_existing_endpoint() {
        let mut store = StrokeStore::default();
        let existing = ShapeStroke::new(
            Shape::Line(Line {
                start: Vector2::new(100.0, 100.0),
                end: Vector2::new(300.0, 100.0),
            }),
            Style::default(),
        );
        store.insert_stroke(Stroke::ShapeStroke(existing), None);

        let new_line = Shape::Line(Line {
            start: Vector2::new(306.0, 104.0),
            end: Vector2::new(300.0, 260.0),
        });
        let (snapped, indicator) = snap_shape_to_store(&store, None, new_line, 16.0);
        assert!(indicator.is_some());
        let Shape::Line(line) = snapped else {
            panic!("expected line");
        };
        assert!((line.start - Vector2::new(300.0, 100.0)).length() < 1e-6);
    }

    #[test]
    fn snap_shape_does_not_collapse_line_to_zero_length() {
        let mut store = StrokeStore::default();
        let existing = ShapeStroke::new(
            Shape::Line(Line {
                start: Vector2::new(100.0, 100.0),
                end: Vector2::new(200.0, 100.0),
            }),
            Style::default(),
        );
        store.insert_stroke(Stroke::ShapeStroke(existing), None);

        let short_line = Shape::Line(Line {
            start: Vector2::new(102.0, 102.0),
            end: Vector2::new(112.0, 102.0),
        });
        let (snapped, _) = snap_shape_to_store(&store, None, short_line, 20.0);
        let Shape::Line(line) = snapped else {
            panic!("expected line");
        };
        assert!((line.end - line.start).length() > 1e-3);
    }

    #[test]
    fn snaps_translation_to_center_and_emits_alignment_guide() {
        use rnote_compose::shapes::Rectangle;
        use rnote_compose::shapes::Shapeable;

        let mut store = StrokeStore::default();
        let target = ShapeStroke::new(
            Shape::Rectangle(Rectangle::from_half_extents(
                Vector2::new(200.0, 100.0),
                Vector2::new(40.0, 20.0),
            )),
            Style::default(),
        );
        let k_target = store.insert_stroke(Stroke::ShapeStroke(target), None);
        store.update_geometry_for_stroke(k_target);

        let moving = ShapeStroke::new(
            Shape::Rectangle(Rectangle::from_half_extents(
                Vector2::new(205.0, 300.0),
                Vector2::new(30.0, 20.0),
            )),
            Style::default(),
        );
        let moving_bounds = moving.bounds();
        let k_moving = store.insert_stroke(Stroke::ShapeStroke(moving), None);
        store.update_geometry_for_stroke(k_moving);

        let viewport = Aabb::new(Vector2::new(0.0, 0.0), Vector2::new(800.0, 800.0));
        let (delta, guides) =
            snap_translation_to_store(&store, &[k_moving], moving_bounds, viewport, 10.0);
        assert!((delta.x + 5.0).abs() < 1e-6);
        assert!(delta.y.abs() < 1e-6);
        assert_eq!(guides.len(), 1);
        assert!((guides[0].start.x - 200.0).abs() < 1e-6);
        assert!((guides[0].end.x - 200.0).abs() < 1e-6);
    }
}
