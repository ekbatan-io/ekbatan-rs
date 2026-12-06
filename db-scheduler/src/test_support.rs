//! What the tests of several modules share.

use std::io;
use std::sync::{Arc, Mutex, Once};
use std::time::Duration;

use opentelemetry::metrics::MeterProvider;
use opentelemetry_sdk::metrics::data::{AggregatedMetrics, MetricData};
use opentelemetry_sdk::metrics::{InMemoryMetricExporter, PeriodicReader, SdkMeterProvider};
use tracing::span::{Attributes, Id, Record};
use tracing::subscriber::Interest;
use tracing::{Event, Metadata, Subscriber};

/// A context for running `execution` outside a scheduler: a started-nowhere state, a client over a
/// recording repository, and the execution counted as running since its execution time.
pub(crate) fn execution_context(
    execution: &crate::task::Execution,
) -> crate::task::ExecutionContext {
    let clock: Arc<dyn crate::Clock> =
        Arc::new(crate::clock::SettableClock::at(execution.execution_time));
    let client = crate::client::SchedulerClient::new(
        Arc::new(crate::repository::recording::RecordingRepository::default()),
        Arc::new(crate::serializer::JsonSerializer),
        crate::event::SchedulerListeners::noop(),
        clock.clone(),
    );
    let config = crate::heartbeat::HeartbeatConfig::new(
        Duration::from_secs(60),
        4,
        Duration::from_secs(240),
    );
    let running = crate::executor::CurrentlyExecuting::new(execution.clone(), clock, config);
    crate::task::ExecutionContext::new(
        Arc::new(crate::state::SettableSchedulerState::new()),
        execution.clone(),
        client,
        Arc::new(running),
    )
}

/// What was logged while it was held: everything at DEBUG and up, as text.
pub(crate) struct Logs(Arc<Mutex<Vec<u8>>>);

impl Logs {
    pub(crate) fn capture() -> (Logs, tracing::subscriber::DefaultGuard) {
        Self::capture_from(tracing::Level::DEBUG)
    }

    /// Everything, TRACE too.
    pub(crate) fn capture_all() -> (Logs, tracing::subscriber::DefaultGuard) {
        Self::capture_from(tracing::Level::TRACE)
    }

    fn capture_from(level: tracing::Level) -> (Logs, tracing::subscriber::DefaultGuard) {
        static ASK_EACH_TIME: Once = Once::new();
        ASK_EACH_TIME.call_once(|| {
            tracing::subscriber::set_global_default(AskEachTime)
                .expect("no other global subscriber in the tests");
        });
        let buffer = Arc::new(Mutex::new(Vec::new()));
        let writer = buffer.clone();
        let subscriber = tracing_subscriber::fmt()
            .with_ansi(false)
            .with_max_level(level)
            .with_writer(move || BufferWriter(writer.clone()))
            .finish();
        (Logs(buffer), tracing::subscriber::set_default(subscriber))
    }

    pub(crate) fn text(&self) -> String {
        String::from_utf8(self.0.lock().unwrap().clone()).unwrap()
    }
}

struct BufferWriter(Arc<Mutex<Vec<u8>>>);

impl io::Write for BufferWriter {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// The global subscriber of the tests: it logs nothing, and finds every callsite of interest
/// "sometimes", so each event asks the subscriber of its own thread.
///
/// Without it a capture can miss its lines. While exactly one subscriber is registered, tracing
/// decides a callsite's interest, when the callsite is first reached, by asking the reaching
/// thread's subscriber; a test thread with none caches "never", and the one thread capturing then
/// never sees that callsite's events. Found as a flaky resolver test once the client's database
/// cases captured logs too.
struct AskEachTime;

impl Subscriber for AskEachTime {
    fn register_callsite(&self, _: &'static Metadata<'static>) -> Interest {
        Interest::sometimes()
    }

    fn enabled(&self, _: &Metadata<'_>) -> bool {
        false
    }

