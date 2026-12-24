# ObjC

Apple's Objective-C runtime from Lilac: objects whose owners Lilac counts, messages,
classes made at run time, and blocks. It is what `Mobile` will reach an iPhone's
services through, and works for any other class of Apple's.

```lilac
_pool: ObjC.AutoreleasePool = ObjC.AutoreleasePool.new()
now: ObjC.Object = ObjC.class("NSDate").ask("date") else {
    return
}
print_line($"{now}")
```

On macOS, `ObjC.load_framework("Foundation")` comes first; on an iPhone, the
framework goes in `[ios] frameworks`.

Nothing checks a message against the method it names: a wrong one ends the
program. A method with parameters that no `tell` or `ask` has can be called through
`ObjC.Raw.objc_msgSend`, as the type of that method.

`lilac test` in `tests` runs its tests, on a Mac.
