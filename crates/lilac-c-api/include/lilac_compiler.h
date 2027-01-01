/* The Lilac compiler as a library: it reads and checks projects, and answers
 * questions about them. It builds nothing: for that, run `lilac build`.
 *
 *     uint64_t workspace = lilac_compiler_open();
 *     lilac_compiler_send(workspace, text, strlen(text));
 *
 *     char *message = lilac_compiler_receive(workspace, 100);
 *     if (message) {
 *         ...
 *         lilac_compiler_free(message);
 *     }
 *
 *     lilac_compiler_close(workspace);
 *
 * Messages are those of the Language Server Protocol, as JSON without its
 * `Content-Length` header, and are spoken as `lilac-lsp` speaks them. So the first is
 * the request `initialize` and the second, after its answer, the notification
 * `initialized`. `initializationOptions` may hold, all optional:
 *
 *     "libraries": { "Name": "folder" }   mounted over the manifest's
 *     "bundledLibraries": "folder"        where `{ bundled = true }` libraries are.
 *                                         Without it, `LILAC_LIB_DIR` or `../lib` from
 *                                         the program's folder
 *     "reportChecks": true                a notification `lilac/checked` after each
 *                                         check, behind the problems it found.
 *                                         Its `changes` counts the notifications of
 *                                         changes (`didOpen`, `didChange`, `didClose`,
 *                                         `didChangeWatchedFiles` and `lilac/didEdit`)
 *                                         that the check
 *                                         knew of, and its `current` is false when the
 *                                         workspace has seen more since.
 *                                         `failed` is there when the compiler made a
 *                                         mistake, and says what happened
 *     "keepMeaning": true                 every check keeps what the questions about
 *                                         meaning below are answered from. It takes
 *                                         about a tenth longer
 *     "hints": false                      none of an editor's faded hints, such as a name
 *                                         that isn't used, among the problems. Libraries
 *                                         have many of them
 *
 * The problems of a file come when they aren't those that came last, and with each new text
 * of an open file.
 *
 * The notification `lilac/didEdit` is `didChange` for one place, which is named by its bytes, so
 * that nobody has to count lines: { "textDocument": { "uri": …, "version": … }, "start": 10, "end": 12,
 * "text": … }.
 *
 * These requests are Lilac's own:
 *
 *     "lilac/tree"     { "textDocument": { "uri": … } }: all of the file's code as a tree, from
 *                      its text alone. `text` is that text. `pieces` has three numbers for
 *                      each word, bracket and comment: the bytes between it and the one
 *                      before, its length, and its kind. `nodes` has five for each
 *                      node, one around others before them: its kind, what it is to the one
 *                      around it, how much its number and its first piece are past those of
 *                      the node before, and how many pieces it has. `mistakes` has the nodes
 *                      in which the parser reported something that is in none of the nodes
 *                      inside of them: of each how many nodes it is behind the last. The numbers are
 *                      written as in source maps (Base64 VLQ), and the kinds are in
 *                      `libraries/Lilac/node_kind.lilac`. A node keeps its number while the
 *                      text changes. `workspace` is the same in all trees whose numbers
 *                      can be compared. Null when the file can't be read. With a `text`
 *                      beside `textDocument` it is the tree of that text, in which a node of
 *                      the file has its number
 *     "lilac/items"    { "namespace": "A.B" }: what it has for everybody, each as a
 *                      completion's item with a `uri` and a `range`. Null when there is
 *                      no such namespace
 *     "lilac/try"      { "textDocument": { "uri": … }, "position": …, "inputs": [text],
 *                      "reporter": text, "answers": {…}, "guarded": [text] }: what the function
 *                      with its name at `position` does with some inputs, each Lilac code.
 *                      Nothing is built, and nothing outside changes. `end` says how it ended,
 *                      `gives` what it gave and `notes` what each place in the file made last,
 *                      and in how many `rounds`. With `problem` nothing ran. The last three of
 *                      the parameters say what is particular to the project's standard library:
 *                      `libraries/Lilac/reporter.txt` and `answers.json` are those for `Standard`.
 *                      Null for a file that is in no project
 *     "lilac/meaning"  { "textDocument" }: the type of each value in the file, and what each
 *                      name stands for. `tree` is that of the text it is about. `nodes` has
 *                      five numbers for each node that something is known of: how many nodes
 *                      it is past the one before, and four rows, each 1 more than it is and 0
 *                      for none: its type and the one wanted there, in `types`, what it stands
 *                      for, in `declarations`, and why its type isn't known, in `reasons`
 *     "lilac/values"   { "textDocument", "nodes": [node] }: every value with a name there
 *     "lilac/fits"     { "textDocument", "nodes": [node], "most": 50 }: what could stand there,
 *                      the likeliest first
 *     "lilac/uses"     { "textDocument", "nodes": [node] }: everywhere it is used, and how
 *     "lilac/flow"     { "textDocument", "nodes": [first, last] }: what these statements take,
 *                      make and change, and how they leave
 *     "lilac/slots"    { "textDocument", "type": "Int" }: the nodes where a value of the type can
 *                      go, each with 0 when it has the type wanted there, 1 when it becomes it by
 *                      itself, and 3 when `as` has to
 *     "lilac/membersOf"  { "textDocument", "type": "List[Int]" }: what such a value has
 *
 *     "lilac/change"   { "textDocument", "edits": [{ "do": …, "node": …, … }] }: the text with some
 *                      edits. Nothing changes: `files` has each file's `uri` and its `edits`, each
 *                      with its `start` and `end` in the text's bytes, the `old` text and the `new`.
 *                      `before` and `after` tell the text without them and with them from others
 *                      (FNV-1a, 64 bits, in decimal). `made` are the nodes that are new, with the numbers they
 *                      have once the file has that text. The edits are `replace`,
 *                      `replaceHead`, `wrap` (to `last`), `insert`, `move` (to `at`), `remove`, `comment`,
 *                      `document` and `invert`, with their `code`, and with a `place`:
 *                      `before`, `after`, `first` or `last`
 *     "lilac/rename"   { "textDocument", "nodes": [node], "name": text }: the same, in all files.
 *                      `unseen` is where the old name stands in code that this build leaves out
 *     "lilac/extract"  { "textDocument", "nodes": [first, last], "name": text, "as": "function" }: the
 *                      same for a function of some statements, or with `variable` for a name of a
 *                      value. The compiler has checked it
 *     "lilac/accepts"  { "files": […] }: the `problems` that the project would have with the `files` of
 *                      one of the above and doesn't have now
 *     "lilac/corrections"  { "textDocument", "range": …, "message": text }: what would correct the problem
 *                      that was published with these. Each of the `corrections` has a `title`, `files` as
 *                      above, and whether the compiler is `sure` of it
 *     "lilac/layout"   { "textDocument" }: the change that lays the file out as `lilac fmt` does
 *
 * Those from `lilac/meaning` to `lilac/membersOf` are about the text that the last check read, and answered at
 * once. `current` is false when something changed since. `why` says why there is no answer, for
 * a node that was written after the check too. A type is named by its `text`, or by its `full`
 * text with its namespaces when several are called the same.
 *
 * A mistake in the compiler ends nothing: what was known before stays, and the workspace goes
 * on with the next change. It is a `window/showMessage` of type 1 (an error), or with
 * `reportChecks` the `failed` of its check. The standard error output has where it happened.
 * Two things end the whole program all the same: no memory left, and a stack that ran out, which
 * the compiler's limit on nesting is there for.
 *
 * Memory: what `lilac_compiler_receive` and `lilac_compiler_read` return is the library's, and
 * goes back to it with `lilac_compiler_free`. What you give a function stays yours, and isn't
 * looked at any more once it returns.
 *
 * Threads: every function may be called from any thread, and at the same time as every
 * other, for the same workspace too. Only `lilac_compiler_receive` waits, when you ask it
 * to, and `lilac_compiler_close`. The library has threads of its own, and never calls you.
 *
 * Unloading: close every workspace first, and let every call return.
 */