    fn new_span(&self, _: &Attributes<'_>) -> Id {
        Id::from_u64(1)
    }

    fn record(&self, _: &Id, _: &Record<'_>) {}

    fn record_follows_from(&self, _: &Id, _: &Id) {}

    fn event(&self, _: &Event<'_>) {}

    fn enter(&self, _: &Id) {}

    fn exit(&self, _: &Id) {}
}

/// An OpenTelemetry meter, and what it reports when asked.
pub(crate) struct MetricReadings {
    provider: SdkMeterProvider,
    exporter: InMemoryMetricExporter,
}

impl MetricReadings {
    pub(crate) fn new() -> Self {
        let exporter = InMemoryMetricExporter::default();
        let provider = SdkMeterProvider::builder()
            .with_reader(PeriodicReader::builder(exporter.clone()).build())
            .build();
        MetricReadings { provider, exporter }
    }

    pub(crate) fn meter(&self) -> opentelemetry::metrics::Meter {
        self.provider.meter("db-scheduler-tests")
    }

    /// Every reading now, one line each, sorted: `name{key=value,...} value`; a histogram
    /// shows its count and sum.
    pub(crate) fn now(&self) -> Vec<String> {
        let mut lines: Vec<String> = self
            .collect()
            .into_iter()
            .flat_map(|metric| metric.lines)
            .collect();
        lines.sort();
        lines
    }

    /// Each metric's name, description and unit, sorted.
    pub(crate) fn described(&self) -> Vec<String> {
        let mut lines: Vec<String> = self
            .collect()
            .into_iter()
            .map(|metric| format!("{} | {} | {}", metric.name, metric.description, metric.unit))
            .collect();
        lines.sort();
        lines
    }

    fn collect(&self) -> Vec<Reading> {
        self.exporter.reset();
        self.provider.force_flush().unwrap();
        let mut readings = Vec::new();
        for resource in self.exporter.get_finished_metrics().unwrap() {
            for scope in resource.scope_metrics() {
                for metric in scope.metrics() {
                    let name = metric.name();
                    let mut lines = Vec::new();
                    match metric.data() {
                        AggregatedMetrics::F64(MetricData::Gauge(gauge)) => {
                            for point in gauge.data_points() {
                                let attributes = shown(point.attributes());
                                lines.push(format!("{name}{attributes} {}", point.value()));
                            }
                        }
                        AggregatedMetrics::I64(MetricData::Gauge(gauge)) => {
                            for point in gauge.data_points() {
                                let attributes = shown(point.attributes());
                                lines.push(format!("{name}{attributes} {}", point.value()));
                            }
                        }
                        AggregatedMetrics::U64(MetricData::Sum(sum)) => {
                            for point in sum.data_points() {
                                let attributes = shown(point.attributes());
                                lines.push(format!("{name}{attributes} {}", point.value()));
                            }
                        }
                        AggregatedMetrics::F64(MetricData::Histogram(histogram)) => {
                            for point in histogram.data_points() {
                                let attributes = shown(point.attributes());
                                let (count, sum) = (point.count(), point.sum());
                                lines.push(format!("{name}{attributes} count={count} sum={sum}"));
                            }
                        }
                        other => panic!("{name}: unexpected data {other:?}"),
                    }
                    readings.push(Reading {
                        name: name.to_owned(),
                        description: metric.description().to_owned(),
                        unit: metric.unit().to_owned(),
                        lines,
                    });
                }
            }
        }
        readings
    }
}

/// One metric as read: what it is, and a line for each of its points.
struct Reading {
    name: String,
    description: String,
    unit: String,
    lines: Vec<String>,
}

fn shown<'a>(attributes: impl Iterator<Item = &'a opentelemetry::KeyValue>) -> String {
    let mut pairs: Vec<String> = attributes
        .map(|kv| format!("{}={}", kv.key.as_str(), kv.value.as_str()))
        .collect();
    pairs.sort();
    format!("{{{}}}", pairs.join(","))
}
