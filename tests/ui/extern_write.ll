; ModuleID = 'lilac'
source_filename = "lilac"
target datalayout = "e-m:e-p270:32:32-p271:32:32-p272:64:64-i64:64-i128:128-f80:128-n8:16:32:64-S128"
target triple = "x86_64-unknown-none"

@c0 = private unnamed_addr constant [4 x i8] c"hi\0A\00"

declare i64 @write(i32, ptr, i64)

; Function Attrs: noredzone
define void @.root.main() #0 {
entry:
  %0 = inttoptr i64 ptrtoint (ptr @c0 to i64) to ptr
  %1 = call ptr @.lilac.byte_buffer_ptr(i64 3, ptr %0)
  %2 = inttoptr i64 ptrtoint (ptr @c0 to i64) to ptr
  %3 = call i64 @.lilac.byte_buffer_len(i64 3, ptr %2)
  %4 = call i64 @write(i32 1, ptr %1, i64 %3)
  ret void
}

; Function Attrs: noredzone
define ptr @.lilac.byte_buffer_ptr(i64 %in0, ptr %in01) #0 {
entry:
  ret ptr %in01
}

; Function Attrs: noredzone
define i64 @.lilac.byte_buffer_len(i64 %in0, ptr %in01) #0 {
entry:
  ret i64 %in0
}

; Function Attrs: nocallback nofree nounwind willreturn memory(argmem: readwrite)
declare void @llvm.memcpy.p0.p0.i64(ptr noalias nocapture writeonly, ptr noalias nocapture readonly, i64, i1 immarg) #1

attributes #0 = { noredzone }
attributes #1 = { nocallback nofree nounwind willreturn memory(argmem: readwrite) }
