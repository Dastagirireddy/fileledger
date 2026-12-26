pub trait Hasher: Send + Sync {
    fn hash_hex(&self, bytes: &[u8]) -> String;
    fn hex_bytes(&self) -> usize;
}

pub struct Blake3Hasher {
    hex_bytes: usize,
}

impl Blake3Hasher {
    pub fn new(hex_bytes: usize) -> Self {
        Blake3Hasher {
            hex_bytes: hex_bytes.clamp(1, 32),
        }
    }
}

impl Hasher for Blake3Hasher {
    fn hash_hex(&self, bytes: &[u8]) -> String {
        let hash = blake3::hash(bytes);
        let mut out = String::with_capacity(self.hex_bytes * 2);
        for b in &hash.as_bytes()[..self.hex_bytes] {
            out.push_str(&format!("{b:02x}"));
        }
        out
    }

    fn hex_bytes(&self) -> usize {
        self.hex_bytes
    }
}
