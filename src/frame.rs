//! Rendered RGBA frames and PNG output.
//!
//! To compare a panel while ignoring its clock, crop both frames and mask
//! the clock using coordinates relative to the panel:
//!
//! ```
//! use slint_snapshot::{RenderedFrame, comparison::{compare, ComparisonPolicy}};
//! use slint_snapshot::frame::{InvalidRegion, PixelRect};
//!
//! fn panel_matches(expected: &RenderedFrame, actual: &RenderedFrame) -> Result<bool, InvalidRegion> {
//!     let panel = PixelRect::new(20, 30, 320, 180);
//!     let clock = PixelRect::new(240, 0, 80, 24);
//!     let a = expected.crop(panel)?.masked(&[clock])?;
//!     let b = actual.crop(panel)?.masked(&[clock])?;
//!     Ok(compare((&a).into(), (&b).into(), ComparisonPolicy::Exact).is_match())
//! }
//! ```

use std::error::Error as StdError;
use std::fmt;
use std::fs;
use std::io;
use std::ops::Range;
use std::path::{Path, PathBuf};

use slint::{Rgba8Pixel, SharedPixelBuffer};

use crate::png_codec;

/// A rectangle of physical pixels, relative to the top-left of a frame.
///
/// The right and bottom edges are exclusive. This differs from the logical
/// coordinates reported by [`crate::interaction::Element::bounds`].
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PixelRect {
    /// Left edge in pixels.
    pub x: u32,
    /// Top edge in pixels.
    pub y: u32,
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
}

impl PixelRect {
    pub(crate) fn intersects(self, other: Self) -> bool {
        let overlaps = |x: u32, w: u32, x2: u32, w2: u32| {
            x.max(x2) < x.saturating_add(w).min(x2.saturating_add(w2))
        };
        overlaps(self.x, self.width, other.x, other.width)
            && overlaps(self.y, self.height, other.y, other.height)
    }

    /// Describes a rectangle. Frame operations validate it against their dimensions.
    #[must_use]
    pub const fn new(x: u32, y: u32, width: u32, height: u32) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }

    fn rows(
        self,
        frame_size: (u32, u32),
    ) -> Result<impl Iterator<Item = Range<usize>>, InvalidRegion> {
        if self.width == 0
            || self.height == 0
            || self.width > frame_size.0.saturating_sub(self.x)
            || self.height > frame_size.1.saturating_sub(self.y)
        {
            return Err(InvalidRegion {
                region: self,
                frame_size,
            });
        }
        // Once contained, all offsets fit the frame's existing pixel slice.
        Ok((self.y..self.y + self.height).map(move |y| {
            let start = y as usize * frame_size.0 as usize + self.x as usize;
            start..start + self.width as usize
        }))
    }
}

/// A crop or mask was empty or extended outside the frame.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct InvalidRegion {
    /// Requested rectangle.
    pub region: PixelRect,
    /// Frame width and height in physical pixels.
    pub frame_size: (u32, u32),
}

impl fmt::Display for InvalidRegion {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "expected a non-empty region inside a {}x{} frame, received {:?}",
            self.frame_size.0, self.frame_size.1, self.region
        )
    }
}

impl StdError for InvalidRegion {}

/// A rendered Slint frame in eight-bit RGBA channel order.
///
/// The frame is the reusable boundary between Slint and image tools, snapshot
/// tests, encoders, and file exporters.
#[derive(Clone, Debug)]
pub struct RenderedFrame {
    pixels: SharedPixelBuffer<Rgba8Pixel>,
}

impl RenderedFrame {
    pub(crate) fn from_pixels(pixels: SharedPixelBuffer<Rgba8Pixel>) -> Self {
        Self { pixels }
    }

    /// Returns the physical width and height in pixels.
    #[must_use]
    pub fn dimensions(&self) -> (u32, u32) {
        (self.width(), self.height())
    }

    /// Returns the physical width in pixels.
    #[must_use]
    pub fn width(&self) -> u32 {
        self.pixels.width()
    }

    /// Returns the physical height in pixels.
    #[must_use]
    pub fn height(&self) -> u32 {
        self.pixels.height()
    }

