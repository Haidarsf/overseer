//! Reads every session on this machine and says how long it took: `cargo run --release -p overseer-core --example scan`.
//! Set OVERSEER_HOME to an empty folder to start without an index.

use overseer_core::{config::PriceTable, history, reports, store::Store, text, time};
use std::time::Instant;

fn main() {
    let start = Instant::now();
    let mut store = Store::open(history::default_file());
    println!("open        {:>8.1?}", start.elapsed());
    for name in ["first scan", "second scan"] {
        let start = Instant::now();
        store.scan(|_| {});
        println!("{name:<11} {:>8.1?}", start.elapsed());
    }
    let start = Instant::now();
    let snap = store.snapshot();
    println!("snapshot    {:>8.1?}", start.elapsed());
    for by in [reports::Group::Day, reports::Group::Session] {
        let start = Instant::now();
        let rows = reports::build(snap.all_usage(), 0, time::now() + time::DAY, by, &PriceTable::default(), &snap.titles());
        println!("{:<11} {:>8.1?}", format!("{} report", by.key()), start.elapsed());
        if by == reports::Group::Day {
            for r in rows.iter().rev().take(5) {
                println!("  {} {:>7} {:>9} ${:.2}", r.key, text::thousands(r.calls), text::tokens(r.billable()), r.cost);
            }
        }
    }
    let start = Instant::now();
    store.save_index();
    println!("save index  {:>8.1?}", start.elapsed());
    let calls: u32 = snap.sessions.iter().map(|s| s.calls).sum();
    println!("{} transcripts, {} sessions, {} calls", snap.sessions.len(), snap.top.len(), text::thousands(calls.into()));
}
