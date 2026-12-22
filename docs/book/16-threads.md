# 16. Threads

A **thread** is a path of execution through your program. Every program
starts with one, which runs `main`. Starting more lets a program do
several things at once: on a computer with several processor cores, the
threads really do run at the same moment, so a big job split four ways can
finish up to four times sooner.

Threads also bring a new kind of bug. When two threads change the same
value at the same time, the result depends on exactly how their steps
interleave, which changes from run to run. This chapter shows how to
start threads, give them work, collect their results and share data
between them safely.

In Lilac the compiler checks what your threads share. A program in which
two threads could change one value at the same time, with nothing to make
them take turns, doesn't compile.

## Starting a thread

A thread runs a **job**: a structure with the data the thread needs in its
fields, and a method called `run` that does the work. `Thread[Job].start`
starts a thread that runs it, and `join` waits for the thread to finish and
hands the job back, with whatever `run` left in it.

```lilac
using Standard
using Standard.Io
using Standard.Threads

SumJob: structure {
    first: Int
    last: Int
    total: Int

    run: function (self) nothing {
        n: Int = self.first
        loop if n <= self.last {
            self.total += n
            n += 1
        }
    }
}

main: function () nothing {
    thread: Thread[SumJob] = Thread[SumJob].start(SumJob { first = 1, last = 1000, total = 0 })
    print_line("the thread is working")
    job: SumJob = thread.join()
    print_line($"the sum of 1 to 1000 is {job.total}")
}
```

```text
the thread is working
the sum of 1 to 1000 is 500500
```

The job *moves* into the thread: `main` no longer has it, so there's nothing
the two could both touch. `join` moves it back.

If you never call `join`, the thread is joined when its `Thread` drops, at
the end of the block. So a thread is never left behind by accident. If you
do want one to carry on by itself, say `thread.detach()`: its job is dropped
when it finishes, and the program doesn't wait for it before it ends.

## Many threads

A `ThreadGroup` starts as many threads as you like and joins them
together. Let's add up all the numbers from 0 to 999,999, split into four
jobs:

```lilac
using Standard
using Standard.Io
using Standard.Collections
using Standard.Threads

SumJob: structure {
    from: Int
    to: Int
    total: Int

    run: function (self) nothing {
        n: Int = self.from
        loop if n < self.to {
            self.total += n
            n += 1
        }
    }
}

main: function () nothing {
    group: ThreadGroup[SumJob] = ThreadGroup[SumJob].new()
    i: Int = 0
    loop if i < 4 {
        group.start(SumJob { from = i * 250000, to = (i + 1) * 250000, total = 0 })
        i += 1
    }

    jobs: List[SumJob] = group.join()
    total: Int = 0
    i = 0
    loop if i < jobs.get_count() {
        total += jobs.read(i).total
        i += 1
    }
    print_line($"the sum of 0 to 999999 is {total}")
}
```

```text
the sum of 0 to 999999 is 499999500000
```

`join` gives the jobs back in the order you started them, whichever
finished first. How many threads should you start? For work that keeps a
processor busy, about one per core: `available_parallelism()` tells you how
many can run at once.

## Lending data to a thread

A `Thread` can go anywhere: you can return it, keep it in a structure, or
detach it. So its job can't hold a reference to one of your variables,
which might be gone before the thread is.

A `ScopedThread` can't leave the function it's in, and it's joined before
the function's variables drop. That makes it safe for its job to *borrow*.
The job is then a scoped structure (see [Memory](15-memory.md)), and its
fields may be `ref` and `readonly`:

```lilac
using Standard
using Standard.Io
using Standard.Collections
using Standard.Threads

CountEven: scoped structure {
    numbers: readonly List[Int]
    from: Int
    to: Int
    count: ref Int

    run: function (self) nothing {
        i: Int = self.from
        loop if i < self.to {
            if self.numbers.read(i) % 2 == 0 {
                self.count += 1
            }
            i += 1
        }
    }
}

main: function () nothing {
    numbers: List[Int] = List[Int].new()
    i: Int = 0
    loop if i < 1000 {
        numbers.add(i * i)
        i += 1
    }

    low: Int = 0
    high: Int = 0
    first: ScopedThread[CountEven] = ScopedThread[CountEven].start(CountEven {
        numbers = ref numbers
        from = 0
        to = 500
        count = ref low
    })
    second: ScopedThread[CountEven] = ScopedThread[CountEven].start(CountEven {
        numbers = ref numbers
        from = 500
        to = 1000
        count = ref high
    })
    first.join()
    second.join()
    print_line($"{low + high} of the squares are even")
}
```

