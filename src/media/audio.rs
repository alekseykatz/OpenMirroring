//! Plays the sound of the iPhone on the usual output of Windows.
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::thread::Thread;
use std::time::Duration;

use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::Media::Audio::{
    CALLBACK_EVENT, HWAVEOUT, WAVE_FORMAT_PCM, WAVE_MAPPER, WAVEFORMATEX, WAVEHDR, WHDR_DONE, waveOutClose,
    waveOutOpen, waveOutPrepareHeader, waveOutReset, waveOutUnprepareHeader, waveOutWrite,
};
use windows::Win32::System::Threading::{
    CreateEventW, GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_TIME_CRITICAL, WaitForSingleObject,
};

use super::ffmpeg::{Decoder, samples};
use super::record::Tap;

const RATE: u32 = 48_000;
/// 10 ms in stereo.
const BLOCK: usize = RATE as usize / 100 * 2;
/// What waits for the output at most. More would only be a delay.
const WAITING: usize = 12 * BLOCK;
/// 70 ms inside Windows.
const BLOCKS: usize = 7;

struct Shared {
    waiting: Mutex<VecDeque<i16>>,
    /// In percent, 0 while it is turned off.
    volume: AtomicU32,
    /// Nobody shall hear anything for a while, so the output of Windows is given back.
    asleep: AtomicBool,
    halt: AtomicBool,
}

impl Shared {
    /// What every sample is multiplied by. The ear hears half of it as more than a half, so it falls faster.
    fn gain(&self) -> f32 {
        (self.volume.load(Relaxed).min(100) as f32 / 100.0).powi(2)
    }
}

struct Input {
    decoder: Option<Decoder>,
    errors: u32,
    pcm: Vec<i16>,
    /// Where the sound goes besides, while a film is made.
    tap: Option<Tap>,
}

pub struct Sound {
    shared: Arc<Shared>,
    input: Mutex<Input>,
    output: Option<Thread>,
}

impl Sound {
    pub fn start(volume: u32) -> Arc<Self> {
        let shared = Arc::new(Shared {
            waiting: Mutex::default(), volume: AtomicU32::new(volume), asleep: AtomicBool::new(false),
            halt: AtomicBool::new(false),
        });
        let output = shared.clone();
        let thread = std::thread::Builder::new().name("sound".into()).spawn(move || {
            while !output.halt.load(Relaxed) {
                if output.asleep.load(Relaxed) {
                    std::thread::park();
                } else if let Err(code) = play(&output) {
                    crate::log!("sound", "the output stopped ({code})");
                    // No output or it was unplugged: try again.
                    std::thread::sleep(Duration::from_secs(1));
                }
            }
        });
        Arc::new(Sound {
            shared, input: Mutex::new(Input { decoder: None, errors: 0, pcm: Vec::new(), tap: None }),
            output: thread.ok().map(|thread| thread.thread().clone()),
        })
    }

    /// Only of this program, not of Windows. In percent.
    pub fn set_volume(&self, volume: u32) {
        self.shared.volume.store(volume, Relaxed);
    }

    /// Nothing is decoded and played until it is woken again. A film still gets its sound.
    pub fn sleep(&self, on: bool) {
        self.shared.asleep.store(on, Relaxed);
        self.shared.waiting.lock().unwrap().clear();
        self.wake();
    }

    fn wake(&self) {
        if let Some(output) = &self.output {
            output.unpark();
        }
    }

    pub fn tap(&self, tap: Option<Tap>) {
        self.input.lock().unwrap().tap = tap;
    }

    /// One packet from the phone.
    pub fn packet(&self, data: &[u8]) {
        let input = &mut *self.input.lock().unwrap();
        let asleep = self.shared.asleep.load(Relaxed);
        if asleep && input.tap.is_none() {
            return;
        }
        if input.decoder.is_none() {
            input.decoder = Decoder::aac().ok();
            input.errors = 0;
        }
        let Some(decoder) = &mut input.decoder else { return };
        input.pcm.clear();
        if decoder.decode(data, |frame| samples(frame, &mut input.pcm)).is_ok() {
            input.errors = 0;
        } else {
            input.errors += 1;
            if input.errors >= 5 {
                input.decoder = None;
            }
        }
        if let Some(tap) = &input.tap {
            tap.sound(&input.pcm);
        }
        if asleep {
            return;
        }
        let mut waiting = self.shared.waiting.lock().unwrap();
        waiting.extend(&input.pcm);
        let extra = waiting.len().saturating_sub(WAITING);
        waiting.drain(..extra);
    }
}

