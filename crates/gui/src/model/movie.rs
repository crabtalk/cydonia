//! An MP4 written a picture at a time, with the system's H.264 encoder. macOS
//! only.

use bezel::gpui::RenderImage;
use futures::{
    SinkExt as _, StreamExt as _,
    channel::{mpsc, oneshot},
    executor,
};
use objc2::{rc::Retained, runtime::AnyObject};
use objc2_av_foundation::{
    AVAssetWriter, AVAssetWriterInput, AVAssetWriterInputPixelBufferAdaptor, AVFileTypeMPEG4,
    AVMediaTypeVideo, AVVideoAverageBitRateKey, AVVideoCodecKey, AVVideoCodecTypeH264,
    AVVideoColorPrimaries_ITU_R_709_2, AVVideoColorPrimariesKey, AVVideoColorPropertiesKey,
    AVVideoCompressionPropertiesKey, AVVideoHeightKey, AVVideoTransferFunction_ITU_R_709_2,
    AVVideoTransferFunctionKey, AVVideoWidthKey, AVVideoYCbCrMatrix_ITU_R_709_2,
    AVVideoYCbCrMatrixKey,
};
use objc2_core_media::CMTime;
use objc2_core_video::{
    CVPixelBuffer, CVPixelBufferGetBaseAddress, CVPixelBufferGetBytesPerRow,
    CVPixelBufferLockBaseAddress, CVPixelBufferLockFlags, CVPixelBufferPool,
    CVPixelBufferUnlockBaseAddress, kCVPixelBufferHeightKey, kCVPixelBufferPixelFormatTypeKey,
    kCVPixelBufferWidthKey, kCVPixelFormatType_32BGRA,
};
use objc2_foundation::{NSDictionary, NSNumber, NSString, NSURL};
use std::{
    path::{Path, PathBuf},
    ptr::NonNull,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    thread,
    time::Duration,
};

/// Pictures a second.
pub const RATE: u32 = 30;
/// Bits spent on a pixel of a picture: enough that small text stays sharp.
const BITS: f64 = 0.2;
/// Pictures waiting for the encoder. Each is several megabytes.
const WAITING: usize = 2;
/// How long the encoder is waited for between two looks at it.
const PAUSE: Duration = Duration::from_millis(2);

/// Tells apart movies written to one place, a cancelled one still stopping
/// among them.
static NEXT: AtomicU64 = AtomicU64::new(1);

/// An MP4 being written. Dropped before [`Self::finish`], it leaves nothing.
pub struct Movie {
    parts: mpsc::Sender<Part>,
    written: oneshot::Receiver<Result<(), String>>,
}

enum Part {
    Picture(Arc<RenderImage>),
    End,
}

impl Movie {
    /// Start one at `to`, `width` by `height`, both even. What is at `to`
    /// stays until the movie is finished.
    pub fn start(to: PathBuf, (width, height): (u32, u32)) -> Self {
        let (parts, waiting) = mpsc::channel(WAITING);
        let (done, written) = oneshot::channel();
        thread::spawn(move || {
            let _ = done.send(write(&to, width, height, waiting));
        });
        Self { parts, written }
    }

    /// Add `picture`, which is as wide and tall as the movie, after the last,
    /// once the encoder has room for it.
    pub async fn picture(&mut self, picture: Arc<RenderImage>) -> Result<(), String> {
        match self.parts.send(Part::Picture(picture)).await {
            Ok(()) => Ok(()),
            Err(_) => Err(self.failure().await),
        }
    }

    pub async fn finish(mut self) -> Result<(), String> {
        if self.parts.send(Part::End).await.is_err() {
            return Err(self.failure().await);
        }
        (&mut self.written).await.unwrap_or_else(|_| Err(stopped()))
    }

    /// Why the encoder stopped taking pictures.
    async fn failure(&mut self) -> String {
        match (&mut self.written).await {
            Ok(Err(error)) => error,
            _ => stopped(),
        }
    }
}

fn stopped() -> String {
    "The movie writer stopped".to_owned()
}

