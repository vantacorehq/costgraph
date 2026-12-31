use costgraph::{
    analyze, convert_input_to_currency, reconcile_events, AnalysisInput, Event, EventKind, FxRate,
};
use std::hint::black_box;
use std::time::{Duration, Instant};

const EVENTS: usize = 10_000;
const ROUNDS: usize = 51;

fn input() -> AnalysisInput {
    let events = (0..EVENTS)
        .map(|index| {
            let operation = format!("op-{:04}", index % 1_000);
            let currency = if index % 2 == 0 { "USD" } else { "EUR" };
            Event {
                id: format!("event-{index:06}"),
                kind: if index % 3 == 0 {
                    EventKind::Revenue
                } else {
                    EventKind::Cost
                },
                amount_minor: 100 + (index % 9_000) as i64,
                currency: currency.to_owned(),
                operation_id: Some(operation),
                pool_id: None,
                description: Some("deterministic benchmark fixture".to_owned()),
                cost_category: None,
            }
        })
        .collect();
    AnalysisInput {
        events,
        allocations: Vec::new(),
    }
}

fn percentile(samples: &mut [Duration], p: usize) -> Duration {
    samples.sort_unstable();
    samples[((samples.len() - 1) * p).div_ceil(100)]
}

fn measure<F: FnMut() -> usize>(name: &str, mut run: F) {
    let mut samples = Vec::with_capacity(ROUNDS);
    for _ in 0..ROUNDS {
        let started = Instant::now();
        let result = run();
        samples.push(started.elapsed());
        black_box(result);
    }
    let mut ordered = samples.clone();
    let p50 = percentile(&mut ordered, 50);
    let p99 = percentile(&mut ordered, 99);
    println!(
        "{name}: throughput_p50={:.0} events/s latency_p50={:.3} us/event latency_p99={:.3} us/event",
        EVENTS as f64 / p50.as_secs_f64(),
        p50.as_secs_f64() * 1e6 / EVENTS as f64,
        p99.as_secs_f64() * 1e6 / EVENTS as f64,
    );
}

fn main() {
    let baseline = input();
    let mut changed = baseline.clone();
    changed.events[0].amount_minor += 1;
    let rates = [FxRate {
        rate_id: "eur-usd-benchmark".into(),
        from_currency: "EUR".into(),
        to_currency: "USD".into(),
        numerator: 108,
        denominator: 100,
    }];

    println!("costgraph benchmark: events={EVENTS} operations=1000 rounds={ROUNDS}");
    measure("analyze", || analyze(&baseline).unwrap().operations.len());
    measure("reconcile", || {
        reconcile_events(&baseline, &changed)
            .unwrap()
            .changed_events
            .len()
    });
    measure("fx-normalization", || {
        convert_input_to_currency(&baseline, "USD", &rates)
            .unwrap()
            .conversions
            .len()
    });
    println!("scope=deterministic in-memory ledger fixture; no database or external FX lookup");
}