impl Drop for Sound {
    fn drop(&mut self) {
        self.shared.halt.store(true, Relaxed);
        self.wake();
    }
}

struct Output {
    handle: HWAVEOUT,
    event: HANDLE,
    headers: Vec<WAVEHDR>,
}

const HEADER: u32 = size_of::<WAVEHDR>() as u32;

impl Drop for Output {
    fn drop(&mut self) {
        unsafe {
            if !self.handle.is_invalid() {
                waveOutReset(self.handle);
                for header in &mut self.headers {
                    waveOutUnprepareHeader(self.handle, header, HEADER);
                }
                waveOutClose(self.handle);
            }
            let _ = CloseHandle(self.event);
        }
    }
}

fn play(shared: &Shared) -> Result<(), u32> {
    let mut buffers = vec![[0i16; BLOCK]; BLOCKS];
    let format = WAVEFORMATEX {
        wFormatTag: WAVE_FORMAT_PCM as u16, nChannels: 2, nSamplesPerSec: RATE, nAvgBytesPerSec: RATE * 4,
        nBlockAlign: 4, wBitsPerSample: 16, cbSize: 0,
    };
    unsafe {
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_TIME_CRITICAL);
        let event = CreateEventW(None, false, false, None).map_err(|e| e.code().0 as u32)?;
        let mut output = Output { handle: HWAVEOUT::default(), event, headers: Vec::new() };
        let code = waveOutOpen(Some(&mut output.handle), WAVE_MAPPER, &format, Some(event.0 as usize), None,
            CALLBACK_EVENT);
        if code != 0 {
            output.handle = HWAVEOUT::default();
            return Err(code);
        }
        for buffer in &mut buffers {
            output.headers.push(WAVEHDR {
                lpData: windows::core::PSTR(buffer.as_mut_ptr() as *mut u8), dwBufferLength: (BLOCK * 2) as u32,
                ..Default::default()
            });
        }
        // Windows keeps the addresses, so the list must not move from here on.
        for header in &mut output.headers {
            waveOutPrepareHeader(output.handle, header, HEADER);
            header.dwFlags |= WHDR_DONE;
        }
        let mut gain = shared.gain();
        while !shared.halt.load(Relaxed) && !shared.asleep.load(Relaxed) {
            for (header, buffer) in output.headers.iter_mut().zip(&mut buffers) {
                if std::ptr::read_volatile(&raw const header.dwFlags) & WHDR_DONE == 0 {
                    continue;
                }
                fill(shared, buffer, &mut gain);
                header.dwFlags &= !WHDR_DONE;
                let code = waveOutWrite(output.handle, header, HEADER);
                if code != 0 {
                    return Err(code);
                }
            }
            WaitForSingleObject(event, 100);
        }
    }
    Ok(())
}

/// The next 10 ms, or silence. `gain` is that of the block before.
fn fill(shared: &Shared, block: &mut [i16; BLOCK], gain: &mut f32) {
    let to = shared.gain();
    let from = std::mem::replace(gain, to);
    let mut waiting = shared.waiting.lock().unwrap();
    if waiting.len() < BLOCK {
        block.fill(0);
        return;
    }
    for (to, from) in block.iter_mut().zip(waiting.drain(..BLOCK)) {
        *to = from;
    }
    // At full volume the samples stay as the phone has sent them.
    if (from, to) != (1.0, 1.0) {
        for (i, both) in block.chunks_exact_mut(2).enumerate() {
            // Little by little, so that nothing crackles while the slider moves.
            let now = from + (to - from) * (i + 1) as f32 / (BLOCK / 2) as f32;
            both.iter_mut().for_each(|sample| *sample = (*sample as f32 * now).round() as i16);
        }
    }
}
