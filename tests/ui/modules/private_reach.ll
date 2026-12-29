; ModuleID = 'lilac'
source_filename = "lilac"
target datalayout = "e-m:e-p270:32:32-p271:32:32-p272:64:64-i64:64-i128:128-f80:128-n8:16:32:64-S128"
target triple = "x86_64-unknown-none"

; Function Attrs: noredzone
define void @.root.root_bump(ptr %in0) #0 {
entry:
  call void @.lilac.store_u8(ptr %in0, i64 0, i8 1)
  ret void
}

; Function Attrs: noredzone
define void @.root.main() #0 {
entry:
  %cell = alloca i8, align 1
  store i8 0, ptr %cell, align 1
  call void @util.write_byte(ptr %cell)
  ret void
}

; Function Attrs: noredzone
define void @util.secret(ptr %in0) #0 {
entry:
  call void @.lilac.store_u8(ptr %in0, i64 0, i8 9)
  ret void
}

; Function Attrs: noredzone
define void @util.write_byte(ptr %in0) #0 {
entry:
  call void @.root.root_bump(ptr %in0)
  call void @util.secret(ptr %in0)
  ret void
}

; Function Attrs: noredzone
define void @.lilac.store_u8(ptr %in0, i64 %in1, i8 %in2) #0 {
entry:
  %0 = getelementptr i8, ptr %in0, i64 %in1
  store i8 %in2, ptr %0, align 1
  ret void
}

attributes #0 = { noredzone }
