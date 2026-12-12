//! The watch as the phone's speaker: IMA ADPCM blocks on the app channel, played through the loader's audio record
//! (`docs/abi-1.4.md`, "Audio", in the pinned SDK).
//!
//! # The algorithm
//!
//! This is the algorithm of the Watch Music app that streams the same phone to the same watch without a stutter
//! (`fmctools/apps`, `apps/watch-music`, `spk_data` / `spk_pump`). It has three parts, and nothing else:
//!
//! - **No flow control.** The phone sends one block every 30 ms and never waits for an answer. It taps its own player,
//!   so it produces at 1x and cannot outrun the link. A credit frame per block only took a frame back for every block
//!   forward, and the frames it did not get were the blocks that played late.
//! - **Arrival order, never a reorder.** A block goes into the ring where it lands and plays in that order. A block
//!   that arrives late is played late; it is never skipped, so there is no hole to hear. A block that arrives when the
//!   ring is full is dropped, because the ring is already as far ahead as it can be.
//! - **A deep prime.** The speaker starts only when [`PREBUF`] blocks are here: 5 s. The phone cannot fill the ring
//!   faster than the watch empties it, so what is here when the sound starts is the buffer the stream keeps for the
//!   whole song. After the ring ran dry the speaker waits for [`PREBUF_AGAIN`] blocks before it goes on.
//!
//! The loop pumps every [`PUMP_MS`] while blocks wait, and keeps the half-written block between calls, so a loader
//! queue that fills mid-block costs a few milliseconds instead of the rest of that block.
//!
//! Nothing here may use the stack for samples: `audio_write` and `adpcm::decode_block` only take buffers inside the
//! app block, so every sample buffer is a `static mut`, and so is the PCM chunk handed to the loader.

use crate::model::Model;
use cmf_wp2_app::{adpcm, Api};

/// The rate the phone asks for: the watch plays 16 kHz and receives 2/3 of it when the link is slow.
pub const PLAY_KHZ: u8 = 16;
/// Codes in a block the phone sends: 119 code bytes, 3 header bytes and the 5-byte frame make its 128-byte limit.
/// 238 samples at 8 kHz, 29.75 ms - the block length has to be the phone's, or the two count the ring differently.
pub const BLOCK_CODES: usize = 119;
/// The widest block a host may send (the full IMA width), so the sample and ring buffers have room for one.
const MAX_CODES: usize = 122;
/// A block's samples: two per code, at the widest block.
const BLOCK_SAMPLES: usize = MAX_CODES * 2;
/// The most samples one block makes after the 2 -> 3 interpolation.
const OUT_SAMPLES: usize = BLOCK_SAMPLES * 3 / 2 + 4;

/// How often the app wakes while blocks wait for the speaker: the loader drains a block every 30 ms, and a block that
/// is handed over late is a gap in the sound.
pub const PUMP_MS: u32 = 8;

/// Blocks the app holds: 184 at 29.75 ms is 5.5 s - the ring size that played well on the watch.
const RING: usize = 184;
/// Blocks that have to be here before the speaker starts: 170, 5.06 s. This is the whole defence against a stutter,
/// and it is also the delay between the song and the watch.
const PREBUF: usize = 170;
/// Blocks that have to be here after the ring ran dry: three quarters of the first prime, the ratio Watch Music uses.
const PREBUF_AGAIN: usize = PREBUF * 3 / 4;
/// A phone that stops filling the ring (the end of a song, a stall) still gets sound after this long, with whatever
/// arrived - a watch that waited for a full [`PREBUF`] from a phone that never fills it would stay silent for good.
const START_MS: u32 = 8000;

/// A block as it comes off the wire: 3 header bytes and at most 122 codes, with a byte to spare.
const MAX_BLOCK: usize = 3 + MAX_CODES + 1;

static mut RING_BUF: [[u8; MAX_BLOCK]; RING] = [[0; MAX_BLOCK]; RING];
static mut RING_LEN: [u8; RING] = [0; RING];
static mut SAMPLES: [i16; BLOCK_SAMPLES] = [0; BLOCK_SAMPLES];
static mut OUT: [i16; OUT_SAMPLES] = [0; OUT_SAMPLES];
static mut PCM: [u8; OUT_SAMPLES * 2] = [0; OUT_SAMPLES * 2];

