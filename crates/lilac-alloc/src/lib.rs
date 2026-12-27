//! The compiler's memory allocator, and the one place it is `unsafe` outside
//! `lilac-codegen-llvm`'s `address.rs` (`docs/roadmap.md` 22.5).
//!
//! A compile makes millions of small allocations, and Windows' allocator took a
//! quarter of the time. Here a small one is a block of its size class
//! ([`STEP`]), and a thread takes and frees blocks without a lock. Anything
//! larger goes to the system.
//!
//! - **A thread keeps at most two batches of free blocks of a class.** Past that
//!   a batch goes to the [`Store`] all threads share, and a thread that has none
//!   left looks there before it takes new memory. So what one thread makes and
//!   another frees is used again, however many threads come and go.
//! - **A thread that ends gives back everything it kept.**
//! - Small blocks never go back to the system: a program that stays open keeps
//!   what its largest compile needed.

#![allow(unsafe_code)]

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::UnsafeCell;
use std::ptr::null_mut;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};

/// Size classes are this far apart, and every block is aligned to it.
const STEP: usize = 16;

/// The largest size with a class.
const LARGEST: usize = 1024;

const CLASSES: usize = LARGEST / STEP;

/// How much memory is taken from the system at a time.
const CHUNK: usize = 1 << 20;

/// How many bytes of blocks a batch holds.
const BATCH: usize = 1 << 14;

/// The allocator: `#[global_allocator]` in a program that compiles.
#[derive(Debug)]
pub struct Allocator;

/// The start of a free block, which is in no use otherwise. A block has room for
/// it: the smallest is [`STEP`] bytes.
struct Free {
    /// The next block of the batch.
    next: *mut Free,
    /// In a batch's first block, in the store: the next batch.
    next_batch: *mut Free,
}

const _: () = assert!(size_of::<Free>() <= STEP && align_of::<Free>() <= STEP);

/// Free blocks of one class, linked.
#[derive(Clone, Copy)]
struct Batch {
    first: *mut Free,
    count: usize,
}

impl Batch {
    const EMPTY: Self = Self {
        first: null_mut(),
        count: 0,
    };

    fn pop(&mut self) -> Option<*mut Free> {
        if self.first.is_null() {
            return None;
        }
        let block = self.first;
        // SAFETY: a batch links free blocks, each a written `Free`.
        self.first = unsafe { (*block).next };
        // A batch from the store may have fewer than it says.
        let is_empty = self.first.is_null();
        self.count = if is_empty {
            0
        } else {
            self.count.saturating_sub(1)
        };
        Some(block)
    }

    /// # Safety
    ///
    /// `block` is a block of this batch's class that nothing uses.
    unsafe fn push(&mut self, block: *mut Free) {
        let free = Free {
            next: self.first,
            next_batch: null_mut(),
        };
        // SAFETY: it is large enough and aligned (the assertion above).
        unsafe { block.write(free) };
        self.first = block;
        self.count += 1;
    }
}

/// How many blocks of `class` a full batch has.
const fn batch_count(class: usize) -> usize {
    BATCH / size_of_class(class)
}

const fn size_of_class(class: usize) -> usize {
    (class + 1) * STEP
}

/// The class of a layout, or `None` for one the system gets.
fn class_of(layout: Layout) -> Option<usize> {
    let is_small = layout.size() <= LARGEST && layout.align() <= STEP;
    is_small.then(|| layout.size().max(1).div_ceil(STEP) - 1)
}

/// What threads gave back, for all of them.
struct Store {
    /// The first block of the first batch of each class.
    batches: [Mutex<Link>; CLASSES],
    /// The rests of chunks, as a batch of blocks of no class: each starts with a
    /// [`Free`] whose `next_batch` is its end.
    rests: Mutex<Link>,
}

struct Link(*mut Free);

// SAFETY: the blocks a link leads to are nobody's; whoever holds its lock may
// take them.
unsafe impl Send for Link {}

static STORE: Store = Store {
    batches: [const { Mutex::new(Link(null_mut())) }; CLASSES],
    rests: Mutex::new(Link(null_mut())),
};

/// How many bytes were taken from the system for small blocks.
static TAKEN: AtomicUsize = AtomicUsize::new(0);

