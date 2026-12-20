//! Exact 2×2 RGBA8 box filter. Round only once, after all four samples.
use space3d_core::ImageData;

/// Halve each dimension, discarding any unmatched last column or row.
/// Averages each stored channel independently, including alpha. For straight-alpha
/// artwork with transparency, use [super::resize] with bilinear filtering instead.
pub fn half_rgba(img: &ImageData) -> ImageData {
    let mut out = ImageData::new(img.width / 2, img.height / 2);
    if out.width == 0 || out.height == 0 {
        return out;
    }
    let stride = img.width as usize * 4;
    for (y, dst) in out.pixels.chunks_exact_mut(out.width as usize * 4).enumerate() {
        let start = 2 * y * stride;
        let (a, b) = img.pixels[start..start + 2 * stride].split_at(stride);
        row(a, b, dst);
    }
    out
}

pub(super) fn row(a: &[u8], b: &[u8], dst: &mut [u8]) {
    #[cfg(target_arch = "x86_64")]
    if dst.len() >= 16 && std::is_x86_feature_detected!("avx2") {
        // SAFETY: the OS and CPU support AVX2. All loads and stores use full chunks.
        return unsafe { avx2(a, b, dst) };
    }
    #[cfg(target_arch = "aarch64")]
    if dst.len() >= 16 && std::arch::is_aarch64_feature_detected!("neon") {
        // SAFETY: NEON is present. The kernel only accesses complete blocks.
        return unsafe { neon(a, b, dst) };
    }
    portable(a, b, dst);
}

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon")]
unsafe fn neon(a: &[u8], b: &[u8], dst: &mut [u8]) {
    use std::arch::aarch64::*;
    let (blocks, tail) = dst.as_chunks_mut::<16>();
    let n = blocks.len() * 32;
    for ((a, b), out) in a.as_chunks::<32>().0.iter().zip(b.as_chunks::<32>().0).zip(blocks) {
        // Interleave by whole RGBA pixels. Each pair of bytes widens before addition.
        // SAFETY: vld2q reads 32 bytes from each full block, with no alignment requirement.
        let (x, y) = unsafe { (vld2q_u32(a.as_ptr().cast()), vld2q_u32(b.as_ptr().cast())) };
        let (l, r) = (vreinterpretq_u8_u32(x.0), vreinterpretq_u8_u32(x.1));
        let (u, v) = (vreinterpretq_u8_u32(y.0), vreinterpretq_u8_u32(y.1));
        let lo = vaddq_u16(
            vaddl_u8(vget_low_u8(l), vget_low_u8(r)),
            vaddl_u8(vget_low_u8(u), vget_low_u8(v)),
        );
        let hi = vaddq_u16(vaddl_high_u8(l, r), vaddl_high_u8(u, v));
        // Round the four-sample sum once, as in the portable path.
        let avg = vcombine_u8(vrshrn_n_u16::<2>(lo), vrshrn_n_u16::<2>(hi));
        // SAFETY: out holds 16 bytes.
        unsafe { vst1q_u8(out.as_mut_ptr(), avg) };
    }
    portable(&a[n..], &b[n..], tail);
}

fn portable(a: &[u8], b: &[u8], dst: &mut [u8]) {
    for ((a, b), out) in a
        .as_chunks::<8>()
        .0
        .iter()
        .zip(b.as_chunks::<8>().0)
        .zip(dst.as_chunks_mut::<4>().0)
    {
        for c in 0..4 {
            let sum = a[c] as u16 + a[c + 4] as u16 + b[c] as u16 + b[c + 4] as u16;
            out[c] = ((sum + 2) / 4) as u8;
        }
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn avx2(a: &[u8], b: &[u8], dst: &mut [u8]) {
    use std::arch::x86_64::*;
    let (blocks, tail) = dst.as_chunks_mut::<16>();
    let n = blocks.len() * 32;
    for ((a, b), out) in a.as_chunks::<32>().0.iter().zip(b.as_chunks::<32>().0).zip(blocks) {
        // SAFETY: both arrays contain 32 bytes, no alignment required.
        let (x, y) = unsafe {
            (
                _mm256_loadu_si256(a.as_ptr().cast()),
                _mm256_loadu_si256(b.as_ptr().cast()),
            )
        };
        // Interleave rows and sum adjacent bytes into words (at most 510).
        let ones = _mm256_set1_epi8(1);
        let lo = _mm256_maddubs_epi16(_mm256_unpacklo_epi8(x, y), ones);
        let hi = _mm256_maddubs_epi16(_mm256_unpackhi_epi8(x, y), ones);
        // Each 64-bit group is one vertical RGBA sum. Pair even and odd columns.
        let sum = _mm256_add_epi16(_mm256_unpacklo_epi64(lo, hi), _mm256_unpackhi_epi64(lo, hi));
        let avg = _mm256_srli_epi16::<2>(_mm256_add_epi16(sum, _mm256_set1_epi16(2)));
        let pixels = _mm_packus_epi16(_mm256_castsi256_si128(avg), _mm256_extracti128_si256::<1>(avg));
        // SAFETY: out is a full 16-byte array.
        unsafe { _mm_storeu_si128(out.as_mut_ptr().cast(), pixels) };
    }
    portable(&a[n..], &b[n..], tail);
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn halves_match_integer_reference() {
        for w in 0..70 {
            let mut img = ImageData::new(w, 7);
            for (i, p) in img.pixels.iter_mut().enumerate() {
                *p = (i * 173 + i / 7) as u8;
            }
            let out = half_rgba(&img);
            assert_eq!((out.width, out.height), (w / 2, 3));
            for y in 0..3 {
                for x in 0..w / 2 {
                    let samples = [(0, 0), (1, 0), (0, 1), (1, 1)].map(|(i, j)| img.get(2 * x + i, 2 * y + j));
                    assert_eq!(
                        out.get(x, y),
                        std::array::from_fn(|c| ((samples.iter().map(|p| p[c] as u32).sum::<u32>() + 2) / 4) as u8)
                    );
                }
            }
        }
        let a = [255; 259];
        for i in 0..=255 {
            let b = [i; 259];
            let mut expected = [0; 128];
            let mut got = [0; 128];
            portable(&a[1..], &b[1..], &mut expected);
            row(&a[1..], &b[1..], &mut got);
            assert_eq!(got, expected);
        }
    }
}
