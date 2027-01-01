//! Token use and API-equivalent cost, grouped.

use crate::config::{Costs, PriceTable};
use crate::models::Usage;
use crate::text;
use crate::time::{self, Ms};
use std::collections::HashMap;
use std::hash::Hash;
use std::sync::Arc;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Group {
    Day,
    Project,
    Model,
    Session,
}

impl Group {
    pub fn parse(s: &str) -> Self {
        match s {
            "project" => Self::Project,
            "model" => Self::Model,
            "session" => Self::Session,
            _ => Self::Day,
        }
    }
    pub fn key(self) -> &'static str {
        match self {
            Self::Day => "day",
            Self::Project => "project",
            Self::Model => "model",
            Self::Session => "session",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Row {
    pub key: String,
    pub calls: i64,
    pub input: i64,
    pub output: i64,
    pub cache_write: i64,
    pub cache_read: i64,
    pub cost: f64,
}

impl Row {
    pub fn billable(&self) -> i64 {
        self.input + self.output + self.cache_write
    }
    fn add(&mut self, u: &Usage, cost: f64) {
        self.calls += 1;
        self.input += u.input;
        self.output += u.output;
        self.cache_write += u.cache_write;
        self.cache_read += u.cache_read;
        self.cost += cost;
    }
    fn merge(&mut self, r: Row) {
        self.calls += r.calls;
        self.input += r.input;
        self.output += r.output;
        self.cache_write += r.cache_write;
        self.cache_read += r.cache_read;
        self.cost += r.cost;
    }
}

/// One row per day (oldest first), project, model or session (most tokens first), for from <= time < to.
pub fn build<'a>(
    usage: impl Iterator<Item = (&'a Arc<str>, &'a Usage)>,
    from: Ms,
    to: Ms,
    by: Group,
    prices: &PriceTable,
    titles: &HashMap<&str, &str>,
) -> Vec<Row> {
    let usage = usage.filter(|(_, u)| u.time >= from && u.time < to);
    let none = || "(unknown)".to_string();
    // group by cheap keys, and make each name only once
    let named = match by {
        Group::Day => group(usage, prices, |_, u| time::day_start_cached(u.time), |k| time::format(*k, "%Y-%m-%d")),
        Group::Project => group(usage, prices, |_, u| u.project.as_deref(), |k| k.map_or_else(none, str::to_string)),
        Group::Model => group(usage, prices, |_, u| u.model.as_deref(), |k| text::pretty_model(*k)),
        Group::Session => group(usage, prices, |o, _| &**o, |k: &&str| titles.get(k).unwrap_or(k).to_string()),
    };
    let mut rows: HashMap<String, Row> = HashMap::new();
    for r in named {
        rows.entry(r.key.clone()).or_insert_with(|| Row { key: r.key.clone(), ..Default::default() }).merge(r);
    }
    let mut rows: Vec<Row> = rows.into_values().collect();
    rows.sort_by(|a, b| a.key.cmp(&b.key));
    if by != Group::Day {
        rows.sort_by_key(|r| -r.billable());
    }
    rows
}

fn group<'a, K: Hash + Eq>(
    usage: impl Iterator<Item = (&'a Arc<str>, &'a Usage)>,
    prices: &PriceTable,
    key: impl Fn(&'a Arc<str>, &'a Usage) -> K,
    name: impl Fn(&K) -> String,
) -> Vec<Row> {
    let mut costs = Costs::new(prices);
    let mut rows: HashMap<K, Row> = HashMap::new();
    for (owner, u) in usage {
        rows.entry(key(owner, u)).or_default().add(u, costs.of(u));
    }
    rows.into_iter().map(|(k, r)| Row { key: name(&k), ..r }).collect()
}

pub fn to_csv(rows: &[Row], key_name: &str) -> String {
    let mut out =
        format!("{key_name},model_calls,input_tokens,output_tokens,cache_write_tokens,cache_read_tokens,api_equivalent_cost_usd\n");
    for r in rows {
        let key = if r.key.contains([',', '"', '\n']) { format!("\"{}\"", r.key.replace('"', "\"\"")) } else { r.key.clone() };
        out += &format!("{key},{},{},{},{},{},{:.4}\n", r.calls, r.input, r.output, r.cache_write, r.cache_read, r.cost);
    }
    out
}
