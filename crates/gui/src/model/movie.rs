//! An MP4 written a picture at a time, with the system's H.264 encoder, and
//! its sound with the AAC one. macOS only.

use bezel::gpui::RenderImage;
use futures::{
    SinkExt as _, StreamExt as _,
    channel::{mpsc, oneshot},
    executor,
};
use objc2::{rc::Retained, runtime::AnyObject};
use objc2_av_foundation::{
    AVAssetWriter, AVAssetWriterInput, AVAssetWriterInputPixelBufferAdaptor, AVFileTypeMPEG4,
    AVMediaTypeAudio, AVMediaTypeVideo, AVVideoAverageBitRateKey, AVVideoCodecKey,
    AVVideoCodecTypeH264, AVVideoColorPrimaries_ITU_R_709_2, AVVideoColorPrimariesKey,
    AVVideoColorPropertiesKey, AVVideoCompressionPropertiesKey, AVVideoHeightKey,
    AVVideoTransferFunction_ITU_R_709_2, AVVideoTransferFunctionKey, AVVideoWidthKey,
    AVVideoYCbCrMatrix_ITU_R_709_2, AVVideoYCbCrMatrixKey,
};
use objc2_avf_audio::{AVEncoderBitRateKey, AVFormatIDKey, AVNumberOfChannelsKey, AVSampleRateKey};
use objc2_core_audio_types::{
    AudioStreamBasicDescription, kAudioFormatFlagIsPacked, kAudioFormatFlagIsSignedInteger,
    kAudioFormatLinearPCM, kAudioFormatMPEG4AAC,
};
use objc2_core_foundation::{CFRetained, CFString};
use objc2_core_media::{
    CMAudioFormatDescriptionCreate, CMAudioSampleBufferCreateReadyWithPacketDescriptions,
    CMBlockBuffer, CMFormatDescription, CMSampleBuffer, CMTime, kCMBlockBufferAssureMemoryNowFlag,
};
use objc2_core_video::{
    CVPixelBuffer, CVPixelBufferGetBaseAddress, CVPixelBufferGetBytesPerRow,
    CVPixelBufferLockBaseAddress, CVPixelBufferLockFlags, CVPixelBufferPool,
    CVPixelBufferUnlockBaseAddress, kCVPixelBufferHeightKey, kCVPixelBufferPixelFormatTypeKey,
    kCVPixelBufferWidthKey, kCVPixelFormatType_32BGRA,
};
use objc2_foundation::{NSDictionary, NSNumber, NSString, NSURL};
use std::{
    collections::VecDeque,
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
/// Samples of sound a second, on each side.
pub const SAMPLES: u32 = 48_000;
const SIDES: u32 = 2;
/// Bits a second spent on the sound.
const SOUND_BITS: u32 = 192_000;
/// Samples given to the encoder at a time.
const BLOCK: usize = 4_800 * SIDES as usize;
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
    Sound(Vec<i16>),
    End,
}

impl Movie {
    /// Start one at `to`, `width` by `height`, both even, with
    /// `sound` samples of sound on each side, or none. What is at `to` stays
    /// until the movie is finished.
    pub fn start(to: PathBuf, (width, height): (u32, u32), sound: Option<u32>) -> Self {
        let (parts, waiting) = mpsc::channel(WAITING);
        let (done, written) = oneshot::channel();
        thread::spawn(move || {
            let _ = done.send(write(&to, width, height, sound, waiting));
        });
        Self { parts, written }
    }

    /// Add `picture`, which is as wide and tall as the movie, after the last,
    /// once the encoder has room for it.
    pub async fn picture(&mut self, picture: Arc<RenderImage>) -> Result<(), String> {
        self.send(Part::Picture(picture)).await
    }

    /// Add `samples` at [`SAMPLES`], left before right, after the last. The
    /// encoder takes no picture until it has the sound of some seconds after
    /// it, or all there is.
    pub async fn sound(&mut self, samples: Vec<i16>) -> Result<(), String> {
        self.send(Part::Sound(samples)).await
    }

    async fn send(&mut self, part: Part) -> Result<(), String> {
        match self.parts.send(part).await {
            Ok(()) => Ok(()),
            Err(_) => Err(self.failure().await),
        }
    }

