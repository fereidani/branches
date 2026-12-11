use std::env;
use std::fs;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::str;

// rustc releases gating version-dependent code paths. Keep in sync with the
// cfg names used in src/lib.rs and the check-cfg list in Cargo.toml.
// 1.54: `core::arch::x86_64::_MM_HINT_ET0`.
// 1.57: `unreachable_unchecked` callable in const fn (`assume` emits a hint).
// 1.59: inline assembly on x86/x86_64, aarch64 and riscv64.
// 1.66: `core::hint::black_box`, used by the README examples that become the
//       crate documentation (and its doctests) through `include_str!`.
// 1.81: `core::hint::assert_unchecked`.
// 1.84: inline assembly on s390x.
// 1.95: inline assembly on powerpc/powerpc64, `core::hint::cold_path`.
const VERSION_CFGS: &[(u64, u64, &str)] = &[
    (1, 54, "rustc_ge_1_54_0"),
    (1, 57, "rustc_ge_1_57_0"),
    (1, 59, "rustc_ge_1_59_0"),
    (1, 66, "rustc_ge_1_66_0"),
    (1, 81, "rustc_ge_1_81_0"),
    (1, 84, "rustc_ge_1_84_0"),
    (1, 95, "rustc_ge_1_95_0"),
];

// Unstable APIs that have no stable equivalent yet. Being on the nightly
// channel says nothing about which of them a given nightly has, or under what
// name: the abort primitive alone changed names twice in the autumn of 2026
// (the intrinsic in October, the `core::process` function in November), and
// each rename broke the build for everyone on the other side of it. So none
// of them is assumed. Each candidate is test-compiled with the compiler and
// flags of the current build, and its cfg is only emitted when that exact
// usage compiles; otherwise the crate uses the same code as on stable. The
// sources must mirror the usage in src/lib.rs.

// Ways to stop the process without `std`, newest first. The first one that
// compiles wins.
const ABORT_PROBES: &[(&str, &str)] = &[
    // The name on nightlies from November 2026.
    (
        "branches_process_crash",
        "#![no_std]\n\
         #![feature(abort_immediate)]\n\
         pub fn probe() -> ! {\n    core::process::crash()\n}\n",
    ),
    // The same function under its first name, on nightlies before that.
    (
        "branches_process_abort_immediate",
        "#![no_std]\n\
         #![feature(abort_immediate)]\n\
         pub fn probe() -> ! {\n    core::process::abort_immediate()\n}\n",
    ),
    // Nightlies that predate `core::process`: the intrinsic kept this name
    // for years, until it became `abort_immediate` in October 2026.
    (
        "branches_intrinsics_abort",
        "#![no_std]\n\
         #![feature(core_intrinsics)]\n\
         #![allow(internal_features, unused_unsafe)]\n\
         pub fn probe() -> ! {\n    unsafe { core::intrinsics::abort() }\n}\n",
    ),
];

// LLVM's prefetch intrinsic with a const generic locality.
const PREFETCH_PROBE: (&str, &str) = (
    "branches_intrinsics_prefetch",
    "#![no_std]\n\
     #![feature(core_intrinsics)]\n\
     #![allow(internal_features)]\n\
     pub fn probe(addr: *const u8) {\n    \
         core::intrinsics::prefetch_read_data::<u8, 3>(addr);\n    \
         core::intrinsics::prefetch_write_data::<u8, 3>(addr);\n\
     }\n",
);

fn main() {
    // If the compiler version cannot be detected, no cfg is emitted and the
    // crate builds its most conservative code path.
    let release = match rustc_release() {
        Some(release) => release,
        None => return,
    };
    for &(major, minor, cfg) in VERSION_CFGS {
        if release.is_at_least(major, minor) {
            println!("cargo:rustc-cfg={}", cfg);
        }
    }
    // rustc 1.84+ (LLVM 19) at -O2/-O3 converts calls to `#[cold]`
    // functions into `!prof` branch weights while inlining them, so
    // the empty hint helpers may drop `#[inline(never)]` there.
    // Other opt levels record no weights and need the call kept out
    // of line. Measured per stable release from 1.84 through 1.94.
    let opt_level = env::var("OPT_LEVEL").unwrap_or_default();
    if release.is_at_least(1, 84) && (opt_level == "2" || opt_level == "3") {
        println!("cargo:rustc-cfg=branches_cold_weights");
    }
    if release.is_nightly() {
        nightly_probes();
    }
}

