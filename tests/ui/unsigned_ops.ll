; ModuleID = 'lilac'
source_filename = "lilac"
target datalayout = "e-m:e-p270:32:32-p271:32:32-p272:64:64-i64:64-i128:128-f80:128-n8:16:32:64-S128"
target triple = "x86_64-unknown-none"

@c0 = private unnamed_addr constant [17 x i8] c"division by zero\00"
@c1 = private unnamed_addr constant [36 x i8] c"  at run (unsigned_ops.lilac:4:24)\0A\00"
@c2 = private unnamed_addr constant [36 x i8] c"  at run (unsigned_ops.lilac:5:25)\0A\00"
@c3 = private unnamed_addr constant [37 x i8] c"  at run (unsigned_ops.lilac:14:34)\0A\00"
@c4 = private unnamed_addr constant [37 x i8] c"  at run (unsigned_ops.lilac:15:35)\0A\00"
@.lilac.panic.head = private unnamed_addr constant [8 x i8] c"panic: \00"
@.lilac.panic.newline = private unnamed_addr constant [2 x i8] c"\0A\00"
@.lilac.panic.elided = private unnamed_addr constant [7 x i8] c"  ...\0A\00"
@.lilac.panic.no_trace = private unnamed_addr constant [56 x i8] c"  (stack trace disabled; build with --stack-traces=on)\0A\00"
@.lilac.panic.nested = private unnamed_addr constant [38 x i8] c"\0Apanic while writing a panic message\0A\00"
@.lilac.trace_head.slot = internal global ptr null
@.lilac.panic_depth.slot = internal global i64 0

; Function Attrs: cold noreturn nounwind memory(inaccessiblemem: write)
declare void @llvm.trap() #0

define void @.lilac.abort() {
entry:
  call void @llvm.trap()
  unreachable
}

define ptr @.lilac.trace_head() {
entry:
  ret ptr @.lilac.trace_head.slot
}

define ptr @.lilac.panic_depth() {
entry:
  ret ptr @.lilac.panic_depth.slot
}

