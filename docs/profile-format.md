# The profile format

What `Profiling.Recording.save` and `write_to` write (version 1), and what a program tells who watches it while it runs (version 2: see *Live*). A reader needs nothing else: this page, and
the bytes. It is made so that one can start to read before the last byte is written, and so that an old reader
passes over what it doesn't know.

Numbers are written lowest byte first, as `Standard.Bytes` does. A *count* is `compact_uint`: seven bits a byte,
the lowest first, and the highest bit says that another byte follows. A *text* is a count of bytes, then UTF-8.

## The file

The eight bytes `LILACPRF`, the version (4 bytes), then sections until the end. A section is its kind (1 byte), its size (4 bytes), and
as many bytes. Pass over a kind you don't know, and over bytes at the end of one that you know: later
versions add there. A change that an old reader would misread gets a new version.

| Kind | What | Its bytes |
|---|---|---|
| 1 | The program | texts: system, processor, mode. 8 bytes: the build's fingerprint. 8 bytes: cores the program may use |
| 2 | The clock | see below |
| 3 | Names | a count, then a name and its kind for each, both texts. The first has the number 1 |
| 4 | Threads | a count, then for each its number (4 bytes) and its name, a text, empty for none. Behind them the number of the main thread (4 bytes), the one that the program began with, 0 when it isn't known or did nothing here. Older files end before that |
| 5 | Records | one block of a log: see below. There are many of these |
| 6 | The recorder | 8 bytes each: bytes of older records given up for newer ones, records lost, bytes held, and nanoseconds that a part costs (a float) |
| 7 | The end | nothing. A file without it was cut off |
| 8 | The memory | see below |
| 9 | Allocators | a count, then for each two texts, its name and that of the one its memory comes from (empty for the system), and 11 numbers: how many there are of that name, bytes held, held at most, in use, in use at most, the five of *not used*, and allocations since the recording began |
| 10 | Sizes | a count, then for each: its bytes (8), 1 for a slot and 0 for memory with pages of its own (1 byte), and four numbers: in use, slots free, bytes held, taken since the recording began |
| 11 | Types | a count, then for each its name, a text, empty for memory that no type was said of, and four numbers: how many were taken, their bytes, how many were given back, their bytes |
| 12 | Calls | a count, then for each: the number of the call it was made from (4 bytes, 0 for none, always lower than its own), the number of its file (4 bytes, 0 for none), and where in that file's memory it was (8 bytes). The first has the number 1. See *Samples* |
| 13 | Code files | a count, then for each: its path, a text, its first address in memory and how many bytes it had there (8 bytes each), its identity (16 bytes, 0 for none), and the ticks when it was first seen and when it was found to be unloaded (8 bytes each, 0 for still there). The first has the number 1 |
| 14 | The sampler | 8 bytes each: how many times somebody looked at the threads, samples, threads that didn't answer, nanoseconds that threads were stopped over all of them, nanoseconds that the looking lasted, and (added later) how many times a thread was due and left alone, since stops had cost it too much |
| 15 | Allocations | see below. Only when they were noted |
| 16 | The threads' allocations | a count, then for each: the thread's number (4 bytes), and how many bytes it took, gave back, and gave back that another thread had taken |
| 17 | The work of the threads | see below |
| 32 | New records of a block | only in version 2: see *Live* |
| 33 | The end of a look | only in version 2: see *Live* |

## The clock

Records count in ticks of some clock that never goes back. This section says how long they are:

| Bytes | What |
|---|---|
| 8 | the ticks when the recording began |
| 8 | the same moment by the system's own clock, in nanoseconds |
| 8 | nanoseconds for one tick, a float |
| 8 | the ticks when somebody looked |
| 8 | about that moment as a date, in nanoseconds since 1970 |
| 8 | how many nanoseconds all threads together had a core in between, by the system's count, -1 where it doesn't say. Older files end before this |

**Leave out every record after the moment somebody looked.** The threads went on meanwhile. A thread can change its log, so later records don't fit
together: one can miss the end of a part that another log shows was over.

## The memory

All are numbers with 8 bytes, as it was when the file was written. -1 is for what the system doesn't say.