// Only runs the probes whose result the build can use, so a nightly build
// with the default features for x86 does not invoke the compiler at all.
fn nightly_probes() {
    // With `std`, `abort` is `std::process::abort` on every compiler.
    if env::var_os("CARGO_FEATURE_STD").is_none() {
        for &(cfg, source) in ABORT_PROBES {
            if compiles(cfg, source) {
                println!("cargo:rustc-cfg={}", cfg);
                break;
            }
        }
    }
    // x86 has stable ways to prefetch that the crate uses on every channel;
    // elsewhere the intrinsic beats inline assembly, which needs the address
    // in a register and only exists for some architectures.
    let arch = env::var("CARGO_CFG_TARGET_ARCH").unwrap_or_default();
    if env::var_os("CARGO_FEATURE_PREFETCH").is_some() && arch != "x86" && arch != "x86_64" {
        let (cfg, source) = PREFETCH_PROBE;
        if compiles(cfg, source) {
            println!("cargo:rustc-cfg={}", cfg);
        }
    }
}

// Reports whether `source` compiles as a library for the target of this
// build. Any failure, including one to run the compiler at all, counts as
// "no": the caller then keeps the code path that needs nothing unstable.
fn compiles(name: &str, source: &str) -> bool {
    let out_dir = match env::var_os("OUT_DIR") {
        Some(out_dir) => PathBuf::from(out_dir),
        None => return false,
    };
    let file = out_dir.join(format!("{}.rs", name));
    if fs::write(&file, source).is_err() {
        return false;
    }
    let mut cmd = rustc_command();
    cmd.arg("--edition=2018")
        .arg("--crate-name")
        .arg(name)
        .arg("--crate-type=lib")
        .arg("--emit=metadata")
        .arg("--cap-lints=allow")
        .arg("--out-dir")
        .arg(&out_dir)
        .arg(&file)
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    if let Some(target) = env::var_os("TARGET") {
        cmd.arg("--target").arg(target);
    }
    // The flags cargo passes to the real build, so that the probe sees the
    // same restrictions (for example `-Zallow-features`). Cargo older than
    // 1.55 does not export them, and the probe then runs without.
    if let Ok(flags) = env::var("CARGO_ENCODED_RUSTFLAGS") {
        for flag in flags.split('\x1f').filter(|flag| !flag.is_empty()) {
            cmd.arg(flag);
        }
    }
    cmd.status().map(|status| status.success()).unwrap_or(false)
}

struct Release {
    major: u64,
    minor: u64,
    patch: u64,
    /// Pre-release suffix, e.g. `nightly` or `beta.5`; empty on releases.
    pre: String,
}

impl Release {
    // `dev` (a compiler built from source) gets no probes for unstable APIs.
    fn is_nightly(&self) -> bool {
        self.pre.starts_with("nightly")
    }

    // Prerelease sorts before the release: 1.84.0-nightly < 1.84.0.
    fn is_at_least(&self, major: u64, minor: u64) -> bool {
        if (self.major, self.minor, self.patch) == (major, minor, 0) {
            self.pre.is_empty()
        } else {
            (self.major, self.minor, self.patch) > (major, minor, 0)
        }
    }
}

// Hand-rolled instead of the `rustc_version` crate: its `semver` dependency
// ships manifests that cargo older than 1.60 cannot parse, which would
// defeat the 1.51 MSRV.
fn rustc_release() -> Option<Release> {
    let output = rustc_command().arg("-vV").output().ok()?;
    if !output.status.success() {
        return None;
    }
    let stdout = str::from_utf8(&output.stdout).ok()?;
    let release = stdout
        .lines()
        .find_map(|line| line.strip_prefix("release: "))?;
    parse_release(release.trim())
}

// The compiler cargo selected, run through RUSTC_WRAPPER (sccache) when set.
fn rustc_command() -> Command {
    let rustc = env::var_os("RUSTC").unwrap_or_else(|| "rustc".into());
    match env::var_os("RUSTC_WRAPPER").filter(|wrapper| !wrapper.is_empty()) {
        Some(wrapper) => {
            let mut cmd = Command::new(wrapper);
            cmd.arg(rustc);
            cmd
        }
        None => Command::new(rustc),
    }
}

// `1.84.0`, `1.100.0-nightly` or `1.84.0-beta.5`, optionally followed by
// `+` build metadata on vendored compilers.
fn parse_release(release: &str) -> Option<Release> {
    let release = release.split('+').next()?;
    let mut parts = release.splitn(2, '-');
    let triple = parts.next()?;
    let pre = parts.next().unwrap_or("").to_string();
    let mut numbers = triple.split('.');
    let major = numbers.next()?.parse().ok()?;
    let minor = numbers.next()?.parse().ok()?;
    let patch = numbers.next()?.parse().ok()?;
    if numbers.next().is_some() {
        return None;
    }
    Some(Release {
        major,
        minor,
        patch,
        pre,
    })
}
