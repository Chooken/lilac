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
define void @"@format(ReR3OutE)"(ptr %in0, ptr %in1) #1 {
entry:
  %tmp.1 = alloca [16 x i8], align 8
  store i64 0, ptr %tmp.1, align 8
  %0 = getelementptr inbounds i8, ptr %tmp.1, i64 8
  store i64 0, ptr %0, align 8
  %tmp.2 = alloca i64, align 8
  store i64 0, ptr %tmp.2, align 8
  %tmp.3 = alloca ptr, align 8
  store ptr null, ptr %tmp.3, align 8
  %1 = load ptr, ptr %in1, align 8
  %2 = load i64, ptr %1, align 8
  %3 = load ptr, ptr %in0, align 8
  call void @llvm.memcpy.p0.p0.i64(ptr align 8 %tmp.1, ptr align 8 %3, i64 16, i1 false)
  call void @.lilac.byte_buffer_len(ptr %tmp.1, ptr %tmp.2)
  %4 = load i64, ptr %tmp.2, align 8
  %5 = add i64 %2, %4
  %6 = load ptr, ptr %in1, align 8
  store ptr %6, ptr %tmp.3, align 8
  %7 = load ptr, ptr %tmp.3, align 8
  store i64 %5, ptr %7, align 8
  ret void
}