    /// Returns tightly packed RGBA bytes in row-major order.
    #[must_use]
    pub fn rgba8(&self) -> &[u8] {
        self.pixels.as_bytes()
    }

    /// Returns the specified region as a tightly packed frame.
    ///
    /// Crop both inputs before [comparing](crate::comparison::compare) to
    /// restrict comparison to a region. Difference bounds are then relative
    /// to the cropped frame's top-left corner.
    ///
    /// # Errors
    ///
    /// Returns [`InvalidRegion`] if the region is empty or not fully inside the frame.
    pub fn crop(&self, region: PixelRect) -> Result<Self, InvalidRegion> {
        let rows = region.rows(self.dimensions())?;
        if (region.width, region.height) == self.dimensions() {
            return Ok(self.clone());
        }
        let mut pixels = SharedPixelBuffer::new(region.width, region.height);
        let output = pixels
            .make_mut_slice()
            .chunks_exact_mut(region.width as usize);
        for (dest, range) in output.zip(rows) {
            dest.copy_from_slice(&self.pixels.as_slice()[range]);
        }
        Ok(Self::from_pixels(pixels))
    }

    /// Returns a copy with the given regions filled with transparent black.
    ///
    /// Apply the same physical rectangles to both inputs. For moving content,
    /// cover all expected positions on both frames. When adding or changing
    /// masks, review and explicitly update existing baselines: this operation
    /// only modifies the returned frame, not previously saved PNGs.
    ///
    /// Masked pixels compare as equal but still count toward the total image
    /// size. Regions may overlap.
    ///
    /// # Errors
    ///
    /// Returns [`InvalidRegion`] for the first empty or out-of-bounds rectangle.
    pub fn masked(&self, regions: &[PixelRect]) -> Result<Self, InvalidRegion> {
        let mut result = self.clone();
        for region in regions {
            let rows = region.rows(self.dimensions())?;
            let pixels = result.pixels.make_mut_slice();
            for range in rows {
                pixels[range].fill(Rgba8Pixel::new(0, 0, 0, 0));
            }
        }
        Ok(result)
    }

    /// Encodes this frame as an in-memory RGBA8 PNG.
    ///
    /// # Errors
    ///
    /// Returns an error when the PNG encoder rejects the frame.
    pub fn encode_png(&self) -> Result<Vec<u8>, FrameEncodeError> {
        png_codec::encode_rgba8(self.width(), self.height(), self.rgba8())
            .map_err(FrameEncodeError::new)
    }

    /// Encodes this frame and writes it to a PNG file.
    ///
    /// Missing parent directories are created after the frame has been encoded.
    /// This general export helper does not promise an atomic file replacement;
    /// baseline updates in the testing layer use a separate atomic store.
    ///
    /// # Errors
    ///
    /// Returns an error for a non-PNG output path, PNG encoding failure,
    /// directory creation failure, or file write failure.
    pub fn write_png(&self, output: &Path) -> Result<(), FrameWriteError> {
        let is_png = output
            .extension()
            .and_then(|extension| extension.to_str())
            .is_some_and(|extension| extension.eq_ignore_ascii_case("png"));
        if !is_png {
            return Err(FrameWriteError::InvalidOutputExtension {
                path: output.to_path_buf(),
            });
        }

        let bytes = self.encode_png()?;
        if let Some(parent) = output.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::create_dir_all(parent).map_err(|source| FrameWriteError::Io {
                operation: "create the parent directory for",
                path: parent.to_path_buf(),
                source,
            })?;
        }
        fs::write(output, bytes).map_err(|source| FrameWriteError::Io {
            operation: "write",
            path: output.to_path_buf(),
            source,
        })
    }
}

/// An RGBA frame could not be encoded as PNG.
#[derive(Debug)]
pub struct FrameEncodeError {
    source: png::EncodingError,
}

impl FrameEncodeError {
    fn new(source: png::EncodingError) -> Self {
        Self { source }
    }
}

impl fmt::Display for FrameEncodeError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "failed to encode the rendered frame as PNG: {}",
            self.source
        )
    }
}

