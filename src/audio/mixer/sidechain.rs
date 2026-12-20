use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use super::{Address, Channel};

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Sidechain {
    pub(super) key: String,
    threshold_db: f64,
    ratio: f64,
    attack_ms: f64,
    release_ms: f64,
}

impl Sidechain {
    pub(super) fn validate(&self) -> Result<(), String> {
        let address = Address::parse(&self.key)?;
        if matches!(address, Address::Master) || address.id() != self.key {
            return Err("a sidechain key must identify an Audio track, Beats track or bus".into());
        }
        if !(-72.0..=0.0).contains(&self.threshold_db)
            || !(1.0..=20.0).contains(&self.ratio)
            || !(0.1..=200.0).contains(&self.attack_ms)
            || !(5.0..=2000.0).contains(&self.release_ms)
        {
            return Err("sidechain requires threshold -72 to 0 dB, ratio 1 to 20, attack 0.1 to 200 ms and release 5 to 2000 ms".into());
        }
        Ok(())
    }
}

pub(crate) struct Detector {
    threshold: f64,
    slope: f64,
    attack: f64,
    release: f64,
    envelope: f64,
}

impl Detector {
    pub(super) fn new(settings: &Sidechain, rate: u32) -> Self {
        Self::with_parameters(
            settings.threshold_db,
            settings.ratio,
            settings.attack_ms,
            settings.release_ms,
            rate,
        )
    }

    pub(crate) fn with_parameters(
        threshold_db: f64,
        ratio: f64,
        attack_ms: f64,
        release_ms: f64,
        rate: u32,
    ) -> Self {
        let response = |ms: f64| -(-1000.0 / (ms * f64::from(rate))).exp_m1();
        Self {
            threshold: 10.0_f64.powf(threshold_db / 20.0),
            slope: 1.0 - ratio.recip(),
            attack: response(attack_ms),
            release: response(release_ms),
            envelope: 0.0,
        }
    }

    pub(crate) fn gain(&mut self, peak: f64) -> f64 {
        let coefficient = if peak > self.envelope {
            self.attack
        } else {
            self.release
        };
        self.envelope += coefficient * (peak - self.envelope);
        if self.envelope <= self.threshold {
            1.0
        } else {
            (self.threshold / self.envelope).powf(self.slope)
        }
    }
}

/// Sources must finish before targets, including inaudible detector taps.
pub(super) fn order(nodes: &[(String, &Channel)]) -> Result<Vec<usize>, String> {
    if nodes.iter().all(|(_, channel)| channel.sidechain.is_none()) {
        return Ok((0..nodes.len()).collect());
    }
    let by_id: BTreeMap<_, _> = nodes
        .iter()
        .enumerate()
        .map(|(i, (id, _))| (id.as_str(), i))
        .collect();
    let mut dependencies = vec![BTreeSet::new(); nodes.len()];
    for (index, (_, channel)) in nodes.iter().enumerate() {
        for bus in channel.bus_edges() {
            if let Some(&target) = by_id.get(format!("bus:{bus}").as_str()) {
                dependencies[target].insert(index);
            }
        }
        if let Some(key) = channel
            .sidechain
            .as_ref()
            .and_then(|sc| by_id.get(sc.key.as_str()))
        {
            dependencies[index].insert(*key);
        }
    }
    fn visit(
        node: usize,
        dependencies: &[BTreeSet<usize>],
        active: &mut BTreeSet<usize>,
        done: &mut BTreeSet<usize>,
        result: &mut Vec<usize>,
    ) -> Result<(), String> {
        if done.contains(&node) {
            return Ok(());
        }
        if !active.insert(node) {
            return Err("cyclic mixer routing involving a sidechain key".into());
        }
        for &source in &dependencies[node] {
            visit(source, dependencies, active, done, result)?;
        }
        active.remove(&node);
        done.insert(node);
        result.push(node);
        Ok(())
    }
    let mut result = Vec::with_capacity(nodes.len());
    let mut active = BTreeSet::new();
    let mut done = BTreeSet::new();
    for node in 0..nodes.len() {
        visit(node, &dependencies, &mut active, &mut done, &mut result)?;
    }
    Ok(result)
}
