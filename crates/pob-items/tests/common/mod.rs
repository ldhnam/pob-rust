//! Helpers shared by this crate's integration tests. Each file in `tests/` is its own crate,
//! so shared code lives in `tests/common/mod.rs` (a folder, so cargo doesn't run it as a test).

/// `items.iter().filter_map(f)` on one thread per CPU. Results keep the input order.
///
/// Threads take the next item from a shared counter, so a run of slow items (long texts with
/// many variants) doesn't leave one thread with most of the work.
pub fn par_filter_map<T: Sync, R: Send>(items: &[T], f: impl Fn(&T) -> Option<R> + Sync) -> Vec<R> {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get());
    let next = AtomicUsize::new(0);
    let (f, next) = (&f, &next);
    // `thread::scope` lets the threads borrow `items`, `f` and `next`, and joins them before
    // returning.
    let mut found: Vec<(usize, R)> = std::thread::scope(|scope| {
        let handles: Vec<_> = (0..threads)
            .map(|_| {
                scope.spawn(move || {
                    let mut out = Vec::new();
                    loop {
                        let i = next.fetch_add(1, Ordering::Relaxed);
                        let Some(item) = items.get(i) else { break out };
                        if let Some(r) = f(item) {
                            out.push((i, r));
                        }
                    }
                })
            })
            .collect();
        handles.into_iter().flat_map(|h| h.join().unwrap()).collect()
    });
    found.sort_by_key(|(i, _)| *i);
    found.into_iter().map(|(_, r)| r).collect()
}
