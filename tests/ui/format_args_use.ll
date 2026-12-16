; ModuleID = 'lilac'
source_filename = "lilac"
target datalayout = "e-m:e-p270:32:32-p271:32:32-p272:64:64-i64:64-i128:128-f80:128-n8:16:32:64-S128"
target triple = "x86_64-unknown-none"

@c0 = private unnamed_addr constant [3 x i8] c"xy\00"
@c1 = private unnamed_addr constant [33 x i8] c"format piece index out of bounds\00"
@c2 = private unnamed_addr constant [41 x i8] c"  at main (format_args_use.lilac:14:27)\0A\00"
@c3 = private unnamed_addr constant [32 x i8] c"format hole index out of bounds\00"
@c4 = private unnamed_addr constant [40 x i8] c"  at main (format_args_use.lilac:15:5)\0A\00"
@.lilac.panic.head = private unnamed_addr constant [8 x i8] c"panic: \00"
@.lilac.panic.newline = private unnamed_addr constant [2 x i8] c"\0A\00"
@.lilac.panic.elided = private unnamed_addr constant [7 x i8] c"  ...\0A\00"
@.lilac.panic.no_trace = private unnamed_addr constant [56 x i8] c"  (stack trace disabled; build with --stack-traces=on)\0A\00"
@.lilac.panic.nested = private unnamed_addr constant [38 x i8] c"\0Apanic while writing a panic message\0A\00"
@.lilac.trace_head.slot = internal global ptr null
@.lilac.panic_depth.slot = internal global i64 0
@0 = private unnamed_addr constant [1 x i8] c"a"
@1 = private unnamed_addr constant [1 x i8] c"b"
@fmt0 = private unnamed_addr constant <{ i64, i64, ptr, ptr, i64, ptr, ptr }> <{ i64 1, i64 1, ptr @0, ptr @"@format(ReR3OutE)", i64 1, ptr @1, ptr null }>, align 8

; Function Attrs: alwaysinline nounwind
define ptr @.lilac.ptr_add(ptr %base, i64 %offset) #0 {
entry:
  %address = getelementptr i8, ptr %base, i64 %offset
  ret ptr %address
}

; Function Attrs: cold noreturn nounwind memory(inaccessiblemem: write)
declare void @llvm.trap() #1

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

define void @"@format(ReR3OutE)"(ptr %in0, ptr %in1) {
entry:
  %tmp.1 = alloca [16 x i8], align 8
  store i64 0, ptr %tmp.1, align 8
  %address.i = getelementptr inbounds i8, ptr %tmp.1, i64 8
  store i64 0, ptr %address.i, align 8
  %tmp.2 = alloca i64, align 8
  store i64 0, ptr %tmp.2, align 8
  %tmp.3 = alloca ptr, align 8
  store ptr null, ptr %tmp.3, align 8
  %0 = load ptr, ptr %in1, align 8
  %1 = load i64, ptr %0, align 8
  %2 = load ptr, ptr %in0, align 8
  call void @llvm.memcpy.p0.p0.i64(ptr align 8 %tmp.1, ptr align 8 %2, i64 16, i1 false)
  call void @.lilac.byte_buffer_len(ptr %tmp.1, ptr %tmp.2)
  %3 = load i64, ptr %tmp.2, align 8
  %4 = add i64 %1, %3
  %5 = load ptr, ptr %in1, align 8
  store ptr %5, ptr %tmp.3, align 8
  %6 = load ptr, ptr %tmp.3, align 8
  store i64 %4, ptr %6, align 8
  ret void
}

