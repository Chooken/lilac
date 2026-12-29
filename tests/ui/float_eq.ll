; ModuleID = 'lilac'
source_filename = "lilac"
target datalayout = "e-m:e-p270:32:32-p271:32:32-p272:64:64-i64:64-i128:128-f80:128-n8:16:32:64-S128"
target triple = "x86_64-unknown-none"

; Function Attrs: alwaysinline noredzone
define i8 @.root.f(float %in0, float %in1) #0 {
entry:
  %0 = bitcast float %in0 to i32
  %1 = bitcast float %in1 to i32
  %2 = icmp eq i32 %0, %1
  %3 = zext i1 %2 to i8
  ret i8 %3
}

; Function Attrs: noredzone
define void @.root.main() #1 {
entry:
  ret void
}

attributes #0 = { alwaysinline noredzone }
attributes #1 = { noredzone }
