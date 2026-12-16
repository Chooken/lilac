# 17. Project: the terminal

Every program so far has printed plain lines, one after another. A
terminal can do much more: color, bold text, a cursor you can move
anywhere, keys read the moment they're pressed. `Standard.Terminal` has
all of it, and this chapter works up from colored text to a small game.

```lilac
using Standard.Terminal as Terminal
```

The namespace has short names like `red` and `size`, so we give it a
name of its own with `as` and write `Terminal.red`, `Terminal.size`.

## Colors and styles

The quickest way to color text is one of the shortcut functions:

```lilac
using Standard
using Standard.Io
using Standard.Terminal as Terminal

WARNING: Terminal.Style => Terminal.Style.new().yellow().bold()

main: function () nothing {
    print_line($"{Terminal.green("ok")} all tests passed")
    print_line($"{Terminal.bold($"{Terminal.red("error")}: something broke")}")
    print_line($"{WARNING.paint("warning")}: disk almost full")
    highlight: Terminal.Style = Terminal.Style.new().black().on(.Yellow)
    print_line($"find the {highlight.paint("needle")} in the haystack")
    print_line($"{Terminal.Style.new().rgb(255, 128, 0).paint("orange")}")
}
```

Run it in a terminal and "ok" is green, "error" red, the warning yellow,
the needle black on yellow and "orange" orange.

- `Terminal.red(text)`, `green`, `blue`, ... color text, and `bold`,
  `italic`, `underline`, `dim`, `inverse` and `strikethrough` change how
  it's drawn. They take any text, an f-string included, so they nest:
  the word "error" above is red *and* bold.
- For more than one change at once, build a `Terminal.Style`: start from
  `Style.new()` and add to it, `.yellow().bold()`. `.on(.Yellow)` sets the
  background, and `.rgb(255, 128, 0)` picks any color by its red, green
  and blue amounts. `paint(text)` applies the style.
- A style is worked out while compiling, so it can be a constant, like
  `WARNING`. Define your program's colors once and use them everywhere.

Styled text is only a value to print; nothing is written until you print
it. And it only becomes color where color makes sense. Send the program's
output to a file:

```text
$ build/debug/colors > out.txt
```

and `out.txt` holds plain text, with no color codes in it. Lilac checks
what standard output is: a terminal that shows color, one that only
knows 16 colors (then `rgb` picks the nearest of those), or a file or pipe
(no color at all). Users who don't want color can set the `NO_COLOR`
environment variable, and Lilac honors it.

## Lining things up

Columns of text only line up if every cell takes the same width. That's
harder than it sounds: some characters, like Japanese ones, take two
columns of the screen, and color codes take none.

```lilac
using Standard
using Standard.Io
using Standard.Terminal as Terminal

main: function () nothing {
    print_line($"[{Terminal.pad("name", 10)}][{Terminal.pad("日本", 10)}]")
    print_line($"[{Terminal.truncate("a very long line of text", 10)}]")
    print_line($"{Terminal.width("日本")} columns")
    if Terminal.size() -> size: Terminal.TerminalSize {
        print_line($"the terminal is {size.columns} by {size.rows}")
    } else {
        print_line("not running in a terminal")
    }
}
```

```text,varies
[name      ][日本      ]
[a very lo…]
4 columns
the terminal is 120 by 30
```

- `pad(text, 10)` fills the text out with spaces to 10 columns. "日本" is
  two characters but four columns, so it gets six spaces, not eight.
- `truncate(text, 10)` cuts text that is too wide, ending it with "…".
- `width(text)` says how many columns text takes.
- `size()` gives the terminal's size in columns and rows. It fails when
  the output isn't a terminal at all.

All three count what's actually drawn, so `pad(Terminal.red("hi"), 10)`
pads to 10 visible columns, however many color codes there are.

## Moving the cursor

The terminal's **cursor** is where the next text appears. Normally it just
moves along as you print, but you can put it anywhere. This program draws
a progress bar that fills in place:

```lilac
using Standard
using Standard.Io
using Standard.Terminal as Terminal

main: function () nothing {
    Terminal.enter_alternate_screen()
    Terminal.hide_cursor()
    step: Int = 0
    loop if step <= 20 {
        Terminal.clear_screen()
        Terminal.move_to(2, 4)
        print("loading")
        Terminal.move_to(4, 4)
        print($"[{Terminal.pad(Terminal.green(String.repeating("#", step)), 20)}] {step * 5}%")
        Terminal.sleep(100)
        step += 1
    }
    Terminal.show_cursor()
    Terminal.leave_alternate_screen()
    print_line("done loading")
}
```

- `enter_alternate_screen()` switches to a second, blank screen. Full-screen
  programs (editors, games) draw there, and when they leave it, whatever
  the user had in the terminal before comes back untouched.
- `hide_cursor()` stops the blinking cursor from jumping around while we
  draw.
- `clear_screen()` blanks the screen; `move_to(row, column)` moves the
  cursor, counting from row 1, column 1 at the top left.
- `Terminal.sleep(100)` waits 100 milliseconds.

When the program is done, `done loading` is printed on the normal screen,
right after the command that ran it.

What if the program panics halfway, with the cursor hidden and the
alternate screen on? Lilac remembers each change to the terminal and puts
it back as the program exits, however it exits, so a crash never leaves
the user's terminal in a mess.

## Reading keys