define void @.lilac.main() {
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
  %address.i25 = getelementptr inbounds i8, ptr %part, i64 8
  store i64 0, ptr %address.i25, align 8
  %tmp.1 = alloca [16 x i8], align 8
  store i64 0, ptr %tmp.1, align 8
  %address.i24 = getelementptr inbounds i8, ptr %tmp.1, i64 8
  store i64 0, ptr %address.i24, align 8
  %out = alloca [8 x i8], align 8
  store i64 0, ptr %out, align 8
  %tmp.2 = alloca [8 x i8], align 8
  store i64 0, ptr %tmp.2, align 8
  %msg = alloca [16 x i8], align 8
  store i64 0, ptr %msg, align 8
  %address.i23 = getelementptr inbounds i8, ptr %msg, i64 8
  store i64 0, ptr %address.i23, align 8
  %tmp.3 = alloca [16 x i8], align 8
  store i64 0, ptr %tmp.3, align 8
  %address.i22 = getelementptr inbounds i8, ptr %tmp.3, i64 8
  store i64 0, ptr %address.i22, align 8
  %holes = alloca i64, align 8
  store i64 0, ptr %holes, align 8
  %tmp.4 = alloca [16 x i8], align 8
  store i64 0, ptr %tmp.4, align 8
  %address.i21 = getelementptr inbounds i8, ptr %tmp.4, i64 8
  store i64 0, ptr %address.i21, align 8
  %tmp.5 = alloca i64, align 8
  store i64 0, ptr %tmp.5, align 8
  %first = alloca [16 x i8], align 8
  store i64 0, ptr %first, align 8
  %address.i20 = getelementptr inbounds i8, ptr %first, i64 8
  store i64 0, ptr %address.i20, align 8
  %tmp.6 = alloca [16 x i8], align 8
  store i64 0, ptr %tmp.6, align 8
  %address.i19 = getelementptr inbounds i8, ptr %tmp.6, i64 8
  store i64 0, ptr %address.i19, align 8
  %tmp.7 = alloca i64, align 8
  store i64 0, ptr %tmp.7, align 8
  %tmp.8 = alloca i64, align 8
  store i64 0, ptr %tmp.8, align 8
  %tmp.9 = alloca [16 x i8], align 8
  store i64 0, ptr %tmp.9, align 8
  %address.i18 = getelementptr inbounds i8, ptr %tmp.9, i64 8
  store i64 0, ptr %address.i18, align 8
  %tmp.10 = alloca [16 x i8], align 8
  store i64 0, ptr %tmp.10, align 8
  %address.i17 = getelementptr inbounds i8, ptr %tmp.10, i64 8
  store i64 0, ptr %address.i17, align 8
  %tmp.11 = alloca [16 x i8], align 8
  store i64 0, ptr %tmp.11, align 8
  %address.i16 = getelementptr inbounds i8, ptr %tmp.11, i64 8
  store i64 0, ptr %address.i16, align 8
  %tmp.12 = alloca [16 x i8], align 8
  store i64 0, ptr %tmp.12, align 8
  %address.i15 = getelementptr inbounds i8, ptr %tmp.12, i64 8
  store i64 0, ptr %address.i15, align 8
  %tmp.13 = alloca i64, align 8
  store i64 0, ptr %tmp.13, align 8
  %tmp.14 = alloca ptr, align 8
  store ptr null, ptr %tmp.14, align 8
  %tmp.15 = alloca i64, align 8
  store i64 0, ptr %tmp.15, align 8
  %tmp.16 = alloca [16 x i8], align 8
  store i64 0, ptr %tmp.16, align 8
  %address.i14 = getelementptr inbounds i8, ptr %tmp.16, i64 8
  store i64 0, ptr %address.i14, align 8
  %tmp.17 = alloca [16 x i8], align 8
  store i64 0, ptr %tmp.17, align 8
  %address.i13 = getelementptr inbounds i8, ptr %tmp.17, i64 8
  store i64 0, ptr %address.i13, align 8
  %address.i12 = getelementptr inbounds i8, ptr %tmp.1, i64 8
  store ptr @c0, ptr %address.i12, align 8
  store i64 2, ptr %tmp.1, align 8
  call void @llvm.memcpy.p0.p0.i64(ptr align 8 %part, ptr align 8 %tmp.1, i64 16, i1 false)
  store i64 0, ptr %tmp.2, align 8
  store i64 0, ptr %tmp.2, align 8
  call void @llvm.memcpy.p0.p0.i64(ptr align 8 %out, ptr align 8 %tmp.2, i64 8, i1 false)
  store ptr %part, ptr %0, align 8
  store ptr @fmt0, ptr %tmp.3, align 8
  %address.i11 = getelementptr inbounds i8, ptr %tmp.3, i64 8
  store ptr %0, ptr %address.i11, align 8
  call void @llvm.memcpy.p0.p0.i64(ptr align 8 %msg, ptr align 8 %tmp.3, i64 16, i1 false)
  call void @llvm.memcpy.p0.p0.i64(ptr align 8 %tmp.4, ptr align 8 %msg, i64 16, i1 false)
  call void @llvm.lifetime.start.p0(i64 8, ptr %template.i2)
  store ptr null, ptr %template.i2, align 8
  %1 = load ptr, ptr %tmp.4, align 8
  store ptr %1, ptr %template.i2, align 8
  %2 = load ptr, ptr %template.i2, align 8
  %3 = load i64, ptr %2, align 8
  store i64 %3, ptr %tmp.5, align 8
  call void @llvm.lifetime.end.p0(i64 8, ptr %template.i2)
  %4 = load i64, ptr %tmp.5, align 8
  store i64 %4, ptr %holes, align 8
  call void @llvm.memcpy.p0.p0.i64(ptr align 8 %tmp.6, ptr align 8 %msg, i64 16, i1 false)
  store i64 0, ptr %tmp.7, align 8
  call void @llvm.lifetime.start.p0(i64 8, ptr %template.i1)
  store ptr null, ptr %template.i1, align 8
  %5 = load ptr, ptr %tmp.6, align 8
  store ptr %5, ptr %template.i1, align 8
  %6 = load ptr, ptr %template.i1, align 8
  %7 = load i64, ptr %6, align 8
  store i64 %7, ptr %tmp.8, align 8
  call void @llvm.lifetime.end.p0(i64 8, ptr %template.i1)
  %8 = load i64, ptr %tmp.8, align 8
  %9 = load i64, ptr %tmp.7, align 8
  %10 = icmp ult i64 %8, %9
  %11 = zext i1 %10 to i8
  %12 = icmp ne i8 %11, 0
  br i1 %12, label %l.2, label %l.1

l.2:                                              ; preds = %entry
  %address.i10 = getelementptr inbounds i8, ptr %tmp.9, i64 8
  store ptr @c1, ptr %address.i10, align 8
  store i64 32, ptr %tmp.9, align 8
  %address.i9 = getelementptr inbounds i8, ptr %tmp.10, i64 8
  store ptr @c2, ptr %address.i9, align 8
  store i64 40, ptr %tmp.10, align 8
  call void @.lilac.panic(ptr %tmp.9, ptr %tmp.10)
  unreachable

l.1:                                              ; preds = %entry
  call void @llvm.lifetime.start.p0(i64 8, ptr %part.base.i)
  call void @llvm.lifetime.start.p0(i64 8, ptr %part.at.i)
  call void @llvm.lifetime.start.p0(i64 8, ptr %part.i)
  store ptr null, ptr %part.base.i, align 8
  %13 = load ptr, ptr %tmp.6, align 8
  store ptr %13, ptr %part.base.i, align 8
  %14 = load i64, ptr %tmp.7, align 8
  %15 = mul i64 %14, 24
  %16 = add i64 %15, 8
  store i64 0, ptr %part.at.i, align 8
  store i64 %16, ptr %part.at.i, align 8
  store ptr null, ptr %part.i, align 8
  %17 = load ptr, ptr %part.base.i, align 8
  %18 = load i64, ptr %part.at.i, align 8
  %address.i.i = getelementptr i8, ptr %17, i64 %18
  store ptr %address.i.i, ptr %part.i, align 8
  %19 = load ptr, ptr %part.i, align 8
  call void @llvm.memcpy.p0.p0.i64(ptr align 8 %tmp.11, ptr align 8 %19, i64 16, i1 false)
  call void @llvm.lifetime.end.p0(i64 8, ptr %part.base.i)
  call void @llvm.lifetime.end.p0(i64 8, ptr %part.at.i)
  call void @llvm.lifetime.end.p0(i64 8, ptr %part.i)
  call void @llvm.memcpy.p0.p0.i64(ptr align 8 %first, ptr align 8 %tmp.11, i64 16, i1 false)
  call void @llvm.memcpy.p0.p0.i64(ptr align 8 %tmp.12, ptr align 8 %msg, i64 16, i1 false)
  store i64 0, ptr %tmp.13, align 8
  store ptr %out, ptr %tmp.14, align 8
  call void @llvm.lifetime.start.p0(i64 8, ptr %template.i)
  store ptr null, ptr %template.i, align 8
  %20 = load ptr, ptr %tmp.12, align 8
  store ptr %20, ptr %template.i, align 8
  %21 = load ptr, ptr %template.i, align 8
  %22 = load i64, ptr %21, align 8
  store i64 %22, ptr %tmp.15, align 8
  call void @llvm.lifetime.end.p0(i64 8, ptr %template.i)
  %23 = load i64, ptr %tmp.15, align 8
  %24 = load i64, ptr %tmp.13, align 8
  %25 = icmp ult i64 %24, %23
  %26 = zext i1 %25 to i8
  %27 = icmp ne i8 %26, 0
  br i1 %27, label %l.3, label %l.4

l.4:                                              ; preds = %l.1
  %address.i8 = getelementptr inbounds i8, ptr %tmp.16, i64 8
  store ptr @c3, ptr %address.i8, align 8
  store i64 31, ptr %tmp.16, align 8
  %address.i7 = getelementptr inbounds i8, ptr %tmp.17, i64 8
  store ptr @c4, ptr %address.i7, align 8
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
  %28 = load ptr, ptr %tmp.12, align 8
  store ptr %28, ptr %part.base.i3, align 8
  %29 = load i64, ptr %tmp.13, align 8
  %30 = mul i64 %29, 24
  %31 = add i64 %30, 24
  store i64 0, ptr %part.at.i4, align 8
  store i64 %31, ptr %part.at.i4, align 8
  store ptr null, ptr %part.i5, align 8
  %32 = load ptr, ptr %part.base.i3, align 8
  %33 = load i64, ptr %part.at.i4, align 8
  %address.i1.i = getelementptr i8, ptr %32, i64 %33
  store ptr %address.i1.i, ptr %part.i5, align 8
  store ptr null, ptr %hole.base.i, align 8
  %address.i = getelementptr inbounds i8, ptr %tmp.12, i64 8
  %34 = load ptr, ptr %address.i, align 8
  store ptr %34, ptr %hole.base.i, align 8
  %35 = load i64, ptr %tmp.13, align 8
  %36 = mul i64 %35, 8
  store i64 0, ptr %hole.at.i, align 8
  store i64 %36, ptr %hole.at.i, align 8
  store ptr null, ptr %hole.i, align 8
  %37 = load ptr, ptr %hole.base.i, align 8
  %38 = load i64, ptr %hole.at.i, align 8
  %address.i.i6 = getelementptr i8, ptr %37, i64 %38
  store ptr %address.i.i6, ptr %hole.i, align 8
  store ptr null, ptr %format.i, align 8
  %39 = load ptr, ptr %part.i5, align 8
  %40 = load ptr, ptr %39, align 8
  store ptr %40, ptr %format.i, align 8
  store ptr null, ptr %value.i, align 8
  %41 = load ptr, ptr %hole.i, align 8
  %42 = load ptr, ptr %41, align 8
  store ptr %42, ptr %value.i, align 8
  %43 = load ptr, ptr %format.i, align 8
  call void %43(ptr %value.i, ptr %tmp.14)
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

define void @.lilac.byte_buffer_len(ptr %in0, ptr %out0) {
entry:
  %0 = load i64, ptr %in0, align 8
  store i64 %0, ptr %out0, align 8
  ret void
}

; Function Attrs: alwaysinline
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

; Function Attrs: alwaysinline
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
  %address.i = getelementptr i8, ptr %4, i64 %5
  store ptr %address.i, ptr %part, align 8
  %6 = load ptr, ptr %part, align 8
  call void @llvm.memcpy.p0.p0.i64(ptr align 8 %out0, ptr align 8 %6, i64 16, i1 false)
  ret void
}

