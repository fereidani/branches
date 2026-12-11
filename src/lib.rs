#![cfg_attr(not(feature = "std"), no_std)]
// The README examples double as doctests and use `core::hint::black_box`,
// which needs rustc 1.66, so older compilers get a short summary instead.
// `doc = include_str!(...)` itself needs rustc 1.54, and the nested cfg_attr
// is load-bearing: pre-1.54 parsers reject this grammar even inside a
// disabled cfg_attr, but never validate the token tree of an inner list-form
// attribute.
#![cfg_attr(
    rustc_ge_1_66_0,
    cfg_attr(all(), doc = include_str!("../README.md"))
)]
#![cfg_attr(
    not(rustc_ge_1_66_0),
    doc = "Branch prediction hints (`likely`, `unlikely`, `mark_unlikely`), control-flow \
           assumptions (`assume`), `abort`, and CPU cache prefetch helpers for stable Rust. \
           See the project README for the full documentation."
)]
#![warn(missing_docs, missing_debug_implementations)]
// Everything is built from stable Rust on every channel. Unstable APIs are
// only used where no stable equivalent exists, and only after build.rs has
// test-compiled that exact API with the compiler of the current build (see
// `nightly_probes` there), so a nightly that lacks or renamed one falls back
// to the stable code instead of failing to build.
#![cfg_attr(
    any(branches_process_crash, branches_process_abort_immediate),
    feature(abort_immediate)
)]
#![cfg_attr(
    any(branches_intrinsics_abort, branches_intrinsics_prefetch),
    feature(core_intrinsics)
)]
#![cfg_attr(
    any(branches_intrinsics_abort, branches_intrinsics_prefetch),
    allow(internal_features)
)]

// No one likes to visit this function.
//
// The hint only works while LLVM sees a call to a `#[cold]` function inside
// the branch, so inlining the empty body kills it -- and since ~1.76 rustc's
// cross-crate MIR inlining does that on its own unless `#[inline(never)]`
// stops it. Under `branches_cold_weights` (rustc 1.84+ at -O2/-O3, see
// build.rs) the optimizer converts the call into `!prof` branch weights as it
// inlines, so the call may vanish from callers; at other opt levels no
// weights are recorded and the call has to stay out of line.
#[cfg(not(rustc_ge_1_95_0))]
#[cfg_attr(not(branches_cold_weights), inline(never))]
#[cold]
const fn cold_and_empty() {}

#[cfg(rustc_ge_1_95_0)]
use core::hint::cold_path as cold_and_empty;

/// Aborts the execution of the process immediately and without any cleanup.
///
/// This function is used to indicate a critical and unrecoverable error in the program.
/// It terminates the process immediately without performing any cleanup or running destructors.
///
/// This function is safe to call, so it does not require an unsafe block.
/// Therefore, implementations must not require the user to uphold any safety invariants.
///
/// If the std feature is enabled, this function calls `std::process::abort()`
/// on every channel, which raises `SIGABRT` on Unix and honors registered
/// abort handlers.
///
/// If the std feature is disabled, stable Rust has no way to abort, so this
/// function panics by calling `panic!()`. In the panicking case, `extern "C"`
/// guarantees this function does not unwind, but actual termination depends
/// on the registered panic handler: a handler that loops forever (common in
/// embedded code) hangs instead of aborting. On nightly compilers that
/// provide an abort primitive for `core` (detected when the crate is built),
/// it executes a trap instruction instead.
#[cold]
pub extern "C" fn abort() -> ! {
    #[cfg(feature = "std")]
    std::process::abort();
    // At most one of these cfgs is set, and only without `std`: build.rs
    // emits the first of them that compiles on the current nightly.
    #[cfg(branches_process_crash)]
    core::process::crash();
    #[cfg(branches_process_abort_immediate)]
    core::process::abort_immediate();
    // Safe on recent nightlies, an `unsafe fn` on old ones.
    #[cfg(branches_intrinsics_abort)]
    #[allow(unused_unsafe)]
    unsafe {
        core::intrinsics::abort()
    }
    #[cfg(not(any(
        feature = "std",
        branches_process_crash,
        branches_process_abort_immediate,
        branches_intrinsics_abort
    )))]
    panic!("branches::abort() called");
}

