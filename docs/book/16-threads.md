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

### Working through a list

Often each item of a list needs the same thing done to it. `parallel` does the
splitting for you:

```lilac
using Standard
using Standard.Io
using Standard.Collections
using Standard.Threads

main: function () nothing {
    lights: List[Int] = List[Int].new()
    amount: Int = 5

    loop if lights.get_count() < 1000 {
        lights.add(lights.get_count())
    }

    parallel(ref lights).for_each((light) { light += amount })
    print_line($"{lights.read(0)} {lights.read(999)}")
}
```

```text
5 1004
```

The function gets one item at a time, and `for_each` returns when all are done. All
the threads use the same function, so it can read variables such as `amount`, but
not change them: two threads could change one at the same time, and Lilac says so
(`E100`). If you also want to know where in the list the item is, use
`for_each_with_index`, whose function gets the index after the item.

Starting threads takes about half a millisecond, so this is for work that
takes a good deal longer. If you do it often, such as in every frame of a game,
keep a `ThreadPool`, whose threads stay ready between uses:

```lilac,ignore
pool: ThreadPool = ThreadPool.new()
parallel(ref lights).for_each_on(pool, (light) { light += amount })
```

A pool also runs a single job: `pool.start({ save(copy) })`. That
returns at once, so the job owns what it uses (chapter 13, "Lent or kept"). When
the pool drops it finishes what was started, then ends its threads.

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

## Talking through a channel

Often threads don't need to share anything: one makes things, another uses
them. A **channel** is a queue between threads. It has two ends: what goes
into the `Sender` comes out of the `Receiver`, in the same order.

```lilac
using Standard
using Standard.Io
using Standard.Sync as Sync
using Standard.Threads

Squares: structure {
    results: Sync.Sender[Int]
    last: Int

    run: function (self) nothing {
        n: Int = 1
        loop if n <= self.last {
            self.results.send(n * n)
            n += 1
        }
    }
}

main: function () nothing {
    sender: Sync.Sender[Int], receiver: Sync.Receiver[Int] = Sync.Channel[Int].new()
    thread: Thread[Squares] = Thread[Squares].start(Squares { results = sender, last = 5 })
    sender.close()

    thread.detach()
    loop if receiver.receive() -> square: Int {
        print_line($"{square}")
    }
    print_line("that was all")
}
```

```text
1
4
9
16
25
that was all
```

`receive` waits until there's something to give. The loop handles each
square as soon as it's ready, without waiting for the thread to finish.

How does the loop know when to stop? `receive` fails once every sender is
gone and the queue is empty. Both ends can be copied, and here there are
two senders: the one in the job, which goes when the job does, and the one
`main` kept. That's why `main` calls `sender.close()`. **Forget it and the
loop waits forever**, since for all the channel knows, `main` might still
send something.

The same goes when `main` sends and the thread receives. The thread is
joined at the end of the block, *before* the sender declared above it drops,
so it would wait for a sender that waits for it. Close the sender when you
have sent everything. And if one thread sends to another, join the sending
one first: its job, sender and all, is kept for you until then.

If you get this wrong, a debug build notices. When every thread has been
waiting for another for two seconds, the program stops with a `deadlock`
panic that says where, instead of hanging.

Copies make bigger arrangements easy. Give a copy of the sender to four
threads and all their results arrive in one place; give a copy of the
receiver to four threads and they share out the work, each item going to
one of them.

- `Sync.Channel[T].bounded(10)` makes a channel that holds at most 10
  items. `send` then waits while it's full, so a fast sender can't fill the
  memory while a slow receiver catches up.
- `try_receive()` doesn't wait, and `receive_timeout(milliseconds)` waits
  only so long. A game can check for finished work once a frame this way.
- `send` gives back `false` when no receiver is left, so a worker can stop.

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

When threads mostly read a value, a `Sync.RwLock[T]` lets them all read at once:
`read()` gives a guard to read through, and `write()` waits until it is alone and
gives one to change through.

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
  at Standard.Sync.RawMutex.check_not_owner (Standard/Sync/raw_mutex.lilac:259:21)
  at Standard.Sync.RawMutex.lock_briefly (Standard/Sync/raw_mutex.lilac:56:22)
  at Standard.Sync.RawMutex.lock (Standard/Sync/raw_mutex.lilac:49:9)
  at Standard.Sync.Mutex[Standard.Int].lock (Standard/Sync/mutex.lilac:48:9)
  at main (main.lilac:9:36)
