; ModuleID = 'lilac'
source_filename = "lilac"
target datalayout = "e-m:e-p270:32:32-p271:32:32-p272:64:64-i64:64-i128:128-f80:128-n8:16:32:64-S128"
target triple = "x86_64-unknown-none"

; Function Attrs: noredzone
define void @.root.main() #0 {
entry:
  %condition = alloca i32, align 4
  store i32 0, ptr %condition, align 4
  %result = alloca i32, align 4
  store i32 0, ptr %result, align 4
  call void @.root.get_multi(ptr %condition, ptr %result)
  ret void
}

; Function Attrs: noredzone
define void @.root.get_multi(ptr %out0, ptr %out1) #0 {
entry:
  store i32 0, ptr %out0, align 4
  store i32 0, ptr %out1, align 4
  store i32 1, ptr %out0, align 4
  store i32 2, ptr %out1, align 4
  ret void
}

attributes #0 = { noredzone }