```text
500 of the squares are even
```

Nothing was copied: both threads read the one list. While they run, the
compiler holds everybody to two rules:

- What a job borrows by **`readonly`** may be read by everyone and changed
  by no one. That's why both jobs can share `numbers`.
- What a job borrows by **`ref`** belongs to that job alone. That's why
  each has its own `Int` to count in.

Break one, and you get an error instead of a bug that shows up one day in a
hundred:

```lilac,fails
using Standard
using Standard.Io
using Standard.Collections
using Standard.Threads

FillJob: scoped structure {
    list: ref List[Int]

    run: function (self) nothing {
        self.list.add(1)
    }
}

main: function () nothing {
    list: List[Int] = List[Int].new()
    thread: ScopedThread[FillJob] = ScopedThread[FillJob].start(FillJob { list = ref list })
    list.add(2)
    thread.join()
}
```

```text
error[E101]: `list` is used while `thread` has it
  --> main.lilac:17:5
   |
16 |     thread: ScopedThread[FillJob] = ScopedThread[FillJob].start(FillJob { list = ref list })
   |                                                                                  -------- `thread` borrows `list` here
17 |     list.add(2)
   |     ^^^^ used here
   |
   = note: a `Standard.Threads.ScopedThread[FillJob]` has what it borrows to itself until it moves or drops
   = help: Join the thread first: `join` waits for it and gives back what its job borrows.
```

Swap the last two lines and it's fine: after `join`, `list` is yours again.
`ScopedThreadGroup` is the group of threads that borrow.

## Sharing data with a mutex

Sometimes threads really do need to change the same value. Then you need
a **mutex** (from "mutual exclusion"): a lock that only one thread can
hold at a time. A thread locks the mutex, changes the value, and unlocks;
any other thread wanting the lock waits its turn.

`Sync.Mutex[T]` holds a value and only lets you reach it while you hold
the lock. Since the lock makes the threads take turns, they may all change
the value through a `readonly` reference to the mutex:

```lilac
using Standard
using Standard.Io
using Standard.Collections
using Standard.Sync as Sync
using Standard.Threads

Visitor: scoped structure {
    name: String
    log: readonly Sync.Mutex[List[String]]

    run: function (self) nothing {
        guard: Sync.MutexGuard[List[String]] = self.log.lock()
        guard.value().add($"{self.name} was here")
    }
}

main: function () nothing {
    log: Sync.Mutex[List[String]] = Sync.Mutex[List[String]].new(List[String].new())
    visitors: ScopedThreadGroup[Visitor] = ScopedThreadGroup[Visitor].new()
    visitors.start(Visitor { name = "Ada", log = ref log })
    visitors.start(Visitor { name = "Grace", log = ref log })
    visitors.start(Visitor { name = "Barbara", log = ref log })
    visitors.join()

    guard: Sync.MutexGuard[List[String]] = log.lock()
    print_line($"{guard.value().get_count()} visitors signed the log")
}
```

```text
3 visitors signed the log
```

`lock()` waits until the lock is free, takes it, and gives back a
**guard**. `guard.value()` is a reference to the protected value. The
lock is released when the guard drops, at the end of its block, so you
can't forget to unlock.

Without the mutex, two threads adding to the list at once could both
write into the same slot, or one could move the list's items while the
other is still writing.

### Sharing with threads that go anywhere

A `Thread`'s job can't borrow, but it can *own a share*:
`Shared[Sync.Mutex[List[String]]]` is a value with several owners (see
[Memory](15-memory.md)), and each job holds one of them. The lock is
required here too. A plain `Shared[List[String]]` in a job is an error that
says to put a lock around the list.

