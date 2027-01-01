//! What GPUI says about the graphics and the windows, on stderr: start Raylith from a terminal
//! with `RAYLITH_LOG=info` (or error, warn, debug, trace). Without it nothing is written.

struct Stderr(log::LevelFilter);

/// Chatter between programs and the shader compiler's thinking: none of it about what you see.
const LEFT_OUT: [&str; 3] = ["zbus", "tracing", "naga"];

impl log::Log for Stderr {
    fn enabled(&self, of: &log::Metadata) -> bool {
        of.level() <= self.0 && !LEFT_OUT.iter().any(|l| of.target().starts_with(l))
    }

    fn log(&self, r: &log::Record) {
        if self.enabled(r.metadata()) {
            eprintln!("[{}] {}: {}", r.level(), r.target(), r.args());
        }
    }

    fn flush(&self) {}
}

pub fn start() {
    let Some(level) = std::env::var("RAYLITH_LOG").ok().and_then(|l| l.parse().ok()) else { return };
    if log::set_boxed_logger(Box::new(Stderr(level))).is_ok() {
        log::set_max_level(level);
    }
}
