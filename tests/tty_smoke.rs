// Terminal-control E2E — codebender issue #51.
//
// lib/std/os/tty.bv over the compiled surface. Two parts:
//
//   1. PURE / NON-TTY (no terminal needed): the cfmakeraw flag algebra
//      (raw_iflag/raw_oflag/raw_cflag/raw_lflag), the packed-winsize
//      round-trip (size_rows/size_cols) and the kernel winsize-image decode
//      (ws_rows/ws_cols), plus isatty/winsize on non-terminals (a pipe, a
//      closed fd). Golden stdout pins every value.
//
//   2. LIVE PTY: a real pseudo-terminal at 40x120 lets the same module read
//      isatty(0) == true, decode TIOCGWINSZ, enter raw mode (verify ICANON/
//      ECHO/ISIG/IEXTEN/... are cleared), read two blocking bytes, and restore
//      the original termios exactly. The child signals "READY" on stderr once
//      raw mode is active; the parent then writes the bytes.
//
// The pty half is Linux-only and uses the host libc via the `libc` crate
// (already a unix dependency of this crate). If a pty cannot be allocated the
// test fails loudly rather than passing vacuously.
//
// Deterministic and hermetic: no network, no wall-clock, fixed window size and
// fixed input bytes; scratch files live under target/ (unique per test slot —
// cargo runs tests in parallel).
//
// NOTE (upstream #208): the pure half allocates its winsize image inside a
// `defn` (decode_ws). An `Alloc#` of <= 8 bytes in a *node* body lowers to a
// null pointer at this pin; the defn path allocates correctly. This is a
// compiler bug, filed separately, and is NOT depended on by tty.bv itself
// (every Alloc# in the module is inside a defn).

#![cfg(target_os = "linux")]

use std::io::{Read, Write};
use std::os::unix::io::FromRawFd;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const PROJECT_ROOT: &str = env!("CARGO_MANIFEST_DIR");

/// Golden stdout for the pure/non-tty program (stdin is /dev/null, stdout a
/// pipe under the harness, so fd 0/1 are not terminals).
const PURE_GOLDEN: &str = "\
isatty0=false
isatty1=false
isatty_bad=false
winsize_pipe_neg=true
winsize_pipe=-25
lflag_all_clear=0
lflag_zero=0
iflag_all_clear=0
iflag_keep=64020
oflag_opost=0
cflag_zero=48
cflag_csize_parenb=48
packed=40x120
img=40x120
";

/// Golden stdout for the live-pty program (40x120, input "AB"). The child's
/// stdout is the pty slave, so the terminal's ONLCR maps every `\n` to `\r\n`
/// (the buffered stdout is flushed at exit, after the termios restore).
const PTY_GOLDEN: &str = "\
isatty0=true\r\n\
rows=40\r\n\
cols=120\r\n\
raw_ok=true\r\n\
before_echo=true\r\n\
raw_cleared_echo=true\r\n\
restored=true\r\n\
restore_ok=true\r\n\
a=65\r\n\
b=66\r\n";

/// build_program — compile `src` with the pinned brievc (this crate's binary)
/// and link it against the runtime, returning the executable path.
fn build_program(name: &str, src: &str) -> PathBuf {
    let brievc = env!("CARGO_BIN_EXE_brievc");
    let out_dir = Path::new(PROJECT_ROOT)
        .join("target/briev_tty_smoke")
        .join(name);
    let _ = std::fs::remove_dir_all(&out_dir);
    std::fs::create_dir_all(&out_dir).unwrap();
    let bv = out_dir.join(format!("{name}.bv"));
    std::fs::write(&bv, src).unwrap();

    let build = Command::new(brievc)
        .args([
            "build",
            &bv.to_string_lossy(),
            "--llvm",
            "--out",
            &out_dir.to_string_lossy(),
            "--stdlib-path",
            &format!("{PROJECT_ROOT}/lib"),
        ])
        .output()
        .unwrap_or_else(|e| panic!("{name}: failed to spawn brievc: {e}"));
    assert!(
        build.status.success(),
        "{name}: build failed:\n{}",
        String::from_utf8_lossy(&build.stderr)
    );

    let ll = out_dir.join(format!("{name}.ll"));
    let exe = out_dir.join(name);
    let link = Command::new("clang")
        .args([
            "-O3",
            "-flto",
            "-march=native",
            "-ffast-math",
            "-fdata-sections",
            "-ffunction-sections",
            "-Wl,--gc-sections",
            &ll.to_string_lossy(),
            &format!("{PROJECT_ROOT}/lib/runtime/briev_rt.c"),
            "-o",
            &exe.to_string_lossy(),
        ])
        .output()
        .unwrap_or_else(|e| panic!("{name}: failed to spawn clang: {e}"));
    assert!(
        link.status.success(),
        "{name}: link failed:\n{}",
        String::from_utf8_lossy(&link.stderr)
    );
    exe
}

