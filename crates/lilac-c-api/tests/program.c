/* Uses the library as a program would that loads it while it runs: every function of the
 * header, from several threads, and unloads it again. `tests/c.rs` compiles and runs it:
 *
 *     program LIBRARY FOLDER-URI LIBRARIES
 */
#include "../include/lilac_compiler.h"

#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#ifdef _WIN32
#include <windows.h>
#include <tlhelp32.h>
typedef HANDLE Thread;
#define THREAD_RESULT DWORD WINAPI
static void *load(const char *path) { return (void *)LoadLibraryA(path); }
static void *find(void *library, const char *name) { return (void *)GetProcAddress(library, name); }
static void unload(void *library) { FreeLibrary(library); }
static Thread start(LPTHREAD_START_ROUTINE run, void *with) { return CreateThread(0, 0, run, with, 0, 0); }
static void join(Thread thread) { WaitForSingleObject(thread, INFINITE); CloseHandle(thread); }
static void sleep_ms(int time) { Sleep(time); }
static double now(void) { return GetTickCount64() / 1000.0; }
static int threads(void) {
    HANDLE all = CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0);
    THREADENTRY32 one;
    one.dwSize = sizeof one;
    int count = 0;
    for (BOOL is = Thread32First(all, &one); is; is = Thread32Next(all, &one))
        count += one.th32OwnerProcessID == GetCurrentProcessId();
    CloseHandle(all);
    return count;
}
#else
#include <dirent.h>
#include <dlfcn.h>
#include <pthread.h>
#include <time.h>
#include <unistd.h>
typedef pthread_t Thread;
#define THREAD_RESULT void *
static void *load(const char *path) { return dlopen(path, RTLD_NOW); }
static void *find(void *library, const char *name) { return dlsym(library, name); }
static void unload(void *library) { dlclose(library); }
static Thread start(void *(*run)(void *), void *with) { pthread_t made; if (pthread_create(&made, 0, run, with)) abort(); return made; }
static void join(Thread thread) { pthread_join(thread, 0); }
static void sleep_ms(int time) { usleep(time * 1000); }
static double now(void) { struct timespec at; clock_gettime(CLOCK_MONOTONIC, &at); return at.tv_sec + at.tv_nsec / 1e9; }
/* Only Linux lists them. */
static int threads(void) {
    DIR *all = opendir("/proc/self/task");
    int count = 0;
    if (!all) return 0;
    while (readdir(all)) count++;
    closedir(all);
    return count;
}
#endif

#define FIND(name) name = (void *)find(library, "lilac_compiler_" #name); need(name != 0, #name)

static uint32_t (*version)(void);
static uint64_t (*open_one)(void);
static bool (*give)(uint64_t, const char *, size_t);
static char *(*receive)(uint64_t, uint32_t);
static bool (*is_running)(uint64_t);
static char *(*read_code)(const char *, size_t, uint32_t);
static void (*free_message)(char *);
static void (*close_one)(uint64_t);

static void need(int is_so, const char *what) {
    if (!is_so) {
        fprintf(stderr, "not so: %s\n", what);
        exit(1);
    }
}

static void say(uint64_t workspace, const char *text) {
    need(give(workspace, text, strlen(text)), text);
}

/* Waits for a message with `wanted` in it. */
static void hear(uint64_t workspace, const char *wanted) {
    for (int tries = 0; tries < 600; tries++) {
        char *message = receive(workspace, 100);
        int is_it = message && strstr(message, wanted);
        free_message(message);
        if (is_it) return;
    }
    need(0, wanted);
}

static uint64_t begin(const char *folder, const char *libraries) {
    static char text[4096];
    uint64_t workspace = open_one();
    need(workspace != 0, "a workspace opens");
    snprintf(text, sizeof text,
             "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"initialize\",\"params\":{\"capabilities\":{},"
             "\"rootUri\":\"%s\",\"initializationOptions\":{\"reportChecks\":true,\"bundledLibraries\":\"%s\"}}}",
             folder, libraries);
    say(workspace, text);
    hear(workspace, "\"capabilities\"");
    say(workspace, "{\"jsonrpc\":\"2.0\",\"method\":\"initialized\",\"params\":{}}");
    return workspace;
}

