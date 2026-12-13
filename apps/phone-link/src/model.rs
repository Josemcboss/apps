//! Talking to FMC Companion: the notification list and "find my phone". No watch API here, so `cargo test` runs it.

use companion_rpc::{self as rpc, Call, Msg, Notification};

/// Notifications asked for, the most the phone sends.
pub const LIMIT: usize = 10;
/// Refresh the list this often while the app is open.
pub const PERIOD_MS: u32 = 30_000;
/// After `ASK` (the phone posted "allow?"), ask again this often.
pub const ASK_AGAIN_MS: u32 = 10_000;
/// Sends of one "find phone" before giving up on an answer.
pub const FIND_TRIES: u8 = 3;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Status {
    Loading,
    Ok,
    Ask,
    Denied,
    /// iOS (no notification access), or nothing the phone can do now.
    Unavailable,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Find {
    Idle,
    Sending,
    Ringing,
    Ask,
    Denied,
    /// Unavailable, rate-limited (one per 10 s) or no answer.
    Failed,
}

pub struct Model {
    ids: u8,
    list: Call,
    find: Call,
    find_tries: u8,
    incoming: [Option<Notification>; LIMIT],
    pub notes: [Option<Notification>; LIMIT],
    pub n: usize,
    pub status: Status,
    pub find_state: Find,
}

impl Model {
    pub fn new() -> Model {
        Model {
            ids: 0,
            list: Call::new(PERIOD_MS),
            find: Call::new(10_000),
            find_tries: 0,
            incoming: [None; LIMIT],
            notes: [None; LIMIT],
            n: 0,
            status: Status::Loading,
            find_state: Find::Idle,
        }
    }

    /// Ask for the list at once (start, `RESUME`).
    pub fn ask_now(&mut self, now: u32) {
        self.list.now(now);
    }

    pub fn find_phone(&mut self, now: u32) {
        self.find.now(now);
        self.find_tries = 0;
        self.find_state = Find::Sending;
    }

    /// The phone stopped answering the list.
    pub fn silent(&self) -> bool {
        self.list.silent()
    }

    /// A request to send now, if one is due: "find phone" first.
    pub fn poll(&mut self, now: u32) -> Option<Msg> {
        if self.find.wait(now) == 0 {
            if self.find_tries >= FIND_TRIES {
                self.find.stop();
                self.find_state = Find::Failed;
            } else if let Some(id) = self.find.due(now, &mut self.ids) {
                self.find_tries += 1;
                return rpc::notify(id, rpc::NOTIFY_FIND_PHONE | rpc::NOTIFY_SOUND, "Find my phone", "Your watch is looking for this phone");
            }
        }
        let id = self.list.due(now, &mut self.ids)?;
        Some(rpc::notifications(id, LIMIT as u8))
    }

    /// Ms until [`Model::poll`] has something to do.
    pub fn wait(&self, now: u32) -> u32 {
        self.find.wait(now).min(self.list.wait(now))
    }

    /// One message from the phone. True = something on screen changed.
    pub fn reply(&mut self, m: &[u8], now: u32) -> bool {
        match self.find.take(m) {
            rpc::Got::Nothing => {}
            got => {
                self.find.stop();
                self.find_state = match got {
                    rpc::Got::Status(rpc::OK) => Find::Ringing,
                    rpc::Got::Status(rpc::ASK) => Find::Ask,
                    rpc::Got::Status(rpc::DENIED) => Find::Denied,
                    _ => Find::Failed,
                };
                return true;
            }
        }
        match self.list.take(m) {
            rpc::Got::Nothing => false,
            rpc::Got::Status(s) => {
                self.status = match s {
                    rpc::OK => {
                        self.n = 0; // OK with no records: nothing on the phone
                        Status::Ok
                    }
                    rpc::ASK => Status::Ask,
                    rpc::DENIED => Status::Denied,
                    _ => Status::Unavailable,
                };
                self.list.after(now, if self.status == Status::Ask { ASK_AGAIN_MS } else { PERIOD_MS });
                true
            }
            rpc::Got::Record { index, total, record, last } => {
                if (index as usize) < LIMIT {
                    self.incoming[index as usize] = Notification::decode(record);
                }
                if !last {
                    return false;
                }
                let n = (total as usize).min(LIMIT);
                self.notes = self.incoming;
                self.incoming = [None; LIMIT];
                // a record that didn't decode leaves a gap: close it up
                self.n = 0;
                for i in 0..n {
                    if let Some(note) = self.notes[i] {
                        self.notes[self.n] = Some(note);
                        self.n += 1;
                    }
                }
                self.status = Status::Ok;
                self.list.after(now, PERIOD_MS);
                true
            }
        }
    }
}


/// The first row of `text` that fits `max` bytes, broken at the last space when the text goes on (so a code is not
/// split), and the rest. Never returns an empty row for non-empty text.
pub fn next_line(text: &str, max: usize) -> (&str, &str) {
    let cut = companion_rpc::utf8_cut(text.as_bytes(), max);
    if cut.len() == text.len() {
        return (text, "");
    }
    let cut = if cut.is_empty() { &text[..text.chars().next().map_or(0, char::len_utf8)] } else { cut };
    if text[cut.len()..].starts_with(' ') {
        return (cut, &text[cut.len() + 1..]);
    }
    match cut.rfind(' ') {
        Some(at) if at > 0 => (&text[..at], &text[at + 1..]),
        _ => (cut, &text[cut.len()..]),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_break_at_spaces() {
        let t = "Your login code is 482913. Do not share it.";
        let (a, r) = next_line(t, 20);
        assert_eq!(a, "Your login code is");
        let (b, r) = next_line(r, 20);
        assert_eq!(b, "482913. Do not share");
        assert_eq!(next_line(r, 20), ("it.", ""));
        assert_eq!(next_line("abcdefghijklmnopqrstuvwxyz", 20).0, "abcdefghijklmnopqrst");
    }

    fn msg(id: u8, status: u8, index: u8, total: u8, record: &[u8]) -> Vec<u8> {
        let mut m = vec![b'R', b'1', b'A', id, status, index, total];
        m.extend(record);
        m
    }

    fn note(age: u16, flags: u8, app: &str, text: &str) -> Vec<u8> {
        let mut r = age.to_le_bytes().to_vec();
        r.push(flags);
        r.push(app.len() as u8);
        r.extend(app.as_bytes());
        r.extend(text.as_bytes());
        r
    }

    #[test]
    fn list_arrives_in_any_order() {
        let mut m = Model::new();
        m.ask_now(0);
        let q = m.poll(0).unwrap();
        // R1Q id method args
        assert_eq!(q.as_bytes()[4], rpc::method::NOTIFICATIONS);
        let id = q.as_bytes()[3];
        assert!(!m.reply(&msg(id, rpc::OK, 1, 2, &note(5, 0, "Bank", "Code: 482913")), 1));
        assert!(m.reply(&msg(id, rpc::OK, 0, 2, &note(1, 0, "Chat", "Ana: hi")), 2));
        assert_eq!((m.status, m.n), (Status::Ok, 2));
        assert_eq!(m.notes[0].unwrap().app.as_str(), "Chat");
        assert_eq!(m.notes[1].unwrap().text.as_str(), "Code: 482913");
        assert_eq!(m.wait(2), PERIOD_MS);
    }

    #[test]
    fn ask_then_empty() {
        let mut m = Model::new();
        m.ask_now(0);
        let id = m.poll(0).unwrap().as_bytes()[3];
        assert!(m.reply(&msg(id, rpc::ASK, 0, 0, &[]), 0));
        assert_eq!((m.status, m.wait(0)), (Status::Ask, ASK_AGAIN_MS));
        let id = m.poll(ASK_AGAIN_MS).unwrap().as_bytes()[3];
        assert!(!m.reply(&msg(id.wrapping_sub(1), rpc::OK, 0, 0, &[]), ASK_AGAIN_MS)); // an old id
        assert!(m.reply(&msg(id, rpc::OK, 0, 0, &[]), ASK_AGAIN_MS));
        assert_eq!((m.status, m.n), (Status::Ok, 0));
    }

    #[test]
    fn find_phone_rings_and_gives_up() {
        let mut m = Model::new();
        m.find_phone(0);
        let q = m.poll(0).unwrap();
        assert_eq!(q.as_bytes()[4], rpc::method::NOTIFY);
        assert!(m.reply(&msg(q.as_bytes()[3], rpc::OK, 0, 0, &[]), 1));
        assert!(m.poll(2).is_none());
        assert_eq!(m.find_state, Find::Ringing);

        // no answer: three sends, then Failed
        m.find_phone(100);
        let mut t = 100;
        for _ in 0..FIND_TRIES {
            assert_eq!(m.poll(t).unwrap().as_bytes()[4], rpc::method::NOTIFY);
            t += m.wait(t);
        }
        assert!(m.poll(t).is_none());
        assert_eq!(m.find_state, Find::Failed);
    }
}
