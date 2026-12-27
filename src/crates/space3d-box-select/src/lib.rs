//! What a rectangle drawn on the screen selects ([`Marquee::takes`]).
#![warn(missing_docs)]

use space3d_core::glam::Vec2;

/// A rectangle drawn on the screen, from where the pointer went down to where it is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Marquee {
    min: Vec2,
    max: Vec2,
}

impl Marquee {
    /// The rectangle between two corners.
    pub fn new(a: Vec2, b: Vec2) -> Self {
        Self {
            min: a.min(b),
            max: a.max(b),
        }
    }

    /// Its smallest corner.
    pub fn min(&self) -> Vec2 {
        self.min
    }

    /// Its largest corner.
    pub fn max(&self) -> Vec2 {
        self.max
    }

    /// Whether a point is inside.
    pub fn contains(&self, point: Vec2) -> bool {
        point.cmpge(self.min).all() && point.cmple(self.max).all()
    }

    /// Whether it selects a thing that covers the screen between these points (their convex hull):
    /// any part of it is enough. Not when the rectangle lies wholly inside the thing: that is the
    /// floor or the wall behind what the person draws around.
    pub fn takes(&self, points: &[Vec2]) -> bool {
        let outline = hull(points);
        if outline.iter().any(|&point| self.contains(point)) {
            return true;
        }
        let edges = || outline.iter().zip(outline.iter().cycle().skip(1));
        edges().any(|(&a, &b)| self.meets(a, b))
    }

    /// Whether a line goes through it.
    fn meets(&self, a: Vec2, b: Vec2) -> bool {
        let (mut from, mut to) = (0.0f32, 1.0f32);
        for i in 0..2 {
            let (start, step) = (a[i], b[i] - a[i]);
            if step.abs() < 1e-9 {
                if start < self.min[i] || start > self.max[i] {
                    return false;
                }
                continue;
            }
            let (one, other) = ((self.min[i] - start) / step, (self.max[i] - start) / step);
            from = from.max(one.min(other));
            to = to.min(one.max(other));
        }
        from <= to
    }
}

/// The corners of the smallest convex shape around `points`, in order. Points that do not exist are
/// passed over.
fn hull(points: &[Vec2]) -> Vec<Vec2> {
    let mut points: Vec<Vec2> = points.iter().copied().filter(|p| p.is_finite()).collect();
    points.sort_by(|a, b| a.x.total_cmp(&b.x).then(a.y.total_cmp(&b.y)));
    points.dedup();
    if points.len() < 3 {
        return points;
    }
    let half = |points: &mut dyn Iterator<Item = Vec2>| {
        let mut side: Vec<Vec2> = Vec::new();
        for point in points {
            while let [.., a, b] = side[..]
                && (b - a).perp_dot(point - a) <= 0.0
            {
                side.pop();
            }
            side.push(point);
        }
        // (Its last corner is the first one of the other half.)
        side.pop();
        side
    };
    let mut outline = half(&mut points.iter().copied());
    outline.extend(half(&mut points.iter().rev().copied()));
    outline
}