/// Informs the optimizer that a condition is always true.
///
/// If the condition is actually false, the behavior is undefined.
///
/// This intrinsic doesn't generate any code. Instead, it tells the optimizer
/// to preserve the condition for optimization passes. This can interfere with
/// optimization of surrounding code and reduce performance, so avoid using it
/// if the optimizer can already discover the invariant on its own or if it
/// doesn't enable any significant optimizations.
///
/// This function is a `const fn`, so a const fn can carry invariants like
/// `assume(len <= CAP)`. Rust older than 1.57 has no const-legal way to
/// state an assumption (`core::hint::unreachable_unchecked` became callable
/// in const fn in 1.57), so on rustc 1.51-1.56 this compiles to a no-op and
/// the hint is dropped. From rustc 1.59 the hint is exactly as effective as
/// writing the check by hand; 1.57-1.58 may keep a cheap residual compare in
/// some loop shapes.
///
/// # Safety
///
/// This intrinsic is marked unsafe because it can result in undefined behavior
/// if the condition passed to it is false.
#[inline(always)]
pub const unsafe fn assume(b: bool) {
    let _ = b;
    // Rust >= 1.81.0: use the newer `assert_unchecked` hint. Clippy cannot
    // see that the cfg guarantees the API exists.
    #[cfg(rustc_ge_1_81_0)]
    #[allow(clippy::incompatible_msrv)]
    {
        core::hint::assert_unchecked(b)
    }
    // Rust 1.57-1.80: `unreachable_unchecked`, const-callable since 1.57.
    #[cfg(all(rustc_ge_1_57_0, not(rustc_ge_1_81_0)))]
    {
        if !b {
            core::hint::unreachable_unchecked()
        }
    }
    // Pre-1.57 compilers fall through to the no-op.
}

/// Hints to the compiler that the branch condition is likely to be true.
/// Returns the value passed to it.
///
/// This intrinsic is primarily used with `if` statements.
/// Using it in other contexts may not have any effect.
///
/// Unlike most intrinsics, this function is safe to call and doesn't require an `unsafe` block.
/// Therefore, implementations must not require the user to uphold any safety invariants.
#[must_use = "the hint only takes effect when the returned value is used as a branch condition"]
#[inline(always)]
pub fn likely(b: bool) -> bool {
    // On 1.95+ `cold_and_empty` is `cold_path`; clippy can't see the cfg.
    #[allow(clippy::incompatible_msrv)]
    {
        if !b {
            cold_and_empty();
        }
        b
    }
}

/// Marks a code block as cold, indicating to the compiler that it is unlikely to be called.
/// This can help the compiler optimize for the common case.
///
/// This function does not take any arguments and does not return any value.
/// It is primarily used to mark functions or code paths that are rarely executed,
/// such as error handling or panic paths.
///
/// Example: marking the error variant of a match as unlikely.
///
/// In many hot paths a value is expected to be the success variant.
/// By marking the error arm using `mark_unlikely` we give the optimizer a hint
/// that this branch is rarely taken.
///
/// ```rust
/// use branches::{mark_unlikely};
///
/// #[derive(Debug)]
/// enum Status {
///     Ok(i32),
///     Err(String),
/// }
///
/// fn get_value(status: Status) -> i32 {
///     match status {
///         Status::Ok(v) => v,
///         // The error case is rare, hint the compiler accordingly.
///         Status::Err(err) => {
///             mark_unlikely();
///             eprintln!("unexpected error: {:?}", err);
///             -1
///         }
///     }
/// }
/// ```
// Same rules as `cold_and_empty` above.
#[cfg(not(rustc_ge_1_95_0))]
#[cold]
#[cfg_attr(not(branches_cold_weights), inline(never))]
pub const fn mark_unlikely() {}
/// Marks a code block as cold, indicating to the compiler that it is unlikely to be called.
/// This can help the compiler optimize for the common case.
///
/// This function does not take any arguments and does not return any value.
/// It is primarily used to mark functions or code paths that are rarely executed,
/// such as error handling or panic paths.
///
/// Example: marking the error variant of a match as unlikely.
///
/// In many hot paths a value is expected to be the success variant.
/// By marking the error arm using `mark_unlikely` we give the optimizer a hint
/// that this branch is rarely taken.
///
/// ```rust
/// use branches::{mark_unlikely};
///
/// #[derive(Debug)]
/// enum Status {
///     Ok(i32),
///     Err(String),
/// }
///
/// fn get_value(status: Status) -> i32 {
///     match status {
///         Status::Ok(v) => v,
///         // The error case is rare, hint the compiler accordingly.
///         Status::Err(err) => {
///             mark_unlikely();
///             eprintln!("unexpected error: {:?}", err);
///             -1
///         }
///     }
/// }
/// ```
#[cfg(rustc_ge_1_95_0)]
pub use core::hint::cold_path as mark_unlikely;

