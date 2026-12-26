//! T1's drawing and its proof: the planned strokes of a sun, and a check of the saved pixels.
//! Pure logic, tested anywhere.

use std::f64::consts::PI;

pub type Stroke = Vec<(f64, f64)>;
pub const RAYS: usize = 8;

/// Circle (closed, slightly overlapped) then the rays, centred on (0, 0), y down.
/// `outer` is the distance from the centre to the tip of a ray.
pub fn plan(outer: f64) -> Vec<Stroke> {
    let r = outer * 0.55;
    let n = ((2.0 * PI * r) / 6.0).ceil() as usize;
    let mut out = vec![(0..=n + 3)
        .map(|i| {
            let a = 2.0 * PI * i as f64 / n as f64;
            (r * a.cos(), r * a.sin())
        })
        .collect::<Stroke>()];
    let (from, to) = (outer * 0.70, outer);
    let m = ((to - from) / 6.0).ceil().max(2.0) as usize;
    for k in 0..RAYS {
        let a = 2.0 * PI * k as f64 / RAYS as f64;
        out.push(
            (0..=m)
                .map(|i| {
                    let d = from + (to - from) * i as f64 / m as f64;
                    (d * a.cos(), d * a.sin())
                })
                .collect(),
        );
    }
    out
}

/// Pixels of a picture, 4 bytes each: blue, green, red, alpha.
pub struct Picture {
    pub w: usize,
    pub h: usize,
    pub bgra: Vec<u8>,
}

impl Picture {
    fn rgb(&self, x: f64, y: f64) -> Option<(u8, u8, u8)> {
        let (x, y) = (x.round(), y.round());
        if x < 0.0 || y < 0.0 || x >= self.w as f64 || y >= self.h as f64 {
            return None;
        }
        let i = (y as usize * self.w + x as usize) * 4;
        Some((self.bgra[i + 2], self.bgra[i + 1], self.bgra[i]))
    }
    fn ink(&self, x: f64, y: f64) -> bool {
        self.rgb(x, y).is_some_and(|(r, g, b)| r < 200 || g < 200 || b < 200)
    }
}

/// Is the planned sun in the picture? Position and zoom are taken from the ink itself, then
/// every planned point must have ink, the disc must be yellow and the sky between rays white.
pub fn check(p: &Picture, outer: f64) -> Result<String, String> {
    let (mut x0, mut y0, mut x1, mut y1) = (usize::MAX, usize::MAX, 0, 0);
    for y in 0..p.h {
        for x in 0..p.w {
            if p.ink(x as f64, y as f64) {
                x0 = x0.min(x);
                y0 = y0.min(y);
                x1 = x1.max(x);
                y1 = y1.max(y);
            }
        }
    }
    if x0 == usize::MAX {
        return Err("the picture is blank".into());
    }
    let (w, h) = ((x1 - x0) as f64, (y1 - y0) as f64);
    if w < 40.0 || (w / h - 1.0).abs() > 0.06 {
        return Err(format!("ink covers {w}x{h} px, not a sun"));
    }
    let (cx, cy) = ((x0 + x1) as f64 / 2.0, (y0 + y1) as f64 / 2.0);
    let scale = (w - 5.0) / (2.0 * outer);
    let near = |x: f64, y: f64| (-3..=3).any(|dy| (-3..=3).any(|dx| p.ink(x + dx as f64, y + dy as f64)));
    for (i, s) in plan(outer).iter().enumerate() {
        let miss = s.iter().filter(|(x, y)| !near(cx + x * scale, cy + y * scale)).count();
        if miss * 20 > s.len() {
            let what = if i == 0 { "circle".to_string() } else { format!("ray {i}") };
            return Err(format!("{what}: {miss} of {} points have no ink", s.len()));
        }
    }
    let at = |deg: f64, d: f64| {
        let a = deg.to_radians();
        (cx + d * scale * a.cos(), cy + d * scale * a.sin())
    };
    for k in 0..RAYS {
        let deg = 360.0 * k as f64 / RAYS as f64;
        let (x, y) = at(deg, outer * 0.35);
        match p.rgb(x, y) {
            Some((r, g, b)) if r > 200 && g > 200 && b < 120 => {}
            c => return Err(format!("disc not yellow at {deg} degrees: {c:?}")),
        }
        let (x, y) = at(deg + 180.0 / RAYS as f64, outer * 0.85);
        if p.ink(x, y) {
            return Err(format!("ink between two rays at {} degrees", deg + 180.0 / RAYS as f64));
        }
    }
    Ok(format!("circle, {RAYS} rays and yellow disc found, {w}x{h} px, zoom {scale:.2}"))
}

