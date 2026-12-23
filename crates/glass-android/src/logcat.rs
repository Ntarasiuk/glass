//! The viewer's log, in logcat under "glass".

use std::ffi::CString;
use std::io::Write;

use tracing_subscriber::fmt::MakeWriter;

struct Logcat;
struct Line(ndk_sys::android_LogPriority);

impl Write for Line {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        let text: Vec<u8> = buf.iter().copied().filter(|&b| b != 0).collect();
        if let Ok(text) = CString::new(text.trim_ascii_end()) {
            // SAFETY: both are C strings that outlive the call.
            unsafe { ndk_sys::__android_log_write(self.0.0 as i32, c"glass".as_ptr(), text.as_ptr()) };
        }
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl<'a> MakeWriter<'a> for Logcat {
    type Writer = Line;

    fn make_writer(&'a self) -> Line {
        Line(ndk_sys::android_LogPriority::ANDROID_LOG_INFO)
    }

    fn make_writer_for(&'a self, meta: &tracing::Metadata<'_>) -> Line {
        use ndk_sys::android_LogPriority as P;
        Line(match *meta.level() {
            tracing::Level::ERROR => P::ANDROID_LOG_ERROR,
            tracing::Level::WARN => P::ANDROID_LOG_WARN,
            tracing::Level::INFO => P::ANDROID_LOG_INFO,
            _ => P::ANDROID_LOG_DEBUG,
        })
    }
}

pub fn start() {
    let _ = tracing::subscriber::set_global_default(
        tracing_subscriber::fmt().with_max_level(tracing::Level::INFO).with_ansi(false).without_time().with_level(false).with_writer(Logcat).finish(),
    );
}
