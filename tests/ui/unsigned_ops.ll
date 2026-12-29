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
define void @.root.run(ptr %in0, ptr %in1, ptr %in2) #1 {
entry:
  %tmp.3 = alloca [16 x i8], align 8
  store i64 0, ptr %tmp.3, align 8
  %0 = getelementptr inbounds i8, ptr %tmp.3, i64 8
  store i64 0, ptr %0, align 8
  %tmp.4 = alloca [16 x i8], align 8
  store i64 0, ptr %tmp.4, align 8
  %1 = getelementptr inbounds i8, ptr %tmp.4, i64 8
  store i64 0, ptr %1, align 8
  %tmp.7 = alloca [16 x i8], align 8
  store i64 0, ptr %tmp.7, align 8
  %2 = getelementptr inbounds i8, ptr %tmp.7, i64 8
  store i64 0, ptr %2, align 8
  %tmp.8 = alloca [16 x i8], align 8
  store i64 0, ptr %tmp.8, align 8
  %3 = getelementptr inbounds i8, ptr %tmp.8, i64 8
  store i64 0, ptr %3, align 8
  %tmp.11 = alloca [16 x i8], align 8
  store i64 0, ptr %tmp.11, align 8
  %4 = getelementptr inbounds i8, ptr %tmp.11, i64 8
  store i64 0, ptr %4, align 8
  %tmp.12 = alloca [16 x i8], align 8
  store i64 0, ptr %tmp.12, align 8
  %5 = getelementptr inbounds i8, ptr %tmp.12, i64 8
  store i64 0, ptr %5, align 8
  %tmp.15 = alloca [16 x i8], align 8
  store i64 0, ptr %tmp.15, align 8
  %6 = getelementptr inbounds i8, ptr %tmp.15, i64 8
  store i64 0, ptr %6, align 8
  %tmp.16 = alloca [16 x i8], align 8
  store i64 0, ptr %tmp.16, align 8
  %7 = getelementptr inbounds i8, ptr %tmp.16, i64 8
  store i64 0, ptr %7, align 8
  %8 = load i32, ptr %in1, align 4
  %9 = add i32 %8, 1
  %10 = load i32, ptr %in0, align 4
  %11 = icmp eq i32 %9, 0
  %12 = zext i1 %11 to i8
  %13 = icmp ne i8 %12, 0
  br i1 %13, label %l.1, label %l.2

l.1:                                              ; preds = %entry
  %14 = getelementptr inbounds i8, ptr %tmp.3, i64 8
  store ptr @c0, ptr %14, align 8
  store i64 16, ptr %tmp.3, align 8
  %15 = getelementptr inbounds i8, ptr %tmp.4, i64 8
  store ptr @c1, ptr %15, align 8
  store i64 35, ptr %tmp.4, align 8
  call void @.lilac.panic(ptr %tmp.3, ptr %tmp.4)
  unreachable

l.2:                                              ; preds = %entry
  %16 = udiv i32 %10, %9
  %17 = load i32, ptr %in0, align 4
  %18 = icmp eq i32 %9, 0
  %19 = zext i1 %18 to i8
  %20 = icmp ne i8 %19, 0
  br i1 %20, label %l.3, label %l.4

l.3:                                              ; preds = %l.2
  %21 = getelementptr inbounds i8, ptr %tmp.7, i64 8
  store ptr @c0, ptr %21, align 8
  store i64 16, ptr %tmp.7, align 8
  %22 = getelementptr inbounds i8, ptr %tmp.8, i64 8
  store ptr @c2, ptr %22, align 8
  store i64 35, ptr %tmp.8, align 8
  call void @.lilac.panic(ptr %tmp.7, ptr %tmp.8)
  unreachable

l.4:                                              ; preds = %l.2
  %23 = urem i32 %17, %9
  %24 = load i32, ptr %in0, align 4
  %25 = icmp ult i32 %24, %9
  %26 = zext i1 %25 to i8
  %27 = icmp ne i8 %26, 0
  br i1 %27, label %l.5, label %l.6

l.5:                                              ; preds = %l.4
  br label %l.7

l.6:                                              ; preds = %l.4
  br label %l.7

l.7:                                              ; preds = %l.6, %l.5
  %28 = load i32, ptr %in0, align 4
  %29 = icmp ugt i32 %28, %9
  %30 = zext i1 %29 to i8
  %31 = icmp ne i8 %30, 0
  br i1 %31, label %l.8, label %l.9

l.8:                                              ; preds = %l.7
  br label %l.10

l.9:                                              ; preds = %l.7
  br label %l.10

l.10:                                             ; preds = %l.9, %l.8
  %32 = load i64, ptr %in2, align 8
  %33 = add i64 %32, 1
  %34 = load i64, ptr %in2, align 8
  %35 = icmp eq i64 %33, 0
  %36 = zext i1 %35 to i8
  %37 = icmp ne i8 %36, 0
  br i1 %37, label %l.11, label %l.12

l.11:                                             ; preds = %l.10
  %38 = getelementptr inbounds i8, ptr %tmp.11, i64 8
  store ptr @c0, ptr %38, align 8
  store i64 16, ptr %tmp.11, align 8
  %39 = getelementptr inbounds i8, ptr %tmp.12, i64 8
  store ptr @c3, ptr %39, align 8
  store i64 36, ptr %tmp.12, align 8
  call void @.lilac.panic(ptr %tmp.11, ptr %tmp.12)
  unreachable

l.12:                                             ; preds = %l.10
  %40 = udiv i64 %34, %33
  %41 = load i64, ptr %in2, align 8
  %42 = icmp eq i64 %33, 0
  %43 = zext i1 %42 to i8
  %44 = icmp ne i8 %43, 0
  br i1 %44, label %l.13, label %l.14

l.13:                                             ; preds = %l.12
  %45 = getelementptr inbounds i8, ptr %tmp.15, i64 8
  store ptr @c0, ptr %45, align 8
  store i64 16, ptr %tmp.15, align 8
  %46 = getelementptr inbounds i8, ptr %tmp.16, i64 8
  store ptr @c4, ptr %46, align 8
  store i64 36, ptr %tmp.16, align 8
  call void @.lilac.panic(ptr %tmp.15, ptr %tmp.16)
  unreachable

l.14:                                             ; preds = %l.12
  %47 = urem i64 %41, %33
  ret void
}

; Function Attrs: noredzone
define void @.root.main() #1 {
entry:
  %tmp.1 = alloca i32, align 4
  %tmp.2 = alloca i32, align 4
  %tmp.3 = alloca i64, align 8
  store i32 0, ptr %tmp.1, align 4
  store i32 0, ptr %tmp.2, align 4
  store i64 0, ptr %tmp.3, align 8
  call void @.root.run(ptr %tmp.1, ptr %tmp.2, ptr %tmp.3)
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

attributes #0 = { cold noreturn nounwind memory(inaccessiblemem: write) }
attributes #1 = { noredzone }
attributes #2 = { alwaysinline noredzone }
attributes #3 = { nocallback nofree nounwind willreturn memory(argmem: readwrite) }