/// Write `parts` beside `to`, and put them in its place once they are whole.
fn write(
    to: &Path,
    width: u32,
    height: u32,
    mut parts: mpsc::Receiver<Part>,
) -> Result<(), String> {
    let name = to.file_name().unwrap_or_default().to_string_lossy();
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    let draft = to.with_file_name(format!(".{name}.{}-{id}.part", std::process::id()));
    let _ = std::fs::remove_file(&draft);
    let written = Writer::open(&draft, width, height).and_then(|mut writer| {
        while let Some(part) = executor::block_on(parts.next()) {
            match part {
                Part::Picture(picture) => writer.picture(&picture)?,
                Part::End => return writer.finish(),
            }
        }
        writer.cancel();
        Err("The export was cancelled".to_owned())
    });
    let placed =
        written.and_then(|()| std::fs::rename(&draft, to).map_err(|error| error.to_string()));
    if placed.is_err() {
        let _ = std::fs::remove_file(&draft);
    }
    placed
}

struct Writer {
    writer: Retained<AVAssetWriter>,
    input: Retained<AVAssetWriterInput>,
    pictures: Retained<AVAssetWriterInputPixelBufferAdaptor>,
    width: u32,
    height: u32,
    count: u32,
}

impl Writer {
    fn open(path: &Path, width: u32, height: u32) -> Result<Self, String> {
        let url = NSURL::fileURLWithPath(&NSString::from_str(&path.to_string_lossy()));
        // SAFETY: the keys and values are AVFoundation's own constants and
        // numbers of the kinds it documents for them, and the input is added
        // before writing starts.
        unsafe {
            let kind = AVFileTypeMPEG4.ok_or("This Mac cannot write MP4")?;
            let writer = AVAssetWriter::assetWriterWithURL_fileType_error(&url, kind)
                .map_err(|error| error.localizedDescription().to_string())?;
            let rate = f64::from(width) * f64::from(height) * f64::from(RATE) * BITS;
            let compression = options(&[(
                AVVideoAverageBitRateKey,
                NSNumber::new_u32(rate as u32).as_ref(),
            )]);
            let colour = options(&[
                (
                    AVVideoColorPrimariesKey,
                    text(AVVideoColorPrimaries_ITU_R_709_2)?,
                ),
                (
                    AVVideoTransferFunctionKey,
                    text(AVVideoTransferFunction_ITU_R_709_2)?,
                ),
                (AVVideoYCbCrMatrixKey, text(AVVideoYCbCrMatrix_ITU_R_709_2)?),
            ]);
            let settings = options(&[
                (AVVideoCodecKey, text(AVVideoCodecTypeH264)?),
                (AVVideoWidthKey, NSNumber::new_u32(width).as_ref()),
                (AVVideoHeightKey, NSNumber::new_u32(height).as_ref()),
                (AVVideoCompressionPropertiesKey, compression.as_ref()),
                (AVVideoColorPropertiesKey, colour.as_ref()),
            ]);
            let input = AVAssetWriterInput::assetWriterInputWithMediaType_outputSettings(
                AVMediaTypeVideo.ok_or("This Mac cannot write video")?,
                Some(&settings),
            );
            input.setExpectsMediaDataInRealTime(false);
            let source = options(&[
                (
                    Some(cf(kCVPixelBufferPixelFormatTypeKey)),
                    NSNumber::new_u32(kCVPixelFormatType_32BGRA).as_ref(),
                ),
                (
                    Some(cf(kCVPixelBufferWidthKey)),
                    NSNumber::new_u32(width).as_ref(),
                ),
                (
                    Some(cf(kCVPixelBufferHeightKey)),
                    NSNumber::new_u32(height).as_ref(),
                ),
            ]);
            let pictures = AVAssetWriterInputPixelBufferAdaptor::assetWriterInputPixelBufferAdaptorWithAssetWriterInput_sourcePixelBufferAttributes(&input, Some(&source));
            writer.addInput(&input);
            let opened = Self {
                writer,
                input,
                pictures,
                width,
                height,
                count: 0,
            };
            if !opened.writer.startWriting() {
                return Err(opened.failure());
            }
            opened
                .writer
                .startSessionAtSourceTime(CMTime::new(0, RATE as i32));
            Ok(opened)
        }
    }

