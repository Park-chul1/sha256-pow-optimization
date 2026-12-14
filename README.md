# SHA256 Proof-of-Work Optimization Project

## Problem

Find a nonce `x` such that:

- SHA256("homework" || x) has k leading zero bits
- Also evaluate double SHA256(SHA256(...))

This is a brute-force Proof-of-Work search problem.

---

## Core Insight

Expected trials ≈ 2^k

Total runtime:

Total time ≈ (cost per iteration) × (2^k)

→ Algorithmic complexity is fixed  
→ Only optimization target = **reduce iteration cost**

---

## Key Results

Measured throughput (average):

- OpenSSL (multi-thread): **~19.8 MH/s**
- Rust (multi-thread): **~13.8 MH/s**
- OpenSSL (single-thread): ~5.8 MH/s
- Rust (single-thread): ~3.6 MH/s
- Python (optimized): ~0.94 MH/s
- Python (naive): ~0.80 MH/s
- Python (multiprocessing): **~0.16 MH/s**

---

## Speedup Summary

- Python → Rust (single-thread): ~4×
- Python → OpenSSL (single-thread): ~6×
- Rust → OpenSSL: ~1.6×
- Single → Multi-thread (Rust): ~3.8×
- Single → Multi-thread (OpenSSL): ~3.4×

---

## What Actually Mattered

The dominant performance factors were:

- Eliminating allocations inside the inner loop
- Avoiding string / hex conversions
- Reusing a pre-absorbed prefix hasher (Python `hashlib` `.copy()`) to cut per-call setup overhead
  - Note: this is *not* a true SHA-256 midstate saving here. A midstate only skips
    compression work when the fixed prefix spans at least one full 64-byte block.
    Our message is `"homework"` (8 bytes) + 8-byte nonce = 16 bytes, which fits in a
    single block, so every nonce still costs exactly one compression; cloning a
    pre-fed hasher can only save buffering/initialization overhead, not rounds
    (see "Midstate check" below)
- Using native code (Rust) instead of Python interpreter
- Leveraging optimized crypto backends (OpenSSL)
- Multi-threading across CPU cores

---

## Bottlenecks Observed

- Python multiprocessing performed worse than single-threaded execution
  - Process overhead dominates for tight loops
- Hash computation fully dominates runtime
- Python interpreter overhead limits throughput (~1 MH/s ceiling)
- Native implementations shift bottleneck to CPU execution and memory

---

## Contention Fix (multi-thread Rust / OpenSSL)

**Problem.** In `native/rust/src/pow_mt.rs` and `pow_openssl_mt.rs` every worker did
`total_tries.fetch_add(1)` on one shared `AtomicU64` for **every hash**, plus a load
(and CAS loop on improvement) of a shared `best_lz`. The shared counter's cache line
bounced between cores on every hash, so a second thread added almost nothing.

**Fix.** Each worker keeps a local counter and flushes it to the shared atomic every
4096 hashes and once more at exit (final count stays exact); `best_lz` is only
touched (`fetch_max`) when the worker's own local best improves. Progress output
still works (granularity: 4096 hashes per worker). Also fixed a pre-existing bug in
`count_leading_zero_bits` (`u8::leading_zeros() - 24` underflowed, so progress lines
printed `best=4294967294 bits`).

**Benchmark.** Fixed hash budget (not time-to-solution, which depends on luck):
`native/rust/bench_throughput.sh` -> `target/release/throughput`, 20,000,000 single
SHA-256 hashes per worker against an unreachable target, prefix `homework`,
median of 7 runs. Machine: KVM VM, Intel Xeon @ 2.10GHz, **`nproc` = 2 cores**
(1 thread/core). The host was shared with other jobs (load avg ~1.6), so
individual runs vary by up to ~20%; the MT rows were re-run as an interleaved
before/after A/B to rule out drift.

| Variant | Threads | Before (MH/s) | After (MH/s) | Interleaved A/B before -> after |
|---|---|---|---|---|
| Pure Rust (`sha2`) single | 1 | 12.44 | 12.57 | (unchanged code) |
| OpenSSL single | 1 | 11.63 | 11.48 | (unchanged code) |
| Pure Rust MT | 1 | 10.56 | 11.36 | 10.06 -> 10.84 |
| Pure Rust MT | 2 | 11.91 | 23.22 | 12.02 -> 21.80 |
| OpenSSL MT | 1 | 10.25 | 11.74 | 10.19 -> 10.94 |
| OpenSSL MT | 2 | 10.80 | 23.20 | 11.35 -> 20.58 |

Before the fix, 2 threads gave only ~1.05-1.2x over 1 thread; after, ~1.9-2.0x, i.e. near
linear on 2 cores. With 1 thread the fix removes the per-hash locked RMW
(~7-8% in the interleaved A/B). The single-thread rows did not change (no code change there) and show
run-to-run noise. The older "Key Results" numbers above came from a different
machine and a time-to-solution method and are not directly comparable.

Reproduce:

```bash
cd native/rust
cargo test --release
./bench_throughput.sh 20000000 7   # prints nproc and median MH/s per config
```

**Midstate check** (single thread, same bench, 9 runs each across 3 interleaved
rounds, `--backend rust-midstate|openssl-midstate`): cloning a hasher that already
absorbed the prefix gave pure Rust `sha2` 11.45 -> 13.75 MH/s (median) and OpenSSL
11.18 -> 10.89 MH/s. The Rust gain comes from skipping `Sha256::new()` and one
buffered `update` call per nonce, not from skipping compression (there is none to
skip with a 16-byte message); for OpenSSL it makes no measurable difference.

---

## System Design Layers

### Layer 1: Algorithm (fixed)
- Brute-force search
- No asymptotic improvement possible

### Layer 2: System Structure
- Thread-based parallelism
- Work partitioning (nonce ranges)

### Layer 3: Loop Optimization (critical)
- Zero-allocation inner loop
- Byte-level operations
- Prefix reuse (hasher setup only; no compression rounds saved for a 16-byte message)

### Layer 4: Native Execution
- Rust implementation
- Removal of interpreter overhead

### Layer 5: ISA / Backend Optimization
- OpenSSL backend
- CPU-level optimizations (vectorization, SHA extensions)

---

## Experimental Scope

- k = 1 ~ 20 baseline benchmarking
- Single vs double SHA256
- Backend comparison (Python, Rust, OpenSSL)
- Scaling across threads

---

## Key Takeaway

This is not a cryptography problem.

This is a **systems and performance engineering problem**, where:

- computation is fixed
- performance depends entirely on execution efficiency

---

## Future Work

- GPU implementation (CUDA / OpenCL)
- Extended difficulty (k > 24)
- Hardware-level optimization exploration (FPGA concepts)