- Five times two, bytes now and at most: reserved addresses, owned by the process, in RAM, held by allocators, in use.
- How much of what is in use was taken before the recording began.
- *Not used*: what allocators hold and nobody uses. Given back and kept, never given out yet, more than was asked for, their own tables, and no reason known.
- A count, then who has the owned memory: 1 byte for who, and the bytes. 1 is the allocators, 2 others who asked the system, 3 stacks, 4 global variables, 5 the profiler, 6 what the system keeps for the process.

What is in use is what there was before, and the bytes taken less those given back over all types.

## The allocations

One in some was noted, picked by chance, and stands for others: all numbers but the first of a place are estimates, unless the distance is 1. All have 8 bytes but where it says otherwise.

- When, in nanoseconds since the recording began. How many bytes there are between two that were noted, on average. How many are missing since there was no memory to note them.
- A count, then how long those lived that were given back: below how many nanoseconds (-1 for all others), and how many. The shortest first.
- A count, then each place: its number (4 bytes, the same in every profile of one run), the number of its call (4 bytes, 0 for unknown), its type, a text, empty when no type was said, and fifteen numbers: how
  many were noted; how many were taken, and their bytes; how many were given back, their bytes, and how many of those by another thread; how many there are now, their bytes, and how many bytes at their ends are still zero;
  how long those lived that were given back, on average and at most, in nanoseconds; and how many of the bytes that are there now were taken in each quarter of the time since the recording began.

- For each of these places, in the same order: when its first one was noted, in nanoseconds since the recording began. Older files end before this.

Memory that was moved to grow counts as given back and taken again. What was taken before the recording isn't here.

## The work of the threads

What the system counted since the recording began. Numbers have 8 bytes, and -1 is for what it doesn't say: don't show a 0 for that. *Five numbers* are always: nanoseconds that it
had a core, page faults, how many of those read from a disk, how often it was taken from its core though it had more to do, and nanoseconds that it could have run and no core was free.

