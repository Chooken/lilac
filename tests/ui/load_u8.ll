; ModuleID = 'lilac'
source_filename = "lilac"
target datalayout = "e-m:e-p270:32:32-p271:32:32-p272:64:64-i64:64-i128:128-f80:128-n8:16:32:64-S128"
target triple = "x86_64-unknown-none"

@c0 = private unnamed_addr constant [6 x i8] c"hello\00"

; Function Attrs: noredzone
define void @.root.main() #0 {
entry:
  %cell = alloca i8, align 1
  %0 = inttoptr i64 ptrtoint (ptr @c0 to i64) to ptr
  %1 = call ptr @.lilac.byte_buffer_ptr(i64 5, ptr %0)
  %2 = call i8 @.lilac.load_u8(ptr %1, i64 0)
  store i8 0, ptr %cell, align 1
  call void @.lilac.store_u8(ptr %cell, i64 0, i8 %2)
  %3 = call i8 @.lilac.load_u8(ptr %cell, i64 0)
  ret void
}

; Function Attrs: noredzone
define ptr @.lilac.byte_buffer_ptr(i64 %in0, ptr %in01) #0 {
entry:
  ret ptr %in01
}

; Function Attrs: noredzone
define i8 @.lilac.load_u8(ptr %in0, i64 %in1) #0 {
entry:
  %0 = getelementptr i8, ptr %in0, i64 %in1
  %1 = load i8, ptr %0, align 1
  ret i8 %1
}

; Function Attrs: noredzone
define void @.lilac.store_u8(ptr %in0, i64 %in1, i8 %in2) #0 {
entry:
  %0 = getelementptr i8, ptr %in0, i64 %in1
  store i8 %in2, ptr %0, align 1
  ret void
}

; Function Attrs: nocallback nofree nounwind willreturn memory(argmem: readwrite)
declare void @llvm.memcpy.p0.p0.i64(ptr noalias nocapture writeonly, ptr noalias nocapture readonly, i64, i1 immarg) #1

attributes #0 = { noredzone }
attributes #1 = { nocallback nofree nounwind willreturn memory(argmem: readwrite) }
