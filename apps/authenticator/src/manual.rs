use crate::keyboard::{self, Act, Key};
use crate::model::Account;
use zeroize::Zeroize;

pub const ENCODED_KEY_MAX: usize = (64usize * 8).div_ceil(5);
const KEY_ALPHABET: &[u8; 32] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";

#[derive(Clone, Copy, PartialEq)]
pub enum Field {
    Service,
    Account,
    Secret,
}

impl Field {
    pub fn title(self) -> &'static str {
        match self {
            Self::Service => "Service",
            Self::Account => "Account",
            Self::Secret => "Setup key",
        }
    }
}

pub struct Draft {
    pub field: Field,
    pub index: Option<usize>,
    pub digits: u8,
    pub period: u8,
    shift: bool,
    symbols: bool,
    labels: [[u8; 64]; 2],
    lengths: [usize; 2],
    key: [u8; 64],
    key_len: usize,
    // The SDK supplies the key layout. The editor owns its text and insertion point.
    input: [u8; ENCODED_KEY_MAX],
    input_len: usize,
    caret: usize,
}

impl Draft {
    pub const fn new() -> Self {
        Self {
            field: Field::Service,
            index: None,
            digits: 6,
            period: 30,
            shift: false,
            symbols: false,
            labels: [[0; 64]; 2],
            lengths: [0; 2],
            key: [0; 64],
            key_len: 0,
            input: [0; ENCODED_KEY_MAX],
            input_len: 0,
            caret: 0,
        }
    }

    pub fn clear_input(&mut self) {
        self.input.zeroize();
        self.input_len = 0;
        self.caret = 0;
    }

    pub fn reset(&mut self) {
        self.clear_input();
        self.key.zeroize();
        self.key_len = 0;
        self.lengths = [0; 2];
        self.index = None;
        self.digits = 6;
        self.period = 30;
    }

    pub fn load(&mut self, index: usize, account: &Account, digits: u8, period: u8, key: &[u8]) {
        self.reset();
        self.index = Some(index);
        self.digits = digits;
        self.period = period;
        self.key[..key.len()].copy_from_slice(key);
        self.key_len = key.len();
        for (i, value) in [account.label(), account.subtitle()]
            .into_iter()
            .enumerate()
        {
            self.labels[i][..value.len()].copy_from_slice(value.as_bytes());
            self.lengths[i] = value.len();
        }
    }

    pub fn open(&mut self, field: Field) {
        self.clear_input();
        self.field = field;
        self.shift = field != Field::Secret;
        self.symbols = false;
        if field == Field::Secret {
            let mut encoded = [0; ENCODED_KEY_MAX];
            let bytes = self.encode_key(&mut encoded).as_bytes();
            self.input[..bytes.len()].copy_from_slice(bytes);
            self.input_len = bytes.len();
            encoded.zeroize();
        } else {
            let i = usize::from(field == Field::Account);
            self.input_len = self.lengths[i];
            self.input[..self.input_len].copy_from_slice(&self.labels[i][..self.input_len]);
        }
        self.caret = self.input_len;
        self.shift &= self.input_len == 0;
    }

    pub fn label(&self, i: usize) -> &str {
        core::str::from_utf8(&self.labels[i][..self.lengths[i]]).unwrap_or("")
    }