/// One second-order section, Q14 coefficients, `y[n] = (b0 x[n] + b1 x[n-1] + b2 x[n-2] - a1 y[n-1] - a2 y[n-2])`.
/// The sum of five Q14 products overflows an i32, so it is accumulated in i64.
#[derive(Clone, Copy)]
struct Biquad {
    b0: i32,
    b1: i32,
    b2: i32,
    a1: i32,
    a2: i32,
    x1: i32,
    x2: i32,
    y1: i32,
    y2: i32,
}

impl Biquad {
    const fn new(b0: i32, b1: i32, b2: i32, a1: i32, a2: i32) -> Biquad {
        Biquad { b0, b1, b2, a1, a2, x1: 0, x2: 0, y1: 0, y2: 0 }
    }

    fn run(&mut self, x: i32) -> i32 {
        let acc = i64::from(self.b0) * i64::from(x)
            + i64::from(self.b1) * i64::from(self.x1)
            + i64::from(self.b2) * i64::from(self.x2)
            - i64::from(self.a1) * i64::from(self.y1)
            - i64::from(self.a2) * i64::from(self.y2);
        let y = (acc >> 14) as i32;
        self.x2 = self.x1;
        self.x1 = x;
        self.y2 = self.y1;
        self.y1 = y;
        y.clamp(-32768, 32767)
    }
}

/// Fourth-order Butterworth at 4.8 kHz for 16 kHz audio: two sections, the two Qs of a 4th-order Butterworth
/// (0.5412 and 1.3066). Coefficients in Q14, from the RBJ cookbook at w0 = 2*pi*4800/16000.
const fn lowpass() -> [Biquad; 2] {
    [
        Biquad::new(5708, 11416, 5708, 5390, 1058),
        Biquad::new(7862, 15725, 7862, 7426, 7642),
    ]
}

/// The stream's state. The loader starts the speaker at the first write and drains its own queue; the ring in front
/// of it is what absorbs a link that runs late.
pub struct Stream {
    open: bool,
    /// The stream comes at 2/3 of the play rate and is interpolated.
    up: bool,
    /// The oldest block in the ring, and how many are in it.
    head: usize,
    count: usize,
    /// Enough blocks came to start the sound.
    primed: bool,
    /// The sound started once already: after a dry spell it waits for [`PREBUF_AGAIN`] instead of [`PREBUF`].
    started: bool,
    /// When the ring started filling, so a phone that never fills it still gets sound.
    filling_from: u32,
    /// 0..=100, squared before it is applied (the stock track level on a real watch is all or nothing).
    vol: u8,
    filter: [Biquad; 2],
    /// The last sample of the previous block, for the interpolation across the block boundary.
    hold: i16,
    /// `hold` is a real sample (the first block has nothing to carry).
    carried: bool,
    /// The block being played: its PCM in `PCM`, and how many bytes of it the loader took.
    pcm_len: usize,
    pcm_off: usize,
}

