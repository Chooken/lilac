; ModuleID = 'lilac'
source_filename = "lilac"
target datalayout = "e-m:e-p270:32:32-p271:32:32-p272:64:64-i64:64-i128:128-f80:128-n8:16:32:64-S128"
target triple = "x86_64-unknown-none"

declare ptr @malloc(i64)

declare void @free(ptr)

; Function Attrs: noredzone
define void @.root.main() #0 {
entry:
  %0 = call ptr @malloc(i64 16)
  call void @free(ptr %0)
  ret void
}

attributes #0 = { noredzone }