    pub fn encode_key<'a>(&self, out: &'a mut [u8; ENCODED_KEY_MAX]) -> &'a str {
        let key = &self.key[..self.key_len];
        let len = (key.len() * 8).div_ceil(5);
        for (i, symbol) in out[..len].iter_mut().enumerate() {
            let bit = i * 5;
            let pair =
                u16::from_be_bytes([key[bit / 8], key.get(bit / 8 + 1).copied().unwrap_or(0)]);
            *symbol = KEY_ALPHABET[((pair >> (11 - bit % 8)) & 31) as usize];
        }
        core::str::from_utf8(&out[..len]).unwrap_or("")
    }

    fn input_text(&self) -> &str {
        core::str::from_utf8(&self.input[..self.input_len]).unwrap_or("")
    }

    pub fn move_caret(&mut self, delta: i16) -> bool {
        let previous = self.caret;
        let text = self.input_text();
        self.caret = if delta < 0 {
            text[..self.caret]
                .char_indices()
                .next_back()
                .map_or(0, |(i, _)| i)
        } else if delta > 0 {
            self.caret + text[self.caret..].chars().next().map_or(0, char::len_utf8)
        } else {
            self.caret
        };
        self.caret != previous
    }

    pub fn preview(&self) -> (&str, &str) {
        let text = self.input_text();
        if self.field == Field::Secret {
            // Base32 input is ASCII. Keep both lines filled at either end of the key.
            let start = self
                .caret
                .saturating_sub(16)
                .min(text.len().saturating_sub(32));
            let end = (start + 32).min(text.len());
            return (&text[start..self.caret], &text[self.caret..end]);
        }
        let (before, after) = text.split_at(self.caret);
        let width = 15;
        let right = after
            .char_indices()
            .nth(width / 2)
            .map_or(after.len(), |(i, _)| i);
        let left = before
            .char_indices()
            .rev()
            .nth(width - after[..right].chars().count())
            .map_or(0, |(i, ch)| i + ch.len_utf8());
        (&before[left..], &after[..right])
    }

    #[inline(never)]
    pub fn keys(&self, f: &mut dyn FnMut(Key, i32, i32, i32)) {
        keyboard::each_key(self.symbols, f);
    }

    pub fn shifted(&self) -> bool {
        self.shift && !self.symbols
    }

    pub fn symbols(&self) -> bool {
        self.symbols
    }

    pub fn tap(&mut self, idx: usize) -> Act {
        let mut i = 0;
        let mut hit = None;
        self.keys(&mut |key, _, _, _| {
            if i == idx {
                hit = Some(key);
            }
            i += 1;
        });
        match hit {
            Some(Key::Action) => Act::Submit,
            Some(Key::Sym) => {
                self.symbols = !self.symbols;
                Act::Redraw
            }
            Some(Key::Shift) => {
                self.shift = !self.shift;
                Act::Redraw
            }
            Some(Key::Ch(c))
                if self.field == Field::Secret
                    && !matches!(c.to_ascii_uppercase(), b'A'..=b'Z' | b'2'..=b'7') =>
            {
                Act::None
            }
            Some(key) => self.type_key(key),
            None => Act::None,
        }
    }

    fn type_key(&mut self, key: Key) -> Act {
        let before = self.shifted();
        let symbol = match key {
            Key::Del if self.caret > 0 => {
                let end = self.caret;
                self.move_caret(-1);
                self.input.copy_within(end..self.input_len, self.caret);
                let remaining = self.input_len - (end - self.caret);
                self.input[remaining..self.input_len].zeroize();
                self.input_len = remaining;
                self.shift = self.input_len == 0 && self.field != Field::Secret;
                None
            }
            Key::Ch(c) => Some(if self.field == Field::Secret || before {
                c.to_ascii_uppercase()
            } else {
                c
            }),
            Key::Space if self.field != Field::Secret => Some(b' '),
            _ => return Act::None,
        };
        if let Some(symbol) = symbol {
            let limit = if self.field == Field::Secret {
                ENCODED_KEY_MAX
            } else {
                self.labels[0].len()
            };
            if self.input_len == limit {
                return Act::None;
            }
            self.input
                .copy_within(self.caret..self.input_len, self.caret + 1);
            self.input[self.caret] = symbol;
            self.caret += 1;
            self.input_len += 1;
            self.shift = symbol == b' '
                && self.caret >= 2
                && matches!(self.input[self.caret - 2], b'.' | b'?' | b'!');
        }
        if before == self.shifted() {
            Act::Typed
        } else {
            Act::Redraw
        }
    }

    pub fn finish(&mut self) -> Result<(), &'static str> {
        let text = core::str::from_utf8(&self.input[..self.input_len])
            .unwrap_or("")
            .trim()
            .as_bytes();
        if self.field == Field::Secret {
            let mut key = [0; 64];
            let decoded = decode(text.iter().copied(), &mut key);
            if let Some(len) = decoded {
                self.key.copy_from_slice(&key);
                self.key_len = len;
            }
            key.zeroize();
            if decoded.is_none() {
                return Err("Check the setup key");
            }
        } else {
            let i = usize::from(self.field == Field::Account);
            if text.len() > if i == 0 { 46 } else { 64 } {
                return Err("Shorten this field");
            }
            if i == 0 && text.is_empty() {
                return Err("Enter a service name");
            }
            self.labels[i][..text.len()].copy_from_slice(text);
            self.lengths[i] = text.len();
        }
        self.clear_input();
        Ok(())
    }

    pub fn has_key(&self) -> bool {
        self.key_len > 0
    }

    pub fn record(&self) -> Option<(Account, &[u8])> {
        if !self.has_key() {
            return None;
        }
        Some((
            Account::decode(self.label(0).as_bytes(), self.label(1).as_bytes())?,
            &self.key[..self.key_len],
        ))
    }
}

