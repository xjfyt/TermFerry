//! Read-only Linux samples. The remote shell ranks processes locally and never
//! requests arguments, owners, environment variables or working directories.
use std::{collections::BTreeMap, fmt, time::Duration};

use anyhow::{Result, ensure};

use crate::Session;

// Both commands are fixed at build time. Isolate optional GPU reads from the
// basic sample and bound the external NVIDIA command on the server as well.
const COMMAND: &str = include_str!("resources.sh");
const GPU: &str = r#"sh -c 'export LC_ALL=C
for card in /sys/class/drm/card[0-9]*; do
    case "$card" in *-*) continue;; esac
    if [ -r "$card/device/gpu_busy_percent" ] && read -r busy < "$card/device/gpu_busy_percent"; then
        printf "%s\n" "$busy"
    fi
done
if command -v nvidia-smi >/dev/null && command -v timeout >/dev/null; then
    timeout -k 1 1 nvidia-smi --query-gpu=utilization.gpu --format=csv,noheader,nounits
fi'"#;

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
    /// Logical CPUs visible in /proc/stat.
    pub cpu_cores: Option<u32>,
    /// Mean utilization of GPUs reporting a valid 0..=100 value.
    pub gpu_percent: Option<f64>,
    /// Whole-device I/O across known disk families, independent of mount point.
    pub disk_read_per_sec: Option<f64>,
    pub disk_write_per_sec: Option<f64>,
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

#[derive(Clone, Debug, PartialEq)]
pub struct ProcessUsage {
    pub pid: u32,
    /// Sanitized short comm, never a command line.
    pub name: String,
    /// procps %CPU is the lifetime average. One fully utilized core is 100%.
    pub cpu_percent: f64,
    /// Resident set size.
    pub memory_bytes: u64,
}

type DeviceCounters = BTreeMap<String, [u64; 2]>;

#[derive(Clone, Default)]
pub struct ResourceSample {
    values: ResourceMetrics,
    uptime: Option<f64>,
    cpu: Option<[u64; 8]>,
    interfaces: DeviceCounters,
    disks: DeviceCounters,
    top_cpu: Vec<ProcessUsage>,
    top_memory: Vec<ProcessUsage>,
    gpu_ready: bool,
    gpu_count: u32,
}

impl fmt::Debug for ResourceSample {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ResourceSample")
            .field("values", &self.values)
            .finish_non_exhaustive()
    }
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
        let mut sample = ResourceSample::parse(&output)?;
        if sample.gpu_ready
            && let Ok(output) = self
                .probe_output(GPU, 1024, Duration::from_millis(1500))
                .await
            && let Ok(text) = std::str::from_utf8(&output)
        {
            for value in text.lines() {
                sample.add_gpu(value.trim());
            }
        }
        Ok(sample)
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

// Diskstats sectors are always 512 bytes. For both disk and network, do not
// compare totals across hotplug events or clamp counter resets to zero.
fn rates(
    now: &DeviceCounters,
    before: &DeviceCounters,
    elapsed: f64,
    scale: f64,
) -> (Option<f64>, Option<f64>) {
    if now.is_empty() || now.len() != before.len() {
        return (None, None);
    }
    let rate = |index: usize| {
        let delta = now.iter().try_fold(0u64, |sum, (key, new)| {
            sum.checked_add(new[index].checked_sub(before.get(key)?[index])?)
        })?;
        let speed = delta as f64 * scale / elapsed;
        speed.is_finite().then_some(speed)
    };
    (rate(0), rate(1))
}

impl ResourceSample {
    pub fn top_cpu(&self) -> &[ProcessUsage] {
        &self.top_cpu
    }

    pub fn top_memory(&self) -> &[ProcessUsage] {
        &self.top_memory
    }

