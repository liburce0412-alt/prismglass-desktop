use super::*;
use windows::Win32::{
    Graphics::Imaging::{WICDecodeMetadataCacheOnDemand, WICRect},
    UI::Shell::SHCreateMemStream,
};

const ART: &[u8] = include_bytes!("../assets/garden-atlas.png");

impl Graphics {
    pub(crate) fn draw_garden(
        &self,
        theme: Theme,
        plant: usize,
        stage: usize,
        decor: usize,
        rect: D2D_RECT_F,
    ) -> Result<()> {
        let index = ((usize::from(theme == Theme::Astro) * 6 + plant.min(5)) * 4 + stage.min(3))
            * 3
            + decor.min(2);
        let mut cache = self.garden.borrow_mut();
        if cache.as_ref().is_none_or(|(key, _)| *key != index) {
            // Upload only the current plant and growth stage to the GPU.
            let bitmap = unsafe {
                let factory: IWICImagingFactory =
                    CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
                let stream = SHCreateMemStream(Some(ART)).ok_or("无法读取生态瓶贴图")?;
                let decoder = factory.CreateDecoderFromStream(
                    &stream,
                    std::ptr::null(),
                    WICDecodeMetadataCacheOnDemand,
                )?;
                let clip = factory.CreateBitmapClipper()?;
                let frame = decoder.GetFrame(0)?;
                clip.Initialize(
                    &frame,
                    &WICRect {
                        X: (index as i32 % 12) * 184,
                        Y: (index as i32 / 12) * 218,
                        Width: 184,
                        Height: 218,
                    },
                )?;
                let converted = factory.CreateFormatConverter()?;
                converted.Initialize(
                    &clip,
                    &GUID_WICPixelFormat32bppPBGRA,
                    WICBitmapDitherTypeNone,
                    None::<&IWICPalette>,
                    0.,
                    WICBitmapPaletteTypeCustom,
                )?;
                self.d2d.CreateBitmapFromWicBitmap(&converted, None)?
            };
            *cache = Some((index, bitmap));
        }
        if let Some((_, bitmap)) = cache.as_ref() {
            unsafe {
                self.d2d.DrawBitmap(
                    bitmap,
                    Some(&rect),
                    1.,
                    D2D1_INTERPOLATION_MODE_LINEAR,
                    None,
                    None,
                );
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sheet_contains_every_garden_state() {
        let mut reader = png::Decoder::new(std::io::Cursor::new(ART))
            .read_info()
            .unwrap();
        let mut rgba = vec![0; reader.output_buffer_size().unwrap()];
        let info = reader.next_frame(&mut rgba).unwrap();
        assert_eq!(
            (info.width, info.height, info.color_type),
            (184 * 12, 218 * 12, png::ColorType::Rgba)
        );
        for row in 0usize..12 {
            for col in 0usize..12 {
                let alpha = |x: usize, y: usize| {
                    rgba[((row * 218 + y) * info.width as usize + col * 184 + x) * 4 + 3]
                };
                assert_eq!(alpha(0, 0), 0);
                assert!((60..180).any(|y| alpha(90, y) >= 140));
            }
        }
    }
}
