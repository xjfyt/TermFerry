//! One read-only observation per exec channel. No process names, command lines,
//! per-process directories, mount sources or addresses leave the host.
use std::{collections::BTreeMap, fmt, time::Duration};

use anyhow::{Result, ensure};

use crate::Session;

// Pass the fixed awk program as one argument so non-POSIX login shells do not
// need to understand the probe. Missing procfs files omit just those fields.
const COMMAND: &str = r#"sh -c 'export LC_ALL=C
if [ "$(uname -s)" != Linux ]; then echo tf-unsupported; exit; fi
df -Pk / | awk "$1"' sh '
BEGIN {
    print "tf-linux"
    if ((getline < "/proc/uptime") > 0) print "up", $1
    if ((getline < "/proc/loadavg") > 0) print "load", $1, $2, $3
    if ((getline < "/proc/stat") > 0 && $1 == "cpu")
        print "cpu", $2, $3, $4, $5, $6, $7, $8, $9
    while ((getline < "/proc/meminfo") > 0)
        if (($1 == "MemTotal:" || $1 == "MemAvailable:") && $3 == "kB") print $1, $2
    while ((getline < "/proc/net/dev") > 0)
        if (sub(/:/, " ") && $1 != "lo") print "net", $1, $2, $10
}
NF >= 6 && $NF == "/" {print "disk", $(NF-4), $(NF-3)}
END {print "tf-end"}'"#;

#[derive(Debug)]
pub struct ResourceUnsupported;

impl fmt::Display for ResourceUnsupported {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Resource monitoring requires Linux")
    }
}

impl std::error::Error for ResourceUnsupported {}

/// Capacities in bytes and rates in bytes per second. Missing metrics are not zero.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ResourceMetrics {
    /// 0..=100 across all cores, with iowait counted as idle.
    pub cpu_percent: Option<f64>,
    pub memory_used: Option<u64>,
    pub memory_total: Option<u64>,
    /// Root filesystem only.
    pub disk_used: Option<u64>,
    pub disk_total: Option<u64>,
    /// One, five and fifteen minute load averages.
    pub load: Option<[f64; 3]>,
    pub rx_per_sec: Option<f64>,
    pub tx_per_sec: Option<f64>,
    pub uptime_secs: Option<u64>,
}

#[derive(Clone, Debug, Default)]
pub struct ResourceSample {
    values: ResourceMetrics,
    uptime: Option<f64>,
    cpu: Option<[u64; 8]>,
    interfaces: BTreeMap<String, [u64; 2]>,
}

impl Session {
    /// Explicit opt-in. Never touches the interactive PTY or starts a background task.
    pub async fn resource_sample(&self) -> Result<ResourceSample> {
        if self.0.os_hint == Some("windows") {
            return Err(ResourceUnsupported.into());
        }
        let output = self
            .probe_output(COMMAND, 16 * 1024, Duration::from_secs(3))
            .await?;
        ResourceSample::parse(&output)
    }
}

fn number(s: &str) -> Option<f64> {
    s.parse::<f64>().ok().filter(|v| v.is_finite() && *v >= 0.)
}

fn bytes(kib: &str) -> Option<u64> {
    kib.parse::<u64>().ok()?.checked_mul(1024)
}

fn counters<const N: usize>(fields: &[&str]) -> Option<[u64; N]> {
    let mut result = [0; N];
    if fields.len() != N {
        return None;
    }
    for (dest, field) in result.iter_mut().zip(fields) {
        *dest = field.parse().ok()?;
    }
    Some(result)
}

impl ResourceSample {
    fn parse(bytes_out: &[u8]) -> Result<Self> {
        let text = std::str::from_utf8(bytes_out)?.trim();
        if text == "tf-unsupported" {
            return Err(ResourceUnsupported.into());
        }
        let mut lines = text.lines();
        ensure!(
            lines.next() == Some("tf-linux") && lines.next_back() == Some("tf-end"),
            "Invalid or incomplete resource sample"
        );
        let mut sample = Self::default();
        let v = &mut sample.values;
        let mut available = None;
        for line in lines {
            let parts: Vec<_> = line.split_ascii_whitespace().collect();
            match parts.as_slice() {
                ["up", value] => {
                    sample.uptime = number(value).filter(|s| *s < u64::MAX as f64);
                    v.uptime_secs = sample.uptime.map(|s| s as u64);
                }
                ["cpu", ticks @ ..] => sample.cpu = counters(ticks),
                ["load", a, b, c] => {
                    if let (Some(a), Some(b), Some(c)) = (number(a), number(b), number(c)) {
                        v.load = Some([a, b, c]);
                    }
                }
                ["MemTotal:", total] => v.memory_total = bytes(total).filter(|n| *n > 0),
                ["MemAvailable:", free] => available = bytes(free),
                ["disk", total, used] => {
                    v.disk_total = bytes(total).filter(|n| *n > 0);
                    v.disk_used = v
                        .disk_total
                        .and_then(|total| bytes(used).filter(|n| *n <= total));
                }
                ["net", name, data @ ..] => {
                    let Some(pair) = counters(data) else { continue };
                    sample.interfaces.insert((*name).to_owned(), pair);
                }
                _ => {}
            }
        }
        v.memory_used = v
            .memory_total
            .zip(available)
            .and_then(|(total, free)| total.checked_sub(free));
        ensure!(
            *v != ResourceMetrics::default() || sample.cpu.is_some(),
            "No resource metrics available"
        );
        Ok(sample)
    }

