//! Task Manager: every tab with a page loaded, with what its page's
//! process holds and the CPU it used since the last look, the heaviest
//! first (Mac `Fork/TaskManager.swift`, copper-browser/Copper#227).
//!
//! Sleep puts the chosen tabs to sleep by the idle sweep's rules (a tab on
//! screen, playing sound or holding something typed says why it stays
//! awake, [`crate::shell::put_to_sleep`]); End Process stops the page's
//! process, and the tab shows that its page went away. Tabs that share a
//! process show the process's numbers on each of their rows. The window
//! looks again every [`EVERY`] while it is open, never after.

use crate::Platform;
use crate::shell::Shell;
use copper_core::browser::TabId;
use std::collections::HashMap;
use std::time::{Duration, Instant};

/// How often an open Task Manager looks again.
pub const EVERY: Duration = Duration::from_secs(2);

/// One loaded tab.
#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    pub id: TabId,
    pub title: String,
    pub host: String,
    /// Its page's process, as the OS numbers it.
    pub process: u32,
    pub bytes: u64,
    /// Percent of one core since the last look; `None` on the first.
    pub cpu: Option<f64>,
    /// Tabs in the same process.
    pub sharing: usize,
}

/// The CPU each process had used at the last look.
#[derive(Debug, Default)]
pub struct Sampler {
    last: HashMap<u32, (f64, Instant)>,
}

impl Sampler {
    /// Percent of one core each process used since the last look (none the
    /// first time one is seen). `used` is its CPU seconds so far (kernel
    /// and user), `None` when it can't be read.
    pub fn sample(
        &mut self,
        processes: impl IntoIterator<Item = u32>,
        used: impl Fn(u32) -> Option<f64>,
        now: Instant,
    ) -> HashMap<u32, f64> {
        let mut cpu = HashMap::new();
        let mut next = HashMap::new();
        for p in processes {
            let Some(u) = used(p) else { continue };
            if let Some((before, at)) = self.last.get(&p) {
                let secs = now.duration_since(*at).as_secs_f64().max(0.001);
                cpu.insert(p, ((u - before) / secs * 100.0).max(0.0));
            }
            next.insert(p, (u, now));
        }
        self.last = next;
        cpu
    }

    /// The window closed: the next first look has no CPU yet.
    pub fn forget(&mut self) {
        self.last.clear();
    }
}

/// The rows for these weighed pages, heaviest first (ties by title).
pub fn rows(
    weighed: Vec<(TabId, String, String, copper_engine::Weight)>,
    cpu: &HashMap<u32, f64>,
) -> Vec<Row> {
    let mut sharing: HashMap<u32, usize> = HashMap::new();
    for (_, _, _, w) in &weighed {
        *sharing.entry(w.process).or_default() += 1;
    }
    let mut out: Vec<Row> = weighed
        .into_iter()
        .map(|(id, title, host, w)| Row {
            id,
            title,
            host,
            process: w.process,
            bytes: w.bytes,
            cpu: cpu.get(&w.process).copied(),
            sharing: sharing.get(&w.process).copied().unwrap_or(1),
        })
        .collect();
    out.sort_by(|a, b| b.bytes.cmp(&a.bytes).then_with(|| a.title.cmp(&b.title)));
    out
}

/// The pages' total, each process once: `3 pages loaded, 1.2 GB · 4 asleep`.
pub fn summary(rows: &[Row], asleep: usize) -> String {
    let mut seen = std::collections::HashSet::new();
    let total: u64 = rows
        .iter()
        .filter(|r| seen.insert(r.process))
        .map(|r| r.bytes)
        .sum();
    let pages = if rows.len() == 1 {
        "1 page".to_string()
    } else {
        format!("{} pages", rows.len())
    };
    let mut out = format!("{pages} loaded, {}", size(total));
    if asleep > 0 {
        out.push_str(&format!(" · {asleep} asleep"));
    }
    out
}

/// `512 MB`, `1.5 GB`.
pub fn size(bytes: u64) -> String {
    if bytes >= 1 << 30 {
        format!("{:.1} GB", bytes as f64 / (1u64 << 30) as f64)
    } else {
        format!("{} MB", bytes >> 20)
    }
}

/// `12%`, `0.4%`, or `–` before the second look.
pub fn cpu_text(cpu: Option<f64>) -> String {
    match cpu {
        Some(c) if c < 10.0 => format!("{c:.1}%"),
        Some(c) => format!("{c:.0}%"),
        None => "–".to_string(),
    }
}

