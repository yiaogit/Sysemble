//! A heap for a static program that works with several threads.
//!
//! musl has one heap for all threads of a program, behind one lock, and that
//! is slow with many small things. Here every thread keeps some of each size
//! for itself, and gives a part of them to all when it has too many. What is
//! larger than [`LARGEST`] goes to the heap of the system.
//!
//! A program that has this does as before until it says that it has work for
//! several threads: see [`Heap::has_many_threads`].
//!
//! What a thread still has for itself when it ends is not used again: less than
//! two batches of each size, and the rest of one [`CHUNK`].

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::{Cell, UnsafeCell};
use std::ptr::null_mut;
use std::sync::atomic::{AtomicBool, Ordering};

/// The largest thing that is kept here.
const LARGEST: usize = 32 << 10;
/// As much of one size goes from hand to hand at once, or eight of them.
const BATCH: usize = 16 << 10;
/// As much is asked of the system at once.
const CHUNK: usize = 256 << 10;
/// Everything that is kept here lies at a multiple of this.
const LIES_AT: usize = 16;
/// Sixteen in steps of 16 bytes, then four for each time it doubles.
const SIZES: usize = 16 + 4 * 7;

pub struct Heap {
    is_shared_out: AtomicBool,
    for_all: [ForAll; SIZES],
}

impl Heap {
    /// All goes to the heap of the system, but as large as it would be here.
    #[allow(clippy::new_without_default)]
    pub const fn new() -> Heap {
        Heap {
            is_shared_out: AtomicBool::new(false),
            for_all: [const {
                ForAll {
                    is_taken: AtomicBool::new(false),
                    first: UnsafeCell::new(null_mut()),
                }
            }; SIZES],
        }
    }

    /// From now on every thread has some for itself. There is no way back.
    pub fn has_many_threads(&self) {
        self.is_shared_out.store(true, Ordering::Relaxed);
    }

    fn is_shared_out(&self) -> bool {
        self.is_shared_out.load(Ordering::Relaxed)
    }
}

/// Something that is free. The smallest size has room for this.
struct Free {
    next: *mut Free,
    /// Of the first in a batch that is there for all: the next batch.
    batch: *mut Free,
}

/// The free things of one size that a thread has.
struct Own {
    first: Cell<*mut Free>,
    many: Cell<usize>,
}

struct Thread {
    own: [Own; SIZES],
    /// What is left of the last chunk.
    from: Cell<*mut u8>,
    left: Cell<usize>,
}

thread_local! {
    // It is made without asking for memory, and there is nothing to do when the
    // thread ends: so it is there from the first moment to the last.
    static THREAD: Thread = const {
        Thread {
            own: [const {
                Own {
                    first: Cell::new(null_mut()),
                    many: Cell::new(0),
                }
            }; SIZES],
            from: Cell::new(null_mut()),
            left: Cell::new(0),
        }
    };
}

/// The batches of one size that are there for all.
struct ForAll {
    is_taken: AtomicBool,
    first: UnsafeCell<*mut Free>,
}

// SAFETY: `first` is only touched in `with`, by the one thread that turned
// `is_taken` on and has not turned it off yet.
unsafe impl Sync for ForAll {}

impl ForAll {
    fn with<T>(&self, what: impl FnOnce(&mut *mut Free) -> T) -> T {
        let take = || {
            let (free, taken) = (false, true);
            let took = &self.is_taken;
            took.compare_exchange_weak(free, taken, Ordering::Acquire, Ordering::Relaxed)
        };
        let mut tried = 0;
        while take().is_err() {
            tried += 1;
            // Whoever has it may be waiting for this very processor.
            match tried % 64 {
                0 => std::thread::yield_now(),
                _ => std::hint::spin_loop(),
            }
        }
        // SAFETY: nobody else is between these two lines, see above, and none
        // of the two that are called here calls this again.
        let came = what(unsafe { &mut *self.first.get() });
        self.is_taken.store(false, Ordering::Release);
        came
    }
}