impl StdError for FrameEncodeError {
    fn source(&self) -> Option<&(dyn StdError + 'static)> {
        Some(&self.source)
    }
}

/// A rendered frame could not be written to a PNG path.
#[derive(Debug)]
#[non_exhaustive]
pub enum FrameWriteError {
    /// Frame output paths must end in `.png`.
    InvalidOutputExtension {
        /// Path associated with the failed operation.
        path: PathBuf,
    },
    /// Encoding the frame failed before any file was written.
    Encoding(FrameEncodeError),
    /// Creating the parent directory or writing the file failed.
    Io {
        /// Description of the attempted filesystem or platform operation.
        operation: &'static str,
        /// Path associated with the failed operation.
        path: PathBuf,
        /// Underlying error.
        source: io::Error,
    },
}

impl fmt::Display for FrameWriteError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidOutputExtension { path } => write!(
                formatter,
                "frame output must use the .png extension: {}",
                path.display()
            ),
            Self::Encoding(source) => source.fmt(formatter),
            Self::Io {
                operation,
                path,
                source,
            } => write!(
                formatter,
                "failed to {operation} frame path {}: {source}",
                path.display()
            ),
        }
    }
}

impl StdError for FrameWriteError {
    fn source(&self) -> Option<&(dyn StdError + 'static)> {
        match self {
            Self::Encoding(source) => Some(source),
            Self::Io { source, .. } => Some(source),
            Self::InvalidOutputExtension { .. } => None,
        }
    }
}

impl From<FrameEncodeError> for FrameWriteError {
    fn from(source: FrameEncodeError) -> Self {
        Self::Encoding(source)
    }
}

#[cfg(test)]
mod tests {
    use super::{PixelRect, RenderedFrame, Rgba8Pixel, SharedPixelBuffer};

    fn frame() -> RenderedFrame {
        let mut pixels = SharedPixelBuffer::new(3, 3);
        for (value, pixel) in (1_u8..).zip(pixels.make_mut_slice()) {
            *pixel = Rgba8Pixel::new(value, 20, 30, 255);
        }
        RenderedFrame::from_pixels(pixels)
    }

    #[test]
    fn crop_copies_rows_up_to_the_bottom_right_edge() {
        let frame = frame();
        let panel = frame.crop(PixelRect::new(1, 1, 2, 2)).unwrap();
        assert_eq!(panel.dimensions(), (2, 2));
        assert_eq!(
            panel.rgba8(),
            &[
                5, 20, 30, 255, 6, 20, 30, 255, 8, 20, 30, 255, 9, 20, 30, 255
            ]
        );
    }

    #[test]
    fn masks_can_overlap_without_changing_the_source() {
        let frame = frame();
        let masks = [PixelRect::new(1, 0, 2, 1), PixelRect::new(2, 0, 1, 2)];
        let masked = frame.masked(&masks).unwrap();
        assert_eq!(masked.dimensions(), frame.dimensions());
        assert_eq!(&masked.rgba8()[4..12], &[0; 8]);
        assert_eq!(&masked.rgba8()[20..24], &[0; 4]);
        assert_eq!(&masked.rgba8()[12..20], &frame.rgba8()[12..20]);
        assert_eq!(&masked.rgba8()[24..], &frame.rgba8()[24..]);
        assert_eq!(&frame.rgba8()[4..8], &[2, 20, 30, 255]);
        assert_eq!(frame.masked(&[]).unwrap().rgba8(), frame.rgba8());
    }

    #[test]
    fn crop_and_mask_reject_empty_outside_or_overflowing_regions() {
        let frame = frame();
        for region in [
            PixelRect::new(0, 0, 0, 1),
            PixelRect::new(0, 0, 1, 0),
            PixelRect::new(2, 1, 2, 1),
            PixelRect::new(0, 3, 1, 1),
            PixelRect::new(u32::MAX, 0, 2, 1),
            PixelRect::new(0, 1, 1, u32::MAX),
        ] {
            assert_eq!(frame.crop(region).unwrap_err().region, region);
            assert_eq!(frame.masked(&[region]).unwrap_err().region, region);
        }
    }
}