/// What Sleep came to for one tab (`TaskManager.sleep`).
pub fn slept_words(title: &str, outcome: Result<(), &str>) -> String {
    match outcome {
        Ok(()) => format!("{title}: asleep"),
        Err(why) => format!("{title} stays awake: {why}"),
    }
}

/// What End Process came to.
pub fn ended_words(processes: &[u32]) -> String {
    match processes {
        [one] => format!("Ended process {one}"),
        many => format!("Ended {} processes", many.len()),
    }
}

/// Weigh every loaded page now (awake tabs with a page), with each tab's
/// title and host; and how many tabs are asleep.
pub async fn weigh<P: Platform>(
    shell: &Shell<P>,
) -> (Vec<(TabId, String, String, copper_engine::Weight)>, usize) {
    use copper_engine::PageView;
    let (asleep, pages): (usize, Vec<_>) = {
        let b = shell.browser();
        let asleep = b.all_tabs().filter(|t| t.sleeping).count();
        let pages = shell
            .pages_map()
            .borrow()
            .iter()
            .filter(|(id, _)| b.tab(id).is_some_and(|t| !t.sleeping))
            .map(|(id, slot)| (id.clone(), slot.page.weight()))
            .collect();
        (asleep, pages)
    };
    let mut out = Vec::new();
    for (id, weight) in pages {
        let Some(w) = weight.await else { continue };
        let Some((title, url)) = shell.browser().tab(&id).map(|t| (t.label(), t.url.clone()))
        else {
            continue;
        };
        let host = url::Url::parse(&url)
            .ok()
            .and_then(|u| u.host_str().map(str::to_string))
            .unwrap_or_default();
        out.push((id, title, host, w));
    }
    (out, asleep)
}

#[cfg(test)]
mod tests {
    use super::*;
    use copper_engine::Weight;

    fn w(process: u32, mb: u64) -> Weight {
        Weight {
            process,
            bytes: mb << 20,
        }
    }

    #[test]
    fn heaviest_first_and_a_shared_process_counts_once() {
        let (a, b, c) = (TabId::new(), TabId::new(), TabId::new());
        let rows = rows(
            vec![
                (a.clone(), "Alpha".into(), "a.test".into(), w(10, 300)),
                (b.clone(), "Beta".into(), "b.test".into(), w(20, 900)),
                (c.clone(), "Gamma".into(), "c.test".into(), w(10, 300)),
            ],
            &HashMap::from([(10, 12.5)]),
        );
        assert_eq!(
            rows.iter().map(|r| r.title.as_str()).collect::<Vec<_>>(),
            ["Beta", "Alpha", "Gamma"]
        );
        assert_eq!(rows[1].sharing, 2);
        assert_eq!(rows[0].sharing, 1);
        assert_eq!(rows[1].cpu, Some(12.5));
        assert_eq!(rows[0].cpu, None);
        assert_eq!(summary(&rows, 0), "3 pages loaded, 1.2 GB");
        assert_eq!(summary(&rows[..1], 4), "1 page loaded, 900 MB · 4 asleep");
        assert_eq!(size(512 << 20), "512 MB");
        assert_eq!(cpu_text(None), "–");
        assert_eq!(cpu_text(Some(0.42)), "0.4%");
        assert_eq!(cpu_text(Some(37.6)), "38%");
        assert_eq!(slept_words("Mail", Ok(())), "Mail: asleep");
        assert_eq!(
            slept_words("Mail", Err("on screen")),
            "Mail stays awake: on screen"
        );
        assert_eq!(ended_words(&[42]), "Ended process 42");
        assert_eq!(ended_words(&[1, 2]), "Ended 2 processes");
    }

    #[test]
    fn cpu_is_the_share_of_a_core_since_the_last_look() {
        let mut s = Sampler::default();
        let t0 = Instant::now();
        let first = s.sample([1, 2], |p| Some(f64::from(p)), t0);
        assert!(first.is_empty(), "nothing to compare with yet");
        let t1 = t0 + Duration::from_secs(2);
        let used = |p: u32| match p {
            1 => Some(2.0),
            2 => Some(1.0),
            _ => None,
        };
        let next = s.sample([1, 2, 3], used, t1);
        assert!(
            (next[&1] - 50.0).abs() < 1e-6,
            "one more second in two: half a core"
        );
        assert_eq!(next[&2], 0.0, "never below zero");
        assert!(!next.contains_key(&3));
        s.forget();
        assert!(s.sample([1], used, t1).is_empty());
    }
}