/// Is there a sun, whoever drew it? A solid yellow disc, a white sky (no leaked fill), and at
/// least `rays` separate strokes met when walking around the disc at some distance.
pub fn looks_like_sun(p: &Picture, rays: usize) -> Result<String, String> {
    let yellow = |c: (u8, u8, u8)| c.0 > 200 && c.1 > 170 && c.2 < 130;
    let (mut n, mut sx, mut sy) = (0usize, 0f64, 0f64);
    for y in 0..p.h {
        for x in 0..p.w {
            if p.rgb(x as f64, y as f64).is_some_and(yellow) {
                n += 1;
                sx += x as f64;
                sy += y as f64;
            }
        }
    }
    if n < 1500 {
        return Err(format!("only {n} yellow pixels"));
    }
    if n * 2 > p.w * p.h {
        return Err("yellow covers most of the picture: the fill leaked".into());
    }
    let (cx, cy, r) = (sx / n as f64, sy / n as f64, (n as f64 / PI).sqrt());
    let around = |d: f64| (0..720).map(move |i| (i as f64 * PI / 360.0).sin_cos()).map(move |(s, c)| (cx + d * c, cy + d * s));
    for k in 1..=7 {
        let bad = around(r * k as f64 / 10.0).filter(|&(x, y)| !p.rgb(x, y).is_some_and(yellow)).count();
        if bad > 36 {
            return Err(format!("disc not solid yellow at {k}0 % of its radius"));
        }
    }
    let runs: Vec<usize> = (22..=60)
        .map(|k| {
            let ring: Vec<bool> = around(r * k as f64 / 20.0).map(|(x, y)| p.ink(x, y)).collect();
            if ring.iter().filter(|b| **b).count() > 432 {
                return 0;
            }
            (0..720).filter(|&i| ring[i] && !ring[(i + 719) % 720]).count()
        })
        .collect();
    // Three distances in a row: the rough edge of the circle alone also looks like short runs.
    let best = runs.windows(3).filter_map(|w| w.iter().min()).max().copied().unwrap_or(0);
    if best < rays {
        return Err(format!("{best} rays seen, {rays} wanted"));
    }
    Ok(format!("yellow disc of radius {r:.0} px and {best} rays"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn draw(strokes: &[Stroke], fill: bool, leak: bool) -> Picture {
        let (w, h) = (500usize, 400usize);
        let mut p = Picture { w, h, bgra: vec![255; w * h * 4] };
        let mut put = |x: f64, y: f64, c: [u8; 3]| {
            let i = (y as usize * w + x as usize) * 4;
            p.bgra[i..i + 3].copy_from_slice(&c);
        };
        if leak {
            (0..w * h).for_each(|i| put((i % w) as f64, (i / w) as f64, [0, 242, 255]));
        }
        if fill {
            for y in -80..=80i32 {
                for x in -80..=80i32 {
                    if x * x + y * y < 80 * 80 {
                        put(250.0 + x as f64, 200.0 + y as f64, [0, 242, 255]);
                    }
                }
            }
        }
        for s in strokes {
            for (x, y) in s {
                for d in -12..=12i32 {
                    let (dx, dy) = (d % 5 - d % 5 / 3, d / 5);
                    put(250.0 + x + dx as f64, 200.0 + y + dy as f64, [39, 127, 255]);
                }
                for d in 0..25 {
                    put(248.0 + x + (d % 5) as f64, 198.0 + y + (d / 5) as f64, [39, 127, 255]);
                }
            }
        }
        p
    }

    #[test]
    fn full_sun_passes() {
        check(&draw(&plan(150.0), true, false), 150.0).unwrap();
    }

    #[test]
    fn free_sun_check() {
        let all = plan(150.0);
        assert!(looks_like_sun(&draw(&all, true, false), 8).unwrap().contains("8 rays"));
        assert!(looks_like_sun(&draw(&all[..6], true, false), 6).unwrap_err().contains("5 rays"));
        assert!(looks_like_sun(&draw(&all[..1], true, false), 6).is_err());
        assert!(looks_like_sun(&draw(&all, false, false), 6).unwrap_err().contains("yellow pixels"));
        assert!(looks_like_sun(&draw(&all, true, true), 6).unwrap_err().contains("leaked"));
    }

    #[test]
    fn anything_less_fails() {
        let all = plan(150.0);
        assert!(check(&draw(&[], false, false), 150.0).unwrap_err().contains("blank"));
        assert!(check(&draw(&all, false, false), 150.0).unwrap_err().contains("not yellow"));
        assert!(check(&draw(&all, true, true), 150.0).is_err());
        assert!(check(&draw(&all[1..], true, false), 150.0).is_err());
        for skip in 1..=RAYS {
            let mut s = all.clone();
            s.remove(skip);
            assert!(check(&draw(&s, true, false), 150.0).is_err(), "ray {skip} missing, not seen");
        }
    }
}
