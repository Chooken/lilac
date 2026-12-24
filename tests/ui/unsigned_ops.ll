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

; Function Attrs: noredzone
define ptr @.lilac.trace_head() #1 {
entry:
  ret ptr @.lilac.trace_head.slot
}

; Function Attrs: noredzone
define ptr @.lilac.panic_depth() #1 {
entry:
  ret ptr @.lilac.panic_depth.slot
}

; Function Attrs: noredzone
define void @.root.run(ptr %in0, ptr %in1, ptr %in2) #1 {
entry:
  %one = alloca i32, align 4
  store i32 0, ptr %one, align 4
  %divisor = alloca i32, align 4
  store i32 0, ptr %divisor, align 4
  %quotient = alloca i32, align 4
  store i32 0, ptr %quotient, align 4
  %tmp.1 = alloca i32, align 4
  store i32 0, ptr %tmp.1, align 4
  %tmp.2 = alloca i32, align 4
  store i32 0, ptr %tmp.2, align 4
  %tmp.3 = alloca [16 x i8], align 8
  store i64 0, ptr %tmp.3, align 8
  %0 = getelementptr inbounds i8, ptr %tmp.3, i64 8
  store i64 0, ptr %0, align 8
  %tmp.4 = alloca [16 x i8], align 8
  store i64 0, ptr %tmp.4, align 8
  %1 = getelementptr inbounds i8, ptr %tmp.4, i64 8
  store i64 0, ptr %1, align 8
  %remainder = alloca i32, align 4
  store i32 0, ptr %remainder, align 4
  %tmp.5 = alloca i32, align 4
  store i32 0, ptr %tmp.5, align 4
  %tmp.6 = alloca i32, align 4
  store i32 0, ptr %tmp.6, align 4
  %tmp.7 = alloca [16 x i8], align 8
  store i64 0, ptr %tmp.7, align 8
  %2 = getelementptr inbounds i8, ptr %tmp.7, i64 8
  store i64 0, ptr %2, align 8
  %tmp.8 = alloca [16 x i8], align 8
  store i64 0, ptr %tmp.8, align 8
  %3 = getelementptr inbounds i8, ptr %tmp.8, i64 8
  store i64 0, ptr %3, align 8
  %native_one = alloca i64, align 8
  store i64 0, ptr %native_one, align 8
  %wide_divisor = alloca i64, align 8
  store i64 0, ptr %wide_divisor, align 8
  %wide_quotient = alloca i64, align 8
  store i64 0, ptr %wide_quotient, align 8
  %tmp.9 = alloca i64, align 8
  store i64 0, ptr %tmp.9, align 8
  %tmp.10 = alloca i64, align 8
  store i64 0, ptr %tmp.10, align 8
  %tmp.11 = alloca [16 x i8], align 8
  store i64 0, ptr %tmp.11, align 8
  %4 = getelementptr inbounds i8, ptr %tmp.11, i64 8
  store i64 0, ptr %4, align 8
  %tmp.12 = alloca [16 x i8], align 8
  store i64 0, ptr %tmp.12, align 8
  %5 = getelementptr inbounds i8, ptr %tmp.12, i64 8
  store i64 0, ptr %5, align 8
  %wide_remainder = alloca i64, align 8
  store i64 0, ptr %wide_remainder, align 8
  %tmp.13 = alloca i64, align 8
  store i64 0, ptr %tmp.13, align 8
  %tmp.14 = alloca i64, align 8
  store i64 0, ptr %tmp.14, align 8
  %tmp.15 = alloca [16 x i8], align 8
  store i64 0, ptr %tmp.15, align 8
  %6 = getelementptr inbounds i8, ptr %tmp.15, i64 8
  store i64 0, ptr %6, align 8
  %tmp.16 = alloca [16 x i8], align 8
  store i64 0, ptr %tmp.16, align 8
  %7 = getelementptr inbounds i8, ptr %tmp.16, i64 8
  store i64 0, ptr %7, align 8
  store i32 1, ptr %one, align 4
  %8 = load i32, ptr %in1, align 4
  %9 = load i32, ptr %one, align 4
  %10 = add i32 %8, %9
  store i32 %10, ptr %divisor, align 4
  %11 = load i32, ptr %in0, align 4
  %12 = load i32, ptr %divisor, align 4
  store i32 %11, ptr %tmp.1, align 4
  store i32 %12, ptr %tmp.2, align 4
  %13 = icmp eq i32 %12, 0
  %14 = zext i1 %13 to i8
  %15 = icmp ne i8 %14, 0
  br i1 %15, label %l.1, label %l.2

