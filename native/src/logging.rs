//! What GPUI says about the graphics and the windows, on stderr: start Raylith from a terminal
//! with `RAYLITH_LOG=info` (or error, warn, debug, trace). Without it nothing is written.

struct Stderr;

impl log::Log for Stderr {
    fn enabled(&self, _: &log::Metadata) -> bool {
        true // log::set_max_level decides
    }

    fn log(&self, r: &log::Record) {
        eprintln!("[{}] {}: {}", r.level(), r.target(), r.args());
    }

    fn flush(&self) {}
}

pub fn start() {
    let Some(level) = std::env::var("RAYLITH_LOG").ok().and_then(|l| l.parse().ok()) else { return };
    if log::set_logger(&Stderr).is_ok() {
        log::set_max_level(level);
    }
}
