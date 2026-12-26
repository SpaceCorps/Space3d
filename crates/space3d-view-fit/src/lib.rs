//! Where a camera has to stand so that points are in its view: [`fit`], as near as they allow, and
//! whether they are when it stands somewhere: [`sees`].
//!
//! ```
//! use glam::{Quat, Vec3};
//! use space3d_view_fit::{Lens, fit, sees};
//!
//! // Two points at the height of the eyes, seen with a right angle from side to side.
//! let lens = Lens::Perspective { across: 1.0, up: 0.5 };
//! let view = fit([Vec3::new(-2.0, 0.0, 0.0), Vec3::new(2.0, 0.0, 0.0)], Quat::IDENTITY, lens, 0.0).unwrap();
//! assert_eq!((view.target, view.distance), (Vec3::ZERO, 2.0));
//! assert!(sees([Vec3::X], &view, Quat::IDENTITY, lens, 0.0));
//! assert!(!sees([Vec3::Y * 2.0], &view, Quat::IDENTITY, lens, 0.0));
//! ```
#![warn(missing_docs)]

use glam::{Quat, Vec3};

/// What a camera sees.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Lens {
    /// Tangents of half the angle from side to side, and from the bottom to the top.
    Perspective {
        /// To each side.
        across: f32,
        /// Up and down.
        up: f32,
    },
    /// Everything as large as it is, however far away; `aspect` is the width by the height.
    Flat {
        /// Width by height.
        aspect: f32,
    },
}

/// Where to look.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Fit {
    /// The point to look at: in the middle of the view, about as far away as the points.
    pub target: Vec3,
    /// How far from it the camera stands.
    pub distance: f32,
    /// How much a [`Lens::Flat`] camera has to see from the bottom to the top.
    pub height: f32,
}

/// How much nearer than the depth of all the points a camera may be to the nearest: with a very wide
/// view it would stand right on it.
const LEAST_ROOM: f32 = 0.1;

/// Where a camera turned by `rotation` (it looks along its -Z) stands to have all `points` in its
/// view, leaving `margin` (0 to 1) of the view empty around them. Points that are not finite are
/// passed over; `None` when nothing is left.
pub fn fit(points: impl IntoIterator<Item = Vec3>, rotation: Quat, lens: Lens, margin: f32) -> Option<Fit> {
    let back = rotation.inverse();
    let room = 1.0 - margin.clamp(0.0, 0.95);
    let (across, up) = match lens {
        Lens::Perspective { across, up } => (across, up),
        Lens::Flat { .. } => (0.0, 0.0),
    };
    let (across, up) = ((across * room).clamp(0.0, 1e3), (up * room).clamp(0.0, 1e3));
    // For every side of the view, how far out the outermost point is, seen from the camera's
    // direction. The camera is where the sides of its view touch those points.
    let mut out = [f32::NEG_INFINITY; 4];
    let (mut near, mut far) = (f32::NEG_INFINITY, f32::INFINITY);
    for point in points {
        let p = back * point;
        if !p.is_finite() {
            continue;
        }
        let sides = [p.x + across * p.z, -p.x + across * p.z, p.y + up * p.z, -p.y + up * p.z];
        for (out, side) in out.iter_mut().zip(sides) {
            *out = out.max(side);
        }
        near = near.max(p.z);
        far = far.min(p.z);
    }
    let [right, left, top, bottom] = out;
    let (x, y) = ((right - left) * 0.5, (top - bottom) * 0.5);
    let middle = (near + far) * 0.5;
    let (z, height) = match lens {
        Lens::Perspective { .. } => {
            let side = (right + left) * 0.5 / across.max(1e-3);
            let upright = (top + bottom) * 0.5 / up.max(1e-3);
            let least = near + (near - far) * LEAST_ROOM;
            (side.max(upright).max(least), 0.0)
        }
        Lens::Flat { aspect } => {
            let height = (top + bottom).max((right + left) / aspect.max(1e-3)) / room;
            (near + (near - far).max(1.0), height)
        }
    };
    let found = Fit {
        target: rotation * Vec3::new(x, y, middle),
        distance: z - middle,
        height,
    };
    (found.target.is_finite() && found.distance.is_finite() && found.height.is_finite()).then_some(found)
}

/// Whether all `points` are in the view of a camera that stands as `view` says, turned by `rotation`,
/// and leave `margin` (0 to 1) of it empty around them.
pub fn sees(points: impl IntoIterator<Item = Vec3>, view: &Fit, rotation: Quat, lens: Lens, margin: f32) -> bool {
    let back = rotation.inverse();
    let eye = view.target + rotation * Vec3::Z * view.distance;
    let room = 1.0 - margin.clamp(0.0, 1.0);
    points.into_iter().all(|point| {
        let p = back * (point - eye);
        let (across, up) = match lens {
            Lens::Perspective { across, up } => (across * -p.z, up * -p.z),
            Lens::Flat { aspect } => (view.height * 0.5 * aspect, view.height * 0.5),
        };
        p.z < 0.0 && p.x.abs() <= across * room && p.y.abs() <= up * room
    })
}