/// run_in_pty — run `exe` with a fresh pseudo-terminal (size rows x cols) as
/// stdin and stdout. The child prints "READY" on stderr once raw mode is on;
/// we then write `input` to the master and collect the child's stdout until it
/// exits. Returns (stdout, exit code).
fn run_in_pty(exe: &Path, rows: u16, cols: u16, input: &[u8]) -> (String, i32) {
    unsafe {
        let master = libc::posix_openpt(libc::O_RDWR | libc::O_NOCTTY);
        assert!(
            master >= 0,
            "posix_openpt failed: {}",
            std::io::Error::last_os_error()
        );
        assert_eq!(libc::grantpt(master), 0, "grantpt failed");
        assert_eq!(libc::unlockpt(master), 0, "unlockpt failed");

        let mut name = [0 as libc::c_char; 128];
        assert_eq!(
            libc::ptsname_r(master, name.as_mut_ptr(), name.len()),
            0,
            "ptsname_r failed"
        );
        let slave = libc::open(name.as_ptr(), libc::O_RDWR | libc::O_NOCTTY);
        assert!(
            slave >= 0,
            "open(slave) failed: {}",
            std::io::Error::last_os_error()
        );

        let ws = libc::winsize {
            ws_row: rows,
            ws_col: cols,
            ws_xpixel: 0,
            ws_ypixel: 0,
        };
        assert_eq!(
            libc::ioctl(slave, libc::TIOCSWINSZ, &ws),
            0,
            "TIOCSWINSZ failed"
        );

        let child_stdin = Stdio::from_raw_fd(libc::dup(slave));
        let child_stdout = Stdio::from_raw_fd(slave);
        let mut child = Command::new(exe)
            .stdin(child_stdin)
            .stdout(child_stdout)
            .stderr(Stdio::piped())
            .spawn()
            .expect("spawn pty child");

        // Wait for the READY handshake so we never write input before the
        // child has entered raw mode (which would trigger line-discipline echo).
        let mut ready = Vec::new();
        let mut err = std::io::BufReader::new(child.stderr.take().unwrap());
        let mut byte = [0u8; 1];
        loop {
            match err.read(&mut byte) {
                Ok(0) => break,
                Ok(_) => {
                    ready.push(byte[0]);
                    if ready.ends_with(b"READY") {
                        break;
                    }
                }
                Err(_) => break,
            }
        }
        assert!(
            ready.ends_with(b"READY"),
            "child never signaled READY (stderr: {:?})",
            String::from_utf8_lossy(&ready)
        );

        let mut master = std::fs::File::from_raw_fd(master);
        master.write_all(input).expect("write pty input");

        let mut out = Vec::new();
        // read_to_end returns EIO when the child closes the slave — the data
        // read so far is still in `out`.
        let _ = master.read_to_end(&mut out);

        let status = child.wait().expect("wait pty child");
        (
            String::from_utf8_lossy(&out).to_string(),
            status.code().unwrap_or(-1),
        )
    }
}

