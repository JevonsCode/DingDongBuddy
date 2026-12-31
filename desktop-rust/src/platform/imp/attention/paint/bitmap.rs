//! Premultiplied BGRA with explicit lifetime for all Win32 drawing handles.
use super::*;
use unicode_segmentation::UnicodeSegmentation;

pub(super) struct Bitmap {
    pub dc: HDC,
    image: HBITMAP,
    old: HGDIOBJ,
    bits: *mut u32,
    pub w: i32,
    pub h: i32,
    pub scale: f32,
}

impl Bitmap {
    pub fn new(w: i32, h: i32, scale: f32) -> Option<Self> {
        if !(1..=4096).contains(&w) || !(1..=4096).contains(&h) {
            return None;
        }
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -h,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                ..Default::default()
            },
            ..Default::default()
        };
        unsafe {
            let dc = CreateCompatibleDC(null_mut());
            if dc.is_null() {
                return None;
            }
            let mut bits = null_mut();
            let image = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
            if image.is_null() || bits.is_null() {
                if !image.is_null() {
                    DeleteObject(image);
                }
                DeleteDC(dc);
                return None;
            }
            let old = SelectObject(dc, image);
            if old.is_null() {
                DeleteObject(image);
                DeleteDC(dc);
                return None;
            }
            SetBkMode(dc, TRANSPARENT as i32);
            let mut bitmap = Self {
                dc,
                image,
                old,
                bits: bits.cast(),
                w,
                h,
                scale,
            };
            bitmap.pixels().fill(0);
            Some(bitmap)
        }
    }

    pub fn pixels(&mut self) -> &mut [u32] {
        // A top-down 32-bit DIB has exactly width*4 bytes per row.
        unsafe {
            GdiFlush();
            std::slice::from_raw_parts_mut(self.bits, (self.w * self.h) as usize)
        }
    }

    pub fn icon(self) -> HICON {
        unsafe {
            SelectObject(self.dc, self.old);
            let mask_bits = vec![0u16; ((self.w + 15) / 16 * self.h) as usize];
            let mask = CreateBitmap(self.w, self.h, 1, 1, mask_bits.as_ptr().cast());
            if mask.is_null() {
                return null_mut();
            }
            let icon = CreateIconIndirect(&ICONINFO {
                fIcon: 1,
                hbmMask: mask,
                hbmColor: self.image,
                ..Default::default()
            });
            DeleteObject(mask);
            icon
        }
    }

    fn px(&self, logical: i32) -> i32 {
        (logical as f32 * self.scale).round() as i32
    }

    pub fn fill(&mut self, bounds: Area, radius: f32, color: u32) {
        let Area(l, t, r, b) = bounds;
        let (l, t, r, b) = (self.px(l), self.px(t), self.px(r), self.px(b));
        let radius = radius * self.scale;
        let (width, height) = (self.w, self.h);
        let pixels = self.pixels();
        for y in t.max(0)..b.min(height) {
            for x in l.max(0)..r.min(width) {
                let dx = (radius - 0.5 - (x - l).min(r - 1 - x) as f32).max(0.);
                let dy = (radius - 0.5 - (y - t).min(b - 1 - y) as f32).max(0.);
                let cover = (radius + 0.5 - (dx * dx + dy * dy).sqrt()).clamp(0., 1.);
                let pixel = &mut pixels[(y * width + x) as usize];
                *pixel = mix(*pixel, color, cover);
            }
        }
    }

    // GDI overwrites alpha while drawing text. Restore opaque pixels inside
    // the card and antialias its border and translucent shadow at native DPI.
    pub fn finish(&mut self, p: Palette) {
        let (w, h, s) = (self.w, self.h, self.scale);
        let pixels = self.pixels();
        for y in 0..h {
            let dy = (24. * s - 0.5 - y.min(h - 1 - y) as f32).max(0.);
            for x in 0..w {
                let px = &mut pixels[(y * w + x) as usize];
                let dx = (24. * s - 0.5 - x.min(w - 1 - x) as f32).max(0.);
                let d = (dx * dx + dy * dy).sqrt() - 16. * s;
                if d <= -1.5 {
                    *px |= 0xff00_0000;
                    continue;
                }
                let edge = mix(*px, p.border, (d + 1.5).clamp(0., 1.));
                let opacity = (0.5 - d).clamp(0., 1.);
                let shadow = 0.14 * (1. - d.max(0.) / (8. * s)).max(0.).powi(2);
                let alpha = ((opacity + (1. - opacity) * shadow) * 255.).round() as u32;
                *px = (alpha << 24) | mix(0, edge, opacity);
            }
        }
    }

    pub fn summary(&self, text: &str, color: u32) -> i32 {
        // At 96 DPI adjacent YaHei strokes can touch. Apply tracking before
        // measuring as well as drawing, then restore it for the controls.
        let spaced = self.scale <= 1. && text.chars().any(|c| matches!(c, '\u{3400}'..='\u{9fff}'));
        let previous = spaced.then(|| unsafe { SetTextCharacterExtra(self.dc, 1) });
        let width = self.label(Area(66, 47, 337, 87), text, 14, color, false);
        if let Some(extra) = previous.filter(|&n| n != i32::MIN) {
            unsafe { SetTextCharacterExtra(self.dc, extra) };
        }
        width
    }

    pub fn label(&self, bounds: Area, text: &str, size: i32, color: u32, center: bool) -> i32 {
        let Area(l, t, r, b) = bounds;
        let mut rect = RECT {
            left: self.px(l),
            top: self.px(t),
            right: self.px(r),
            bottom: self.px(b),
        };
        let name = if crate::locale::language_code() == "zh" {
            "Microsoft YaHei UI"
        } else {
            "Segoe UI"
        };
        unsafe {
            let font = CreateFontW(
                -self.px(size),
                0,
                0,
                0,
                400,
                0,
                0,
                0,
                DEFAULT_CHARSET as u32,
                0,
                0,
                ANTIALIASED_QUALITY as u32,
                0,
                wide(name).as_ptr(),
            );
            if font.is_null() {
                return 0;
            }
            let old = SelectObject(self.dc, font);
            SetTextColor(self.dc, color.swap_bytes() >> 8);
            let mut width = 0;
            let flags =
                DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX | if center { DT_CENTER } else { 0 };
            let lines = if b - t > 36 { 2 } else { 1 };
            let line = (rect.bottom - rect.top) / lines;
            rect.bottom = rect.top + line;
            let mut rest = text;
            for i in 0..lines {
                let max = rect.right - rect.left;
                let (shown, remaining) = fit(self.dc, rest, max, i == lines - 1);
                let mut extent = SIZE::default();
                GetTextExtentPoint32W(self.dc, shown.as_ptr(), shown.len() as i32, &mut extent);
                width = width.max(extent.cx);
                DrawTextW(
                    self.dc,
                    shown.as_ptr(),
                    shown.len() as i32,
                    &mut rect,
                    flags,
                );
                rest = remaining;
                if rest.is_empty() {
                    break;
                }
                rect.top += line;
                rect.bottom += line;
            }
            SelectObject(self.dc, old);
            DeleteObject(font);
            (width as f32 / self.scale).ceil() as i32
        }
    }
}