- How many nanoseconds the recording lasted, and how many threads can run at once.
- Five numbers of the whole program. How many nanoseconds of its work were the profiler's own threads': the one that takes the samples, the one that sends to a viewer, and those of a program that `lilac profile` built which wait for its end and save this.
- How many threads ended that aren't listed, and their five numbers together.
- A count, then each thread: its number (4 bytes, 0 when it isn't in section 4), its name, a text, 1 if it ended and else 0 (1 byte), and its five numbers.
- Which of these is the main thread (4 bytes), from 1, and 0 for none. Older files end before this.

What the program worked and no thread here did was in threads that ended and couldn't say so.

## Records

A block begins with the number of its log (8 bytes), how many blocks that log had with this one (8 bytes), the
number of the thread that had the log (4 bytes), and a count of records. Each record has 16 bytes: `ticks` (8), `what` (4) and `name` (4). The
lowest byte of `what` is the kind, and the other three are how deep a part is: 1 for one that lies in no other.

| Kind | What | `name` | `ticks` |
|---|---|---|---|
| 1 | a part begins | its name | when |
| 2 | the part at that depth ends, and all inside it | 0 | when |
| 3 | a frame begins, and ends the one before | the frame's number, from 1 | when |
| 4 | a number has a value | its name | when |
| 5 | that value: always right after 4 | 0 | the bits of a float |
| 6 | another thread has the log from here on | the thread's number | when |
| 7 | a part goes on that began in an earlier block | its name | when it began |
| 8 | a part of a track that is no thread | the track's name | when it began, by the system's clock in nanoseconds |
| 9 | that part: always right after 8 | the part's name | how many nanoseconds it took |
| 10 | a sample. Its depth is 1 when its calls go back to the thread's beginning, else 0 | the thread's number | when |
| 11 | that sample: always right after 10 | the number of its call | how many nanoseconds of work it stands for |
| 12 | a thread waited, and is done. Its depth says for what: 1 a lock, 2 a signal, 3 a channel, 4 another thread's end, 5 sleep, 6 reading, 7 writing, 8 work in a pool | the number of its call | when it was over |
| 13 | that wait: always right after 12. Its depth is 0 for a long one, else it stands for two to the power of the depth in ticks | what it waited for: a type, a file's path, or 0 | how many ticks it took |
| 14 | that wait or wake: always right after 13 or 15 | 0 | the address of the lock, signal or channel, 0 for none. For reading and writing, how many bytes |
| 15 | the thread let others go on that waited: it unlocked, or gave a signal. For each lock that is the first one after a stretch, and each that had it for longer than one. Nobody may have waited any more | the number of its call | when |
| 16 | that one: always right after 15 and its 14 | 0 | how many ticks it had the lock, or a whole stretch for one that had it when the stretch ended. 0 for a signal, and when that isn't known |

**To read them,** take the blocks by log, and in each by how many it had. Keep a stack of open parts. A block starts with a
7 for each part that is open there, the outermost first, up to 32 deep. When the block before is there, you know them already. When it is
missing, forget the stack and take these: where the older parts ended was given up.

What is still open at the end goes on.

## Samples

Somebody looked where a thread was, about as often as was asked for, at times that vary by chance. A sample names one call, and that names the one it was
made from, and so on to where the thread began. To know how long a function worked, add up the nanoseconds of all samples in it. To know how long it
worked with all that it called, add those of the samples that have it on the way. For a function that calls itself, count each sample once.

Its time is when the thread went on after it was stopped, and it stands for the time before that, back to the last look. On macOS it stands for what the thread worked in that time, which is less when it waited for a processor. The same thread's parts are in another log, and a clock may tick as seldom as every 42 ns, so a sample with
the very time at which a part begins or ends may be from either side of it. Samples with the same time are in the order in which they were taken.

A sample of 0 nanoseconds is a thread that waited. It is there until its next sample: a thread that doesn't run in between isn't looked at again.

A call's place counts from its file's first address in memory. For the innermost call it is the next instruction. For the others it is the last byte of
the call, not where that returns to, so that it is on the line that calls. In a file without number, it is an address.

A file's identity tells it from another one built of the same source: on Windows the `TimeDateStamp` and the `SizeOfImage` of its header, 8 bytes each,
on macOS its `LC_UUID`, and on Linux its build id, the first 16 bytes. Another library that lay at the same addresses later has an
entry of its own. One that was unloaded and loaded again has another one too, unless it came back to the same place before anybody looked.

## Waits

Time is cut into stretches of about a millisecond, a power of two of ticks, and a wait is there when it lies across the end of one. So a wait that is as long as a stretch is always there. Of the shorter ones some are, by chance in proportion to
their length, and each of those stands for a whole stretch. A wait inside another one,
such as a channel's for its lock, isn't there by itself. One that still goes on isn't either.

**Who was to blame** for a wait for a lock: take the 15s with the same address from its beginning on, in order. Each one had the lock for the time that its 16 says, until then, and is to blame for as much of that as lies in the wait and after
the 15 before it. **The rest is nobody's**: an unlock can be missing, and a little is left over always, the time to wake up. Don't give it to the next one: most likely that one waited itself. For a short wait that stands for a stretch, all
of it stands for as much more. For a signal or a channel it is the last one in the wait alone. An address can be another lock's later.

## Live

Version 2 is what comes out of the pipe of a program that lets others watch it (`Profiling.allow_live`), and out of an `OwnView`. Kept as it comes, it is a file that every
reader of version 2 reads. It says again and again what is new:

- **Names (3), threads (4) and calls (12)** have only the new ones. Their numbers go on from those before. A thread that comes again has another name now. The number of the main thread behind them
  is 0 until it did something.
- **Code files (13)** are there when something changed, and then all of them.
- **All others but 5** take the place of the ones before. The memory (8 to 11) and the notes (15 to 17) come about once a second.
- **32 has the new records of one block**, in place of 5: the log (8 bytes), the block (8), the thread (4), how many records of this block came before (4), how many there are (4), and
  the records. A block's pieces come in order, and a log's next block after all of the one before. A record and those that belong to it are always in one piece.
- **33 ends a look**: how many records were given up before they could be sent, in all until now (8 bytes), and 1 when nothing was left to send, else 0 (1 byte). The clock (2) stands right before
  it. What came since the 33 before belongs together, and only then.
- **A look has at most 1 MiB of records**, full blocks from the oldest on. So what the program recorded before somebody connected comes in several, and whoever stops after one whose last byte is 0 has a part of it. When the last one before 7 has a 0,
  the recording ended before the rest was sent.
- **Whatever is named was sent before**: a call's file, the calls and names of records, and the calls of 15. One that wasn't is damage.
- **7 is the end**, when the program or its recording ended as it should.

As in a file, leave out the records after the moment somebody looked, but keep them: they count once the next look is there.
