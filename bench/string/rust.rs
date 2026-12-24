// The same work as `main.lilac`, with Rust's `String`. What Rust has no
// function for (characters, canonical equality) is left out: its `==`,
// `cmp` and hash compare bytes, where Lilac's treat an é in one code point
// and in two as the same.

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::hint::black_box;
use std::time::Instant;

const RUNS: usize = 7;
const TEXT_BYTES: usize = 100_000;

fn best<T>(name: &str, steps: usize, mut work: impl FnMut() -> T) {
    let mut best = u128::MAX;
    for _ in 0..RUNS {
        let started = Instant::now();
        let result = black_box(work());
        best = best.min(started.elapsed().as_nanos());
        drop(result);
    }
    println!("{name}\t{:.3}", best as f64 / steps as f64);
}

fn measure_text(kind: &str, sample: &str) {
    let mut text = String::new();
    while text.len() < TEXT_BYTES {
        text.push_str(sample);
    }
    let same = text.clone();
    let bytes = text.len();
    best(&format!("{kind} copy"), bytes, || black_box(&text).clone());
    best(&format!("{kind} walk scalars"), bytes, || {
        black_box(&text).chars().map(|c| c as u64).sum::<u64>()
    });
    best(&format!("{kind} equal"), bytes, || black_box(&text) == black_box(&same));
    best(&format!("{kind} compare"), bytes, || black_box(&text).cmp(black_box(&same)));
    best(&format!("{kind} hash"), bytes, || {
        let mut hasher = DefaultHasher::new();
        black_box(&text).hash(&mut hasher);
        hasher.finish()
    });
    best(&format!("{kind} find, absent"), bytes, || black_box(&text).contains("quartz?"));
    best(&format!("{kind} split at spaces"), bytes, || {
        black_box(&text).split(' ').map(str::to_owned).collect::<Vec<String>>()
    });
    best(&format!("{kind} uppercased"), bytes, || black_box(&text).to_uppercase());
    best(&format!("{kind} replace spaces"), bytes, || black_box(&text).replace(' ', "--"));
    best(&format!("{kind} check bytes"), bytes, || {
        String::from_utf8_lossy(black_box(text.as_bytes())).into_owned()
    });
}

fn main() {
    let steps = 100_000;
    best("append a word", steps, || {
        let mut text = String::new();
        for _ in 0..steps {
            text.push_str(black_box("word "));
        }
        text
    });
    best("append a number", steps, || {
        use std::fmt::Write;
        let mut text = String::new();
        for i in 0..steps {
            let _ = write!(text, "{i}, ");
        }
        text
    });
    best("make a short string", steps, || {
        (0..steps).map(|i| black_box(format!("item {i}")).len()).sum::<usize>()
    });
    best("make a long string", steps, || {
        (0..steps)
            .map(|i| black_box(format!("the item with the number {i}, of many")).len())
            .sum::<usize>()
    });
    let mut seed = 1u32;
    let names: Vec<String> = (0..steps)
        .map(|_| {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            format!("the item with the number {seed}")
        })
        .collect();
    let mut shortest = u128::MAX;
    for _ in 0..RUNS {
        let mut names = names.clone();
        let started = Instant::now();
        names.sort();
        shortest = shortest.min(started.elapsed().as_nanos());
        black_box(names);
    }
    println!("sort strings\t{:.3}", shortest as f64 / steps as f64);
    measure_text("ascii", "The quick brown fox jumps over the lazy dog. ");
    measure_text("latin", "Zwölf große Boxkämpfer jagen Viktor quer über den Deich. ");
    measure_text("cjk", "色は匂へど 散りぬるを 我が世誰ぞ 常ならむ。 ");
    measure_text("emoji", "👋🏽 hello 👨‍👩‍👧 world 🇫🇷 again ❤️ ");
}
