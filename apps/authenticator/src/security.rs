use aes_siv::aead::KeyInit;
use aes_siv::siv::Aes256Siv;
use hkdf::Hkdf;
use sha2::Sha256;
use zeroize::Zeroize;

pub const KEY: usize = 64;
pub const TAG: usize = 16;
pub const PIN: usize = 4;
pub const HEADER: usize = 28;
pub const FRAME_OVERHEAD: usize = 25;
const REQUEST: &[u8] = b"fmc-auth-qemu/request/v1";
const RESPONSE: &[u8] = b"fmc-auth-qemu/response/v1";

#[cfg(target_os = "none")]
pub(crate) static LINK_KEY: &[u8; KEY] =
    b"FMC_AUTHENTICATOR_PERSONALIZATION_MARKER_V1_____________________";

pub fn derive(code: &[u8], salt: &[u8; 16]) -> Option<[u8; KEY]> {
    if code.len() != PIN || !code.iter().all(u8::is_ascii_digit) {
        return None;
    }
    let mut key = [0; KEY];
    Hkdf::<Sha256>::new(Some(salt), code)
        .expand(b"FMC offline Authenticator vault v2", &mut key)
        .ok()?;
    Some(key)
}

pub fn seal(key: &[u8; KEY], aad: &[&[u8]], data: &mut [u8]) -> Option<[u8; TAG]> {
    Aes256Siv::new(key.into())
        .encrypt_in_place_detached(aad.iter().copied(), data)
        .ok()
        .map(Into::into)
}

pub fn open(key: &[u8; KEY], aad: &[&[u8]], tag: &[u8; TAG], data: &mut [u8]) -> bool {
    let ok = Aes256Siv::new(key.into())
        .decrypt_in_place_detached(aad.iter().copied(), data, tag.into())
        .is_ok();
    if !ok {
        data.zeroize();
    }
    ok
}

#[cfg(target_os = "none")]
pub struct Link {
    last: u64,
    browser: Option<[u8; KEY]>,
    marker: u8,
}

#[cfg(target_os = "none")]
impl Link {
    pub const fn new() -> Self {
        Self {
            last: 0,
            browser: None,
            marker: b'S',
        }
    }

    pub fn accept(&mut self, frame: &[u8], clear: &mut [u8; 103]) -> Option<(u64, usize)> {
        if !(FRAME_OVERHEAD + 1..=128).contains(&frame.len()) {
            return None;
        }
        let stamp: [u8; 8] = frame[1..9].try_into().ok()?;
        let counter = u64::from_le_bytes(stamp);
        if counter <= self.last {
            return None;
        }
        let tag = frame[9..25].try_into().ok()?;
        let data = &mut clear[..frame.len() - FRAME_OVERHEAD];
        data.copy_from_slice(&frame[FRAME_OVERHEAD..]);
        let key = match frame[0] {
            b'S' if crate::pair::personalized() => LINK_KEY,
            b'B' if crate::pair::personalized() => self.browser.as_ref()?,
            _ => return None,
        };
        if !open(key, &[REQUEST, &stamp], tag, data) {
            return None;
        }
        self.last = counter;
        self.marker = frame[0];
        Some((counter, data.len()))
    }

    #[inline(never)]
    pub fn browser_key(salt: &[u8; 16]) -> [u8; KEY] {
        let mut key = [0; KEY];
        let _ = Hkdf::<Sha256>::new(Some(salt), LINK_KEY)
            .expand(b"FMC approved browser key v1", &mut key);
        key
    }

    #[inline(never)]
    pub fn unlock_browser(&mut self, salt: &[u8; 16]) {
        self.browser.zeroize();
        self.browser = Some(Self::browser_key(salt));
    }

    pub fn paired_request(&self) -> bool {
        self.marker == b'B'
    }

    pub fn browser(&self) -> Option<&[u8; KEY]> {
        self.browser.as_ref()
    }

    pub fn remember(&mut self, stamp: u64) {
        self.last = self.last.max(stamp);
    }
    pub fn last(&self) -> u64 {
        self.last
    }

    pub fn reply(&self, api: &cmf_wp2_app::Api, stamp: u64, data: &[u8]) {
        let mut frame = [0; 128];
        let len = FRAME_OVERHEAD + data.len();
        if len > frame.len() {
            return;
        }
        let counter = stamp.to_le_bytes();
        frame[0] = self.marker;
        frame[1..9].copy_from_slice(&counter);
        frame[FRAME_OVERHEAD..len].copy_from_slice(data);
        let key = if self.marker == b'B' {
            let Some(browser) = self.browser.as_ref() else {
                return;
            };
            browser
        } else {
            LINK_KEY
        };
        if let Some(tag) = seal(key, &[RESPONSE, &counter], &mut frame[FRAME_OVERHEAD..len]) {
            frame[9..25].copy_from_slice(&tag);
            api.send(&frame[..len]);
        }
    }
}

#[test]
fn authenticates_ciphertext_and_associated_data() {
    let key = derive(b"0426", b"testfixture salt").unwrap();
    let mut message = *b"fixture account";
    let tag = seal(&key, &[b"vault"], &mut message).unwrap();
    let encrypted = message;
    assert_ne!(&message, b"fixture account");
    assert!(!open(&key, &[b"request"], &tag, &mut message));
    message = encrypted;
    message[0] ^= 1;
    assert!(!open(&key, &[b"vault"], &tag, &mut message));
    message = encrypted;
    assert!(open(&key, &[b"vault"], &tag, &mut message));
    assert_eq!(&message, b"fixture account");
}