    /// Supply only the preceding sample from this same connection. The remote
    /// uptime clock excludes network jitter and rejects stale or reset samples.
    pub fn metrics(&self, previous: Option<&Self>) -> ResourceMetrics {
        let mut v = self.values;
        let Some(before) = previous else { return v };
        let elapsed = self.uptime.zip(before.uptime).map(|(a, b)| a - b);
        if elapsed.is_some_and(|s| s <= 0.) {
            return v;
        }
        v.cpu_percent = self.cpu.zip(before.cpu).and_then(|(now, old)| {
            // Guest ticks are already included in user and nice.
            let mut total = 0u64;
            let mut idle = 0;
            for (i, (new, prev)) in now.into_iter().zip(old).enumerate() {
                let delta = new.checked_sub(prev)?;
                total = total.checked_add(delta)?;
                if i == 3 || i == 4 {
                    idle += delta;
                }
            }
            (total > 0).then(|| (total - idle) as f64 / total as f64 * 100.)
        });
        if let Some(seconds) = elapsed
            && !self.interfaces.is_empty()
            && self.interfaces.len() == before.interfaces.len()
        {
            let rate = |index: usize| {
                let delta = self.interfaces.iter().try_fold(0u64, |sum, (key, new)| {
                    sum.checked_add(new[index].checked_sub(before.interfaces.get(key)?[index])?)
                })?;
                let speed = delta as f64 / seconds;
                speed.is_finite().then_some(speed)
            };
            v.rx_per_sec = rate(0);
            v.tx_per_sec = rate(1);
        }
        v
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(fields: &str) -> ResourceSample {
        ResourceSample::parse(format!("tf-linux\n{fields}\ntf-end\n").as_bytes()).unwrap()
    }

    #[test]
    fn snapshots_preserve_units_and_need_a_baseline_for_rates() {
        let first = sample("up 10.75\ncpu 10 0 5 20 2 0 0 0\nnet eth0 100 20\nnet eth1 1 10");
        let next = sample(
            "up 12.25\ncpu 13 0 6 30 8 0 0 0\nnet eth1 4 10\nnet eth0 400 80\n\
            MemTotal: 4000\nMemAvailable: 1200\nload 0.1 2 4.5\ndisk 200 55",
        );
        let v = next.metrics(None);
        assert_eq!(v.cpu_percent, None);
        assert_eq!(v.rx_per_sec, None);
        assert_eq!(v.tx_per_sec, None);
        assert_eq!(v.memory_total, Some(4000 * 1024));
        assert_eq!(v.memory_used, Some(2800 * 1024));
        assert_eq!(v.disk_total, Some(200 * 1024));
        assert_eq!(v.disk_used, Some(55 * 1024));
        assert_eq!(v.load, Some([0.1, 2., 4.5]));
        assert_eq!(v.uptime_secs, Some(12));
        let v = next.metrics(Some(&first));
        assert_eq!(v.cpu_percent, Some(20.));
        assert_eq!(v.rx_per_sec, Some(202.));
        assert_eq!(v.tx_per_sec, Some(40.));
    }

    #[test]
    fn resets_and_interface_changes_do_not_cause_spikes() {
        let first = sample("up 2\ncpu 20 0 0 20 0 0 0 0\nnet eth0 100 20");
        for fields in [
            "up 1\ncpu 25 0 0 20 0 0 0 0\nnet eth0 110 25",
            "up 2\ncpu 25 0 0 20 0 0 0 0\nnet eth0 110 25",
            "up 3\ncpu 10 0 0 30 0 0 0 0\nnet eth0 10 10",
            "up 4\ncpu 20 0 0 20 0 0 0 0\nnet eth1 200 50",
            "up 5\ncpu 18446744073709551615 30 0 20 0 0 0 0\nnet eth0 200 50\nnet tun0 1 2",
        ] {
            let v = sample(fields).metrics(Some(&first));
            assert_eq!(
                (v.cpu_percent, v.rx_per_sec, v.tx_per_sec),
                (None, None, None)
            );
        }
    }

    #[test]
    fn unsupported_truncated_and_partial_responses_are_distinct() {
        assert!(
            ResourceSample::parse(b"tf-unsupported\n")
                .unwrap_err()
                .is::<ResourceUnsupported>()
        );
        assert!(ResourceSample::parse(b"tf-linux\nup 12\n").is_err());
        assert!(ResourceSample::parse(b"tf-linux\ntf-end").is_err());
        let partial = sample(
            "up inf\nMemTotal: 2\nMemAvailable: 9\nload NaN 0 0\ndisk 18446744073709551615 1",
        );
        assert_eq!(
            partial.metrics(None),
            ResourceMetrics {
                memory_total: Some(2048),
                ..Default::default()
            }
        );
    }
}
