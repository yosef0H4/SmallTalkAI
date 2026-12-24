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
    extern "C" {
        fn sched_setaffinity(thread: i32, size: usize, mask: *const u64) -> i32;
    }
    let all = std::thread::available_parallelism().map_or(4, |count| count.get());
    let Some(ratings) = ratings(all.min(64)) else {
        return;
    };
    let strongest = ratings.iter().copied().max().unwrap_or(0);
    let mask = ratings
        .iter()
        .enumerate()
        .filter(|(_, &rating)| rating * 2 >= strongest)
        .fold(0_u64, |mask, (core, _)| mask | 1 << core);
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
}