#ifndef LILAC_COMPILER_H
#define LILAC_COMPILER_H

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

/* What `lilac_compiler_version` returns for this header. */
#define LILAC_COMPILER_VERSION 6

/* The version of the library's interface. Use it only when it is the header's. */
uint32_t lilac_compiler_version(void);

/* Opens a workspace: its number, or 0 when the system starts no thread. A number is never
 * given twice, and one that isn't open is no mistake in any function here. */
uint64_t lilac_compiler_open(void);

/* Gives the workspace a message of `length` bytes. False when it is no message, or the
 * workspace has ended. */
bool lilac_compiler_send(uint64_t workspace, const char *message, size_t length);

/* The workspace's next message, waited for at most `milliseconds`: text with a zero at its
 * end. Null when none came by then, and at once when none will come. */
char *lilac_compiler_receive(uint64_t workspace, uint32_t milliseconds);

/* Whether the workspace still works. It ends with `exit`, when the first message isn't
 * `initialize`, and when it is closed. What it said before can still be received. */
bool lilac_compiler_is_running(uint64_t workspace);

/* Reads `length` bytes of code that is in no file of a workspace, at once: all of it as a tree,
 * as the request `lilac/tree` answers for a file. `kind` is 0 for all of a file, 1 for statements,
 * and 2 for values with commas between them. Code with mistakes has a tree too. Null when it isn't
 * UTF-8. */
char *lilac_compiler_read(const char *code, size_t length, uint32_t kind);

/* Frees what `lilac_compiler_receive` or `lilac_compiler_read` returned. Null is allowed. */
void lilac_compiler_free(char *message);

/* Closes the workspace, whatever it is doing. When it returns, all of the workspace's threads
 * are gone, and a call that waited in `lilac_compiler_receive` has its null. */
void lilac_compiler_close(uint64_t workspace);

#ifdef __cplusplus
}
#endif

#endif
