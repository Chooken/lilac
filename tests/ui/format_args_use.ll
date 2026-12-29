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
  %0 = load i64, ptr %in1, align 8
  %tmp.1.sroa.0.0.copyload = load i64, ptr %in0, align 8
  %tmp.1.sroa.2.0..sroa_idx = getelementptr inbounds i8, ptr %in0, i64 8
  %tmp.1.sroa.2.0.copyload = load ptr, ptr %tmp.1.sroa.2.0..sroa_idx, align 8
  %1 = call i64 @.lilac.byte_buffer_len(i64 %tmp.1.sroa.0.0.copyload, ptr %tmp.1.sroa.2.0.copyload)
  %2 = add i64 %0, %1
  store i64 %2, ptr %in1, align 8
  ret void
}

; Function Attrs: noredzone
define void @.root.main() #1 {
entry:
  %0 = alloca [8 x i8], align 8
  %part = alloca [16 x i8], align 8
  %out = alloca [8 x i8], align 8
  store i64 0, ptr %out, align 8
  store i64 2, ptr %part, align 8
  %tmp.1.sroa.3.0.part.sroa_idx = getelementptr inbounds i8, ptr %part, i64 8
  store i64 ptrtoint (ptr @c0 to i64), ptr %tmp.1.sroa.3.0.part.sroa_idx, align 8
  store i64 0, ptr %out, align 8
  store ptr %part, ptr %0, align 8
  %1 = ptrtoint ptr %0 to i64
  %2 = inttoptr i64 ptrtoint (ptr @fmt0 to i64) to ptr
  %3 = inttoptr i64 %1 to ptr
  %4 = load i64, ptr %2, align 8
  %5 = inttoptr i64 ptrtoint (ptr @fmt0 to i64) to ptr
  %6 = inttoptr i64 %1 to ptr
  %7 = load i64, ptr %5, align 8
  %8 = icmp ult i64 %7, 0
  %9 = zext i1 %8 to i8
  %10 = icmp ne i8 %9, 0
  br i1 %10, label %l.2, label %l.1

l.2:                                              ; preds = %entry
  %11 = inttoptr i64 ptrtoint (ptr @c1 to i64) to ptr
  %12 = inttoptr i64 ptrtoint (ptr @c2 to i64) to ptr
  call void @.lilac.panic(i64 32, ptr %11, i64 40, ptr %12)
  unreachable

l.1:                                              ; preds = %entry
  %13 = inttoptr i64 ptrtoint (ptr @fmt0 to i64) to ptr
  %14 = inttoptr i64 %1 to ptr
  %15 = getelementptr i8, ptr %13, i64 8
  %out.sroa.0.0.copyload.i = load i64, ptr %15, align 8
  %out.sroa.2.0.part.0..sroa_idx.i = getelementptr inbounds i8, ptr %15, i64 8
  %out.sroa.2.0.copyload.i = load ptr, ptr %out.sroa.2.0.part.0..sroa_idx.i, align 8
  %mrv.i = insertvalue { i64, ptr } poison, i64 %out.sroa.0.0.copyload.i, 0
  %mrv2.i = insertvalue { i64, ptr } %mrv.i, ptr %out.sroa.2.0.copyload.i, 1
  %16 = extractvalue { i64, ptr } %mrv2.i, 0
  %17 = extractvalue { i64, ptr } %mrv2.i, 1
  %18 = ptrtoint ptr %17 to i64
  %19 = inttoptr i64 ptrtoint (ptr @fmt0 to i64) to ptr
  %20 = inttoptr i64 %1 to ptr
  %21 = load i64, ptr %19, align 8
  %22 = icmp ult i64 0, %21
  %23 = zext i1 %22 to i8
  %24 = icmp ne i8 %23, 0
  br i1 %24, label %l.3, label %l.4

l.4:                                              ; preds = %l.1
  %25 = inttoptr i64 ptrtoint (ptr @c3 to i64) to ptr
  %26 = inttoptr i64 ptrtoint (ptr @c4 to i64) to ptr
  call void @.lilac.panic(i64 31, ptr %25, i64 39, ptr %26)
  unreachable

l.3:                                              ; preds = %l.1
  %27 = inttoptr i64 ptrtoint (ptr @fmt0 to i64) to ptr
  %28 = inttoptr i64 %1 to ptr
  %29 = getelementptr i8, ptr %27, i64 24
  %30 = load ptr, ptr %29, align 8
  %31 = load ptr, ptr %28, align 8
  call void %30(ptr %31, ptr %out)
  ret void
}

; Function Attrs: noredzone
define i64 @.lilac.byte_buffer_len(i64 %in0, ptr %in01) #1 {
entry:
  ret i64 %in0
}

; Function Attrs: alwaysinline noredzone
define i64 @.lilac.format_args_holes(ptr %in0, ptr %in01) #2 {
entry:
  %0 = load i64, ptr %in0, align 8
  ret i64 %0
}

; Function Attrs: alwaysinline noredzone
define { i64, ptr } @.lilac.format_args_piece(ptr %in0, ptr %in01, i64 %in1) #2 {
entry:
  %0 = mul i64 %in1, 24
  %1 = add i64 %0, 8
  %2 = getelementptr i8, ptr %in0, i64 %1
  %out.sroa.0.0.copyload = load i64, ptr %2, align 8
  %out.sroa.2.0.part.0..sroa_idx = getelementptr inbounds i8, ptr %2, i64 8
  %out.sroa.2.0.copyload = load ptr, ptr %out.sroa.2.0.part.0..sroa_idx, align 8
  %mrv = insertvalue { i64, ptr } poison, i64 %out.sroa.0.0.copyload, 0
  %mrv2 = insertvalue { i64, ptr } %mrv, ptr %out.sroa.2.0.copyload, 1
  ret { i64, ptr } %mrv2
}

