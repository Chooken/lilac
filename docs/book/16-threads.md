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

Lilac's thread support is low level for now: it's the operating system's
threads with a thin portable layer over them, in `Standard.Os`, and some of
the safety is up to you. Read the warnings in this chapter carefully.

## Starting a thread

`Os.spawn` starts a thread. It takes the function the thread runs and one
argument for it. `Os.join` waits for a thread to finish.

Let's add up all the numbers from 0 to 999,999, split into four jobs, one
thread each:

```lilac
using Standard
using Standard.Io
using Standard.Collections
using Standard.Os as Os

Job: structure {
    from: Int
    to: Int
    total: Int
}

add_up: function (argument: ref unknown) nothing {
    job: ref Job = argument as ref Job
    n: Int = job.from
    loop if n < job.to {
        job.total += n
        n += 1
    }
}

main: function () nothing {
    jobs: List[Job] = List[Job].new()
    jobs.add(Job { from = 0, to = 250000, total = 0 })
    jobs.add(Job { from = 250000, to = 500000, total = 0 })
    jobs.add(Job { from = 500000, to = 750000, total = 0 })
    jobs.add(Job { from = 750000, to = 1000000, total = 0 })

    threads: List[Os.Thread] = List[Os.Thread].new()
    i: Int = 0
    loop if i < jobs.get_count() {
        thread: Os.Thread = Os.spawn(ref add_up, ref jobs.get(i) as ref unknown).get() else {
            print_line("couldn't start a thread")
            return
        }
        threads.add(thread)
        i += 1
    }

    loop if threads.pop() -> thread: Os.Thread {
        Os.join(thread)
    }

    total: Int = 0
    i = 0
    loop if i < jobs.get_count() {
        total += jobs.get(i).total
        i += 1
    }
    print_line($"the sum of 0 to 999999 is {total}")
}
```

```text
the sum of 0 to 999999 is 499999500000
```

Step by step:

- A thread's function always has the same shape: it takes one
  `ref unknown` and gives back `nothing`. `ref unknown` is a reference to
  *something*, with its type forgotten. That's the price of `spawn`
  working with any function: it can't know what argument type you want.
- We pass each thread a reference to its `Job`, forgetting its type with
  `as ref unknown`, and the thread gets the type back with
  `argument as ref Job`. **Nothing checks that cast.** If you pass one
  type and cast to another, the program reads memory as the wrong type.
- `Os.spawn` gives back a `Result[Os.Thread, Os.Error]` (starting a thread
  can fail, say when the system is out of memory), and `.get()` turns it
  into a failing call.
- Each thread writes only to its own `Job`, so no two threads touch the
  same value. Once every thread has been joined, `main` reads the totals.

### Warning: references and threads

Each thread holds a reference into `jobs`. For as long as the threads run,
`jobs` must stay where it is: don't add to it (that could move its items
to a bigger block of memory), remove from it, or let it drop. The rule is
simple to follow if you **join every thread before touching the data you
gave it**. Lilac doesn't check this rule for you yet.

## Sharing data with a mutex

Sometimes threads really do need to change the same value. Then you need
a **mutex** (from "mutual exclusion"): a lock that only one thread can
hold at a time. A thread locks the mutex, changes the value, and unlocks;
any other thread wanting the lock waits its turn.

`Sync.Mutex[T]` holds a value and only lets you reach it while you hold
the lock:

```lilac
using Standard
using Standard.Io
using Standard.Collections
using Standard.Os as Os
using Standard.Sync as Sync

Visitor: structure {
    name: String
    log: unsafe ref Sync.Mutex[List[String]]
}

visit: function (argument: ref unknown) nothing {
    visitor: ref Visitor = argument as ref Visitor
    guard: Sync.MutexGuard[List[String]] = visitor.log.lock()
    guard.value().add($"{visitor.name} was here")
}

main: function () nothing {
    log: Sync.Mutex[List[String]] = Sync.Mutex[List[String]].new(List[String].new())
    visitors: List[Visitor] = List[Visitor].new()
    visitors.add(Visitor { name = "Ada", log = ref log })
    visitors.add(Visitor { name = "Grace", log = ref log })
    visitors.add(Visitor { name = "Barbara", log = ref log })

    threads: List[Os.Thread] = List[Os.Thread].new()
    i: Int = 0
    loop if i < visitors.get_count() {
        thread: Os.Thread = Os.spawn(ref visit, ref visitors.get(i) as ref unknown).get() else {
            return
        }
        threads.add(thread)
        i += 1
    }
    loop if threads.pop() -> thread: Os.Thread {
        Os.join(thread)
    }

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

Each thread's argument is a `Visitor` that carries a reference to the
shared `log`, along with its own name. To give a thread several things,
put them in a structure like this. An ordinary structure can't hold a
plain `ref` (it could outlive what it points at), so the field is an
`unsafe ref`: a pointer Lilac doesn't check, and here it's on you that
`log` outlives the threads, which it does since `main` joins them all
first.

Without the mutex, two threads adding to the list at once could both
write into the same slot, or one could move the list's items while the
other is still writing. Lilac doesn't stop you sharing a plain `List`
between threads: making sure every shared value is behind a lock (or is
an atomic, below) is up to you.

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
The log above could be a global too; passed by reference, it shows in each
`Visitor` who writes to it.

## Atomics

For a single number that many threads change, a mutex is more than you
need. An **atomic** integer can be changed by many threads at once
without a lock, using the processor's own all-at-once instructions:

```lilac
using Standard
using Standard.Io
using Standard.Collections
using Standard.Os as Os
using Standard.Sync as Sync

visits: Sync.AtomicInt = Sync.AtomicInt.new(0)

visit: function (argument: ref unknown) nothing {
    i: Int = 0
    loop if i < 1000 {
        visits.increment()
        i += 1
    }
}

main: function () nothing {
    threads: List[Os.Thread] = List[Os.Thread].new()
    i: Int = 0
    loop if i < 4 {
        thread: Os.Thread = Os.spawn(ref visit, ref visits as ref unknown).get() else {
            return
        }
        threads.add(thread)
        i += 1
    }
    loop if threads.pop() -> thread: Os.Thread {
        Os.join(thread)
    }
    print_line($"{visits.get()} visits")
}
```

```text
4000 visits
```

`AtomicInt` has `get`, `set`, `increment`, `decrement`, `get_then_add`,
`compare_and_swap` and more; `AtomicBool` is the same for a `Bool`.
(`visit` doesn't use its argument, but `spawn` still needs one to pass.)

With a plain `Int` and `visits += 1`, two threads could both read 41,
both add one, and both write 42: one visit lost. Run it a few times and
you'd get a different wrong total each time.

## Waiting for something to happen

A thread that must wait until another thread has done something (an item
arrived in a queue, say) shouldn't spin in a loop checking. `Sync.Condvar`
lets it sleep until another thread wakes it: `guard = guard.wait(ref
condvar)` releases the guard's lock while sleeping and hands the guard
back once it has the lock again, and the other thread calls
`notify_one()` or `notify_all()`. See
`Standard/Sync/condvar.lilac` for the details.

## Summary

- `Os.spawn(ref function, argument as ref unknown)` starts a thread;
  `Os.join` waits for it.
- A thread gets one `ref unknown` argument; cast it back to the type you
  passed, and pass a structure to send several things.
- Join every thread before touching the data you gave it.
- `Sync.Mutex[T]` guards a shared value; its guard unlocks when dropped.
- `Sync.AtomicInt` and `AtomicBool` are shared numbers and flags that need
  no lock.
- Making sure shared data is guarded is your job: Lilac doesn't check it
  yet.
