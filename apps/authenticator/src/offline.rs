use crate::model::{Account, Accounts, Code, LEGACY_ACCOUNTS, MAX_ACCOUNTS};
use crate::security::{self, HEADER, KEY, PIN, TAG};
use cmf_wp2_app::{Api, Time};
use hmac::{KeyInit, Mac, SimpleHmac};
use sha1::Sha1;
use zeroize::Zeroize;

pub struct VaultKey {
    pub salt: [u8; 16],
    pub bytes: [u8; KEY],
}

impl VaultKey {
    pub fn new(code: &[u8], salt: [u8; 16]) -> Option<Self> {
        Some(Self {
            bytes: security::derive(code, &salt)?,
            salt,
        })
    }
}

impl Drop for VaultKey {
    fn drop(&mut self) {
        self.bytes.zeroize();
    }
}

const PIN_VAULT: &[u8] = b"OTV2";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum VaultProblem {
    Unsupported,
    Unreadable,
    Capacity,
}

fn saved_status(len: i32, header: &[u8]) -> (bool, Option<VaultProblem>) {
    if len == 0 {
        return (false, None);
    }
    if len == -1 {
        return (true, Some(VaultProblem::Capacity));
    }
    if len < (ENVELOPE + 7) as i32 {
        return (true, Some(VaultProblem::Unreadable));
    }
    if header.starts_with(PIN_VAULT) {
        (true, None)
    } else {
        (true, Some(VaultProblem::Unsupported))
    }
}
const ENVELOPE: usize = HEADER + TAG;

const RECORD_MAX: usize = 5 + 64 + 46 + 64;
const fn scratch_bytes(accounts: usize) -> usize {
    ENVELOPE + 7 + accounts * RECORD_MAX + 68
}
pub const LEGACY_SCRATCH_BYTES: usize = scratch_bytes(LEGACY_ACCOUNTS);
pub const SCRATCH_BYTES: usize = scratch_bytes(MAX_ACCOUNTS);
const _: () = assert!(SCRATCH_BYTES <= cmf_wp2_app::STORE_MAX);
const MAGIC: &[u8] = b"OTP1";

#[derive(Clone, Copy)]
pub struct Entry {
    secret: [u8; 64],
    len: usize,
    digits: usize,
    period: u32,
}

pub const EMPTY: Entry = Entry {
    secret: [0; 64],
    len: 0,
    digits: 0,
    period: 0,
};

pub struct Vault<'a> {
    entries: &'a mut [Entry],
    offset: i16,
    pub browser: [u8; KEY],
}

impl<'a> Vault<'a> {
    pub fn new(entries: &'a mut [Entry]) -> Self {
        Self {
            entries,
            offset: 0,
            browser: [0; KEY],
        }
    }

    pub fn clear(&mut self) {
        for entry in self.entries.iter_mut() {
            entry.secret.zeroize();
            *entry = EMPTY;
        }
        self.offset = 0;
        self.browser.zeroize();
    }

    #[inline(never)]
    pub fn append(&mut self, accounts: &mut Accounts, bytes: &[u8]) -> Option<usize> {
        let existing = accounts.len;
        match self.decode_into(accounts, bytes) {
            Some((count, offset)) => {
                if existing == 0 {
                    self.offset = offset;
                }
                Some(count)
            }
            None => {
                for entry in &mut self.entries[existing..accounts.len] {
                    entry.secret.zeroize();
                    *entry = EMPTY;
                }
                accounts.truncate(existing);
                None
            }
        }
    }

    pub fn restore(&mut self, accounts: &mut Accounts, bytes: &[u8]) -> Option<usize> {
        let (records, browser) =
            if bytes.len() >= 68 && &bytes[bytes.len() - 68..bytes.len() - 64] == b"BRL1" {
                (&bytes[..bytes.len() - 68], Some(&bytes[bytes.len() - 64..]))
            } else {
                (bytes, None)
            };
        let count = self.append(accounts, records)?;
        self.browser.zeroize();
        if let Some(key) = browser {
            self.browser.copy_from_slice(key);
        }
        Some(count)
    }

