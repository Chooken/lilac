# The profile format

What `Profiling.Recording.save` and `write_to` write, version 1. A reader needs nothing else: this page, and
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
| 4 | Threads | a count, then for each its number (4 bytes) and its name, a text, empty for none |
| 5 | Records | one block of a log: see below. There are many of these |
| 6 | The recorder | 8 bytes each: bytes of older records given up for newer ones, records lost, bytes held, and nanoseconds that a part costs (a float) |
| 7 | The end | nothing. A file without it was cut off |

## The clock

Records count in ticks of some clock that never goes back. This section says how long they are:

| Bytes | What |
|---|---|
| 8 | the ticks when the recording began |
| 8 | the same moment by the system's own clock, in nanoseconds |
| 8 | nanoseconds for one tick, a float |
| 8 | the ticks when somebody looked |
| 8 | about that moment as a date, in nanoseconds since 1970 |

**Leave out every record after the moment somebody looked.** The threads went on meanwhile. A thread can change its log, so later records don't fit
together: one can miss the end of a part that another log shows was over.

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

**To read them,** take the blocks by log, and in each by how many it had. Keep a stack of open parts. A block starts with a
7 for each part that is open there, the outermost first, up to 32 deep. When the block before is there, you know them already. When it is
missing, forget the stack and take these: where the older parts ended was given up.

What is still open at the end goes on.
