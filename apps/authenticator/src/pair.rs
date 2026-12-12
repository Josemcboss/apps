use crate::security::KEY;
use cmf_wp2_app::Api;
use sha2::{Digest, Sha256};
use zeroize::Zeroize;

const TTL: u32 = 90_000;

pub struct Pair {
    pub state: u8,
    started: u32,
    commitment: [u8; 32],
    key: [u8; KEY],
    code: [u8; 6],
}

impl Pair {
    pub const fn new() -> Self {
        Self {
            state: 0,
            started: 0,
            commitment: [0; 32],
            key: [0; KEY],
            code: [b'0'; 6],
        }
    }

    pub fn clear(&mut self) {
        self.key.zeroize();
        self.commitment.zeroize();
        self.code.zeroize();
        self.state = 0;
    }

    pub fn expired(&self, now: u32) -> bool {
        self.state != 0 && now.wrapping_sub(self.started) >= TTL
    }

    fn offer(&mut self, now: u32, key: &[u8; KEY]) -> bool {
        if self.expired(now) {
            self.clear();
        }
        if key.iter().all(|&byte| byte == 0) || self.state != 0 {
            return false;
        }
        self.started = now;
        self.key.copy_from_slice(key);
        self.commitment.copy_from_slice(&Sha256::digest(key));
        let mut n = u32::from_le_bytes(self.commitment[..4].try_into().unwrap()) % 1_000_000;
        for digit in self.code.iter_mut().rev() {
            *digit = b'0' + (n % 10) as u8;
            n /= 10;
        }
        self.state = 2;
        true
    }

    pub fn begin(&mut self, api: &Api, key: &[u8; KEY]) -> bool {
        let accepted = self.offer(api.now(), key);
        api.send(&[b'J', if accepted { 0 } else { 2 }]);
        accepted
    }

    pub fn code(&self) -> &str {
        core::str::from_utf8(&self.code).unwrap_or("")
    }

    pub fn key(&self) -> Option<&[u8; KEY]> {
        (self.state == 2 || self.state == 3).then_some(&self.key)
    }

    pub fn poll(&mut self, api: &Api, commitment: &[u8; 32], browser: Option<&[u8; KEY]>) {
        if self.expired(api.now()) {
            self.clear();
        }
        let status = if self.state == 0 || &self.commitment != commitment {
            2
        } else if self.state != 3 {
            1
        } else if browser == Some(&self.key) {
            0
        } else {
            2
        };
        api.send(&[b'O', status]);
    }
}

#[test]
fn setup_requires_approval_and_preserves_pending_offer() {
    let mut pair = Pair::new();
    assert!(!pair.offer(1, &[0; KEY]));
    assert!(pair.offer(10, &[7; KEY]));
    assert_eq!(pair.state, 2);
    assert_eq!(pair.key(), Some(&[7; KEY]));
    assert!(!pair.offer(11, &[8; KEY]));
    assert_eq!(pair.key(), Some(&[7; KEY]));
    assert!(!pair.expired(90_009));
    assert!(pair.expired(90_010));
    assert!(pair.offer(90_010, &[8; KEY]));
    pair.clear();
    assert!(pair.key().is_none());
    assert_eq!(pair.key, [0; KEY]);
}

#[test]
fn pending_offer_expires_across_tick_wrap() {
    let mut pair = Pair::new();
    assert!(pair.offer(u32::MAX - 10, &[1; KEY]));
    assert!(!pair.expired(20));
    assert!(pair.expired(90_000));
}
