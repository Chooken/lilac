//! `Standard.Sync` links on every native target: its locks wait in the
//! kernel through `Standard.Os`'s wait layer (`futex` on Linux,
//! `WaitOnAddress` from `synchronization.lib` on Windows, `__ulock_wait2`
//! from `libSystem` on macOS) and spin with `@spin_hint` (a `pause` or
//! `yield` instruction, or nothing), so a missing stub or an unlowered
//! hint shows up as a failed link. Threads link the same way (`clone` and
//! `mprotect`, `CreateThread`, the `pthread_attr_*` stack size), and so
//! do the terminal checks (`GetConsoleMode`, the `TCGETS` `ioctl`,
//! `isatty`) and Windows' `WriteConsoleW`, and the folder calls (`statx`,
//! `FindFirstFileW`, an Intel Mac's `readdir$INODE64`).
//!
//! The program uses every lock, wait and wake once, starts and joins a
//! thread, runs jobs through `Standard.Threads` (one whose panic ends only its
//! thread: `ExitThread`, `pthread_exit` or the `exit` system call), uses
//! a channel and the rest of `Sync`, and is built for each
//! native target at `debug` and `release`, cross-linked with the
//! development sysroot's `lld`. The run tests (`tests/run/mutex_*`,
//! `condvar_queue`) run it on the host.

mod support;

use std::path::Path;
use std::process::Command;

/// The native targets: every `Target::link_info` pair.
const TARGETS: [&str; 6] = [
    "x86_64-pc-windows-msvc",
    "aarch64-pc-windows-msvc",
    "x86_64-unknown-linux-gnu",
    "aarch64-unknown-linux-gnu",
    "x86_64-apple-darwin",
    "aarch64-apple-darwin",
];

const PROGRAM: &str = "\
using Standard
using Standard.Collections
using Standard.Io
using Standard.Os as Os
using Standard.Sync as Sync
using Standard.Threads as Threads

counter: Sync.Mutex[Int] = Sync.Mutex[Int].new(1)
raw: Sync.RawMutex
nested: Sync.ReentrantMutex[Int] = Sync.ReentrantMutex[Int].new(1)
ready: Sync.Condvar
word: @bit32
table: thread_local @array(@bit64, 10000)
uses: thread_local Int = 3

work: function (argument: ref unknown) nothing {
    Os.yield_thread()
}

