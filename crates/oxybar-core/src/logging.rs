//! Log output: one line per event with a UTC timestamp, level, target and fields.

use tracing::Subscriber;
use tracing::level_filters::LevelFilter;
use tracing_subscriber::EnvFilter;
use tracing_subscriber::fmt::MakeWriter;

/// Builds the subscriber the bar logs through. `filter` is the value of `RUST_LOG`: `debug`,
/// `lua=off` and so on. Without one, everything from `info` up is logged.
pub fn subscriber<W>(filter: Option<&str>, ansi: bool, writer: W) -> impl Subscriber + Send + Sync + use<W>
where
    W: for<'a> MakeWriter<'a> + Send + Sync + 'static,
{
    let filter =
        EnvFilter::builder().with_default_directive(LevelFilter::INFO.into()).parse_lossy(filter.unwrap_or_default());
    tracing_subscriber::fmt().with_env_filter(filter).with_ansi(ansi).with_writer(writer).finish()
}

#[cfg(test)]
mod tests {
    use crate::testutil::logs;

    fn emit() {
        tracing::debug!("quiet");
        tracing::info!(answer = 42, "loud");
    }

    #[test]
    fn logs_info_and_up_by_default() {
        let out = logs(None, emit);
        assert_eq!(out.lines().count(), 1, "{out}");
        let (timestamp, rest) = out.split_once(' ').unwrap();
        assert!(timestamp.starts_with("20") && timestamp.ends_with('Z'), "{out}");
        assert_eq!(rest.trim(), "INFO oxybar_core::logging::tests: loud answer=42");
    }

    #[test]
    fn the_filter_changes_the_level() {
        assert_eq!(logs(Some("debug"), emit).lines().count(), 2);
        assert_eq!(logs(Some("off"), emit), "");
    }
}