fn lock(link: &Mutex<Link>) -> MutexGuard<'_, Link> {
    // Nothing panics with it held.
    link.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Store {
    fn give(&self, class: usize, batch: Batch) {
        if batch.first.is_null() {
            return;
        }
        let mut link = lock(&self.batches[class]);
        // SAFETY: the batch is the caller's to give, and its first block a
        // written `Free`.
        unsafe { (*batch.first).next_batch = link.0 };
        link.0 = batch.first;
    }

    fn take(&self, class: usize) -> Option<Batch> {
        let mut link = lock(&self.batches[class]);
        let first = link.0;
        if first.is_null() {
            return None;
        }
        // SAFETY: only batches are linked here, and the lock is held.
        link.0 = unsafe { (*first).next_batch };
        // One an ending thread gave may have fewer: its end says so.
        let count = batch_count(class);
        Some(Batch { first, count })
    }

    fn give_rest(&self, rest: Rest) {
        if rest.end - rest.at < LARGEST {
            return;
        }
        let mut link = lock(&self.rests);
        let block = rest.at as *mut Free;
        let free = Free {
            next: link.0,
            next_batch: rest.end as *mut Free,
        };
        // SAFETY: the rest of a chunk is nobody's, is large enough and starts at
        // a multiple of `STEP`.
        unsafe { block.write(free) };
        link.0 = block;
    }

    /// Memory for at least one block of any class; empty when there is none.
    fn take_rest(&self) -> Rest {
        let mut link = lock(&self.rests);
        let block = link.0;
        if !block.is_null() {
            // SAFETY: only rests are linked here, and the lock is held.
            let free = unsafe { block.read() };
            link.0 = free.next;
            return Rest {
                at: block as usize,
                end: free.next_batch as usize,
            };
        }
        drop(link);

        // SAFETY: the size is not zero.
        let chunk = unsafe { System.alloc(Layout::from_size_align_unchecked(CHUNK, STEP)) };
        if chunk.is_null() {
            return Rest::EMPTY;
        }
        TAKEN.fetch_add(CHUNK, Ordering::Relaxed);
        Rest {
            at: chunk as usize,
            end: chunk as usize + CHUNK,
        }
    }
}

/// The part of a chunk not cut into blocks yet.
#[derive(Clone, Copy)]
struct Rest {
    at: usize,
    end: usize,
}

impl Rest {
    const EMPTY: Self = Self { at: 0, end: 0 };
}

/// What one thread keeps.
struct Heap {
    /// By class: the blocks it takes from and frees to, and a full batch or none.
    /// With two, a thread that frees and takes in turn never needs the store.
    kept: [[Batch; 2]; CLASSES],
    rest: Rest,
}

impl Heap {
    const NEW: Self = Self {
        kept: [[Batch::EMPTY; 2]; CLASSES],
        rest: Rest::EMPTY,
    };

    fn take(&mut self, class: usize) -> *mut u8 {
        let [open, full] = &mut self.kept[class];
        if let Some(block) = open.pop() {
            return block.cast();
        }

        *open = std::mem::replace(full, Batch::EMPTY);
        if open.first.is_null() {
            *open = STORE.take(class).unwrap_or(Batch::EMPTY);
        }
        match open.pop() {
            Some(block) => block.cast(),
            None => self.cut(size_of_class(class)),
        }
    }

    /// A new block; null when the system has no memory.
    fn cut(&mut self, size: usize) -> *mut u8 {
        if self.rest.end - self.rest.at < size {
            self.rest = STORE.take_rest();
            if self.rest.at == 0 {
                return null_mut();
            }
        }
        let block = self.rest.at;
        self.rest.at += size;
        block as *mut u8
    }

    /// # Safety
    ///
    /// `block` came from [`Heap::take`] of `class` and nothing uses it now.
    unsafe fn free(&mut self, class: usize, block: *mut u8) {
        let [open, full] = &mut self.kept[class];
        if open.count >= batch_count(class) {
            STORE.give(class, std::mem::replace(full, *open));
            *open = Batch::EMPTY;
        }
        // SAFETY: the caller's promise.
        unsafe { open.push(block.cast()) };
    }

    fn give_all(&mut self) {
        for (class, kept) in self.kept.iter_mut().enumerate() {
            for batch in kept {
                STORE.give(class, std::mem::replace(batch, Batch::EMPTY));
            }
        }
        STORE.give_rest(std::mem::replace(&mut self.rest, Rest::EMPTY));
    }
}

/// A thread's heap, which goes back to the store when the thread ends.
struct Own(UnsafeCell<Heap>);

impl Drop for Own {
    fn drop(&mut self) {
        self.0.get_mut().give_all();
    }
}

thread_local! {
    static HEAP: Own = const { Own(UnsafeCell::new(Heap::NEW)) };
}