/* Reads code of the kind `kind`, and wants `wanted` in what comes. */
static void read_one(const char *code, uint32_t kind, const char *wanted) {
    char *tree = read_code(code, strlen(code), kind);
    need(tree && strstr(tree, wanted) && strstr(tree, "\"nodes\""), code);
    free_message(tree);
}

static THREAD_RESULT wait_long(void *workspace) {
    char *message;
    while ((message = receive(*(uint64_t *)workspace, 60000))) free_message(message);
    /* The library is gone before this thread is. */
    sleep_ms(1500);
    return 0;
}

static THREAD_RESULT ask_often(void *workspace) {
    for (int index = 0; index < 500; index++)
        say(*(uint64_t *)workspace, "{\"id\":\"a\",\"method\":\"workspace/symbol\",\"params\":{\"query\":\"zzz\"}}");
    return 0;
}

int main(int count, char **given) {
    need(count == 4, "three arguments");
    void *library = load(given[1]);
    need(library != 0, "the library loads");
    FIND(version);
    give = (void *)find(library, "lilac_compiler_send");
    FIND(receive);
    FIND(is_running);
    open_one = (void *)find(library, "lilac_compiler_open");
    free_message = (void *)find(library, "lilac_compiler_free");
    close_one = (void *)find(library, "lilac_compiler_close");
    read_code = (void *)find(library, "lilac_compiler_read");
    need(read_code && give && open_one && free_message && close_one, "all functions are there");
    need(version() == LILAC_COMPILER_VERSION, "the version is the header's");

    /* What isn't open, and what is no message. */
    need(!give(7, "{}", 2) && !receive(7, 10) && !is_running(7), "7 isn't open");
    close_one(7);
    free_message(0);
    uint64_t idle = open_one();
    need(!give(idle, 0, 0) && !give(idle, "{", 1) && !give(idle, "\"\xff\"", 3), "no messages");
    need(is_running(idle), "it goes on after them");
    close_one(idle);
    need(!is_running(idle) && !give(idle, "{}", 2), "it is closed");
    close_one(idle);

    /* Code that is in no workspace, deep and broken too. */
    read_one("main: function () nothing {\n}\n", 0, "main: function");
    read_one("a = 1\nb()", 1, "a = 1");
    read_one("a + b, c", 2, "a + b, c");
    read_one("", 2, "\"text\":\"\"");
    static char deep[100000];
    memset(deep, '(', sizeof deep - 1);
    read_one(deep, 2, "((((");
    need(!read_code("a", 1, 3) && !read_code("\xff", 1, 2) && !read_code(0, 1, 0), "no code");
    int before = threads();

    /* Problems, while others ask and wait. */
    uint64_t workspace = begin(given[2], given[3]);
    need(workspace != idle, "a number is given once");
    hear(workspace, "no_such_name");
    hear(workspace, "lilac/checked");
    Thread askers[4];
    for (int index = 0; index < 4; index++) askers[index] = start(ask_often, &workspace);
    for (int answers = 0; answers < 2000; answers++) hear(workspace, "\"id\":\"a\"");
    for (int index = 0; index < 4; index++) join(askers[index]);

    /* Closed while one waits and a check runs. */
    uint64_t busy = begin(given[2], given[3]);
    Thread waiting = start(wait_long, &busy);
    sleep_ms(250);
    double from = now();
    close_one(busy);
    need(now() - from < 5, "closing doesn't wait for the check");
    close_one(workspace);
    sleep_ms(300);
    /* Only the one of ours is left. */
    need(threads() <= before + 1, "closing leaves no thread behind");

    unload(library);
    join(waiting);
    puts("well");
    return 0;
}
