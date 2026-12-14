//! Counts-only Celebi quantization for thumbnails. Adapted from material-colors
//! 0.5.0's QuantizerWsmeans (see material-colors.LICENSE). Keep its clustering
//! decisions, but skip the per-pixel RGB output map, which scoring never reads.

use material_colors::color::{Lab, Rgb};
use material_colors::quantize::{
    PointProvider, PointProviderLab, Quantizer, QuantizerMap, QuantizerWsmeans, QuantizerWu,
};

const N: usize = 128;

pub(super) fn counts(pixels: &[Rgb]) -> Vec<(Rgb, u32)> {
    let seeds: Vec<_> = QuantizerWu::quantize(pixels, N).color_to_count.into_keys().collect();
    if seeds.len() != N {
        // Let the library handle sparse palettes and any missing seed colours.
        return QuantizerWsmeans::quantize(pixels, N, &seeds).color_to_count.into_iter().collect();
    }
    let mut centers: [Lab; N] = std::array::from_fn(|i| seeds[i].into());
    let mut points: Vec<_> = QuantizerMap::quantize(pixels, N)
        .color_to_count
        .into_iter()
        .enumerate()
        .map(|(i, (rgb, count))| (Lab::from(rgb), count, i % N))
        .collect();
    let mut bounds = vec![[0.0; N]; N];
    let mut totals = [0u32; N];
    for step in 0..10 {
        // Match the crate's sorted distance rows, including its reuse of the
        // previous sorted diagonal. The centres themselves stay in seed order.
        for i in 0..N {
            for j in i + 1..N {
                let d = PointProviderLab::distance(&centers[i], &centers[j]);
                bounds[i][j] = d;
                bounds[j][i] = d;
            }
            bounds[i].sort_unstable_by(f64::total_cmp);
        }
        let mut moved = false;
        let mut sums = [Lab::default(); N];
        totals.fill(0);
        for (point, count, assigned) in &mut points {
            let mut best = PointProviderLab::distance(point, &centers[*assigned]);
            let limit = 4.0 * best;
            let row = &bounds[*assigned];
            for (j, center) in centers.iter().enumerate() {
                // Every remaining entry in this row also fails the cutoff.
                if row[j] >= limit {
                    break;
                }
                let d = PointProviderLab::distance(point, center);
                if d < best {
                    best = d;
                    *assigned = j;
                    moved = true;
                }
            }
            // Accumulate in first-seen pixel order to preserve floating-point rounding.
            let sum = &mut sums[*assigned];
            let weight = f64::from(*count);
            sum.l += point.l * weight;
            sum.a += point.a * weight;
            sum.b += point.b * weight;
            totals[*assigned] += *count;
        }
        if !moved && step > 0 {
            break;
        }
        centers = std::array::from_fn(|i| {
            let w = f64::from(totals[i].max(1));
            Lab::new(sums[i].l / w, sums[i].a / w, sums[i].b / w)
        });
    }
    let mut result = Vec::with_capacity(N);
    for (center, n) in centers.into_iter().zip(totals) {
        if n != 0 {
            let rgb = Rgb::from(center);
            if !result.iter().any(|&(c, _)| c == rgb) {
                result.push((rgb, n));
            }
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use material_colors::quantize::QuantizerCelebi;

    #[test]
    fn counts_match_celebi() {
        // Dense, uneven populations exercise all rounds of cluster refinement.
        let mut state = 42u32;
        let mut pixels = Vec::new();
        for i in 0..2048 {
            state = state.wrapping_mul(1664525).wrapping_add(1013904223);
            pixels.extend(std::iter::repeat_n(Rgb::from_u32(state), 1 + i % 6));
        }
        assert_eq!(QuantizerWu::quantize(&pixels, N).color_to_count.len(), N);
        for input in [&pixels[..], &pixels[..24], &pixels[..1]] {
            let expected = QuantizerCelebi::quantize(input, N).color_to_count;
            assert_eq!(counts(input), expected.into_iter().collect::<Vec<_>>());
        }
    }
}
