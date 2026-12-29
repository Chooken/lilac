; ModuleID = 'lilac'
source_filename = "lilac"
target datalayout = "e-m:e-p270:32:32-p271:32:32-p272:64:64-i64:64-i128:128-f80:128-n8:16:32:64-S128"
target triple = "x86_64-unknown-none"

; Function Attrs: noredzone
define i16 @"@conversion(mEt)"(i32 %in0) #0 {
entry:
  %0 = trunc i32 %in0 to i16
  ret i16 %0
}

; Function Attrs: noredzone
define void @.root.run(i32 %in0) #0 {
entry:
  %0 = call i16 @"@conversion(mEt)"(i32 %in0)
  ret void
}

; Function Attrs: noredzone
define void @.root.main() #0 {
entry:
  call void @.root.run(i32 0)
  ret void
}

attributes #0 = { noredzone }
