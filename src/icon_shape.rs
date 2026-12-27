//! 程式圖示：禮物盒。視窗圖示與 exe 圖示（build.rs）共用，不需要圖檔，所以這裡不能用任何外部套件。

/// 畫在 64x64 座標上的一個點，None = 透明
fn color_at(x: f32, y: f32) -> Option<[u8; 3]> {
    let r = 14.0;
    let dx = ((x - 32.0).abs() - (30.0 - r)).max(0.0);
    let dy = ((y - 32.0).abs() - (30.0 - r)).max(0.0);
    if dx * dx + dy * dy > r * r {
        return None;
    }
    let inside = |x0: f32, x1: f32, y0: f32, y1: f32| x >= x0 && x <= x1 && y >= y0 && y <= y1;
    let ribbon = inside(29.0, 35.0, 22.0, 52.0);
    let gift = inside(12.0, 52.0, 22.0, 31.0) || inside(15.0, 49.0, 33.0, 52.0);
    let ring = |cx: f32| (2.8..=6.2).contains(&((x - cx).powi(2) + (y - 16.5).powi(2)).sqrt());
    let white = (gift && !ribbon) || ring(25.0) || ring(39.0);
    Some(if white { [255, 255, 255] } else { [46, 120, 150] })
}

/// 產生 n x n 的 RGBA（每個像素取 4x4 點平均，邊緣才不會有鋸齒）
pub fn app_icon_rgba(n: usize) -> Vec<u8> {
    const S: usize = 4;
    let mut out = Vec::with_capacity(n * n * 4);
    for y in 0..n {
        for x in 0..n {
            let (mut sum, mut hit) = ([0u32; 3], 0u32);
            for i in 0..S * S {
                let at = |p: usize, sub: usize| (p as f32 + (sub as f32 + 0.5) / S as f32) * 64.0 / n as f32;
                if let Some(c) = color_at(at(x, i % S), at(y, i / S)) {
                    hit += 1;
                    for (s, v) in sum.iter_mut().zip(c) {
                        *s += v as u32;
                    }
                }
            }
            out.extend(sum.map(|s| (s / hit.max(1)) as u8));
            out.push((hit * 255 / (S * S) as u32) as u8);
        }
    }
    out
}