`ask` and `read_line` wait for a whole line: nothing arrives until the
user presses Enter. A game needs each key the moment it's pressed. For
that, the terminal goes into **raw mode**:

```lilac,ignore
using Standard
using Standard.Io
using Standard.Terminal as Terminal

main: function () nothing {
    raw: Terminal.RawMode = Terminal.RawMode.enter() else -> why: Error {
        print_error_line($"needs a terminal: {why}")
        return
    }
    print_line("press keys; q quits")
    loop {
        event: Terminal.KeyEvent = raw.read_key() else {
            return
        }
        print_line($"you pressed {event}")
        if event.is_character('q') {
            break
        }
    }
}
```

```text
press keys; q quits
you pressed a
you pressed A
you pressed Up
you pressed Ctrl+c
you pressed q
```

`RawMode.enter()` fails when there's no terminal to read from (the input
is a file, say). While `raw` is alive, `read_key()` waits for one key and
gives back a `KeyEvent`; it fails when the input ends. When `raw` drops,
at the end of `main`, the terminal goes back to normal.

A `KeyEvent` has the `key` (an either: `.Character(c)`, `.Enter`, `.Tab`,
`.Backspace`, `.Escape`, `.Up`, `.Down`, `.Left`, `.Right`, `.Home`,
`.End`, `.Delete`, `.Function(n)` for F1 to F12 and more) and which of Ctrl, Alt and Shift were
held. `is_character('q')` is a quick test for one plain character.

Notice Ctrl+C: in raw mode it's just a key, and doesn't stop the program.
That's why the program needs its own way out.

## A canvas to draw on

Clearing the screen and redrawing everything for each step, as the
progress bar does, flickers once there's much on screen. `Terminal.Canvas`
does better: you draw a whole frame into it, and `show()` sends only the
parts of the screen that changed since the last frame.

`Canvas.open()` sets everything up at once: the alternate screen, a hidden
cursor and raw mode. When the canvas drops, all of it is undone.

Here's a small game. A ball bounces around the screen; move the paddle
along the bottom with the arrow keys to keep it in play.

```lilac
using Standard
using Standard.Io
using Standard.Terminal as Terminal

Ball: structure {
    x: Int
    y: Int
    dx: Int
    dy: Int
}

play: function () score: Int else error: Error {
    canvas: Terminal.Canvas = Terminal.Canvas.open() else -> why: Error {
        error = why
        fail
    }
    ball: Ball { x = 5, y = 2, dx = 1, dy = 1 }
    paddle: Int = 10
    score = 0
    loop {
        if canvas.key() -> event: Terminal.KeyEvent {
            match event.key {
                .Left => paddle -= 3
                .Right => paddle += 3
                .Escape => return
            }
        }
        width: Int = canvas.get_width()
        height: Int = canvas.get_height()
        ball.x += ball.dx
        ball.y += ball.dy
        if ball.x <= 0 or ball.x >= width - 1 {
            ball.dx = -ball.dx
        }
        if ball.y <= 1 {
            ball.dy = -ball.dy
        }
        if ball.y >= height - 2 {
            if ball.x >= paddle and ball.x < paddle + 8 {
                score += 1
                ball.dy = -ball.dy
            } else {
                return
            }
        }
        canvas.clear()
        canvas.write(0, 0, $"score: {score}   arrows move, Esc quits")
        canvas.set_style(Terminal.Style.new().yellow().bold())
        canvas.write(ball.x, ball.y, "O")
        canvas.set_style(Terminal.Style.new().cyan())
        canvas.write(paddle, height - 1, "========")
        canvas.reset_style()
        canvas.show()
        canvas.next_frame(20)
    }
}

main: function () nothing {
    score: Int = play() else -> why: Error {
        print_error_line($"this game needs a terminal: {why}")
        return
    }
    print_line($"game over: {score} points")
}
```

The game is one loop, and each time around is one **frame**:

1. **Input.** `canvas.key()` gives a key if one was pressed since the
   last frame, and fails at once if none was; it never waits. That's what
   lets the ball keep moving while you don't press anything.
2. **Update.** Move the ball, bounce it off the walls and the top, and
   check whether it reached the bottom over the paddle.
3. **Draw.** `clear()` blanks the canvas, `write(x, y, text)` puts text at
   a column and row (counting from 0), and `set_style` picks the style for
   what's written next. `show()` puts the frame on the screen.
4. **Wait.** `next_frame(20)` waits until it's time for the next frame,
   20 times a second, however long this frame took to draw.

`play` returns its score. Its `canvas` drops as `play` returns, which
restores the terminal, so by the time `main` prints the score it appears
on the normal screen. Ctrl+C still works on a canvas: it ends the program
(with the terminal restored).

The canvas has more: `box` draws a frame of lines, `fill` fills an area,
and `set_pixel(x, y, color)` treats each character cell as two square
pixels, one above the other, for simple graphics.

Some ideas to try: speed the ball up as the score grows; add a second
ball; draw a `box` around the playing field.

## Summary

- `Terminal.red(text)` and friends color text; a `Style` combines colors
  and effects, and can be a constant.
- Color appears only on terminals that show it; files and pipes get plain
  text.
- `pad`, `truncate` and `width` measure in screen columns.
- `clear_screen`, `move_to`, `hide_cursor` and the alternate screen draw
  anywhere on the screen; Lilac restores the terminal when the program
  exits.
- `RawMode` reads keys one at a time.
- `Canvas` draws whole frames and shows only what changed.
