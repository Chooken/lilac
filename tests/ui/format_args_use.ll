; ModuleID = 'lilac'
source_filename = "lilac"
target datalayout = "e-m:e-p270:32:32-p271:32:32-p272:64:64-i64:64-i128:128-f80:128-n8:16:32:64-S128"
target triple = "x86_64-unknown-none"

@c0 = private unnamed_addr constant [3 x i8] c"xy\00"
@c1 = private unnamed_addr constant [33 x i8] c"format piece index out of bounds\00", align 16
@c2 = private unnamed_addr constant [41 x i8] c"  at main (format_args_use.lilac:14:27)\0A\00", align 16
@c3 = private unnamed_addr constant [32 x i8] c"format hole index out of bounds\00", align 16
@c4 = private unnamed_addr constant [40 x i8] c"  at main (format_args_use.lilac:15:5)\0A\00", align 16
@.lilac.panic.head = private unnamed_addr constant [8 x i8] c"panic: \00"
@.lilac.panic.newline = private unnamed_addr constant [2 x i8] c"\0A\00"
@.lilac.panic.elided = private unnamed_addr constant [7 x i8] c"  ...\0A\00"
@.lilac.panic.no_trace = private unnamed_addr constant [56 x i8] c"  (stack trace disabled; build with --stack-traces=on)\0A\00", align 16
@.lilac.panic.nested = private unnamed_addr constant [38 x i8] c"\0Apanic while writing a panic message\0A\00", align 16
@.lilac.trace_head.slot = internal global ptr null
@.lilac.panic_depth.slot = internal global i64 0
@0 = private unnamed_addr constant [1 x i8] c"a"
@1 = private unnamed_addr constant [1 x i8] c"b"
@fmt0 = private unnamed_addr constant <{ i64, i64, ptr, ptr, i64, ptr, ptr }> <{ i64 1, i64 1, ptr @0, ptr @"@format(ReR3OutE)", i64 1, ptr @1, ptr null }>, align 8

; Function Attrs: cold noreturn nounwind memory(inaccessiblemem: write)
declare void @llvm.trap() #0

; Function Attrs: noredzone
define void @.lilac.abort() #1 {
entry:
  call void @llvm.trap()
  unreachable
}

; Function Attrs: alwaysinline noredzone
define ptr @.lilac.trace_head() #2 {
entry:
  ret ptr @.lilac.trace_head.slot
}

; Function Attrs: alwaysinline noredzone
define ptr @.lilac.panic_depth() #2 {
entry:
  ret ptr @.lilac.panic_depth.slot
}

; Function Attrs: noredzone
define void @"@format(ReR3OutE)"(ptr %in0, ptr %in1) #1 {
entry:
  %tmp.1 = alloca [16 x i8], align 8
  %tmp.2 = alloca i64, align 8
  store i64 0, ptr %tmp.2, align 8
  %0 = load ptr, ptr %in1, align 8
  %1 = load i64, ptr %0, align 8
  %2 = load ptr, ptr %in0, align 8
  call void @llvm.memcpy.p0.p0.i64(ptr align 8 %tmp.1, ptr align 8 %2, i64 16, i1 false)
  call void @.lilac.byte_buffer_len(ptr %tmp.1, ptr %tmp.2)
  %3 = load i64, ptr %tmp.2, align 8
  %4 = add i64 %1, %3
  %5 = load ptr, ptr %in1, align 8
  store i64 %4, ptr %5, align 8
  ret void
}

