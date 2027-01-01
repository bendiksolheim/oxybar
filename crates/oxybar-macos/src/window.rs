//! Raw WindowServer windows with a Core Animation layer tree bound through a private CAContext.

use std::collections::HashMap;
use std::ptr;

use objc2::msg_send;
use objc2::rc::Retained;
use objc2::runtime::{AnyClass, AnyObject};
use objc2_core_foundation::{CFArray, CFDictionary, CFNumber, CFRetained, CFString, CGPoint, CGRect, CGSize};
use objc2_core_graphics::CGContext;
use objc2_quartz_core::{CALayer, CATransaction};
use oxybar_core::geometry::Rect;
use oxybar_core::platform::{LayerChange, WindowProps};
use oxybar_core::tree::Id;

use crate::draw::{self, Fonts};
use crate::sys::*;

/// Hidden windows are parked here instead of being ordered out.
const NIRVANA: CGPoint = CGPoint { x: -9999.0, y: -9999.0 };

fn cg(r: Rect) -> CGRect {
    CGRect::new(CGPoint::new(r.x, r.y), CGSize::new(r.width, r.height))
}

fn region(size: CGSize) -> CFRetained<objc2_core_foundation::CFType> {
    let rect = CGRect::new(CGPoint::ZERO, size);
    let mut out: RegionRef = ptr::null();
    unsafe {
        CGSNewRegionWithRect(&rect, &mut out);
        CFRetained::from_raw(ptr::NonNull::new(out as *mut _).expect("CGSNewRegionWithRect"))
    }
}

/// Makes the window's own backing store, which is behind the layers, transparent. The WindowServer
/// replaces it with an opaque white one when the window's shape changes.
fn clear_backing(cid: Cid, wid: Wid, size: CGSize) {
    let context = unsafe { ptr::NonNull::new(SLWindowContextCreate(cid, wid, ptr::null())) };
    let Some(context) = context.map(|c| unsafe { CFRetained::from_raw(c) }) else { return };
    CGContext::clear_rect(Some(&context), CGRect::new(CGPoint::ZERO, size));
    CGContext::flush(Some(&context));
}

fn number_array(values: &[i64]) -> CFRetained<CFArray<CFNumber>> {
    let numbers: Vec<CFRetained<CFNumber>> = values.iter().map(|v| CFNumber::new_i64(*v)).collect();
    let refs: Vec<&CFNumber> = numbers.iter().map(|n| &**n).collect();
    CFArray::from_objects(&refs)
}

/// Creates the private space that keeps sticky windows on every desktop without sliding.
pub fn create_sticky_space(cid: Cid) -> u64 {
    unsafe {
        let space = SLSSpaceCreate(cid, 1, 0);
        SLSSpaceSetAbsoluteLevel(cid, space, 0);
        SLSShowSpaces(cid, number_array(&[space as i64]).as_opaque());
        space
    }
}

pub struct Window {
    pub wid: Wid,
    sid: u32,
    context: Retained<AnyObject>,
    root: Retained<CALayer>,
    layers: HashMap<Id, Retained<CALayer>>,
    props: Option<WindowProps>,
}

impl Window {
    pub fn open(cid: Cid, scale: f64) -> Window {
        unsafe {
            let size = CGSize::new(1.0, 1.0);
            let mut tags: u64 = kCGSExposeFadeTagBit | kCGSPreventsActivationTagBit;
            let mut wid: Wid = 0;
            let shape = region(size);
            SLSNewWindowWithOpaqueShapeAndContext(
                cid,
                kCGBackingStoreBuffered,
                CFRetained::as_ptr(&shape).as_ptr(),
                CGRegionCreateEmptyRegion(),
                WINDOW_OPTIONS,
                &mut tags,
                NIRVANA.x as f32,
                NIRVANA.y as f32,
                TAG_SIZE,
                &mut wid,
                ptr::null_mut(),
            );
            SLSSetWindowResolution(cid, wid, scale);
            SLSSetWindowTags(cid, wid, &mut tags, TAG_SIZE);
            SLSSetWindowOpacity(cid, wid, false);
            let key = CFString::from_static_str("com.apple.WindowShadowDensity");
            let zero = CFNumber::new_i32(0);
            let shadow = CFDictionary::from_slices(&[&*key], &[&*zero]);
            SLSWindowSetShadowProperties(wid, shadow.as_opaque());

            let class = AnyClass::get(c"CAContext").expect("QuartzCore's private CAContext class");
            let context: Retained<AnyObject> =
                msg_send![class, contextWithCGSConnection: cid as u32, options: ptr::null::<AnyObject>()];
            let root = CALayer::new();
            root.setGeometryFlipped(true);
            root.setFrame(CGRect::new(CGPoint::ZERO, size));
            let _: () = msg_send![&context, setLayer: &*root];
            let context_id: u32 = msg_send![&context, contextId];

            let mut sid: u32 = 0;
            SLSAddSurface(cid, wid, &mut sid);
            SLSBindSurface(cid, wid, sid, 0x4, 0, context_id);
            SLSSetSurfaceBounds(cid, wid, sid, CGRect::new(CGPoint::ZERO, size));
            SLSSetSurfaceResolution(cid, wid, sid, scale);
            SLSSetSurfaceOpacity(cid, wid, sid, false);
            SLSOrderSurface(cid, wid, sid, W_ABOVE, 0);
            SLSOrderWindow(cid, wid, W_ABOVE, 0);
            Window { wid, sid, context, root, layers: HashMap::new(), props: None }
        }
    }

