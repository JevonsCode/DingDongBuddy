//! Cache just the visible digit ink. Centering a line box shifts narrow counts,
//! and the general card label wraps into two lines on large badges.
use super::*;
use image::GrayImage;

pub(super) struct Count {
    ink: GrayImage,
}

impl Count {
    pub(super) fn new(n: usize, scale: f32) -> Option<Self> {
        let text: Vec<_> = n.to_string().encode_utf16().collect();
        let mut scratch = Bitmap::new(56 * text.len() as i32 + 16, 80, 1.)?;
        let mut rect = RECT {
            left: 0,
            top: 0,
            right: scratch.w,
            bottom: scratch.h,
        };
        let result = unsafe {
            let font = CreateFontW(
                -48,
                0,
                0,
                0,
                700,
                0,
                0,
                0,
                DEFAULT_CHARSET as u32,
                0,
                0,
                ANTIALIASED_QUALITY as u32,
                0,
                wide("Segoe UI").as_ptr(),
            );
            if font.is_null() {
                return None;
            }
            let old = SelectObject(scratch.dc, font);
            SetTextColor(scratch.dc, 0xffffff);
            SetBkMode(scratch.dc, TRANSPARENT as i32);
            let drawn = DrawTextW(
                scratch.dc,
                text.as_ptr(),
                text.len() as i32,
                &mut rect,
                DT_SINGLELINE | DT_CENTER | DT_VCENTER | DT_NOPREFIX,
            );
            SelectObject(scratch.dc, old);
            DeleteObject(font);
            drawn
        };
        if result == 0 {
            return None;
        }
        let width = scratch.w as usize;
        let pixels = scratch.pixels();
        let (mut l, mut t, mut r, mut b) = (width, usize::MAX, 0, 0);
        for (i, v) in pixels.iter().enumerate() {
            if *v & 0xff > 0 {
                let (x, y) = (i % width, i / width);
                l = l.min(x);
                t = t.min(y);
                r = r.max(x + 1);
                b = b.max(y + 1);
            }
        }
        if l >= r || t >= b {
            return None;
        }
        let mask = GrayImage::from_fn((r - l) as u32, (b - t) as u32, |x, y| {
            image::Luma([pixels[(t + y as usize) * width + l + x as usize] as u8])
        });
        Some(Self {
            ink: resized(&mask, scale / 4.),
        })
    }
    pub(super) fn draw(&self, canvas: &mut Bitmap, center: (i32, i32), size: f32, color: u32) {
        let scaled;
        let ink = if (size - 1.).abs() < 0.001 {
            &self.ink
        } else {
            scaled = resized(&self.ink, size);
            &scaled
        };
        let offset = |c: i32, w: u32| (c as f32 * canvas.scale - w as f32 / 2.).round() as i32;
        let left = offset(center.0, ink.width());
        let top = offset(center.1, ink.height());
        let (w, h) = (canvas.w, canvas.h);
        let pixels = canvas.pixels();
        for (x, y, p) in ink.enumerate_pixels() {
            let (x, y) = (left + x as i32, top + y as i32);
            if (0..w).contains(&x) && (0..h).contains(&y) && p[0] > 0 {
                let v = &mut pixels[(y * w + x) as usize];
                *v = bitmap::mix(*v, color, p[0] as f32 / 255.);
            }
        }
    }
}

fn resized(ink: &GrayImage, scale: f32) -> GrayImage {
    let px = |v: u32| (v as f32 * scale).round().max(1.) as u32;
    imageops::resize(
        ink,
        px(ink.width()),
        px(ink.height()),
        imageops::FilterType::Triangle,
    )
}
