const POOL_SIZE: usize = 4;
const INIT_A: u32 = 0x43b0_d7e5;
const MULT_A: u32 = 0x931e_8875;
const INIT_B: u32 = 0x8b51_f9dd;
const MULT_B: u32 = 0x58f3_8ded;
const MIX_MULT_L: u32 = 0xca01_f9dd;
const MIX_MULT_R: u32 = 0x4973_f715;
const XSHIFT: u32 = 16;
const MULTIPLIER: u128 = (2_549_297_995_355_413_924 << 64) + 4_865_540_595_714_422_341;
const DOUBLE_UNIT: f64 = 1.0 / 9_007_199_254_740_992.0;

fn hashmix(value: u32, hash: &mut u32) -> u32 {
    let mut value = value ^ *hash;
    *hash = hash.wrapping_mul(MULT_A);
    value = value.wrapping_mul(*hash);
    value ^ (value >> XSHIFT)
}

fn mix(x: u32, y: u32) -> u32 {
    let result = MIX_MULT_L.wrapping_mul(x).wrapping_sub(MIX_MULT_R.wrapping_mul(y));
    result ^ (result >> XSHIFT)
}

fn entropy_words(seed: u64) -> Vec<u32> {
    if seed == 0 {
        return vec![0];
    }
    let mut words = Vec::new();
    let mut rest = seed;
    while rest > 0 {
        words.push((rest & 0xffff_ffff) as u32);
        rest >>= 32;
    }
    words
}

fn seed_pool(seed: u64) -> [u32; POOL_SIZE] {
    let entropy = entropy_words(seed);
    let mut hash = INIT_A;
    let mut pool = [0u32; POOL_SIZE];
    for (index, slot) in pool.iter_mut().enumerate() {
        *slot = hashmix(entropy.get(index).copied().unwrap_or(0), &mut hash);
    }
    for source in 0..POOL_SIZE {
        for target in 0..POOL_SIZE {
            if source != target {
                pool[target] = mix(pool[target], hashmix(pool[source], &mut hash));
            }
        }
    }
    for word in entropy.iter().skip(POOL_SIZE) {
        for slot in pool.iter_mut() {
            *slot = mix(*slot, hashmix(*word, &mut hash));
        }
    }
    pool
}

fn generate_state(pool: &[u32; POOL_SIZE]) -> [u64; 4] {
    let mut hash = INIT_B;
    let words: Vec<u32> = (0..8)
        .map(|index| {
            let mut value = pool[index % POOL_SIZE] ^ hash;
            hash = hash.wrapping_mul(MULT_B);
            value = value.wrapping_mul(hash);
            value ^ (value >> XSHIFT)
        })
        .collect();
    let mut state = [0u64; 4];
    for (index, slot) in state.iter_mut().enumerate() {
        *slot = u64::from(words[2 * index]) | (u64::from(words[2 * index + 1]) << 32);
    }
    state
}

pub struct Pcg64 {
    state: u128,
    increment: u128,
}

impl Pcg64 {
    pub fn new(seed: u64) -> Self {
        let words = generate_state(&seed_pool(seed));
        let initial = (u128::from(words[0]) << 64) | u128::from(words[1]);
        let sequence = (u128::from(words[2]) << 64) | u128::from(words[3]);
        let mut generator = Self {
            state: 0,
            increment: (sequence << 1) | 1,
        };
        generator.step();
        generator.state = generator.state.wrapping_add(initial);
        generator.step();
        generator
    }

    fn step(&mut self) {
        self.state = self.state.wrapping_mul(MULTIPLIER).wrapping_add(self.increment);
    }

    pub fn next_u64(&mut self) -> u64 {
        self.step();
        let folded = ((self.state >> 64) as u64) ^ (self.state as u64);
        folded.rotate_right((self.state >> 122) as u32)
    }

    pub fn uniform(&mut self, low: f64, high: f64, count: usize) -> Vec<f64> {
        (0..count)
            .map(|_| low + (high - low) * ((self.next_u64() >> 11) as f64 * DOUBLE_UNIT))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_numpy_default_rng() {
        let mut first = Pcg64::new(0);
        assert_eq!(
            [first.next_u64(), first.next_u64()],
            [11_749_869_230_777_074_271, 4_976_686_463_289_251_617]
        );
        assert_eq!(
            Pcg64::new(0).uniform(-1.0, 1.0, 2),
            [0.2739233746429086, -0.4604265724722594]
        );
        assert_eq!(
            Pcg64::new(42).uniform(-1.0, 1.0, 2),
            [0.5479120971119267, -0.12224312049589536]
        );
        assert_eq!(
            Pcg64::new((1 << 40) + 7).uniform(-1.0, 1.0, 2),
            [0.659625783658826, -0.48938968330179167]
        );
    }
}