/// Which size this has here, and how large that is; `None`: it is too large, or
/// has to lie in another way.
fn size_of(layout: &Layout) -> Option<(usize, usize)> {
    let size = layout.size().max(1);
    if size > LARGEST || layout.align() > LIES_AT {
        return None;
    }
    if size <= 256 {
        let index = (size - 1) / 16;
        return Some((index, (index + 1) * 16));
    }
    // 257 to 512 is the first time it doubles, in four steps of 64.
    let doubled = (size - 1).ilog2() as usize - 8;
    let (from, step) = (256 << doubled, 64 << doubled);
    let steps = (size - 1 - from) / step;
    Some((16 + 4 * doubled + steps, from + (steps + 1) * step))
}

/// How something of a size that is kept here is asked for at the system: as
/// large as it is here, so that it can be kept here once it is free.
fn as_large_as_here(size: usize) -> Layout {
    // SAFETY: 16 is a power of two, and no size here is larger than `LARGEST`.
    unsafe { Layout::from_size_align_unchecked(size, LIES_AT) }
}

fn batch_of(size: usize) -> usize {
    (BATCH / size).max(8)
}

impl Thread {
    /// Something of this size, or null when the system has nothing left.
    fn take(&self, for_all: &ForAll, index: usize, size: usize) -> *mut u8 {
        let own = &self.own[index];
        let mut first = own.first.get();
        if first.is_null() {
            first = for_all.with(|all| {
                let batch = *all;
                if !batch.is_null() {
                    // SAFETY: what is in this list is free and was written by
                    // `give`, as the first of a batch.
                    *all = unsafe { (*batch).batch };
                }
                batch
            });
            if first.is_null() {
                return self.unused(size);
            }
            own.many.set(batch_of(size));
        }
        // SAFETY: what is in this list is free, so nobody else touches it, and
        // `give` wrote its `next`.
        own.first.set(unsafe { (*first).next });
        own.many.set(own.many.get() - 1);
        first.cast()
    }

    /// Something of this size that was never used.
    fn unused(&self, size: usize) -> *mut u8 {
        if self.left.get() < size {
            // SAFETY: its size is not zero.
            let chunk = unsafe { System.alloc(as_large_as_here(CHUNK)) };
            if chunk.is_null() {
                return chunk;
            }
            self.from.set(chunk);
            self.left.set(CHUNK);
        }
        let new = self.from.get();
        // SAFETY: as many bytes are left in the chunk, so this is still in it or
        // right behind its end. All sizes are multiples of 16, so what comes
        // next lies as it has to.
        self.from.set(unsafe { new.add(size) });
        self.left.set(self.left.get() - size);
        new
    }

    /// Keep this, which has room for `size` bytes, lies at a multiple of 16 and
    /// is nobody's any more.
    fn give(&self, for_all: &ForAll, there: *mut u8, index: usize, size: usize) {
        let own = &self.own[index];
        let free: *mut Free = there.cast();
        // SAFETY: it is free and has room for 16 bytes at least, which is what
        // a `Free` has, and that may lie at every multiple of 8.
        unsafe { (*free).next = own.first.get() };
        own.first.set(free);
        own.many.set(own.many.get() + 1);
        let batch = batch_of(size);
        if own.many.get() < 2 * batch {
            return;
        }
        let mut last = free;
        for _ in 1..batch {
            // SAFETY: there are twice as many in the list, each with the next.
            last = unsafe { (*last).next };
        }
        // SAFETY: as before; from here on the batch is in no list of a thread.
        own.first.set(unsafe { (*last).next });
        own.many.set(own.many.get() - batch);
        // SAFETY: nobody else knows of the batch until it is in the list.
        unsafe { (*last).next = null_mut() };
        for_all.with(|all| {
            // SAFETY: as before.
            unsafe { (*free).batch = *all };
            *all = free;
        });
    }
}