l.1:                                              ; preds = %entry
  %16 = getelementptr inbounds i8, ptr %tmp.3, i64 8
  store ptr @c0, ptr %16, align 8
  store i64 16, ptr %tmp.3, align 8
  %17 = getelementptr inbounds i8, ptr %tmp.4, i64 8
  store ptr @c1, ptr %17, align 8
  store i64 35, ptr %tmp.4, align 8
  call void @.lilac.panic(ptr %tmp.3, ptr %tmp.4)
  unreachable

l.2:                                              ; preds = %entry
  %18 = load i32, ptr %tmp.1, align 4
  %19 = load i32, ptr %tmp.2, align 4
  %20 = udiv i32 %18, %19
  store i32 %20, ptr %quotient, align 4
  %21 = load i32, ptr %in0, align 4
  %22 = load i32, ptr %divisor, align 4
  store i32 %21, ptr %tmp.5, align 4
  store i32 %22, ptr %tmp.6, align 4
  %23 = icmp eq i32 %22, 0
  %24 = zext i1 %23 to i8
  %25 = icmp ne i8 %24, 0
  br i1 %25, label %l.3, label %l.4

l.3:                                              ; preds = %l.2
  %26 = getelementptr inbounds i8, ptr %tmp.7, i64 8
  store ptr @c0, ptr %26, align 8
  store i64 16, ptr %tmp.7, align 8
  %27 = getelementptr inbounds i8, ptr %tmp.8, i64 8
  store ptr @c2, ptr %27, align 8
  store i64 35, ptr %tmp.8, align 8
  call void @.lilac.panic(ptr %tmp.7, ptr %tmp.8)
  unreachable

l.4:                                              ; preds = %l.2
  %28 = load i32, ptr %tmp.5, align 4
  %29 = load i32, ptr %tmp.6, align 4
  %30 = urem i32 %28, %29
  store i32 %30, ptr %remainder, align 4
  %31 = load i32, ptr %in0, align 4
  %32 = load i32, ptr %divisor, align 4
  %33 = icmp ult i32 %31, %32
  %34 = zext i1 %33 to i8
  %35 = icmp ne i8 %34, 0
  br i1 %35, label %l.5, label %l.6

l.5:                                              ; preds = %l.4
  store i32 1, ptr %quotient, align 4
  br label %l.7

l.6:                                              ; preds = %l.4
  br label %l.7

l.7:                                              ; preds = %l.6, %l.5
  %36 = load i32, ptr %in0, align 4
  %37 = load i32, ptr %divisor, align 4
  %38 = icmp ugt i32 %36, %37
  %39 = zext i1 %38 to i8
  %40 = icmp ne i8 %39, 0
  br i1 %40, label %l.8, label %l.9

l.8:                                              ; preds = %l.7
  store i32 1, ptr %remainder, align 4
  br label %l.10

l.9:                                              ; preds = %l.7
  br label %l.10

l.10:                                             ; preds = %l.9, %l.8
  store i64 1, ptr %native_one, align 8
  %41 = load i64, ptr %in2, align 8
  %42 = load i64, ptr %native_one, align 8
  %43 = add i64 %41, %42
  store i64 %43, ptr %wide_divisor, align 8
  %44 = load i64, ptr %in2, align 8
  %45 = load i64, ptr %wide_divisor, align 8
  store i64 %44, ptr %tmp.9, align 8
  store i64 %45, ptr %tmp.10, align 8
  %46 = icmp eq i64 %45, 0
  %47 = zext i1 %46 to i8
  %48 = icmp ne i8 %47, 0
  br i1 %48, label %l.11, label %l.12