```

Two threads that each hold one lock and wait for the other's can deadlock
too. A debug build catches that once no other thread is running either; in
a program with other busy threads it can't tell. Keep locks held briefly, and when you need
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
`compare_and_swap` and more; `AtomicBool` is the same for a `Bool`, and
there is one for every integer type (`AtomicUint32`, `AtomicInt64`, ...).

With a plain `Int` and `count += 1`, two threads could both read 41, both
add one, and both write 42: one visit lost.

## Globals

You don't have to *give* a thread a global: any function can name one, on any
thread. So the compiler looks at what your threads' code uses, and doesn't
let such a global change once a thread may be running:

```lilac,fails
using Standard
using Standard.Io
using Standard.Threads

level: Int = 1

Loader: structure {
    loaded: Int

    run: function (self) nothing {
        self.loaded = level * 100
    }
}

main: function () nothing {
    level = 2
    thread: Thread[Loader] = Thread[Loader].start(Loader { loaded = 0 })
    level = 3
    loader: Loader = thread.join()
    print_line($"{loader.loaded}")
}
```

```text
error[E103]: `level` changes while a thread may be using it
  --> main.lilac:18:5
   |
11 |         self.loaded = level * 100
   |                       ----- a thread uses it here
...
17 |     thread: Thread[Loader] = Thread[Loader].start(Loader { loaded = 0 })
   |                              ------------------------------------------- threads may run from here on
18 |     level = 3
   |     ^^^^^ changed here
   |
   = help: Threads may share a global whose type has them take turns: a `Sync.Mutex[T]`, or for one number or flag an atomic such as `Sync.AtomicInt`.
   = help: `level: thread_local …` gives each thread one of its own
```

`level = 2` is fine: no thread is running yet. So set your globals up first,
then start your threads, and they can all read them with no lock. A global
that no thread uses can change whenever you like.

For `level = 3` there are three ways. The simplest is a field in the job,
so the thread has its own copy. If the threads should all see the change,
make it a `Sync.AtomicInt` or a `Sync.Mutex`. The third is next.

### A global of each thread's own

Sometimes threads don't want to share at all: a counter for a thread's own
statistics, or how deep it is in some recursion. `thread_local` gives each
thread its own copy of a global, starting from the same value:

```lilac
using Standard
using Standard.Io
using Standard.Threads

steps: thread_local Int = 0

step: function () nothing { steps += 1 }

Walk: structure {
    length: Int
    counted: Int

    run: function (self) nothing {
        i: Int = 0
        loop if i < self.length {
            step()
            i += 1
        }
        self.counted = steps
    }
}

main: function () nothing {
    step()
    thread: Thread[Walk] = Thread[Walk].start(Walk { length = 5, counted = 0 })
    print_line($"the thread counted {thread.join().counted}, main {steps}")
}
```

```text
the thread counted 5, main 1
```

No lock is needed, since no other thread sees it. Nothing runs when a thread
ends, so a `thread_local` can only hold plain data, not a `List` (`E102`).
A thread's own list goes in its job.

## Naming a thread

When a program with many threads panics, you want to know which one it was.
Give a thread a name first thing in its job, and the panic says so:

```lilac,panics
using Standard
using Standard.Threads

Loader: structure {
    level: Int

    run: function (self) nothing {
        set_name($"loader {self.level}")
        if self.level > 2 {
            @panic("no such level")
        }
    }
}

main: function () nothing {
    thread: Thread[Loader] = Thread[Loader].start(Loader { level = 3 })
    thread.join()
}
```

```text
panic in thread "loader 3": no such level
  at Loader.run (main.lilac:10:13)
  at Standard.Threads.run_job[Loader] (Standard/Threads/job.lilac:145:13)
  at Standard.Os.thread_start (Standard/Os/thread.lilac:258:9)
```

## When a thread may fail

A panic ends the whole program, on whichever thread it happens. That's right
for a mistake nobody expected. But some work may fail while the rest has to go
on: an editor shouldn't close because a plugin in it has a bug.

A `ContainedThread` is a thread whose panic ends only that thread. Its `join`
can fail, and then says what the panic was:

```lilac
using Standard
using Standard.Io
using Standard.Threads

Parser: structure {
    text: String
    number: Int

    run: function (self) nothing {
        set_name("parser")

        self.number = Int.parse(self.text) else {
            @panic($"\"{self.text}\" is no number")
        }
    }
}

parse: function (text: String) nothing {
    job: Parser { text = text, number = 0 }
    thread: ContainedThread[Parser] = ContainedThread[Parser].start(job)

    done: Parser = thread.join() else -> panic: PanicReport {
        print_line($"the {panic.thread} failed: {panic.message}")
        return
    }

    print_line($"it is {done.number}")
}

