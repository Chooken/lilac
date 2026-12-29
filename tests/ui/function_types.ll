; ModuleID = 'lilac'
source_filename = "lilac"
target datalayout = "e-m:e-p270:32:32-p271:32:32-p272:64:64-i64:64-i128:128-f80:128-n8:16:32:64-S128"
target triple = "x86_64-unknown-none"

; Function Attrs: noredzone
define void @.root.main() #0 {
entry:
  %tmp.1 = alloca i32, align 4
  store i32 0, ptr %tmp.1, align 4
  %tmp.3 = alloca i32, align 4
  %tmp.4 = alloca i32, align 4
  store i32 0, ptr %tmp.4, align 4
  %tmp.6 = alloca i32, align 4
  store i32 0, ptr %tmp.3, align 4
  call void @.root.addOne(ptr %tmp.3, ptr %tmp.1)
  %0 = load i32, ptr %tmp.1, align 4
  store i32 %0, ptr %tmp.6, align 4
  call void @.root.addTwo(ptr %tmp.6, ptr %tmp.4)
  %1 = load i32, ptr %tmp.4, align 4
  ret void
}

; Function Attrs: noredzone
define void @.root.addOne(ptr %in0, ptr %out0) #0 {
entry:
  store i32 0, ptr %out0, align 4
  %0 = load i32, ptr %in0, align 4
  %1 = add i32 %0, 1
  store i32 %1, ptr %out0, align 4
  ret void
}

; Function Attrs: noredzone
define void @.root.addTwo(ptr %in0, ptr %out0) #0 {
entry:
  store i32 0, ptr %out0, align 4
  %0 = load i32, ptr %in0, align 4
  %1 = add i32 %0, 2
  store i32 %1, ptr %out0, align 4
  ret void
}

attributes #0 = { noredzone }
