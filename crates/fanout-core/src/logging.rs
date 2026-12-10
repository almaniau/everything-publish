//! Log pipeline: every formatted line passes through [`crate::redact::redact`].

use std::io::{self, Write};
use tracing_subscriber::fmt::MakeWriter;

/// Wraps a [`MakeWriter`] so every write is redacted before it reaches the sink.
#[derive(Clone)]
pub struct RedactingMakeWriter<M> {
    inner: M,
}

impl<M> RedactingMakeWriter<M> {
    pub fn new(inner: M) -> Self {
        Self { inner }
    }
}

/// Writer produced by [`RedactingMakeWriter`].
pub struct RedactingWriter<W> {
    inner: W,
}

impl<W: Write> Write for RedactingWriter<W> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let text = String::from_utf8_lossy(buf);
        self.inner.write_all(crate::redact::redact(&text).as_bytes())?;
        // Report the caller's length: the redacted output may differ in size.
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        self.inner.flush()
    }
}

impl<'a, M> MakeWriter<'a> for RedactingMakeWriter<M>
where
    M: MakeWriter<'a>,
{
    type Writer = RedactingWriter<M::Writer>;

    fn make_writer(&'a self) -> Self::Writer {
        RedactingWriter {
            inner: self.inner.make_writer(),
        }
    }
}

/// Build a subscriber that writes redacted, timestamped lines to `writer`.
/// `filter` uses `EnvFilter` syntax, for example `"info"` or `"fanout_core=debug"`.
pub fn subscriber<M>(writer: M, filter: &str) -> impl tracing::Subscriber + Send + Sync
where
    M: for<'a> MakeWriter<'a> + Send + Sync + 'static,
{
    let filter =
        tracing_subscriber::EnvFilter::try_new(filter).unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info"));
    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_ansi(false)
        .with_target(true)
        .with_writer(RedactingMakeWriter::new(writer))
        .finish()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    #[derive(Clone, Default)]
    struct Sink(Arc<Mutex<Vec<u8>>>);

    impl Sink {
        fn text(&self) -> String {
            String::from_utf8(self.0.lock().expect("lock").clone()).expect("utf8")
        }
    }

    impl Write for Sink {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            self.0.lock().expect("lock").extend_from_slice(buf);
            Ok(buf.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    impl<'a> MakeWriter<'a> for Sink {
        type Writer = Sink;
        fn make_writer(&'a self) -> Self::Writer {
            self.clone()
        }
    }

    #[test]
    fn writer_redacts_and_reports_full_length() {
        let sink = Sink::default();
        let mut w = RedactingMakeWriter::new(sink.clone()).make_writer();
        let line = b"token=abcdefghijklmnop done\n";
        assert_eq!(w.write(line).expect("write"), line.len());
        w.flush().expect("flush");
        assert_eq!(sink.text(), "token=[REDACTED] done\n");
    }

    #[test]
    fn tracing_events_are_redacted_end_to_end() {
        let sink = Sink::default();
        let sub = subscriber(sink.clone(), "trace");
        tracing::subscriber::with_default(sub, || {
            tracing::info!(url = "https://x.test/cb?code=SECRETCODE123456&state=1", "callback");
            tracing::warn!("header Authorization: Bearer SECRETBEARER98765");
        });
        let out = sink.text();
        assert!(out.contains("callback"));
        assert!(!out.contains("SECRETCODE123456"), "{out}");
        assert!(!out.contains("SECRETBEARER98765"), "{out}");
        assert!(out.contains("[REDACTED]"));
    }

    #[test]
    fn filter_drops_lower_levels() {
        let sink = Sink::default();
        let sub = subscriber(sink.clone(), "warn");
        tracing::subscriber::with_default(sub, || {
            tracing::info!("quiet");
            tracing::warn!("loud");
        });
        let out = sink.text();
        assert!(!out.contains("quiet"));
        assert!(out.contains("loud"));
    }

    #[test]
    fn invalid_filter_falls_back_to_info() {
        let sink = Sink::default();
        let sub = subscriber(sink.clone(), "not a [valid filter");
        tracing::subscriber::with_default(sub, || {
            tracing::debug!("hidden");
            tracing::info!("shown");
        });
        let out = sink.text();
        assert!(out.contains("shown"));
        assert!(!out.contains("hidden"));
    }
}
