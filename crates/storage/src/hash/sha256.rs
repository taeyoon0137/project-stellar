//! SHA-256 내부 구현 (FIPS 180-4, ADR-0004, ADR-0157).
//!
//! 외부 의존성 없이 content hash(V.1.5)에 필요한 최소 구현만 제공합니다. 512bit block 압축은 두 가지입니다.
//!
//! - **aarch64 SHA2 명령**(`sha256h`·`sha256h2`·`sha256su0`·`sha256su1`): 실행 중인 CPU가 지원한다고 확인될 때만
//!   씁니다([`Engine::detect`]).
//! - **일반 정수 연산 구현**: 그 밖의 CPU에서 씁니다.
//!
//! 패딩과 길이 처리는 한 벌이고 압축만 다르므로 두 경로는 같은 digest를 냅니다. 공식 test vector와 무작위 길이 교차
//! 시험으로 두 경로를 함께 고정합니다(모듈 테스트).

/// SHA-256 초기 hash 값(H0~H7, FIPS 180-4 §5.3.3).
const H0: [u32; 8] = [
    0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19,
];

/// SHA-256 라운드 상수(K0~K63, FIPS 180-4 §4.2.2).
const K: [u32; 64] = [
    0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
    0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
    0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
    0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
    0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
    0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
    0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
    0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
];

/// 압축 구현.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Engine {
    /// 일반 정수 연산 구현.
    Portable,
    /// aarch64 SHA2 명령. [`Engine::detect`]가 CPU 지원을 확인했을 때만 만듭니다.
    #[cfg(target_arch = "aarch64")]
    Aarch64Sha2,
}

impl Engine {
    /// 이 CPU에서 쓸 구현. SHA2 명령을 지원하는 aarch64면 그 경로, 아니면 일반 구현입니다.
    fn detect() -> Engine {
        #[cfg(target_arch = "aarch64")]
        if std::arch::is_aarch64_feature_detected!("sha2") {
            return Engine::Aarch64Sha2;
        }
        Engine::Portable
    }

    /// 64 bytes 배수 길이 `blocks`를 차례로 압축합니다.
    fn compress(self, state: &mut [u32; 8], blocks: &[u8]) {
        debug_assert_eq!(blocks.len() % 64, 0);
        match self {
            Engine::Portable => {
                for block in blocks.chunks_exact(64) {
                    compress_portable(state, block);
                }
            }
            #[cfg(target_arch = "aarch64")]
            // SAFETY: `Aarch64Sha2`는 `detect`가 이 CPU의 sha2 지원을 확인했을 때만 만듭니다.
            Engine::Aarch64Sha2 => unsafe { aarch64::compress(state, blocks) },
        }
    }
}

/// aarch64 SHA2 명령 압축(Arm ARM의 SHA256H·SHA256H2·SHA256SU0·SHA256SU1).
#[cfg(target_arch = "aarch64")]
mod aarch64 {
    use core::arch::aarch64::{
        uint32x4_t, vaddq_u32, vld1q_u32, vld1q_u8, vreinterpretq_u32_u8, vrev32q_u8,
        vsha256h2q_u32, vsha256hq_u32, vsha256su0q_u32, vsha256su1q_u32, vst1q_u32,
    };

    use super::K;