main: function () nothing {
    parse("12")
    parse("twelve")
    parse("120")
}
```

```text
it is 12
the parser failed: "twelve" is no number
it is 120
```

A `PanicReport` also has the `trace`, and written whole (`$"{panic}"`) it looks
like any other panic. If you never `join`, the panic is written to standard
error, so it can't go unseen.

The job itself is lost: the panic may have left it half changed, so you don't
get to see it. Nothing in it is dropped either. That matters for what the
thread was using:

- **A lock it held is broken.** What it guards may be half changed too, so the
  next thread to take it panics, with a message that names the thread that left
  it. That can be the end of your program, so don't let a contained thread hold
  a lock that the rest needs. Let it hand over finished results instead.
- **Its memory stays taken**, and files it had open stay open.
- **A `Sender` it had is never closed.** `join` the thread first, then read what's
  in the channel with `try_receive`.

The threads it starts belong to it. If one of them panics, that counts as the
contained thread's panic, and the others are stopped. They stop by themselves as soon
as they wait, sleep, take a lock or make something new. Only a job that calculates for
a long time without any of that has to look, with `is_stopping()`:

```lilac,ignore
loop if row < height and not is_stopping() {
    draw_row(row)
    row += 1
}
```

If such a thread fails often, the memory it leaves adds up.
`unsafe_start_in_own_memory` gives it memory of its own, all of which goes after a
panic. It's `unsafe` because of what it asks of you: nothing the thread
made may have got out, through a channel or into a global, or it will
point at memory that's gone. The job that `join` gives back is fine.

## Making a value once

Some globals can't be worked out while compiling: a table read from a
file, say. `Sync.Lazy` makes its value the first time any thread asks for
it, exactly once, and everyone else waits for that:

```lilac
using Standard
using Standard.Io
using Standard.Collections
using Standard.Sync as Sync

primes: Sync.Lazy[List[Int]] = Sync.Lazy[List[Int]].new(ref find_primes)

find_primes: function () primes: List[Int] {
    print_line("looking for primes")
    primes = List[Int].new()
    n: Int = 2
    loop if n < 30 {
        is_prime: Bool = true
        i: Int = 0
        loop if i < primes.get_count() {
            if n % primes.read(i) == 0 {
                is_prime = false
            }
            i += 1
        }
        if is_prime {
            primes.add(n)
        }
        n += 1
    }
}

main: function () nothing {
    print_line($"{primes.value().get_count()} primes")
    print_line($"the last is {primes.value().read(9)}")
}
```

```text
looking for primes
10 primes
the last is 29
```

The value is readonly, since every thread sees the same one. `Sync.Once` is
the same for something to *do* once rather than a value to make.

## Waiting for something to happen

A thread that waits for others shouldn't spin in a loop checking. A
channel, or `join`, is usually the way. `Standard.Sync` has a few more:

- **`WaitGroup`** counts things that are under way: `add(3)`, then `done()`
  as each ends, and `wait()` sleeps until all are.
- **`Semaphore`** lets a number of threads in at once, say four downloads:
  `enter()` waits for a place and gives a pass, which gives the place back when
  it drops.
- **`Barrier`** is a line that threads wait at until all of them have
  arrived, for work done in steps.
- **`Condvar`** is what the others are made of: it lets a thread that holds
  a mutex sleep until another changes what's inside. `guard = guard.wait(ref
  condvar)` releases the lock while sleeping and has it again when it
  returns, and the other thread calls `notify_one()` or `notify_all()`. See
  `Standard/Sync/condvar.lilac` for the details.

## Summary

- A job is a structure with a `run: function (self) nothing`.
  `Thread[Job].start(job)` runs it on a new thread, and `join` waits and
  hands the job back.
- `ThreadGroup[Job]` runs many and joins them in order.
- `parallel(ref list).for_each(work)` has several threads work through a list,
  and a `ThreadPool` keeps threads ready for more.
- `ScopedThread[Job]` and `ScopedThreadGroup[Job]` let a job borrow: by
  `readonly` what everyone only reads, by `ref` what it has to itself until
  the join.
- `Sync.Channel[T]` moves values from thread to thread. The loop over its
  receiver ends when every sender is gone, so `close` the one you kept.
- `Sync.Mutex[T]` guards a value several threads change; its guard unlocks
  when dropped.
- `Sync.AtomicInt` and `AtomicBool` are shared numbers and flags that need
  no lock.
- A global that threads use may not change once one is running: set it up
  first, guard it, or make it `thread_local`.
- `set_name` names a thread for its panics, and for debuggers and profilers.
- `sleep(milliseconds)` pauses a thread, and `Standard.Os` has the
  operating system's threads underneath, for library code.