impl Stream {
    pub const fn new() -> Stream {
        Stream {
            open: false,
            up: false,
            head: 0,
            count: 0,
            primed: false,
            started: false,
            filling_from: 0,
            vol: 100,
            filter: lowpass(),
            hold: 0,
            carried: false,
            pcm_len: 0,
            pcm_off: 0,
        }
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    /// Blocks are waiting for the speaker: the loop has to wake for them.
    pub fn waiting(&self) -> bool {
        self.open && (self.count > 0 || self.pcm_off < self.pcm_len)
    }

    /// The phone asked for the watch's speaker (`M1o rate up`).
    pub fn open(&mut self, api: &Api, rate_khz: u8, up: bool) {
        self.stop(api);
        self.open = api.audio_open(rate_khz) == 0;
        self.up = up;
        self.head = 0;
        self.count = 0;
        self.primed = false;
        self.started = false;
        self.filling_from = api.now().max(1);
        self.hold = 0;
        self.carried = false;
        self.pcm_len = 0;
        self.pcm_off = 0;
        self.filter = lowpass();
        let _ = api.audio_volume(100);
        if self.open {
            api.send(&Model::ready_frame());
        }
    }

    pub fn stop(&mut self, api: &Api) {
        if self.open {
            let _ = api.audio_close();
        }
        self.open = false;
        self.head = 0;
        self.count = 0;
        self.primed = false;
        self.started = false;
        self.pcm_len = 0;
        self.pcm_off = 0;
    }

    pub fn set_volume(&mut self, percent: u8) {
        self.vol = percent.min(100);
    }

    pub fn volume(&self) -> u8 {
        self.vol
    }

    /// One ADPCM block (`M1a seq block`). It goes into the ring where it lands and plays in that order: the `seq` is
    /// not used for ordering, exactly as in Watch Music. A block that arrives when the ring is full is dropped - the
    /// ring is already as far ahead of the speaker as it can be.
    pub fn block(&mut self, api: &Api, _seq: u16, block: &[u8]) {
        if !self.open || block.is_empty() || self.count >= RING {
            return;
        }
        let slot = (self.head + self.count) % RING;
        let len = block.len().min(MAX_BLOCK);
        let buf = unsafe { &mut *core::ptr::addr_of_mut!(RING_BUF) };
        buf[slot][..len].copy_from_slice(&block[..len]);
        let lens = unsafe { &mut *core::ptr::addr_of_mut!(RING_LEN) };
        lens[slot] = len as u8;
        self.count += 1;
        self.pump(api);
    }

    /// Gives the speaker the sound while its queue has room: the next block is decoded when the one before it is all
    /// taken. A ring that ran dry waits for a fresh prime before it goes on.
    pub fn pump(&mut self, api: &Api) {
        if !self.open {
            return;
        }
        if !self.primed {
            let need = if self.started { PREBUF_AGAIN } else { PREBUF };
            let waited = api.now().wrapping_sub(self.filling_from) >= START_MS;
            if self.count < need && !(waited && self.count > 0) {
                return;
            }
            self.primed = true;
            self.started = true;
        }
        loop {
            if self.pcm_off >= self.pcm_len {
                if self.count == 0 {
                    // The ring ran dry: the next sound waits for a fresh prime, so a slow moment is not heard.
                    self.primed = false;
                    return;
                }
                let at = self.head;
                let len = unsafe { *core::ptr::addr_of!(RING_LEN) }[at] as usize;
                let block = unsafe { &*core::ptr::addr_of!(RING_BUF) }[at];
                self.head = (self.head + 1) % RING;
                self.count -= 1;
                let decoded = decode_into(&block[..len.min(MAX_BLOCK)]);
                self.pcm_off = 0;
                self.pcm_len = 0;
                if decoded == 0 {
                    // Not a block: nothing to play, and holding it would stall every block behind it.
                    continue;
                }
                let n = if self.up { self.interpolate(decoded) } else { self.copy(decoded) };
                self.pcm_len = self.pack(n);
                if self.pcm_len == 0 {
                    continue;
                }
            }
            let pcm = unsafe { &*core::ptr::addr_of!(PCM) };
            let took = api.audio_write(&pcm[self.pcm_off..self.pcm_len]);
            if took < 0 {
                // The speaker is gone (a call, an alarm, the panel going dark): close the stream, so the app sees it
                // closed and opens it again.
                self.stop(api);
                return;
            }
            let took = (took as usize) & !1;
            if took == 0 {
                // The loader's queue is full: it drains in 30 ms, and the block keeps its place until then.
                return;
            }
            self.pcm_off = (self.pcm_off + took).min(self.pcm_len);
        }
    }

    /// The 2 -> 3 interpolation: three samples for every two, at the input's times 0, 2/3 and 4/3. The sample at 4/3
    /// lands past the end of the block, so it is carried over to the next block's first call instead of guessing it.
    /// 244 input samples make 366 output samples, the same 732 bytes the loader counts.
    fn interpolate(&mut self, n: usize) -> usize {
        let samples = unsafe { &*core::ptr::addr_of!(SAMPLES) };
        let out = unsafe { &mut *core::ptr::addr_of_mut!(OUT) };
        let mut o = 0usize;
        if self.carried && n > 0 && o < OUT_SAMPLES {
            // The tail the previous block left: between its last sample and this block's first.
            let s = (2 * i32::from(self.hold) + i32::from(samples[0])) / 3;
            out[o] = self.shape(s) as i16;
            o += 1;
        }
        let mut i = 0usize;
        while i + 1 < n {
            let a = i32::from(samples[i]);
            let b = i32::from(samples[i + 1]);
            if o + 2 > OUT_SAMPLES {
                break;
            }
            out[o] = self.shape(a) as i16;
            out[o + 1] = self.shape((a + 2 * b) / 3) as i16;
            o += 2;
            if i + 2 >= n || o >= OUT_SAMPLES {
                // The last pair: its 4/3 sample needs this block's next sample, so the next block makes it.
                self.hold = samples[n - 1];
                self.carried = true;
                break;
            }
            out[o] = self.shape((2 * b + i32::from(samples[i + 2])) / 3) as i16;
            o += 1;
            i += 2;
        }
        o
    }

    /// The 8 kHz path: no rate change, and no filter either - the phone already limits the band to 3.4 kHz, so the
    /// only shaping left is the volume. A low-pass here would only take the top octave off the sound.
    fn copy(&mut self, n: usize) -> usize {
        let samples = unsafe { &*core::ptr::addr_of!(SAMPLES) };
        let out = unsafe { &mut *core::ptr::addr_of_mut!(OUT) };
        let n = n.min(OUT_SAMPLES);
        for i in 0..n {
            out[i] = self.level(i32::from(samples[i])) as i16;
        }
        n
    }

    /// The low-pass and the volume, one sample at a time: the 16 kHz path, where the interpolation's images have to go.
    fn shape(&mut self, s: i32) -> i32 {
        let y = self.filter[0].run(s);
        let y = self.filter[1].run(y);
        self.level(y)
    }

    /// The volume alone, one sample at a time.
    fn level(&mut self, s: i32) -> i32 {
        // Volume squared, Q15: 100 % is unity, 50 % is a quarter of it, and the crown's steps sound even.
        let v = i32::from(self.vol);
        let gain = v * v * 32768 / 10000;
        (s * gain) >> 15
    }

    /// Packs `n` samples of `OUT` into `PCM` (16-bit little endian) and returns the byte count.
    fn pack(&mut self, n: usize) -> usize {
        let out = unsafe { &*core::ptr::addr_of!(OUT) };
        let pcm = unsafe { &mut *core::ptr::addr_of_mut!(PCM) };
        let n = n.min(OUT_SAMPLES);
        for i in 0..n {
            let [lo, hi] = out[i].to_le_bytes();
            pcm[2 * i] = lo;
            pcm[2 * i + 1] = hi;
        }
        n * 2
    }
}

/// `adpcm::decode_block` into the samples static; returns the sample count (0 for a bad block).
fn decode_into(block: &[u8]) -> usize {
    let samples = unsafe { &mut *core::ptr::addr_of_mut!(SAMPLES) };
    let scratch = unsafe { &mut *core::ptr::addr_of_mut!(PCM) };
    let n = adpcm::decode_block(block, scratch);
    if n == 0 || n / 2 > BLOCK_SAMPLES {
        return 0;
    }
    for (i, pair) in scratch[..n].chunks_exact(2).enumerate() {
        samples[i] = i16::from_le_bytes([pair[0], pair[1]]);
    }
    n / 2
}

#[cfg(test)]
mod tests {
    extern crate std;
    use super::*;
    static BUFFERS: std::sync::Mutex<()> = std::sync::Mutex::new(());

