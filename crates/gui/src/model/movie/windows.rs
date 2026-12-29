//! An MP4 written by Media Foundation.

use crate::model::movie::{BITS, Encoder, RATE, SAMPLES, SIDES, SOUND_BITS};
use std::{collections::VecDeque, os::windows::ffi::OsStrExt as _, path::Path};
use windows::{
    Win32::{
        Media::MediaFoundation::{self as media, IMFMediaType, IMFSample, IMFSinkWriter},
        System::{
            Com::{self, COINIT_MULTITHREADED},
            LibraryLoader,
        },
    },
    core::{Error, GUID, PCWSTR, w},
};

/// Media Foundation's units of time in a second.
const SECOND: u64 = 10_000_000;
/// Samples of sound beside one picture, on both sides.
const BESIDE: usize = (SAMPLES / RATE * SIDES) as usize;
const SAMPLE_BYTES: u32 = i16::BITS / 8;

pub(super) struct Writer {
    writer: IMFSinkWriter,
    pictures: u32,
    sound: Option<Sound>,
    width: u32,
    height: u32,
    count: u64,
    /// Outlives everything of Media Foundation's: fields drop in order.
    _foundation: Foundation,
}

/// The movie's sound, and what of it waits for its pictures.
struct Sound {
    stream: u32,
    waiting: VecDeque<i16>,
    /// Samples written on each side, and how many there will be.
    count: u64,
    of: u64,
}

/// Media Foundation, started on this thread.
struct Foundation;

impl Foundation {
    fn start() -> Result<Self, String> {
        // SAFETY: each success is undone once, by `drop` or here. The library
        // is loaded before anything it holds is called: the app links to it
        // on its first use, and Windows N comes without it.
        unsafe {
            LibraryLoader::LoadLibraryW(w!("mfplat.dll"))
                .and_then(|_| LibraryLoader::LoadLibraryW(w!("mfreadwrite.dll")))
                .map_err(|_| "Windows needs its Media Feature Pack to write MP4".to_owned())?;
            Com::CoInitializeEx(None, COINIT_MULTITHREADED)
                .ok()
                .map_err(said)?;
            if let Err(error) = media::MFStartup(media::MF_VERSION, media::MFSTARTUP_NOSOCKET) {
                Com::CoUninitialize();
                return Err(said(error));
            }
        }
        Ok(Self)
    }
}

impl Drop for Foundation {
    fn drop(&mut self) {
        // SAFETY: undoes `start`, on its thread.
        unsafe {
            let _ = media::MFShutdown();
            Com::CoUninitialize();
        }
    }
}

impl Encoder for Writer {
    fn open(path: &Path, width: u32, height: u32, sound: Option<u32>) -> Result<Self, String> {
        let foundation = Foundation::start()?;
        let path: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
        // SAFETY: `path` ends in a nul and outlives the call that reads it.
        let writer = unsafe { media::MFCreateSinkWriterFromURL(PCWSTR(path.as_ptr()), None, None) }
            .map_err(said)?;
        let pictures = open_pictures(&writer, width, height).map_err(said)?;
        let sound = sound
            .map(|of| {
                Ok(Sound {
                    stream: open_sound(&writer)?,
                    waiting: VecDeque::new(),
                    count: 0,
                    of: of.into(),
                })
            })
            .transpose()
            .map_err(said)?;
        // SAFETY: every stream has both of its types.
        unsafe { writer.BeginWriting() }.map_err(said)?;
        Ok(Self {
            writer,
            pictures,
            sound,
            width,
            height,
            count: 0,
            _foundation: foundation,
        })
    }

    fn picture(&mut self, pixels: &[u8]) -> Result<(), String> {
        let picture = nv12(pixels, self.width as usize, self.height as usize);
        let at = |count: u64| count * SECOND / u64::from(RATE);
        let (from, to) = (at(self.count), at(self.count + 1));
        self.write(self.pictures, &picture, from, to)?;
        self.count += 1;
        self.give(BESIDE)
    }

    fn sound(&mut self, samples: &[i16]) -> Result<(), String> {
        let sound = self.sound.as_mut().ok_or("The movie has no sound")?;
        sound.waiting.extend(samples);
        Ok(())
    }

