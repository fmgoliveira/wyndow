//! The two ways of drawing a live proxy of a window into the overlay.
//!
//! A: `DwmRegisterThumbnail`, updated by this thread every compositor frame.
//! B: `DwmpCreateSharedThumbnailVisual` (dwmapi ordinal 147) in a
//! DirectComposition tree, animated by DWM with no per-frame work here.

use std::ffi::c_void;
use std::ptr::null_mut;
use std::time::Duration;

use spike_hooks::sys;
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::DirectComposition::*;
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
use windows::core::{Error, HRESULT, Interface, PCSTR, Result, w};

use crate::overlay::{drain_messages, wait};
use crate::spring::{self, Leg, Rect};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Variant {
    A,
    B,
}

const ORDINAL_CREATE_SHARED_THUMBNAIL_VISUAL: usize = 147;

/// The flag value public samples of this undocumented call pass for a window.
const SHARED_THUMBNAIL_FLAGS: u32 = 2;

type CreateSharedThumbnailVisual = unsafe extern "system" fn(
    HWND,
    HWND,
    u32,
    *const DWM_THUMBNAIL_PROPERTIES,
    *mut c_void,
    *mut *mut c_void,
    *mut isize,
) -> HRESULT;

/// Rect in overlay coordinates to a Win32 RECT.
fn win32(rect: Rect) -> RECT {
    let [x, y, w, h] = rect;
    RECT {
        left: x.round() as i32,
        top: y.round() as i32,
        right: (x + w).round() as i32,
        bottom: (y + h).round() as i32,
    }
}

fn properties(destination: RECT, source: RECT) -> DWM_THUMBNAIL_PROPERTIES {
    DWM_THUMBNAIL_PROPERTIES {
        dwFlags: DWM_TNP_RECTDESTINATION
            | DWM_TNP_RECTSOURCE
            | DWM_TNP_VISIBLE
            | DWM_TNP_OPACITY
            | DWM_TNP_SOURCECLIENTAREAONLY,
        rcDestination: destination,
        rcSource: source,
        opacity: 255,
        fVisible: true.into(),
        fSourceClientAreaOnly: false.into(),
    }
}

/// One shared thumbnail visual and the DirectComposition tree it hangs in.
pub struct Shared {
    overlay: HWND,
    window: HWND,
    device: IDCompositionDesktopDevice,
    _target: IDCompositionTarget,
    root: IDCompositionVisual2,
    visual: IDCompositionVisual,
    id: isize,
    scale: IDCompositionScaleTransform,
    /// The size the shared visual was created with; scale 1.
    natural: [f64; 2],
    shown: Rect,
}

/// Creates a shared thumbnail visual of `source` of `window`. Its source rect is
/// fixed for life: `DwmUpdateThumbnailProperties` rejects the returned id.
fn shared_visual(
    device: &IDCompositionDesktopDevice,
    overlay: HWND,
    window: HWND,
    source: RECT,
    natural: [f64; 2],
) -> Result<(IDCompositionVisual, isize)> {
    // SAFETY: the ordinal and signature are the ones published by third
    // parties; every out pointer is checked before use.
    unsafe {
        let dwmapi = GetModuleHandleW(w!("dwmapi.dll"))?;
        let address = GetProcAddress(
            dwmapi,
            PCSTR(ORDINAL_CREATE_SHARED_THUMBNAIL_VISUAL as *const u8),
        )
        .ok_or_else(Error::from_thread)?;
        let create: CreateSharedThumbnailVisual = std::mem::transmute(address);

        let initial = properties(win32([0.0, 0.0, natural[0], natural[1]]), source);
        let mut raw = null_mut();
        let mut id = 0;
        create(
            overlay,
            window,
            SHARED_THUMBNAIL_FLAGS,
            &initial,
            device.as_raw(),
            &mut raw,
            &mut id,
        )
        .ok()?;
        if raw.is_null() {
            return Err(Error::from_thread());
        }
        let unknown = windows::core::IUnknown::from_raw(raw);
        Ok((unknown.cast()?, id))
    }
}