// SAFETY: what is handed out is as large as was asked for or larger, lies at a
// multiple of 16 when nothing more was asked for, and is in no list any more; it
// comes into one again only when it is given back. Whatever was handed out
// before `has_many_threads` came from the system, but as large as its size is
// here, so it can be kept here; nothing goes back to the system after that but
// what is always asked of it. `THREAD` is a constant without a destructor, so it
// can be reached at any time, and nothing here panics or asks for memory in
// another way than from the system.
unsafe impl GlobalAlloc for Heap {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        match size_of(&layout) {
            None => System.alloc(layout),
            Some((index, size)) if self.is_shared_out() => {
                THREAD.with(|thread| thread.take(&self.for_all[index], index, size))
            }
            Some((_, size)) => System.alloc(as_large_as_here(size)),
        }
    }

    unsafe fn dealloc(&self, there: *mut u8, layout: Layout) {
        match size_of(&layout) {
            None => System.dealloc(there, layout),
            Some((index, size)) if self.is_shared_out() => {
                THREAD.with(|thread| thread.give(&self.for_all[index], there, index, size));
            }
            Some((_, size)) => System.dealloc(there, as_large_as_here(size)),
        }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        if size_of(&layout).is_none() {
            return System.alloc_zeroed(layout);
        }
        let new = self.alloc(layout);
        if !new.is_null() {
            new.write_bytes(0, layout.size());
        }
        new
    }

    unsafe fn realloc(&self, there: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        // Whoever calls this has to see to it that this is a layout.
        let wanted = Layout::from_size_align_unchecked(size, layout.align());
        match (size_of(&layout), size_of(&wanted)) {
            (None, None) => return System.realloc(there, layout, size),
            (Some(before), Some(now)) if before == now => return there,
            _ => {}
        }
        let new = self.alloc(wanted);
        if !new.is_null() {
            new.copy_from_nonoverlapping(there, layout.size().min(size));
            self.dealloc(there, layout);
        }
        new
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;
    use std::sync::mpsc::{channel, Receiver, Sender};
    use std::sync::Mutex;

    use super::*;

    fn layout(size: usize, align: usize) -> Layout {
        Layout::from_size_align(size, align).expect("a layout")
    }

    #[test]
    fn every_size_fits_and_is_the_smallest_that_does() {
        let (mut index, mut has) = (0, 16);
        for size in 1..=LARGEST {
            if size > has {
                index += 1;
            }
            let found = size_of(&layout(size, 8)).expect("it is kept here");
            assert_eq!(found.0, index, "{size}");
            assert!(
                found.1 >= size && found.1.is_multiple_of(16),
                "{size}: {found:?}"
            );
            assert!(size <= has || size == has + 1, "{size}: {found:?}");
            has = found.1;
        }
        assert_eq!((index + 1, has), (SIZES, LARGEST));
    }

    #[test]
    fn what_is_large_or_lies_in_another_way_is_the_systems() {
        for (size, align) in [(LARGEST + 1, 8), (1 << 20, 16), (8, 32), (100, 4096)] {
            assert_eq!(size_of(&layout(size, align)), None);
        }
        // In a thread that has nothing yet.
        let in_a_thread = || {
            let heap = Heap::new();
            heap.has_many_threads();
            let kept =
                || THREAD.with(|one| one.own.iter().map(|own| own.many.get()).sum::<usize>());
            for (size, align) in [(LARGEST + 1, 8), (1 << 20, 16), (8, 32), (100, 4096)] {
                mine(&heap, layout(size, align), 1).gone(&heap);
                assert_eq!(kept(), 0);
            }
            mine(&heap, layout(LARGEST, 16), 1).gone(&heap);
            assert_eq!(kept(), 1);
        };
        std::thread::scope(|scope| scope.spawn(in_a_thread).join()).expect("it went well");
    }

    struct Mine {
        there: usize,
        layout: Layout,
        mark: u8,
    }

    /// Something new with this in every byte.
    fn mine(heap: &Heap, layout: Layout, mark: u8) -> Mine {
        let there = unsafe { heap.alloc(layout) };
        assert_eq!(there as usize % layout.align(), 0, "{layout:?}");
        unsafe { there.write_bytes(mark, layout.size()) };
        Mine {
            there: there as usize,
            layout,
            mark,
        }
    }

    impl Mine {
        fn is_whole(&self, bytes: usize) {
            let there = unsafe { std::slice::from_raw_parts(self.there as *const u8, bytes) };
            assert!(
                there.iter().all(|byte| *byte == self.mark),
                "{:?}",
                self.layout
            );
        }

        fn sized(self, heap: &Heap, size: usize) -> Mine {
            let there = unsafe { heap.realloc(self.there as *mut u8, self.layout, size) };
            let now = Mine {
                there: there as usize,
                layout: layout(size, self.layout.align()),
                mark: self.mark,
            };
            assert_eq!(now.there % now.layout.align(), 0);
            now.is_whole(size.min(self.layout.size()));
            unsafe { there.write_bytes(now.mark, size) };
            now
        }

        fn gone(self, heap: &Heap) {
            self.is_whole(self.layout.size());
            unsafe { heap.dealloc(self.there as *mut u8, self.layout) };
        }
    }

    /// Numbers that are the same every time.
    struct Numbers(u64);

    impl Numbers {
        fn below(&mut self, end: usize) -> usize {
            self.0 = self.0.wrapping_mul(6364136223846793005);
            self.0 = self.0.wrapping_add(1442695040888963407);
            (self.0 >> 33) as usize % end
        }

        fn layout(&mut self) -> Layout {
            let size = match self.below(20) {
                0 => 1 + self.below(200_000),
                1..=4 => 1 + self.below(LARGEST + 100),
                _ => 1 + self.below(600),
            };
            let align = match self.below(10) {
                0 => 32 << self.below(8),
                _ => 1 << self.below(5),
            };
            layout(size, align)
        }
    }

    fn work(heap: &Heap, seed: u64, give: &Sender<Mine>, take: &Mutex<Receiver<Mine>>) {
        let mut numbers = Numbers(seed);
        let mut all: Vec<Mine> = Vec::new();
        for _ in 0..30_000 {
            let which = numbers.below(all.len().max(1));
            match numbers.below(10) {
                _ if all.is_empty() => {}
                0 | 1 => {
                    let size = numbers.layout().size();
                    let one = all.swap_remove(which);
                    all.push(one.sized(heap, size));
                }
                2..=4 => all.swap_remove(which).gone(heap),
                // Another thread is to give it back.
                5 => drop(give.send(all.swap_remove(which))),
                6 => {
                    let other = take.lock().expect("nobody failed").try_recv();
                    other.into_iter().for_each(|one| one.gone(heap));
                }
                _ => {}
            }
            if all.len() < 400 {
                all.push(mine(heap, numbers.layout(), numbers.below(256) as u8));
            }
        }
        all.into_iter().for_each(|one| one.gone(heap));
    }

    #[test]
    fn nobody_writes_into_what_another_has() {
        let heap = &Heap::new();
        // This is still from the system, and is given back to the threads.
        let mut numbers = Numbers(5);
        let early: Vec<Mine> = (0..2_000)
            .map(|mark| mine(heap, numbers.layout(), mark as u8))
            .collect();
        heap.has_many_threads();
        let (give, take) = channel();
        early.into_iter().for_each(|one| drop(give.send(one)));
        let take = Mutex::new(take);
        std::thread::scope(|scope| {
            for seed in 1..=4 {
                let (give, take) = (give.clone(), &take);
                scope.spawn(move || work(heap, seed, &give, take));
            }
        });
        let left = take.lock().expect("nobody failed");
        left.try_iter().for_each(|one| one.gone(heap));
    }

    #[test]
    fn what_one_thread_gives_back_another_gets() {
        let heap = &Heap::new();
        heap.has_many_threads();
        let size = layout(27_000, 8);
        let some = || -> HashSet<usize> {
            let all: Vec<Mine> = (0..64).map(|mark| mine(heap, size, mark)).collect();
            let places = all.iter().map(|one| one.there).collect();
            all.into_iter().for_each(|one| one.gone(heap));
            places
        };
        let in_a_thread = || std::thread::scope(|scope| scope.spawn(some).join());
        let first = in_a_thread().expect("it went well");
        let second = in_a_thread().expect("it went well");
        // All but what the first one still had for itself.
        assert!(first.intersection(&second).count() >= 64 - 2 * batch_of(28 << 10));
    }

    #[test]
    fn what_has_to_be_empty_is() {
        let heap = Heap::new();
        for is_shared_out in [false, true] {
            if is_shared_out {
                heap.has_many_threads();
            }
            for size in [1, 24, 700, 5_000, LARGEST, 100_000] {
                mine(&heap, layout(size, 8), 0xff).gone(&heap);
                let there = unsafe { heap.alloc_zeroed(layout(size, 8)) };
                let empty = Mine {
                    there: there as usize,
                    layout: layout(size, 8),
                    mark: 0,
                };
                empty.gone(&heap);
            }
        }
    }
}