/// Runs `work` with the thread's heap. A thread that has given its heap back, but
/// still ends, gets one for the moment.
fn with_heap<T>(work: impl Fn(&mut Heap) -> T) -> T {
    // SAFETY: a heap's functions allocate nothing and run nothing of others, so
    // no other reference to it exists while `work` runs.
    let own = HEAP.try_with(|own| work(unsafe { &mut *own.0.get() }));
    own.unwrap_or_else(|_| {
        let mut heap = Heap::NEW;
        let result = work(&mut heap);
        heap.give_all();
        result
    })
}

// SAFETY: a layout's class depends on the layout alone, so what `alloc` got from a
// heap `dealloc` gives to one, and what it got from the system goes back there.
// A block is as large as its class, aligned to `STEP`, and in one list at most.
unsafe impl GlobalAlloc for Allocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        match class_of(layout) {
            Some(class) => with_heap(|heap| heap.take(class)),
            // SAFETY: the caller's promise.
            None => unsafe { System.alloc(layout) },
        }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        if class_of(layout).is_none() {
            // SAFETY: the caller's promise.
            return unsafe { System.alloc_zeroed(layout) };
        }
        // SAFETY: the caller's promise; the block has the layout's size.
        unsafe {
            let block = self.alloc(layout);
            if !block.is_null() {
                block.write_bytes(0, layout.size());
            }
            block
        }
    }

    unsafe fn dealloc(&self, block: *mut u8, layout: Layout) {
        match class_of(layout) {
            // SAFETY: `alloc` got it from the same class.
            Some(class) => with_heap(|heap| unsafe { heap.free(class, block) }),
            // SAFETY: the caller's promise.
            None => unsafe { System.dealloc(block, layout) },
        }
    }

    unsafe fn realloc(&self, block: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        // SAFETY: the caller promises that `size` is no overflow at this alignment.
        let new = unsafe { Layout::from_size_align_unchecked(size, layout.align()) };
        match (class_of(layout), class_of(new)) {
            // SAFETY: the caller's promise.
            (None, None) => unsafe { System.realloc(block, layout, size) },
            (old, new_class) if old == new_class => block,
            // SAFETY: both are as large as what is copied, and apart.
            _ => unsafe {
                let moved = self.alloc(new);
                if !moved.is_null() {
                    let kept = layout.size().min(size);
                    std::ptr::copy_nonoverlapping(block, moved, kept);
                    self.dealloc(block, layout);
                }
                moved
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;

    use super::*;

    /// The tests run on it, too.
    #[global_allocator]
    static ALLOCATOR: Allocator = Allocator;

    /// The tests that count memory run one at a time.
    static COUNTING: Mutex<()> = Mutex::new(());

    struct Random(u64);

    impl Random {
        fn below(&mut self, limit: usize) -> usize {
            self.0 = self
                .0
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            usize::try_from(self.0 >> 33).unwrap_or(0) % limit
        }
    }

    /// Bytes that say whose they are, checked when they are given up.
    struct Marked {
        block: *mut u8,
        layout: Layout,
        mark: u8,
    }

    // SAFETY: it owns its block.
    unsafe impl Send for Marked {}

    impl Marked {
        fn new(size: usize, align: usize, mark: u8) -> Self {
            let layout = Layout::from_size_align(size, align).expect("a layout");
            // SAFETY: the size is not zero.
            let block = unsafe { ALLOCATOR.alloc(layout) };
            assert!(!block.is_null());
            assert_eq!(block as usize % align, 0, "{layout:?}");
            // SAFETY: it is as large as that.
            unsafe { block.write_bytes(mark, size) };
            Self {
                block,
                layout,
                mark,
            }
        }

        fn check(&self, size: usize) {
            // SAFETY: it was written to its size.
            let bytes = unsafe { std::slice::from_raw_parts(self.block, size) };
            assert!(
                bytes.iter().all(|byte| *byte == self.mark),
                "{:?}",
                self.layout
            );
        }

        fn resize(&mut self, size: usize) {
            let kept = self.layout.size().min(size);
            // SAFETY: the block has the layout, and the size is not zero.
            self.block = unsafe { ALLOCATOR.realloc(self.block, self.layout, size) };
            assert!(!self.block.is_null());
            self.check(kept);
            self.layout = Layout::from_size_align(size, self.layout.align()).expect("a layout");
            // SAFETY: it is as large as that.
            unsafe { self.block.write_bytes(self.mark, size) };
        }
    }

    impl Drop for Marked {
        fn drop(&mut self) {
            if !std::thread::panicking() {
                self.check(self.layout.size());
            }
            // SAFETY: it has the layout, and is given up once.
            unsafe { ALLOCATOR.dealloc(self.block, self.layout) };
        }
    }

    fn random_block(random: &mut Random) -> Marked {
        let size = match random.below(8) {
            0 => 1 + random.below(5000),
            _ => 1 + random.below(LARGEST + 32),
        };
        let align = 1 << random.below(7);
        Marked::new(size, align, u8::try_from(random.below(256)).unwrap_or(0))
    }

    /// No two blocks in use share a byte, on several threads that free each
    /// other's, and one that moves keeps what was in it.
    #[test]
    fn blocks_are_never_shared() {
        let _counting = COUNTING.lock();
        let (senders, receivers): (Vec<_>, Vec<_>) = (0..6).map(|_| mpsc::channel()).unzip();
        std::thread::scope(|scope| {
            for (number, receiver) in receivers.into_iter().enumerate() {
                let next = senders[(number + 1) % senders.len()].clone();
                scope.spawn(move || {
                    let mut random = Random(number as u64 + 1);
                    let mut held: Vec<Marked> = Vec::new();
                    for _ in 0..60_000 {
                        match random.below(10) {
                            0..5 => held.push(random_block(&mut random)),
                            5 if !held.is_empty() => {
                                let at = random.below(held.len());
                                held[at].resize(1 + random.below(LARGEST * 2));
                            }
                            6 if !held.is_empty() => {
                                let given = held.swap_remove(random.below(held.len()));
                                let _ = next.send(given);
                            }
                            7 => held.extend(receiver.try_iter()),
                            _ if !held.is_empty() => {
                                drop(held.swap_remove(random.below(held.len())));
                            }
                            _ => {}
                        }
                    }
                });
            }
        });
    }

    /// One thread makes, another frees, and both end, again and again: a compiler
    /// that stays open. The memory is that of a few rounds.
    #[test]
    fn memory_is_used_again_by_other_threads() {
        let _counting = COUNTING.lock();
        let round = || {
            let made = std::thread::spawn(|| {
                let blocks = (0..20_000).map(|size| Marked::new(1 + size % LARGEST, 8, 7));
                blocks.collect::<Vec<_>>()
            });
            let made = made.join().expect("no panic");
            std::thread::spawn(move || drop(made))
                .join()
                .expect("no panic");
        };
        for _ in 0..3 {
            round();
        }
        let before = TAKEN.load(Ordering::Relaxed);
        for _ in 0..60 {
            round();
        }
        // Each round takes 10 MB.
        let more = TAKEN.load(Ordering::Relaxed) - before;
        assert!(more <= 4 * CHUNK, "{more} bytes more");
    }

    /// A value that a thread drops after its heap is gone.
    #[test]
    fn a_thread_that_ends_may_still_allocate() {
        struct Late(Vec<String>);

        impl Drop for Late {
            fn drop(&mut self) {
                let more: Vec<String> = (0..1000).map(|n: u32| n.to_string()).collect();
                assert_eq!(self.0.len() + more.len(), 1100);
            }
        }

        thread_local! {
            static LATE: std::cell::RefCell<Option<Late>> = const { std::cell::RefCell::new(None) };
        }

        for _ in 0..50 {
            let thread = std::thread::spawn(|| {
                let late = Late((0..100).map(|n: u32| n.to_string()).collect());
                LATE.with(|slot| *slot.borrow_mut() = Some(late));
            });
            thread.join().expect("no panic");
        }
    }

    #[test]
    fn zeroed_blocks_are_zero() {
        for size in [1, 16, 17, 500, LARGEST, LARGEST + 1, 100_000] {
            drop(Marked::new(size, 8, 0xFF));
            let zeros = vec![0_u8; size];
            assert!(zeros.iter().all(|byte| *byte == 0), "{size}");
        }
    }

    #[test]
    fn every_small_size_fits_its_class() {
        for size in 0..=LARGEST {
            let layout = Layout::from_size_align(size, 1).expect("a layout");
            let class = class_of(layout).expect("a class");
            assert!(size_of_class(class) >= size && size_of_class(class) < size + 2 * STEP);
        }
        for (size, align) in [(LARGEST + 1, 1), (8, 32)] {
            let layout = Layout::from_size_align(size, align).expect("a layout");
            assert_eq!(class_of(layout), None);
        }
    }
}
