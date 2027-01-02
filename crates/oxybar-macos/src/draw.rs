//! CoreText measurement and CoreGraphics rendering of the core's draw operations.

use std::collections::HashMap;
use std::ffi::c_void;
use std::ptr;

use objc2_core_foundation::{
    CFAttributedString, CFBoolean, CFDictionary, CFRetained, CFString, CFType, CGAffineTransform, CGFloat, CGPoint,
    CGRect, CGSize,
};
use objc2_core_graphics::{
    CGBitmapContextCreate, CGBitmapContextCreateImage, CGColorSpace, CGContext, CGImage, CGImageAlphaInfo,
    CGImageByteOrderInfo, CGLineCap, CGPath, CGPathDrawingMode,
};
use objc2_core_text::{
    CTFont, CTFontDescriptor, CTLine, kCTFontAttributeName, kCTFontFamilyNameAttribute, kCTFontStyleNameAttribute,
    kCTForegroundColorFromContextAttributeName,
};
use oxybar_core::geometry::Rect;
use oxybar_core::platform::{DrawOp, TextMetrics};
use oxybar_core::style::{Cap, Font};
use oxybar_core::value::Color;

/// Caches CTFonts by their spec string.
#[derive(Default)]
pub struct Fonts {
    cache: HashMap<String, CFRetained<CTFont>>,
}

impl Fonts {
    pub fn get(&mut self, font: &Font) -> CFRetained<CTFont> {
        self.cache
            .entry(font.spec())
            .or_insert_with(|| {
                let family = CFString::from_str(&font.family);
                let style = CFString::from_str(&font.style);
                let keys: [&CFString; 2] = unsafe { [kCTFontFamilyNameAttribute, kCTFontStyleNameAttribute] };
                let values: [&CFString; 2] = [&family, &style];
                let attrs = CFDictionary::from_slices(&keys, &values);
                unsafe {
                    let desc = CTFontDescriptor::with_attributes(attrs.as_opaque());
                    CTFont::with_font_descriptor(&desc, font.size, ptr::null())
                }
            })
            .clone()
    }
}

fn line(font: &CTFont, text: &str) -> CFRetained<CTLine> {
    let string = CFString::from_str(text);
    let keys: [&CFString; 2] = unsafe { [kCTFontAttributeName, kCTForegroundColorFromContextAttributeName] };
    let values: [&CFType; 2] = [font.as_ref(), CFBoolean::new(true).as_ref()];
    let attrs = CFDictionary::from_slices(&keys, &values);
    unsafe {
        let attributed =
            CFAttributedString::new(None, Some(&string), Some(attrs.as_opaque())).expect("attributed string");
        CTLine::with_attributed_string(&attributed)
    }
}

pub fn measure(fonts: &mut Fonts, text: &str, font: &Font) -> TextMetrics {
    let ct = fonts.get(font);
    let l = line(&ct, text);
    let (mut ascent, mut descent, mut leading): (CGFloat, CGFloat, CGFloat) = (0.0, 0.0, 0.0);
    let width = unsafe { l.typographic_bounds(&mut ascent, &mut descent, &mut leading) };
    // An empty line has no ascent; use the font's so fixed-width empty texts still centre.
    if text.is_empty() {
        unsafe {
            ascent = ct.ascent();
            descent = ct.descent();
        }
    }
    TextMetrics { width, ascent, descent }
}

fn cg_rect(r: Rect) -> CGRect {
    CGRect::new(CGPoint::new(r.x, r.y), CGSize::new(r.width, r.height))
}

fn fill_color(ctx: &CGContext, c: Color) {
    let (r, g, b, a) = c.rgba();
    CGContext::set_rgb_fill_color(Some(ctx), r, g, b, a);
}

fn stroke_color(ctx: &CGContext, c: Color) {
    let (r, g, b, a) = c.rgba();
    CGContext::set_rgb_stroke_color(Some(ctx), r, g, b, a);
}

fn rounded(rect: CGRect, radius: f64) -> CFRetained<CGPath> {
    unsafe { CGPath::with_rounded_rect(rect, radius, radius, ptr::null()) }
}

/// Renders draw ops (top-left coordinates, in points) into an image of `size * scale` pixels.
pub fn render(ops: &[DrawOp], size: Rect, scale: f64, fonts: &mut Fonts) -> Option<CFRetained<CGImage>> {
    let w = (size.width * scale).ceil().max(1.0) as usize;
    let h = (size.height * scale).ceil().max(1.0) as usize;
    let space = CGColorSpace::new_device_rgb()?;
    let info = CGImageAlphaInfo::PremultipliedFirst.0 | CGImageByteOrderInfo::Order32Little.0;
    let ctx = unsafe { CGBitmapContextCreate(ptr::null_mut::<c_void>(), w, h, 8, 0, Some(&space), info)? };
    let c = Some(&*ctx);
    // Flip to a top-left origin and scale to points.
    CGContext::translate_ctm(c, 0.0, h as f64);
    CGContext::scale_ctm(c, scale, -scale);
    CGContext::set_text_matrix(c, CGAffineTransform { a: 1.0, b: 0.0, c: 0.0, d: -1.0, tx: 0.0, ty: 0.0 });
    CGContext::set_should_antialias(c, true);

    for op in ops {
        match op {
            DrawOp::Rect { rect, radius, fill, border, border_width } => {
                if fill.is_visible() {
                    fill_color(&ctx, *fill);
                    CGContext::add_path(c, Some(&rounded(cg_rect(*rect), *radius)));
                    CGContext::draw_path(c, CGPathDrawingMode::Fill);
                }
                if border.is_visible() && *border_width > 0.0 {
                    let inset = border_width / 2.0;
                    let r = Rect::new(
                        rect.x + inset,
                        rect.y + inset,
                        rect.width - border_width,
                        rect.height - border_width,
                    );
                    stroke_color(&ctx, *border);
                    CGContext::set_line_width(c, *border_width);
                    CGContext::add_path(c, Some(&rounded(cg_rect(r), (radius - inset).max(0.0))));
                    CGContext::draw_path(c, CGPathDrawingMode::Stroke);
                }
            }
            DrawOp::Arc { center, radius, start, end, width, color, cap } => {
                stroke_color(&ctx, *color);
                CGContext::save_g_state(c);
                CGContext::set_line_width(c, *width);
                CGContext::set_line_cap(
                    c,
                    match cap {
                        Cap::Butt => CGLineCap::Butt,
                        Cap::Round => CGLineCap::Round,
                    },
                );
                // Increasing angles go clockwise, since the context is flipped.
                CGContext::add_arc(c, center.x, center.y, *radius, *start, *end, 0);
                CGContext::draw_path(c, CGPathDrawingMode::Stroke);
                CGContext::restore_g_state(c);
            }
            DrawOp::Text { origin, clip, text, font, color } => {
                let l = line(&fonts.get(font), text);
                CGContext::save_g_state(c);
                CGContext::clip_to_rect(c, cg_rect(*clip));
                fill_color(&ctx, *color);
                CGContext::set_text_position(c, origin.x, origin.y);
                unsafe { l.draw(&ctx) };
                CGContext::restore_g_state(c);
            }
        }
    }
    CGBitmapContextCreateImage(c)
}