l.11:                                             ; preds = %l.10
  %49 = getelementptr inbounds i8, ptr %tmp.11, i64 8
  store ptr @c0, ptr %49, align 8
  store i64 16, ptr %tmp.11, align 8
  %50 = getelementptr inbounds i8, ptr %tmp.12, i64 8
  store ptr @c3, ptr %50, align 8
  store i64 36, ptr %tmp.12, align 8
  call void @.lilac.panic(ptr %tmp.11, ptr %tmp.12)
  unreachable

l.12:                                             ; preds = %l.10
  %51 = load i64, ptr %tmp.9, align 8
  %52 = load i64, ptr %tmp.10, align 8
  %53 = udiv i64 %51, %52
  store i64 %53, ptr %wide_quotient, align 8
  %54 = load i64, ptr %in2, align 8
  %55 = load i64, ptr %wide_divisor, align 8
  store i64 %54, ptr %tmp.13, align 8
  store i64 %55, ptr %tmp.14, align 8
  %56 = icmp eq i64 %55, 0
  %57 = zext i1 %56 to i8
  %58 = icmp ne i8 %57, 0
  br i1 %58, label %l.13, label %l.14

l.13:                                             ; preds = %l.12
  %59 = getelementptr inbounds i8, ptr %tmp.15, i64 8
  store ptr @c0, ptr %59, align 8
  store i64 16, ptr %tmp.15, align 8
  %60 = getelementptr inbounds i8, ptr %tmp.16, i64 8
  store ptr @c4, ptr %60, align 8
  store i64 36, ptr %tmp.16, align 8
  call void @.lilac.panic(ptr %tmp.15, ptr %tmp.16)
  unreachable

l.14:                                             ; preds = %l.12
  %61 = load i64, ptr %tmp.13, align 8
  %62 = load i64, ptr %tmp.14, align 8
  %63 = urem i64 %61, %62
  store i64 %63, ptr %wide_remainder, align 8
  ret void
}

; Function Attrs: noredzone
define void @.root.main() #1 {
entry:
  %tmp.1 = alloca i32, align 4
  store i32 0, ptr %tmp.1, align 4
  %tmp.2 = alloca i32, align 4
  store i32 0, ptr %tmp.2, align 4
  %tmp.3 = alloca i64, align 8
  store i64 0, ptr %tmp.3, align 8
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
  %head = alloca ptr, align 8
  store ptr null, ptr %head, align 8
  %frame = alloca ptr, align 8
  store ptr null, ptr %frame, align 8
  %count = alloca i64, align 8
  store i64 0, ptr %count, align 8
  %frame.site = alloca ptr, align 8
  store ptr null, ptr %frame.site, align 8
  %depth = alloca ptr, align 8
  store ptr null, ptr %depth, align 8
  %1 = call ptr @.lilac.panic_depth()
  store ptr %1, ptr %depth, align 8
  %2 = load ptr, ptr %depth, align 8
  %3 = load i64, ptr %2, align 8
  %4 = add i64 %3, 1
  %5 = load ptr, ptr %depth, align 8
  store i64 %4, ptr %5, align 8
  %6 = icmp eq i64 %3, 0
  %7 = zext i1 %6 to i8
  %8 = icmp ne i8 %7, 0
  br i1 %8, label %start, label %again

again:                                            ; preds = %entry
  %9 = load ptr, ptr %depth, align 8
  %10 = load i64, ptr %9, align 8
  %11 = icmp eq i64 %10, 2
  %12 = zext i1 %11 to i8
  %13 = icmp ne i8 %12, 0
  br i1 %13, label %nested, label %broken

nested:                                           ; preds = %again
  %14 = getelementptr inbounds i8, ptr %text, i64 8
  store ptr @.lilac.panic.nested, ptr %14, align 8
  store i64 37, ptr %text, align 8
  call void @.lilac.compiler_print(ptr %text)
  br label %exit