pub enum Proxy {
    Thumbnail {
        id: isize,
        source: RECT,
        shown: Rect,
    },
    Visual(Shared),
}

impl Proxy {
    /// Shows a proxy of `window` at `at`. `source` is the part of the window to
    /// show, `natural` the size variant B renders it at.
    pub fn new(
        variant: Variant,
        overlay: HWND,
        window: HWND,
        source: RECT,
        at: Rect,
        natural: [f64; 2],
    ) -> Result<Self> {
        let mut proxy = match variant {
            Variant::A => {
                // SAFETY: both windows are live; the id is released in Drop.
                let id = unsafe { DwmRegisterThumbnail(overlay, window)? };
                Self::Thumbnail {
                    id,
                    source,
                    shown: at,
                }
            }
            Variant::B => {
                // SAFETY: DirectComposition setup on a window of this thread.
                unsafe {
                    // No rendering device: the tree only holds DWM's visual.
                    let device: IDCompositionDesktopDevice =
                        DCompositionCreateDevice2(None::<&windows::core::IUnknown>)?;
                    let target = device.CreateTargetForHwnd(overlay, true)?;
                    let root = device.CreateVisual()?;
                    target.SetRoot(&root)?;
                    let (visual, id) = shared_visual(&device, overlay, window, source, natural)?;
                    let scale = device.CreateScaleTransform()?;
                    visual.SetTransform(&scale)?;
                    root.AddVisual(&visual, true, None)?;
                    Self::Visual(Shared {
                        overlay,
                        window,
                        device,
                        _target: target,
                        root,
                        visual,
                        id,
                        scale,
                        natural,
                        shown: at,
                    })
                }
            }
        };
        proxy.show(at)?;
        Ok(proxy)
    }

    /// Puts the proxy at `at`, without animating.
    pub fn show(&mut self, at: Rect) -> Result<()> {
        match self {
            Self::Thumbnail { id, source, shown } => {
                *shown = at;
                // SAFETY: `id` is a live thumbnail.
                unsafe { DwmUpdateThumbnailProperties(*id, &properties(win32(at), *source)) }
            }
            Self::Visual(s) => {
                s.shown = at;
                // SAFETY: calls on live DirectComposition objects.
                unsafe {
                    s.visual.SetOffsetX2(at[0] as f32)?;
                    s.visual.SetOffsetY2(at[1] as f32)?;
                    s.scale.SetScaleX2((at[2] / s.natural[0]) as f32)?;
                    s.scale.SetScaleY2((at[3] / s.natural[1]) as f32)?;
                    s.device.Commit()
                }
            }
        }
    }

    /// The window was resized: show the new part of it, stretched as before.
    /// B has to swap in a new shared visual.
    pub fn set_source(&mut self, new: RECT) -> Result<()> {
        match self {
            Self::Thumbnail { source, shown, .. } => {
                *source = new;
                let at = *shown;
                self.show(at)
            }
            Self::Visual(s) => {
                let (visual, id) = shared_visual(&s.device, s.overlay, s.window, new, s.natural)?;
                // SAFETY: calls on live DirectComposition objects. The swap
                // is committed once, by `show` below.
                unsafe {
                    visual.SetTransform(&s.scale)?;
                    s.root.RemoveVisual(&s.visual)?;
                    s.root.AddVisual(&visual, true, None)?;
                }
                let old = std::mem::replace(&mut s.id, id);
                s.visual = visual;
                let at = s.shown;
                self.show(at)?;
                self.flush()?;
                // SAFETY: `old` is the thumbnail of the visual just removed.
                unsafe { DwmUnregisterThumbnail(old) }
            }
        }
    }

    /// Waits until what was just set is on screen.
    pub fn flush(&self) -> Result<()> {
        // SAFETY: plain calls on live objects.
        unsafe {
            if let Self::Visual(s) = self {
                s.device.WaitForCommitCompletion()?;
            }
            DwmFlush()
        }
    }

