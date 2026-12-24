use super::{
    backend::MediaSourceOpener,
    dsp,
    output::{PcmBlock, BLOCK},
    AudioErrorCode::{self, *},
    AudioSourceRef, CancellationToken,
};
use ringbuf::{traits::Producer, HeapProd};
use rubato::{audioadapter_buffers::direct::InterleavedSlice, Fft, FixedSync, Indexing, Resampler};
use std::{thread, time::Duration};
use symphonia::core::{
    formats::{probe::Hint, SeekMode, SeekTo, TrackType},
    io::MediaSourceStream,
    units::Time,
};

type Result<T> = std::result::Result<T, AudioErrorCode>;
#[derive(Clone, Copy)]
pub struct Info {
    pub duration: Option<f64>,
    pub seekable: bool,
    pub source_format: &'static str,
    pub source_sample_rate: Option<u32>,
    pub source_channels: Option<u16>,
}

pub(super) struct Sink {
    queue: HeapProd<PcmBlock>,
    block: PcmBlock,
    cancel: CancellationToken,
    written: u64,
}
impl Sink {
    pub fn new(queue: HeapProd<PcmBlock>, epoch: u64, cancel: CancellationToken) -> Self {
        Self {
            queue,
            block: PcmBlock::new(epoch),
            cancel,
            written: 0,
        }
    }
    fn push(&mut self, frame: [f32; 2]) -> Result<()> {
        // Retain one block until the next frame or EOF, including exact multiples of BLOCK.
        if self.block.len == BLOCK {
            self.flush()?;
        }
        self.block.frames[self.block.len] = frame;
        self.block.len += 1;
        self.written += 1;
        Ok(())
    }
    fn flush(&mut self) -> Result<()> {
        if self.block.len == 0 {
            return Ok(());
        }
        let empty = PcmBlock::new(self.block.epoch);
        let mut block = std::mem::replace(&mut self.block, empty);
        while !self.cancel.is_cancelled() {
            match self.queue.try_push(block) {
                Ok(()) => return Ok(()),
                Err(full) => {
                    block = full;
                    thread::sleep(Duration::from_millis(2));
                }
            }
        }
        Err(Cancelled)
    }
}

struct Converter {
    fft: Fft<f32>,
    input: Vec<f32>,
    output: Vec<f32>,
    used: usize,
    delay: usize,
    received: u64,
    from: u32,
    to: u32,
}
impl Converter {
    fn new(from: u32, to: u32) -> Result<Self> {
        // Bound FFT allocations even for corrupt sample-rate headers.
        if !(8000..=384000).contains(&from) || !(8000..=384000).contains(&to) {
            return Err(UnsupportedFormat);
        }
        // FixedSync::Both rounds to a rational period. An odd output size
        // leaves half a sample of delay after integer output_delay() trimming.
        let (mut gcd, mut rest) = (from, to);
        while rest != 0 {
            (gcd, rest) = (rest, gcd % rest);
        }
        let period = 2 * (from / gcd) as usize;
        let chunk = 1024usize.div_ceil(period) * period;
        let mut fft = Fft::new(from as usize, to as usize, chunk, 2, FixedSync::Both)
            .map_err(|_| UnsupportedFormat)?;
        fft.reset();
        Ok(Self {
            input: vec![0.; fft.input_frames_next() * 2],
            output: vec![0.; fft.output_frames_max() * 2],
            used: 0,
            delay: fft.output_delay(),
            received: 0,
            fft,
            from,
            to,
        })
    }
    fn push(&mut self, frame: [f32; 2], sink: &mut Sink) -> Result<()> {
        self.input[self.used..self.used + 2].copy_from_slice(&frame);
        self.used += 2;
        self.received += 1;
        if self.used == self.input.len() {
            self.process(sink)?;
        }
        Ok(())
    }
    fn target(&self) -> u64 {
        ((self.received as u128 * self.to as u128 + self.from as u128 / 2) / self.from as u128)
            as u64
    }
    fn process(&mut self, sink: &mut Sink) -> Result<()> {
        let frames = self.output.len() / 2;
        let input = InterleavedSlice::new(&self.input, 2, self.input.len() / 2)
            .map_err(|_| DecodeFailed)?;
        let mut output =
            InterleavedSlice::new_mut(&mut self.output, 2, frames).map_err(|_| DecodeFailed)?;
        let index = Indexing::new().partial_len(self.used / 2);
        let (_, n) = self
            .fft
            .process_into_buffer(&input, &mut output, Some(&index))
            .map_err(|_| DecodeFailed)?;
        if n == 0 {
            return Err(DecodeFailed);
        }
        self.used = 0;
        let skip = n.min(self.delay);
        self.delay -= skip;
        let limit = self.target();
        for pair in self.output[skip * 2..n * 2].chunks_exact(2) {
            if sink.written >= limit {
                break;
            }
            sink.push([pair[0], pair[1]])?;
        }
        Ok(())
    }
    fn finish(&mut self, sink: &mut Sink) -> Result<()> {
        // First pad the partial input, then feed zero-length chunks for filter latency.
        while sink.written < self.target() {
            self.process(sink)?;
        }
        Ok(())
    }
}

