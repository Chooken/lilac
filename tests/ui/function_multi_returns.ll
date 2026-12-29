; ModuleID = 'lilac'
source_filename = "lilac"
target datalayout = "e-m:e-p270:32:32-p271:32:32-p272:64:64-i64:64-i128:128-f80:128-n8:16:32:64-S128"
target triple = "x86_64-unknown-none"

; Function Attrs: noredzone
define void @.root.main() #0 {
entry:
  %0 = call { i32, i32 } @.root.get_multi()
  %1 = extractvalue { i32, i32 } %0, 0
  %2 = extractvalue { i32, i32 } %0, 1
  ret void
}

; Function Attrs: noredzone
define { i32, i32 } @.root.get_multi() #0 {
entry:
  %mrv = insertvalue { i32, i32 } poison, i32 1, 0
  %mrv1 = insertvalue { i32, i32 } %mrv, i32 2, 1
  ret { i32, i32 } %mrv1
}

attributes #0 = { noredzone }