    /// Runs the legs to the end. Returns the number of compositor frames this
    /// thread was late for (variant A only; B does nothing per frame).
    pub fn animate(&mut self, legs: &[Leg]) -> Result<u32> {
        let total = spring::total(legs);
        match self {
            Self::Thumbnail { .. } => {
                let frequency = sys::qpc_frequency() as f64;
                let period = frame_period_seconds()?;
                let start = sys::qpc();
                let mut last = start;
                let mut late = 0;
                loop {
                    // SAFETY: no extra handles; 100 ms guards against a clock
                    // that stops (display off).
                    unsafe { DCompositionWaitForCompositorClock(None, 100) };
                    let now = sys::qpc();
                    let since_last = (now - last) as f64 / frequency;
                    if last != start && since_last > period * 1.5 {
                        late += (since_last / period).round() as u32 - 1;
                    }
                    last = now;
                    let t = (now - start) as f64 / frequency;
                    self.show(spring::sample(legs, t))?;
                    drain_messages();
                    if t >= total {
                        return Ok(late);
                    }
                }
            }
            Self::Visual(s) => {
                // SAFETY: calls on live DirectComposition objects.
                unsafe {
                    let [x, y, w, h] = [
                        animation(&s.device, legs, 0, 1.0)?,
                        animation(&s.device, legs, 1, 1.0)?,
                        animation(&s.device, legs, 2, 1.0 / s.natural[0])?,
                        animation(&s.device, legs, 3, 1.0 / s.natural[1])?,
                    ];
                    s.visual.SetOffsetX(&x)?;
                    s.visual.SetOffsetY(&y)?;
                    s.scale.SetScaleX(&w)?;
                    s.scale.SetScaleY(&h)?;
                    s.device.Commit()?;
                }
                s.shown = spring::sample(legs, total);
                wait(Duration::from_secs_f64(total + 0.05));
                Ok(0)
            }
        }
    }
}

impl Drop for Proxy {
    fn drop(&mut self) {
        let id = match self {
            Self::Thumbnail { id, .. } => *id,
            Self::Visual(s) => s.id,
        };
        // SAFETY: `id` came from a successful registration.
        let _ = unsafe { DwmUnregisterThumbnail(id) };
    }
}

/// Component `i` of the legs as cubic segments of about 8 ms (Hermite, from the
/// spring's value and velocity), multiplied by `factor`.
fn animation(
    device: &IDCompositionDesktopDevice,
    legs: &[Leg],
    i: usize,
    factor: f64,
) -> Result<IDCompositionAnimation> {
    // SAFETY: calls on a live animation object.
    unsafe {
        let animation = device.CreateAnimation()?;
        let mut begin = 0.0;
        for leg in legs {
            let steps = (leg.duration / 0.008).ceil() as u32;
            let h = leg.duration / f64::from(steps);
            for step in 0..steps {
                let t = f64::from(step) * h;
                let (p0, v0) = leg.at(i, t);
                let (p1, v1) = leg.at(i, t + h);
                animation.AddCubic(
                    begin + t,
                    (p0 * factor) as f32,
                    (v0 * factor) as f32,
                    ((3.0 * (p1 - p0) / h - 2.0 * v0 - v1) / h * factor) as f32,
                    ((2.0 * (p0 - p1) / h + v0 + v1) / (h * h) * factor) as f32,
                )?;
            }
            begin += leg.duration;
        }
        let end = legs.last().map_or(0.0, |l| l.to[i]);
        animation.End(begin, (end * factor) as f32)?;
        Ok(animation)
    }
}

pub fn frame_period_seconds() -> Result<f64> {
    let mut timing = DWM_TIMING_INFO {
        cbSize: size_of::<DWM_TIMING_INFO>() as u32,
        ..Default::default()
    };
    // SAFETY: `cbSize` is set; a null window asks for the desktop.
    unsafe { DwmGetCompositionTimingInfo(HWND::default(), &mut timing)? };
    let period = timing.qpcRefreshPeriod;
    Ok(period as f64 / sys::qpc_frequency() as f64)
}