    fn decode_into(&mut self, accounts: &mut Accounts, mut bytes: &[u8]) -> Option<(usize, i16)> {
        if !bytes.starts_with(MAGIC) {
            return None;
        }
        let &[lo, hi, count] = bytes.get(4..7)? else {
            return None;
        };
        let offset = i16::from_le_bytes([lo, hi]);
        let count = usize::from(count);
        if !(-840..=840).contains(&offset) || count > accounts.capacity() - accounts.len {
            return None;
        }
        bytes = &bytes[7..];
        for _ in 0..count {
            let [digits, period, key_len, title_len, account_len, rest @ ..] = bytes else {
                return None;
            };
            if !matches!(digits, 6 | 8)
                || !(15..=120).contains(period)
                || !(10..=64).contains(key_len)
            {
                return None;
            }
            let (key, rest) = rest.split_at_checked(usize::from(*key_len))?;
            let (title, rest) = rest.split_at_checked(usize::from(*title_len))?;
            let (subtitle, tail) = rest.split_at_checked(usize::from(*account_len))?;
            let index = accounts.len;
            accounts.push(Account::decode(title, subtitle)?)?;
            self.set_entry(index, key, *digits, *period);
            bytes = tail;
        }
        bytes.is_empty().then_some((count, offset))
    }

    #[inline(never)]
    pub fn settings(&self, index: usize) -> (u8, u8, &[u8]) {
        let entry = &self.entries[index];
        (
            entry.digits as u8,
            entry.period as u8,
            &entry.secret[..entry.len],
        )
    }

    #[inline(never)]
    pub fn set_entry(&mut self, index: usize, key: &[u8], digits: u8, period: u8) {
        let entry = &mut self.entries[index];
        if !key.is_empty() {
            entry.secret.zeroize();
            entry.secret[..key.len()].copy_from_slice(key);
            entry.len = key.len();
        }
        entry.digits = usize::from(digits);
        entry.period = u32::from(period);
    }

    pub fn set_offset(&mut self, offset: i16) {
        self.offset = offset;
    }

    pub fn remove(&mut self, index: usize, count: usize) {
        self.entries.copy_within(index + 1..count, index);
        self.entries[count - 1] = EMPTY;
    }

    pub fn move_to(&mut self, from: usize, to: usize) {
        if from < to {
            self.entries[from..=to].rotate_left(1);
        } else {
            self.entries[to..=from].rotate_right(1);
        }
    }

    pub fn code(&self, api: &Api, index: usize, now: u32) -> Option<Code> {
        let entry = self.entries.get(index)?;
        if entry.len == 0 {
            return None;
        }
        let clock = api.time()?;
        let offset = if (-840..=840).contains(&clock.utc_offset_min) {
            clock.utc_offset_min
        } else {
            self.offset
        };
        let utc = unix_seconds(&clock, offset)?;
        let counter = u64::from(utc / entry.period);
        let period_ms = entry.period * 1000;
        let remaining = period_ms - (utc % entry.period) * 1000 - u32::from(clock.millis);
        let mut packet = [0; 20];
        packet[..4].copy_from_slice(&remaining.to_le_bytes());
        let (current, next) = packet[4..4 + 2 * entry.digits].split_at_mut(entry.digits);
        entry.code(counter, current);
        entry.code(counter + 1, next);
        let mut code = Code::decode(&packet[..4 + 2 * entry.digits], now)?;
        code.duration = period_ms;
        Some(code)
    }
}

impl Entry {
    fn code(self, counter: u64, out: &mut [u8]) {
        let mut mac = SimpleHmac::<Sha1>::new_from_slice(&self.secret[..self.len])
            .expect("HMAC accepts any key length");
        mac.update(&counter.to_be_bytes());
        let digest = mac.finalize().into_bytes();
        let offset = usize::from(digest[19] & 15);
        let mut value =
            u32::from_be_bytes(digest[offset..offset + 4].try_into().unwrap()) & 0x7fff_ffff;
        for byte in out.iter_mut().rev() {
            *byte = b'0' + (value % 10) as u8;
            value /= 10;
        }
    }
}

fn unix_seconds(t: &Time, offset: i16) -> Option<u32> {
    if !(2020..=2099).contains(&t.year)
        || t.hour > 23
        || t.minute > 59
        || t.second > 59
        || t.millis > 999
    {
        return None;
    }
    let mut days = 0i64;
    for year in 1970..t.year {
        days += 365 + i64::from(year % 4 == 0);
    }
    let months = [
        31,
        28 + i64::from(t.year % 4 == 0),
        31,
        30,
        31,
        30,
        31,
        31,
        30,
        31,
        30,
        31,
    ];
    let month = usize::from(t.month.checked_sub(1)?);
    if t.day == 0 || i64::from(t.day) > *months.get(month)? {
        return None;
    }
    days += months[..month].iter().sum::<i64>() + i64::from(t.day) - 1;
    let local =
        days * 86_400 + i64::from(t.hour) * 3600 + i64::from(t.minute) * 60 + i64::from(t.second);
    u32::try_from(local - i64::from(offset) * 60).ok()
}

