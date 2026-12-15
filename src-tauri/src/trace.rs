//! Start-up timing, for measuring. Set the environment variable STICKY_TRACE to a
//! file name and the app appends "<milliseconds since it started> <what happened>"
//! lines to it. Does nothing otherwise.

use std::io::Write;
use std::sync::OnceLock;
use std::time::Instant;

static START: OnceLock<(Instant, Option<std::path::PathBuf>)> = OnceLock::new();

pub fn mark(what: &str) {
    let (t0, file) = START.get_or_init(|| (Instant::now(), std::env::var_os("STICKY_TRACE").filter(|v| !v.is_empty()).map(Into::into)));
    if let Some(mut f) = file.as_ref().and_then(|f| std::fs::OpenOptions::new().create(true).append(true).open(f).ok()) {
        let _ = writeln!(f, "{:>5} {what}", t0.elapsed().as_millis());
    }
}