; Function Attrs: noredzone
define void @.root.main() #1 {
entry:
  %value.i = alloca ptr, align 8
  %0 = alloca [8 x i8], align 8
  %part = alloca [16 x i8], align 8
  %out = alloca [8 x i8], align 8
  store i64 0, ptr %out, align 8
  %tmp.9 = alloca [16 x i8], align 8
  store i64 0, ptr %tmp.9, align 8
  %1 = getelementptr inbounds i8, ptr %tmp.9, i64 8
  store i64 0, ptr %1, align 8
  %tmp.10 = alloca [16 x i8], align 8
  store i64 0, ptr %tmp.10, align 8
  %2 = getelementptr inbounds i8, ptr %tmp.10, i64 8
  store i64 0, ptr %2, align 8
  %tmp.14 = alloca ptr, align 8
  store ptr null, ptr %tmp.14, align 8
  %tmp.16 = alloca [16 x i8], align 8
  store i64 0, ptr %tmp.16, align 8
  %3 = getelementptr inbounds i8, ptr %tmp.16, i64 8
  store i64 0, ptr %3, align 8
  %tmp.17 = alloca [16 x i8], align 8
  store i64 0, ptr %tmp.17, align 8
  %4 = getelementptr inbounds i8, ptr %tmp.17, i64 8
  store i64 0, ptr %4, align 8
  store i64 2, ptr %part, align 8
  %tmp.1.sroa.3.0.part.sroa_idx = getelementptr inbounds i8, ptr %part, i64 8
  store i64 ptrtoint (ptr @c0 to i64), ptr %tmp.1.sroa.3.0.part.sroa_idx, align 8
  store i64 0, ptr %out, align 8
  store ptr %part, ptr %0, align 8
  %5 = ptrtoint ptr %0 to i64
  %6 = inttoptr i64 ptrtoint (ptr @fmt0 to i64) to ptr
  %7 = load i64, ptr %6, align 8
  %8 = inttoptr i64 ptrtoint (ptr @fmt0 to i64) to ptr
  %9 = load i64, ptr %8, align 8
  %10 = icmp ult i64 %9, 0
  %11 = zext i1 %10 to i8
  %12 = icmp ne i8 %11, 0
  br i1 %12, label %l.2, label %l.1

l.2:                                              ; preds = %entry
  %13 = getelementptr inbounds i8, ptr %tmp.9, i64 8
  store ptr @c1, ptr %13, align 8
  store i64 32, ptr %tmp.9, align 8
  %14 = getelementptr inbounds i8, ptr %tmp.10, i64 8
  store ptr @c2, ptr %14, align 8
  store i64 40, ptr %tmp.10, align 8
  call void @.lilac.panic(ptr %tmp.9, ptr %tmp.10)
  unreachable

l.1:                                              ; preds = %entry
  %15 = inttoptr i64 ptrtoint (ptr @fmt0 to i64) to ptr
  %16 = mul i64 0, 24
  %17 = add i64 %16, 8
  %18 = getelementptr i8, ptr %15, i64 %17
  %tmp.11.sroa.0.0.copyload = load i64, ptr %18, align 8
  %tmp.11.sroa.3.0..sroa_idx = getelementptr inbounds i8, ptr %18, i64 8
  %tmp.11.sroa.3.0.copyload = load i64, ptr %tmp.11.sroa.3.0..sroa_idx, align 8
  store ptr %out, ptr %tmp.14, align 8
  %19 = inttoptr i64 ptrtoint (ptr @fmt0 to i64) to ptr
  %20 = load i64, ptr %19, align 8
  %21 = icmp ult i64 0, %20
  %22 = zext i1 %21 to i8
  %23 = icmp ne i8 %22, 0
  br i1 %23, label %l.3, label %l.4

l.4:                                              ; preds = %l.1
  %24 = getelementptr inbounds i8, ptr %tmp.16, i64 8
  store ptr @c3, ptr %24, align 8
  store i64 31, ptr %tmp.16, align 8
  %25 = getelementptr inbounds i8, ptr %tmp.17, i64 8
  store ptr @c4, ptr %25, align 8
  store i64 39, ptr %tmp.17, align 8
  call void @.lilac.panic(ptr %tmp.16, ptr %tmp.17)
  unreachable