    fn rms(samples: &[i16]) -> f64 {
        let sum: f64 = samples.iter().skip(256).map(|s| f64::from(*s) * f64::from(*s)).sum();
        (sum / (samples.len() - 256) as f64).sqrt()
    }

    fn sine(hz: f64, n: usize) -> std::vec::Vec<i16> {
        (0..n)
            .map(|i| (10000.0 * (2.0 * std::f64::consts::PI * hz * i as f64 / 16_000.0).sin()) as i16)
            .collect()
    }

    fn filtered(hz: f64) -> std::vec::Vec<i16> {
        let mut f = lowpass();
        let mut out = std::vec::Vec::new();
        for s in sine(hz, 4_000) {
            let a = f[0].run(i32::from(s));
            let b = f[1].run(a);
            out.push(b as i16);
        }
        out
    }

    #[test]
    fn the_low_pass_keeps_music_and_cuts_the_image() {
        let pass = rms(&filtered(1_000.0));
        let stop = rms(&filtered(6_000.0));
        assert!(pass > 500.0, "1 kHz passes ({pass})");
        assert!(stop < pass / 3.0, "6 kHz is cut ({stop} against {pass})");
    }

    #[test]
    fn a_block_decodes_to_its_samples() {
        let _buffers = BUFFERS.lock().unwrap();
        // An all-zero block: predictor 0, index 0, codes 0 (no step) - silent samples.
        let mut block = [0u8; 3 + 8];
        block[2] = 0;
        assert_eq!(decode_into(&block), 16);
        let samples = unsafe { &*core::ptr::addr_of!(SAMPLES) };
        assert!(samples[..16].iter().all(|s| *s == 0));
        // A header with an index past the table is not a block.
        assert_eq!(decode_into(&[0, 0, 89, 0]), 0);
        assert_eq!(decode_into(&[0, 0]), 0);
    }

