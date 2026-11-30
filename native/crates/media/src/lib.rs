// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Tsiry Sandratraina

use anyhow::{Result, ensure};
use hound::{SampleFormat, WavReader, WavSpec, WavWriter};
use std::{
    fs::File,
    io::{BufReader, BufWriter},
    path::Path,
};

#[derive(Clone, Copy)]
struct Pcm {
    rate: u32,
    channels: usize,
    width: usize,
}

impl Pcm {
    fn decode(input: &[u8]) -> i16 {
        if input.len() == 1 {
            (i16::from(input[0]) - 128) << 8
        } else {
            i16::from_le_bytes([input[0], input[1]])
        }
    }
}

#[derive(Default)]
pub struct Audio {
    enabled: bool,
    capture: bool,
    source: Option<WavReader<BufReader<File>>>,
    sink: Option<WavWriter<BufWriter<File>>>,
    playback: Option<Pcm>,
    recording: Option<Pcm>,
    write_phase: u32,
    read_phase: u64,
    source_sample: Option<i16>,
    tone_phase: f64,
}

impl Audio {
    pub fn new(
        enabled: bool,
        tone: bool,
        input: Option<&Path>,
        output: Option<&Path>,
    ) -> Result<Self> {
        let source = input.map(WavReader::open).transpose()?;
        if let Some(reader) = &source {
            let spec = reader.spec();
            ensure!(
                spec.sample_format == SampleFormat::Int
                    && matches!(spec.bits_per_sample, 8 | 16)
                    && spec.channels > 0
                    && (1..=384000).contains(&spec.sample_rate),
                "capture requires an 8-bit or 16-bit PCM WAV"
            );
        }
        let sink = output
            .map(|path| {
                WavWriter::new(
                    BufWriter::new(File::create_new(path)?),
                    WavSpec {
                        channels: 2,
                        sample_rate: 48000,
                        bits_per_sample: 16,
                        sample_format: SampleFormat::Int,
                    },
                )
            })
            .transpose()?;
        Ok(Self {
            enabled: enabled || tone || source.is_some() || sink.is_some(),
            capture: tone || source.is_some(),
            source,
            sink,
            ..Self::default()
        })
    }

    pub fn init(&self) -> i64 {
        if self.enabled {
            i64::from(self.capture) << 30
        } else {
            -19
        }
    }

    pub fn event(&mut self, capture: bool, event: i32, rate: i32, channels: i32, format: i32) {
        let stream = if capture {
            &mut self.recording
        } else {
            &mut self.playback
        };
        match event {
            0 | 1 => *stream = None,
            2 => {
                *stream = ((8000..=48000).contains(&rate)
                    && matches!(channels, 1 | 2)
                    && matches!(format, 1 | 2))
                .then_some(Pcm {
                    rate: rate as u32,
                    channels: channels as usize,
                    width: format as usize,
                });
                if capture {
                    self.read_phase = 0;
                } else {
                    self.write_phase = 0;
                }
            }
            _ => {}
        }
    }

    pub fn write(&mut self, input: &[u8]) -> Result<()> {
        let (Some(fmt), Some(sink)) = (self.playback, &mut self.sink) else {
            return Ok(());
        };
        for frame in input.chunks_exact(fmt.width * fmt.channels) {
            let left = Pcm::decode(&frame[..fmt.width]);
            let right = Pcm::decode(&frame[frame.len() - fmt.width..]);
            self.write_phase += 48000;
            while self.write_phase >= fmt.rate {
                sink.write_sample(left)?;
                sink.write_sample(right)?;
                self.write_phase -= fmt.rate;
            }
        }
        sink.flush()?;
        Ok(())
    }

    fn next_sample(reader: &mut WavReader<BufReader<File>>) -> Result<Option<i16>> {
        let spec = reader.spec();
        let mut total = 0i64;
        let mut it = reader.samples::<i16>();
        for _ in 0..spec.channels {
            let Some(sample) = it.next() else {
                return Ok(None);
            };
            total += i64::from(sample?);
        }
        if spec.bits_per_sample == 8 {
            total *= 256;
        }
        Ok(Some((total / i64::from(spec.channels)) as i16))
    }

    pub fn read(&mut self, out: &mut [u8]) -> Result<usize> {
        let Some(fmt) = self.recording else {
            return Ok(0);
        };
        let frame_size = fmt.channels * fmt.width;
        let mut n = 0;
        for frame in out.chunks_exact_mut(frame_size) {
            let sample = if let Some(reader) = &mut self.source {
                if self.source_sample.is_none() {
                    self.source_sample = Self::next_sample(reader)?;
                }
                let Some(s) = self.source_sample else { break };
                self.read_phase += u64::from(reader.spec().sample_rate);
                while self.read_phase >= u64::from(fmt.rate) {
                    self.source_sample = Self::next_sample(reader)?;
                    self.read_phase -= u64::from(fmt.rate);
                }
                s
            } else {
                let s = (self.tone_phase.sin() * 8192.) as i16;
                self.tone_phase = (self.tone_phase
                    + std::f64::consts::TAU * 440. / f64::from(fmt.rate))
                    % std::f64::consts::TAU;
                s
            };
            for chan in frame.chunks_exact_mut(fmt.width) {
                if fmt.width == 1 {
                    chan[0] = ((sample >> 8) + 128) as u8;
                } else {
                    chan.copy_from_slice(&sample.to_le_bytes());
                }
            }
            n += frame_size;
        }
        Ok(n)
    }
}

#[derive(Default)]
pub struct Camera {
    width: usize,
    height: usize,
    fourcc: [u8; 4],
    seq: usize,
}

impl Camera {
    pub fn stream(&mut self, fourcc: u32, width: u32, height: u32) {
        self.fourcc = fourcc.to_le_bytes();
        self.width = width as usize;
        self.height = height as usize;
        self.seq = 0;
    }

    /// Generate moving BT.601 luminance bars with neutral chroma.
    pub fn frame(&mut self, bytes: usize) -> Option<Vec<u8>> {
        if !(2..=4096).contains(&self.width)
            || !(2..=4096).contains(&self.height)
            || self.width % 2 != 0
            || self.height % 2 != 0
        {
            return None;
        }
        let pixels = self.width * self.height;
        let packed = match &self.fourcc {
            b"YUYV" => true,
            b"NV12" | b"YU12" => false,
            _ => return None,
        };
        if bytes != if packed { pixels * 2 } else { pixels * 3 / 2 } {
            return None;
        }
        let mut out = vec![128; bytes];
        let stride = if packed { 2 } else { 1 };
        for row in out[..pixels * stride].chunks_exact_mut(self.width * stride) {
            for (x, y) in row.iter_mut().step_by(stride).enumerate() {
                *y = 16 + (((x + self.seq) % self.width) * 8 / self.width * 31) as u8;
            }
        }
        self.seq = (self.seq + 4) % self.width;
        Some(out)
    }
}