l.3:                                              ; preds = %l.1
  call void @llvm.lifetime.start.p0(i64 8, ptr %value.i)
  %26 = inttoptr i64 ptrtoint (ptr @fmt0 to i64) to ptr
  %27 = mul i64 0, 24
  %28 = add i64 %27, 24
  %29 = getelementptr i8, ptr %26, i64 %28
  %30 = inttoptr i64 %5 to ptr
  %31 = mul i64 0, 8
  %32 = getelementptr i8, ptr %30, i64 %31
  %33 = load ptr, ptr %29, align 8
  %34 = load ptr, ptr %32, align 8
  store ptr %34, ptr %value.i, align 8
  call void %33(ptr %value.i, ptr %tmp.14)
  call void @llvm.lifetime.end.p0(i64 8, ptr %value.i)
  ret void
}

; Function Attrs: noredzone
define void @.lilac.byte_buffer_len(ptr %in0, ptr %out0) #1 {
entry:
  %0 = load i64, ptr %in0, align 8
  store i64 %0, ptr %out0, align 8
  ret void
}

; Function Attrs: alwaysinline noredzone
define void @.lilac.format_args_holes(ptr %in0, ptr %out0) #2 {
entry:
  %0 = load ptr, ptr %in0, align 8
  %1 = load i64, ptr %0, align 8
  store i64 %1, ptr %out0, align 8
  ret void
}

; Function Attrs: alwaysinline noredzone
define void @.lilac.format_args_piece(ptr %in0, ptr %in1, ptr %out0) #2 {
entry:
  %0 = load ptr, ptr %in0, align 8
  %1 = load i64, ptr %in1, align 8
  %2 = mul i64 %1, 24
  %3 = add i64 %2, 8
  %4 = getelementptr i8, ptr %0, i64 %3
  call void @llvm.memcpy.p0.p0.i64(ptr align 8 %out0, ptr align 8 %4, i64 16, i1 false)
  ret void
}

; Function Attrs: alwaysinline noredzone
define void @.lilac.format_args_hole(ptr %in0, ptr %in1, ptr %in2) #2 {
entry:
  %0 = load ptr, ptr %in0, align 8
  %1 = load i64, ptr %in1, align 8
  %2 = mul i64 %1, 24
  %3 = add i64 %2, 24
  %4 = getelementptr i8, ptr %0, i64 %3
  %5 = getelementptr inbounds i8, ptr %in0, i64 8
  %6 = load ptr, ptr %5, align 8
  %7 = load i64, ptr %in1, align 8
  %8 = mul i64 %7, 8
  %9 = add i64 %8, 0
  %10 = getelementptr i8, ptr %6, i64 %9
  %11 = load ptr, ptr %4, align 8
  %value = alloca ptr, align 8
  %12 = load ptr, ptr %10, align 8
  store ptr %12, ptr %value, align 8
  call void %11(ptr %value, ptr %in2)
  ret void
}

declare void @.lilac.exit(ptr)

declare void @.lilac.compiler_print(ptr)

; Function Attrs: noredzone
define void @.lilac.panic(ptr %in0, ptr %in1) #1 {
entry:
  %text = alloca [16 x i8], align 8
  store i64 0, ptr %text, align 8
  %0 = getelementptr inbounds i8, ptr %text, i64 8
  store i64 0, ptr %0, align 8
  %1 = load i64, ptr @.lilac.panic_depth.slot, align 8
  %2 = add i64 %1, 1
  store i64 %2, ptr @.lilac.panic_depth.slot, align 8
  %3 = icmp eq i64 %1, 0
  %4 = zext i1 %3 to i8
  %5 = icmp ne i8 %4, 0
  br i1 %5, label %start, label %again

again:                                            ; preds = %entry
  %6 = load i64, ptr @.lilac.panic_depth.slot, align 8
  %7 = icmp eq i64 %6, 2
  %8 = zext i1 %7 to i8
  %9 = icmp ne i8 %8, 0
  br i1 %9, label %nested, label %broken

nested:                                           ; preds = %again
  %10 = getelementptr inbounds i8, ptr %text, i64 8
  store ptr @.lilac.panic.nested, ptr %10, align 8
  store i64 37, ptr %text, align 8
  call void @.lilac.compiler_print(ptr %text)
  br label %exit