pub(super) fn decode(
    opener: &dyn MediaSourceOpener,
    source: &AudioSourceRef,
    start_ms: u64,
    rate: u32,
    mut sink: Sink,
    ready: impl FnOnce(Info),
) -> Result<u64> {
    let media = opener.open(source, sink.cancel.clone())?;
    let seekable = media.is_seekable();
    let stream = MediaSourceStream::new(media, Default::default());
    let mut format = symphonia::default::get_probe()
        .probe(&Hint::new(), stream, Default::default(), Default::default())
        .map_err(|e| super::source::decode_error(e, UnsupportedFormat))?;
    let track = format
        .default_track(TrackType::Audio)
        .ok_or(UnsupportedFormat)?;
    let params = track
        .codec_params
        .as_ref()
        .and_then(|p| p.audio())
        .ok_or(UnsupportedFormat)?;
    // Symphonia 0.6 defaults to gapless decoding. Never trim MP3 padding twice.
    let mut decoder = symphonia::default::get_codecs()
        .make_audio_decoder(params, &Default::default())
        .map_err(|_| UnsupportedFormat)?;
    let id = track.id;
    let base = track.time_base;
    let origin = track.start_ts.get();
    let duration = track
        .duration
        .and_then(|d| base?.calc_duration(d))
        .map(|t| t.as_secs_f64())
        .or_else(|| Some(track.num_frames? as f64 / params.sample_rate.filter(|r| *r > 0)? as f64));
    use symphonia::core::{codecs::audio::well_known::*, formats::well_known::*};
    let mut info = Info {
        source_format: match format.format_info().format {
            FORMAT_ID_WAVE => "WAV",
            FORMAT_ID_OGG => "OGG",
            _ => match params.codec {
                CODEC_ID_AAC => "AAC",
                CODEC_ID_MP3 => "MP3",
                CODEC_ID_FLAC => "FLAC",
                _ => format.format_info().short_name,
            },
        },
        source_sample_rate: params.sample_rate,
        source_channels: params
            .channels
            .as_ref()
            .and_then(|c| c.count().try_into().ok()),
        duration,
        seekable: seekable && base.is_some(),
    };
    if start_ms > 0 {
        if !info.seekable {
            return Err(SeekUnsupported);
        }
        if duration.is_some_and(|d| start_ms as f64 / 1000. > d) {
            return Err(InvalidRange);
        }
        let time = Time::from_millis_u64(start_ms);
        format
            .seek(
                SeekMode::Accurate,
                SeekTo::Time {
                    time,
                    track_id: Some(id),
                },
            )
            .map_err(|e| super::source::decode_error(e, SeekUnsupported))?;
        decoder.reset();
    }
    let mut samples = Vec::<f32>::new();
    let mut converter = None;
    let mut input_rate = None;
    let mut seeking = start_ms > 0;
    let mut notify = Some(ready);
    loop {
        if sink.cancel.is_cancelled() {
            return Err(Cancelled);
        }
        let Some(packet) = format
            .next_packet()
            .map_err(|e| super::source::decode_error(e, DecodeFailed))?
        else {
            break;
        };
        if packet.track_id != id {
            continue;
        }
        let audio = decoder.decode(&packet).map_err(|_| DecodeFailed)?;
        let from = audio.spec().rate();
        let channels = audio.spec().channels().count();
        if channels == 0 || from == 0 || input_rate.is_some_and(|r| r != from) {
            return Err(UnsupportedFormat);
        }
        if input_rate.is_none() {
            info.source_sample_rate = Some(from);
            info.source_channels = channels.try_into().ok();
            input_rate = Some(from);
            if from != rate {
                converter = Some(Converter::new(from, rate)?);
            }
        }
        let mut skip = 0;
        if seeking {
            let tb = base.ok_or(SeekUnsupported)?;
            let ticks = packet.pts.get() as i128 - origin as i128;
            let packet_frame =
                ticks * tb.numer.get() as i128 * from as i128 / tb.denom.get() as i128;
            let target = start_ms as i128 * from as i128 / 1000;
            skip = usize::try_from((target - packet_frame).max(0)).unwrap_or(usize::MAX);
            if skip >= audio.samples_interleaved() / channels {
                continue;
            }
            seeking = false;
        }
        if let Some(send) = notify.take() {
            send(info);
        }
        samples.resize(audio.samples_interleaved(), 0.);
        audio.copy_to_slice_interleaved(&mut samples);
        for frame in samples.chunks_exact(channels).skip(skip) {
            let pair = dsp::stereo(frame);
            if let Some(c) = &mut converter {
                c.push(pair, &mut sink)?;
            } else {
                sink.push(pair)?;
            }
        }
    }
    decoder.finalize();
    if let Some(send) = notify {
        send(info);
    }
    if let Some(c) = &mut converter {
        c.finish(&mut sink)?;
    }
    sink.block.last = true;
    sink.flush()?;
    Ok(sink.written)
}