pub struct Transfer<'a> {
    bytes: &'a mut [u8],
    used: usize,
    total: usize,
}

impl<'a> Transfer<'a> {
    pub fn new(bytes: &'a mut [u8]) -> Self {
        Self {
            bytes,
            used: 0,
            total: 0,
        }
    }

    pub fn saved_format(&mut self, api: &Api) -> (bool, Option<VaultProblem>) {
        let len = api.load(self.bytes);
        let status = saved_status(len, self.bytes);
        self.bytes.zeroize();
        status
    }

    #[cfg(target_os = "none")]
    #[inline(never)]
    pub fn unlock(
        &mut self,
        api: &Api,
        code: &[u8],
        key_out: &mut Option<VaultKey>,
        vault: &mut Vault,
        accounts: &mut Accounts,
        problem: &mut Option<VaultProblem>,
    ) -> Option<u64> {
        let loaded = api.load(self.bytes);
        let result = (|| {
            let len = usize::try_from(loaded).ok()?;
            let encrypted = self.bytes.get_mut(..len)?;
            let (header, rest) = encrypted.split_at_mut_checked(HEADER)?;
            if !header.starts_with(PIN_VAULT) || code.len() != PIN {
                return None;
            }
            let key = VaultKey::new(code, header[4..20].try_into().ok()?)?;
            let stamp = u64::from_le_bytes(header[20..28].try_into().ok()?);
            let (tag, payload) = rest.split_at_mut_checked(TAG)?;
            if !security::open(&key.bytes, &[header], (&*tag).try_into().ok()?, payload) {
                return None;
            }
            if payload.starts_with(MAGIC)
                && payload
                    .get(6)
                    .is_some_and(|&count| usize::from(count) > accounts.capacity())
            {
                *problem = Some(VaultProblem::Capacity);
                return None;
            }
            vault.restore(accounts, payload)?;
            *key_out = Some(key);
            Some(stamp)
        })();
        self.bytes.zeroize();
        if result.is_none() {
            *key_out = None;
            vault.clear();
            accounts.truncate(0);
        }
        result
    }

    #[cfg(target_os = "none")]
    #[inline(never)]
    pub fn save(
        &mut self,
        api: &Api,
        key: &VaultKey,
        vault: &Vault,
        accounts: &Accounts,
        stamp: u64,
    ) -> bool {
        self.used = 0;
        self.total = 0;
        self.bytes[..4].copy_from_slice(PIN_VAULT);
        self.bytes[4..20].copy_from_slice(&key.salt);
        self.bytes[20..HEADER].copy_from_slice(&stamp.to_le_bytes());
        self.bytes[ENVELOPE..ENVELOPE + 4].copy_from_slice(MAGIC);
        self.bytes[ENVELOPE + 4..ENVELOPE + 6].copy_from_slice(&vault.offset.to_le_bytes());
        self.bytes[ENVELOPE + 6] = accounts.len as u8;
        let mut cursor = ENVELOPE + 7;
        for index in 0..accounts.len {
            let entry = &vault.entries[index];
            let account = accounts.get(index).unwrap();
            let title = account.label().as_bytes();
            let subtitle = account.subtitle().as_bytes();
            for data in [
                &[
                    entry.digits as u8,
                    entry.period as u8,
                    entry.len as u8,
                    title.len() as u8,
                    subtitle.len() as u8,
                ],
                &entry.secret[..entry.len],
                title,
                subtitle,
            ] {
                self.bytes[cursor..cursor + data.len()].copy_from_slice(data);
                cursor += data.len();
            }
        }
        if vault.browser.iter().any(|&byte| byte != 0) {
            self.bytes[cursor..cursor + 4].copy_from_slice(b"BRL1");
            self.bytes[cursor + 4..cursor + 68].copy_from_slice(&vault.browser);
            cursor += 68;
        }
        let (header, body) = self.bytes[..cursor].split_at_mut(HEADER);
        let (tag, payload) = body.split_at_mut(TAG);
        let saved = if let Some(computed) = security::seal(&key.bytes, &[header], payload) {
            tag.copy_from_slice(&computed);
            api.save(&self.bytes[..cursor]) == 0
        } else {
            false
        };
        self.bytes.zeroize();
        saved
    }

