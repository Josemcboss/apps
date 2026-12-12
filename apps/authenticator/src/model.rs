use core::str;

pub const LEGACY_ACCOUNTS: usize = 6;
pub const MAX_ACCOUNTS: usize = 20;
const TITLE_BYTES: usize = 46;
const ACCOUNT_BYTES: usize = 64;

#[derive(Clone, Copy)]
pub struct Account {
    title: [u8; TITLE_BYTES],
    title_len: usize,
    account: [u8; ACCOUNT_BYTES],
    account_len: usize,
}

impl Account {
    pub const EMPTY: Self = Self {
        title: [0; TITLE_BYTES],
        title_len: 0,
        account: [0; ACCOUNT_BYTES],
        account_len: 0,
    };

    pub fn label(&self) -> &str {
        str::from_utf8(&self.title[..self.title_len]).unwrap_or("")
    }

    pub fn subtitle(&self) -> &str {
        str::from_utf8(&self.account[..self.account_len]).unwrap_or("")
    }

    pub fn decode(title: &[u8], account: &[u8]) -> Option<Self> {
        if title.is_empty() || title.len() > TITLE_BYTES || account.len() > ACCOUNT_BYTES {
            return None;
        }
        if str::from_utf8(title).ok()?.chars().any(char::is_control)
            || str::from_utf8(account).ok()?.chars().any(char::is_control)
        {
            return None;
        }
        let mut value = Self::EMPTY;
        value.title[..title.len()].copy_from_slice(title);
        value.title_len = title.len();
        value.account[..account.len()].copy_from_slice(account);
        value.account_len = account.len();
        Some(value)
    }
}

pub struct Accounts<'a> {
    items: &'a mut [Account],
    pub len: usize,
}

impl<'a> Accounts<'a> {
    pub fn new(items: &'a mut [Account]) -> Self {
        Self { items, len: 0 }
    }

    pub fn capacity(&self) -> usize {
        self.items.len()
    }

    pub fn get(&self, index: usize) -> Option<&Account> {
        self.items.get(..self.len)?.get(index)
    }

    pub fn push(&mut self, account: Account) -> Option<()> {
        *self.items.get_mut(self.len)? = account;
        self.len += 1;
        Some(())
    }

    pub fn replace(&mut self, index: usize, account: Account) {
        self.items[index] = account;
    }

    pub fn remove(&mut self, index: usize) {
        self.items.copy_within(index + 1..self.len, index);
        self.len -= 1;
        self.items[self.len] = Account::EMPTY;
    }

    pub fn move_to(&mut self, from: usize, to: usize) {
        if from < to {
            self.items[from..=to].rotate_left(1);
        } else {
            self.items[to..=from].rotate_right(1);
        }
    }

    pub fn truncate(&mut self, len: usize) {
        self.items[len..self.len].fill(Account::EMPTY);
        self.len = len;
    }
}

pub struct Code {
    digits: [u8; 8],
    len: usize,
    next: [u8; 8],
    pub deadline: u32,
    pub duration: u32,
}

impl Code {
    pub fn decode(data: &[u8], now: u32) -> Option<Self> {
        let (ms, values) = data.split_at_checked(4)?;
        let duration = u32::from_le_bytes(ms.try_into().ok()?);
        let count = match values.len() {
            6 | 8 => values.len(),
            12 | 16 => values.len() / 2,
            _ => return None,
        };
        if !(1..=120_000).contains(&duration) || !values.iter().all(u8::is_ascii_digit) {
            return None;
        }
        let mut digits = [0; 8];
        digits[..count].copy_from_slice(&values[..count]);
        let mut next = [0; 8];
        if values.len() > count {
            next[..count].copy_from_slice(&values[count..]);
        }
        Some(Self {
            digits,
            len: count,
            next,
            deadline: now.wrapping_add(duration),
            duration,
        })
    }

    pub fn digits(&self) -> &[u8] {
        &self.digits[..self.len]
    }

    pub fn next(&self) -> Option<&[u8]> {
        (self.next[0] != 0).then_some(&self.next[..self.len])
    }

    pub fn remaining(&self, now: u32) -> u32 {
        (self.deadline.wrapping_sub(now) as i32).max(0) as u32
    }
}

#[test]
fn packet_validation_and_wrapping_expiry() {
    let code = Code::decode(b"\xe8\x03\0\x00031470091853", u32::MAX - 499).unwrap();
    assert_eq!(code.digits(), b"031470");
    assert_eq!(code.next(), Some(b"091853".as_slice()));
    assert_eq!(code.duration, 1000);
    assert_eq!(code.remaining(250), 250);
    assert_eq!(code.remaining(500), 0);
    assert!(Code::decode(b"\x01\0\0\0ABC123", 0).is_none());
    assert!(
        Code::decode(b"\x01\0\0\x0072056638", 0)
            .unwrap()
            .next()
            .is_none()
    );
}