; Function Attrs: noredzone
define void @.root.main() #1 {
entry:
  %part.base.i3 = alloca ptr, align 8
  %part.at.i4 = alloca i64, align 8
  %part.i5 = alloca ptr, align 8
  %hole.base.i = alloca ptr, align 8
  %hole.at.i = alloca i64, align 8
  %hole.i = alloca ptr, align 8
  %format.i = alloca ptr, align 8
  %value.i = alloca ptr, align 8
  %part.base.i = alloca ptr, align 8
  %part.at.i = alloca i64, align 8
  %part.i = alloca ptr, align 8
  %template.i2 = alloca ptr, align 8
  %template.i1 = alloca ptr, align 8
  %template.i = alloca ptr, align 8
  %0 = alloca [8 x i8], align 8
  %part = alloca [16 x i8], align 8
  store i64 0, ptr %part, align 8
  %1 = getelementptr inbounds i8, ptr %part, i64 8
  store i64 0, ptr %1, align 8
  %tmp.1 = alloca [16 x i8], align 8
  store i64 0, ptr %tmp.1, align 8
  %2 = getelementptr inbounds i8, ptr %tmp.1, i64 8
  store i64 0, ptr %2, align 8
  %out = alloca [8 x i8], align 8
  store i64 0, ptr %out, align 8
  %tmp.2 = alloca [8 x i8], align 8
  store i64 0, ptr %tmp.2, align 8
  %msg = alloca [16 x i8], align 8
  store i64 0, ptr %msg, align 8
  %3 = getelementptr inbounds i8, ptr %msg, i64 8
  store i64 0, ptr %3, align 8
  %tmp.3 = alloca [16 x i8], align 8
  store i64 0, ptr %tmp.3, align 8
  %4 = getelementptr inbounds i8, ptr %tmp.3, i64 8
  store i64 0, ptr %4, align 8
  %holes = alloca i64, align 8
  store i64 0, ptr %holes, align 8
  %tmp.4 = alloca [16 x i8], align 8
  store i64 0, ptr %tmp.4, align 8
  %5 = getelementptr inbounds i8, ptr %tmp.4, i64 8
  store i64 0, ptr %5, align 8
  %tmp.5 = alloca i64, align 8
  store i64 0, ptr %tmp.5, align 8
  %first = alloca [16 x i8], align 8
  store i64 0, ptr %first, align 8
  %6 = getelementptr inbounds i8, ptr %first, i64 8
  store i64 0, ptr %6, align 8
  %tmp.6 = alloca [16 x i8], align 8
  store i64 0, ptr %tmp.6, align 8
  %7 = getelementptr inbounds i8, ptr %tmp.6, i64 8
  store i64 0, ptr %7, align 8
  %tmp.7 = alloca i64, align 8
  store i64 0, ptr %tmp.7, align 8
  %tmp.8 = alloca i64, align 8
  store i64 0, ptr %tmp.8, align 8
  %tmp.9 = alloca [16 x i8], align 8
  store i64 0, ptr %tmp.9, align 8
  %8 = getelementptr inbounds i8, ptr %tmp.9, i64 8
  store i64 0, ptr %8, align 8
  %tmp.10 = alloca [16 x i8], align 8
  store i64 0, ptr %tmp.10, align 8
  %9 = getelementptr inbounds i8, ptr %tmp.10, i64 8
  store i64 0, ptr %9, align 8
  %tmp.11 = alloca [16 x i8], align 8
  store i64 0, ptr %tmp.11, align 8
  %10 = getelementptr inbounds i8, ptr %tmp.11, i64 8
  store i64 0, ptr %10, align 8
  %tmp.12 = alloca [16 x i8], align 8
  store i64 0, ptr %tmp.12, align 8
  %11 = getelementptr inbounds i8, ptr %tmp.12, i64 8
  store i64 0, ptr %11, align 8
  %tmp.13 = alloca i64, align 8
  store i64 0, ptr %tmp.13, align 8
  %tmp.14 = alloca ptr, align 8
  store ptr null, ptr %tmp.14, align 8
  %tmp.15 = alloca i64, align 8
  store i64 0, ptr %tmp.15, align 8
  %tmp.16 = alloca [16 x i8], align 8
  store i64 0, ptr %tmp.16, align 8
  %12 = getelementptr inbounds i8, ptr %tmp.16, i64 8
  store i64 0, ptr %12, align 8
  %tmp.17 = alloca [16 x i8], align 8
  store i64 0, ptr %tmp.17, align 8
  %13 = getelementptr inbounds i8, ptr %tmp.17, i64 8
  store i64 0, ptr %13, align 8
  %14 = getelementptr inbounds i8, ptr %tmp.1, i64 8
  store ptr @c0, ptr %14, align 8
  store i64 2, ptr %tmp.1, align 8
  call void @llvm.memcpy.p0.p0.i64(ptr align 8 %part, ptr align 8 %tmp.1, i64 16, i1 false)
  store i64 0, ptr %tmp.2, align 8
  store i64 0, ptr %tmp.2, align 8
  call void @llvm.memcpy.p0.p0.i64(ptr align 8 %out, ptr align 8 %tmp.2, i64 8, i1 false)
  store ptr %part, ptr %0, align 8
  store ptr @fmt0, ptr %tmp.3, align 8
  %15 = getelementptr inbounds i8, ptr %tmp.3, i64 8
  store ptr %0, ptr %15, align 8
  call void @llvm.memcpy.p0.p0.i64(ptr align 8 %msg, ptr align 8 %tmp.3, i64 16, i1 false)
  call void @llvm.memcpy.p0.p0.i64(ptr align 8 %tmp.4, ptr align 8 %msg, i64 16, i1 false)
  call void @llvm.lifetime.start.p0(i64 8, ptr %template.i2)
  store ptr null, ptr %template.i2, align 8
  %16 = load ptr, ptr %tmp.4, align 8
  store ptr %16, ptr %template.i2, align 8
  %17 = load ptr, ptr %template.i2, align 8
  %18 = load i64, ptr %17, align 8
  store i64 %18, ptr %tmp.5, align 8
  call void @llvm.lifetime.end.p0(i64 8, ptr %template.i2)
  %19 = load i64, ptr %tmp.5, align 8
  store i64 %19, ptr %holes, align 8
  call void @llvm.memcpy.p0.p0.i64(ptr align 8 %tmp.6, ptr align 8 %msg, i64 16, i1 false)
  store i64 0, ptr %tmp.7, align 8
  call void @llvm.lifetime.start.p0(i64 8, ptr %template.i1)
  store ptr null, ptr %template.i1, align 8
  %20 = load ptr, ptr %tmp.6, align 8
  store ptr %20, ptr %template.i1, align 8
  %21 = load ptr, ptr %template.i1, align 8
  %22 = load i64, ptr %21, align 8
  store i64 %22, ptr %tmp.8, align 8
  call void @llvm.lifetime.end.p0(i64 8, ptr %template.i1)
  %23 = load i64, ptr %tmp.8, align 8
  %24 = load i64, ptr %tmp.7, align 8
  %25 = icmp ult i64 %23, %24
  %26 = zext i1 %25 to i8
  %27 = icmp ne i8 %26, 0
  br i1 %27, label %l.2, label %l.1

