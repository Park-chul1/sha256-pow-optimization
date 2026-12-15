use sha2::{Digest, Sha256};
use std::sync::{
    atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering},
    Arc, Mutex,
};
use std::thread;
use std::time::{Duration, Instant};

use crate::bits::{count_leading_zero_bits, has_leading_zero_bits, to_hex};
use crate::progress::format_progress_line;
use crate::result::SearchResult;

/// How many hashes a worker does between flushes of its local counter to the
/// shared `total_tries` atomic.
const FLUSH_EVERY: u64 = 4096;

fn sha256_once(prefix: &[u8], nonce: u64) -> [u8; 32] {
    let nonce_bytes = nonce.to_le_bytes();

    let mut hasher = Sha256::new();
    hasher.update(prefix);
    hasher.update(nonce_bytes);
    hasher.finalize().into()
}

fn sha256_double(prefix: &[u8], nonce: u64) -> [u8; 32] {
    let first = sha256_once(prefix, nonce);

    let mut hasher = Sha256::new();
    hasher.update(first);
    hasher.finalize().into()
}

pub fn run_search_mt(
    prefix: &[u8],
    k: u32,
    double_hash: bool,
    workers: usize,
) -> SearchResult {
    run_search_mt_with_progress(prefix, k, double_hash, workers, None, None)
}

pub fn run_search_mt_with_progress(
    prefix: &[u8],
    k: u32,
    double_hash: bool,
    workers: usize,
    progress_interval: Option<u64>,
    report_every_sec: Option<f64>,
) -> SearchResult {
    let out = search_core(
        prefix,
        k,
        double_hash,
        workers,
        progress_interval,
        report_every_sec,
        u64::MAX,
    );
    let (nonce, digest) = out.found.expect("no result found");

    SearchResult {
        nonce,
        digest_hex: to_hex(&digest),
        tries: out.tries,
        elapsed_sec: out.elapsed_sec,
        hashes_per_sec: out.hashes_per_sec(),
        double_hash,
        k,
        nonce_size: 8,
        backend: "pure_rust_sha2_mt",
        workers,
        prefix_hex: Some(to_hex(prefix)),
    }
}

/// Fixed-budget throughput measurement: every worker hashes exactly
/// `tries_per_worker` nonces against an unreachable target (k = 256), so the
/// result does not depend on how lucky the nonce search is.
pub fn throughput_mt(
    prefix: &[u8],
    double_hash: bool,
    workers: usize,
    tries_per_worker: u64,
) -> SearchOutcome {
    search_core(prefix, 256, double_hash, workers, None, None, tries_per_worker)
}

pub struct SearchOutcome {
    pub found: Option<(u64, [u8; 32])>,
    pub tries: u64,
    pub elapsed_sec: f64,
    pub best_lz: u32,
}

impl SearchOutcome {
    pub fn hashes_per_sec(&self) -> f64 {
        if self.elapsed_sec > 0.0 {
            self.tries as f64 / self.elapsed_sec
        } else {
            0.0
        }
    }
}

