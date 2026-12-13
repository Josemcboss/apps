#![cfg_attr(any(target_os = "none", wp2_sim), no_main, cfg_attr(target_os = "none", no_std))]

mod zones;

#[cfg(not(any(target_os = "none", wp2_sim)))]
fn main() {}

#[cfg(any(target_os = "none", wp2_sim))]
mod device {
    use crate::zones::{Alarm, Range, Zone};
    use cmf_wp2_app::{Api, BUTTON, CROWN, HEART, PAUSE, RESUME, TOUCH_DOWN};
    use core::fmt::Write;

    cmf_wp2_app::entry!(main);
    cmf_wp2_app::app_icon!();

    const BLACK: u16 = 0x0000;
    const WHITE: u16 = 0xFFFF;
    const GREY: u16 = 0x8410;
    const DARK: u16 = 0x39E7;
    const GREEN: u16 = 0x07E0;
    const BLUE: u16 = 0x3D7F;
    const RED: u16 = 0xF800;
    const RANGE_TOP: i16 = 320;
    const DUTY: u16 = 600;
    const FREQ: u16 = 31; // the stock motor frequency (vibration-lab's STOCK_FREQUENCY)
    // (motor on?, ms): below the zone = one long buzz, above = two short ones
    const BELOW: &[(bool, u16)] = &[(true, 400)];
    const ABOVE: &[(bool, u16)] = &[(true, 150), (false, 150), (true, 150)];

    struct Line {
        buf: [u8; 32],
        len: usize,
    }

    impl Line {
        fn new() -> Self {
            Line { buf: [0; 32], len: 0 }
        }
        fn as_str(&self) -> &str {
            core::str::from_utf8(&self.buf[..self.len]).unwrap_or("")
        }
    }

    impl Write for Line {
        fn write_str(&mut self, s: &str) -> core::fmt::Result {
            let n = s.len().min(self.buf.len() - self.len);
            self.buf[self.len..self.len + n].copy_from_slice(&s.as_bytes()[..n]);
            self.len += n;
            Ok(())
        }
    }

    fn centred(api: &Api, y: i16, text: &str, colour: u16) {
        // the canvas font is 16 px per glyph
        let x = api.width as i16 / 2 - text.len() as i16 * 8;
        api.text(x, y, text, colour);
    }

    fn draw(api: &Api, bpm: i16, range: Range, editing_high: bool) {
        api.rect(0, 0, api.width, api.height, BLACK);
        let zone = range.zone(bpm);
        let (status, colour) = match zone {
            Zone::NoReading if bpm < 0 => ("No HR on this watch", RED),
            Zone::NoReading => ("Reading pulse...", GREY),
            Zone::Below => ("SPEED UP", BLUE),
            Zone::In => ("IN ZONE", GREEN),
            Zone::Above => ("SLOW DOWN", RED),
        };
        let mut big = Line::new();
        if bpm > 0 {
            let _ = write!(big, "{} bpm", bpm);
        } else {
            let _ = write!(big, "-- bpm");
        }
        centred(api, 150, big.as_str(), WHITE);
        centred(api, 210, status, colour);

        // two halves: tap one to pick it, turn the crown to change it
        let half = api.width as i16 / 2;
        let sel = if editing_high { half } else { 0 };
        api.rect(sel + 30, RANGE_TOP - 10, (half - 50) as u16, 44, DARK);
        let mut low = Line::new();
        let _ = write!(low, "Low {}", range.low);
        let mut high = Line::new();
        let _ = write!(high, "High {}", range.high);
        api.text(50, RANGE_TOP, low.as_str(), if editing_high { WHITE } else { colour_or(colour) });
        api.text(half + 30, RANGE_TOP, high.as_str(), if editing_high { colour_or(colour) } else { WHITE });
        centred(api, RANGE_TOP + 60, "tap + crown", GREY);
        api.show();
    }

    fn colour_or(c: u16) -> u16 {
        if c == GREY { WHITE } else { c }
    }

    fn save(api: &Api, range: Range) {
        api.save(&range.to_bytes());
    }

    fn stop(api: &Api) {
        api.vibrate(0, 0);
        api.heart_rate(false);
        api.keep_screen_on(false);
    }

    fn main(api: &'static Api) -> i32 {
        let mut buf = [0u8; 8];
        let n = api.load(&mut buf);
        let mut range = if n > 0 { Range::from_bytes(&buf[..n as usize]).unwrap_or_default() } else { Range::default() };
        let saved = range;
        let mut editing_high = false;
        let mut bpm: i16 = 0;
        let mut alarm = Alarm::default();
        // the buzz being played: remaining steps and when the current one ends
        let mut buzz: &[(bool, u16)] = &[];
        let mut step_end: u32 = 0;

        // the simulator's lv_submit always fails (its pulse is faked); the WP3 loader has no heart rate yet (-19)
        if api.heart_rate(true) >= 0 || cfg!(wp2_sim) {
            api.keep_screen_on(true);
        } else {
            bpm = -1; // no sensor: say so instead of "Reading pulse..." forever
        }
        draw(api, bpm, range, editing_high);
        loop {
            let timeout = if buzz.is_empty() { u32::MAX } else { (step_end.wrapping_sub(api.now()) as i32).max(0) as u32 };
            #[cfg(wp2_sim)]
            let timeout = timeout.min(1000);
            let event = api.event(timeout);
            // the simulator has no pulse sensor: a fake one sweeping 180 → 100 → 180 bpm every 40 s
            #[cfg(wp2_sim)]
            let event = event.or_else(|| {
                let t = (api.now() / 1000 % 40) as i16;
                Some(cmf_wp2_app::Event { kind: HEART, _pad: 0, x: 0, y: 0, delta: 100 + 4 * (t - 20).abs() })
            });
            if !buzz.is_empty() && (step_end.wrapping_sub(api.now()) as i32) <= 0 {
                buzz = &buzz[1..];
                match buzz.first() {
                    Some(&(on, ms)) => {
                        api.vibrate(if on { DUTY } else { 0 }, FREQ);
                        step_end = api.now().wrapping_add(ms as u32);
                    }
                    None => {
                        api.vibrate(0, 0);
                    }
                }
            }
            let Some(e) = event else { continue };
            match e.kind {
                HEART => {
                    bpm = e.delta;
                    let zone = range.zone(bpm);
                    if buzz.is_empty() && alarm.check(zone, api.now() / 1000) {
                        buzz = if zone == Zone::Below { BELOW } else { ABOVE };
                        api.vibrate(DUTY, FREQ);
                        step_end = api.now().wrapping_add(buzz[0].1 as u32);
                    }
                }
                TOUCH_DOWN => editing_high = e.x >= api.width as i16 / 2,
                CROWN if e.delta != 0 => range.adjust(editing_high, e.delta.signum()),
                PAUSE => {
                    buzz = &[];
                    api.vibrate(0, 0);
                    continue;
                }
                RESUME => {}
                BUTTON => {
                    if range != saved {
                        save(api, range);
                    }
                    stop(api);
                    return 0;
                }
                _ => continue,
            }
            draw(api, bpm, range, editing_high);
        }
    }
}
