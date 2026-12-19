//! Mirror the host's existing per-display live glass selection in the WebGL
//! editor. The page receives only its own viewport and never a writable buffer.
use super::*;
use crate::graphics::{GlassRegion, Target};
use webview2_com::Microsoft::Web::WebView2::Win32::{
    COREWEBVIEW2_SHARED_BUFFER_ACCESS_READ_ONLY, ICoreWebView2Environment12,
    ICoreWebView2SharedBuffer,
};
use windows::{Win32::Graphics::Direct3D11::ID3D11Texture2D, core::Interface};

struct Frame {
    shared: ICoreWebView2SharedBuffer,
    target: Target,
    staging: ID3D11Texture2D,
    pixels: Vec<u8>,
    bounds: RECT,
    generation: u64,
    display: String,
    sent: Instant,
    waiting: bool,
}

impl Drop for Frame {
    fn drop(&mut self) {
        let _ = unsafe { self.shared.Close() };
    }
}

#[derive(Default)]
pub(super) struct Backdrop {
    frame: Option<Frame>,
    serial: u64,
    retry: Option<Instant>,
    pub(super) error: Option<String>,
}

impl Backdrop {
    pub(super) fn stop(&mut self, browser: &Browser) -> Result<()> {
        if self.frame.take().is_some() {
            browser.send(json!({"type":"optical-layout","active":false,"sources":[]}))?;
        }
        self.retry = None;
        self.error = None;
        Ok(())
    }

    pub(super) fn acknowledge(&mut self, serial: &str) {
        if serial.parse::<u64>() == Ok(self.serial)
            && let Some(frame) = self.frame.as_mut()
        {
            frame.waiting = false;
        }
    }

    pub(super) fn refresh(
        &mut self,
        browser: &Browser,
        host: &Host<'_>,
        screen: &Screen,
        now: Instant,
    ) -> Result<()> {
        if !host.appearance.live
            || host.reduced
            || !host.display_awake
            || !on_input_desktop()
            || (screen.glass_dynamic.is_none() && screen.glass_foreground.is_none())
        {
            return self.stop(browser);
        }
        if self.retry.is_some_and(|due| now < due) {
            return Ok(());
        }
        if let Err(error) = self.publish(browser, host, screen, now) {
            // A missing shared buffer interface or transient GPU error must not
            // tear down the user's settings window. Continue on static glass.
            self.stop(browser)?;
            self.error = Some(format!("工作台使用静态玻璃 · {error}"));
            self.retry = Some(now + Duration::from_secs(5));
        }
        Ok(())
    }

    fn publish(
        &mut self,
        browser: &Browser,
        host: &Host<'_>,
        screen: &Screen,
        now: Instant,
    ) -> Result<()> {
        let bounds = browser.bounds();
        let (w, h) = size(bounds);
        let clip = screen.display.bounds;
        if w == 0
            || h == 0
            || u64::from(w) * u64::from(h) > 16_777_216
            || bounds.left < clip.left
            || bounds.right > clip.right
            || bounds.top < clip.top
            || bounds.bottom > clip.bottom
        {
            return self.stop(browser);
        }
        if let Some(frame) = &self.frame {
            let elapsed = now.saturating_duration_since(frame.sent);
            if elapsed < Duration::from_millis(33) {
                return Ok(());
            }
            if frame.waiting {
                if elapsed < Duration::from_millis(950) {
                    return Ok(());
                }
                // No acknowledgement: discard the old mapping, never write to
                // the buffer that Chromium may still be uploading.
                self.stop(browser)?;
            } else if frame.bounds == bounds
                && frame.display == screen.display.id
                && frame.generation == screen.glass_generation
            {
                return Ok(());
            } else if (frame.target.width, frame.target.height) != (w, h)
                || frame.display != screen.display.id
            {
                self.stop(browser)?;
            }
        }
        let first = self.frame.is_none();
        let view = browser.shared_view()?;
        let gfx = &host.graphics;
        if first {
            let target = gfx.target(w, h)?;
            let staging = gfx.capture_buffer(&target)?;
            let environment: ICoreWebView2Environment12 = unsafe { view.Environment()? }.cast()?;
            let shared =
                unsafe { environment.CreateSharedBuffer(u64::from(w) * u64::from(h) * 4)? };
            self.frame = Some(Frame {
                shared,
                target,
                staging,
                pixels: Vec::new(),
                bounds,
                generation: 0,
                display: screen.display.id.clone(),
                sent: now,
                waiting: false,
            });
            browser.send(
                json!({"type":"optical-layout","active":true,"width":w,"height":h,
                "sources":[{"id":"workspace","x":0,"y":0,"w":w,"h":h}]}),
            )?;
        }
        let frame = self.frame.as_mut().unwrap();
        let mut sample = screen.window_glass(bounds, host.theme);
        sample.strength = 0.;
        sample.opacity = 1.;
        gfx.draw_glass_layer(
            &frame.target,
            &sample,
            &[GlassRegion::rounded(
                [-12., -12., w as f32 + 24., h as f32 + 24.],
                0.,
            )],
        )?;
        gfx.read_pixels(&frame.target, &frame.staging, &mut frame.pixels)?;
        self.serial = self.serial.wrapping_add(1).max(1);
        let data = json!({"type":"optical-frame","serial":self.serial,"id":"workspace","width":w,"height":h});
        unsafe {
            let mut capacity = 0;
            frame.shared.Size(&mut capacity)?;
            let mut target = std::ptr::null_mut();
            frame.shared.Buffer(&mut target)?;
            if target.is_null() || capacity != frame.pixels.len() as u64 {
                return Err("无效的工作台玻璃缓冲区".into());
            }
            std::ptr::copy_nonoverlapping(frame.pixels.as_ptr(), target, frame.pixels.len());
            if first {
                view.PostSharedBufferToScript(
                    &frame.shared,
                    COREWEBVIEW2_SHARED_BUFFER_ACCESS_READ_ONLY,
                    &HSTRING::from(data.to_string()),
                )?;
            } else {
                browser.send(data)?;
            }
        }
        frame.waiting = true;
        frame.generation = screen.glass_generation;
        frame.bounds = bounds;
        frame.sent = now;
        self.error = None;
        self.retry = None;
        Ok(())
    }
}
