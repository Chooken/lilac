; ModuleID = 'lilac'
source_filename = "lilac"
target datalayout = "e-m:e-p270:32:32-p271:32:32-p272:64:64-i64:64-i128:128-f80:128-n8:16:32:64-S128"
target triple = "x86_64-unknown-none"

@c0 = private unnamed_addr constant [3 x i8] c"AB\00"

; Function Attrs: noredzone
define i64 @.root.parse(i64 %in0, ptr %in01) #0 {
entry:
  %0 = call i64 @.lilac.byte_buffer_len(i64 %in0, ptr %in01)
  %1 = call ptr @.lilac.byte_buffer_ptr(i64 %in0, ptr %in01)
  br label %l.1

l.1:                                              ; preds = %l.5, %entry
  %acc.0 = phi i64 [ 0, %entry ], [ %7, %l.5 ]
  %i.0 = phi i64 [ 0, %entry ], [ %8, %l.5 ]
  %2 = icmp slt i64 %i.0, %0
  %3 = zext i1 %2 to i8
  %4 = icmp ne i8 %3, 0
  br i1 %4, label %l.3, label %l.4

l.3:                                              ; preds = %l.1
  %5 = call i8 @.lilac.load_u8(ptr %1, i64 %i.0)
  %6 = zext i8 %5 to i64
  %7 = add i64 %acc.0, %6
  %8 = add i64 %i.0, 1
  br label %l.5

l.4:                                              ; preds = %l.1
  br label %l.2

l.5:                                              ; preds = %l.3
  br label %l.1

l.2:                                              ; preds = %l.4
  ret i64 %acc.0
}

; Function Attrs: noredzone
define void @.root.main() #0 {
entry:
  %0 = inttoptr i64 ptrtoint (ptr @c0 to i64) to ptr
  %1 = call i64 @.root.parse(i64 2, ptr %0)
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

; Function Attrs: noredzone
define i8 @.lilac.load_u8(ptr %in0, i64 %in1) #0 {
entry:
  %0 = getelementptr i8, ptr %in0, i64 %in1
  %1 = load i8, ptr %0, align 1
  ret i8 %1
}

; Function Attrs: nocallback nofree nounwind willreturn memory(argmem: readwrite)
declare void @llvm.memcpy.p0.p0.i64(ptr noalias nocapture writeonly, ptr noalias nocapture readonly, i64, i1 immarg) #1

attributes #0 = { noredzone }
attributes #1 = { nocallback nofree nounwind willreturn memory(argmem: readwrite) }
