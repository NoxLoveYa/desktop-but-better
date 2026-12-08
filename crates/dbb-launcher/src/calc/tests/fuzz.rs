use super::evaluate;

/// A small deterministic generator (xorshift64*), so a failure replays.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
}

const PIECES: &[&str] = &[
    "0",
    "1",
    "2",
    "7",
    "9",
    "0x",
    "0xF",
    "e",
    "E",
    "pi",
    "π",
    "x",
    "mod",
    "sqrt",
    "abs",
    "ln",
    "log",
    "sin",
    "round",
    "+",
    "-",
    "*",
    "/",
    "^",
    "%",
    "(",
    ")",
    "×",
    "÷",
    "−",
    ",",
    ".",
    " ",
    "  ",
    "in",
    "to",
    "cm",
    "c",
    "f",
    "k",
    "kb",
    "KiB",
    "min",
    "°",
    "é",
    "\u{0}",
    "😀",
    "=",
    ";",
    "e+",
    "e-",
    "1e308",
    "1e-320",
    "999999999999999999999",
];

/// ASCII digits, operators and the letters a number or a word can hold.
const ASCII: &[u8] = b"0123456789+-*/^%()., eExX=";

fn random_query(rng: &mut Rng) -> String {
    let pieces = rng.below(40);
    (0..pieces)
        .map(|_| PIECES[rng.below(PIECES.len())])
        .collect()
}

#[test]
fn garbage_never_panics() {
    let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
    let mut answered = 0;
    for _ in 0..20_000 {
        let q = random_query(&mut rng);
        for decimal in ['.', ','] {
            if let Some(a) = evaluate(&q, decimal) {
                answered += 1;
                assert!(a.value.is_finite(), "non-finite value for {q:?}");
                assert!(!a.text.is_empty() && !a.detail.is_empty());
            }
        }
    }
    assert!(answered > 0, "the generator never produced a valid query");
}

#[test]
fn random_characters_never_panic() {
    let mut rng = Rng(0xD1B5_4A32_D192_ED03);
    for _ in 0..5_000 {
        // At most 128 characters, so `evaluate` gets past its length cap and reaches the lexer.
        let len = rng.below(129);
        let q: String = (0..len)
            .filter_map(|_| {
                if rng.below(2) == 0 {
                    Some(ASCII[rng.below(ASCII.len())] as char)
                } else {
                    char::from_u32((rng.next() % 0x3000) as u32)
                }
            })
            .collect();
        let _ = evaluate(&q, '.');
        let _ = evaluate(&q, ',');
    }
}
