#![cfg_attr(any(target_os = "none", wp2_sim), no_main, cfg_attr(target_os = "none", no_std))]

mod model;

#[cfg(not(any(target_os = "none", wp2_sim)))]
fn main() {}

#[cfg(any(target_os = "none", wp2_sim))]
mod device {
    use crate::model::{Find, Model, Status};
    use cmf_wp2_app::{Api, BUTTON, CROWN, MESSAGE, MSG_MAX, PAUSE, RESUME, TOUCH_DOWN};
    use companion_rpc::{HIDDEN, Notification, utf8_cut};
    use core::fmt::Write;

    cmf_wp2_app::entry!(main);
    cmf_wp2_app::app_icon!();

    const BLACK: u16 = 0x0000;
    const WHITE: u16 = 0xFFFF;
    const GREY: u16 = 0x8410;
    const DARK: u16 = 0x2104;
    const ACCENT: u16 = 0xFD20;
    const RED: u16 = 0xF800;
    const GREEN: u16 = 0x07E0;
    const BTN_TOP: i16 = 50;
    const BTN_H: i16 = 64;
    const LIST_TOP: i16 = 150;
    const ROW_H: i16 = 64;
    const ROWS: usize = 4;
    // shortcut: the canvas font is 16 px per glyph, ~20 fit inside the round screen; measure again if the font changes
    const ROW_CHARS: usize = 20;
    const BIG_CHARS: usize = 20;

    struct Line {
        buf: [u8; 48],
        len: usize,
    }

    impl Line {
        fn new() -> Self {
            Line { buf: [0; 48], len: 0 }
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
        api.text(api.width as i16 / 2 - text.len() as i16 * 8, y, text, colour);
    }

    fn hidden_or<'a>(n: &'a Notification) -> &'a str {
        if n.flags & HIDDEN != 0 || n.text.is_empty() { "(hidden on phone)" } else { n.text.as_str() }
    }

    fn draw_list(api: &Api, m: &Model, top: usize) {
        api.rect(0, 0, api.width, api.height, BLACK);
        let (label, colour) = match m.find_state {
            Find::Idle => ("FIND PHONE", ACCENT),
            Find::Sending => ("Calling phone...", GREY),
            Find::Ringing => ("Phone is ringing", GREEN),
            Find::Ask => ("Allow on phone", ACCENT),
            Find::Denied => ("Off on phone", RED),
            Find::Failed => ("No answer, retry", RED),
        };
        let x = api.width as i16 / 2 - 140;
        api.rect(x, BTN_TOP, 280, BTN_H as u16, DARK);
        centred(api, BTN_TOP + 24, label, colour);

        let note = match m.status {
            _ if m.silent() => Some("Phone not answering"),
            Status::Loading => Some("Loading..."),
            Status::Ask => Some("Allow on phone"),
            Status::Denied => Some("Off on phone"),
            Status::Unavailable => Some("Android only"),
            Status::Ok if m.n == 0 => Some("No notifications"),
            Status::Ok => None,
        };
        if let Some(text) = note {
            centred(api, LIST_TOP + 60, text, GREY);
        } else {
            for (row, n) in m.notes[top..m.n].iter().flatten().take(ROWS).enumerate() {
                let y = LIST_TOP + row as i16 * ROW_H;
                let mut head = Line::new();
                let _ = write!(head, "{}  {}m", utf8_cut(n.app.as_str().as_bytes(), 12), n.age);
                api.text(73, y, head.as_str(), ACCENT);
                api.text(73, y + 26, utf8_cut(hidden_or(n).as_bytes(), ROW_CHARS), WHITE);
            }
            if m.n > ROWS {
                let mut pos = Line::new();
                let _ = write!(pos, "{}/{}", top + 1, m.n);
                centred(api, LIST_TOP + ROWS as i16 * ROW_H + 4, pos.as_str(), GREY);
            }
        }
        api.show();
    }

    /// One notification in large rows of BIG_CHARS, e.g. to read a login code.
    fn draw_detail(api: &Api, n: &Notification) {
        api.rect(0, 0, api.width, api.height, BLACK);
        centred(api, 80, utf8_cut(n.app.as_str().as_bytes(), BIG_CHARS), ACCENT);
        let mut rest = hidden_or(n);
        let mut y = 140;
        while !rest.is_empty() && y < 380 {
            let (line, more) = crate::model::next_line(rest, BIG_CHARS);
            centred(api, y, line, WHITE);
            rest = more;
            y += 40;
        }
        centred(api, 400, "tap to go back", GREY);
        api.show();
    }

    fn send_due(api: &Api, m: &mut Model) {
        while let Some(req) = m.poll(api.now()) {
            if api.send(&req) == -11 {
                break; // outbox full: the retry timer sends it again
            }
        }
    }

    fn main(api: &'static Api) -> i32 {
        let mut m = Model::new();
        let mut top = 0usize;
        let mut detail: Option<usize> = None;
        let mut msg = [0u8; MSG_MAX];
        let mut paused = false;
        m.ask_now(api.now());
        draw_list(api, &m, top);
        loop {
            if !paused {
                send_due(api, &mut m);
            }
            let wait = if paused { u32::MAX } else { m.wait(api.now()) };
            let Some(e) = api.event(wait) else {
                // a due retry (or giving up) changes find_state / silent(): poll first, then draw
                send_due(api, &mut m);
                if detail.is_none() {
                    draw_list(api, &m, top);
                }
                continue;
            };
            match e.kind {
                BUTTON => return 0,
                PAUSE => {
                    paused = true;
                    continue;
                }
                RESUME => {
                    paused = false;
                    m.ask_now(api.now());
                }
                MESSAGE => {
                    let mut changed = false;
                    while let Some(r) = api.recv(&mut msg) {
                        changed |= m.reply(r, api.now());
                    }
                    if !changed || detail.is_some() {
                        continue;
                    }
                    top = top.min(m.n.saturating_sub(1));
                }
                TOUCH_DOWN if detail.is_some() => detail = None,
                TOUCH_DOWN if e.y >= BTN_TOP && e.y < BTN_TOP + BTN_H => m.find_phone(api.now()),
                TOUCH_DOWN if e.y >= LIST_TOP && m.status == Status::Ok => {
                    let i = top + ((e.y - LIST_TOP) / ROW_H) as usize;
                    if ((e.y - LIST_TOP) / ROW_H) < ROWS as i16 && i < m.n {
                        detail = Some(i);
                    }
                }
                CROWN if e.delta != 0 && detail.is_none() => {
                    top = (top as i32 + e.delta.signum() as i32).clamp(0, m.n.saturating_sub(ROWS) as i32) as usize;
                }
                _ => continue,
            }
            match detail.and_then(|i| m.notes[i]) {
                Some(n) => draw_detail(api, &n),
                None => draw_list(api, &m, top),
            }
        }
    }
}
