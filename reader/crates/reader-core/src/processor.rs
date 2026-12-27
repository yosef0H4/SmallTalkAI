//! How many threads a model gets on the processor.

/// The cores worth giving a model an even share of its work: a slow core holds up the rest.
/// A core is fast with at least half the strongest core's rating by the kernel, which rates
/// them on phones. Unrated cores all count.
pub fn fast_cores() -> usize {
    let all = std::thread::available_parallelism().map_or(4, |count| count.get());
    #[cfg(any(target_os = "linux", target_os = "android"))]
    if let Some(ratings) = ratings(all) {
        return count_fast(&ratings);
    }
    all
}

#[cfg(any(target_os = "linux", target_os = "android"))]
fn ratings(cores: usize) -> Option<Vec<u32>> {
    (0..cores)
        .map(|core| {
            let path = format!("/sys/devices/system/cpu/cpu{core}/cpu_capacity");
            std::fs::read_to_string(path).ok()?.trim().parse().ok()
        })
        .collect()
}

/// Keeps this thread, and those it starts from now on, on the fast cores. Without ratings, or
/// when Android refuses, it stays as it is.
#[cfg(target_os = "android")]
pub fn stay_on_fast_cores() {
    let all = std::thread::available_parallelism().map_or(4, |count| count.get());
    let Some(ratings) = ratings(all.min(64)) else {
        return;
    };
    let strongest = ratings.iter().copied().max().unwrap_or(0);
    let fast = ratings.iter().enumerate();
    stay_on(
        fast.filter(|(_, &rating)| rating * 2 >= strongest)
            .map(|(core, _)| core),
    );
}

/// Keeps this thread, and those it starts from now on, on a few of the fastest cores that share
/// their hardware with no other. The last ones, as systems like the first for everything else.
#[cfg(target_os = "linux")]
pub fn stay_on_cores(count: usize) {
    let all = std::thread::available_parallelism().map_or(4, |count| count.get());
    let read = |core: usize, what: &str| {
        std::fs::read_to_string(format!("/sys/devices/system/cpu/cpu{core}/{what}")).ok()
    };
    let cores = (0..all.min(64)).map(|core| {
        let speed = read(core, "cpu_capacity").or_else(|| read(core, "cpufreq/cpuinfo_max_freq"));
        let speed = speed.and_then(|speed| speed.trim().parse().ok());
        let hardware = read(core, "topology/thread_siblings_list");
        (speed.unwrap_or(0), hardware.unwrap_or(core.to_string()))
    });
    stay_on(fastest(cores.collect(), count).into_iter());
}

/// The numbers of the cores to use, from the speed of each and the hardware it runs on.
#[cfg(any(target_os = "linux", test))]
fn fastest(cores: Vec<(u32, String)>, count: usize) -> Vec<usize> {
    let mut order: Vec<usize> = (0..cores.len()).rev().collect();
    order.sort_by_key(|&core| std::cmp::Reverse(cores[core].0));
    let mut used = std::collections::HashSet::new();
    order.retain(|&core| used.insert(&cores[core].1));
    order.truncate(count);
    order
}

#[cfg(any(target_os = "linux", target_os = "android"))]
fn stay_on(cores: impl Iterator<Item = usize>) {
    extern "C" {
        fn sched_setaffinity(thread: i32, size: usize, mask: *const u64) -> i32;
    }
    let mask = cores.fold(0_u64, |mask, core| mask | 1 << core);
    // SAFETY: the mask is as long as it says, and 0 means the calling thread.
    unsafe { sched_setaffinity(0, 8, &mask) };
}

/// Cores that do not share their hardware with another one. `None` when the kernel does not say.
#[cfg(target_os = "linux")]
pub fn physical_cores() -> Option<usize> {
    let all = std::thread::available_parallelism().ok()?.get();
    let siblings: std::collections::HashSet<String> = (0..all)
        .map(|core| {
            let path = format!("/sys/devices/system/cpu/cpu{core}/topology/thread_siblings_list");
            std::fs::read_to_string(path).ok()
        })
        .collect::<Option<_>>()?;
    Some(siblings.len())
}

#[cfg(any(target_os = "linux", target_os = "android", test))]
fn count_fast(ratings: &[u32]) -> usize {
    let strongest = ratings.iter().copied().max().unwrap_or(0);
    let fast = ratings.iter().filter(|&&rating| rating * 2 >= strongest);
    fast.count().max(1)
}

#[cfg(test)]
mod tests {
    #[test]
    fn slow_cores_do_not_count() {
        // Two strong and six efficient cores, then a processor with only strong ones.
        assert_eq!(
            super::count_fast(&[325, 325, 325, 325, 325, 325, 1024, 1024]),
            2
        );
        assert_eq!(super::count_fast(&[800, 800, 800, 1024]), 4);
        assert_eq!(super::count_fast(&[0, 0]), 2);
        assert!(super::fast_cores() >= 1);
    }

    #[test]
    fn a_small_model_gets_fast_cores_with_hardware_of_their_own() {
        // Two strong cores that each count twice, and two efficient ones.
        let cores = [
            (9, "0-1"),
            (9, "0-1"),
            (9, "2-3"),
            (9, "2-3"),
            (5, "4"),
            (5, "5"),
        ];
        let cores = || cores.map(|(speed, on)| (speed, on.to_owned())).to_vec();
        assert_eq!(super::fastest(cores(), 2), [3, 1]);
        assert_eq!(super::fastest(cores(), 3), [3, 1, 5]);
        assert_eq!(super::fastest(cores(), 9).len(), 4);
    }
}