define void @.root.run(ptr %in0, ptr %in1, ptr %in2) {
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
  %address.i15 = getelementptr inbounds i8, ptr %tmp.3, i64 8
  store i64 0, ptr %address.i15, align 8
  %tmp.4 = alloca [16 x i8], align 8
  store i64 0, ptr %tmp.4, align 8
  %address.i14 = getelementptr inbounds i8, ptr %tmp.4, i64 8
  store i64 0, ptr %address.i14, align 8
  %remainder = alloca i32, align 4
  store i32 0, ptr %remainder, align 4
  %tmp.5 = alloca i32, align 4
  store i32 0, ptr %tmp.5, align 4
  %tmp.6 = alloca i32, align 4
  store i32 0, ptr %tmp.6, align 4
  %tmp.7 = alloca [16 x i8], align 8
  store i64 0, ptr %tmp.7, align 8
  %address.i13 = getelementptr inbounds i8, ptr %tmp.7, i64 8
  store i64 0, ptr %address.i13, align 8
  %tmp.8 = alloca [16 x i8], align 8
  store i64 0, ptr %tmp.8, align 8
  %address.i12 = getelementptr inbounds i8, ptr %tmp.8, i64 8
  store i64 0, ptr %address.i12, align 8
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
  %address.i11 = getelementptr inbounds i8, ptr %tmp.11, i64 8
  store i64 0, ptr %address.i11, align 8
  %tmp.12 = alloca [16 x i8], align 8
  store i64 0, ptr %tmp.12, align 8
  %address.i10 = getelementptr inbounds i8, ptr %tmp.12, i64 8
  store i64 0, ptr %address.i10, align 8
  %wide_remainder = alloca i64, align 8
  store i64 0, ptr %wide_remainder, align 8
  %tmp.13 = alloca i64, align 8
  store i64 0, ptr %tmp.13, align 8
  %tmp.14 = alloca i64, align 8
  store i64 0, ptr %tmp.14, align 8
  %tmp.15 = alloca [16 x i8], align 8
  store i64 0, ptr %tmp.15, align 8
  %address.i9 = getelementptr inbounds i8, ptr %tmp.15, i64 8
  store i64 0, ptr %address.i9, align 8
  %tmp.16 = alloca [16 x i8], align 8
  store i64 0, ptr %tmp.16, align 8
  %address.i8 = getelementptr inbounds i8, ptr %tmp.16, i64 8
  store i64 0, ptr %address.i8, align 8
  store i32 1, ptr %one, align 4
  %0 = load i32, ptr %in1, align 4
  %1 = load i32, ptr %one, align 4
  %2 = add i32 %0, %1
  store i32 %2, ptr %divisor, align 4
  %3 = load i32, ptr %in0, align 4
  %4 = load i32, ptr %divisor, align 4
  store i32 %3, ptr %tmp.1, align 4
  store i32 %4, ptr %tmp.2, align 4
  %5 = icmp eq i32 %4, 0
  %6 = zext i1 %5 to i8
  %7 = icmp ne i8 %6, 0
  br i1 %7, label %l.1, label %l.2

l.1:                                              ; preds = %entry
  %address.i7 = getelementptr inbounds i8, ptr %tmp.3, i64 8
  store ptr @c0, ptr %address.i7, align 8
  store i64 16, ptr %tmp.3, align 8
  %address.i6 = getelementptr inbounds i8, ptr %tmp.4, i64 8
  store ptr @c1, ptr %address.i6, align 8
  store i64 35, ptr %tmp.4, align 8
  call void @.lilac.panic(ptr %tmp.3, ptr %tmp.4)
  unreachable

l.2:                                              ; preds = %entry
  %8 = load i32, ptr %tmp.1, align 4
  %9 = load i32, ptr %tmp.2, align 4
  %10 = udiv i32 %8, %9
  store i32 %10, ptr %quotient, align 4
  %11 = load i32, ptr %in0, align 4
  %12 = load i32, ptr %divisor, align 4
  store i32 %11, ptr %tmp.5, align 4
  store i32 %12, ptr %tmp.6, align 4
  %13 = icmp eq i32 %12, 0
  %14 = zext i1 %13 to i8
  %15 = icmp ne i8 %14, 0
  br i1 %15, label %l.3, label %l.4

l.3:                                              ; preds = %l.2
  %address.i5 = getelementptr inbounds i8, ptr %tmp.7, i64 8
  store ptr @c0, ptr %address.i5, align 8
  store i64 16, ptr %tmp.7, align 8
  %address.i4 = getelementptr inbounds i8, ptr %tmp.8, i64 8
  store ptr @c2, ptr %address.i4, align 8
  store i64 35, ptr %tmp.8, align 8
  call void @.lilac.panic(ptr %tmp.7, ptr %tmp.8)
  unreachable

l.4:                                              ; preds = %l.2
  %16 = load i32, ptr %tmp.5, align 4
  %17 = load i32, ptr %tmp.6, align 4
  %18 = urem i32 %16, %17
  store i32 %18, ptr %remainder, align 4
  %19 = load i32, ptr %in0, align 4
  %20 = load i32, ptr %divisor, align 4
  %21 = icmp ult i32 %19, %20
  %22 = zext i1 %21 to i8
  %23 = icmp ne i8 %22, 0
  br i1 %23, label %l.5, label %l.6

l.5:                                              ; preds = %l.4
  store i32 1, ptr %quotient, align 4
  br label %l.7

l.6:                                              ; preds = %l.4
  br label %l.7

l.7:                                              ; preds = %l.6, %l.5
  %24 = load i32, ptr %in0, align 4
  %25 = load i32, ptr %divisor, align 4
  %26 = icmp ugt i32 %24, %25
  %27 = zext i1 %26 to i8
  %28 = icmp ne i8 %27, 0
  br i1 %28, label %l.8, label %l.9

l.8:                                              ; preds = %l.7
  store i32 1, ptr %remainder, align 4
  br label %l.10

l.9:                                              ; preds = %l.7
  br label %l.10

l.10:                                             ; preds = %l.9, %l.8
  store i64 1, ptr %native_one, align 8
  %29 = load i64, ptr %in2, align 8
  %30 = load i64, ptr %native_one, align 8
  %31 = add i64 %29, %30
  store i64 %31, ptr %wide_divisor, align 8
  %32 = load i64, ptr %in2, align 8
  %33 = load i64, ptr %wide_divisor, align 8
  store i64 %32, ptr %tmp.9, align 8
  store i64 %33, ptr %tmp.10, align 8
  %34 = icmp eq i64 %33, 0
  %35 = zext i1 %34 to i8
  %36 = icmp ne i8 %35, 0
  br i1 %36, label %l.11, label %l.12

l.11:                                             ; preds = %l.10
  %address.i3 = getelementptr inbounds i8, ptr %tmp.11, i64 8
  store ptr @c0, ptr %address.i3, align 8
  store i64 16, ptr %tmp.11, align 8
  %address.i2 = getelementptr inbounds i8, ptr %tmp.12, i64 8
  store ptr @c3, ptr %address.i2, align 8
  store i64 36, ptr %tmp.12, align 8
  call void @.lilac.panic(ptr %tmp.11, ptr %tmp.12)
  unreachable

l.12:                                             ; preds = %l.10
  %37 = load i64, ptr %tmp.9, align 8
  %38 = load i64, ptr %tmp.10, align 8
  %39 = udiv i64 %37, %38
  store i64 %39, ptr %wide_quotient, align 8
  %40 = load i64, ptr %in2, align 8
  %41 = load i64, ptr %wide_divisor, align 8
  store i64 %40, ptr %tmp.13, align 8
  store i64 %41, ptr %tmp.14, align 8
  %42 = icmp eq i64 %41, 0
  %43 = zext i1 %42 to i8
  %44 = icmp ne i8 %43, 0
  br i1 %44, label %l.13, label %l.14

l.13:                                             ; preds = %l.12
  %address.i1 = getelementptr inbounds i8, ptr %tmp.15, i64 8
  store ptr @c0, ptr %address.i1, align 8
  store i64 16, ptr %tmp.15, align 8
  %address.i = getelementptr inbounds i8, ptr %tmp.16, i64 8
  store ptr @c4, ptr %address.i, align 8
  store i64 36, ptr %tmp.16, align 8
  call void @.lilac.panic(ptr %tmp.15, ptr %tmp.16)
  unreachable

l.14:                                             ; preds = %l.12
  %45 = load i64, ptr %tmp.13, align 8
  %46 = load i64, ptr %tmp.14, align 8
  %47 = urem i64 %45, %46
  store i64 %47, ptr %wide_remainder, align 8
  ret void
}