l.2:                                              ; preds = %entry
  %28 = getelementptr inbounds i8, ptr %tmp.9, i64 8
  store ptr @c1, ptr %28, align 8
  store i64 32, ptr %tmp.9, align 8
  %29 = getelementptr inbounds i8, ptr %tmp.10, i64 8
  store ptr @c2, ptr %29, align 8
  store i64 40, ptr %tmp.10, align 8
  call void @.lilac.panic(ptr %tmp.9, ptr %tmp.10)
  unreachable

l.1:                                              ; preds = %entry
  call void @llvm.lifetime.start.p0(i64 8, ptr %part.base.i)
  call void @llvm.lifetime.start.p0(i64 8, ptr %part.at.i)
  call void @llvm.lifetime.start.p0(i64 8, ptr %part.i)
  store ptr null, ptr %part.base.i, align 8
  %30 = load ptr, ptr %tmp.6, align 8
  store ptr %30, ptr %part.base.i, align 8
  %31 = load i64, ptr %tmp.7, align 8
  %32 = mul i64 %31, 24
  %33 = add i64 %32, 8
  store i64 0, ptr %part.at.i, align 8
  store i64 %33, ptr %part.at.i, align 8
  store ptr null, ptr %part.i, align 8
  %34 = load ptr, ptr %part.base.i, align 8
  %35 = load i64, ptr %part.at.i, align 8
  %36 = getelementptr i8, ptr %34, i64 %35
  store ptr %36, ptr %part.i, align 8
  %37 = load ptr, ptr %part.i, align 8
  call void @llvm.memcpy.p0.p0.i64(ptr align 8 %tmp.11, ptr align 8 %37, i64 16, i1 false)
  call void @llvm.lifetime.end.p0(i64 8, ptr %part.base.i)
  call void @llvm.lifetime.end.p0(i64 8, ptr %part.at.i)
  call void @llvm.lifetime.end.p0(i64 8, ptr %part.i)
  call void @llvm.memcpy.p0.p0.i64(ptr align 8 %first, ptr align 8 %tmp.11, i64 16, i1 false)
  call void @llvm.memcpy.p0.p0.i64(ptr align 8 %tmp.12, ptr align 8 %msg, i64 16, i1 false)
  store i64 0, ptr %tmp.13, align 8
  store ptr %out, ptr %tmp.14, align 8
  call void @llvm.lifetime.start.p0(i64 8, ptr %template.i)
  store ptr null, ptr %template.i, align 8
  %38 = load ptr, ptr %tmp.12, align 8
  store ptr %38, ptr %template.i, align 8
  %39 = load ptr, ptr %template.i, align 8
  %40 = load i64, ptr %39, align 8
  store i64 %40, ptr %tmp.15, align 8
  call void @llvm.lifetime.end.p0(i64 8, ptr %template.i)
  %41 = load i64, ptr %tmp.15, align 8
  %42 = load i64, ptr %tmp.13, align 8
  %43 = icmp ult i64 %42, %41
  %44 = zext i1 %43 to i8
  %45 = icmp ne i8 %44, 0
  br i1 %45, label %l.3, label %l.4

