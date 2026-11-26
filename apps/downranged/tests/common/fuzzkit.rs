//! Mutation engine shared by the fuzz smoke tests. No coverage feedback: see docs/10-fuzzing.md.
#![allow(dead_code)]

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }
}

const NASTY_U8: [u8; 8] = [0, 1, 0x7f, 0x80, 0xff, 0xfe, 0x20, b'\n'];
const NASTY_TEXT: [&str; 22] = [
    "999999999999999999999",
    "-1",
    "0",
    "nan",
    "inf",
    "1e400",
    "\"\"",
    "[[packet]]\n",
    "[[packet.field]]\n",
    "type = \"f64\"\n",
    "downrange_schema = 4294967295\n",
    "capacity = 268435456\n",
    "memory_budget_mb = 18446744073709551615\n",
    "rate_hz = 1e308\n",
    "[[derived]]\nname = \"d.x\"\nexpr = \"imu.az * 2\"\n",
    "expr = \"((((((((((((((((((((((((((((((((((((((((((((((((((((1\"\n",
    "limit = { warn_high = 1e308, alarm_high = -1 }\n",
    "bits = [63, 255]\n",
    "at = 4294967295\n",
    "table = [[0, 0], [0, 1]]\n",
    "poly = [nan]\n",
    "states = { \"99999999999999999999\" = \"X\" }\n",
];

/// Damage `seed` in one to four ways.
fn mutate(seed: &[u8], other: &[u8], rng: &mut Rng, text: bool) -> Vec<u8> {
    let mut v = seed.to_vec();
    for _ in 0..1 + rng.below(4) {
        match rng.below(10) {
            0 if !v.is_empty() => {
                let i = rng.below(v.len());
                v[i] ^= 1 << rng.below(8);
            }
            1 if !v.is_empty() => {
                let i = rng.below(v.len());
                v[i] = NASTY_U8[rng.below(NASTY_U8.len())];
            }
            2 => v.truncate(rng.below(v.len() + 1)),
            3 if !v.is_empty() => {
                // Overwrite 2, 4 or 8 bytes with an extreme integer: length and count fields live here.
                let w = [2, 4, 8][rng.below(3)];
                let i = rng.below(v.len());
                let x: u64 = [0, 1, u64::MAX, u64::MAX / 2, 1 << 31, 1 << 32, 0xffff, 0x7fff_ffff][rng.below(8)];
                for (k, b) in x.to_le_bytes().iter().take(w).enumerate() {
                    if let Some(slot) = v.get_mut(i + k) {
                        *slot = *b;
                    }
                }
            }
            4 if !v.is_empty() => {
                // Overwrite 4 or 8 bytes with a float that breaks arithmetic.
                let i = rng.below(v.len());
                let f = [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, f64::MAX, f64::MIN_POSITIVE, -0.0, 1e300][rng.below(7)];
                let bytes: Vec<u8> = if rng.below(2) == 0 {
                    (f as f32).to_le_bytes().to_vec()
                } else {
                    f.to_le_bytes().to_vec()
                };
                for (k, b) in bytes.iter().enumerate() {
                    if let Some(slot) = v.get_mut(i + k) {
                        *slot = *b;
                    }
                }
            }
            5 if !v.is_empty() => {
                let (a, b) = (rng.below(v.len()), rng.below(v.len()));
                let (a, b) = (a.min(b), a.max(b));
                v.drain(a..b);
            }
            6 if !v.is_empty() => {
                // Duplicate a slice in place.
                let a = rng.below(v.len());
                let b = (a + 1 + rng.below(64)).min(v.len());
                let piece = v[a..b].to_vec();
                let at = rng.below(v.len() + 1);
                v.splice(at..at, piece);
            }
            7 if !other.is_empty() => {
                // Splice in part of another valid input.
                let a = rng.below(other.len());
                let b = (a + 1 + rng.below(128)).min(other.len());
                let at = rng.below(v.len() + 1);
                v.splice(at..at, other[a..b].iter().copied());
            }
            8 if text => {
                let t = NASTY_TEXT[rng.below(NASTY_TEXT.len())].as_bytes();
                let at = rng.below(v.len() + 1);
                v.splice(at..at, t.iter().copied());
            }
            _ => {
                let at = rng.below(v.len() + 1);
                let n = 1 + rng.below(16);
                let junk: Vec<u8> = (0..n).map(|_| rng.next() as u8).collect();
                v.splice(at..at, junk);
            }
        }
    }
    v
}

pub fn iters() -> usize {
    std::env::var("DOWNRANGE_FUZZ_ITERS").ok().and_then(|s| s.parse().ok()).unwrap_or(20_000)
}

pub fn seed() -> u64 {
    std::env::var("DOWNRANGE_FUZZ_SEED")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(0x5EED_1234_ABCD_0001)
}

pub fn run(name: &str, seeds: &[Vec<u8>], text: bool, n: usize, f: fn(&[u8])) {
    assert!(!seeds.is_empty());
    let mut rng = Rng(seed() ^ (name.len() as u64 * 0x9E37_79B9_7F4A_7C15));
    for s in seeds {
        f(s);
    }
    for i in 0..n {
        let a = &seeds[rng.below(seeds.len())];
        let b = &seeds[rng.below(seeds.len())];
        let input = mutate(a, b, &mut rng, text);
        let r = std::panic::catch_unwind(|| f(&input));
        if r.is_err() {
            let path = std::env::temp_dir().join(format!("downrange-fuzz-{name}-crash.bin"));
            let _ = std::fs::write(&path, &input);
            panic!("{name}: input {i} panicked. Saved to {} ({} bytes)", path.display(), input.len());
        }
    }
}
