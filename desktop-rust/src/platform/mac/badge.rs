//! Native, scale-independent menu bar artwork. Generate two cached frames
//! only when a reminder changes. No database reads or decoding during a pulse.
use super::*;
use crate::store::tray::Badge;
use objc2::runtime::{AnyObject, Bool};
use objc2_app_kit::{
    NSBezierPath, NSColor, NSFont, NSFontAttributeName, NSFontWeightSemibold,
    NSForegroundColorAttributeName, NSStringDrawing,
};
use objc2_foundation::{NSDictionary, NSPoint, NSRect};

fn rect(x: f64, y: f64, width: f64, height: f64) -> NSRect {
    NSRect::new(NSPoint::new(x, y), NSSize::new(width, height))
}

pub(super) fn frame(
    panda: &Retained<NSImage>,
    badges: &[Badge],
    alternate: bool,
) -> Retained<NSImage> {
    let panda = panda.clone();
    // SAFETY: AppKit supplies the font weight and keys. The values below
    // are NSFont and NSColor respectively, as required by NSStringDrawing.
    let attrs: Retained<NSDictionary<NSString, AnyObject>> = unsafe {
        let font = NSFont::monospacedDigitSystemFontOfSize_weight(13., NSFontWeightSemibold);
        NSDictionary::from_slices(
            &[NSFontAttributeName, NSForegroundColorAttributeName],
            &[&*font, &*NSColor::whiteColor()],
        )
    };
    let mut width = 0.;
    let mut parts = Vec::new();
    for (i, badge) in badges.iter().take(4).enumerate() {
        let overflow = i == 3 && badges.len() > 4;
        let count = if overflow {
            "…".into()
        } else {
            tray_menu::mac_badge(badge.count, "zh").0
        };
        let text = NSString::from_str(&count);
        // SAFETY: attrs contains only the two typed AppKit attributes above.
        let size = unsafe { text.sizeWithAttributes(Some(&attrs)) };
        let inset = if i == 0 { 31. } else { 5. };
        let w = (inset + size.width.ceil() + if i == 0 { 8. } else { 5. }).max(20.);
        let rgb = if overflow { 0x666666 } else { badge.rgb };
        let alpha = if alternate && badge.pulse { 0.72 } else { 1. };
        let fill = NSColor::colorWithSRGBRed_green_blue_alpha(
            f64::from(rgb >> 16) / 255.,
            f64::from(rgb >> 8 & 255) / 255.,
            f64::from(rgb & 255) / 255.,
            alpha,
        );
        let origin = NSPoint::new(width + inset, ((22. - size.height) * 0.5).round());
        parts.push((rect(width, 1., w, 20.), fill, text, origin));
        width += w + 2.;
    }
    let draw = block2::RcBlock::new(move |_: NSRect| -> Bool {
        for (bounds, color, text, origin) in &parts {
            color.setFill();
            NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(*bounds, 10., 10.).fill();
            // SAFETY: the drawing handler retains the typed attributes above.
            unsafe {
                text.drawAtPoint_withAttributes(*origin, Some(&attrs));
            }
        }
        panda.drawInRect(rect(5., 0., 22., 22.));
        Bool::YES
    });
    NSImage::imageWithSize_flipped_drawingHandler(NSSize::new(width - 2., 22.), false, &draw)
}
