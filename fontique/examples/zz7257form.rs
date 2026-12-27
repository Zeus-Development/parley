//! SCRATCH (#7257, never on main): `zz7257form DIR`: the forms of the font scan by what they allocate, their time, and whether 40 file orders give one answer.
#![allow(warnings, clippy::all, clippy::pedantic, clippy::restriction)]
use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
struct Counting;
static LIVE: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);
static CALLS: AtomicUsize = AtomicUsize::new(0);
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        CALLS.fetch_add(1, Relaxed);
        let live = LIVE.fetch_add(l.size(), Relaxed) + l.size();
        PEAK.fetch_max(live, Relaxed);
        unsafe { System.alloc(l) }
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        LIVE.fetch_sub(l.size(), Relaxed);
        unsafe { System.dealloc(p, l) }
    }
}
#[global_allocator]
static A: Counting = Counting;
fn main() {
    let dir = std::env::args().nth(1).unwrap();
    let mut paths: Vec<_> = std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().path()).collect();
    paths.sort();
    let mut seed = 7257u64;
    let mut shuffle = |v: &mut Vec<std::path::PathBuf>| for i in (1..v.len()).rev() { seed ^= seed << 13; seed ^= seed >> 7; seed ^= seed << 17; v.swap(i, (seed % (i as u64 + 1)) as usize); };
    let forms = [("main", 0u8), ("faces sorted (as written)", 1), ("sorted in each family", 3), ("faces sorted, names in one text", 4)];
    let mut order = paths.clone();
    shuffle(&mut order);
    let truth = fontique::zz_answers(&paths, 1);
    for (name, mode) in forms {
        fontique::zz_scan(&order, mode);
        let (live, calls) = (LIVE.load(Relaxed), CALLS.load(Relaxed));
        PEAK.store(live, Relaxed);
        fontique::zz_scan(&order, mode);
        let (peak, calls) = (PEAK.load(Relaxed) - live, CALLS.load(Relaxed) - calls);
        let mut ms = vec![];
        for _ in 0..25 { let at = std::time::Instant::now(); fontique::zz_scan(&order, mode); ms.push(at.elapsed().as_nanos() as f64 / 1e6); }
        ms.sort_by(f64::total_cmp);
        let (mut same, mut names, mut shown) = (0, std::collections::BTreeSet::new(), vec![]);
        for _ in 0..40 {
            shuffle(&mut order);
            let got = fontique::zz_answers(&order, mode);
            if got == truth { same += 1 }
            for k in truth.keys().chain(got.keys()) { if truth.get(k) != got.get(k) { if names.insert(k.clone()) && shown.len() < 6 { shown.push((k.clone(), truth.get(k).map(|v| (v.0.clone(), v.1.len())), got.get(k).map(|v| (v.0.clone(), v.1.len())))) } } }
        }
        println!("{} files | {name:<32} peak {:.0} KiB, {calls} allocations, {:.2} ms | {same} of 40 orders give the sorted answer, names that differ {} {shown:?}", paths.len(), peak as f64 / 1024.0, ms[12], names.len());
    }
}