l.4:                                              ; preds = %l.1
  %46 = getelementptr inbounds i8, ptr %tmp.16, i64 8
  store ptr @c3, ptr %46, align 8
  store i64 31, ptr %tmp.16, align 8
  %47 = getelementptr inbounds i8, ptr %tmp.17, i64 8
  store ptr @c4, ptr %47, align 8
  store i64 39, ptr %tmp.17, align 8
  call void @.lilac.panic(ptr %tmp.16, ptr %tmp.17)
  unreachable

l.3:                                              ; preds = %l.1
  call void @llvm.lifetime.start.p0(i64 8, ptr %part.base.i3)
  call void @llvm.lifetime.start.p0(i64 8, ptr %part.at.i4)
  call void @llvm.lifetime.start.p0(i64 8, ptr %part.i5)
  call void @llvm.lifetime.start.p0(i64 8, ptr %hole.base.i)
  call void @llvm.lifetime.start.p0(i64 8, ptr %hole.at.i)
  call void @llvm.lifetime.start.p0(i64 8, ptr %hole.i)
  call void @llvm.lifetime.start.p0(i64 8, ptr %format.i)
  call void @llvm.lifetime.start.p0(i64 8, ptr %value.i)
  store ptr null, ptr %part.base.i3, align 8
  %48 = load ptr, ptr %tmp.12, align 8
  store ptr %48, ptr %part.base.i3, align 8
  %49 = load i64, ptr %tmp.13, align 8
  %50 = mul i64 %49, 24
  %51 = add i64 %50, 24
  store i64 0, ptr %part.at.i4, align 8
  store i64 %51, ptr %part.at.i4, align 8
  store ptr null, ptr %part.i5, align 8
  %52 = load ptr, ptr %part.base.i3, align 8
  %53 = load i64, ptr %part.at.i4, align 8
  %54 = getelementptr i8, ptr %52, i64 %53
  store ptr %54, ptr %part.i5, align 8
  store ptr null, ptr %hole.base.i, align 8
  %55 = getelementptr inbounds i8, ptr %tmp.12, i64 8
  %56 = load ptr, ptr %55, align 8
  store ptr %56, ptr %hole.base.i, align 8
  %57 = load i64, ptr %tmp.13, align 8
  %58 = mul i64 %57, 8
  store i64 0, ptr %hole.at.i, align 8
  store i64 %58, ptr %hole.at.i, align 8
  store ptr null, ptr %hole.i, align 8
  %59 = load ptr, ptr %hole.base.i, align 8
  %60 = load i64, ptr %hole.at.i, align 8
  %61 = getelementptr i8, ptr %59, i64 %60
  store ptr %61, ptr %hole.i, align 8
  store ptr null, ptr %format.i, align 8
  %62 = load ptr, ptr %part.i5, align 8
  %63 = load ptr, ptr %62, align 8
  store ptr %63, ptr %format.i, align 8
  store ptr null, ptr %value.i, align 8
  %64 = load ptr, ptr %hole.i, align 8
  %65 = load ptr, ptr %64, align 8
  store ptr %65, ptr %value.i, align 8
  %66 = load ptr, ptr %format.i, align 8
  call void %66(ptr %value.i, ptr %tmp.14)
  call void @llvm.lifetime.end.p0(i64 8, ptr %part.base.i3)
  call void @llvm.lifetime.end.p0(i64 8, ptr %part.at.i4)
  call void @llvm.lifetime.end.p0(i64 8, ptr %part.i5)
  call void @llvm.lifetime.end.p0(i64 8, ptr %hole.base.i)
  call void @llvm.lifetime.end.p0(i64 8, ptr %hole.at.i)
  call void @llvm.lifetime.end.p0(i64 8, ptr %hole.i)
  call void @llvm.lifetime.end.p0(i64 8, ptr %format.i)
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
  %template = alloca ptr, align 8
  store ptr null, ptr %template, align 8
  %0 = load ptr, ptr %in0, align 8
  store ptr %0, ptr %template, align 8
  %1 = load ptr, ptr %template, align 8
  %2 = load i64, ptr %1, align 8
  store i64 %2, ptr %out0, align 8
  ret void
}

