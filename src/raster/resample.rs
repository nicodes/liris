//! Sample straight RGBA with premultiplied interpolation.

pub(super) fn bilinear_sample(x: f64, y: f64, sample: &impl Fn(i32, i32) -> [u8; 4]) -> [u8; 4] {
    let (left, top) = (x.floor(), y.floor());
    let (u, v) = (x - left, y - top);
    let (left, top) = (left as i32, top as i32);
    if u == 0.0 && v == 0.0 {
        return sample(left, top);
    }
    let mut sum = [0.0; 4];
    for (dx, horizontal) in [1.0 - u, u].into_iter().enumerate() {
        for (dy, vertical) in [1.0 - v, v].into_iter().enumerate() {
            let tap = sample(left + dx as i32, top + dy as i32);
            let alpha = f64::from(tap[3]) * (horizontal * vertical);
            for channel in 0..3 {
                sum[channel] += f64::from(tap[channel]) * alpha;
            }
            sum[3] += alpha;
        }
    }
    let alpha = sum[3].round() as u8;
    if alpha == 0 {
        return [0; 4];
    }
    let channel = |i: usize| (sum[i] / sum[3]).round() as u8;
    [channel(0), channel(1), channel(2), alpha]
}
