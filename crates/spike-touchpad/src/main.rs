//! `spike-touchpad` (T51, step 1): one guided session that measures what
//! reading the touchpad with Raw Input costs, and records swipes.
//!
//! ```text
//! cargo run -p spike-touchpad --release
//! cargo run -p spike-touchpad --release -- --synthetic   # no touchpad, no verdict
//!     [--out <file>]                                     # default touchpad-results.txt
//! ```
//!
//! `--receiver` is how the program starts its own helper processes.

#[cfg(windows)]
mod win;

#[cfg(windows)]
fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = if args.iter().any(|a| a == "--receiver") {
        win::helper::serve()
    } else {
        win::session::run(&args)
    };
    if let Err(error) = result {
        eprintln!("spike-touchpad: {error}");
        std::process::exit(1);
    }
}

#[cfg(not(windows))]
fn main() {
    eprintln!("spike-touchpad needs Windows");
    std::process::exit(1);
}