    fn add_gpu(&mut self, value: &str) {
        if let Some(usage) = number(value).filter(|n| *n <= 100.) {
            self.gpu_count += 1;
            let avg = self.values.gpu_percent.get_or_insert(0.);
            *avg += (usage - *avg) / f64::from(self.gpu_count);
        }
    }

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
        let mut available = None;
        for line in lines {
            let v = &mut sample.values;
            let parts: Vec<_> = line.split_ascii_whitespace().collect();
            match parts.as_slice() {
                ["up", value] => {
                    sample.uptime = number(value).filter(|s| *s < u64::MAX as f64);
                    v.uptime_secs = sample.uptime.map(|s| s as u64);
                }
                ["cpu", ticks @ ..] => sample.cpu = counters(ticks),
                ["cores", count] => v.cpu_cores = count.parse().ok().filter(|n| *n > 0),
                ["gpu-ready"] => sample.gpu_ready = true,
                ["pcpu" | "rss", pid, cpu, rss, name] => {
                    let list = if parts[0] == "pcpu" {
                        &mut sample.top_cpu
                    } else {
                        &mut sample.top_memory
                    };
                    if list.len() < 5
                        && name.len() <= 15
                        && name
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b"_.+@:-".contains(&b))
                        && let Ok(pid) = pid.parse::<u32>()
                        && pid > 0
                        && let Some(cpu_percent) = number(cpu)
                        && let Some(memory_bytes) = bytes(rss)
                    {
                        list.push(ProcessUsage {
                            pid,
                            name: (*name).to_owned(),
                            cpu_percent,
                            memory_bytes,
                        });
                    }
                }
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
                ["net" | "io", name, data @ ..] => {
                    let Some(pair) = counters(data) else { continue };
                    let devices = if parts[0] == "net" {
                        &mut sample.interfaces
                    } else {
                        &mut sample.disks
                    };
                    devices.insert((*name).to_owned(), pair);
                }
                _ => {}
            }
        }
        let v = &mut sample.values;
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
        if let Some(seconds) = elapsed {
            (v.rx_per_sec, v.tx_per_sec) = rates(&self.interfaces, &before.interfaces, seconds, 1.);
            (v.disk_read_per_sec, v.disk_write_per_sec) =
                rates(&self.disks, &before.disks, seconds, 512.);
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

    #[test]
    fn disk_rates_use_sectors_and_ignore_device_replacements() {
        let first = sample("up 20\nio 8:0 200 20\nio 8:16 1 1");
        let next = sample("up 20.5\ncores 8\nio 8:16 2 3\nio 8:0 203 20");
        assert_eq!(next.metrics(None).disk_read_per_sec, None);
        let v = next.metrics(Some(&first));
        assert_eq!(v.cpu_cores, Some(8));
        assert_eq!(v.disk_read_per_sec, Some(4096.));
        assert_eq!(v.disk_write_per_sec, Some(2048.));
        let replaced = sample("up 21\nio 8:0 300 30\nio 8:32 10 10");
        assert_eq!(replaced.metrics(Some(&first)).disk_read_per_sec, None);
    }

    #[test]
    fn gpu_failure_does_not_hide_base_sample() {
        let mut s = sample("up 19\ngpu-ready");
        assert!(s.gpu_ready);
        for invalid in ["N/A", "NaN", "101", "-3"] {
            s.add_gpu(invalid);
        }
        assert_eq!(s.metrics(None).uptime_secs, Some(19));
        assert_eq!(s.metrics(None).gpu_percent, None);
        s.add_gpu("70");
        s.add_gpu("0");
        assert_eq!(s.metrics(None).gpu_percent, Some(35.));
    }

    #[test]
    fn process_lists_are_bounded_and_exclude_args_and_controls() {
        let data = "up 40\npcpu 12 152.6 81 worker+\nrss 42 0.0 512 cache\n\
            rss 3 0.0 100 cmd args\nrss 2 0.0 200 \x1b[31mcmd\nrss 1 inf 5 run\n";
        let s = sample(&format!("{data}{}", "pcpu 5 0 7 run\n".repeat(10)));
        assert_eq!(s.top_cpu().len(), 5);
        assert_eq!(s.top_cpu()[0].cpu_percent, 152.6);
        assert_eq!(s.top_cpu()[0].name, "worker+");
        assert_eq!(s.top_memory().len(), 1);
        assert_eq!(s.top_memory()[0].pid, 42);
        assert_eq!(s.top_memory()[0].memory_bytes, 512 * 1024);
        assert!(!format!("{s:?}").contains("worker+"));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn linux_probe_ranks_synthetic_processes_before_transmission() {
        // Exercise the actual shell/awk quoting, without looking at real processes.
        let command = COMMAND.replace(
            "ps -eo pid=,pcpu=,rss=,comm=",
            r#"printf "1 4.0 40 a\n2 7.2 21 b\n3 0.0 77 c\n4 5.0 88 d\n5 1.1 99 e\n6 2.0 1 f\n""#,
        );
        assert_ne!(command, COMMAND);
        let output = std::process::Command::new("sh")
            .args(["-c", &command])
            .output()
            .unwrap();
        assert!(output.status.success());
        let s = ResourceSample::parse(&output.stdout).unwrap();
        let pids = |rows: &[ProcessUsage]| rows.iter().map(|p| p.pid).collect::<Vec<_>>();
        assert_eq!(pids(s.top_cpu()), [2, 4, 1, 6, 5]);
        assert_eq!(pids(s.top_memory()), [5, 4, 3, 1, 2]);
    }
}