broken:                                           ; preds = %again
  call void @.lilac.abort()
  unreachable

start:                                            ; preds = %entry
  %15 = getelementptr inbounds i8, ptr %text, i64 8
  store ptr @.lilac.panic.head, ptr %15, align 8
  store i64 7, ptr %text, align 8
  call void @.lilac.compiler_print(ptr %text)
  call void @.lilac.compiler_print(ptr %in0)
  %16 = getelementptr inbounds i8, ptr %text, i64 8
  store ptr @.lilac.panic.newline, ptr %16, align 8
  store i64 1, ptr %text, align 8
  call void @.lilac.compiler_print(ptr %text)
  %17 = call ptr @.lilac.trace_head()
  store ptr %17, ptr %head, align 8
  %18 = load ptr, ptr %head, align 8
  %19 = load ptr, ptr %18, align 8
  store ptr %19, ptr %frame, align 8
  %20 = ptrtoint ptr %19 to i64
  %21 = icmp eq i64 %20, 0
  %22 = zext i1 %21 to i8
  %23 = icmp ne i8 %22, 0
  br i1 %23, label %untraced, label %walk

untraced:                                         ; preds = %start
  call void @.lilac.compiler_print(ptr %in1)
  %24 = getelementptr inbounds i8, ptr %text, i64 8
  store ptr @.lilac.panic.no_trace, ptr %24, align 8
  store i64 55, ptr %text, align 8
  call void @.lilac.compiler_print(ptr %text)
  br label %exit

walk:                                             ; preds = %print, %start
  %25 = load ptr, ptr %frame, align 8
  %26 = ptrtoint ptr %25 to i64
  %27 = icmp eq i64 %26, 0
  %28 = zext i1 %27 to i8
  %29 = icmp ne i8 %28, 0
  br i1 %29, label %exit, label %check

check:                                            ; preds = %walk
  %30 = load i64, ptr %count, align 8
  %31 = icmp eq i64 %30, 128
  %32 = zext i1 %31 to i8
  %33 = icmp ne i8 %32, 0
  br i1 %33, label %elided, label %print

print:                                            ; preds = %check
  %34 = load ptr, ptr %frame, align 8
  %35 = getelementptr inbounds i8, ptr %34, i64 8
  store ptr %35, ptr %frame.site, align 8
  %36 = load ptr, ptr %frame.site, align 8
  call void @llvm.memcpy.p0.p0.i64(ptr align 8 %text, ptr align 8 %36, i64 16, i1 false)
  call void @.lilac.compiler_print(ptr %text)
  %37 = load ptr, ptr %frame, align 8
  %38 = load ptr, ptr %37, align 8
  store ptr %38, ptr %frame, align 8
  %39 = load i64, ptr %count, align 8
  %40 = add i64 %39, 1
  store i64 %40, ptr %count, align 8
  br label %walk

elided:                                           ; preds = %check
  %41 = getelementptr inbounds i8, ptr %text, i64 8
  store ptr @.lilac.panic.elided, ptr %41, align 8
  store i64 6, ptr %text, align 8
  call void @.lilac.compiler_print(ptr %text)
  br label %exit

exit:                                             ; preds = %elided, %walk, %untraced, %nested
  %code = alloca i32, align 4
  store i32 0, ptr %code, align 4
  store i32 101, ptr %code, align 4
  call void @.lilac.exit(ptr %code)
  call void @.lilac.abort()
  unreachable
}

; Function Attrs: nocallback nofree nounwind willreturn memory(argmem: readwrite)
declare void @llvm.memcpy.p0.p0.i64(ptr noalias nocapture writeonly, ptr noalias nocapture readonly, i64, i1 immarg) #2

attributes #0 = { cold noreturn nounwind memory(inaccessiblemem: write) }
attributes #1 = { noredzone }
attributes #2 = { nocallback nofree nounwind willreturn memory(argmem: readwrite) }
