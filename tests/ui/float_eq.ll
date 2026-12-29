; ModuleID = 'lilac'
source_filename = "lilac"
target datalayout = "e-m:e-p270:32:32-p271:32:32-p272:64:64-i64:64-i128:128-f80:128-n8:16:32:64-S128"
target triple = "x86_64-unknown-none"

; Function Attrs: alwaysinline noredzone
define void @.root.f(ptr %in0, ptr %in1, ptr %out0) #0 {
entry:
  store i8 0, ptr %out0, align 1
  %0 = load float, ptr %in0, align 4
  %1 = load float, ptr %in1, align 4
  %2 = bitcast float %0 to i32
  %3 = bitcast float %1 to i32
  %4 = icmp eq i32 %2, %3
  %5 = zext i1 %4 to i8
  store i8 %5, ptr %out0, align 1
  ret void
}

; Function Attrs: noredzone
define void @.root.main() #1 {
entry:
  %0 = bitcast float 5.250000e+00 to i32
  %1 = bitcast float 5.250000e+00 to i32
  %2 = icmp eq i32 %0, %1
  %3 = zext i1 %2 to i8
  ret void
}

attributes #0 = { alwaysinline noredzone }
attributes #1 = { noredzone }