    fn finish(mut self) -> Result<(), String> {
        while self
            .sound
            .as_ref()
            .is_some_and(|sound| !sound.waiting.is_empty())
        {
            self.give(BESIDE)?;
        }
        if self
            .sound
            .as_ref()
            .is_some_and(|sound| sound.count < sound.of)
        {
            return Err("The movie was given too little sound".to_owned());
        }
        // SAFETY: writing began, and nothing is written after this.
        unsafe { self.writer.Finalize() }.map_err(said)
    }

    fn cancel(self) {}
}

impl Writer {
    /// Write up to `count` of the samples waiting. The writer holds back a
    /// stream that is ahead of the other.
    fn give(&mut self, count: usize) -> Result<(), String> {
        let Some(sound) = &mut self.sound else {
            return Ok(());
        };
        let count = count.min(sound.waiting.len());
        if count == 0 {
            return Ok(());
        }
        let bytes: Vec<u8> = sound
            .waiting
            .drain(..count)
            .flat_map(i16::to_le_bytes)
            .collect();
        let at = |count: u64| count * SECOND / u64::from(SAMPLES);
        let from = at(sound.count);
        sound.count += (count / SIDES as usize) as u64;
        let (stream, to) = (sound.stream, at(sound.count));
        self.write(stream, &bytes, from, to)
    }

    fn write(&self, stream: u32, bytes: &[u8], from: u64, to: u64) -> Result<(), String> {
        sample(bytes, from, to)
            // SAFETY: `stream` is one of the writer's, and writing began.
            .and_then(|sample| unsafe { self.writer.WriteSample(stream, &sample) })
            .map_err(said)
    }
}

/// `bytes` as a sample shown or heard `from` and up `to` those times.
fn sample(bytes: &[u8], from: u64, to: u64) -> Result<IMFSample, Error> {
    let length = bytes.len() as u32;
    // SAFETY: the buffer is `length` bytes long and locked while they are
    // written.
    unsafe {
        let buffer = media::MFCreateMemoryBuffer(length)?;
        let mut into = std::ptr::null_mut();
        buffer.Lock(&mut into, None, None)?;
        into.copy_from_nonoverlapping(bytes.as_ptr(), bytes.len());
        buffer.Unlock()?;
        buffer.SetCurrentLength(length)?;
        let sample = media::MFCreateSample()?;
        sample.AddBuffer(&buffer)?;
        sample.SetSampleTime(from as i64)?;
        sample.SetSampleDuration((to - from) as i64)?;
        Ok(sample)
    }
}

/// Add the movie's picture stream to `writer`: H.264, given NV12.
fn open_pictures(writer: &IMFSinkWriter, width: u32, height: u32) -> Result<u32, Error> {
    let bits = f64::from(width) * f64::from(height) * f64::from(RATE) * BITS;
    let shared = [
        (
            media::MF_MT_INTERLACE_MODE,
            media::MFVideoInterlace_Progressive.0 as u32,
        ),
        (
            media::MF_MT_VIDEO_PRIMARIES,
            media::MFVideoPrimaries_BT709.0 as u32,
        ),
        (
            media::MF_MT_TRANSFER_FUNCTION,
            media::MFVideoTransFunc_709.0 as u32,
        ),
        (
            media::MF_MT_YUV_MATRIX,
            media::MFVideoTransferMatrix_BT709.0 as u32,
        ),
        (
            media::MF_MT_VIDEO_NOMINAL_RANGE,
            media::MFNominalRange_16_235.0 as u32,
        ),
    ];
    let kind = |of: &GUID, own: &[(GUID, u32)]| {
        let kind = media_type(&media::MFMediaType_Video, of, &shared)?;
        // SAFETY: each key is given the kind of value it is documented with.
        unsafe {
            kind.SetUINT64(&media::MF_MT_FRAME_SIZE, pair(width, height))?;
            kind.SetUINT64(&media::MF_MT_FRAME_RATE, pair(RATE, 1))?;
            kind.SetUINT64(&media::MF_MT_PIXEL_ASPECT_RATIO, pair(1, 1))?;
            for (key, value) in own {
                kind.SetUINT32(key, *value)?;
            }
        }
        Ok::<_, Error>(kind)
    };
    let written = kind(
        &media::MFVideoFormat_H264,
        &[
            (media::MF_MT_AVG_BITRATE, bits as u32),
            (
                media::MF_MT_VIDEO_PROFILE,
                media::eAVEncH264VProfile_High.0 as u32,
            ),
        ],
    )?;
    let given = kind(
        &media::MFVideoFormat_NV12,
        &[(media::MF_MT_DEFAULT_STRIDE, width)],
    )?;
    add(writer, &written, &given)
}

