; ModuleID = 'lilac'
source_filename = "lilac"
target datalayout = "e-m:e-p270:32:32-p271:32:32-p272:64:64-i64:64-i128:128-f80:128-n8:16:32:64-S128"
target triple = "x86_64-unknown-none"

; Function Attrs: alwaysinline noredzone
define i32 @.root.addOne(i32 %in0) #0 {
entry:
  %0 = add i32 %in0, 1
  ret i32 %0
}

; Function Attrs: noredzone
define void @.root.main() #1 {
entry:
  ret void
}

attributes #0 = { alwaysinline noredzone }
attributes #1 = { noredzone }