/// Hints to the compiler that the branch condition is unlikely to be true.
/// Returns the value passed to it.
///
/// This intrinsic is primarily used with `if` statements.
/// Using it in other contexts may not have any effect.
///
/// Unlike most intrinsics, this function is safe to call and doesn't require an `unsafe` block.
/// Therefore, implementations must not require the user to uphold any safety invariants.
#[must_use = "the hint only takes effect when the returned value is used as a branch condition"]
#[inline(always)]
pub fn unlikely(b: bool) -> bool {
    // On 1.95+ `cold_and_empty` is `cold_path`; clippy can't see the cfg.
    #[allow(clippy::incompatible_msrv)]
    {
        if b {
            cold_and_empty();
        }
        b
    }
}

/// Prefetches data for reading into the cache.
///
/// This function hints to the CPU that the data at the given address
/// will be read soon, allowing the CPU to load the data into the cache
/// in advance. This can improve performance by reducing cache misses.
///
/// Prefetching is only a hint and never affects the observable behavior of
/// the program: it is safe to call with any pointer, including dangling or
/// out-of-bounds pointers.
///
/// # Arguments
///
/// * `addr` - A pointer to the data to prefetch.
/// * `LOCALITY` - The cache level to prefetch into: `0` = L1, `1` = L2,
///   `2` = L3, any other value = non-temporal. The convention is identical
///   on every toolchain.
///
/// # Supported architectures
///
/// On stable, `x86`/`x86_64` (with the `sse` target feature, enabled by
/// default on `x86_64` and `i686` targets) emit the hint on every supported
/// compiler through the `core::arch` intrinsic `_mm_prefetch`, which lets
/// the optimizer fold the address computation into the prefetch instruction.
/// The other architectures have no stable prefetch intrinsic and use inline
/// assembly, so the hint is emitted starting with the release that
/// stabilized it for the architecture: rustc 1.59 for `aarch64` and for
/// `riscv64` when compiled with the `zicbop` target feature
/// (`-C target-feature=+zicbop`), rustc 1.84 for `s390x`, and rustc 1.95
/// for `powerpc`/`powerpc64`. `s390x`, `powerpc` and `powerpc64` have a
/// single prefetch instruction with no cache-level selection, so `LOCALITY`
/// is ignored there. On other targets, and on stable compilers older than
/// the listed versions, this compiles to a no-op.
///
/// On nightly compilers that provide LLVM's prefetch intrinsic (detected when
/// the crate is built), architectures other than `x86`/`x86_64` use it
/// instead: it covers every architecture LLVM has a prefetch instruction
/// for, and folds the address computation like `_mm_prefetch` does.
#[inline(always)]
#[cfg(feature = "prefetch")]
pub fn prefetch_read_data<T: ?Sized, const LOCALITY: i32>(addr: *const T) {
    // Only the address matters: drop the metadata of slice and trait object
    // pointers, which neither a register operand nor the intrinsics accept.
    let addr = addr as *const u8;
    let _ = addr;
    #[cfg(not(branches_intrinsics_prefetch))]
    {
        // `core::arch`'s `_mm_prefetch` is stable since Rust 1.27, so every
        // supported compiler emits the hint. Unlike an `asm!` block, which
        // needs the address materialized in a register, the intrinsic lets
        // LLVM fold the address computation into the instruction's
        // addressing mode. The call is only `unsafe` because `_mm_prefetch`
        // is a `#[target_feature(enable = "sse")]` function, and the cfg
        // guarantees that feature.
        #[cfg(all(
            any(target_arch = "x86", target_arch = "x86_64"),
            target_feature = "sse"
        ))]
        unsafe {
            #[cfg(target_arch = "x86")]
            use core::arch::x86::{
                _mm_prefetch, _MM_HINT_NTA, _MM_HINT_T0, _MM_HINT_T1, _MM_HINT_T2,
            };
            #[cfg(target_arch = "x86_64")]
            use core::arch::x86_64::{
                _mm_prefetch, _MM_HINT_NTA, _MM_HINT_T0, _MM_HINT_T1, _MM_HINT_T2,
            };
            let addr = addr as *const i8;
            match LOCALITY {
                0 => _mm_prefetch(addr, _MM_HINT_T0),  // L1 cache
                1 => _mm_prefetch(addr, _MM_HINT_T1),  // L2 cache
                2 => _mm_prefetch(addr, _MM_HINT_T2),  // L3 cache
                _ => _mm_prefetch(addr, _MM_HINT_NTA), // Non-temporal
            }
        }

        // Inline assembly was stabilized in Rust 1.59, so on the remaining
        // architectures older stable compilers stay a no-op instead of
        // failing to build.
        //
        // `prfm` only exists on AArch64; 32-bit ARM would need `pld`, which
        // not every 32-bit ARM target supports, so arm stays a no-op.
        #[cfg(all(rustc_ge_1_59_0, target_arch = "aarch64"))]
        unsafe {
            match LOCALITY {
                0 => core::arch::asm!(
                    "prfm pldl1keep, [{}]",
                    in(reg) addr,
                    options(nostack, readonly, preserves_flags)
                ), // L1 cache
                1 => core::arch::asm!(
                    "prfm pldl2keep, [{}]",
                    in(reg) addr,
                    options(nostack, readonly, preserves_flags)
                ), // L2 cache
                2 => core::arch::asm!(
                    "prfm pldl3keep, [{}]",
                    in(reg) addr,
                    options(nostack, readonly, preserves_flags)
                ), // L3 cache
                _ => core::arch::asm!(
                    "prfm pldl1strm, [{}]",
                    in(reg) addr,
                    options(nostack, readonly, preserves_flags)
                ), // Non-temporal (streaming)
            }
        }

        // The Zicbop extension is not part of the baseline riscv64gc target,
        // so the instruction is only emitted when the feature is enabled.
        #[cfg(all(rustc_ge_1_59_0, target_arch = "riscv64", target_feature = "zicbop"))]
        unsafe {
            core::arch::asm!(
                "prefetch.r 0({})",
                in(reg) addr,
                options(nostack, readonly, preserves_flags)
            );
        }

        // s390x inline assembly was stabilized in Rust 1.84, so older
        // compilers stay a no-op instead of failing to build. `pfd` has no
        // locality levels (LLVM ignores locality on SystemZ too), and the
        // address must go in an address register: `r0` in a base register
        // slot reads as the literal zero, not as the register.
        #[cfg(all(rustc_ge_1_84_0, target_arch = "s390x"))]
        unsafe {
            core::arch::asm!(
                "pfd 1, 0({})",
                in(reg_addr) addr,
                options(nostack, readonly, preserves_flags)
            ); // Prefetch for load
        }

        // PowerPC inline assembly was stabilized in Rust 1.95, so older
        // compilers stay a no-op instead of failing to build. `dcbt` carries
        // no locality levels either, matching LLVM's lowering. The register
        // holds the `RB` operand, where `r0` keeps its normal meaning.
        #[cfg(all(
            rustc_ge_1_95_0,
            any(target_arch = "powerpc", target_arch = "powerpc64")
        ))]
        unsafe {
            core::arch::asm!(
                "dcbt 0, {}",
                in(reg) addr,
                options(nostack, readonly, preserves_flags)
            );
        }
    }
    // build.rs only sets this cfg on nightly, for architectures other than
    // x86, and after checking that these exact calls compile.
    #[cfg(branches_intrinsics_prefetch)]
    {
        // `core::intrinsics` uses the opposite locality convention
        // (0 = no locality .. 3 = maximally local), so translate to keep
        // the behavior identical on every toolchain. The catch-all arm also
        // keeps out-of-range values from reaching LLVM, which only accepts
        // 0..=3 and crashes otherwise.
        match LOCALITY {
            0 => core::intrinsics::prefetch_read_data::<_, 3>(addr),
            1 => core::intrinsics::prefetch_read_data::<_, 2>(addr),
            2 => core::intrinsics::prefetch_read_data::<_, 1>(addr),
            _ => core::intrinsics::prefetch_read_data::<_, 0>(addr),
        }
    }
}

