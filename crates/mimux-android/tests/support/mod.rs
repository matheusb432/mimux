pub mod http_request;
pub mod relay_fixture;
pub mod samples;

use std::{fs::File, io::BufWriter, ops::Range, path::Path, rc::Rc};

use anyhow::{Context as _, bail};
use slint::{
    PhysicalSize, PlatformError, Rgb8Pixel,
    platform::{
        Platform, WindowAdapter, WindowEvent,
        software_renderer::{MinimalSoftwareWindow, RepaintBufferType},
    },
};

/// A picture of a screen, row by row.
#[derive(PartialEq)]
pub struct Frame {
    width: u32,
    height: u32,
    pixels: Vec<Rgb8Pixel>,
}

impl Frame {
    /// Decodes an 8-bit RGB or RGBA PNG, such as Android's `screencap -p` writes.
    pub fn from_png(bytes: &[u8]) -> anyhow::Result<Self> {
        let mut reader = png::Decoder::new(std::io::Cursor::new(bytes)).read_info()?;
        let mut buffer = vec![
            0;
            reader
                .output_buffer_size()
                .context("the PNG is too large")?
        ];
        let info = reader.next_frame(&mut buffer)?;
        let channels = match (info.color_type, info.bit_depth) {
            (png::ColorType::Rgb, png::BitDepth::Eight) => 3,
            (png::ColorType::Rgba, png::BitDepth::Eight) => 4,
            other => bail!("the PNG is {other:?}, not 8-bit RGB or RGBA"),
        };
        let pixels = buffer[..info.buffer_size()]
            .chunks_exact(channels)
            .map(|pixel| Rgb8Pixel::new(pixel[0], pixel[1], pixel[2]))
            .collect();
        Ok(Self {
            width: info.width,
            height: info.height,
            pixels,
        })
    }

    pub fn write_png(&self, path: &Path) -> anyhow::Result<()> {
        let file = BufWriter::new(File::create(path)?);
        let mut encoder = png::Encoder::new(file, self.width, self.height);
        encoder.set_color(png::ColorType::Rgb);
        encoder.set_depth(png::BitDepth::Eight);
        let bytes = self
            .pixels
            .iter()
            .flat_map(|pixel| [pixel.r, pixel.g, pixel.b])
            .collect::<Vec<_>>();
        encoder.write_header()?.write_image_data(&bytes)?;
        Ok(())
    }

    pub fn height(&self) -> u32 {
        self.height
    }

    /// The percentage, rounded down, of the pixels in `rows` whose every channel lies between
    /// those of `one` and `other`, give or take `tolerance`, as a vertical gradient between the
    /// two draws them.
    pub fn percent_between(
        &self,
        one: Rgb8Pixel,
        other: Rgb8Pixel,
        tolerance: u8,
        rows: Range<u32>,
    ) -> usize {
        let within = |value: u8, one: u8, other: u8| {
            (one.min(other).saturating_sub(tolerance)..=one.max(other).saturating_add(tolerance))
                .contains(&value)
        };
        let width = self.width as usize;
        let band = &self.pixels[rows.start as usize * width..rows.end as usize * width];
        let matching = band
            .iter()
            .filter(|pixel| {
                within(pixel.r, one.r, other.r)
                    && within(pixel.g, one.g, other.g)
                    && within(pixel.b, one.b, other.b)
            })
            .count();
        matching * 100 / band.len().max(1)
    }
}

/// Slint's platform for this process, whose one window Slint's software renderer draws into
/// memory.
pub struct SoftwareScreen {
    window: Rc<MinimalSoftwareWindow>,
}

impl SoftwareScreen {
    pub fn install(size: PhysicalSize, scale_factor: f32) -> anyhow::Result<Self> {
        let window = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
        window.set_size(size);
        window.dispatch_event(WindowEvent::ScaleFactorChanged { scale_factor });
        slint::platform::set_platform(Box::new(SoftwarePlatform {
            window: window.clone(),
        }))?;
        Ok(Self { window })
    }

    pub fn draw(&self) -> Frame {
        slint::platform::update_timers_and_animations();
        let size = self.window.size();
        let mut pixels = vec![Rgb8Pixel::default(); size.width as usize * size.height as usize];
        self.window.request_redraw();
        self.window.draw_if_needed(|renderer| {
            renderer.render(&mut pixels, size.width as usize);
        });
        Frame {
            width: size.width,
            height: size.height,
            pixels,
        }
    }
}

struct SoftwarePlatform {
    window: Rc<MinimalSoftwareWindow>,
}

impl Platform for SoftwarePlatform {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, PlatformError> {
        Ok(self.window.clone())
    }
}