    pub fn scale(&self) -> f64 {
        self.props.as_ref().map_or(2.0, |p| p.scale)
    }

    /// Applies frame, alpha, level, blur, visibility and space membership.
    pub fn configure(&mut self, cid: Cid, props: WindowProps, sticky_space: Option<u64>) {
        let old = self.props.take();
        let wid = self.wid;
        unsafe {
            let size = CGSize::new(props.frame.width.max(1.0), props.frame.height.max(1.0));
            let resized =
                old.as_ref().is_none_or(|o| o.frame.width != props.frame.width || o.frame.height != props.frame.height);
            let rescaled = old.as_ref().is_none_or(|o| o.scale != props.scale);
            if resized {
                SLSSetWindowShape(
                    cid,
                    wid,
                    NIRVANA.x as f32,
                    NIRVANA.y as f32,
                    CFRetained::as_ptr(&region(size)).as_ptr(),
                );
                SLSSetSurfaceBounds(cid, wid, self.sid, CGRect::new(CGPoint::ZERO, size));
                self.root.setFrame(CGRect::new(CGPoint::ZERO, size));
            }
            if rescaled {
                SLSSetWindowResolution(cid, wid, props.scale);
                SLSSetSurfaceResolution(cid, wid, self.sid, props.scale);
            }
            if resized || rescaled {
                clear_backing(cid, wid, size);
            }
            if old.as_ref().is_none_or(|o| o.alpha != props.alpha) {
                SLSSetWindowAlpha(cid, wid, props.alpha as f32);
            }
            let origin = if props.visible { cg(props.frame).origin } else { NIRVANA };
            SLSMoveWindow(cid, wid, &origin);
            if old.as_ref().is_none_or(|o| o.level != props.level) {
                SLSSetWindowLevel(cid, wid, props.level);
            }
            if old.as_ref().is_none_or(|o| o.blur_radius != props.blur_radius) {
                SLSSetWindowBackgroundBlurRadius(cid, wid, props.blur_radius.max(0.0) as u32);
            }
            if let (Some(space), true) = (sticky_space, old.as_ref().is_none_or(|o| !o.sticky) && props.sticky) {
                SLSSpaceAddWindowsAndRemoveFromSpaces(cid, space, number_array(&[i64::from(wid)]).as_opaque(), 0x7);
            }
        }
        self.props = Some(props);
    }

    pub fn update_layers(&mut self, changes: Vec<LayerChange>, fonts: &mut Fonts) {
        let scale = self.scale();
        for change in changes {
            match change {
                LayerChange::Remove { key } => {
                    if let Some(layer) = self.layers.remove(&key) {
                        layer.removeFromSuperlayer();
                    }
                }
                LayerChange::Upsert { key, z, frame, ops } => {
                    let layer = self.layers.entry(key).or_insert_with(|| {
                        let l = CALayer::new();
                        self.root.addSublayer(&l);
                        l
                    });
                    layer.setFrame(cg(frame));
                    layer.setZPosition(z as f64);
                    if let Some(ops) = ops {
                        let image = draw::render(&ops, frame, scale, fonts);
                        layer.setContentsScale(scale);
                        unsafe {
                            let contents: Option<&AnyObject> =
                                image.as_ref().map(|i| &*(CFRetained::as_ptr(i).as_ptr() as *const AnyObject));
                            layer.setContents(contents);
                        }
                    }
                }
            }
        }
    }

    pub fn set_tracking(&self, cid: Cid, rects: &[Rect]) {
        unsafe {
            SLSRemoveAllTrackingAreas(cid, self.wid);
            for r in rects {
                SLSAddTrackingRect(cid, self.wid, cg(*r));
            }
        }
    }

    pub fn flush(&self, cid: Cid) {
        unsafe { SLSFlushSurface(cid, self.wid, self.sid, 0) };
    }

    pub fn close(self, cid: Cid) {
        unsafe {
            let _: () = msg_send![&self.context, invalidate];
            SLSRemoveSurface(cid, self.wid, self.sid);
            SLSReleaseWindow(cid, self.wid);
        }
    }
}

/// Runs `f` inside a Core Animation transaction with implicit animations disabled.
pub fn without_animation(f: impl FnOnce()) {
    CATransaction::begin();
    CATransaction::setDisableActions(true);
    f();
    CATransaction::commit();
}
