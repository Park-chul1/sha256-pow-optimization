//! Fixed-budget throughput benchmark (hashes/second), independent of luck.
//!
//! Usage:
//!   throughput --backend <rust|rust-mt|openssl|openssl-mt> [--workers N]
//!              [--tries-per-worker N] [--runs N] [--double]
//!
//! Every run hashes exactly `workers * tries_per_worker` nonces against an
//! unreachable target, and the median MH/s over `--runs` runs is reported.
use std::env;

use sha256pow_rust::pow::throughput;
use sha256pow_rust::pow_mt::throughput_mt;
use sha256pow_rust::pow_openssl::throughput_openssl;
use sha256pow_rust::pow_openssl_mt::throughput_openssl_mt;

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