fn fit(dc: HDC, text: &str, width: i32, last: bool) -> (Vec<u16>, &str) {
    let encoded = text.encode_utf16().collect::<Vec<_>>();
    let available = |w| unsafe {
        let mut fit = 0;
        let mut size = SIZE::default();
        GetTextExtentExPointW(
            dc,
            encoded.as_ptr(),
            encoded.len() as i32,
            w,
            &mut fit,
            null_mut(),
            &mut size,
        );
        fit.max(0) as usize
    };
    let n = available(width);
    if n >= encoded.len() {
        return (encoded, "");
    }
    let n = if last {
        let mut ellipsis = SIZE::default();
        unsafe { GetTextExtentPoint32W(dc, [0x2026u16].as_ptr(), 1, &mut ellipsis) };
        available((width - ellipsis.cx).max(0))
    } else {
        n
    };
    let mut used = 0;
    let mut end = 0;
    for grapheme in text.graphemes(true) {
        used += grapheme.encode_utf16().count();
        if used > n {
            break;
        }
        end += grapheme.len();
    }
    if !last {
        end = wrap_at_word(text, end);
    }
    let mut shown = text[..end].trim_end().encode_utf16().collect::<Vec<_>>();
    if last {
        shown.push(0x2026);
    }
    (shown, text[end..].trim_start())
}

// Wrap ordinary words intact. A single oversized word can still break on
// the last grapheme fitting this line, without leaving the first line empty.
fn wrap_at_word(text: &str, end: usize) -> usize {
    text.split_word_bound_indices()
        .take_while(|(i, _)| *i <= end)
        .last()
        .map_or(end, |(i, _)| if i == 0 { end } else { i })
}

pub(super) fn mix(a: u32, b: u32, t: f32) -> u32 {
    let c = |n: u32| {
        let x = ((a >> n) & 255u32) as f32;
        let y = ((b >> n) & 255u32) as f32;
        ((x + (y - x) * t).round() as u32) << n
    };
    c(16) | c(8) | c(0)
}

impl Drop for Bitmap {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.old);
            DeleteObject(self.image);
            DeleteDC(self.dc);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn han_tracking_only_affects_low_dpi_summary_and_restores_dc() {
        for (scale, text, spaced) in [
            (1., "新建预览", true),
            (1., "Preview", false),
            (2., "新建预览", false),
        ] {
            let bitmap = Bitmap::new(724, 300, scale).unwrap();
            let normal = bitmap.label(Area(66, 47, 337, 87), text, 14, 0, false);
            assert_eq!(bitmap.summary(text, 0), normal + if spaced { 4 } else { 0 });
            assert_eq!(unsafe { GetTextCharacterExtra(bitmap.dc) }, 0);
        }
    }

    #[test]
    fn wraps_words_without_losing_space_in_chinese_or_long_tokens() {
        let text = "Review this request";
        assert_eq!(&text[..wrap_at_word(text, text.len() - 1)], "Review this ");
        assert_eq!(wrap_at_word("alineación", 4), 4);
        assert_eq!(
            wrap_at_word("确定继续吗", "确定继续".len()),
            "确定继续".len()
        );
    }
}