fn search_core(
    prefix: &[u8],
    k: u32,
    double_hash: bool,
    workers: usize,
    progress_interval: Option<u64>,
    report_every_sec: Option<f64>,
    max_tries_per_worker: u64,
) -> SearchOutcome {
    let finished_workers = Arc::new(AtomicUsize::new(0));
    let found = Arc::new(AtomicBool::new(false));
    let result = Arc::new(Mutex::new(None::<(u64, [u8; 32])>));
    let prefix = Arc::new(prefix.to_vec());
    let total_tries = Arc::new(AtomicU64::new(0));
    let best_lz = Arc::new(AtomicU32::new(0));

    let start = Instant::now();
    let mut handles = Vec::with_capacity(workers);

    for tid in 0..workers {
        let found = Arc::clone(&found);
        let result = Arc::clone(&result);
        let prefix = Arc::clone(&prefix);
        let total_tries = Arc::clone(&total_tries);
        let best_lz = Arc::clone(&best_lz);
        let finished_workers = Arc::clone(&finished_workers);

        let handle = thread::spawn(move || {
            let mut nonce = tid as u64;
            let step = workers as u64;
            let mut local_tries = 0u64;
            // Hashes done since the last flush to the shared counter.
            let mut pending = 0u64;
            // Best leading-zero count seen by this thread.
            let mut local_best = 0u32;

            while !found.load(Ordering::Relaxed) && local_tries < max_tries_per_worker {
                local_tries += 1;
                pending += 1;
                // Batch updates to the shared counter: one RMW per FLUSH_EVERY
                // hashes instead of one per hash keeps the cache line from
                // bouncing between cores.
                if pending == FLUSH_EVERY {
                    total_tries.fetch_add(pending, Ordering::Relaxed);
                    pending = 0;
                }

                let digest = if double_hash {
                    sha256_double(&prefix, nonce)
                } else {
                    sha256_once(&prefix, nonce)
                };

                let lz = count_leading_zero_bits(&digest);
                // Touch the shared best only when this thread improves its own
                // best (happens ~log2(tries) times per thread, not every hash).
                if lz > local_best {
                    local_best = lz;
                    best_lz.fetch_max(lz, Ordering::Relaxed);
                }

                if has_leading_zero_bits(&digest, k) {
                    if !found.swap(true, Ordering::SeqCst) {
                        let mut lock = result.lock().unwrap();
                        *lock = Some((nonce, digest));
                    }
                    break;
                }

                if let Some(interval) = progress_interval {
                    if interval > 0 && local_tries % interval == 0 && tid == 0 {
                        let tries = total_tries.load(Ordering::Relaxed);
                        let elapsed = start.elapsed().as_secs_f64();
                        let hps = if elapsed > 0.0 { tries as f64 / elapsed } else { 0.0 };
                        println!(
                            "{}",
                            format_progress_line(
                                "pure_rust_sha2_mt",
                                k,
                                tries,
                                hps,
                                None,
                                Some(workers),
                                Some(best_lz.load(Ordering::Relaxed)),
                                Some(elapsed),
                            )
                        );
                    }
                }

                nonce = nonce.wrapping_add(step);
            }

            // Flush the remainder so the final total is exact.
            total_tries.fetch_add(pending, Ordering::Relaxed);
            finished_workers.fetch_add(1, Ordering::Release);
            local_tries
        });

        handles.push(handle);
    }

    if let Some(period_sec) = report_every_sec {
        if period_sec > 0.0 {
            while !found.load(Ordering::Relaxed)
                && finished_workers.load(Ordering::Acquire) < workers
            {
                thread::sleep(Duration::from_secs_f64(period_sec));
                let tries = total_tries.load(Ordering::Relaxed);
                let elapsed = start.elapsed().as_secs_f64();
                let hps = if elapsed > 0.0 { tries as f64 / elapsed } else { 0.0 };
                println!(
                    "{}",
                    format_progress_line(
                        "pure_rust_sha2_mt",
                        k,
                        tries,
                        hps,
                        None,
                        Some(workers),
                        Some(best_lz.load(Ordering::Relaxed)),
                        Some(elapsed),
                    )
                );
            }
        }
    }

    let mut joined_tries = 0u64;
    for h in handles {
        joined_tries += h.join().unwrap();
    }

    let elapsed = start.elapsed().as_secs_f64();
    let tries = total_tries.load(Ordering::Relaxed).max(joined_tries);
    let found = *result.lock().unwrap();

    SearchOutcome {
        found,
        tries,
        elapsed_sec: elapsed,
        best_lz: best_lz.load(Ordering::Relaxed),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check_valid(prefix: &[u8], k: u32, double_hash: bool, workers: usize) {
        let r = run_search_mt(prefix, k, double_hash, workers);
        let digest = if double_hash {
            sha256_double(prefix, r.nonce)
        } else {
            sha256_once(prefix, r.nonce)
        };
        assert!(has_leading_zero_bits(&digest, k), "nonce {} invalid for k={k}", r.nonce);
        assert_eq!(r.digest_hex, to_hex(&digest));
        assert!(r.tries >= 1);
    }

    #[test]
    fn mt_finds_valid_nonce_small_k() {
        for workers in [1, 2, 4] {
            for k in [1, 8, 12, 16] {
                check_valid(b"homework", k, false, workers);
            }
        }
    }

    #[test]
    fn mt_finds_valid_nonce_double_hash() {
        check_valid(b"homework", 12, true, 2);
    }

    #[test]
    fn mt_throughput_counts_exactly() {
        // Budget not a multiple of FLUSH_EVERY: the exit flush must make it exact.
        let o = throughput_mt(b"homework", false, 3, 10_001);
        assert_eq!(o.tries, 30_003);
        assert!(o.found.is_none());
    }
}