    #[test]
    fn the_interpolation_makes_three_samples_of_two() {
        let _buffers = BUFFERS.lock().unwrap();
        let mut s = Stream::new();
        s.up = true;
        // unity filter and volume, so the samples come out as interpolated
        s.filter = [Biquad::new(16384, 0, 0, 0, 0), Biquad::new(16384, 0, 0, 0, 0)];
        let samples = unsafe { &mut *core::ptr::addr_of_mut!(SAMPLES) };
        for (i, v) in [0i16, 300, 600, 900].into_iter().enumerate() {
            samples[i] = v;
        }
        let n = s.interpolate(4);
        // 4 inputs: 0, 200, 400, 600, 800 - and the sample between 900 and the next block is carried.
        assert_eq!(n, 5);
        let out = unsafe { &*core::ptr::addr_of!(OUT) };
        assert_eq!(&out[..5], &[0, 200, 400, 600, 800]);
        assert!(s.carried);
        assert_eq!(s.hold, 900);

        // The next block starts with the carried tail: (2 * 900 + 1200) / 3 = 1000, then its own interpolation.
        let samples = unsafe { &mut *core::ptr::addr_of_mut!(SAMPLES) };
        for (i, v) in [1200i16, 1500, 1800, 2100].into_iter().enumerate() {
            samples[i] = v;
        }
        let n = s.interpolate(4);
        let out = unsafe { &*core::ptr::addr_of!(OUT) };
        assert_eq!(n, 6);
        assert_eq!(out[0], 1000);
        assert_eq!(out[1], 1200);
        assert_eq!(out[2], 1400);
    }

    #[test]
    fn the_volume_is_squared() {
        let mut s = Stream::new();
        s.filter = [Biquad::new(16384, 0, 0, 0, 0), Biquad::new(16384, 0, 0, 0, 0)];
        s.set_volume(100);
        assert_eq!(s.shape(1000), 1000);
        s.set_volume(50);
        assert_eq!(s.shape(1000), 250);
        s.set_volume(0);
        assert_eq!(s.shape(1000), 0);
    }

    #[test]
    fn the_prime_is_five_seconds() {
        // 238 samples a block at 8 kHz: 29.75 ms.
        let samples = PREBUF * BLOCK_CODES * 2;
        assert!(samples >= 5 * 8_000, "the prime is {samples} samples at 8 kHz");
        assert!(RING > PREBUF, "the ring holds the prime and more");
        assert!(PREBUF_AGAIN < PREBUF, "a dry ring waits for less than the first prime");
    }

    #[test]
    fn a_block_is_476_bytes_at_8_khz_and_714_upsampled() {
        let _buffers = BUFFERS.lock().unwrap();
        let mut s = Stream::new();
        let samples = unsafe { &mut *core::ptr::addr_of_mut!(SAMPLES) };
        for i in 0..BLOCK_CODES * 2 {
            samples[i] = 100;
        }
        let n = s.copy(BLOCK_CODES * 2);
        assert_eq!(s.pack(n), 476);
        s.up = true;
        s.filter = [Biquad::new(16384, 0, 0, 0, 0), Biquad::new(16384, 0, 0, 0, 0)];
        // A block after the first one starts with the tail the block before it carried over.
        s.carried = true;
        s.hold = 100;
        let n = s.interpolate(BLOCK_CODES * 2);
        assert_eq!(s.pack(n), 714);
    }

    #[test]
    fn a_stream_that_was_never_opened_is_closed() {
        let s = Stream::new();
        assert!(!s.is_open());
        assert!(!s.waiting());
        assert_eq!(s.count, 0);
        assert_eq!(s.vol, 100);
        assert!(!s.primed);
    }
}