    /// 64 bytes 배수 길이 `blocks`를 차례로 압축합니다. 일반 구현과 같은 결과입니다.
    ///
    /// 한 block은 4 라운드씩 16번 처리합니다. 메시지 schedule 레지스터 `w[i % 4]`는 i번째 묶음에서
    /// `W[4i..4i+4]`를 담고, 쓰고 난 뒤 `W[4i+16..4i+20]`으로 바꿉니다(마지막 4묶음은 더 필요 없음).
    #[target_feature(enable = "sha2")]
    pub(super) fn compress(state: &mut [u32; 8], blocks: &[u8]) {
        // SAFETY: state는 u32 8개라 0번과 4번에서 시작하는 4개 load가 범위 안입니다.
        let (mut abcd, mut efgh) =
            unsafe { (vld1q_u32(state.as_ptr()), vld1q_u32(state.as_ptr().add(4))) };
        for block in blocks.chunks_exact(64) {
            let (abcd0, efgh0) = (abcd, efgh);
            // SAFETY: block은 64 bytes라 0·16·32·48에서 시작하는 16 bytes load가 범위 안입니다.
            let mut w: [uint32x4_t; 4] = unsafe {
                [
                    vld1q_u8(block.as_ptr()),
                    vld1q_u8(block.as_ptr().add(16)),
                    vld1q_u8(block.as_ptr().add(32)),
                    vld1q_u8(block.as_ptr().add(48)),
                ]
            }
            .map(|bytes| vreinterpretq_u32_u8(vrev32q_u8(bytes)));
            for i in 0..16 {
                // SAFETY: K는 64개이고 i < 16이라 4i에서 시작하는 4개 load가 범위 안입니다.
                let k = unsafe { vld1q_u32(K.as_ptr().add(4 * i)) };
                let wk = vaddq_u32(w[i % 4], k);
                let previous = abcd;
                abcd = vsha256hq_u32(previous, efgh, wk);
                efgh = vsha256h2q_u32(efgh, previous, wk);
                if i < 12 {
                    w[i % 4] = vsha256su1q_u32(
                        vsha256su0q_u32(w[i % 4], w[(i + 1) % 4]),
                        w[(i + 2) % 4],
                        w[(i + 3) % 4],
                    );
                }
            }
            abcd = vaddq_u32(abcd, abcd0);
            efgh = vaddq_u32(efgh, efgh0);
        }
        // SAFETY: load와 같은 범위입니다.
        unsafe {
            vst1q_u32(state.as_mut_ptr(), abcd);
            vst1q_u32(state.as_mut_ptr().add(4), efgh);
        }
    }
}

/// 512bit block 하나를 일반 정수 연산으로 압축합니다(FIPS 180-4 §6.2.2).
fn compress_portable(state: &mut [u32; 8], block: &[u8]) {
    debug_assert_eq!(block.len(), 64);
    let mut w = [0u32; 64];
    for (i, chunk) in block.chunks_exact(4).enumerate() {
        w[i] = u32::from_be_bytes(chunk.try_into().expect("4바이트 보장"));
    }
    for i in 16..64 {
        let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
        let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
        w[i] = w[i - 16]
            .wrapping_add(s0)
            .wrapping_add(w[i - 7])
            .wrapping_add(s1);
    }

    let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h] = *state;
    for i in 0..64 {
        let big_s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
        let ch = (e & f) ^ (!e & g);
        let temp1 = h
            .wrapping_add(big_s1)
            .wrapping_add(ch)
            .wrapping_add(K[i])
            .wrapping_add(w[i]);
        let big_s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
        let maj = (a & b) ^ (a & c) ^ (b & c);
        let temp2 = big_s0.wrapping_add(maj);
        h = g;
        g = f;
        f = e;
        e = d.wrapping_add(temp1);
        d = c;
        c = b;
        b = a;
        a = temp1.wrapping_add(temp2);
    }

    state[0] = state[0].wrapping_add(a);
    state[1] = state[1].wrapping_add(b);
    state[2] = state[2].wrapping_add(c);
    state[3] = state[3].wrapping_add(d);
    state[4] = state[4].wrapping_add(e);
    state[5] = state[5].wrapping_add(f);
    state[6] = state[6].wrapping_add(g);
    state[7] = state[7].wrapping_add(h);
}

/// 입력 전체의 SHA-256 digest를 계산합니다.
pub fn sha256(input: &[u8]) -> [u8; 32] {
    sha256_with(Engine::detect(), input)
}

