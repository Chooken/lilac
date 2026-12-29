; ModuleID = 'lilac'
source_filename = "lilac"
target datalayout = "e-m:e-p270:32:32-p271:32:32-p272:64:64-i64:64-i128:128-f80:128-n8:16:32:64-S128"
target triple = "x86_64-unknown-none"

@c0 = private unnamed_addr constant [17 x i8] c"division by zero\00", align 16
@c1 = private unnamed_addr constant [36 x i8] c"  at run (unsigned_ops.lilac:4:24)\0A\00", align 16
@c2 = private unnamed_addr constant [36 x i8] c"  at run (unsigned_ops.lilac:5:25)\0A\00", align 16
@c3 = private unnamed_addr constant [37 x i8] c"  at run (unsigned_ops.lilac:14:34)\0A\00", align 16
@c4 = private unnamed_addr constant [37 x i8] c"  at run (unsigned_ops.lilac:15:35)\0A\00", align 16
@.lilac.panic.head = private unnamed_addr constant [8 x i8] c"panic: \00"
@.lilac.panic.newline = private unnamed_addr constant [2 x i8] c"\0A\00"
@.lilac.panic.elided = private unnamed_addr constant [7 x i8] c"  ...\0A\00"
@.lilac.panic.no_trace = private unnamed_addr constant [56 x i8] c"  (stack trace disabled; build with --stack-traces=on)\0A\00", align 16
@.lilac.panic.nested = private unnamed_addr constant [38 x i8] c"\0Apanic while writing a panic message\0A\00", align 16
@.lilac.trace_head.slot = internal global ptr null
@.lilac.panic_depth.slot = internal global i64 0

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
define void @.root.run(i32 %in0, i32 %in1, i64 %in2) #1 {
entry:
  %0 = add i32 %in1, 1
  %1 = icmp eq i32 %0, 0
  %2 = zext i1 %1 to i8
  %3 = icmp ne i8 %2, 0
  br i1 %3, label %l.1, label %l.2

l.1:                                              ; preds = %entry
  %4 = inttoptr i64 ptrtoint (ptr @c0 to i64) to ptr
  %5 = inttoptr i64 ptrtoint (ptr @c1 to i64) to ptr
  call void @.lilac.panic(i64 16, ptr %4, i64 35, ptr %5)
  unreachable

l.2:                                              ; preds = %entry
  %6 = udiv i32 %in0, %0
  %7 = icmp eq i32 %0, 0
  %8 = zext i1 %7 to i8
  %9 = icmp ne i8 %8, 0
  br i1 %9, label %l.3, label %l.4

l.3:                                              ; preds = %l.2
  %10 = inttoptr i64 ptrtoint (ptr @c0 to i64) to ptr
  %11 = inttoptr i64 ptrtoint (ptr @c2 to i64) to ptr
  call void @.lilac.panic(i64 16, ptr %10, i64 35, ptr %11)
  unreachable

l.4:                                              ; preds = %l.2
  %12 = urem i32 %in0, %0
  %13 = icmp ult i32 %in0, %0
  %14 = zext i1 %13 to i8
  %15 = icmp ne i8 %14, 0
  br i1 %15, label %l.5, label %l.6

l.5:                                              ; preds = %l.4
  br label %l.7

l.6:                                              ; preds = %l.4
  br label %l.7

l.7:                                              ; preds = %l.6, %l.5
  %16 = icmp ugt i32 %in0, %0
  %17 = zext i1 %16 to i8
  %18 = icmp ne i8 %17, 0
  br i1 %18, label %l.8, label %l.9

l.8:                                              ; preds = %l.7
  br label %l.10

l.9:                                              ; preds = %l.7
  br label %l.10

l.10:                                             ; preds = %l.9, %l.8
  %19 = add i64 %in2, 1
  %20 = icmp eq i64 %19, 0
  %21 = zext i1 %20 to i8
  %22 = icmp ne i8 %21, 0
  br i1 %22, label %l.11, label %l.12

l.11:                                             ; preds = %l.10
  %23 = inttoptr i64 ptrtoint (ptr @c0 to i64) to ptr
  %24 = inttoptr i64 ptrtoint (ptr @c3 to i64) to ptr
  call void @.lilac.panic(i64 16, ptr %23, i64 36, ptr %24)
  unreachable

l.12:                                             ; preds = %l.10
  %25 = udiv i64 %in2, %19
  %26 = icmp eq i64 %19, 0
  %27 = zext i1 %26 to i8
  %28 = icmp ne i8 %27, 0
  br i1 %28, label %l.13, label %l.14

l.13:                                             ; preds = %l.12
  %29 = inttoptr i64 ptrtoint (ptr @c0 to i64) to ptr
  %30 = inttoptr i64 ptrtoint (ptr @c4 to i64) to ptr
  call void @.lilac.panic(i64 16, ptr %29, i64 36, ptr %30)
  unreachable

l.14:                                             ; preds = %l.12
  %31 = urem i64 %in2, %19
  ret void
}

; Function Attrs: noredzone
define void @.root.main() #1 {
entry:
  call void @.root.run(i32 0, i32 0, i64 0)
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
