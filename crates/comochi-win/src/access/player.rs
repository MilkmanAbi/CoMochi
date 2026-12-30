//! Plays stereo samples. A new sound replaces the one before it: what matters
//! is where things are now.

use comochi_core::access::sound::RATE;
use std::time::{Duration, Instant};
use windows::Win32::Media::Audio::{
    waveOutClose, waveOutOpen, waveOutPrepareHeader, waveOutReset, waveOutUnprepareHeader,
    waveOutWrite, CALLBACK_NULL, HWAVEOUT, WAVEFORMATEX, WAVEHDR, WAVE_FORMAT_PCM, WAVE_MAPPER,
};

/// The device is let go after this long: holding it would keep the audio
/// hardware awake, and would miss a change of headphones.
const LINGER: Duration = Duration::from_secs(4);

struct Playing {
    header: Box<WAVEHDR>,
    /// What the header points into.
    _samples: Vec<i16>,
}

#[derive(Default)]
pub struct Player {
    device: Option<HWAVEOUT>,
    playing: Option<Playing>,
    ends: Option<Instant>,
}

const SIZE: u32 = std::mem::size_of::<WAVEHDR>() as u32;

impl Player {
    /// Starts playing and returns how long it takes.
    pub fn play(&mut self, samples: Vec<i16>) -> Result<Duration, String> {
        self.stop();
        if samples.is_empty() {
            return Ok(Duration::ZERO);
        }
        let device = match self.device {
            Some(device) => device,
            None => {
                let format = WAVEFORMATEX {
                    wFormatTag: WAVE_FORMAT_PCM as u16,
                    nChannels: 2,
                    nSamplesPerSec: RATE,
                    nAvgBytesPerSec: RATE * 4,
                    nBlockAlign: 4,
                    wBitsPerSample: 16,
                    cbSize: 0,
                };
                let mut device = HWAVEOUT::default();
                let error = unsafe {
                    waveOutOpen(
                        Some(&mut device),
                        WAVE_MAPPER,
                        &format,
                        None,
                        None,
                        CALLBACK_NULL,
                    )
                };
                if error != 0 {
                    return Err(format!("no sound device ({error})"));
                }
                self.device = Some(device);
                device
            }
        };
        let mut samples = samples;
        let length = Duration::from_secs_f64(samples.len() as f64 / 2.0 / f64::from(RATE));
        let mut header = Box::new(WAVEHDR {
            lpData: windows::core::PSTR(samples.as_mut_ptr().cast()),
            dwBufferLength: (samples.len() * 2) as u32,
            ..Default::default()
        });
        // SAFETY: the header and samples stay where they are, in `playing`,
        // until the device has been reset and has let go of them.
        let error = unsafe {
            match waveOutPrepareHeader(device, &mut *header, SIZE) {
                0 => waveOutWrite(device, &mut *header, SIZE),
                e => e,
            }
        };
        self.playing = Some(Playing {
            header,
            _samples: samples,
        });
        if error != 0 {
            // The headphones may have gone: try afresh next time.
            self.close();
            return Err(format!("could not play ({error})"));
        }
        self.ends = Some(Instant::now() + length);
        Ok(length)
    }

    pub fn stop(&mut self) {
        if let (Some(device), Some(mut old)) = (self.device, self.playing.take()) {
            unsafe {
                waveOutReset(device);
                waveOutUnprepareHeader(device, &mut *old.header, SIZE);
            }
        }
    }

    fn close(&mut self) {
        self.stop();
        if let Some(device) = self.device.take() {
            unsafe {
                waveOutClose(device);
            }
        }
        self.ends = None;
    }

    /// Call now and then.
    pub fn tick(&mut self) {
        if self.ends.is_some_and(|e| e.elapsed() > LINGER) {
            self.close();
        }
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        self.close();
    }
}