; Function Attrs: alwaysinline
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
  %address.i1 = getelementptr i8, ptr %4, i64 %5
  store ptr %address.i1, ptr %part, align 8
  %hole.base = alloca ptr, align 8
  store ptr null, ptr %hole.base, align 8
  %address.i2 = getelementptr inbounds i8, ptr %in0, i64 8
  %6 = load ptr, ptr %address.i2, align 8
  store ptr %6, ptr %hole.base, align 8
  %7 = load i64, ptr %in1, align 8
  %8 = mul i64 %7, 8
  %9 = add i64 %8, 0
  %hole.at = alloca i64, align 8
  store i64 0, ptr %hole.at, align 8
  store i64 %9, ptr %hole.at, align 8
  %hole = alloca ptr, align 8
  store ptr null, ptr %hole, align 8
  %10 = load ptr, ptr %hole.base, align 8
  %11 = load i64, ptr %hole.at, align 8
  %address.i = getelementptr i8, ptr %10, i64 %11
  store ptr %address.i, ptr %hole, align 8
  %format = alloca ptr, align 8
  store ptr null, ptr %format, align 8
  %12 = load ptr, ptr %part, align 8
  %13 = load ptr, ptr %12, align 8
  store ptr %13, ptr %format, align 8
  %value = alloca ptr, align 8
  store ptr null, ptr %value, align 8
  %14 = load ptr, ptr %hole, align 8
  %15 = load ptr, ptr %14, align 8
  store ptr %15, ptr %value, align 8
  %16 = load ptr, ptr %format, align 8
  call void %16(ptr %value, ptr %in2)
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
declare void @llvm.memcpy.p0.p0.i64(ptr noalias nocapture writeonly, ptr noalias nocapture readonly, i64, i1 immarg) #3

; Function Attrs: nocallback nofree nosync nounwind willreturn memory(argmem: readwrite)
declare void @llvm.lifetime.start.p0(i64 immarg, ptr nocapture) #4

; Function Attrs: nocallback nofree nosync nounwind willreturn memory(argmem: readwrite)
declare void @llvm.lifetime.end.p0(i64 immarg, ptr nocapture) #4

attributes #0 = { alwaysinline nounwind }
attributes #1 = { cold noreturn nounwind memory(inaccessiblemem: write) }
attributes #2 = { alwaysinline }
attributes #3 = { nocallback nofree nounwind willreturn memory(argmem: readwrite) }
attributes #4 = { nocallback nofree nosync nounwind willreturn memory(argmem: readwrite) }