### Deadlock

A thread that already holds a lock and asks for it again waits for
itself, forever. That's a **deadlock**. In a debug build, Lilac catches the
simplest kind:

```lilac,panics
using Standard
using Standard.Io
using Standard.Sync as Sync

counter: Sync.Mutex[Int] = Sync.Mutex[Int].new(0)

main: function () nothing {
    first: Sync.MutexGuard[Int] = counter.lock()
    second: Sync.MutexGuard[Int] = counter.lock()
}
```

```text
panic: deadlock: this thread already holds the lock
  at Standard.Sync.RawMutex.check_not_owner (Standard/Sync/raw_mutex.lilac:158:21)
  at Standard.Sync.RawMutex.lock (Standard/Sync/raw_mutex.lilac:33:22)
  at Standard.Sync.Mutex[Standard.Int].lock (Standard/Sync/mutex.lilac:39:9)
  at main (main.lilac:9:36)
```

Two threads that each hold one lock and wait for the other's can deadlock
too, and that can't be caught. Keep locks held briefly, and when you need
two, always take them in the same order.

Notice `counter` is a **global**: `Mutex[Int].new(0)` can be worked out
while compiling, so it's allowed as a global's starting value. So are an
empty `List`, `Map` or `Set` and `String.EMPTY`.
The log above could be a global too; borrowed, it shows in each `Visitor`
who writes to it.

## Atomics

For a single number that many threads change, a mutex is more than you
need. An **atomic** integer can be changed by many threads at once
without a lock, using the processor's own all-at-once instructions:

```lilac
using Standard
using Standard.Io
using Standard.Sync as Sync
using Standard.Threads

Visits: scoped structure {
    count: readonly Sync.AtomicInt

    run: function (self) nothing {
        i: Int = 0
        loop if i < 1000 {
            self.count.increment()
            i += 1
        }
    }
}

main: function () nothing {
    count: Sync.AtomicInt = Sync.AtomicInt.new(0)
    group: ScopedThreadGroup[Visits] = ScopedThreadGroup[Visits].new()
    i: Int = 0
    loop if i < 4 {
        group.start(Visits { count = ref count })
        i += 1
    }
    group.join()
    print_line($"{count.get()} visits")
}
```

```text
4000 visits
```

`AtomicInt` has `get`, `set`, `increment`, `decrement`, `get_then_add`,
`compare_and_swap` and more; `AtomicBool` is the same for a `Bool`.

With a plain `Int` and `count += 1`, two threads could both read 41, both
add one, and both write 42: one visit lost.

### Warning: globals

The compiler checks what you *give* a thread. A global needs no giving: any
function can name it, on any thread, and Lilac doesn't check that yet. If
threads use a global that changes, make it a `Sync.Mutex` or an atomic.

## Waiting for something to happen

A thread that must wait until another thread has done something (an item
arrived in a queue, say) shouldn't spin in a loop checking. `Sync.Condvar`
lets it sleep until another thread wakes it: `guard = guard.wait(ref
condvar)` releases the guard's lock while sleeping and hands the guard
back once it has the lock again, and the other thread calls
`notify_one()` or `notify_all()`. See
`Standard/Sync/condvar.lilac` for the details.

## Summary

- A job is a structure with a `run: function (self) nothing`.
  `Thread[Job].start(job)` runs it on a new thread, and `join` waits and
  hands the job back.
- `ThreadGroup[Job]` runs many and joins them in order.
- `ScopedThread[Job]` and `ScopedThreadGroup[Job]` let a job borrow: by
  `readonly` what everyone only reads, by `ref` what it has to itself until
  the join.
- `Sync.Mutex[T]` guards a value several threads change; its guard unlocks
  when dropped.
- `Sync.AtomicInt` and `AtomicBool` are shared numbers and flags that need
  no lock.
- The compiler checks what you give a thread, but not globals: guard those
  yourself.
- `sleep(milliseconds)` pauses a thread, and `Standard.Os` has the
  operating system's threads underneath, for library code.
