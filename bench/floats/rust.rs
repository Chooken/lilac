// The same work as `main.lilac`, with Rust's `write!` and `parse`. "any" is
// written with `{:e}`, since `{}` has no exponents. Rust's standard library
// has no JSON.

use std::fmt::Write;
use std::hint::black_box;
use std::time::Instant;

const RUNS: usize = 15;
const NUMBERS: usize = 20_000;

fn best(name: &str, mut work: impl FnMut()) {
    let mut best = u128::MAX;
    for _ in 0..RUNS {
        let started = Instant::now();
        work();
        best = best.min(started.elapsed().as_nanos());
    }
    println!("{name}\t{:.1}", best as f64 / NUMBERS as f64);
}

fn measure(kind: &str, numbers: &[f64]) {
    let singles: Vec<f32> = numbers
        .iter()
        .map(|&x| x as f32)
        .map(|x| if x.is_finite() { x } else { 0.5 })
        .collect();
    let shortest = |x: f64| if kind == "any" { format!("{x:e}") } else { format!("{x}") };
    let texts: Vec<String> = numbers.iter().map(|&x| shortest(x)).collect();
    let texts32: Vec<String> = singles.iter().map(|x| format!("{x:e}")).collect();
    let mut text = String::with_capacity(400);

    macro_rules! write_each {
        ($name:expr, $numbers:expr, $format:literal) => {
            best(&format!("{kind} {}", $name), || {
                for x in $numbers {
                    text.clear();
                    write!(text, $format, black_box(x)).unwrap();
                    black_box(&text);
                }
            })
        };
    }

    if kind == "any" {
        write_each!("write", numbers, "{:e}");
    } else {
        write_each!("write", numbers, "{}");
    }
    write_each!("fixed(2)", numbers, "{:.2}");
    write_each!("scientific(6)", numbers, "{:.6e}");
    best(&format!("{kind} read"), || {
        for text in &texts {
            black_box(black_box(text).parse::<f64>().unwrap());
        }
    });
    if kind == "any" {
        write_each!("write Float32", &singles, "{:e}");
    } else {
        write_each!("write Float32", &singles, "{}");
    }
    best(&format!("{kind} read Float32"), || {
        for text in &texts32 {
            black_box(black_box(text).parse::<f32>().unwrap());
        }
    });
}

fn main() {
    let mut seed = 0x9E37_79B9_7F4A_7C15_u64;
    let mut next = || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed
    };
    let (mut short, mut typical, mut long, mut any) = (vec![], vec![], vec![], vec![]);
    let below = |number: u64, count: u64| (number % count) as f64;
    for _ in 0..NUMBERS {
        short.push(below(next(), 1000) / 10.0);
        typical.push(below(next(), 100) / 10.0 + below(next(), 100) / 10.0);
        long.push(below(next(), 1 << 53) / 9_007_199_254_740_992.0 * 1000.0);
        let bits = f64::from_bits(next());
        any.push(if bits.is_finite() { bits } else { 0.5 });
    }
    measure("short", &short);
    measure("typical", &typical);
    measure("long", &long);
    measure("any", &any);
}