define void @.lilac.main() {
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

define void @.lilac.panic(ptr %in0, ptr %in1) {
entry:
  %text = alloca [16 x i8], align 8
  store i64 0, ptr %text, align 8
  %address.i6 = getelementptr inbounds i8, ptr %text, i64 8
  store i64 0, ptr %address.i6, align 8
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
  %0 = call ptr @.lilac.panic_depth()
  store ptr %0, ptr %depth, align 8
  %1 = load ptr, ptr %depth, align 8
  %2 = load i64, ptr %1, align 8
  %3 = add i64 %2, 1
  %4 = load ptr, ptr %depth, align 8
  store i64 %3, ptr %4, align 8
  %5 = icmp eq i64 %2, 0
  %6 = zext i1 %5 to i8
  %7 = icmp ne i8 %6, 0
  br i1 %7, label %start, label %again

again:                                            ; preds = %entry
  %8 = load ptr, ptr %depth, align 8
  %9 = load i64, ptr %8, align 8
  %10 = icmp eq i64 %9, 2
  %11 = zext i1 %10 to i8
  %12 = icmp ne i8 %11, 0
  br i1 %12, label %nested, label %broken

nested:                                           ; preds = %again
  %address.i5 = getelementptr inbounds i8, ptr %text, i64 8
  store ptr @.lilac.panic.nested, ptr %address.i5, align 8
  store i64 37, ptr %text, align 8
  call void @.lilac.compiler_print(ptr %text)
  br label %exit

broken:                                           ; preds = %again
  call void @.lilac.abort()
  unreachable

start:                                            ; preds = %entry
  %address.i4 = getelementptr inbounds i8, ptr %text, i64 8
  store ptr @.lilac.panic.head, ptr %address.i4, align 8
  store i64 7, ptr %text, align 8
  call void @.lilac.compiler_print(ptr %text)
  call void @.lilac.compiler_print(ptr %in0)
  %address.i3 = getelementptr inbounds i8, ptr %text, i64 8
  store ptr @.lilac.panic.newline, ptr %address.i3, align 8
  store i64 1, ptr %text, align 8
  call void @.lilac.compiler_print(ptr %text)
  %13 = call ptr @.lilac.trace_head()
  store ptr %13, ptr %head, align 8
  %14 = load ptr, ptr %head, align 8
  %15 = load ptr, ptr %14, align 8
  store ptr %15, ptr %frame, align 8
  %16 = ptrtoint ptr %15 to i64
  %17 = icmp eq i64 %16, 0
  %18 = zext i1 %17 to i8
  %19 = icmp ne i8 %18, 0
  br i1 %19, label %untraced, label %walk

untraced:                                         ; preds = %start
  call void @.lilac.compiler_print(ptr %in1)
  %address.i2 = getelementptr inbounds i8, ptr %text, i64 8
  store ptr @.lilac.panic.no_trace, ptr %address.i2, align 8
  store i64 55, ptr %text, align 8
  call void @.lilac.compiler_print(ptr %text)
  br label %exit

walk:                                             ; preds = %print, %start
  %20 = load ptr, ptr %frame, align 8
  %21 = ptrtoint ptr %20 to i64
  %22 = icmp eq i64 %21, 0
  %23 = zext i1 %22 to i8
  %24 = icmp ne i8 %23, 0
  br i1 %24, label %exit, label %check

check:                                            ; preds = %walk
  %25 = load i64, ptr %count, align 8
  %26 = icmp eq i64 %25, 128
  %27 = zext i1 %26 to i8
  %28 = icmp ne i8 %27, 0
  br i1 %28, label %elided, label %print

print:                                            ; preds = %check
  %29 = load ptr, ptr %frame, align 8
  %address.i1 = getelementptr inbounds i8, ptr %29, i64 8
  store ptr %address.i1, ptr %frame.site, align 8
  %30 = load ptr, ptr %frame.site, align 8
  call void @llvm.memcpy.p0.p0.i64(ptr align 8 %text, ptr align 8 %30, i64 16, i1 false)
  call void @.lilac.compiler_print(ptr %text)
  %31 = load ptr, ptr %frame, align 8
  %32 = load ptr, ptr %31, align 8
  store ptr %32, ptr %frame, align 8
  %33 = load i64, ptr %count, align 8
  %34 = add i64 %33, 1
  store i64 %34, ptr %count, align 8
  br label %walk

elided:                                           ; preds = %check
  %address.i = getelementptr inbounds i8, ptr %text, i64 8
  store ptr @.lilac.panic.elided, ptr %address.i, align 8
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
declare void @llvm.memcpy.p0.p0.i64(ptr noalias nocapture writeonly, ptr noalias nocapture readonly, i64, i1 immarg) #1

attributes #0 = { cold noreturn nounwind memory(inaccessiblemem: write) }
attributes #1 = { nocallback nofree nounwind willreturn memory(argmem: readwrite) }