/// Prefetches data for writing into the cache.
///
/// This function hints to the CPU that the data at the given address
/// will be written soon, allowing the CPU to load the data into the cache
/// in advance. This can improve performance by reducing cache misses.
///
/// Prefetching is only a hint and never affects the observable behavior of
/// the program: it is safe to call with any pointer, including dangling or
/// out-of-bounds pointers.
///
/// # Arguments
///
/// * `addr` - A pointer to the data to prefetch.
/// * `LOCALITY` - The cache level to prefetch into: `0` = L1, `1` = L2,
///   `2` = L3, any other value = non-temporal. The convention is identical
///   on every toolchain. On `x86`/`x86_64` there is a single
///   write-prefetch instruction, so `LOCALITY` is ignored there.
///
/// # Supported architectures
///
/// On stable, `x86_64` emits `prefetchw` through inline assembly on rustc
/// 1.59 or newer (the release that stabilized it), whatever CPU the build
/// targets. 32-bit `x86` with the `sse` target feature, and `x86_64` on
/// rustc 1.51-1.58, go through the `core::arch` intrinsic `_mm_prefetch`
/// instead: it emits `prefetchw` when the build targets a CPU with the
/// PRFCHW extension (for example through `-C target-cpu`) on rustc 1.54 or
/// newer, and a read prefetch into L1 (`prefetcht0`) otherwise. The other
/// architectures use inline assembly as well, so the hint is emitted
/// starting with the release that stabilized it for the architecture:
/// rustc 1.59 for `aarch64` and for `riscv64` when compiled with the
/// `zicbop` target feature (`-C target-feature=+zicbop`), rustc 1.84 for
/// `s390x`, and rustc 1.95 for `powerpc`/`powerpc64`. `s390x`, `powerpc`
/// and `powerpc64` have a single write-prefetch instruction with no
/// cache-level selection, so `LOCALITY` is ignored there. On other targets,
/// and on stable compilers older than the listed versions, this compiles to
/// a no-op.
///
/// On nightly compilers that provide LLVM's prefetch intrinsic (detected when
/// the crate is built), architectures other than `x86`/`x86_64` use it
/// instead: it covers every architecture LLVM has a prefetch instruction
/// for, and folds the address computation.
#[inline(always)]
#[cfg(feature = "prefetch")]
pub fn prefetch_write_data<T: ?Sized, const LOCALITY: i32>(addr: *const T) {
    // Only the address matters: drop the metadata of slice and trait object
    // pointers, which neither a register operand nor the intrinsics accept.
    let addr = addr as *const u8;
    let _ = addr;
    #[cfg(not(branches_intrinsics_prefetch))]
    {
        // x86_64 keeps its `asm!` block (stable since Rust 1.59): LLVM only
        // lowers a write prefetch to `prefetchw` when the PRFCHW target
        // feature is enabled, which is not part of the x86_64 baseline and
        // cannot be detected with `cfg` on stable, so going through
        // `_mm_prefetch` would silently turn default builds into a plain
        // read prefetch.
        #[cfg(all(rustc_ge_1_59_0, target_arch = "x86_64"))]
        unsafe {
            core::arch::asm!(
                "prefetchw [{}]",
                in(reg) addr,
                options(nostack, readonly, preserves_flags)
            ) // Write-prefetch for L1/L2/L3 cache
        }

        // 32-bit x86, where an unconditional `prefetchw` faults on CPUs
        // without the PRFCHW/3DNow! extension, and x86_64 compilers that
        // predate inline assembly: `_mm_prefetch` with `_MM_HINT_ET0` emits
        // `prefetchw` when the build targets a CPU with PRFCHW and falls
        // back to a read prefetch into L1 (`prefetcht0`) otherwise, the same
        // strategy GCC and Clang use for `__builtin_prefetch(p, 1)`.
        // `_MM_HINT_ET0` exists since Rust 1.54; older compilers have no
        // write hint at all, so they request the read prefetch directly.
        #[cfg(all(
            target_feature = "sse",
            any(target_arch = "x86", all(target_arch = "x86_64", not(rustc_ge_1_59_0)))
        ))]
        unsafe {
            #[cfg(rustc_ge_1_54_0)]
            use arch::_MM_HINT_ET0 as HINT;
            #[cfg(not(rustc_ge_1_54_0))]
            use arch::_MM_HINT_T0 as HINT;
            #[cfg(target_arch = "x86")]
            use core::arch::x86 as arch;
            #[cfg(target_arch = "x86_64")]
            use core::arch::x86_64 as arch;
            arch::_mm_prefetch(addr as *const i8, HINT)
        }

        // Inline assembly was stabilized in Rust 1.59, so on the remaining
        // architectures older stable compilers stay a no-op instead of
        // failing to build.
        //
        // `prfm` only exists on AArch64; 32-bit ARM would need `pldw`, which
        // requires the MP extension, so arm stays a no-op.
        #[cfg(all(rustc_ge_1_59_0, target_arch = "aarch64"))]
        unsafe {
            match LOCALITY {
                0 => core::arch::asm!(
                    "prfm pstl1keep, [{}]",
                    in(reg) addr,
                    options(nostack, readonly, preserves_flags)
                ), // L1 cache
                1 => core::arch::asm!(
                    "prfm pstl2keep, [{}]",
                    in(reg) addr,
                    options(nostack, readonly, preserves_flags)
                ), // L2 cache
                2 => core::arch::asm!(
                    "prfm pstl3keep, [{}]",
                    in(reg) addr,
                    options(nostack, readonly, preserves_flags)
                ), // L3 cache
                _ => core::arch::asm!(
                    "prfm pstl1strm, [{}]",
                    in(reg) addr,
                    options(nostack, readonly, preserves_flags)
                ), // Non-temporal (streaming)
            }
        }

        // The Zicbop extension is not part of the baseline riscv64gc target,
        // so the instruction is only emitted when the feature is enabled.
        #[cfg(all(rustc_ge_1_59_0, target_arch = "riscv64", target_feature = "zicbop"))]
        unsafe {
            core::arch::asm!(
                "prefetch.w 0({})",
                in(reg) addr,
                options(nostack, readonly, preserves_flags)
            );
        }

        // s390x inline assembly was stabilized in Rust 1.84, so older
        // compilers stay a no-op instead of failing to build. `pfd` has no
        // locality levels (LLVM ignores locality on SystemZ too), and the
        // address must go in an address register: `r0` in a base register
        // slot reads as the literal zero, not as the register.
        #[cfg(all(rustc_ge_1_84_0, target_arch = "s390x"))]
        unsafe {
            core::arch::asm!(
                "pfd 2, 0({})",
                in(reg_addr) addr,
                options(nostack, readonly, preserves_flags)
            ); // Prefetch for store
        }

        // PowerPC inline assembly was stabilized in Rust 1.95, so older
        // compilers stay a no-op instead of failing to build. `dcbtst` carries
        // no locality levels either, matching LLVM's lowering. The register
        // holds the `RB` operand, where `r0` keeps its normal meaning.
        #[cfg(all(
            rustc_ge_1_95_0,
            any(target_arch = "powerpc", target_arch = "powerpc64")
        ))]
        unsafe {
            core::arch::asm!(
                "dcbtst 0, {}",
                in(reg) addr,
                options(nostack, readonly, preserves_flags)
            ); // Write-prefetch
        }
    }
    // build.rs only sets this cfg on nightly, for architectures other than
    // x86, and after checking that these exact calls compile.
    #[cfg(branches_intrinsics_prefetch)]
    {
        // `core::intrinsics` uses the opposite locality convention
        // (0 = no locality .. 3 = maximally local), so translate to keep
        // the behavior identical on every toolchain. The catch-all arm also
        // keeps out-of-range values from reaching LLVM, which only accepts
        // 0..=3 and crashes otherwise.
        match LOCALITY {
            0 => core::intrinsics::prefetch_write_data::<_, 3>(addr),
            1 => core::intrinsics::prefetch_write_data::<_, 2>(addr),
            2 => core::intrinsics::prefetch_write_data::<_, 1>(addr),
            _ => core::intrinsics::prefetch_write_data::<_, 0>(addr),
        }
    }
}

// Non-generic instantiations of every architecture-specific code path.
// Not part of the public API: only compiled when CI passes
// `RUSTFLAGS="--cfg branches_check_asm"`, so that plain library cross-builds
// (which never monomorphize the generic prefetch functions) still assemble
// the inline assembly for the target architecture.
#[cfg(branches_check_asm)]
#[doc(hidden)]
pub fn __branches_check_asm(addr: *const u8, cond: bool) -> bool {
    let _ = addr;
    #[cfg(feature = "prefetch")]
    {
        prefetch_read_data::<_, 0>(addr);
        prefetch_read_data::<_, 1>(addr);
        prefetch_read_data::<_, 2>(addr);
        prefetch_read_data::<_, 3>(addr);
        prefetch_read_data::<_, { -1 }>(addr);
        prefetch_write_data::<_, 0>(addr);
        prefetch_write_data::<_, 1>(addr);
        prefetch_write_data::<_, 2>(addr);
        prefetch_write_data::<_, 3>(addr);
        prefetch_write_data::<_, { -1 }>(addr);
    }
    if unlikely(!cond) {
        mark_unlikely();
    }
    likely(cond)
}
