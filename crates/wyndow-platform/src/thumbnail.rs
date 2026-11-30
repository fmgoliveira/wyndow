//! A live proxy of a window in an overlay: `DwmRegisterThumbnail` (P2).

#![allow(unsafe_code)]

use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::Dwm::{
    DWM_THUMBNAIL_PROPERTIES, DWM_TNP_OPACITY, DWM_TNP_RECTDESTINATION, DWM_TNP_RECTSOURCE,
    DWM_TNP_SOURCECLIENTAREAONLY, DWM_TNP_VISIBLE, DwmRegisterThumbnail, DwmUnregisterThumbnail,
    DwmUpdateThumbnailProperties,
};
use wyndow_core::geom::Rect;

use crate::overlay::Overlay;
use crate::window::{self, Hwnd};

fn win32(rect: Rect) -> RECT {
    RECT {
        left: rect.x,
        top: rect.y,
        right: rect.right(),
        bottom: rect.bottom(),
    }
}

/// Unregistered on drop.
pub struct Thumbnail(isize);

impl Thumbnail {
    pub fn register(overlay: &Overlay, source: Hwnd) -> Option<Thumbnail> {
        Thumbnail::register_into(overlay.window, source)
    }

    pub(crate) fn register_into(destination: HWND, source: Hwnd) -> Option<Thumbnail> {
        // SAFETY: the destination is ours and live; a stale source returns an
        // error.
        match unsafe { DwmRegisterThumbnail(destination, window::raw(source)) } {
            Ok(id) => Some(Thumbnail(id)),
            Err(error) => {
                log::debug!("thumbnail of {:#x}: {error}", source.0);
                None
            }
        }
    }

    /// Draws `source`, a part of the window relative to its window rect, into
    /// `destination`, relative to the overlay.
    pub fn show(&self, destination: Rect, source: Rect, opacity: u8) {
        self.update(DWM_THUMBNAIL_PROPERTIES {
            dwFlags: DWM_TNP_RECTDESTINATION
                | DWM_TNP_RECTSOURCE
                | DWM_TNP_VISIBLE
                | DWM_TNP_OPACITY
                | DWM_TNP_SOURCECLIENTAREAONLY,
            rcDestination: win32(destination),
            rcSource: win32(source),
            opacity,
            fVisible: true.into(),
            fSourceClientAreaOnly: false.into(),
        });
    }

    pub fn hide(&self) {
        self.update(DWM_THUMBNAIL_PROPERTIES {
            dwFlags: DWM_TNP_VISIBLE,
            fVisible: false.into(),
            ..Default::default()
        });
    }

    fn update(&self, properties: DWM_THUMBNAIL_PROPERTIES) {
        // SAFETY: the id is registered until drop.
        if let Err(error) = unsafe { DwmUpdateThumbnailProperties(self.0, &properties) } {
            log::debug!("thumbnail update: {error}");
        }
    }
}

impl Drop for Thumbnail {
    fn drop(&mut self) {
        // SAFETY: the id came from a successful registration.
        let _ = unsafe { DwmUnregisterThumbnail(self.0) };
    }
}