; Function Attrs: alwaysinline noredzone
define void @.lilac.format_args_hole(ptr %in0, ptr %in01, i64 %in1, ptr %in2) #2 {
entry:
  %0 = mul i64 %in1, 24
  %1 = add i64 %0, 24
  %2 = getelementptr i8, ptr %in0, i64 %1
  %3 = mul i64 %in1, 8
  %4 = add i64 %3, 0
  %5 = getelementptr i8, ptr %in01, i64 %4
  %6 = load ptr, ptr %2, align 8
  %7 = load ptr, ptr %5, align 8
  call void %6(ptr %7, ptr %in2)
  ret void
}

declare void @.lilac.exit(i32)

declare void @.lilac.compiler_print(i64, ptr)

; Function Attrs: noredzone
define void @.lilac.panic(i64 %in0, ptr %in01, i64 %in1, ptr %in12) #1 {
entry:
  %0 = load i64, ptr @.lilac.panic_depth.slot, align 8
  %1 = add i64 %0, 1
  store i64 %1, ptr @.lilac.panic_depth.slot, align 8
  %2 = icmp eq i64 %0, 0
  %3 = zext i1 %2 to i8
  %4 = icmp ne i8 %3, 0
  br i1 %4, label %start, label %again

again:                                            ; preds = %entry
  %5 = load i64, ptr @.lilac.panic_depth.slot, align 8
  %6 = icmp eq i64 %5, 2
  %7 = zext i1 %6 to i8
  %8 = icmp ne i8 %7, 0
  br i1 %8, label %nested, label %broken

nested:                                           ; preds = %again
  %9 = inttoptr i64 ptrtoint (ptr @.lilac.panic.nested to i64) to ptr
  call void @.lilac.compiler_print(i64 37, ptr %9)
  br label %exit

broken:                                           ; preds = %again
  call void @.lilac.abort()
  unreachable

start:                                            ; preds = %entry
  %10 = inttoptr i64 ptrtoint (ptr @.lilac.panic.head to i64) to ptr
  call void @.lilac.compiler_print(i64 7, ptr %10)
  call void @.lilac.compiler_print(i64 %in0, ptr %in01)
  %11 = inttoptr i64 ptrtoint (ptr @.lilac.panic.newline to i64) to ptr
  call void @.lilac.compiler_print(i64 1, ptr %11)
  %12 = load ptr, ptr @.lilac.trace_head.slot, align 8
  %13 = ptrtoint ptr %12 to i64
  %14 = icmp eq i64 %13, 0
  %15 = zext i1 %14 to i8
  %16 = icmp ne i8 %15, 0
  br i1 %16, label %untraced, label %walk

untraced:                                         ; preds = %start
  call void @.lilac.compiler_print(i64 %in1, ptr %in12)
  %17 = inttoptr i64 ptrtoint (ptr @.lilac.panic.no_trace to i64) to ptr
  call void @.lilac.compiler_print(i64 55, ptr %17)
  br label %exit

walk:                                             ; preds = %print, %start
  %frame.0 = phi ptr [ %12, %start ], [ %27, %print ]
  %count.0 = phi i64 [ 0, %start ], [ %28, %print ]
  %18 = ptrtoint ptr %frame.0 to i64
  %19 = icmp eq i64 %18, 0
  %20 = zext i1 %19 to i8
  %21 = icmp ne i8 %20, 0
  br i1 %21, label %exit, label %check

check:                                            ; preds = %walk
  %22 = icmp eq i64 %count.0, 128
  %23 = zext i1 %22 to i8
  %24 = icmp ne i8 %23, 0
  br i1 %24, label %elided, label %print

print:                                            ; preds = %check
  %25 = getelementptr inbounds i8, ptr %frame.0, i64 8
  %text.sroa.0.0.copyload = load i64, ptr %25, align 8
  %text.sroa.13.0.frame.site.0..sroa_idx = getelementptr inbounds i8, ptr %25, i64 8
  %text.sroa.13.0.copyload = load i64, ptr %text.sroa.13.0.frame.site.0..sroa_idx, align 8
  %26 = inttoptr i64 %text.sroa.13.0.copyload to ptr
  call void @.lilac.compiler_print(i64 %text.sroa.0.0.copyload, ptr %26)
  %27 = load ptr, ptr %frame.0, align 8
  %28 = add i64 %count.0, 1
  br label %walk

elided:                                           ; preds = %check
  %29 = inttoptr i64 ptrtoint (ptr @.lilac.panic.elided to i64) to ptr
  call void @.lilac.compiler_print(i64 6, ptr %29)
  br label %exit

exit:                                             ; preds = %elided, %walk, %untraced, %nested
  %code = alloca i32, align 4
  store i32 101, ptr %code, align 4
  %30 = load i32, ptr %code, align 4
  call void @.lilac.exit(i32 %30)
  call void @.lilac.abort()
  unreachable
}

; Function Attrs: nocallback nofree nounwind willreturn memory(argmem: readwrite)
declare void @llvm.memcpy.p0.p0.i64(ptr noalias nocapture writeonly, ptr noalias nocapture readonly, i64, i1 immarg) #3

attributes #0 = { cold noreturn nounwind memory(inaccessiblemem: write) }
attributes #1 = { noredzone }
attributes #2 = { alwaysinline noredzone }
attributes #3 = { nocallback nofree nounwind willreturn memory(argmem: readwrite) }