    pub async fn finish(mut self) -> Result<(), String> {
        self.send(Part::End).await?;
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
    sound: Option<u32>,
    mut parts: mpsc::Receiver<Part>,
) -> Result<(), String> {
    let name = to.file_name().unwrap_or_default().to_string_lossy();
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    let draft = to.with_file_name(format!(".{name}.{}-{id}.part", std::process::id()));
    let _ = std::fs::remove_file(&draft);
    let written = Writer::open(&draft, width, height, sound).and_then(|mut writer| {
        while let Some(part) = executor::block_on(parts.next()) {
            match part {
                Part::Picture(picture) => writer.picture(&picture)?,
                Part::Sound(samples) => writer.sound(&samples)?,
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
    sound: Option<Sound>,
    width: u32,
    height: u32,
    count: u32,
}

/// The movie's sound, and what of it waits for the encoder.
struct Sound {
    input: Retained<AVAssetWriterInput>,
    format: CFRetained<CMFormatDescription>,
    waiting: VecDeque<CFRetained<CMSampleBuffer>>,
    /// Samples added on each side, and how many there will be.
    count: i64,
    of: i64,
    /// Whether the encoder has them all.
    ended: bool,
}

impl Writer {
    fn open(path: &Path, width: u32, height: u32, sound: Option<u32>) -> Result<Self, String> {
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
            let sound = sound.map(Sound::open).transpose()?;
            if let Some(sound) = &sound {
                writer.addInput(&sound.input);
            }
            let opened = Self {
                writer,
                input,
                pictures,
                sound,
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
                // The encoder takes no more pictures until it has their sound.
                if let Some(sound) = &mut self.sound {
                    sound.give();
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
            let buffer = CFRetained::from_raw(buffer);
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

    fn sound(&mut self, samples: &[i16]) -> Result<(), String> {
        let sound = self.sound.as_mut().ok_or("The movie has no sound")?;
        for block in samples.chunks(BLOCK) {
            sound.add(block)?;
        }
        sound.give();
        Ok(())
    }

    fn finish(mut self) -> Result<(), String> {
        // SAFETY: nothing is appended to an input past its end. The movie's
        // is given so that the last picture is shown as long as the others.
        #[allow(deprecated)]
        unsafe {
            self.input.markAsFinished();
            if let Some(sound) = &mut self.sound {
                while !sound.give() {
                    if self.writer.error().is_some() {
                        return Err(self.failure());
                    }
                    if sound.count < sound.of {
                        return Err("The movie was given too little sound".to_owned());
                    }
                    thread::sleep(PAUSE);
                }
            }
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

impl Sound {
    fn open(of: u32) -> Result<Self, String> {
        let bytes = SIDES * size_of::<i16>() as u32;
        let layout = AudioStreamBasicDescription {
            mSampleRate: f64::from(SAMPLES),
            mFormatID: kAudioFormatLinearPCM,
            mFormatFlags: kAudioFormatFlagIsSignedInteger | kAudioFormatFlagIsPacked,
            mBytesPerPacket: bytes,
            mFramesPerPacket: 1,
            mBytesPerFrame: bytes,
            mChannelsPerFrame: SIDES,
            mBitsPerChannel: i16::BITS,
            mReserved: 0,
        };
        // SAFETY: the keys and values are AVFoundation's own constants and
        // numbers of the kinds it documents for them, and the format is
        // created before it is read.
        unsafe {
            let settings = options(&[
                (
                    AVFormatIDKey,
                    NSNumber::new_u32(kAudioFormatMPEG4AAC).as_ref(),
                ),
                (AVSampleRateKey, NSNumber::new_u32(SAMPLES).as_ref()),
                (AVNumberOfChannelsKey, NSNumber::new_u32(SIDES).as_ref()),
                (AVEncoderBitRateKey, NSNumber::new_u32(SOUND_BITS).as_ref()),
            ]);
            let input = AVAssetWriterInput::assetWriterInputWithMediaType_outputSettings(
                AVMediaTypeAudio.ok_or("This Mac cannot write sound")?,
                Some(&settings),
            );
            input.setExpectsMediaDataInRealTime(false);
            let mut format = std::ptr::null();
            CMAudioFormatDescriptionCreate(
                None,
                NonNull::from(&layout),
                0,
                std::ptr::null(),
                0,
                std::ptr::null(),
                None,
                NonNull::from(&mut format),
            );
            let format =
                NonNull::new(format.cast_mut()).ok_or("This Mac cannot write the film's sound")?;
            Ok(Self {
                input,
                format: CFRetained::from_raw(format),
                waiting: VecDeque::new(),
                count: 0,
                of: of.into(),
                ended: of == 0,
            })
        }
    }

    /// Hold `samples` for the encoder, after the last.
    fn add(&mut self, samples: &[i16]) -> Result<(), String> {
        let (bytes, count) = (size_of_val(samples), samples.len() / SIDES as usize);
        let full = "There is no memory for the film's sound";
        // SAFETY: the block is `bytes` long, is filled before a buffer is
        // made of it, and holds `count` samples of the format.
        unsafe {
            let mut block = std::ptr::null_mut();
            CMBlockBuffer::create_with_memory_block(
                None,
                std::ptr::null_mut(),
                bytes,
                None,
                std::ptr::null(),
                0,
                bytes,
                kCMBlockBufferAssureMemoryNowFlag,
                NonNull::from(&mut block),
            );
            let block = CFRetained::from_raw(NonNull::new(block).ok_or(full)?);
            CMBlockBuffer::replace_data_bytes(NonNull::from(samples).cast(), &block, 0, bytes);
            let mut buffer = std::ptr::null_mut();
            CMAudioSampleBufferCreateReadyWithPacketDescriptions(
                None,
                &block,
                &self.format,
                count as isize,
                CMTime::new(self.count, SAMPLES as i32),
                std::ptr::null(),
                NonNull::from(&mut buffer),
            );
            let buffer = NonNull::new(buffer).ok_or(full)?;
            self.waiting.push_back(CFRetained::from_raw(buffer));
        }
        self.count += count as i64;
        Ok(())
    }

    /// Give the encoder what it has room for; `true` once it has all there
    /// is. A failure is the writer's to say.
    fn give(&mut self) -> bool {
        // SAFETY: the input is of a writer that is writing, takes a buffer
        // only while it is ready for one, and none past its end.
        unsafe {
            while !self.ended
                && self.input.isReadyForMoreMediaData()
                && let Some(next) = self.waiting.front()
                && self.input.appendSampleBuffer(next)
            {
                self.waiting.pop_front();
            }
            if !self.ended && self.count >= self.of && self.waiting.is_empty() {
                self.input.markAsFinished();
                self.ended = true;
            }
        }
        self.ended
    }
}

/// An AVFoundation constant as a value of [`options`].
fn text(value: Option<&'static NSString>) -> Result<&'static AnyObject, String> {
    value
        .map(AsRef::as_ref)
        .ok_or_else(|| "This Mac cannot write H.264".to_owned())
}

/// A CoreVideo key, which is an `NSString` as well.
fn cf(key: &'static CFString) -> &'static NSString {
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
