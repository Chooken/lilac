; ModuleID = 'lilac'
source_filename = "lilac"
target datalayout = "e-m:e-p270:32:32-p271:32:32-p272:64:64-i64:64-i128:128-f80:128-n8:16:32:64-S128"
target triple = "x86_64-unknown-none"

; Function Attrs: noredzone
define i32 @Object.get() #0 {
entry:
  ret i32 2
}

; Function Attrs: noredzone
define void @.root.main() #0 {
entry:
  %0 = call i32 @".root.gen[6Object]"()
  ret void
}

; Function Attrs: noredzone
define i32 @".root.gen[6Object]"() #0 {
entry:
  %0 = call i32 @Object.get()
  ret i32 %0
}

attributes #0 = { noredzone }