Job: structure {
    count: Int

    @call: function (self) nothing { self.run() }

    run: function (self) nothing {
        Threads.set_name($\"job {self.count}\")
        uses += 1
        @array_at(ref table, 0x7) = uses as Int64 as @bit64
        self.count += uses
        Threads.sleep(1)
    }
}

Borrow: scoped structure {
    count: ref Int

    run: function (self) nothing {
        self.count += 1
    }
}

Raise: structure {
    @call: function (self: readonly Raise, item: ref Int) nothing {
        item += 1
    }
}

jobs: function () nothing {
    Threads.Thread[Job].start(Job { count = 0 }).detach()
    group: Threads.ThreadGroup[Job] = Threads.ThreadGroup[Job].new()
    group.start(Job { count = Threads.available_parallelism() })
    group.join()
    count: Int = 0
    Threads.ScopedThread[Borrow].start(Borrow { count = ref count }).join()
    print_line($\"{count} {Threads.current_id()}\")
}

Failing: structure {
    run: function (self) nothing {
        guard: Sync.MutexGuard[Int] = counter.lock()
        @panic(\"on purpose\")
    }
}

end_badly: function () nothing {
    thread: Threads.ContainedThread[Failing] =
        Threads.ContainedThread[Failing].unsafe_start_in_own_memory(Failing {})
    if thread.join() -> _back: Failing {
        return
    } else -> panic: Threads.PanicReport {
        print_line($\"{panic} {Threads.is_stopping()}\")
    }
}

three: function () number: Int {
    number = 3
}

number: Sync.Lazy[Int] = Sync.Lazy[Int].new(ref three)
once: Sync.Once = Sync.Once.NEW

talk: function () nothing {
    sender: Sync.Sender[Int], receiver: Sync.Receiver[Int] = Sync.Channel[Int].bounded(1)
    sender.send(number.value())
    sender.close()
    loop if receiver.receive() -> item: Int {
        print_line($\"{item}\")
    }
    if receiver.receive_timeout(1) -> item: Int {
        print_line($\"{item}\")
    }
    once.run(ref jobs)
    group: Sync.WaitGroup = Sync.WaitGroup.new()
    group.add(1)
    group.done()
    group.wait()
    line: Sync.Barrier = Sync.Barrier.new(1)
    line.wait()
    shared: Sync.RwLock[Int] = Sync.RwLock[Int].new(1)
    shared.write().value() += 1
    places: Sync.Semaphore = Sync.Semaphore.new(shared.read().value())
    pass: Sync.SemaphorePass = places.enter()
    items: List[Int] = List[Int].new()
    items.add(1)
    items.add(2)
    pool: Threads.ThreadPool = Threads.ThreadPool.with_count(1)
    pool.start(Job { count = 1 })
    Threads.parallel(ref items).for_each_on(pool, Raise {})
}

atomics: function () nothing {
    small0: Sync.AtomicInt8 = Sync.AtomicInt8.new(1)
    small0.get_then_add_with(1, .Relaxed)
    small0.get_then_max(2)
    small0.get_then_swap_with(3, .AcquireRelease)
    if small0.compare_and_swap(3, 4) {
        small0.set_with(5, .Release)
    }
    small1: Sync.AtomicUint16 = Sync.AtomicUint16.new(1)
    small1.get_then_add_with(1, .Relaxed)
    small1.get_then_max(2)
    small1.get_then_swap_with(3, .AcquireRelease)
    if small1.compare_and_swap(3, 4) {
        small1.set_with(5, .Release)
    }
    small2: Sync.AtomicInt32 = Sync.AtomicInt32.new(1)
    small2.get_then_add_with(1, .Relaxed)
    small2.get_then_max(2)
    small2.get_then_swap_with(3, .AcquireRelease)
    if small2.compare_and_swap(3, 4) {
        small2.set_with(5, .Release)
    }
    small3: Sync.AtomicUint64 = Sync.AtomicUint64.new(1)
    small3.get_then_add_with(1, .Relaxed)
    small3.get_then_max(2)
    small3.get_then_swap_with(3, .AcquireRelease)
    if small3.compare_and_swap(3, 4) {
        small3.set_with(5, .Release)
    }
}

files: function () nothing else error: Error {
    create_folder(\"a/b\") else fail
    rename(\"a/b\", \"a/c\") else fail
    entries: List[FolderEntry] = list_folder(\"a\") else fail
    remove_folder(\"a/c\") else fail
    info: PathInfo = path_info(\"a\") else fail
    print_line($\"{entries.get_count()} {info.size} {exists(\"a\")}\")
}

main: function () nothing {
    talk()
    files() else {
        return
    }
    end_badly()
    atomics()
    thread: Os.Thread = Os.spawn_with(ref work, ref word as ref unknown, Os.default_stack_size).get() else {
        return
    }
    Os.join(thread)
    if Os.available_parallelism() == 0x0 {
        return
    }
    guard: Sync.MutexGuard[Int] = counter.lock()
    guard.value() += 1
    again: Sync.MutexGuard[Int], timed_out: Bool = @move(guard).wait_timeout(ref ready, 0x1)
    again = @move(again).wait(ref ready)
    @move(again).unlock()
    if counter.try_lock() -> held: Sync.MutexGuard[Int] {
        held.value() += 1
    }
    if counter.lock_timeout(0x1) -> held: Sync.MutexGuard[Int] {
        held.value() += 1
    }
    raw.lock()
    if ready.wait_raw_timeout(ref raw, 0x1) {
        ready.notify_one()
    }
    raw.unlock()
    if raw.try_lock() {
        raw.unlock()
    }
    outer: Sync.ReentrantMutexGuard[Int] = nested.lock()
    if nested.try_lock() -> inner: Sync.ReentrantMutexGuard[Int] {
        inner.value() += 1
    }
    if nested.lock_timeout(0x1) -> inner: Sync.ReentrantMutexGuard[Int] {
        inner.value() += 1
    }
    @move(outer).unlock()
    ready.notify_all()
    Os.wait_on_address_timeout(ref word, 0x1, 0x1)
    Os.wake_one(ref word)
    Os.wake_all(ref word)
    @spin_hint()
    output: Os.Handle = Os.standard_output()
    if Os.is_terminal(output) {
        unit: @bit16 = 0x41
        Os.write_console(output, ref unit, 0x1)
    }
    print_line($\"{counter.lock().value()}\")
}
";

#[test]
fn sync_links_natively() {
    let Some(sysroot) = support::sysroot() else {
        eprintln!("skipping: no lld");
        return;
    };
    let dir = std::env::temp_dir().join(format!("lilac-sync-link-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("creates scratch dir");
    std::fs::write(dir.join("sync.lilac"), PROGRAM).expect("writes the program");
    let standard = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../lib/Standard");
    let builds: Vec<(&str, &str)> = TARGETS
        .iter()
        .flat_map(|triple| ["debug", "release"].map(|mode| (*triple, mode)))
        .collect();
    let failures: Vec<String> = support::parallel(&builds, |(triple, mode)| {
        let out = Command::new(env!("CARGO_BIN_EXE_lilac"))
            .args(["build", "-q"])
            .arg(format!("--lib=Standard={}", standard.display()))
            .arg(format!("--target={triple}"))
            .arg(format!("--mode={mode}"))
            .arg(format!(
                "--build-dir={}",
                dir.join(format!("build-{triple}-{mode}")).display()
            ))
            .arg("-o")
            .arg(dir.join(format!("{triple}-{mode}")))
            .arg("sync.lilac")
            .current_dir(&dir)
            .env("LILAC_SYSROOT", &sysroot)
            .env("NO_COLOR", "1")
            .output()
            .expect("runs lilac");
        (!out.status.success()).then(|| {
            format!(
                "{triple} ({mode}):\n{}",
                String::from_utf8_lossy(&out.stderr)
            )
        })
    })
    .into_iter()
    .flatten()
    .collect();
    let _ = std::fs::remove_dir_all(&dir);
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
