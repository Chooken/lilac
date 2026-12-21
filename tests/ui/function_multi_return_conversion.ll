; ModuleID = 'lilac'
source_filename = "lilac"
target datalayout = "e-m:e-p270:32:32-p271:32:32-p272:64:64-i64:64-i128:128-f80:128-n8:16:32:64-S128"
target triple = "x86_64-unknown-none"

; Function Attrs: noredzone
define void @"@conversion(mEh)"(ptr %in0, ptr %out0) #0 {
entry:
  store i8 0, ptr %out0, align 1
  %0 = load i32, ptr %in0, align 4
  %1 = trunc i32 %0 to i8
  store i8 %1, ptr %out0, align 1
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

; Function Attrs: noredzone
define void @.root.main() #0 {
entry:
  %l.0 = alloca i32, align 4
  store i32 0, ptr %l.0, align 4
  %l.1 = alloca i32, align 4
  store i32 0, ptr %l.1, align 4
  %condition = alloca i8, align 1
  store i8 0, ptr %condition, align 1
  %tmp.1 = alloca i8, align 1
  store i8 0, ptr %tmp.1, align 1
  %tmp.2 = alloca i32, align 4
  store i32 0, ptr %tmp.2, align 4
  %return_val = alloca i32, align 4
  store i32 0, ptr %return_val, align 4
  call void @.root.get_multi(ptr %l.0, ptr %l.1)
  %0 = load i32, ptr %l.0, align 4
  store i32 %0, ptr %tmp.2, align 4
  call void @"@conversion(mEh)"(ptr %tmp.2, ptr %tmp.1)
  %1 = load i8, ptr %tmp.1, align 1
  store i8 %1, ptr %condition, align 1
  %2 = load i32, ptr %l.1, align 4
  store i32 %2, ptr %return_val, align 4
  ret void
}

attributes #0 = { noredzone }