; Function Attrs: alwaysinline noredzone
define void @.lilac.format_args_piece(ptr %in0, ptr %in1, ptr %out0) #2 {
entry:
  %part.base = alloca ptr, align 8
  store ptr null, ptr %part.base, align 8
  %0 = load ptr, ptr %in0, align 8
  store ptr %0, ptr %part.base, align 8
  %1 = load i64, ptr %in1, align 8
  %2 = mul i64 %1, 24
  %3 = add i64 %2, 8
  %part.at = alloca i64, align 8
  store i64 0, ptr %part.at, align 8
  store i64 %3, ptr %part.at, align 8
  %part = alloca ptr, align 8
  store ptr null, ptr %part, align 8
  %4 = load ptr, ptr %part.base, align 8
  %5 = load i64, ptr %part.at, align 8
  %6 = getelementptr i8, ptr %4, i64 %5
  store ptr %6, ptr %part, align 8
  %7 = load ptr, ptr %part, align 8
  call void @llvm.memcpy.p0.p0.i64(ptr align 8 %out0, ptr align 8 %7, i64 16, i1 false)
  ret void
}

; Function Attrs: alwaysinline noredzone
define void @.lilac.format_args_hole(ptr %in0, ptr %in1, ptr %in2) #2 {
entry:
  %part.base = alloca ptr, align 8
  store ptr null, ptr %part.base, align 8
  %0 = load ptr, ptr %in0, align 8
  store ptr %0, ptr %part.base, align 8
  %1 = load i64, ptr %in1, align 8
  %2 = mul i64 %1, 24
  %3 = add i64 %2, 24
  %part.at = alloca i64, align 8
  store i64 0, ptr %part.at, align 8
  store i64 %3, ptr %part.at, align 8
  %part = alloca ptr, align 8
  store ptr null, ptr %part, align 8
  %4 = load ptr, ptr %part.base, align 8
  %5 = load i64, ptr %part.at, align 8
  %6 = getelementptr i8, ptr %4, i64 %5
  store ptr %6, ptr %part, align 8
  %hole.base = alloca ptr, align 8
  store ptr null, ptr %hole.base, align 8
  %7 = getelementptr inbounds i8, ptr %in0, i64 8
  %8 = load ptr, ptr %7, align 8
  store ptr %8, ptr %hole.base, align 8
  %9 = load i64, ptr %in1, align 8
  %10 = mul i64 %9, 8
  %11 = add i64 %10, 0
  %hole.at = alloca i64, align 8
  store i64 0, ptr %hole.at, align 8
  store i64 %11, ptr %hole.at, align 8
  %hole = alloca ptr, align 8
  store ptr null, ptr %hole, align 8
  %12 = load ptr, ptr %hole.base, align 8
  %13 = load i64, ptr %hole.at, align 8
  %14 = getelementptr i8, ptr %12, i64 %13
  store ptr %14, ptr %hole, align 8
  %format = alloca ptr, align 8
  store ptr null, ptr %format, align 8
  %15 = load ptr, ptr %part, align 8
  %16 = load ptr, ptr %15, align 8
  store ptr %16, ptr %format, align 8
  %value = alloca ptr, align 8
  store ptr null, ptr %value, align 8
  %17 = load ptr, ptr %hole, align 8
  %18 = load ptr, ptr %17, align 8
  store ptr %18, ptr %value, align 8
  %19 = load ptr, ptr %format, align 8
  call void %19(ptr %value, ptr %in2)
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