    fn picture(&mut self, picture: &RenderImage) -> Result<(), String> {
        let size = picture.size(0);
        if (size.width.0 as u32, size.height.0 as u32) != (self.width, self.height) {
            return Err(format!(
                "A picture is {} × {}, and the film {} × {}",
                size.width.0, size.height.0, self.width, self.height
            ));
        }
        let bytes = picture.as_bytes(0).ok_or("A picture has no pixels")?;
        // SAFETY: the buffer is locked while its rows are written, each
        // `width * 4` bytes into a row at least that long.
        unsafe {
            while !self.input.isReadyForMoreMediaData() {
                if self.writer.error().is_some() {
                    return Err(self.failure());
                }
                thread::sleep(PAUSE);
            }
            let pool = self
                .pictures
                .pixelBufferPool()
                .ok_or_else(|| self.failure())?;
            let mut buffer = std::ptr::null_mut::<CVPixelBuffer>();
            CVPixelBufferPool::create_pixel_buffer(None, &pool, NonNull::from(&mut buffer));
            let buffer = NonNull::new(buffer).ok_or("There is no memory for a picture")?;
            let buffer = objc2_core_foundation::CFRetained::from_raw(buffer);
            let flags = CVPixelBufferLockFlags::empty();
            CVPixelBufferLockBaseAddress(&buffer, flags);
            let rows = CVPixelBufferGetBaseAddress(&buffer).cast::<u8>();
            let stride = CVPixelBufferGetBytesPerRow(&buffer);
            for (at, row) in bytes.chunks_exact(self.width as usize * 4).enumerate() {
                rows.add(at * stride)
                    .copy_from_nonoverlapping(row.as_ptr(), row.len());
            }
            CVPixelBufferUnlockBaseAddress(&buffer, flags);
            let at = CMTime::new(i64::from(self.count), RATE as i32);
            if !self
                .pictures
                .appendPixelBuffer_withPresentationTime(&buffer, at)
            {
                return Err(self.failure());
            }
        }
        self.count += 1;
        Ok(())
    }

    fn finish(self) -> Result<(), String> {
        // SAFETY: nothing is appended past here. The end is given so that the
        // last picture is shown as long as the others.
        #[allow(deprecated)]
        unsafe {
            self.input.markAsFinished();
            self.writer
                .endSessionAtSourceTime(CMTime::new(i64::from(self.count), RATE as i32));
            match self.writer.finishWriting() {
                true => Ok(()),
                false => Err(self.failure()),
            }
        }
    }

    fn cancel(self) {
        // SAFETY: writing started, and is not finished.
        unsafe { self.writer.cancelWriting() }
    }

    fn failure(&self) -> String {
        // SAFETY: read on the thread that writes.
        unsafe { self.writer.error() }
            .map_or_else(stopped, |error| error.localizedDescription().to_string())
    }
}

/// An AVFoundation constant as a value of [`options`].
fn text(value: Option<&'static NSString>) -> Result<&'static AnyObject, String> {
    value
        .map(AsRef::as_ref)
        .ok_or_else(|| "This Mac cannot write H.264".to_owned())
}

/// A CoreVideo key, which is an `NSString` as well.
fn cf(key: &'static objc2_core_foundation::CFString) -> &'static NSString {
    key.as_ref()
}

/// The settings AVFoundation takes, without those this system has no key for.
fn options(of: &[(Option<&NSString>, &AnyObject)]) -> Retained<NSDictionary<NSString, AnyObject>> {
    let (keys, values): (Vec<_>, Vec<_>) = of
        .iter()
        .filter_map(|&(key, value)| Some((key?, value)))
        .unzip();
    NSDictionary::from_slices(&keys, &values)
}