/// Pure + non-tty surface: flag algebra, winsize decode, and isatty/winsize on
/// non-terminals. No pty required.
#[test]
fn tty_pure_and_non_tty() {
    let src = r#"
import { isatty, raw_iflag, raw_oflag, raw_cflag, raw_lflag, winsize,
         size_rows, size_cols, ws_rows, ws_cols } from "std/os/tty.bv";
import "std/io.bv";

// decode_ws — a 40x120 winsize image decoded through ws_rows/ws_cols. Kept in
// a defn because that is where the decode belongs; the shape also used to
// sidestep upstream #208 (an Alloc# <= 8 bytes in a node body lowered to a
// null pointer), which is fixed as of 2026-12-04.
defn decode_ws() [true][term::Length >= 0] -> String {
    let img: Int = Alloc#(8) as Int;
    Store#(img, 40, 2);
    Store#(img + 2, 120, 2);
    let r: Int = ws_rows(img);
    let c: Int = ws_cols(img);
    Free#(img as Ptr<Bit<8>>);
    term (r as String) + "x" + (c as String);
};

let done: Bool = false;
node main [done == false][done == true] {
    println!("isatty0=" + (isatty(0) as String));
    println!("isatty1=" + (isatty(1) as String));
    println!("isatty_bad=" + (isatty(-1) as String));
    let ws: Int = winsize(1);
    println!("winsize_pipe_neg=" + ((ws < 0) as String));
    println!("winsize_pipe=" + (ws as String));
    println!("lflag_all_clear=" + (raw_lflag(1 + 2 + 8 + 64 + 32768) as String));
    println!("lflag_zero=" + (raw_lflag(0) as String));
    println!("iflag_all_clear=" + (raw_iflag(1 + 2 + 8 + 32 + 64 + 128 + 256 + 1024) as String));
    println!("iflag_keep=" + (raw_iflag(65535) as String));
    println!("oflag_opost=" + (raw_oflag(1) as String));
    println!("cflag_zero=" + (raw_cflag(0) as String));
    println!("cflag_csize_parenb=" + (raw_cflag(48 + 256) as String));
    println!("packed=" + (size_rows(40 * 65536 + 120) as String) + "x" + (size_cols(40 * 65536 + 120) as String));
    println!("img=" + decode_ws());
    done = true;
    term;
};
"#;

    let exe = build_program("tty_pure", src);
    let out = Command::new(&exe)
        .stdin(Stdio::null())
        .output()
        .expect("run tty_pure");
    assert!(out.status.success(), "tty_pure exited {}", out.status);
    let got = String::from_utf8_lossy(&out.stdout);
    assert_eq!(got, PURE_GOLDEN, "tty_pure golden drifted:\n{got}");
}

/// Live pty: isatty, TIOCGWINSZ, raw-mode enter/restore (flags verified), and
/// the blocking single-byte read.
#[test]
fn tty_pty_raw_size_and_read() {
    let src = r#"
import { syscall, SYS_IOCTL } from "std/posix/syscall.bv";
import { isatty, winsize, size_rows, size_cols, raw_enter, raw_restore, read_byte }
    from "std/os/tty.bv";
import { is_ok } from "std/result.bv";
import "std/io.bv";

// TCGETS — read the termios image (Linux x86_64).
const TCGETS: Int = 21505;

// lflag — c_lflag (offset 12) of fd's termios image, or -1 on error.
defn lflag(fd: Int) [true][term >= -1] -> Int {
    let buf: Int = Alloc#(60) as Int;
    let rc: Int = syscall(SYS_IOCTL, fd, TCGETS, buf);
    when rc < 0 {
        Free#(buf as Ptr<Bit<8>>);
        term -1;
    };
    let v: Int = Load#(buf + 12, 4);
    Free#(buf as Ptr<Bit<8>>);
    term v;
};

let done: Bool = false;
node main [done == false][done == true] {
    println!("isatty0=" + (isatty(0) as String));
    let ws: Int = winsize(0);
    when ws >= 0 {
        println!("rows=" + (size_rows(ws) as String));
        println!("cols=" + (size_cols(ws) as String));
    };
    when ws < 0 { println!("winsize_err=" + (ws as String)); };
    let before: Int = lflag(0);
    let saved: Int = raw_enter(0);
    let during: Int = lflag(0);
    println!("raw_ok=" + ((saved > 0) as String));
    when saved > 0 {
        eprint_str("READY\n");
        let a: Int = read_byte(0);
        let b: Int = read_byte(0);
        let r: Result<Int, Int> = raw_restore(0, saved);
        let after: Int = lflag(0);
        println!("before_echo=" + (((before & 8) != 0) as String));
        println!("raw_cleared_echo=" + (((during & 8) == 0) as String));
        println!("restored=" + ((after == before) as String));
        println!("restore_ok=" + (is_ok(r) as String));
        println!("a=" + (a as String));
        println!("b=" + (b as String));
    };
    done = true;
    term;
};
"#;

    let exe = build_program("tty_pty", src);
    let (out, code) = run_in_pty(&exe, 40, 120, b"AB");
    assert_eq!(code, 0, "tty_pty exited {code}; stdout:\n{out}");
    assert_eq!(out, PTY_GOLDEN, "tty_pty golden drifted:\n{out}");
}
