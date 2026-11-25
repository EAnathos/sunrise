//! `DyedItemColor.applyDyes`: the colour a stack gets when dyes are mixed into
//! its current `dyed_color`.

/// `DyeColor.getTextureDiffuseColor` by dye id (`white` = 0 ... `black` = 15).
const DYE_COLORS: [i32; 16] = [
    0xF9FFFE, 0xF9801D, 0xC74EBD, 0x3AB3DA, 0xFED83D, 0x80C71F, 0xF38BAA, 0x474F52, 0x9D9D97,
    0x169C9C, 0x8932B8, 0x3C44AA, 0x835432, 0x5E7C16, 0xB02E26, 0x1D1D21,
];

/// `DyedItemColor.applyDyes(currentDye, dyes)` over dye ids: the average colour
/// scaled to the average intensity. `dyes` holds at least one id below 16; the sums wrap
/// as Java ints do.
pub fn apply_dyes(current: Option<i32>, dyes: impl IntoIterator<Item = usize>) -> i32 {
    let (mut r, mut g, mut b, mut intensity, mut n) = (0i32, 0i32, 0i32, 0i32, 0i32);
    for rgb in current
        .into_iter()
        .chain(dyes.into_iter().map(|d| DYE_COLORS[d]))
    {
        let (red, green, blue) = (rgb >> 16 & 255, rgb >> 8 & 255, rgb & 255);
        intensity = intensity.wrapping_add(red.max(green.max(blue)));
        r = r.wrapping_add(red);
        g = g.wrapping_add(green);
        b = b.wrapping_add(blue);
        n = n.wrapping_add(1);
    }
    let (red, green, blue) = (r / n, g / n, b / n);
    let average = intensity as f32 / n as f32;
    let result = red.max(green.max(blue)) as f32;
    let scale = |c: i32| (c as f32 * average / result) as i32;
    scale(red) << 16 | scale(green) << 8 | scale(blue)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dyes_blend_like_dyed_item_color() {
        // One red dye on an undyed item gives the dye's own colour.
        assert_eq!(apply_dyes(None, [14]), 0xB02E26);
    }
}
