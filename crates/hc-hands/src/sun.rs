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
#[derive(Clone)]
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

/// Is there a sun, whoever drew it? A solid yellow disc, a white sky (no leaked fill), and
/// exactly `rays` separate strokes around it, none touching the circle.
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
    let orange = |c: (u8, u8, u8)| c.0 > 200 && (80..=190).contains(&c.1) && c.2 < 120;
    let bare = (0..360)
        .map(|i| (i as f64).to_radians().sin_cos())
        .filter(|(s, c)| {
            !(-2..=8).any(|d| {
                let (x, y) = (cx + (r + d as f64) * c, cy + (r + d as f64) * s);
                (-1..=1).any(|a| (-1..=1).any(|b| p.rgb(x + a as f64, y + b as f64).is_some_and(orange)))
            })
        })
        .count();
    if bare > 36 {
        return Err(format!("no orange outline on {bare} of 360 degrees"));
    }
    // Every separate piece of ink outside the circle, whatever its distance or thickness.
    // Pieces at most 2 px apart are one: brushes leave small holes.
    let mut seen = vec![false; p.w * p.h];
    let mut angles: Vec<f64> = vec![];
    for start in 0..p.w * p.h {
        if seen[start] || !p.ink((start % p.w) as f64, (start / p.w) as f64) {
            continue;
        }
        seen[start] = true;
        let (mut todo, mut piece) = (vec![start], vec![]);
        while let Some(i) = todo.pop() {
            let (x, y) = ((i % p.w) as i64, (i / p.w) as i64);
            piece.push((x as f64, y as f64));
            for (dx, dy) in (-2..=2).flat_map(|dy| (-2..=2).map(move |dx| (dx, dy))) {
                let (a, b) = (x + dx, y + dy);
                if a >= 0 && b >= 0 && a < p.w as i64 && b < p.h as i64 {
                    let k = b as usize * p.w + a as usize;
                    if !seen[k] && p.ink(a as f64, b as f64) {
                        seen[k] = true;
                        todo.push(k);
                    }
                }
            }
        }
        let far = piece.iter().map(|q| (q.0 - piece[0].0).hypot(q.1 - piece[0].1)).fold(0.0, f64::max);
        // The disc with its circle, and whatever touches it, is not a ray; a speck is not one either.
        if far < 8.0 || piece.iter().any(|q| (q.0 - cx).hypot(q.1 - cy) < r) {
            continue;
        }
        let n = piece.len() as f64;
        let (mx, my) = (piece.iter().map(|q| q.0).sum::<f64>() / n, piece.iter().map(|q| q.1).sum::<f64>() / n);
        // A ray points outwards: longer along the radius than across it. A dot or a dash is not one.
        let (ux, uy) = ((mx - cx) / (mx - cx).hypot(my - cy), (my - cy) / (mx - cx).hypot(my - cy));
        let span = |a: f64, b: f64| {
            let v = piece.iter().map(|q| q.0 * a + q.1 * b);
            v.clone().fold(f64::MIN, f64::max) - v.fold(f64::MAX, f64::min)
        };
        if span(-uy, ux) > 0.6 * span(ux, uy) {
            return Err("a stroke around the circle does not point outwards".into());
        }
        angles.push((my - cy).atan2(mx - cx).to_degrees());
    }
    let best = angles.len();
    if best != rays {
        return Err(format!("{best} rays seen, {rays} wanted"));
    }
    angles.sort_by(f64::total_cmp);
    if (0..best).any(|i| (angles[(i + 1) % best] - angles[i]).rem_euclid(360.0) < 15.0) {
        return Err("two rays on the same side: not all around the circle".into());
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

    /// What the pencil draws: one-pixel lines on a real canvas, `gap` px away from the circle.
    fn thin(rays: usize, gap: f64) -> Picture {
        let (w, h) = (1032usize, 637usize);
        let mut p = Picture { w, h, bgra: vec![255; w * h * 4] };
        let mut put = |x: f64, y: f64, c: [u8; 3]| {
            let i = (y.round() as usize * w + x.round() as usize) * 4;
            p.bgra[i..i + 3].copy_from_slice(&c);
        };
        for y in -120..=120i32 {
            for x in -120..=120i32 {
                let d = (x as f64).hypot(y as f64);
                if d <= 120.0 {
                    put(516.0 + x as f64, 318.0 + y as f64, if d > 119.0 { [39, 127, 255] } else { [0, 242, 255] });
                }
            }
        }
        for k in 0..rays {
            let (s, c) = (k as f64 * PI / 4.0).sin_cos();
            for i in 0..80 {
                let d = 120.0 + gap + i as f64 / 2.0;
                // One pixel off centre, as in real drawings.
                put(517.0 + d * c, 319.0 + d * s, [39, 127, 255]);
            }
        }
        p
    }

    #[test]
    fn one_pixel_rays_count() {
        assert!(looks_like_sun(&thin(8, 48.0), 8).unwrap().contains("8 rays"));
        assert!(looks_like_sun(&thin(8, 15.0), 8).unwrap().contains("8 rays"));
        assert!(looks_like_sun(&thin(9, 48.0), 8).is_ok(), "the ninth lies on the first");
        assert!(looks_like_sun(&thin(7, 48.0), 8).unwrap_err().contains("7 rays"));
    }

    #[test]
    fn outline_is_needed() {
        let mut p = thin(8, 48.0);
        for i in 0..p.w * p.h {
            let d = ((i % p.w) as f64 - 516.0).hypot((i / p.w) as f64 - 318.0);
            if d <= 120.0 {
                p.bgra[i * 4..i * 4 + 3].copy_from_slice(&[0, 242, 255]);
            }
        }
        assert!(looks_like_sun(&p, 8).unwrap_err().contains("outline"));
    }

    #[test]
    fn dots_and_dashes_are_not_rays() {
        let mut p = thin(7, 48.0);
        for i in 0..30 {
            // The eighth, at 315 degrees, drawn flat.
            let k = (195 * p.w + 625 + i) * 4;
            p.bgra[k..k + 3].copy_from_slice(&[39, 127, 255]);
        }
        assert!(looks_like_sun(&p, 8).unwrap_err().contains("outwards"));
    }

    #[test]
    fn rays_must_not_touch() {
        assert!(looks_like_sun(&thin(8, -2.0), 8).unwrap_err().contains("0 rays"));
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
