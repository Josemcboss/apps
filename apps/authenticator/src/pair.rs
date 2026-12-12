use crate::security::{KEY, LINK_KEY, seal};
use cmf_wp2_app::Api;
use hkdf::Hkdf;
use sha2::{Digest, Sha256};
use x25519_dalek::{X25519_BASEPOINT_BYTES, x25519};
use zeroize::Zeroize;

const TTL: u32 = 90_000;
const SEED_MARKER: &[u8] = b"FMC_AUTHENTICATOR_PERSONALIZATION_MARKER_V1";

pub fn personalized() -> bool {
    !core::hint::black_box(LINK_KEY).starts_with(SEED_MARKER)
}

pub struct Pair {
    pub state: u8,
    started: u32,
    commitment: [u8; 32],
    secret: [u8; 32],
    public: [u8; 32],
    key: [u8; KEY],
    code: [u8; 6],
}

impl Pair {
    pub const fn new() -> Self {
        Self {
            state: 0,
            started: 0,
            commitment: [0; 32],
            secret: [0; 32],
            public: [0; 32],
            key: [0; KEY],
            code: [b'0'; 6],
        }
    }

    pub fn clear(&mut self) {
        self.secret.zeroize();
        self.key.zeroize();
        self.code.zeroize();
        self.state = 0;
    }

    pub fn expired(&self, now: u32) -> bool {
        self.state != 0 && now.wrapping_sub(self.started) >= TTL
    }

    #[inline(never)]
    pub fn begin(&mut self, api: &Api, commitment: &[u8; 32]) {
        if self.expired(api.now()) {
            self.clear();
        }
        if !personalized() {
            api.send(b"J\x03");
            return;
        }
        if self.state != 0 && &self.commitment != commitment {
            api.send(b"J\x02");
            return;
        }
        if self.state == 0 {
            self.started = api.now();
            self.commitment = *commitment;
            let hk = Hkdf::<Sha256>::new(Some(commitment), LINK_KEY);
            let _ = hk.expand(b"FMC watch pairing scalar v1", &mut self.secret);
            self.public = x25519(self.secret, X25519_BASEPOINT_BYTES);
            self.state = 1;
        }
        let mut response = [0; 34];
        response[0] = b'J';
        response[2..].copy_from_slice(&self.public);
        api.send(&response);
    }

    #[inline(never)]
    pub fn finish(&mut self, api: &Api, peer: &[u8; 32]) -> bool {
        if self.state != 1
            || self.expired(api.now())
            || Sha256::digest(peer).as_slice() != self.commitment
        {
            api.send(b"V\x02");
            return false;
        }
        let mut shared = x25519(self.secret, *peer);
        self.secret.zeroize();
        if shared == [0; 32] {
            self.clear();
            api.send(b"V\x02");
            return false;
        }
        let hk = Hkdf::<Sha256>::new(Some(&self.commitment), &shared);
        let _ = hk.expand(b"FMC pairing exchange v1", &mut self.key);
        let mut code = [0; 4];
        let _ = hk.expand(b"FMC pairing display v1", &mut code);
        let mut n = u32::from_le_bytes(code) % 1_000_000;
        for d in self.code.iter_mut().rev() {
            *d = b'0' + (n % 10) as u8;
            n /= 10;
        }
        shared.zeroize();
        self.state = 2;
        api.send(b"V\x00");
        true
    }

    pub fn code(&self) -> &str {
        core::str::from_utf8(&self.code).unwrap_or("")
    }

    #[inline(never)]
    pub fn poll(&mut self, api: &Api, commitment: &[u8; 32], browser: Option<&[u8; KEY]>) {
        if self.expired(api.now()) {
            self.clear();
        }
        if self.state == 0 || &self.commitment != commitment {
            api.send(b"O\x02");
        } else if self.state != 3 {
            api.send(b"O\x01");
        } else if let Some(browser) = browser {
            let mut response = [0; 82];
            response[0] = b'O';
            response[18..].copy_from_slice(browser);
            if let Some(tag) = seal(
                &self.key,
                &[b"FMC browser grant v1", commitment],
                &mut response[18..],
            ) {
                response[2..18].copy_from_slice(&tag);
                api.send(&response);
            }
            response.zeroize();
        }
    }
}