broken:                                           ; preds = %again
  call void @.lilac.abort()
  unreachable

start:                                            ; preds = %entry
  %11 = getelementptr inbounds i8, ptr %text, i64 8
  store ptr @.lilac.panic.head, ptr %11, align 8
  store i64 7, ptr %text, align 8
  call void @.lilac.compiler_print(ptr %text)
  call void @.lilac.compiler_print(ptr %in0)
  %12 = getelementptr inbounds i8, ptr %text, i64 8
  store ptr @.lilac.panic.newline, ptr %12, align 8
  store i64 1, ptr %text, align 8
  call void @.lilac.compiler_print(ptr %text)
  %13 = load ptr, ptr @.lilac.trace_head.slot, align 8
  %14 = ptrtoint ptr %13 to i64
  %15 = icmp eq i64 %14, 0
  %16 = zext i1 %15 to i8
  %17 = icmp ne i8 %16, 0
  br i1 %17, label %untraced, label %walk

untraced:                                         ; preds = %start
  call void @.lilac.compiler_print(ptr %in1)
  %18 = getelementptr inbounds i8, ptr %text, i64 8
  store ptr @.lilac.panic.no_trace, ptr %18, align 8
  store i64 55, ptr %text, align 8
  call void @.lilac.compiler_print(ptr %text)
  br label %exit

walk:                                             ; preds = %print, %start
  %frame.0 = phi ptr [ %13, %start ], [ %27, %print ]
  %count.0 = phi i64 [ 0, %start ], [ %28, %print ]
  %19 = ptrtoint ptr %frame.0 to i64
  %20 = icmp eq i64 %19, 0
  %21 = zext i1 %20 to i8
  %22 = icmp ne i8 %21, 0
  br i1 %22, label %exit, label %check

check:                                            ; preds = %walk
  %23 = icmp eq i64 %count.0, 128
  %24 = zext i1 %23 to i8
  %25 = icmp ne i8 %24, 0
  br i1 %25, label %elided, label %print

print:                                            ; preds = %check
  %26 = getelementptr inbounds i8, ptr %frame.0, i64 8
  call void @llvm.memcpy.p0.p0.i64(ptr align 8 %text, ptr align 8 %26, i64 16, i1 false)
  call void @.lilac.compiler_print(ptr %text)
  %27 = load ptr, ptr %frame.0, align 8
  %28 = add i64 %count.0, 1
  br label %walk

elided:                                           ; preds = %check
  %29 = getelementptr inbounds i8, ptr %text, i64 8
  store ptr @.lilac.panic.elided, ptr %29, align 8
  store i64 6, ptr %text, align 8
  call void @.lilac.compiler_print(ptr %text)
  br label %exit

exit:                                             ; preds = %elided, %walk, %untraced, %nested
  %code = alloca i32, align 4
  store i32 101, ptr %code, align 4
  call void @.lilac.exit(ptr %code)
  call void @.lilac.abort()
  unreachable
}

; Function Attrs: nocallback nofree nounwind willreturn memory(argmem: readwrite)
declare void @llvm.memcpy.p0.p0.i64(ptr noalias nocapture writeonly, ptr noalias nocapture readonly, i64, i1 immarg) #3

; Function Attrs: nocallback nofree nosync nounwind willreturn memory(argmem: readwrite)
declare void @llvm.lifetime.start.p0(i64 immarg, ptr nocapture) #4

; Function Attrs: nocallback nofree nosync nounwind willreturn memory(argmem: readwrite)
declare void @llvm.lifetime.end.p0(i64 immarg, ptr nocapture) #4

attributes #0 = { cold noreturn nounwind memory(inaccessiblemem: write) }
attributes #1 = { noredzone }
attributes #2 = { alwaysinline noredzone }
attributes #3 = { nocallback nofree nounwind willreturn memory(argmem: readwrite) }
attributes #4 = { nocallback nofree nosync nounwind willreturn memory(argmem: readwrite) }
