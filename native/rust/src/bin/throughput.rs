//! Fixed-budget throughput benchmark (hashes/second), independent of luck.
//!
//! Usage:
//!   throughput --backend <rust|rust-mt|openssl|openssl-mt|rust-midstate|openssl-midstate> [--workers N]
//!              [--tries-per-worker N] [--runs N] [--double]
//!
//! Every run hashes exactly `workers * tries_per_worker` nonces against an
//! unreachable target, and the median MH/s over `--runs` runs is reported.
use std::env;

use sha256pow_rust::pow::throughput;
use sha256pow_rust::pow_mt::throughput_mt;
use sha256pow_rust::pow_openssl::throughput_openssl;
use sha256pow_rust::pow_openssl_mt::throughput_openssl_mt;
use std::time::Instant;

use sha256pow_rust::bits::has_leading_zero_bits;

/// "Midstate" variant: absorb the prefix once, then clone the hasher per nonce.
/// With an 8-byte prefix nothing is compressed during the prefix update (the
/// whole 16-byte message fits in one 64-byte block), so this only saves the
/// buffer copy of the prefix; it cannot skip any compression rounds.
fn throughput_rust_midstate(prefix: &[u8], tries: u64) -> (u64, f64) {
    use sha2::{Digest, Sha256};
    let mut base = Sha256::new();
    base.update(prefix);
    let start = Instant::now();
    let mut hits = 0u64;
    for nonce in 0..tries {
        let mut h = base.clone();
        h.update(nonce.to_le_bytes());
        let d: [u8; 32] = h.finalize().into();
        if has_leading_zero_bits(std::hint::black_box(&d), 256) {
            hits += 1;
        }
    }
    std::hint::black_box(hits);
    (tries, start.elapsed().as_secs_f64())
}

fn throughput_openssl_midstate(prefix: &[u8], tries: u64) -> (u64, f64) {
    use openssl::sha::Sha256;
    let mut base = Sha256::new();
    base.update(prefix);
    let start = Instant::now();
    let mut hits = 0u64;
    for nonce in 0..tries {
        let mut h = base.clone();
        h.update(&nonce.to_le_bytes());
        let d = h.finish();
        if has_leading_zero_bits(std::hint::black_box(&d), 256) {
            hits += 1;
        }
    }
    std::hint::black_box(hits);
    (tries, start.elapsed().as_secs_f64())
}

fn main() {
    let mut backend = "rust".to_string();
    let mut workers = 1usize;
    let mut tries_per_worker = 5_000_000u64;
    let mut runs = 5usize;
    let mut double_hash = false;
    let prefix = b"homework";

    let mut it = env::args().skip(1);
    while let Some(a) = it.next() {
        match a.as_str() {
            "--backend" => backend = it.next().unwrap(),
            "--workers" => workers = it.next().unwrap().parse().unwrap(),
            "--tries-per-worker" => tries_per_worker = it.next().unwrap().parse().unwrap(),
            "--runs" => runs = it.next().unwrap().parse().unwrap(),
            "--double" => double_hash = true,
            other => {
                eprintln!("unknown argument: {other}");
                std::process::exit(2);
            }
        }
    }

    let mut mhs = Vec::with_capacity(runs);
    for _ in 0..runs {
        let (tries, secs) = match backend.as_str() {
            "rust" => throughput(prefix, double_hash, tries_per_worker),
            "openssl" => throughput_openssl(prefix, double_hash, tries_per_worker),
            "rust-midstate" => throughput_rust_midstate(prefix, tries_per_worker),
            "openssl-midstate" => throughput_openssl_midstate(prefix, tries_per_worker),
            "rust-mt" => {
                let o = throughput_mt(prefix, double_hash, workers, tries_per_worker);
                (o.tries, o.elapsed_sec)
            }
            "openssl-mt" => {
                let o = throughput_openssl_mt(prefix, double_hash, workers, tries_per_worker);
                (o.tries, o.elapsed_sec)
            }
            other => {
                eprintln!("unsupported backend: {other}");
                std::process::exit(2);
            }
        };
        let w = if backend.ends_with("-mt") { workers } else { 1 };
        assert_eq!(tries, w as u64 * tries_per_worker, "hash count mismatch");
        mhs.push(tries as f64 / secs / 1e6);
    }
    let mut sorted = mhs.clone();
    sorted.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let median = sorted[sorted.len() / 2];
    let runs_str: Vec<String> = mhs.iter().map(|x| format!("{x:.2}")).collect();
    println!(
        "backend={backend} workers={} tries_per_worker={tries_per_worker} double={double_hash} \
         nproc={} median_MHs={median:.2} runs=[{}]",
        if backend.ends_with("-mt") { workers } else { 1 },
        std::thread::available_parallelism().map(|n| n.get()).unwrap_or(0),
        runs_str.join(", ")
    );
}
