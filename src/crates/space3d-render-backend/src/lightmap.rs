//! Offline one-bounce diffuse lightmaps for planar UV charts.
//! Use from a build tool or a compute task, never on the render thread.

use glam::Vec3;
use space3d_core::ImageData;
use std::f32::consts::PI;

/// A rectangular world-space surface. U and V are the full edges, not unit vectors.
/// The normal is U cross V. Both sides block light, only the front side radiates.
#[derive(Clone, Copy, Debug)]
pub struct Patch {
    /// Position at UV (0, 0).
    pub origin: Vec3,
    /// Vector from the origin to UV (1, 0).
    pub u: Vec3,
    /// Vector from the origin to UV (0, 1).
    pub v: Vec3,
    /// Linear outgoing diffuse radiance from direct lighting: albedo times
    /// incident irradiance divided by pi. Set to zero for a blocker.
    pub radiance: Vec3,
}

impl Patch {
    fn point(&self, u: f32, v: f32) -> Vec3 {
        self.origin + self.u * u + self.v * v
    }

    fn blocks(&self, start: Vec3, ray: Vec3) -> bool {
        let n = self.u.cross(self.v);
        let denom = n.dot(ray);
        if denom == 0.0 {
            return false;
        }
        let t = n.dot(self.origin - start) / denom;
        if !(0.00001..0.99999).contains(&t) {
            return false;
        }
        let p = start + t * ray - self.origin;
        [self.u, self.v]
            .into_iter()
            .all(|edge| (0.0..=edge.length_squared()).contains(&p.dot(edge)))
    }

    fn valid(&self) -> bool {
        self.origin.is_finite()
            && self.radiance.is_finite()
            && self.radiance.min_element() >= 0.0
            && self
                .u
                .try_normalize()
                .zip(self.v.try_normalize())
                .is_some_and(|(u, v)| u.dot(v).abs() < 1e-5)
    }
}

/// Bake diffuse irradiance divided by pi onto one rectangular chart. Supply the
/// other patches as sources and occluders. Each source is integrated on a
/// stratified grid of side 1..=64. Cost is quadratic in patch count. For small
/// scenes, use 8 or 16. Returns an sRGB texture, clamped to unit radiance.
/// Invalid geometry, sample counts or dimensions outside 1..=4096 return None.
pub fn bake(receiver: Patch, scene: &[Patch], size: [u32; 2], samples: u32) -> Option<ImageData> {
    if !receiver.valid()
        || !scene.iter().all(Patch::valid)
        || !size.iter().all(|s| (1..=4096).contains(s))
        || !(1..=64).contains(&samples)
    {
        return None;
    }
    let [width, height] = size;
    let mut image = ImageData::new(width, height);
    let normal = receiver.u.cross(receiver.v).normalize();
    let center = |i: u32, n: u32| (i as f32 + 0.5) / n as f32;
    for y in 0..height {
        for x in 0..width {
            let start = receiver.point(center(x, width), center(y, height));
            let mut light = Vec3::ZERO;
            for (index, source) in scene.iter().enumerate() {
                if source.radiance == Vec3::ZERO {
                    continue;
                }
                let area = source.u.cross(source.v) / (samples * samples) as f32;
                for j in 0..samples {
                    for i in 0..samples {
                        let ray = source.point(center(i, samples), center(j, samples)) - start;
                        let cosines = normal.dot(ray).max(0.0) * (-area.dot(ray)).max(0.0);
                        if cosines <= 0.0
                            || scene
                                .iter()
                                .enumerate()
                                .any(|(k, p)| k != index && p.blocks(start, ray))
                        {
                            continue;
                        }
                        // Both cosines above include one power of distance.
                        let d2 = ray.length_squared();
                        light += source.radiance * (cosines / (PI * d2 * d2));
                    }
                }
            }
            let [r, g, b] = light
                .to_array()
                .map(|x| (255.0 * crate::linear_to_srgb(x.clamp(0.0, 1.0))).round() as u8);
            image.set(x, y, [r, g, b, 255]);
        }
    }
    Some(image)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn coloured_bounce_is_directional_and_occluded() {
        let floor = Patch {
            origin: Vec3::ZERO,
            u: Vec3::X,
            v: Vec3::Y,
            radiance: Vec3::ZERO,
        };
        let red = Patch {
            origin: Vec3::Z,
            u: Vec3::Y,
            v: Vec3::X,
            radiance: Vec3::X,
        };
        let blocker = Patch {
            origin: Vec3::Z * 0.5,
            ..floor
        };
        let bake_one = |patches: &[Patch]| bake(floor, patches, [1, 1], 16).unwrap().get(0, 0);
        // Parallel unit square one unit away subtends a cosine-weighted fraction of ~0.2395.
        let [r, g, b, _] = bake_one(&[red]);
        assert!((133..=136).contains(&r));
        assert_eq!([g, b], [0, 0]);
        assert_eq!(bake_one(&[red, blocker]), [0, 0, 0, 255]);
        assert_eq!(
            bake_one(&[Patch {
                u: Vec3::X,
                v: Vec3::Y,
                ..red
            }]),
            [0, 0, 0, 255]
        );
        assert!(bake(floor, &[red], [0, 2], 1).is_none());
        assert!(bake(floor, &[red], [2, 2], 0).is_none());
    }
}