    pub fn receive(&mut self, packet: &[u8]) -> Result<Option<&[u8]>, ()> {
        let [lo, hi, size_lo, size_hi, chunk @ ..] = packet else {
            return Err(());
        };
        let offset = usize::from(u16::from_le_bytes([*lo, *hi]));
        let total = usize::from(u16::from_le_bytes([*size_lo, *size_hi]));
        if offset == 0 {
            self.used = 0;
            self.total = total;
        }
        if offset != self.used
            || total != self.total
            || total > self.bytes.len() - ENVELOPE
            || chunk.is_empty()
            || chunk.len() > total.saturating_sub(offset)
        {
            self.used = 0;
            self.total = 0;
            return Err(());
        }
        self.bytes[offset..offset + chunk.len()].copy_from_slice(chunk);
        self.used += chunk.len();
        Ok((self.used == total).then_some(&self.bytes[..self.used]))
    }
}

#[test]
fn rfc6238_sha1_vectors() {
    let mut entry = EMPTY;
    entry.secret[..20].copy_from_slice(b"12345678901234567890");
    entry.len = 20;
    for (timestamp, expected) in [
        (59, b"94287082"),
        (1_111_111_109, b"07081804"),
        (2_000_000_000, b"69279037"),
    ] {
        let mut out = [0; 8];
        entry.code(timestamp / 30, &mut out);
        assert_eq!(&out, expected);
    }
}

#[cfg(test)]
#[test]
fn distinguishes_empty_unreadable_and_old_storage() {
    assert_eq!(saved_status(0, b""), (false, None));
    assert_eq!(
        saved_status(-5, b"OTV2"),
        (true, Some(VaultProblem::Unreadable))
    );
    assert_eq!(
        saved_status(4, b"OTV2"),
        (true, Some(VaultProblem::Unreadable))
    );
    assert_eq!(
        saved_status(80, b"OTV1"),
        (true, Some(VaultProblem::Unsupported))
    );
    assert_eq!(saved_status(80, b"OTV2"), (true, None));
}

#[test]
fn failed_import_preserves_saved_entries() {
    let mut entries = [EMPTY; LEGACY_ACCOUNTS];
    let mut labels = [Account::EMPTY; LEGACY_ACCOUNTS];
    let mut accounts = Accounts::new(&mut labels);
    let mut vault = Vault::new(&mut entries);
    let record = b"\x06\x1e\x0a\x04\x00abcdefghijDemo";
    let mut data = b"OTP1\x00\x00\x01".to_vec();
    data.extend(record);
    assert_eq!(vault.append(&mut accounts, &data), Some(1));
    data[6] = 2;
    data.extend(b"\x06");
    assert_eq!(vault.append(&mut accounts, &data), None);
    assert_eq!(accounts.len, 1);
    assert_eq!(accounts.get(0).unwrap().label(), "Demo");
    assert_eq!(vault.settings(0).2, b"abcdefghij");
    assert_eq!(vault.entries[1].secret, [0; 64]);
}

#[test]
fn saved_browser_link_is_optional_and_imports_preserve_it() {
    let mut entries = [EMPTY; LEGACY_ACCOUNTS];
    let mut vault = Vault::new(&mut entries);
    let mut labels = [crate::model::Account::EMPTY; LEGACY_ACCOUNTS];
    let mut accounts = Accounts::new(&mut labels);
    let mut saved = std::vec::Vec::from(&b"OTP1\0\0\0"[..]);
    saved.extend_from_slice(b"BRL1");
    saved.extend_from_slice(&[7; KEY]);
    assert_eq!(vault.restore(&mut accounts, &saved), Some(0));
    assert_eq!(vault.browser, [7; KEY]);
    assert_eq!(vault.append(&mut accounts, b"OTP1\0\0\0"), Some(0));
    assert_eq!(vault.browser, [7; KEY]);
    assert_eq!(vault.restore(&mut accounts, b"OTP1\0\0\0"), Some(0));
    assert_eq!(vault.browser, [0; KEY]);
}
