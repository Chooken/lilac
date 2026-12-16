#ifndef LIB_CORE_H
#define LIB_CORE_H

#include <stdint.h>
#include <stddef.h>
#include <stdbool.h>

/**
 * A point on the screen.
 *
 * \since This struct is available since Lib 1.0.
 *
 * \sa Lib_Rect
 */
typedef struct Lib_Point
{
    int x;  /**< The x coordinate. */
    int y;  /**< The y coordinate. */
} Lib_Point;

/** A rectangle: a corner and a size. */
typedef struct Lib_Rect
{
    Lib_Point origin;
    int32_t w, h;
} Lib_Rect;

/** A window, opaque to the program. */
typedef struct Lib_Window Lib_Window;

typedef uint32_t Lib_WindowID;

/** The flags a window is created with. */
typedef uint64_t Lib_WindowFlags;

#define LIB_WINDOW_FULLSCREEN UINT64_C(0x0000000000000001) /**< fullscreen */
#define LIB_WINDOW_HIDDEN     UINT64_C(0x0000000000000008) /**< hidden */
#define LIB_WINDOW_RESIZABLE  (1ull << 5)

/** Centers a window on its display. */
#define LIB_WINDOWPOS_CENTERED 0x2FFF0000u

/** The library's version. */
#define LIB_VERSION 3
#define LIB_NEGATIVE (-2)
#define LIB_PI 3.14159265358979
#define LIB_HALF 0.5f
#define LIB_NAME "lib \"core\""
#define LIB_ENABLED true
#define LIB_MAX(a, b) ((a) > (b) ? (a) : (b))
#define LIB_DECLSPEC __attribute__((visibility("default")))
#define LIB_NOTHING

/** The kind of an event. */
typedef enum Lib_EventType
{
    LIB_EVENT_FIRST = 0,     /**< Unused. */
    LIB_EVENT_QUIT = 0x100,  /**< The program is asked to quit. */
    LIB_EVENT_KEY_DOWN,
    LIB_EVENT_LAST = 0xFFFF
} Lib_EventType;

typedef enum Lib_Sign { LIB_SIGN_NEGATIVE = -1, LIB_SIGN_ZERO, LIB_SIGN_POSITIVE } Lib_Sign;

enum { LIB_ANONYMOUS_A = 1, LIB_ANONYMOUS_B = 2 };

/** The buttons held, as flags. */
typedef enum Lib_ButtonFlags
{
    LIB_BUTTON_LEFT = 0x1,
    LIB_BUTTON_RIGHT = 0x4
} Lib_ButtonFlags;

/** An event: one of each kind. */
typedef union Lib_Event
{
    uint32_t type;             /**< The kind, a [Lib_EventType]. */
    struct
    {
        uint32_t type;
        int32_t key;
    } key;                     /**< A key event. */
    uint8_t padding[64];
} Lib_Event;

/** Items counted by the first field. */
typedef struct Lib_Items
{
    size_t count;
    int items[];
} Lib_Items;

typedef struct Lib_Packed
{
    unsigned a : 3;
    unsigned b : 5;
    int c;
} Lib_Packed;

typedef struct Lib_Value
{
    int kind;
    union
    {
        int i;
        float f;
    };
    void *pointers[2];
    Lib_Window *windows[2];
} Lib_Value;

/**
 * Called for each value.
 *
 * \param userdata what was given to Lib_SetCallback().
 * \param value the value.
 * \returns true to go on.
 */
typedef bool (*Lib_Callback)(void *userdata, int value);

/** Called at exit. */
typedef void Lib_ExitFunction(int code);

typedef Lib_Window *Lib_WindowHandle;

/**
 * Creates a window.
 *
 * \param title the title, in UTF-8.
 * \param w the width.
 * \param h the height.
 * \param flags the flags.
 * \returns the window, or NULL on failure.
 *
 * \threadsafety Call this on the main thread.
 *
 * \since This function is available since Lib 1.0.
 *
 * \sa Lib_DestroyWindow
 */
extern Lib_Window *Lib_CreateWindow(const char *title, int w, int h, Lib_WindowFlags flags);

/** Destroys a window. */
extern void Lib_DestroyWindow(Lib_Window *window);

extern void Lib_SetCallback(Lib_Callback callback, void *userdata);
extern void Lib_OnExit(Lib_ExitFunction *function);
extern int Lib_Log(const char *format, ...);
extern void Lib_Match(int match, int ref);
extern void Lib_GetWindows(Lib_WindowHandle *windows, int *count);
extern Lib_WindowID Lib_GetWindowID(Lib_WindowHandle window);
/** Sets an axis, from -32768 to 32767. */
LIB_DECLSPEC bool Lib_SetAxis(Lib_Window *window, int axis, int16_t value, signed char trim);

/** Its last parameter may travel on the stack. */
LIB_DECLSPEC void Lib_Many(int a, int b, int c, int d, int e, int f, int g, int h, int8_t last);

/** Gives an axis, for the library to read. */
typedef int16_t (*Lib_AxisCallback)(void *userdata, int16_t previous);

extern long double Lib_Precise(void);
static inline int Lib_Twice(int x) { return x * 2; }
extern int Lib_Global;

#ifdef _WIN32
/** What the system names a window by. */
typedef struct Lib_Platform { void *hwnd; } Lib_Platform;
extern void Lib_WindowsOnly(void);
#else
/** What the system names a window by. */
typedef struct Lib_Platform { int fd; long extra; } Lib_Platform;
#endif

#endif
