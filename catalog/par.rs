//! Work split over all cores. Whoever asks for work takes part in it, so that work may ask for more.
use std::hint::spin_loop;
use std::sync::atomic::{AtomicUsize, Ordering::*};
use std::sync::{Arc, Condvar, LazyLock, Mutex, Once};
use std::thread::{self, Thread};

struct Job { work: *const (dyn Fn(usize) + Sync), count: usize, next: AtomicUsize, left: AtomicUsize, asker: Thread }
// The asker waits until nothing is left, and past the count nobody touches the work.
unsafe impl Send for Job {}
unsafe impl Sync for Job {}

static JOBS: Mutex<Vec<Arc<Job>>> = Mutex::new(Vec::new());
static NEWS: Condvar = Condvar::new();
/// How much work was ever asked for.
static ASKED: AtomicUsize = AtomicUsize::new(0);

/// Waits a few microseconds for something, which is cheaper than to sleep and be woken.
fn soon(there: impl Fn() -> bool) -> bool { (0..400).any(|_| there() || { (0..8).for_each(|_| spin_loop()); false }) }

impl Job {
    fn help(&self) {
        loop {
            let i = self.next.fetch_add(1, Relaxed);
            if i >= self.count { return }
            unsafe { (*self.work)(i) }
            if self.left.fetch_sub(1, AcqRel) == 1 { self.asker.unpark() }
        }
    }
}

/// How many threads take part. Asking the system costs as much as a small share of work, so it is asked once.
pub fn width() -> usize {
    static WIDTH: LazyLock<usize> = LazyLock::new(|| thread::available_parallelism().map_or(1, |n| n.get()));
    *WIDTH
}

fn serve() {
    loop {
        let mut jobs = JOBS.lock().unwrap();
        let job = loop {
            // The latest work holds up older work.
            if let Some(j) = jobs.iter().rev().find(|j| j.next.load(Relaxed) < j.count) { break j.clone() }
            let asked = ASKED.load(Relaxed);
            drop(jobs);
            soon(|| ASKED.load(Relaxed) != asked);
            jobs = JOBS.lock().unwrap();
            if ASKED.load(Relaxed) == asked { jobs = NEWS.wait(jobs).unwrap() }
        };
        drop(jobs);
        job.help();
    }
}

/// Calls `work` with every number below `count`, in any order.
pub fn each(count: usize, work: impl Fn(usize) + Sync) {
    static START: Once = Once::new();
    if count < 2 { return (0..count).for_each(work) }
    START.call_once(|| for _ in 1..width() { thread::spawn(serve); });
    let work: &(dyn Fn(usize) + Sync) = &work;
    let work: *const (dyn Fn(usize) + Sync) = unsafe { std::mem::transmute(work) };
    let job = Arc::new(Job { work, count, next: AtomicUsize::new(0), left: AtomicUsize::new(count), asker: thread::current() });
    let mut jobs = JOBS.lock().unwrap();
    jobs.push(job.clone());
    ASKED.fetch_add(1, Relaxed);
    drop(jobs);
    if count > width() { NEWS.notify_all() } else { for _ in 1..count { NEWS.notify_one() } }
    job.help();
    JOBS.lock().unwrap().retain(|j| !Arc::ptr_eq(j, &job));
    let done = || job.left.load(Acquire) == 0;
    if !soon(done) { while !done() { thread::park() } }
}

/// Memory of which every share of the work touches a part of its own.
struct Slots<T>(*mut T);
unsafe impl<T: Send> Sync for Slots<T> {}
impl<T> Slots<T> { unsafe fn at(&self, i: usize) -> *mut T { unsafe { self.0.add(i) } } }

/// What `make` gives for every number below `count`, in order.
pub fn map<T: Send>(count: usize, make: impl Fn(usize) -> T + Sync) -> Vec<T> {
    let mut out: Vec<T> = Vec::with_capacity(count);
    let slots = Slots(out.as_mut_ptr());
    each(count, |i| unsafe { slots.at(i).write(make(i)) });
    unsafe { out.set_len(count) }
    out
}

/// The same for each of some things.
pub fn map_of<S: Sync, T: Send>(all: &[S], make: impl Fn(&S) -> T + Sync) -> Vec<T> { map(all.len(), |i| make(&all[i])) }

/// Calls `work` with the number and the content of every piece of `size` items. The last piece may be shorter.
pub fn chunks<T: Send>(all: &mut [T], size: usize, work: impl Fn(usize, &mut [T]) + Sync) {
    let (len, slots) = (all.len(), Slots(all.as_mut_ptr()));
    each(len.div_ceil(size), |i| work(i, unsafe { std::slice::from_raw_parts_mut(slots.at(i * size), size.min(len - i * size)) }));
}

/// Both at once.
pub fn join<A: Send, B: Send>(a: impl FnOnce() -> A + Send, b: impl FnOnce() -> B + Send) -> (A, B) {
    let (a, b) = (Mutex::new((Some(a), None)), Mutex::new((Some(b), None)));
    each(2, |i| if i == 0 { let mut a = a.lock().unwrap(); a.1 = a.0.take().map(|f| f()) } else { let mut b = b.lock().unwrap(); b.1 = b.0.take().map(|f| f()) });
    (a.into_inner().unwrap().1.unwrap(), b.into_inner().unwrap().1.unwrap())
}

/// The length of one of sixteen bands of whole rows. A band is part of the result where a filter restarts its sums, so
/// this does not follow the number of cores.
pub fn band(len: usize, width: usize) -> usize { (len / width).div_ceil(16).max(1) * width }
