//! Pictures on their way to the model: PNG (full or cropped to dirty regions), then base64.

use base64::Engine;
use hc_tiles::Rect;

/// A PNG cropped to a sub-rectangle of the original frame, with its coordinates.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CroppedPng {
    pub rect: Rect,
    pub png: Vec<u8>,
}

/// BGRA rows, top first, to an RGB PNG.
pub fn png(w: usize, h: usize, bgra: &[u8]) -> Result<Vec<u8>, String> {
    let rgb: Vec<u8> = bgra.as_chunks::<4>().0.iter().flat_map(|p| [p[2], p[1], p[0]]).collect();
    encode_rgb(w, h, &rgb)
}

fn encode_rgb(w: usize, h: usize, rgb: &[u8]) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    let mut e = png::Encoder::new(&mut out, w as u32, h as u32);
    e.set_color(png::ColorType::Rgb);
    e.set_depth(png::BitDepth::Eight);
    let mut wr = e.write_header().map_err(|e| e.to_string())?;
    wr.write_image_data(rgb).map_err(|e| e.to_string())?;
    wr.finish().map_err(|e| e.to_string())?;
    Ok(out)
}

/// Merge dirty tile regions into one clamped bounding box inside `(0..w, 0..h)` with `pad` px margin.
pub fn bounding_region(regions: &[Rect], w: usize, h: usize, pad: i32) -> Option<Rect> {
    let (wi, hi) = (w as i32, h as i32);
    if wi <= 0 || hi <= 0 {
        return None;
    }
    let mut left = i32::MAX;
    let mut top = i32::MAX;
    let mut right = i32::MIN;
    let mut bottom = i32::MIN;
    for r in regions {
        if r.is_empty() {
            continue;
        }
        left = left.min(r.left);
        top = top.min(r.top);
        right = right.max(r.right);
        bottom = bottom.max(r.bottom);
    }
    if left >= right || top >= bottom {
        return None;
    }
    let pad = pad.max(0);
    let out = Rect {
        left: (left - pad).clamp(0, wi),
        top: (top - pad).clamp(0, hi),
        right: (right + pad).clamp(0, wi),
        bottom: (bottom + pad).clamp(0, hi),
    };
    (!out.is_empty()).then_some(out)
}

/// Crop a BGRA image to `r` (window-relative coordinates) and encode only that rectangle to RGB PNG.
pub fn png_crop(w: usize, h: usize, bgra: &[u8], r: Rect) -> Result<Vec<u8>, String> {
    let (wi, hi) = (w as i32, h as i32);
    if r.is_empty() || r.left < 0 || r.top < 0 || r.right > wi || r.bottom > hi {
        return Err(format!("crop {r:?} out of bounds for {w}x{h}"));
    }
    if bgra.len() < w * h * 4 {
        return Err("bgra buffer shorter than w*h*4".into());
    }
    let (cw, ch) = ((r.right - r.left) as usize, (r.bottom - r.top) as usize);
    let mut rgb = Vec::with_capacity(cw * ch * 3);
    for y in r.top as usize..r.bottom as usize {
        let row = y * w * 4;
        for x in r.left as usize..r.right as usize {
            let i = row + x * 4;
            rgb.extend_from_slice(&[bgra[i + 2], bgra[i + 1], bgra[i]]);
        }
    }
    encode_rgb(cw, ch, &rgb)
}

/// Encode only the padded bounding box of `regions` from a BGRA capture.
/// Returns `Ok(None)` when no region changed.
pub fn png_dirty(w: usize, h: usize, bgra: &[u8], regions: &[Rect], pad: i32) -> Result<Option<CroppedPng>, String> {
    let Some(rect) = bounding_region(regions, w, h, pad) else {
        return Ok(None);
    };
    let png = png_crop(w, h, bgra, rect)?;
    Ok(Some(CroppedPng { rect, png }))
}

pub fn b64(b: &[u8]) -> String {
    base64::engine::general_purpose::STANDARD.encode(b)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bounding_region_merges_and_clamps() {
        assert_eq!(bounding_region(&[], 100, 100, 4), None);
        let r1 = Rect { left: 10, top: 20, right: 30, bottom: 40 };
        let r2 = Rect { left: 50, top: 5, right: 98, bottom: 60 };
        let b = bounding_region(&[r1, r2], 100, 100, 8).unwrap();
        assert_eq!(b, Rect { left: 2, top: 0, right: 100, bottom: 68 });
    }

    #[test]
    fn png_crop_and_dirty_encode_exact_subrect() {
        // 4x4 BGRA image with a distinct red pixel at (2, 1).
        let (w, h) = (4usize, 4usize);
        let mut bgra = vec![0u8; w * h * 4];
        let idx = (w + 2) * 4;
        bgra[idx] = 10;     // B
        bgra[idx + 1] = 20; // G
        bgra[idx + 2] = 250;// R
        bgra[idx + 3] = 255;

        let region = Rect { left: 2, top: 1, right: 3, bottom: 2 };
        let cropped = png_dirty(w, h, &bgra, &[region], 0).unwrap().unwrap();
        assert_eq!(cropped.rect, region);
        let dec = png::Decoder::new(&cropped.png[..]);
        let mut r = dec.read_info().unwrap();
        let mut out = vec![0u8; r.output_buffer_size()];
        let info = r.next_frame(&mut out).unwrap();
        assert_eq!((info.width, info.height), (1, 1));
        assert_eq!(&out[..3], &[250, 20, 10]);

        assert!(png_dirty(w, h, &bgra, &[], 4).unwrap().is_none());
        assert!(png_crop(w, h, &bgra, Rect { left: -1, top: 0, right: 2, bottom: 2 }).is_err());
    }
}