/// Add the movie's sound stream to `writer`: AAC, given 16-bit samples.
fn open_sound(writer: &IMFSinkWriter) -> Result<u32, Error> {
    let shared = [
        (media::MF_MT_AUDIO_SAMPLES_PER_SECOND, SAMPLES),
        (media::MF_MT_AUDIO_NUM_CHANNELS, SIDES),
        (media::MF_MT_AUDIO_BITS_PER_SAMPLE, i16::BITS),
    ];
    let written = media_type(
        &media::MFMediaType_Audio,
        &media::MFAudioFormat_AAC,
        &shared,
    )?;
    let given = media_type(
        &media::MFMediaType_Audio,
        &media::MFAudioFormat_PCM,
        &shared,
    )?;
    let block = SIDES * SAMPLE_BYTES;
    // SAFETY: each key is given the kind of value it is documented with.
    unsafe {
        written.SetUINT32(&media::MF_MT_AUDIO_AVG_BYTES_PER_SECOND, SOUND_BITS / 8)?;
        given.SetUINT32(&media::MF_MT_AUDIO_BLOCK_ALIGNMENT, block)?;
        given.SetUINT32(&media::MF_MT_AUDIO_AVG_BYTES_PER_SECOND, SAMPLES * block)?;
    }
    add(writer, &written, &given)
}

/// Add a stream to `writer` that is given one type and writes another.
fn add(writer: &IMFSinkWriter, written: &IMFMediaType, given: &IMFMediaType) -> Result<u32, Error> {
    // SAFETY: both types are whole, and writing has not begun.
    unsafe {
        let stream = writer.AddStream(written)?;
        writer.SetInputMediaType(stream, given, None)?;
        Ok(stream)
    }
}

fn media_type(major: &GUID, kind: &GUID, values: &[(GUID, u32)]) -> Result<IMFMediaType, Error> {
    // SAFETY: Media Foundation has started.
    unsafe {
        let made = media::MFCreateMediaType()?;
        made.SetGUID(&media::MF_MT_MAJOR_TYPE, major)?;
        made.SetGUID(&media::MF_MT_SUBTYPE, kind)?;
        for (key, value) in values {
            made.SetUINT32(key, *value)?;
        }
        Ok(made)
    }
}

/// Two numbers as Media Foundation keeps a size or a ratio.
fn pair(high: u32, low: u32) -> u64 {
    u64::from(high) << 32 | u64::from(low)
}

/// `pixels`, blue first, as NV12 in BT.709's video range: a byte of
/// brightness for each, then a blue and a red difference for each square of
/// four. `width` and `height` are even.
fn nv12(pixels: &[u8], width: usize, height: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(width * height * 3 / 2);
    // Shares of 65,536.
    out.extend(pixels.as_chunks::<4>().0.iter().map(|&[b, g, r, _]| {
        let light = 11_966 * u32::from(r) + 40_254 * u32::from(g) + 4_064 * u32::from(b);
        (16 + ((light + 32_768) >> 16)) as u8
    }));
    for rows in pixels.chunks_exact(width * 8) {
        let (upper, lower) = rows.split_at(width * 4);
        let squares = upper
            .as_chunks::<8>()
            .0
            .iter()
            .zip(lower.as_chunks::<8>().0);
        for (upper, lower) in squares {
            let sum = |at: usize| {
                [upper[at], upper[at + 4], lower[at], lower[at + 4]]
                    .into_iter()
                    .map(i32::from)
                    .sum::<i32>()
            };
            let (b, g, r) = (sum(0), sum(1), sum(2));
            // Four times the shares, for the four pixels summed.
            let of = |sum: i32| (128 + ((sum + 131_072) >> 18)) as u8;
            out.push(of(28_784 * b - 22_189 * g - 6_595 * r));
            out.push(of(28_784 * r - 26_145 * g - 2_639 * b));
        }
    }
    out
}

fn said(error: Error) -> String {
    error.to_string()
}
