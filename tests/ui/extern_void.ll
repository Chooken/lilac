; ModuleID = 'lilac'
source_filename = "lilac"
target datalayout = "e-m:e-p270:32:32-p271:32:32-p272:64:64-i64:64-i128:128-f80:128-n8:16:32:64-S128"
target triple = "x86_64-unknown-none"

declare void @srand(i32)

; Function Attrs: noredzone
define void @.root.main() #0 {
entry:
  call void @srand(i32 1)
  ret void
}

attributes #0 = { noredzone }