fn decode(text: impl IntoIterator<Item = u8>, out: &mut [u8; 64]) -> Option<usize> {
    let (mut bits, mut buffer, mut count) = (0, 0_u16, 0);
    for symbol in text {
        if symbol.is_ascii_whitespace() {
            continue;
        }
        let symbol = symbol.to_ascii_uppercase();
        let value = match symbol {
            b'A'..=b'Z' => symbol - b'A',
            b'2'..=b'7' => symbol - b'2' + 26,
            _ => return None,
        };
        buffer = (buffer << 5) | u16::from(value);
        bits += 5;
        if bits >= 8 {
            bits -= 8;
            *out.get_mut(count)? = (buffer >> bits) as u8;
            count += 1;
            buffer &= (1 << bits) - 1;
        }
    }
    (bits < 5 && buffer == 0 && count >= 10).then_some(count)
}

#[cfg(test)]
mod tests {
    use super::{Draft, ENCODED_KEY_MAX, Field, decode};
    use crate::model::Account;

    #[test]
    fn prefills_and_preserves_a_max_length_imported_key() {
        let original = [0x96; 64];
        let mut draft = Draft::new();
        let account = Account::decode(b"Example", b"").unwrap();
        draft.load(0, &account, 8, 60, &original);
        let mut encoded = [0; ENCODED_KEY_MAX];
        let key = draft.encode_key(&mut encoded);
        assert_eq!(key.len(), 103);
        draft.open(Field::Secret);
        assert_eq!(draft.preview(), (&key[key.len() - 32..], ""));
        for _ in 0..key.len() {
            assert!(draft.move_caret(-1));
            let (left, right) = draft.preview();
            assert_eq!(left.len() + right.len(), 32);
        }
        assert_eq!(draft.preview(), ("", &key[..32]));
        assert!(!draft.move_caret(-1));
        assert_eq!(draft.finish(), Ok(()));
        assert_eq!(draft.record().unwrap().1, original);
    }
    #[test]
    fn edits_at_the_caret_and_keeps_utf8_boundaries() {
        use crate::keyboard::Key;
        let account = Account::decode("aéz".as_bytes(), b"").unwrap();
        let mut draft = Draft::new();
        draft.load(0, &account, 6, 30, &[7; 10]);
        draft.open(Field::Service);
        draft.move_caret(-1);
        assert_eq!(draft.preview(), ("aé", "z"));
        draft.type_key(Key::Del);
        draft.type_key(Key::Ch(b'b'));
        assert_eq!(draft.preview(), ("ab", "z"));
        assert_eq!(draft.finish(), Ok(()));
        assert_eq!(draft.label(0), "abz");
    }

    #[test]
    fn checks_alphabet_and_tail() {
        let mut out = [0; 64];
        let len = decode(*b"GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ", &mut out).unwrap();
        assert_eq!(&out[..len], b"12345678901234567890");
        assert!(decode(*b"GEZDGNBVGY3TQOJQ1", &mut out).is_none());
        assert!(decode(*b"GEZDGNBVGY3TQOJQAB", &mut out).is_none());
    }
}