/// `engine`으로 압축하는 SHA-256.
fn sha256_with(engine: Engine, input: &[u8]) -> [u8; 32] {
    let mut state = H0;
    let full = input.len() - input.len() % 64;
    engine.compress(&mut state, &input[..full]);

    // 패딩: 0x80 + 0x00... + 64bit BE 비트 길이(FIPS 180-4 §5.1.1).
    let remainder = &input[full..];
    let bit_len = (input.len() as u64).wrapping_mul(8);
    let mut last = [0u8; 128];
    last[..remainder.len()].copy_from_slice(remainder);
    last[remainder.len()] = 0x80;
    let tail = if remainder.len() < 56 { 64 } else { 128 };
    last[tail - 8..tail].copy_from_slice(&bit_len.to_be_bytes());
    engine.compress(&mut state, &last[..tail]);

    let mut digest = [0u8; 32];
    for (i, word) in state.iter().enumerate() {
        digest[i * 4..i * 4 + 4].copy_from_slice(&word.to_be_bytes());
    }
    digest
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(digest: &[u8; 32]) -> String {
        digest.iter().map(|b| format!("{b:02x}")).collect()
    }

    /// 이 CPU에서 쓸 수 있는 모든 압축 구현(일반 구현과, 지원하면 aarch64 SHA2 명령).
    fn engines() -> Vec<Engine> {
        let mut out = vec![Engine::Portable];
        if Engine::detect() != Engine::Portable {
            out.push(Engine::detect());
        }
        out
    }

    /// 모든 구현과 공개 함수가 `expected`를 내는지 확인합니다.
    fn assert_digest(input: &[u8], expected: &str) {
        assert_eq!(hex(&sha256(input)), expected, "길이 {}", input.len());
        for engine in engines() {
            assert_eq!(
                hex(&sha256_with(engine, input)),
                expected,
                "{engine:?} 길이 {}",
                input.len()
            );
        }
    }

    // FIPS 180-4 / NIST CAVP 공식 test vector.
    #[test]
    fn nist_empty_string() {
        assert_digest(
            b"",
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
        );
    }

    #[test]
    fn nist_abc() {
        assert_digest(
            b"abc",
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
        );
    }

    #[test]
    fn nist_448bit_message() {
        assert_digest(
            b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq",
            "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1",
        );
    }

    #[test]
    fn nist_896bit_message() {
        let input = b"abcdefghbcdefghicdefghijdefghijkefghijklfghijklmghijklmn\
hijklmnoijklmnopjklmnopqklmnopqrlmnopqrsmnopqrstnopqrstu";
        assert_digest(
            input,
            "cf5b16a778af8380036ce59e7b0492370b249b11e8f07a51afac45037afee9d1",
        );
    }

    #[test]
    fn nist_one_million_a() {
        let input = vec![b'a'; 1_000_000];
        assert_digest(
            &input,
            "cdc76e5c9914fb9281a1c7e284d73e67f1809a48a497200e046d39ccc7112cd0",
        );
    }

    #[test]
    fn padding_boundaries_are_handled() {
        // 55/56/63/64바이트: 패딩이 1블록/2블록으로 갈리는 경계.
        // 기대값은 별도 구현(파이썬 hashlib)으로 검산했습니다.
        let cases: [(usize, &str); 4] = [
            (
                55,
                "9f4390f8d30c2dd92ec9f095b65e2b9ae9b0a925a5258e241c9f1e910f734318",
            ),
            (
                56,
                "b35439a4ac6f0948b6d6f9e3c6af0f5f590ce20f1bde7090ef7970686ec6738a",
            ),
            (
                63,
                "7d3e74a05d7db15bce4ad9ec0658ea98e3f06eeecf16b4c6fff2da457ddc2f34",
            ),
            (
                64,
                "ffe054fe7ae0cb6dc65c3af9b61d5209f439851db43d0ba5997337df154668eb",
            ),
        ];
        for (len, expected) in cases {
            assert_digest(&vec![b'a'; len], expected);
        }
    }

    /// 결정적 의사 난수(SplitMix64).
    struct Rng(u64);

    impl Rng {
        fn next(&mut self) -> u64 {
            self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
            let mut z = self.0;
            z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
            z ^ (z >> 31)
        }
    }

    #[test]
    fn engines_agree_on_every_short_length_and_random_long_inputs() {
        // 두 압축 구현의 교차 시험(ADR-0157): 0~300 bytes 모든 길이(패딩 1·2 block과 여러 block 경계)와 무작위 길이
        // 1 MiB 이하 입력 40개. 내용도 무작위입니다.
        let mut rng = Rng(0x5EED_0157);
        let mut data = vec![0u8; 1 << 20];
        for byte in data.iter_mut() {
            *byte = rng.next() as u8;
        }
        let mut lengths: Vec<usize> = (0..=300).collect();
        lengths.extend((0..40).map(|_| (rng.next() % (1 << 20)) as usize));
        let engines = engines();
        for len in lengths {
            let input = &data[..len];
            let expected = sha256_with(Engine::Portable, input);
            for engine in &engines {
                assert_eq!(
                    sha256_with(*engine, input),
                    expected,
                    "{engine:?} 길이 {len}"
                );
            }
            assert_eq!(sha256(input), expected, "길이 {len}");
        }
    }

    #[cfg(all(target_arch = "aarch64", target_feature = "sha2"))]
    #[test]
    fn sha2_capable_aarch64_uses_the_instruction_path() {
        // SHA2 명령이 있는 aarch64 build(Apple silicon)는 명령 경로를 씁니다. 위 교차 시험이 실제로 두 구현을 비교한다는
        // 확인이기도 합니다.
        assert_eq!(Engine::detect(), Engine::Aarch64Sha2);
        assert_eq!(engines().len(), 2);
    }
}
